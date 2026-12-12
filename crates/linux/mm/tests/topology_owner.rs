use std::cell::Cell;

use memory_addr::{VirtAddr, VirtAddrRange};
use memory_set::{DeferredUnmapBackend, MappingBackend, MappingError, MappingLineage, MemoryArea};
use tk_linux_mm::{
    MappingGeneration, MappingId, MmError,
    topology::{
        MappingIdentityState, MappingTopology, PreparedProtectRange, RemapCompletion, RemapOutcome,
        TopologyError,
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
struct Backend(u8);
impl MappingBackend for Backend {
    type Addr = VirtAddr;
    type Flags = u8;
    type PageTable = Vec<u8>;
    fn map(&self, start: VirtAddr, size: usize, flags: u8, pt: &mut Vec<u8>) -> bool {
        let r = start.as_usize()..start.as_usize() + size;
        if pt[r.clone()].iter().any(|&v| v != 0) {
            return false;
        }
        pt[r].fill(flags);
        true
    }
    fn preflight_map(&self, start: VirtAddr, size: usize, _: u8, pt: &Vec<u8>) -> bool {
        start
            .as_usize()
            .checked_add(size)
            .is_some_and(|end| end <= pt.len())
    }
    fn unmap(&self, start: VirtAddr, size: usize, pt: &mut Vec<u8>) -> bool {
        pt[start.as_usize()..start.as_usize() + size].fill(0);
        true
    }
    fn protect(&self, start: VirtAddr, size: usize, flags: u8, pt: &mut Vec<u8>) -> bool {
        pt[start.as_usize()..start.as_usize() + size].fill(flags);
        true
    }
    fn can_merge(&self, other: &Self) -> bool {
        self == other
    }
}
impl DeferredUnmapBackend for Backend {
    type Retirement = Vec<u8>;
    fn unmap_deferred(&self, start: VirtAddr, size: usize, pt: &mut Vec<u8>) -> Option<Vec<u8>> {
        let old = pt[start.as_usize()..start.as_usize() + size].to_vec();
        self.unmap(start, size, pt).then_some(old)
    }
    fn prepare_deferred_unmap(
        &self,
        start: VirtAddr,
        size: usize,
        pt: &Vec<u8>,
    ) -> Option<Vec<u8>> {
        Some(pt[start.as_usize()..start.as_usize() + size].to_vec())
    }
    fn unmap_deferred_prepared(
        &self,
        _: &mut Vec<u8>,
        start: VirtAddr,
        size: usize,
        pt: &mut Vec<u8>,
    ) -> bool {
        self.unmap(start, size, pt)
    }
    fn prepare_fixed_map(&self, _: VirtAddr, _: usize, _: u8, _: &Vec<u8>) -> Option<Vec<u8>> {
        Some(Vec::new())
    }
    fn map_fixed_prepared(
        &self,
        _: Vec<u8>,
        start: VirtAddr,
        size: usize,
        flags: u8,
        pt: &mut Vec<u8>,
    ) -> bool {
        self.map(start, size, flags, pt)
    }
    fn preflight_restore_deferred(&self, _: VirtAddr, _: usize, _: &Vec<u8>) -> bool {
        true
    }
    fn restore_deferred(
        &self,
        old: Vec<u8>,
        start: VirtAddr,
        size: usize,
        pt: &mut Vec<u8>,
    ) -> bool {
        pt[start.as_usize()..start.as_usize() + size].copy_from_slice(&old);
        true
    }
}
fn va(value: usize) -> VirtAddr {
    VirtAddr::from(value)
}
fn lineage(value: u64) -> MappingLineage {
    MappingLineage::new(value).unwrap()
}
fn owner(id: u64) -> MappingTopology<Backend> {
    MappingTopology::new(
        MappingId::new(id).unwrap(),
        MappingGeneration::new(1).unwrap(),
    )
}
fn reserve(owner: &mut MappingTopology<Backend>, id: u64, generation: u64) {
    owner.reserve_identity_slot(16).unwrap();
    owner
        .insert_reserved_identity(
            lineage(id),
            MappingIdentityState {
                id: MappingId::new(id).unwrap(),
                generation: MappingGeneration::new(generation).unwrap(),
            },
        )
        .unwrap();
}
fn area(id: u64, start: usize, size: usize, flags: u8) -> MemoryArea<Backend> {
    MemoryArea::new_with_lineage(va(start), size, flags, Backend(id as u8), lineage(id))
}
fn tree(owner: &MappingTopology<Backend>) -> Vec<(usize, usize, u8, u64)> {
    owner
        .tree()
        .iter()
        .map(|a| (a.start().as_usize(), a.size(), a.flags(), a.lineage().get()))
        .collect()
}

#[test]
fn publication_requires_identity_and_failed_map_releases_only_unused_lineage() {
    let mut owner = owner(100);
    let mut pt = vec![0; 0x8000];
    assert_eq!(
        owner.map(area(2, 0x1000, 0x1000, 1), &mut pt, false),
        Err(MappingError::BadState)
    );
    assert!(owner.tree().is_empty());
    assert_eq!(owner.reserve_identity_slot(0), Err(TopologyError::NoMemory));
    reserve(&mut owner, 2, 1);
    owner
        .map(area(2, 0x1000, 0x1000, 1), &mut pt, false)
        .unwrap();
    assert!(!owner.remove_identity_if_unused(lineage(2)));
    reserve(&mut owner, 3, 1);
    assert_eq!(
        owner.map(area(3, 0x1000, 0x1000, 3), &mut pt, false),
        Err(MappingError::AlreadyExists)
    );
    assert!(owner.remove_identity_if_unused(lineage(3)));
    assert_eq!(tree(&owner), vec![(0x1000, 0x1000, 1, 2)]);
}

#[test]
fn protection_owns_tree_and_ledger_on_drop_failure_and_commit() {
    let mut owner = owner(100);
    reserve(&mut owner, 2, 1);
    let mut pt = vec![0; 0x8000];
    owner
        .map(area(2, 0x1000, 0x3000, 1), &mut pt, false)
        .unwrap();
    let before = tree(&owner);
    for limit in [usize::MAX, 1, 3] {
        let changes = owner
            .prepare_generation_advances(va(0x2000), 0x1000)
            .unwrap();
        let next = owner.next_generation().unwrap();
        let prepared = owner
            .prepare_protect(
                &mut pt,
                va(0x2000),
                va(0x3000),
                vec![PreparedProtectRange {
                    start: va(0x2000),
                    end: va(0x3000),
                    flags: 3,
                }],
                limit,
                changes,
                next,
            )
            .unwrap();
        if limit == usize::MAX {
            drop(prepared);
        } else {
            let synchronized = Cell::new(false);
            let result = prepared.commit_after(
                (),
                || synchronized.set(true),
                |_, ()| assert!(synchronized.get()),
            );
            if limit == 1 {
                assert!(matches!(result, Err(MappingError::NoMemory)));
            } else {
                result.unwrap();
            }
            assert!(synchronized.get());
        }
        if limit != 3 {
            assert_eq!(tree(&owner), before);
            assert_eq!(owner.identity(lineage(2)).unwrap().generation.get(), 1);
            assert_eq!(owner.generation().get(), 1);
        }
    }
    assert_eq!(
        tree(&owner),
        vec![
            (0x1000, 0x1000, 1, 2),
            (0x2000, 0x1000, 3, 2),
            (0x3000, 0x1000, 1, 2)
        ]
    );
    assert_eq!(owner.identity(lineage(2)).unwrap().generation.get(), 2);
    assert_eq!(owner.generation().get(), 2);
}

#[test]
fn unmap_plan_counts_surviving_fragments_before_retiring_identity() {
    let mut owner = owner(100);
    reserve(&mut owner, 2, 1);
    let mut pt = vec![0; 0x8000];
    owner
        .map(area(2, 0x1000, 0x3000, 1), &mut pt, false)
        .unwrap();
    let changes = owner.prepare_unmap(va(0x2000), 0x1000).unwrap();
    owner
        .unmap_deferred_with_limit(va(0x2000), 0x1000, &mut pt, 8)
        .unwrap()
        .release();
    owner.commit_identity_mutations(&changes).unwrap();
    assert_eq!(owner.identity(lineage(2)).unwrap().generation.get(), 2);
    let changes = owner.prepare_unmap(va(0x1000), 0x3000).unwrap();
    owner
        .unmap_deferred_with_limit(va(0x1000), 0x3000, &mut pt, 8)
        .unwrap()
        .release();
    owner.commit_identity_mutations(&changes).unwrap();
    assert!(owner.tree().is_empty());
    assert_eq!(owner.identity(lineage(2)), Err(TopologyError::BadState));
}

#[test]
fn fixed_replacement_rollback_restores_tree_and_keeps_old_identity() {
    let mut owner = owner(100);
    reserve(&mut owner, 2, 1);
    reserve(&mut owner, 3, 1);
    let mut pt = vec![0; 0x8000];
    owner
        .map(area(2, 0x1000, 0x3000, 1), &mut pt, false)
        .unwrap();
    let before = tree(&owner);
    let old_pt = pt.clone();
    let changes = owner.prepare_unmap(va(0x2000), 0x1000).unwrap();
    let prepared = owner
        .prepare_fixed_replacement_with_limit(area(3, 0x2000, 0x1000, 3), &pt, 8)
        .unwrap();
    let mut committed = owner
        .commit_prepared_fixed_replacement(prepared, &mut pt)
        .unwrap();
    committed.install(&mut owner, &mut pt).unwrap();
    committed
        .rollback(&mut owner, &mut pt)
        .unwrap_or_else(|_| panic!("correct owner rejected"))
        .release();
    drop(changes);
    assert!(owner.remove_identity_if_unused(lineage(3)));
    assert_eq!(tree(&owner), before);
    assert_eq!(pt, old_pt);
    assert_eq!(owner.identity(lineage(2)).unwrap().generation.get(), 1);
}

#[test]
fn metadata_abort_and_foreign_owner_rejection_leave_originals_intact() {
    let mut owner = owner(100);
    reserve(&mut owner, 2, 1);
    let mut pt = vec![0; 0x8000];
    owner
        .map(area(2, 0x1000, 0x3000, 1), &mut pt, false)
        .unwrap();
    let before = tree(&owner);
    let prepared = owner
        .prepare_metadata_update_with_limit(va(0x2000), 0x1000, |_| true, |b| b.0 = 9, 8)
        .unwrap();
    let committed = prepared.commit(&mut owner).unwrap();
    drop(committed);
    assert_eq!(tree(&owner), before);
    let prepared = owner
        .prepare_metadata_update_with_limit(va(0x2000), 0x1000, |_| true, |b| b.0 = 9, 8)
        .unwrap();
    let mut other = MappingTopology::new(
        MappingId::new(101).unwrap(),
        MappingGeneration::new(1).unwrap(),
    );
    assert!(matches!(
        prepared.commit(&mut other),
        Err(MappingError::BadState)
    ));
    assert_eq!(tree(&owner), before);
    assert!(other.tree().is_empty());
}

#[test]
fn generation_exhaustion_is_admitted_before_any_tree_mutation() {
    let mut owner = owner(100);
    reserve(&mut owner, 2, u64::MAX);
    let mut pt = vec![0; 0x8000];
    owner
        .map(area(2, 0x1000, 0x1000, 1), &mut pt, false)
        .unwrap();
    assert!(matches!(
        owner.prepare_generation_advances(va(0x1000), 0x1000),
        Err(TopologyError::Policy(MmError::IdExhausted))
    ));
    assert_eq!(tree(&owner), vec![(0x1000, 0x1000, 1, 2)]);
}

#[test]
fn every_prepared_transition_rejects_a_different_owner_with_the_same_tree_revision() {
    let mut first = owner(100);
    let mut second = owner(101);
    reserve(&mut first, 2, 1);
    reserve(&mut first, 3, 1);
    reserve(&mut second, 4, 1);
    let mut first_pt = vec![0; 0x8000];
    let mut second_pt = vec![0; 0x8000];
    first
        .map(area(2, 0x1000, 0x3000, 1), &mut first_pt, false)
        .unwrap();
    second
        .map(area(4, 0x1000, 0x3000, 7), &mut second_pt, false)
        .unwrap();
    let first_before = tree(&first);
    let second_before = tree(&second);
    let second_pt_before = second_pt.clone();

    let metadata = first
        .prepare_metadata_update_with_limit(va(0x2000), 0x1000, |_| true, |b| b.0 = 9, 8)
        .unwrap();
    assert!(matches!(
        metadata.commit(&mut second),
        Err(MappingError::BadState)
    ));
    let replacement = first
        .prepare_fixed_replacement_with_limit(area(3, 0x2000, 0x1000, 3), &first_pt, 8)
        .unwrap();
    assert!(matches!(
        second.commit_prepared_fixed_replacement(replacement, &mut second_pt),
        Err(MappingError::BadState)
    ));
    let changes = first
        .prepare_generation_advances(va(0x2000), 0x1000)
        .unwrap();
    assert_eq!(
        second.commit_identity_mutations(&changes),
        Err(TopologyError::BadState)
    );
    let next = second.next_generation().unwrap();
    assert!(matches!(
        second.prepare_protect(
            &mut second_pt,
            va(0x2000),
            va(0x3000),
            vec![PreparedProtectRange {
                start: va(0x2000),
                end: va(0x3000),
                flags: 3
            }],
            8,
            changes,
            next
        ),
        Err(TopologyError::BadState)
    ));
    assert_eq!(tree(&first), first_before);
    assert_eq!(tree(&second), second_before);
    assert_eq!(second_pt, second_pt_before);
    assert_eq!(second.identity(lineage(4)).unwrap().generation.get(), 1);
    assert_eq!(second.generation().get(), 1);
}

#[test]
fn committed_replacement_retains_its_token_when_install_or_rollback_names_another_owner() {
    let mut first = owner(100);
    let mut second = owner(101);
    reserve(&mut first, 2, 1);
    reserve(&mut first, 3, 1);
    reserve(&mut second, 4, 1);
    let mut first_pt = vec![0; 0x8000];
    let mut second_pt = vec![0; 0x8000];
    first
        .map(area(2, 0x1000, 0x3000, 1), &mut first_pt, false)
        .unwrap();
    second
        .map(area(4, 0x1000, 0x3000, 7), &mut second_pt, false)
        .unwrap();
    let first_before = tree(&first);
    let second_before = tree(&second);
    let first_pt_before = first_pt.clone();
    let second_pt_before = second_pt.clone();
    let prepared = first
        .prepare_fixed_replacement_with_limit(area(3, 0x2000, 0x1000, 3), &first_pt, 8)
        .unwrap();
    let mut committed = first
        .commit_prepared_fixed_replacement(prepared, &mut first_pt)
        .unwrap();
    let withdrawn_first_pt = first_pt.clone();
    assert_eq!(
        committed.install(&mut second, &mut second_pt),
        Err(MappingError::BadState)
    );
    assert_eq!(first_pt, withdrawn_first_pt);
    assert_eq!(second_pt, second_pt_before);
    committed.install(&mut first, &mut first_pt).unwrap();
    let installed_first_pt = first_pt.clone();
    let committed = match committed.rollback(&mut second, &mut second_pt) {
        Err((MappingError::BadState, retained)) => retained,
        _ => panic!("foreign rollback must reject and return the retained token"),
    };
    assert_eq!(first_pt, installed_first_pt);
    assert_eq!(tree(&second), second_before);
    assert_eq!(second_pt, second_pt_before);
    committed
        .rollback(&mut first, &mut first_pt)
        .unwrap_or_else(|_| panic!("originating rollback rejected"))
        .release();
    assert_eq!(tree(&first), first_before);
    assert_eq!(first_pt, first_pt_before);
}

#[test]
fn remap_of_a_shared_lineage_retires_only_after_both_withdrawals() {
    let source = VirtAddrRange::from_start_size(va(0x1000), 0x1000);
    let destination = VirtAddrRange::from_start_size(va(0x4000), 0x1000);
    for (moving, completion, expected) in [
        (false, RemapCompletion::Committed, RemapOutcome::Committed),
        (true, RemapCompletion::Committed, RemapOutcome::Committed),
        (
            true,
            RemapCompletion::RolledBack,
            RemapOutcome::DestructiveFailure,
        ),
        (
            true,
            RemapCompletion::RollbackFailed,
            RemapOutcome::DestructiveFailure,
        ),
    ] {
        let mut owner = owner(100);
        let mut pt = vec![0; 0x8000];
        reserve(&mut owner, 2, 7);
        for start in [0x1000, 0x4000] {
            owner
                .map(area(2, start, 0x1000, 1), &mut pt, false)
                .unwrap();
        }
        let plan = owner
            .prepare_remap(moving.then_some(source), Some(destination), 1, 2)
            .unwrap();
        reserve(&mut owner, 3, 1);
        owner
            .unmap_deferred_with_limit(destination.start, 0x1000, &mut pt, 2)
            .unwrap()
            .release();
        owner
            .map(area(3, 0x4000, 0x1000, 2), &mut pt, false)
            .unwrap();
        let source_withdrawn = moving && completion == RemapCompletion::Committed;
        if source_withdrawn {
            owner
                .unmap_deferred_with_limit(source.start, 0x1000, &mut pt, 2)
                .unwrap()
                .release();
        } else if completion == RemapCompletion::RolledBack {
            owner
                .unmap_deferred_with_limit(destination.start, 0x1000, &mut pt, 2)
                .unwrap()
                .release();
            assert!(owner.remove_identity_if_unused(lineage(3)));
        }
        let mut published = None;
        let outcome = plan
            .finish(&mut owner, completion, |effect| published = Some(effect))
            .unwrap();
        assert_eq!(published, Some(expected));
        assert_eq!(outcome, expected);
        assert_eq!(owner.generation().get(), 2);
        if source_withdrawn {
            assert_eq!(owner.identity(lineage(2)), Err(TopologyError::BadState));
        } else {
            assert_eq!(owner.identity(lineage(2)).unwrap().generation.get(), 8);
        }
        if completion != RemapCompletion::RolledBack {
            assert_eq!(owner.identity(lineage(3)).unwrap().generation.get(), 1);
        }
    }
}

#[test]
fn remap_into_a_hole_publishes_only_if_staged_fragments_survive_failure() {
    let source = VirtAddrRange::from_start_size(va(0x1000), 0x1000);
    let hole = VirtAddrRange::from_start_size(va(0x4000), 0x1000);
    for fixed in [false, true] {
        let mut owner = owner(100);
        let mut pt = vec![0; 0x8000];
        reserve(&mut owner, 2, 1);
        owner
            .map(area(2, 0x1000, 0x1000, 1), &mut pt, false)
            .unwrap();
        let plan = owner
            .prepare_remap(Some(source), fixed.then_some(hole), 1, 2)
            .unwrap();
        assert_eq!(
            plan.finish(
                &mut owner,
                RemapCompletion::RolledBack,
                |effect| assert_eq!(effect, RemapOutcome::Preserved)
            ),
            Ok(RemapOutcome::Preserved)
        );
        assert_eq!(owner.generation().get(), 1);
        let plan = owner
            .prepare_remap(Some(source), fixed.then_some(hole), 1, 2)
            .unwrap();
        reserve(&mut owner, 3, 1);
        owner
            .map(area(3, 0x4000, 0x1000, 2), &mut pt, false)
            .unwrap();
        assert_eq!(
            plan.finish(&mut owner, RemapCompletion::RollbackFailed, |_| {}),
            Ok(RemapOutcome::DestructiveFailure)
        );
        assert_eq!(owner.generation().get(), 2);
        assert_eq!(owner.identity(lineage(2)).unwrap().generation.get(), 1);
        assert_eq!(owner.identity(lineage(3)).unwrap().generation.get(), 1);
    }
}

#[test]
fn remap_admits_peak_and_split_counts_and_rejects_stale_or_foreign_publication() {
    let mut first = owner(100);
    let mut second = owner(101);
    let mut pt = vec![0; 0x8000];
    reserve(&mut first, 2, 1);
    first
        .map(area(2, 0x1000, 0x3000, 1), &mut pt, false)
        .unwrap();
    let before = tree(&first);
    let whole = VirtAddrRange::from_start_size(va(0x1000), 0x3000);
    let middle = VirtAddrRange::from_start_size(va(0x2000), 0x1000);
    let gap = VirtAddrRange::from_start_size(va(0x3000), 0x2000);
    // Staging needs two slots even when just one will remain. With a
    // middle-page withdrawal the source split needs a third at commit.
    for (source, limit) in [(whole, 1), (middle, 2)] {
        assert!(matches!(
            first.prepare_remap(Some(source), None, 1, limit),
            Err(TopologyError::NoMemory)
        ));
    }
    assert!(matches!(
        first.prepare_remap(Some(gap), None, 1, 3),
        Err(TopologyError::Policy(MmError::RangeNotMapped))
    ));
    assert!(matches!(
        first.prepare_remap(Some(whole), Some(middle), 1, 3),
        Err(TopologyError::InvalidInput)
    ));
    let plan = first.prepare_remap(Some(whole), None, 1, 2).unwrap();
    assert_eq!(
        plan.finish(&mut second, RemapCompletion::Committed, |_| panic!(
            "foreign sidecar published"
        )),
        Err(TopologyError::BadState)
    );
    let plan = first.prepare_remap(Some(middle), None, 1, 3).unwrap();
    first.commit_generation(first.next_generation().unwrap());
    assert_eq!(
        plan.finish(&mut first, RemapCompletion::Committed, |_| panic!(
            "stale sidecar published"
        )),
        Err(TopologyError::BadState)
    );
    assert_eq!(tree(&first), before);
    assert_eq!(first.identity(lineage(2)).unwrap().generation.get(), 1);
    assert_eq!(second.generation().get(), 1);
}
