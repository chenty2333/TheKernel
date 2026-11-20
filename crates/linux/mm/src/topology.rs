//! Address-space VMA topology and logical mapping ownership.
//!
//! `MappingTopology` is the sole mutable owner of the generic range tree and
//! its Linux identity ledger. Backends and page tables remain supplied by the
//! embedding kernel. Read views never grant a mutable ledger or tree handle;
//! mutations use named operations and prepared/rollback owners below.

use alloc::vec::Vec;

use memory_addr::{VirtAddr, VirtAddrRange};
use memory_set::{
    CommittedFixedReplacement, CommittedMetadataUpdate, DeferredUnmapBackend,
    FixedReplacementRetirement, FixedReplacementRollbackRetirement, MappingBackend, MappingError,
    MappingLineage, MappingResult, MemoryArea, MemorySet, MetadataUpdateError,
    PreparedFixedReplacement, PreparedMetadataUpdate, UnmapRetirement,
};

use crate::{MappingGeneration, MappingId, MmError};

mod ledger;
pub use ledger::{
    MappingIdentityIndex, MappingIdentityMutation, MappingIdentityState, TopologyError,
    TopologyResult, admit_staged_fragments_after_unmaps, commit_mapping_identity_mutations,
    lineage_covers_range, lineage_exactly_covers_range, lineage_is_contained_in_range,
    mapping_identity, normalize_ranges, prepare_mapping_generation_advances_for_range,
    prepare_unmap_mapping_mutations, prepare_unmap_mapping_mutations_for_ranges,
    projected_fragment_count_after_unmaps, range_is_empty, range_is_fully_mapped,
    range_is_owned_by_lineage,
};

/// Sole owner of one address-space mapping tree, its logical identities and
/// topology generation. Physical backing and page-table lifetime are supplied
/// through `B`; the personality never acquires a task or platform handle.
pub struct MappingTopology<B: MappingBackend<Addr = VirtAddr>> {
    areas: MemorySet<B>,
    identities: MappingIdentityIndex,
    id: MappingId,
    generation: MappingGeneration,
}

impl<B: MappingBackend<Addr = VirtAddr>> MappingTopology<B> {
    pub fn new(id: MappingId, generation: MappingGeneration) -> Self {
        Self {
            areas: MemorySet::new(),
            identities: MappingIdentityIndex::new(),
            id,
            generation,
        }
    }

    pub fn tree(&self) -> &MemorySet<B> {
        &self.areas
    }
    pub fn identities(&self) -> &MappingIdentityIndex {
        &self.identities
    }
    pub const fn id(&self) -> MappingId {
        self.id
    }
    pub const fn generation(&self) -> MappingGeneration {
        self.generation
    }
    pub fn next_generation(&self) -> Result<MappingGeneration, MmError> {
        self.generation.next()
    }
    pub fn commit_generation(&mut self, generation: MappingGeneration) {
        self.generation = generation;
    }

    /// Reserve identity storage before the caller allocates a global ID. This
    /// is admission only: dropping the caller's request cannot publish a VMA.
    pub fn reserve_identity_slot(&mut self, limit: usize) -> TopologyResult {
        self.identities.reserve_slot(limit)
    }
    pub fn insert_reserved_identity(
        &mut self,
        lineage: MappingLineage,
        state: MappingIdentityState,
    ) -> TopologyResult {
        if lineage.get() != state.id.get() || state.id == self.id {
            return Err(TopologyError::BadState);
        }
        self.identities.insert_reserved(lineage, state)
    }
    /// Abort a prepared lineage only if no committed or rollback VMA uses it.
    pub fn remove_identity_if_unused(&mut self, lineage: MappingLineage) -> bool {
        if self.areas.iter().any(|area| area.lineage() == lineage) {
            return false;
        }
        self.identities.remove(lineage).is_some()
    }
    pub fn identity(&self, lineage: MappingLineage) -> TopologyResult<MappingIdentityState> {
        mapping_identity(&self.identities, lineage)
    }
    pub fn commit_mapping_generation(
        &mut self,
        lineage: MappingLineage,
        generation: MappingGeneration,
    ) {
        self.identities
            .get_mut(lineage)
            .expect("existing mapping lineage disappeared")
            .generation = generation;
    }
    pub fn empty_changes(&self) -> PreparedMappingChanges {
        PreparedMappingChanges {
            owner: self.id,
            advance_range: None,
            mutations: Vec::new(),
        }
    }
    pub fn prepare_generation_advances(
        &self,
        start: VirtAddr,
        size: usize,
    ) -> TopologyResult<PreparedMappingChanges> {
        Ok(PreparedMappingChanges {
            owner: self.id,
            advance_range: Some((start, size)),
            mutations: prepare_mapping_generation_advances_for_range(
                &self.areas,
                &self.identities,
                start,
                size,
            )?,
        })
    }
    pub fn prepare_unmap(
        &self,
        start: VirtAddr,
        size: usize,
    ) -> TopologyResult<PreparedMappingChanges> {
        Ok(PreparedMappingChanges {
            owner: self.id,
            advance_range: None,
            mutations: prepare_unmap_mapping_mutations(&self.areas, &self.identities, start, size)?,
        })
    }
    pub fn prepare_unmap_ranges(
        &self,
        ranges: &[VirtAddrRange],
    ) -> TopologyResult<PreparedMappingChanges> {
        Ok(PreparedMappingChanges {
            owner: self.id,
            advance_range: None,
            mutations: prepare_unmap_mapping_mutations_for_ranges(
                &self.areas,
                &self.identities,
                ranges,
            )?,
        })
    }
    pub fn commit_identity_mutations(
        &mut self,
        changes: &PreparedMappingChanges,
    ) -> TopologyResult {
        if changes.owner != self.id {
            return Err(TopologyError::BadState);
        }
        commit_mapping_identity_mutations(&mut self.identities, &changes.mutations);
        Ok(())
    }
    /// Retire the ledger only after all VMA owners have been withdrawn.
    pub fn clear_retired_identities(&mut self) {
        assert!(
            self.areas.is_empty(),
            "mapping identities outlive their VMA tree"
        );
        self.identities = MappingIdentityIndex::new();
    }

