//! Lineage ownership and staged invalidation over one immutable VMA tree.

use alloc::vec::Vec;

use hashbrown::{HashMap, hash_map::Entry};
use memory_addr::{MemoryAddr, VirtAddr, VirtAddrRange};
use memory_set::{MappingLineage, MemorySet};

use crate::{MappingGeneration, MappingId, MmError};

/// Failures in the personality-owned topology ledger, kept distinct from
/// backend/range-tree failures so adapters preserve their existing errno.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TopologyError {
    NoMemory,
    InvalidInput,
    BadState,
    Policy(MmError),
}
pub type TopologyResult<T = ()> = Result<T, TopologyError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MappingIdentityState {
    pub id: MappingId,
    pub generation: MappingGeneration,
}

/// Bounded, fallibly-grown sidecar for logical mapping identities.
///
/// Mapping lineages are kernel-allocated monotonic values, so they are not an
/// attacker-chosen hash input. Keeping them in a hash index avoids the linear
/// compaction that the old ordered `Vec` paid whenever a mapping was retired,
/// while `reserve_slot` preserves the pre-publication allocation boundary.
#[derive(Debug, Default)]
pub struct MappingIdentityIndex {
    states: HashMap<MappingLineage, MappingIdentityState>,
}

impl MappingIdentityIndex {
    pub fn new() -> Self {
        Self {
            states: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.states.len()
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.states.capacity()
    }

    pub fn try_reserve(&mut self, additional: usize) -> TopologyResult {
        self.states
            .try_reserve(additional)
            .map_err(|_| TopologyError::NoMemory)
    }
    pub fn reserve_slot(&mut self, limit: usize) -> TopologyResult {
        if self.states.len() >= limit {
            return Err(TopologyError::NoMemory);
        }
        self.states
            .try_reserve(1)
            .map_err(|_| TopologyError::NoMemory)
    }

    /// Publishes one identity after `reserve_slot` has admitted its storage.
    pub fn insert_reserved(
        &mut self,
        lineage: MappingLineage,
        state: MappingIdentityState,
    ) -> TopologyResult {
        match self.states.entry(lineage) {
            Entry::Vacant(entry) => {
                entry.insert(state);
                Ok(())
            }
            Entry::Occupied(_) => Err(TopologyError::BadState),
        }
    }

    pub fn get(&self, lineage: MappingLineage) -> Option<MappingIdentityState> {
        self.states.get(&lineage).copied()
    }

    pub fn get_mut(&mut self, lineage: MappingLineage) -> Option<&mut MappingIdentityState> {
        self.states.get_mut(&lineage)
    }

    pub fn remove(&mut self, lineage: MappingLineage) -> Option<MappingIdentityState> {
        self.states.remove(&lineage)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MappingIdentityMutation {
    Advance {
        lineage: MappingLineage,
        generation: MappingGeneration,
    },
    Retire {
        lineage: MappingLineage,
    },
}

impl MappingIdentityMutation {
    pub const fn lineage(self) -> MappingLineage {
        match self {
            Self::Advance { lineage, .. } | Self::Retire { lineage } => lineage,
        }
    }
}

pub fn mapping_identity(
    identities: &MappingIdentityIndex,
    lineage: MappingLineage,
) -> TopologyResult<MappingIdentityState> {
    identities.get(lineage).ok_or(TopologyError::BadState)
}

pub fn lineage_covers_range<B>(
    areas: &MemorySet<B>,
    lineage: MappingLineage,
    mut start: VirtAddr,
    size: usize,
) -> bool
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    if size == 0 {
        return false;
    }
    let Some(end) = start.checked_add(size) else {
        return false;
    };
    while start < end {
        let Some(area) = areas.find(start) else {
            return false;
        };
        if area.start() > start || area.lineage() != lineage {
            return false;
        }
        start = area.end().min(end);
    }
    true
}

pub fn range_is_fully_mapped<B>(areas: &MemorySet<B>, mut start: VirtAddr, size: usize) -> bool
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    if size == 0 {
        return false;
    }
    let Some(end) = start.checked_add(size) else {
        return false;
    };
    while start < end {
        let Some(area) = areas.find(start) else {
            return false;
        };
        if area.start() > start {
            return false;
        }
        start = area.end().min(end);
    }
    true
}

pub fn lineage_is_contained_in_range<B>(
    areas: &MemorySet<B>,
    lineage: MappingLineage,
    start: VirtAddr,
    size: usize,
) -> bool
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    if size == 0 {
        return false;
    }
    let Some(end) = start.checked_add(size) else {
        return false;
    };
    areas
        .iter()
        .all(|area| area.lineage() != lineage || (area.start() >= start && area.end() <= end))
}

