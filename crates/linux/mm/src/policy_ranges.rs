//! Canonical interval ownership for address-space policies, not VMA storage.

use alloc::collections::BTreeMap;
use core::ops::Bound::Excluded;

use crate::UserRange;

/// A union of byte ranges carrying one address-space policy.
///
/// The set owns its canonical, disjoint, non-adjacent intervals and exact
/// covered-byte count. It can represent guard, poison, fork or locked-memory
/// policy without knowing about a VMA, frame, lock or architecture address.
/// All mutations take checked nonempty ranges. The caller serializes changes
/// with its mapping transaction and supplies any required page alignment.
///
/// Point lookup, overlap and full coverage take O(log n). Clipped iteration
/// takes O(log n + k); insertion/removal touch only the k affected records,
/// with O((k + 1) log n) tree work and no temporary allocation. Tree nodes and
/// clones use the embedding allocator's ordinary infallible allocation
/// contract; this is not a fallible VMA publication transaction.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PolicyRangeSet {
    ranges: BTreeMap<usize, usize>,
    bytes: usize,
}

impl PolicyRangeSet {
    /// Creates an empty policy set without allocating.
    pub const fn new() -> Self {
        Self {
            ranges: BTreeMap::new(),
            bytes: 0,
        }
    }

    /// Number of canonical extents, not the number of insertions.
    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    /// Whether the policy covers no bytes.
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Exact union size, maintained during updates in constant time.
    pub const fn covered_bytes(&self) -> usize {
        self.bytes
    }

    /// Removes all policy coverage.
    pub fn clear(&mut self) {
        self.ranges.clear();
        self.bytes = 0;
    }

    /// Ordered immutable coverage. Callers cannot bypass canonicalization.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = UserRange> + '_ {
        self.ranges.iter().map(|(&start, &end)| extent(start, end))
    }

    /// End of the extent containing `address`, with half-open semantics.
    pub fn end_covering(&self, address: usize) -> Option<usize> {
        let (_, &end) = self.ranges.range(..=address).next_back()?;
        (address < end).then_some(end)
    }

    /// First extent start strictly after `address` and strictly below `limit`.
    pub fn next_start(&self, address: usize, limit: usize) -> Option<usize> {
        if address >= limit {
            return None;
        }
        self.ranges
            .range((Excluded(address), Excluded(limit)))
            .next()
            .map(|(&start, _)| start)
    }

    /// Whether at least one byte in `range` has this policy.
    pub fn overlaps(&self, range: UserRange) -> bool {
        self.ranges
            .range(..range.end())
            .next_back()
            .is_some_and(|(_, &end)| end > range.start())
    }

    /// Whether every byte in `range` has this policy.
    pub fn covers(&self, range: UserRange) -> bool {
        self.end_covering(range.start())
            .is_some_and(|end| end >= range.end())
    }

    /// Ordered intersections clipped to `range`, skipping all earlier extents.
    pub fn intersections(&self, range: UserRange) -> impl Iterator<Item = UserRange> + '_ {
        let first = self
            .ranges
            .range(..=range.start())
            .next_back()
            .filter(|&(_, &end)| end > range.start())
            .map_or(range.start(), |(&start, _)| start);
        self.ranges
            .range(first..range.end())
            .map(move |(&start, &end)| extent(start.max(range.start()), end.min(range.end())))
    }

    /// Exact count of covered bytes within the requested range.
    pub fn covered_bytes_in(&self, range: UserRange) -> usize {
        self.intersections(range).map(UserRange::len).sum()
    }

    /// Adds the policy to every byte in `range`, merging touching extents.
    pub fn insert(&mut self, range: UserRange) {
        let mut start = range.start();
        let mut end = range.end();
        if let Some((&left, &right)) = self.ranges.range(..=start).next_back()
            && right >= start
        {
            self.take(left);
            start = left;
            end = end.max(right);
        }
        // Since the stored set is canonical, every following start through
        // the growing endpoint is absorbed, including a touching neighbor.
        while let Some((&left, &right)) = self.ranges.range(start..=end).next() {
            self.take(left);
            end = end.max(right);
        }
        self.put(start, end);
    }

    /// Removes the policy in `range`, preserving both outside edges exactly.
    pub fn remove(&mut self, range: UserRange) {
        let start = range.start();
        let end = range.end();
        if let Some((&left, &right)) = self.ranges.range(..=start).next_back()
            && right > start
        {
            self.take(left);
            if left < start {
                self.put(left, start);
            }
            if right > end {
                self.put(end, right);
                return;
            }
        }
        while let Some((&left, &right)) = self.ranges.range(start..end).next() {
            self.take(left);
            if right > end {
                self.put(end, right);
                break;
            }
        }
    }

    /// Builds the policy post-state for a mapping relocation or duplication.
    ///
    /// Reads from the unchanged source, clears the whole destination, and
    /// translates only the shared-length prefix. Growth never invents policy
    /// beyond that prefix. If `retain_source` is false, the entire source is
    /// cleared too. Source/destination overlap is well-defined because every
    /// copied extent comes from `self`, not from the tentative post-state.
    ///
    /// The caller publishes this owned result only when its corresponding
    /// mapping transaction commits; abandoning it leaves this set unchanged.
    pub fn remapped(&self, source: UserRange, destination: UserRange, retain_source: bool) -> Self {
        let mut next = self.clone();
        if !retain_source {
            next.remove(source);
        }
        next.remove(destination);
        let prefix = extent(
            source.start(),
            source.start() + source.len().min(destination.len()),
        );
        for old in self.intersections(prefix) {
            let start = destination.start() + (old.start() - source.start());
            next.insert(extent(start, start + old.len()));
        }
        next
    }

    fn take(&mut self, start: usize) {
        let end = self
            .ranges
            .remove(&start)
            .expect("selected policy extent exists");
        self.bytes -= end - start;
    }

    fn put(&mut self, start: usize, end: usize) {
        debug_assert!(start < end);
        let previous = self.ranges.insert(start, end);
        debug_assert!(previous.is_none());
        // Disjoint intervals inside [0, usize::MAX) cannot overflow their sum.
        self.bytes += end - start;
    }
}

fn extent(start: usize, end: usize) -> UserRange {
    UserRange::from_bounds(start, end).expect("canonical policy extent is nonempty")
}