    /// Installing a fragment requires an admitted identity; callers cannot
    /// publish a tree node first and forget to attach its lineage afterward.
    pub fn map(
        &mut self,
        area: MemoryArea<B>,
        page_table: &mut B::PageTable,
        unmap_overlap: bool,
    ) -> MappingResult {
        self.map_with_limit(area, page_table, unmap_overlap, usize::MAX)
    }
    pub fn map_with_limit(
        &mut self,
        area: MemoryArea<B>,
        page_table: &mut B::PageTable,
        unmap_overlap: bool,
        max_areas: usize,
    ) -> MappingResult {
        if self.identities.get(area.lineage()).is_none() {
            return Err(MappingError::BadState);
        }
        self.areas
            .map_with_limit(area, page_table, unmap_overlap, max_areas)
    }
    pub fn protect_with_limit(
        &mut self,
        start: VirtAddr,
        size: usize,
        flags: impl Fn(VirtAddr, B::Flags) -> Option<B::Flags>,
        page_table: &mut B::PageTable,
        max_areas: usize,
    ) -> MappingResult {
        self.areas
            .protect_with_limit(start, size, flags, page_table, max_areas)
    }
    pub fn preflight_unmap(
        &self,
        start: VirtAddr,
        size: usize,
        page_table: &B::PageTable,
    ) -> MappingResult {
        self.areas.preflight_unmap(start, size, page_table)
    }
    /// Metadata updates retain every lineage. The underlying prepared token
    /// owns the exact old tree and restores it automatically on abort.
    pub fn prepare_metadata_update_with_limit(
        &self,
        start: VirtAddr,
        size: usize,
        should_update: impl Fn(&B) -> bool,
        update: impl Fn(&mut B),
        max_areas: usize,
    ) -> MappingResult<PreparedTopologyMetadata<B>> {
        self.areas
            .prepare_metadata_update_with_limit(start, size, should_update, update, max_areas)
            .map(|inner| PreparedTopologyMetadata {
                owner: self.id,
                inner,
            })
    }
    pub fn prepare_matching_metadata_update_with_limit(
        &self,
        should_update: impl Fn(&B) -> bool,
        update: impl Fn(&mut B),
        max_areas: usize,
    ) -> MappingResult<PreparedTopologyMetadata<B>> {
        self.areas
            .prepare_matching_metadata_update_with_limit(should_update, update, max_areas)
            .map(|inner| PreparedTopologyMetadata {
                owner: self.id,
                inner,
            })
    }
    pub fn update_metadata_with_limit(
        &mut self,
        start: VirtAddr,
        size: usize,
        should_update: impl Fn(&B) -> bool,
        update: impl Fn(&mut B),
        max_areas: usize,
    ) -> Result<(), MetadataUpdateError> {
        self.areas
            .update_metadata_with_limit(start, size, should_update, update, max_areas)
    }