pub fn lineage_exactly_covers_range<B>(
    areas: &MemorySet<B>,
    lineage: MappingLineage,
    start: VirtAddr,
    size: usize,
) -> bool
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    lineage_covers_range(areas, lineage, start, size)
        && lineage_is_contained_in_range(areas, lineage, start, size)
}

pub fn range_is_empty<B>(areas: &MemorySet<B>, start: VirtAddr, size: usize) -> bool
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    let Some(range) = VirtAddrRange::try_from_start_size(start, size) else {
        return false;
    };
    !range.is_empty() && !areas.overlaps(range)
}

pub fn range_is_owned_by_lineage<B>(
    areas: &MemorySet<B>,
    lineage: MappingLineage,
    start: VirtAddr,
    size: usize,
) -> bool
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    let Some(end) = start.checked_add(size) else {
        return false;
    };
    size != 0
        && lineage_is_contained_in_range(areas, lineage, start, size)
        && areas
            .iter()
            .all(|area| area.end() <= start || area.start() >= end || area.lineage() == lineage)
}

pub fn normalize_ranges(ranges: &[VirtAddrRange]) -> TopologyResult<Vec<VirtAddrRange>> {
    let mut sorted_ranges = Vec::new();
    sorted_ranges
        .try_reserve(ranges.len())
        .map_err(|_| TopologyError::NoMemory)?;
    sorted_ranges.extend(ranges.iter().copied().filter(|range| !range.is_empty()));
    sorted_ranges.sort_unstable_by_key(|range| range.start);

    let mut normalized_len = 0usize;
    for index in 0..sorted_ranges.len() {
        let range = sorted_ranges[index];
        if normalized_len != 0 {
            let previous = &mut sorted_ranges[normalized_len - 1];
            if range.start <= previous.end {
                if range.end > previous.end {
                    previous.end = range.end;
                }
                continue;
            }
        }
        sorted_ranges[normalized_len] = range;
        normalized_len += 1;
    }
    sorted_ranges.truncate(normalized_len);
    Ok(sorted_ranges)
}

pub fn projected_fragment_count_after_unmaps<B>(
    areas: &MemorySet<B>,
    ranges: &[VirtAddrRange],
) -> TopologyResult<usize>
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    let ranges = normalize_ranges(ranges)?;

    let mut count = 0usize;
    let mut range_index = 0usize;
    for area in areas.iter() {
        while range_index < ranges.len() && ranges[range_index].end <= area.start() {
            range_index += 1;
        }
        let mut cursor = area.start();
        let mut current_range = range_index;
        while let Some(range) = ranges.get(current_range) {
            if range.end <= cursor {
                current_range += 1;
                continue;
            }
            if range.start >= area.end() {
                break;
            }
            if cursor < range.start {
                count = count.checked_add(1).ok_or(TopologyError::NoMemory)?;
            }
            cursor = cursor.max(range.end);
            if cursor >= area.end() {
                break;
            }
            current_range += 1;
        }
        if cursor < area.end() {
            count = count.checked_add(1).ok_or(TopologyError::NoMemory)?;
        }
    }
    Ok(count)
}

pub fn admit_staged_fragments_after_unmaps<B>(
    areas: &MemorySet<B>,
    ranges: &[VirtAddrRange],
    staged_fragments: usize,
    limit: usize,
) -> TopologyResult
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    let remaining = projected_fragment_count_after_unmaps(areas, ranges)?;
    let projected = remaining
        .checked_add(staged_fragments)
        .ok_or(TopologyError::NoMemory)?;
    if areas.len().max(projected) > limit {
        return Err(TopologyError::NoMemory);
    }
    Ok(())
}

pub fn prepare_mapping_generation_advances_for_range<B>(
    areas: &MemorySet<B>,
    identities: &MappingIdentityIndex,
    start: VirtAddr,
    size: usize,
) -> TopologyResult<Vec<MappingIdentityMutation>>
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    if size == 0 {
        return Ok(Vec::new());
    }
    let end = start.checked_add(size).ok_or(TopologyError::InvalidInput)?;
    let mut lineages = Vec::new();
    lineages
        .try_reserve(areas.len())
        .map_err(|_| TopologyError::NoMemory)?;
    for area in areas.iter_overlapping(VirtAddrRange::new(start, end)) {
        lineages.push(area.lineage());
    }
    lineages.sort_unstable();
    lineages.dedup();

    let mut mutations = Vec::new();
    mutations
        .try_reserve(lineages.len())
        .map_err(|_| TopologyError::NoMemory)?;
    for lineage in lineages {
        let generation = mapping_identity(identities, lineage)?
            .generation
            .next()
            .map_err(TopologyError::Policy)?;
        mutations.push(MappingIdentityMutation::Advance {
            lineage,
            generation,
        });
    }
    Ok(mutations)
}

