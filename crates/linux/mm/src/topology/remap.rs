//! A remap may replace a destination before it can withdraw the source.
//! Prepare both ledger outcomes from the same still-intact topology.

use alloc::vec::Vec;

use super::{
    MappingBackend, MappingGeneration, MappingId, MappingIdentityMutation, MappingTopology,
    MmError, TopologyError, TopologyResult, VirtAddr, VirtAddrRange,
    commit_mapping_identity_mutations, prepare_unmap_mapping_mutations_for_ranges,
    projected_fragment_count_after_unmaps, range_is_fully_mapped,
};

/// Result of staging the fresh mapping and, for a move, withdrawing its
/// source. Rollback here only removes staged fragments; it cannot restore
/// a destination already withdrawn by a fixed remap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemapCompletion {
    Committed,
    RolledBack,
    RollbackFailed,
}

/// The same externally visible effect must be used for sidecar publication,
/// lineage retirement and reporting a failed operation to the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemapOutcome {
    Preserved,
    DestructiveFailure,
    Committed,
}

/// Single-use publication authority for a remap under external serialization.
/// Drop before destination withdrawal aborts the operation without publication.
#[must_use]
pub struct PreparedTopologyRemap {
    owner: MappingId,
    next_generation: MappingGeneration,
    destination: Vec<MappingIdentityMutation>,
    moved: Option<Vec<MappingIdentityMutation>>,
}

impl<B: MappingBackend<Addr = VirtAddr>> MappingTopology<B> {
    /// Admit both the peak staged VMA count and the final count, which can
    /// grow again when a move splits its source. A duplicate withdraws no
    /// source; a non-fixed remap withdraws no destination. The adapter checks
    /// geometry and permissions for the mappings it intends to install.
    pub fn prepare_remap(
        &self,
        source_to_remove: Option<VirtAddrRange>,
        destination_to_remove: Option<VirtAddrRange>,
        staged_fragments: usize,
        fragment_limit: usize,
    ) -> TopologyResult<PreparedTopologyRemap> {
        if staged_fragments == 0 || destination_to_remove.is_some_and(|r| r.is_empty()) {
            return Err(TopologyError::InvalidInput);
        }
        if let Some(source) = source_to_remove {
            if source.is_empty() || destination_to_remove.is_some_and(|r| source.overlaps(r)) {
                return Err(TopologyError::InvalidInput);
            }
            if !range_is_fully_mapped(&self.areas, source.start, source.end - source.start) {
                return Err(TopologyError::Policy(MmError::RangeNotMapped));
            }
        }

        let destination_ranges = destination_to_remove.as_slice();
        let prepare = |ranges: &[VirtAddrRange]| {
            prepare_unmap_mapping_mutations_for_ranges(&self.areas, &self.identities, ranges)
        };
        let destination = prepare(destination_ranges)?;
        let admit = |ranges: &[VirtAddrRange]| {
            let remaining = projected_fragment_count_after_unmaps(&self.areas, ranges)?;
            let projected = remaining
                .checked_add(staged_fragments)
                .ok_or(TopologyError::NoMemory)?;
            if self.areas.len().max(projected) > fragment_limit {
                return Err(TopologyError::NoMemory);
            }
            Ok(())
        };
        admit(destination_ranges)?;
        let moved = if let Some(source) = source_to_remove {
            // A single lineage can span both withdrawals. Two independent
            // advances would keep a dead identity or advance a survivor twice.
            let withdrawals: &[VirtAddrRange] = match destination_to_remove {
                Some(destination) => &[destination, source],
                None => &[source],
            };
            let changes = prepare(withdrawals)?;
            admit(withdrawals)?;
            Some(changes)
        } else {
            None
        };
        Ok(PreparedTopologyRemap {
            owner: self.id,
            next_generation: self.next_generation().map_err(TopologyError::Policy)?,
            destination,
            moved,
        })
    }
}

impl PreparedTopologyRemap {
    /// After destination withdrawal, resolve exactly once, including on
    /// staging failure. Publish coupled sidecars before advancing the ledger.
    /// No allocation is needed after the adapter has mutated the tree.
    pub fn finish<B: MappingBackend<Addr = VirtAddr>>(
        self,
        owner: &mut MappingTopology<B>,
        completion: RemapCompletion,
        publish: impl FnOnce(RemapOutcome),
    ) -> TopologyResult<RemapOutcome> {
        if self.owner != owner.id || owner.next_generation() != Ok(self.next_generation) {
            return Err(TopologyError::BadState);
        }
        let outcome = match completion {
            RemapCompletion::Committed => RemapOutcome::Committed,
            RemapCompletion::RolledBack if self.destination.is_empty() => RemapOutcome::Preserved,
            RemapCompletion::RolledBack | RemapCompletion::RollbackFailed => {
                RemapOutcome::DestructiveFailure
            }
        };
        publish(outcome);
        if outcome != RemapOutcome::Preserved {
            let changes = if outcome == RemapOutcome::Committed {
                self.moved.as_ref().unwrap_or(&self.destination)
            } else {
                &self.destination
            };
            commit_mapping_identity_mutations(&mut owner.identities, changes);
            owner.commit_generation(self.next_generation);
        }
        Ok(outcome)
    }
}