    pub fn prepare_protect<'a>(
        &'a mut self,
        page_table: &'a mut B::PageTable,
        start: VirtAddr,
        end: VirtAddr,
        ranges: Vec<PreparedProtectRange<VirtAddr, B::Flags>>,
        max_areas: usize,
        mutations: PreparedMappingChanges,
        next_generation: MappingGeneration,
    ) -> TopologyResult<PreparedTopologyProtect<'a, B>> {
        if mutations.owner != self.id
            || end <= start
            || mutations.advance_range != Some((start, end - start))
            || self.generation.next().map_err(TopologyError::Policy)? != next_generation
        {
            return Err(TopologyError::BadState);
        }
        let mut cursor = start;
        for range in &ranges {
            if range.start != cursor || range.end <= range.start || range.end > end {
                return Err(TopologyError::InvalidInput);
            }
            cursor = range.end;
        }
        if cursor != end {
            return Err(TopologyError::InvalidInput);
        }
        Ok(PreparedTopologyProtect {
            owner: self,
            page_table,
            start,
            end,
            ranges,
            max_areas,
            mutations,
            next_generation,
        })
    }
}

impl<B: DeferredUnmapBackend<Addr = VirtAddr>> MappingTopology<B> {
    /// Withdraw the tree/PTE ownership but retain lineage state while the
    /// caller performs TLB grace and any remap rollback. The caller then
    /// consumes its prepared identity mutation list on this same owner.
    pub fn unmap_deferred_with_limit(
        &mut self,
        start: VirtAddr,
        size: usize,
        page_table: &mut B::PageTable,
        max_areas: usize,
    ) -> MappingResult<UnmapRetirement<B>> {
        self.areas
            .unmap_deferred_with_limit(start, size, page_table, max_areas)
    }
    pub fn unmap_selected_deferred_with_limit(
        &mut self,
        selected: &[VirtAddr],
        should_unmap: impl Fn(&B) -> bool,
        page_table: &mut B::PageTable,
        max_areas: usize,
    ) -> MappingResult<UnmapRetirement<B>> {
        self.areas
            .unmap_selected_deferred_with_limit(selected, should_unmap, page_table, max_areas)
    }
    pub fn clear_deferred(
        &mut self,
        page_table: &mut B::PageTable,
    ) -> MappingResult<UnmapRetirement<B>> {
        self.areas.clear_deferred(page_table)
    }
    pub fn prepare_fixed_replacement_with_limit(
        &self,
        replacement: MemoryArea<B>,
        page_table: &B::PageTable,
        max_areas: usize,
    ) -> MappingResult<PreparedTopologyReplacement<B>> {
        if self.identities.get(replacement.lineage()).is_none() {
            return Err(MappingError::BadState);
        }
        self.areas
            .prepare_fixed_replacement_with_limit(replacement, page_table, max_areas)
            .map(|inner| PreparedTopologyReplacement {
                owner: self.id,
                inner,
            })
    }
    pub fn commit_prepared_fixed_replacement(
        &mut self,
        prepared: PreparedTopologyReplacement<B>,
        page_table: &mut B::PageTable,
    ) -> MappingResult<CommittedTopologyReplacement<B>> {
        if prepared.owner != self.id {
            return Err(MappingError::BadState);
        }
        self.areas
            .commit_prepared_fixed_replacement(prepared.inner, page_table)
            .map(|inner| CommittedTopologyReplacement {
                owner: self.id,
                inner,
            })
    }
}

/// A prepared metadata tree. No writable tree reference escapes the owner.
#[must_use]
pub struct PreparedTopologyMetadata<B: MappingBackend<Addr = VirtAddr>> {
    owner: MappingId,
    inner: PreparedMetadataUpdate<B>,
}
impl<B: MappingBackend<Addr = VirtAddr>> PreparedTopologyMetadata<B> {
    pub fn changed(&self) -> bool {
        self.inner.changed()
    }
    pub fn commit(
        self,
        owner: &mut MappingTopology<B>,
    ) -> MappingResult<CommittedMetadataUpdate<'_, B>> {
        if self.owner != owner.id {
            return Err(MappingError::BadState);
        }
        self.inner.commit(&mut owner.areas)
    }
}