pub fn area_is_fully_covered_by_ranges(
    start: VirtAddr,
    end: VirtAddr,
    ranges: &[VirtAddrRange],
    range_index: &mut usize,
) -> (bool, bool) {
    while *range_index < ranges.len() && ranges[*range_index].end <= start {
        *range_index += 1;
    }

    let mut cursor = start;
    let mut affected = false;
    let mut current_range = *range_index;
    while let Some(range) = ranges.get(current_range) {
        if range.end <= cursor {
            current_range += 1;
            continue;
        }
        if range.start >= end {
            break;
        }
        affected = true;
        if range.start > cursor {
            break;
        }
        cursor = cursor.max(range.end.min(end));
        if cursor >= end {
            break;
        }
        current_range += 1;
    }
    (affected, affected && cursor >= end)
}

#[derive(Clone, Copy, Default)]
pub struct UnmapLineageCoverage {
    pub survives: bool,
}

pub fn prepare_unmap_mapping_mutations<B>(
    areas: &MemorySet<B>,
    identities: &MappingIdentityIndex,
    start: VirtAddr,
    size: usize,
) -> TopologyResult<Vec<MappingIdentityMutation>>
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    if size == 0 {
        return Ok(Vec::new());
    }
    let end = start.checked_add(size).ok_or(TopologyError::InvalidInput)?;
    prepare_unmap_mapping_mutations_for_ranges(areas, identities, &[VirtAddrRange::new(start, end)])
}

pub fn prepare_unmap_mapping_mutations_for_ranges<B>(
    areas: &MemorySet<B>,
    identities: &MappingIdentityIndex,
    ranges: &[VirtAddrRange],
) -> TopologyResult<Vec<MappingIdentityMutation>>
where
    B: memory_set::MappingBackend<Addr = VirtAddr>,
{
    let ranges = normalize_ranges(ranges)?;
    if ranges.is_empty() {
        return Ok(Vec::new());
    }

    let mut coverage = HashMap::<MappingLineage, UnmapLineageCoverage>::new();
    coverage
        .try_reserve(ranges.len().min(areas.len()))
        .map_err(|_| TopologyError::NoMemory)?;
    let mut range_index = 0usize;
    for area in areas.iter() {
        let (affected, _) =
            area_is_fully_covered_by_ranges(area.start(), area.end(), &ranges, &mut range_index);
        if affected && !coverage.contains_key(&area.lineage()) {
            coverage
                .try_reserve(1)
                .map_err(|_| TopologyError::NoMemory)?;
            coverage.insert(area.lineage(), UnmapLineageCoverage::default());
        }
    }

    // The first sweep discovers only affected lineages. A second linear sweep
    // determines whether any fragment of those lineages survives, including a
    // fragment outside the first/last invalidation range. This replaces the
    // old full-VMA coverage allocation and lineage sort without reintroducing
    // a VMA-by-range nested scan.
    range_index = 0;
    for area in areas.iter() {
        let (_, fully_covered) =
            area_is_fully_covered_by_ranges(area.start(), area.end(), &ranges, &mut range_index);
        if let Some(entry) = coverage.get_mut(&area.lineage()) {
            entry.survives |= !fully_covered;
        }
    }

    let mut mutations = Vec::new();
    mutations
        .try_reserve(coverage.len())
        .map_err(|_| TopologyError::NoMemory)?;
    for (lineage, entry) in coverage {
        let identity = mapping_identity(identities, lineage)?;
        if entry.survives {
            let generation = identity.generation.next().map_err(TopologyError::Policy)?;
            mutations.push(MappingIdentityMutation::Advance {
                lineage,
                generation,
            });
        } else {
            mutations.push(MappingIdentityMutation::Retire { lineage });
        }
    }
    mutations.sort_unstable_by_key(|mutation| mutation.lineage());
    Ok(mutations)
}

pub fn commit_mapping_identity_mutations(
    identities: &mut MappingIdentityIndex,
    mutations: &[MappingIdentityMutation],
) {
    for mutation in mutations.iter().copied() {
        match mutation {
            MappingIdentityMutation::Advance {
                lineage,
                generation,
            } => {
                identities
                    .get_mut(lineage)
                    .expect("prepared mapping lineage disappeared before commit")
                    .generation = generation;
            }
            MappingIdentityMutation::Retire { lineage } => {
                identities
                    .remove(lineage)
                    .expect("prepared mapping lineage disappeared before commit");
            }
        }
    }
}
