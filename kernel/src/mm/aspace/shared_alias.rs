//! Cross-address-space transactions for shared-page aliases.

use axsync::MutexGuard;

use super::*;

/// Freezes the backing's alias topology, revalidates the weak leases, and
/// locks every live participant in address-space ID order. Keep the reservation
/// until after the operation returns and all participant locks are released.
fn with_locked_aliases<T>(
    target: &Arc<Mutex<AddrSpace>>,
    key: SharedBackingKey,
    operation: impl FnOnce(&mut [MutexGuard<'_, AddrSpace>], usize) -> AxResult<T>,
) -> AxResult<T> {
    let (_mutation, aliases) = reserve_alias_mutation(key)?;
    let participant_capacity = aliases.len().checked_add(1).ok_or(AxError::NoMemory)?;
    let mut participants = Vec::new();
    participants
        .try_reserve_exact(participant_capacity)
        .map_err(|_| AxError::NoMemory)?;
    for alias in aliases {
        if let Some(aspace) = alias.revalidate() {
            participants.push((alias.address_space_id(), aspace));
        }
    }
    let target_id = target.lock().address_space_id();
    if !participants
        .iter()
        .any(|(_, aspace)| Arc::ptr_eq(aspace, target))
    {
        participants.push((target_id, target.clone()));
    }
    participants.sort_unstable_by_key(|(id, _)| *id);
    participants.dedup_by(|(_, left), (_, right)| Arc::ptr_eq(left, right));

    let target_index = participants
        .iter()
        .position(|(_, aspace)| Arc::ptr_eq(aspace, target))
        .ok_or(AxError::BadState)?;
    let mut guards = Vec::new();
    guards
        .try_reserve_exact(participants.len())
        .map_err(|_| AxError::NoMemory)?;
    for (_, participant) in &participants {
        guards.push(participant.lock());
    }
    operation(&mut guards, target_index)
}

const ALIAS_GRANULARITY_CHUNK: usize = PageSize::Size2M as usize;

fn first_alias_granularity_chunk(start: VirtAddr, aspace_base: VirtAddr) -> AxResult<VirtAddr> {
    let align_down =
        |address: VirtAddr| VirtAddr::from(address.as_usize() & !(ALIAS_GRANULARITY_CHUNK - 1));
    let align_up = |address: VirtAddr| {
        address
            .as_usize()
            .checked_add(ALIAS_GRANULARITY_CHUNK - 1)
            .map(|address| VirtAddr::from(address & !(ALIAS_GRANULARITY_CHUNK - 1)))
            .ok_or(AxError::InvalidInput)
    };

    Ok(align_down(start).max(align_up(aspace_base)?))
}

fn alias_granularity_chunk_fits(
    chunk_start: VirtAddr,
    request_end: VirtAddr,
    aspace_end: VirtAddr,
) -> bool {
    chunk_start < request_end
        && chunk_start
            .checked_add(ALIAS_GRANULARITY_CHUNK)
            .is_some_and(|chunk_end| chunk_end <= aspace_end)
}

/// Restores 4 KiB geometry for a range which may intersect a shared compound
/// folio. A normal alias-preserving PMD can be expanded under one mm lock,
/// but a `SharedPages` folio owns replacement frames for every alias and must
/// be demoted as one cross-mm transaction.
pub(crate) fn ensure_4k_granularity_across_aliases(
    aspace_handle: &Arc<Mutex<AddrSpace>>,
    start: VirtAddr,
    length: usize,
) -> AxResult {
    if length == 0 {
        return Ok(());
    }
    let end = start.checked_add(length).ok_or(AxError::InvalidInput)?;
    let (aspace_base, aspace_end) = {
        let aspace = aspace_handle.lock();
        (aspace.base(), aspace.end())
    };
    let mut cursor = first_alias_granularity_chunk(start, aspace_base)?;
    while alias_granularity_chunk_fits(cursor, end, aspace_end) {
        let compound = {
            let aspace = aspace_handle.lock();
            match (
                aspace.shared_pages_at(cursor),
                aspace.shared_backing_offset_at(cursor),
            ) {
                (Some(pages), Some(offset)) => {
                    let start_index = offset / PAGE_SIZE_4K;
                    (pages.page_size() == PageSize::Size4K
                        && offset.is_multiple_of(PageSize::Size2M as usize)
                        && pages.has_4k_folio(start_index)
                        && aspace
                            .page_table()
                            .query_mapped(cursor)
                            .is_ok_and(|(_, _, size)| size == PageSize::Size2M))
                    .then_some((pages, start_index))
                }
                _ => None,
            }
        };
        if let Some((pages, start_index)) = compound {
            with_locked_aliases(aspace_handle, pages.backing_key(), |guards, _| {
                demote_shared_folio_locked(&pages, start_index, guards)
            })?;
        } else {
            let mut aspace = aspace_handle.lock();
            // This helper is used before several permission and remap
            // transactions.  Close its own probe-to-mutation gap rather than
            // relying on every caller to remember a second fence check.
            if let Some(retry) =
                aspace.file_eviction_retry_for_range(cursor, ALIAS_GRANULARITY_CHUNK)
            {
                drop(aspace);
                retry.wait()?;
                continue;
            }
            aspace.ensure_4k_granularity(cursor, ALIAS_GRANULARITY_CHUNK)?;
        }
        cursor = cursor
            .checked_add(ALIAS_GRANULARITY_CHUNK)
            .ok_or(AxError::InvalidInput)?;
    }
    Ok(())
}

/// Demotes one promoted shmem folio while the caller owns the backing's alias
/// mutation reservation and every participant mm lock.
fn demote_shared_folio_locked(
    pages: &Arc<SharedPages>,
    start_index: usize,
    guards: &mut [MutexGuard<'_, AddrSpace>],
) -> AxResult<()> {
    // Snapshot every fallible backing resource before touching any PTE. The
    // old 4 KiB frames remain folio-owned until the final commit.
    let frames = pages.demote_4k_folio_frames(start_index)?;
    let mut pmd_plans = Vec::new();
    pmd_plans
        .try_reserve_exact(guards.len())
        .map_err(|_| AxError::NoMemory)?;
    let mut p1_redirects = Vec::new();
    p1_redirects
        .try_reserve_exact(guards.len())
        .map_err(|_| AxError::NoMemory)?;
    for guard in guards.iter() {
        let pmds = guard.prepare_shared_folio_pmd_redirects_except(pages, start_index, None)?;
        let p1 = guard.preflight_shared_folio_redirects_2m(pages, start_index, None)?;
        pmd_plans.push(pmds);
        p1_redirects.push(p1);
    }
    let pmd_count = pmd_plans.iter().try_fold(0usize, |count, plans| {
        count.checked_add(plans.len()).ok_or(AxError::NoMemory)
    })?;
    if pmd_count == 0 && p1_redirects.iter().all(Vec::is_empty) {
        // An already-promoted backing can outlive all resident mappings.
        // There are then no translations to redirect, only an ownership
        // transition to commit.
        return pages.demote_4k_folio(start_index);
    }

    // Pre-reserve publication journals before write-protecting any alias.
    let mut published_pmd = Vec::new();
    published_pmd
        .try_reserve_exact(pmd_count)
        .map_err(|_| AxError::NoMemory)?;
    let mut p1_published = Vec::new();
    p1_published
        .try_reserve_exact(guards.len())
        .map_err(|_| AxError::NoMemory)?;
    p1_published.resize(guards.len(), false);

    // Revoke write access in both PMD and P1 aliases before taking the folio
    // snapshot.  A P1 DONTUNMAP alias may be unaligned even though the target
    // alias is a huge PMD; it must participate in the same data transaction.
    for (guard_index, plans) in pmd_plans.iter().enumerate() {
        for plan in plans {
            if let Err(error) =
                guards[guard_index].write_protect_shared_folio_demotion_2m(plan.start, plan.flags)
            {
                let restore = restore_shared_folio_demotion_source_permissions(
                    guards,
                    &pmd_plans,
                    &p1_redirects,
                );
                return restore.and(Err(error));
            }
        }
    }
    for (guard_index, redirects) in p1_redirects.iter().enumerate() {
        if let Err(error) = guards[guard_index].write_protect_shared_folio_redirects(redirects) {
            let restore =
                restore_shared_folio_demotion_source_permissions(guards, &pmd_plans, &p1_redirects);
            return restore.and(Err(error));
        }
    }
    // P1 write protection only invalidates the local TLB.  Every participating
    // mm needs a grace before the snapshot, or a remote CPU holding a stale
    // writable translation could store into the folio after it was copied.
    for guard in guards.iter_mut() {
        drop(guard.synchronize_tlb_after_mutation());
    }

    // Read-only aliases still observe the live folio while its latest bytes
    // are copied into retained 4 KiB frames.  Only after this snapshot is
    // complete may P1 aliases be redirected to those frames.
    if let Err(error) = pages.copy_folio_to_retained_4k_pages(start_index, &frames) {
        let restore =
            restore_shared_folio_demotion_source_permissions(guards, &pmd_plans, &p1_redirects);
        return restore.and(Err(error));
    }

    for guard_index in 0..pmd_plans.len() {
        for plan_index in 0..pmd_plans[guard_index].len() {
            let published = {
                let plan = &mut pmd_plans[guard_index][plan_index];
                guards[guard_index].publish_shared_folio_pmd_demotion(plan, &frames)
            };
            match published {
                Ok(replacement) => published_pmd.push((guard_index, replacement)),
                Err(error) => {
                    let rollback = rollback_shared_folio_demotion_publication(
                        guards,
                        &pmd_plans,
                        &p1_redirects,
                        &mut published_pmd,
                        &p1_published,
                    );
                    return rollback.and(Err(error));
                }
            }
        }
    }
    for (guard_index, redirects) in p1_redirects.iter().enumerate() {
        if redirects.is_empty() {
            continue;
        }
        if let Err(error) =
            guards[guard_index].publish_shared_folio_p1_demotion(redirects, start_index, &frames)
        {
            let rollback = rollback_shared_folio_demotion_publication(
                guards,
                &pmd_plans,
                &p1_redirects,
                &mut published_pmd,
                &p1_published,
            );
            return rollback.and(Err(error));
        }
        p1_published[guard_index] = true;
    }

    // No stale PMD or P1 translation may retain access to the folio while the
    // backing ownership changes.
    for guard in guards.iter_mut() {
        drop(guard.synchronize_tlb_after_mutation());
    }
    if let Err(error) = pages.commit_copied_4k_folio_demotion(start_index, &frames) {
        let rollback = rollback_shared_folio_demotion_publication(
            guards,
            &pmd_plans,
            &p1_redirects,
            &mut published_pmd,
            &p1_published,
        );
        return rollback.and(Err(error));
    }

    // The backing now names the retained base frames, so it is safe to make
    // all alias permissions writable again.
    let mut first_error = None;
    for (guard_index, plans) in pmd_plans.iter().enumerate() {
        for plan in plans {
            if let Err(error) =
                guards[guard_index].restore_shared_folio_permissions_2m(plan.start, plan.flags)
            {
                first_error.get_or_insert(error);
            }
        }
    }
    for (guard_index, redirects) in p1_redirects.iter().enumerate() {
        if let Err(error) = guards[guard_index].restore_shared_folio_redirect_permissions(redirects)
        {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn restore_shared_folio_demotion_source_permissions(
    guards: &mut [MutexGuard<'_, AddrSpace>],
    pmd_plans: &[Vec<PreparedSharedFolioPmdRedirect>],
    p1_redirects: &[Vec<SharedFolioPteRedirect>],
) -> AxResult {
    let mut first_error = None;
    for (guard_index, plans) in pmd_plans.iter().enumerate() {
        for plan in plans {
            if let Err(error) = guards[guard_index]
                .restore_shared_folio_demotion_pmd_permissions(plan.start, plan.flags)
            {
                first_error.get_or_insert(error);
            }
        }
    }
    for (guard_index, redirects) in p1_redirects.iter().enumerate() {
        if let Err(error) = guards[guard_index].restore_shared_folio_redirect_permissions(redirects)
        {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn rollback_shared_folio_demotion_publication(
    guards: &mut [MutexGuard<'_, AddrSpace>],
    pmd_plans: &[Vec<PreparedSharedFolioPmdRedirect>],
    p1_redirects: &[Vec<SharedFolioPteRedirect>],
    published_pmd: &mut Vec<(usize, SharedFolioDemotionReplacement)>,
    p1_published: &[bool],
) -> AxResult {
    let mut first_error = None;
    for guard_index in (0..p1_published.len()).rev() {
        if p1_published[guard_index]
            && let Err(error) =
                guards[guard_index].rollback_shared_folio_redirects(&p1_redirects[guard_index])
        {
            first_error.get_or_insert(error);
        }
    }
    for (guard_index, replacement) in published_pmd.drain(..).rev() {
        if let Err(error) =
            guards[guard_index].rollback_shared_folio_demotion_2m_protected(replacement)
        {
            first_error.get_or_insert(error);
        }
    }
    for guard in guards.iter_mut() {
        drop(guard.synchronize_tlb_after_mutation());
    }
    if let Some(error) = first_error {
        // A failed remap rollback may leave some aliases on retained frames
        // while the folio remains authoritative. Keep every alias read-only
        // rather than exposing a writable split-brain backing.
        return Err(error);
    }
    restore_shared_folio_demotion_source_permissions(guards, pmd_plans, p1_redirects)
}

/// Creates a sparse anonymous-shmem hole across every address space alias.
/// Alias publication is frozen, every participant mm is locked in stable ID
/// order, all PTEs are detached and globally invalidated, and only then are
/// resident frames returned to the allocator.  Thus no CPU can retain a
/// writable translation to a freed page and a concurrent fault cannot
/// repopulate the backing between invalidation and hole publication.
pub(crate) fn remove_anonymous_shared_across_aliases(
    target: &Arc<Mutex<AddrSpace>>,
    pages: Arc<SharedPages>,
    offset: usize,
    length: usize,
) -> AxResult<()> {
    let end = offset.checked_add(length).ok_or(AxError::InvalidInput)?;
    with_locked_aliases(target, pages.backing_key(), |guards, _| {
        // Keep the same alias reservation and mm lock set from demotion through
        // hole publication. A concurrent collapse therefore cannot recreate a
        // folio after demotion but before PTE detachment.
        let folio_bytes = PageSize::Size2M as usize;
        let mut folio_offset = offset / folio_bytes * folio_bytes;
        while folio_offset < end {
            let start_index = folio_offset / PAGE_SIZE_4K;
            if pages.has_4k_folio(start_index) {
                demote_shared_folio_locked(&pages, start_index, guards)?;
            }
            folio_offset = folio_offset
                .checked_add(folio_bytes)
                .ok_or(AxError::InvalidInput)?;
        }

        // Allocate and preflight every participant plan before the first PTE is
        // changed. After this boundary drain_mapped_leaves is a validated,
        // allocation-reserved operation.
        let mut plans = Vec::new();
        plans
            .try_reserve_exact(guards.len())
            .map_err(|_| AxError::NoMemory)?;
        for guard in guards.iter() {
            let ranges = guard.shared_backing_alias_ranges(&pages, offset, length)?;
            guard.preflight_shared_backing_detach(&ranges)?;
            plans.push(ranges);
        }

        let mut changed = Vec::new();
        changed
            .try_reserve_exact(guards.len())
            .map_err(|_| AxError::NoMemory)?;
        for (guard, ranges) in guards.iter_mut().zip(&plans) {
            changed.push(guard.detach_preflighted_shared_backing_ranges(ranges)?);
        }
        for (guard, changed) in guards.iter_mut().zip(changed) {
            if changed {
                drop(guard.synchronize_tlb_after_mutation());
            }
        }
        pages.remove_range(offset, length)
    })
}

/// Collapses shared aliases for the syscall adapter's prevalidated, full-PMD
/// bounds while keeping the backing reservation and every participant locked.
pub(crate) fn collapse_shared_folios_across_aliases(
    target: &Arc<Mutex<AddrSpace>>,
    key: SharedBackingKey,
    start: usize,
    end: usize,
) -> AxResult {
    with_locked_aliases(target, key, |guards, target_index| {
        collapse_shared_folios_locked(guards, target_index, start, end)
    })
}

fn restore_shared_collapse_source_permissions(
    guards: &mut [MutexGuard<'_, AddrSpace>],
    target_index: usize,
    start: VirtAddr,
    target_flags: MappingFlags,
    redirects: &[Vec<SharedFolioPteRedirect>],
    pmd_sources: &[(usize, VirtAddr, MappingFlags)],
) -> AxResult {
    // Restoration is best-effort across every participant even if one page
    // table reports an invariant failure.  Returning after the first error
    // would strand unrelated aliases read-only and make a later retry observe
    // a topology created by only half of this transaction.
    let mut first_error = None;
    for &(guard_index, pmd_start, pmd_flags) in pmd_sources {
        if let Err(error) =
            guards[guard_index].restore_shared_folio_demotion_pmd_permissions(pmd_start, pmd_flags)
        {
            first_error.get_or_insert(error);
        }
    }
    for (guard_index, redirect) in redirects.iter().enumerate() {
        if let Err(error) = guards[guard_index].restore_shared_folio_redirect_permissions(redirect)
        {
            first_error.get_or_insert(error);
        }
    }
    if let Err(error) =
        guards[target_index].restore_shared_folio_permissions_2m(start, target_flags)
    {
        first_error.get_or_insert(error);
    }
    first_error.map_or(Ok(()), Err)
}

/// Rolls a promoted shared-folio transaction back without exposing a writable
/// old alias while the folio is copied into its retained base pages.
fn rollback_shared_collapse_after_promotion(
    guards: &mut [MutexGuard<'_, AddrSpace>],
    target_index: usize,
    start: VirtAddr,
    target_flags: MappingFlags,
    redirects: &[Vec<SharedFolioPteRedirect>],
    pmd_sources: &[(usize, VirtAddr, MappingFlags)],
    redirected_guards: usize,
    target_replacement: Option<SharedFolioPteReplacement>,
    pmd_published: &mut Vec<(usize, SharedFolioDemotionReplacement)>,
    pages: &Arc<SharedPages>,
    start_index: usize,
    newly_promoted: bool,
) -> AxResult {
    let mut first_error = None;

    // First put every published translation back on the old backing, but
    // retain the write revocation established before promotion.
    for rollback in (0..redirected_guards).rev() {
        if let Err(error) = guards[rollback].rollback_shared_folio_redirects(&redirects[rollback]) {
            first_error.get_or_insert(error);
        }
    }
    for (guard_index, replacement) in pmd_published.drain(..).rev() {
        if let Err(error) =
            guards[guard_index].rollback_shared_folio_demotion_2m_protected(replacement)
        {
            first_error.get_or_insert(error);
        }
    }
    if let Some(replacement) = target_replacement {
        if let Err(error) = guards[target_index].rollback_shared_folio_collapse_2m(replacement) {
            first_error.get_or_insert(error);
        }
    }

    // Close every stale writable/new-backing translation before changing
    // backing ownership.  If page-table rollback itself failed, fail closed:
    // the folio still owns both representations and all admitted aliases stay
    // read-only instead of copying through an unknown live mapping.
    for guard in guards.iter_mut() {
        drop(guard.synchronize_tlb_after_mutation());
    }
    if let Some(error) = first_error {
        return Err(error);
    }

    if newly_promoted {
        pages.demote_4k_folio(start_index)?;
    }

    // Only the backing transition above makes the old frames authoritative
    // again.  WRITE restoration is therefore the final rollback phase.
    restore_shared_collapse_source_permissions(
        guards,
        target_index,
        start,
        target_flags,
        redirects,
        pmd_sources,
    )
}

fn collapse_shared_folios_locked(
    guards: &mut [MutexGuard<'_, AddrSpace>],
    target_index: usize,
    mut cursor: usize,
    end: usize,
) -> AxResult {
    while cursor < end {
        let start = VirtAddr::from(cursor);
        let Some(pages) = guards[target_index].shared_pages_at(start) else {
            let result = if guards[target_index]
                .find_area(start)
                .is_some_and(|area| area.backend().is_private_cow())
            {
                guards[target_index].collapse_private_cow_2m(start)
            } else {
                guards[target_index].collapse_alias_preserving_2m(start)
            };
            result?;
            cursor = cursor
                .checked_add(PageSize::Size2M as usize)
                .ok_or(AxError::InvalidInput)?;
            continue;
        };
        let backing_offset = guards[target_index]
            .shared_backing_offset_at(start)
            .ok_or(AxError::BadState)?;
        if !backing_offset.is_multiple_of(PageSize::Size2M as usize) {
            return Err(AxError::InvalidInput);
        }
        let start_index = backing_offset / PAGE_SIZE_4K;
        // Fixed shared objects can expose raw kernel atomic handles. Those
        // handles are intentionally lifetime-pinned to their base frames and
        // cannot be redirected by a userspace PTE transaction.
        if pages.is_fixed() {
            return Err(AxError::InvalidInput);
        }
        // Only the requesting complete PMD becomes huge.  Other aliases are
        // prepared as P1 redirects, including aliases in another mm and VMA
        // fragments which cover merely a subset of this backing folio.
        if !guards[target_index].forced_thp_collapse_allowed(start, PageSize::Size2M as usize) {
            return Err(AxError::InvalidInput);
        }
        let existing_folio = pages.has_4k_folio(start_index);
        let target_is_existing_pmd = if existing_folio {
            let folio = pages.paddr_at(start_index)?;
            matches!(guards[target_index].page_table().query(start), Ok((paddr, _, PageSize::Size2M)) if paddr == folio)
        } else {
            false
        };
        if target_is_existing_pmd {
            // This exact target is already the sole PMD for the folio.  Its
            // P1 aliases remain valid redirects and must not be sent through
            // the legacy all-PMD demotion path merely to collapse again.
            cursor = cursor
                .checked_add(PageSize::Size2M as usize)
                .ok_or(AxError::InvalidInput)?;
            continue;
        }
        let target_flags =
            guards[target_index].preflight_shared_folio_collapse_2m(start, &pages, start_index)?;
        let mut pmd_plans = Vec::new();
        pmd_plans
            .try_reserve_exact(guards.len())
            .map_err(|_| AxError::NoMemory)?;
        for (index, guard) in guards.iter().enumerate() {
            pmd_plans.push(guard.prepare_shared_folio_pmd_redirects_except(
                &pages,
                start_index,
                (index == target_index).then_some(start),
            )?);
        }
        let mut redirects = Vec::new();
        redirects
            .try_reserve_exact(guards.len())
            .map_err(|_| AxError::NoMemory)?;
        for (guard_index, guard) in guards.iter().enumerate() {
            let exclude_target = (guard_index == target_index).then_some(start);
            redirects.push(guard.preflight_shared_folio_redirects_2m(
                &pages,
                start_index,
                exclude_target,
            )?);
        }
        // Reserve the new folio, sparse source frames and backing metadata
        // before any PTE permission becomes visible.  From the first write
        // protection onward, publication is allocation-free; dropping this
        // object on every pre-publication failure returns its temporary RAM.
        let mut prepared_folio = (!existing_folio)
            .then(|| pages.prepare_4k_folio_promotion(start_index))
            .transpose()?;
        let existing_folio_address = existing_folio
            .then(|| pages.paddr_at(start_index))
            .transpose()?;
        let pmd_plan_count = pmd_plans.iter().try_fold(0usize, |count, plans| {
            count.checked_add(plans.len()).ok_or(AxError::NoMemory)
        })?;
        let mut pmd_sources = Vec::new();
        pmd_sources
            .try_reserve_exact(pmd_plan_count)
            .map_err(|_| AxError::NoMemory)?;
        for (guard_index, plans) in pmd_plans.iter().enumerate() {
            for plan in plans {
                pmd_sources.push((guard_index, plan.start, plan.flags));
            }
        }
        let mut pmd_published = Vec::new();
        pmd_published
            .try_reserve_exact(pmd_plan_count)
            .map_err(|_| AxError::NoMemory)?;
        if let Err(error) =
            guards[target_index].write_protect_shared_folio_collapse_2m(start, target_flags)
        {
            return Err(error);
        }
        for (guard_index, redirect) in redirects.iter().enumerate() {
            if let Err(error) = guards[guard_index].write_protect_shared_folio_redirects(redirect) {
                if let Err(rollback_error) = restore_shared_collapse_source_permissions(
                    guards,
                    target_index,
                    start,
                    target_flags,
                    &redirects,
                    &pmd_sources,
                ) {
                    return Err(rollback_error);
                }
                return Err(error);
            }
        }
        for &(guard_index, pmd_start, pmd_flags) in &pmd_sources {
            if let Err(error) =
                guards[guard_index].write_protect_shared_folio_demotion_2m(pmd_start, pmd_flags)
            {
                if let Err(rollback_error) = restore_shared_collapse_source_permissions(
                    guards,
                    target_index,
                    start,
                    target_flags,
                    &redirects,
                    &pmd_sources,
                ) {
                    return Err(rollback_error);
                }
                return Err(error);
            }
        }
        // Every participating mm receives a grace after write protection and
        // before the backing copy.  This closes stale writable translations.
        for guard in guards.iter_mut() {
            drop(guard.synchronize_tlb_after_mutation());
        }
        let folio = if let Some(folio) = existing_folio_address {
            folio
        } else {
            pages.commit_4k_folio_promotion(
                prepared_folio
                    .take()
                    .expect("new shmem folio lost its prepared allocation"),
            )
        };
        let target_replacement =
            match guards[target_index].publish_shared_folio_collapse_2m(start, folio, target_flags)
            {
                Ok(replacement) => replacement,
                Err(error) => {
                    rollback_shared_collapse_after_promotion(
                        guards,
                        target_index,
                        start,
                        target_flags,
                        &redirects,
                        &pmd_sources,
                        0,
                        None,
                        &mut pmd_published,
                        &pages,
                        start_index,
                        !existing_folio,
                    )?;
                    return Err(error);
                }
            };
        for (guard_index, plans) in pmd_plans.iter_mut().enumerate() {
            for plan in plans {
                match guards[guard_index].publish_shared_folio_pmd_redirect(plan, folio) {
                    Ok(replacement) => pmd_published.push((guard_index, replacement)),
                    Err(error) => {
                        rollback_shared_collapse_after_promotion(
                            guards,
                            target_index,
                            start,
                            target_flags,
                            &redirects,
                            &pmd_sources,
                            0,
                            Some(target_replacement),
                            &mut pmd_published,
                            &pages,
                            start_index,
                            !existing_folio,
                        )?;
                        return Err(error);
                    }
                }
            }
        }
        let mut redirected = 0usize;
        for (guard_index, redirect) in redirects.iter().enumerate() {
            if let Err(error) = guards[guard_index].publish_shared_folio_redirects(redirect, folio)
            {
                rollback_shared_collapse_after_promotion(
                    guards,
                    target_index,
                    start,
                    target_flags,
                    &redirects,
                    &pmd_sources,
                    redirected,
                    Some(target_replacement),
                    &mut pmd_published,
                    &pages,
                    start_index,
                    !existing_folio,
                )?;
                return Err(error);
            }
            redirected += 1;
        }
        // Target PMD and every non-target P1 redirect are now read-only and
        // name the promoted folio.  Wait before releasing retained P1 data,
        // then restore each original writable contract.
        for guard in guards.iter_mut() {
            drop(guard.synchronize_tlb_after_mutation());
        }
        guards[target_index].commit_shared_folio_collapse_2m(target_replacement);
        let mut restore_error = None;
        for (guard_index, replacement) in pmd_published {
            if let Err(error) = guards[guard_index]
                .restore_shared_folio_permissions_2m(replacement.start, replacement.flags)
            {
                restore_error.get_or_insert(error);
            }
        }
        if let Err(error) =
            guards[target_index].restore_shared_folio_demotion_pmd_permissions(start, target_flags)
        {
            restore_error.get_or_insert(error);
        }
        for (guard_index, redirect) in redirects.iter().enumerate() {
            if let Err(error) =
                guards[guard_index].restore_shared_folio_redirect_permissions(redirect)
            {
                restore_error.get_or_insert(error);
            }
        }
        if let Some(error) = restore_error {
            return Err(error);
        }
        cursor = cursor
            .checked_add(PageSize::Size2M as usize)
            .ok_or(AxError::InvalidInput)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demotion_updates_registered_peer_alias() {
        let _context = crate::test_support::scheduler_test_context();
        let size = PageSize::Size2M as usize;
        let start = VirtAddr::from(size);
        let peer_start = start + PAGE_SIZE_4K;
        let pages = Arc::new(SharedPages::new_shmem(size, PageSize::Size4K).unwrap());
        let key = pages.backing_key();
        let flags = MappingFlags::USER | MappingFlags::READ | MappingFlags::WRITE;
        let make_alias = |start| {
            let mut aspace = AddrSpace::new_empty(VirtAddr::from(0x1000), 4 * size).unwrap();
            aspace
                .map(
                    start,
                    size,
                    flags,
                    true,
                    Backend::new_shared(start, pages.clone()),
                )
                .unwrap();
            let aspace = Arc::new(Mutex::new(aspace));
            aspace.lock().sync_shared_alias_bindings(&aspace).unwrap();
            aspace
        };

        // The unaligned P1 peer has the earlier address-space ID, so the
        // requesting mm is not the first participant in lock order.
        let peer = make_alias(peer_start);
        let target = make_alias(start);
        collapse_shared_folios_across_aliases(
            &target,
            key,
            start.as_usize(),
            (start + size).as_usize(),
        )
        .unwrap();
        let folio = pages.paddr_at(0).unwrap();
        let (target_paddr, _, target_size) = target.lock().page_table().query(start).unwrap();
        let (peer_paddr, _, peer_size) = peer.lock().page_table().query(peer_start).unwrap();
        assert_eq!((target_paddr, target_size), (folio, PageSize::Size2M));
        assert_eq!((peer_paddr, peer_size), (folio, PageSize::Size4K));

        let pattern = [0x5a; 32];
        pages.write_bytes(0, &pattern).unwrap();
        ensure_4k_granularity_across_aliases(&target, start, PAGE_SIZE_4K).unwrap();

        assert!(!pages.has_4k_folio(0));
        let retained = pages.paddr_at(0).unwrap();
        assert_ne!(retained, folio);
        for (aspace, start) in [(&target, start), (&peer, peer_start)] {
            let (paddr, flags, size) = aspace.lock().page_table().query(start).unwrap();
            assert_eq!((paddr, size), (retained, PageSize::Size4K));
            assert!(flags.contains(MappingFlags::WRITE));
        }
        let mut observed = [0; 32];
        pages.read_bytes(0, &mut observed).unwrap();
        assert_eq!(observed, pattern);
    }

    #[test]
    fn alias_granularity_skips_partial_first_address_space_window() {
        let base = VirtAddr::from(0x1000);
        let aspace_end = VirtAddr::from(0x400000);
        let start = VirtAddr::from(0xc3000);
        let request_end = VirtAddr::from(0xc4000);
        let first = first_alias_granularity_chunk(start, base).unwrap();

        assert_eq!(first, VirtAddr::from(ALIAS_GRANULARITY_CHUNK));
        assert!(!alias_granularity_chunk_fits(
            first,
            request_end,
            aspace_end
        ));
    }

    #[test]
    fn alias_granularity_checks_first_full_chunk_crossed_by_request() {
        let base = VirtAddr::from(0x1000);
        let first = first_alias_granularity_chunk(VirtAddr::from(0xc3000), base).unwrap();

        assert!(alias_granularity_chunk_fits(
            first,
            VirtAddr::from(ALIAS_GRANULARITY_CHUNK + PAGE_SIZE_4K),
            VirtAddr::from(ALIAS_GRANULARITY_CHUNK * 2),
        ));
        assert!(!alias_granularity_chunk_fits(
            first,
            VirtAddr::from(ALIAS_GRANULARITY_CHUNK + PAGE_SIZE_4K),
            VirtAddr::from(ALIAS_GRANULARITY_CHUNK + PAGE_SIZE_4K),
        ));
    }
}