#[must_use]
pub struct PreparedTopologyReplacement<B: DeferredUnmapBackend<Addr = VirtAddr>> {
    owner: MappingId,
    inner: PreparedFixedReplacement<B>,
}
#[must_use]
pub struct CommittedTopologyReplacement<B: DeferredUnmapBackend<Addr = VirtAddr>> {
    owner: MappingId,
    inner: CommittedFixedReplacement<B>,
}
impl<B: DeferredUnmapBackend<Addr = VirtAddr>> CommittedTopologyReplacement<B> {
    /// A wrong destination is rejected before touching either owner's PTEs;
    /// the retained token can still be used with its originating owner.
    pub fn install(
        &mut self,
        owner: &mut MappingTopology<B>,
        page_table: &mut B::PageTable,
    ) -> MappingResult {
        if self.owner != owner.id {
            return Err(MappingError::BadState);
        }
        self.inner.install(&mut owner.areas, page_table);
        Ok(())
    }
    pub fn finish(self) -> FixedReplacementRetirement<B> {
        self.inner.finish()
    }
    pub fn rollback(
        self,
        owner: &mut MappingTopology<B>,
        page_table: &mut B::PageTable,
    ) -> Result<FixedReplacementRollbackRetirement<B>, (MappingError, Self)> {
        if self.owner != owner.id {
            return Err((MappingError::BadState, self));
        }
        Ok(self.inner.rollback(&mut owner.areas, page_table))
    }
}

/// An admitted protection segment; the embedding kernel owns its permission
/// policy and supplies the complete, disjoint covering sequence.
#[derive(Clone, Copy)]
pub struct PreparedProtectRange<A, F> {
    pub start: A,
    pub end: A,
    pub flags: F,
}

/// Linear owner of a protection and its lineage/topology publication. Drop
/// before commit changes nothing. Failed tree mutation leaves the ledger old.
#[must_use]
pub struct PreparedTopologyProtect<'a, B: MappingBackend<Addr = VirtAddr>> {
    owner: &'a mut MappingTopology<B>,
    page_table: &'a mut B::PageTable,
    start: VirtAddr,
    end: VirtAddr,
    ranges: Vec<PreparedProtectRange<VirtAddr, B::Flags>>,
    max_areas: usize,
    mutations: PreparedMappingChanges,
    next_generation: MappingGeneration,
}
impl<'a, B: MappingBackend<Addr = VirtAddr>> PreparedTopologyProtect<'a, B> {
    pub fn segments(
        &self,
    ) -> impl Iterator<Item = (&MemoryArea<B>, VirtAddr, VirtAddr, B::Flags)> + '_ {
        self.owner.areas.iter().filter_map(move |area| {
            let start = area.start().max(self.start);
            let end = area.end().min(self.end);
            (start < end).then(|| {
                (
                    area,
                    start,
                    end,
                    self.ranges
                        .iter()
                        .find(|r| r.start <= start && start < r.end)
                        .expect("prepared protection ranges cover every affected VMA")
                        .flags,
                )
            })
        })
    }
    pub fn commit(self) -> MappingResult<&'a MemorySet<B>> {
        self.commit_after((), || {}, |_, ()| {})
    }
    pub fn range(&self) -> VirtAddrRange {
        VirtAddrRange::new(self.start, self.end)
    }
    pub fn page_table(&mut self) -> &mut B::PageTable {
        self.page_table
    }
    /// Synchronization runs after the PTE attempt, including failure. On
    /// success the callback may publish coupled sidecars before the component
    /// commits identity generations, preserving the embedding transaction order.
    pub fn commit_after<S>(
        self,
        sidecar: S,
        synchronize: impl FnOnce(),
        publish: impl FnOnce(&MemorySet<B>, S),
    ) -> MappingResult<&'a MemorySet<B>> {
        let Self {
            owner,
            page_table,
            start,
            end,
            ranges,
            max_areas,
            mutations,
            next_generation,
        } = self;
        let result = owner.areas.protect_with_limit(
            start,
            end - start,
            |address, _| {
                Some(
                    ranges
                        .iter()
                        .find(|r| r.start <= address && address < r.end)
                        .expect("prepared protection ranges cover every affected VMA")
                        .flags,
                )
            },
            page_table,
            max_areas,
        );
        synchronize();
        result?;
        publish(&owner.areas, sidecar);
        owner
            .commit_identity_mutations(&mutations)
            .expect("protection guard retains its originating topology");
        owner.commit_generation(next_generation);
        Ok(&owner.areas)
    }
}

/// A component-owned lineage transition. Dropping before commit leaves the
/// ledger untouched; the embedding transaction chooses its outcome only
/// after tree publication or exact rollback has settled.
#[must_use]
pub struct PreparedMappingChanges {
    owner: MappingId,
    advance_range: Option<(VirtAddr, usize)>,
    mutations: Vec<MappingIdentityMutation>,
}
impl PreparedMappingChanges {
    pub fn is_empty(&self) -> bool {
        self.mutations.is_empty()
    }
}
