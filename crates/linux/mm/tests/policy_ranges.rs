use tk_linux_mm::{PolicyRangeSet, UserRange};

fn range(start: usize, end: usize) -> UserRange {
    UserRange::from_bounds(start, end).unwrap()
}

fn extents(set: &PolicyRangeSet) -> Vec<(usize, usize)> {
    set.iter().map(|r| (r.start(), r.end())).collect()
}

#[test]
fn insertion_unions_overlap_and_adjacency_without_double_charging() {
    let mut set = PolicyRangeSet::new();
    for (start, end) in [(20, 30), (40, 50), (10, 20), (30, 40), (15, 45)] {
        set.insert(range(start, end));
    }
    assert_eq!(extents(&set), [(10, 50)]);
    assert_eq!(set.covered_bytes(), 40);
    assert_eq!(set.end_covering(9), None);
    assert_eq!(set.end_covering(10), Some(50));
    assert_eq!(set.end_covering(49), Some(50));
    assert_eq!(set.end_covering(50), None);
    assert!(set.covers(range(10, 50)));
    assert!(!set.covers(range(9, 50)));
    assert!(!set.overlaps(range(50, 60)));
}

#[test]
fn removing_a_middle_extent_splits_without_losing_either_edge() {
    let mut set = PolicyRangeSet::new();
    set.insert(range(10, 100));
    set.remove(range(30, 70));
    assert_eq!(extents(&set), [(10, 30), (70, 100)]);
    assert_eq!(set.covered_bytes(), 50);
    assert_eq!(set.covered_bytes_in(range(20, 80)), 20);
    assert_eq!(
        set.intersections(range(20, 80))
            .map(|r| (r.start(), r.end()))
            .collect::<Vec<_>>(),
        [(20, 30), (70, 80)]
    );
    assert_eq!(set.next_start(10, 100), Some(70));
    assert_eq!(set.next_start(30, 70), None);
    assert_eq!(set.next_start(100, 30), None);
    assert!(!set.covers(range(20, 80)));
    assert!(!set.overlaps(range(30, 70)));
    set.remove(range(0, 80));
    assert_eq!(extents(&set), [(80, 100)]);
    set.remove(range(90, 110));
    assert_eq!(extents(&set), [(80, 90)]);
    set.clear();
    assert!(set.is_empty());
    assert_eq!(set.covered_bytes(), 0);
}

#[test]
fn remap_uses_frozen_source_clips_shrink_and_replaces_destination() {
    let mut set = PolicyRangeSet::new();
    for (start, end) in [(8, 16), (24, 40), (80, 120)] {
        set.insert(range(start, end));
    }
    let moved = set.remapped(range(10, 38), range(90, 110), false);
    assert_eq!(extents(&moved), [(8, 10), (38, 40), (80, 96), (104, 120)]);
    assert_eq!(extents(&set), [(8, 16), (24, 40), (80, 120)]);
    let copied = set.remapped(range(10, 38), range(90, 130), true);
    assert_eq!(extents(&copied), [(8, 16), (24, 40), (80, 96), (104, 118)]);
    // Growth does not invent guard/poison policy beyond the copied source.
    assert!(!copied.overlaps(range(118, 130)));
}

#[test]
fn overlapping_remap_observes_source_before_clearing_either_range() {
    let mut set = PolicyRangeSet::new();
    set.insert(range(10, 15));
    set.insert(range(20, 25));
    let moved = set.remapped(range(10, 30), range(12, 32), false);
    assert_eq!(extents(&moved), [(12, 17), (22, 27)]);
}

#[test]
fn maximum_address_and_full_width_accounting_do_not_wrap() {
    let mut set = PolicyRangeSet::new();
    set.insert(range(0, usize::MAX));
    assert_eq!(set.covered_bytes(), usize::MAX);
    set.remove(range(1, usize::MAX - 1));
    assert_eq!(extents(&set), [(0, 1), (usize::MAX - 1, usize::MAX)]);
    assert_eq!(set.covered_bytes(), 2);
    assert_eq!(set.end_covering(usize::MAX), None);
    let moved = set.remapped(range(0, 1), range(usize::MAX - 2, usize::MAX - 1), false);
    assert_eq!(extents(&moved), [(usize::MAX - 2, usize::MAX)]);
}

// Independent byte membership is the oracle: catches off-by-one splits,
// lost prefixes/suffixes, stale totals and accidental overlaps after updates.
#[test]
fn every_small_initial_bitmap_and_update_matches_byte_membership() {
    const N: usize = 8;
    for bits in 0..(1usize << N) {
        let mut original = PolicyRangeSet::new();
        for byte in 0..N {
            if bits & (1 << byte) != 0 {
                original.insert(range(byte, byte + 1));
            }
        }
        for start in 0..N {
            for end in start + 1..=N {
                for insert in [false, true] {
                    let mut set = original.clone();
                    if insert {
                        set.insert(range(start, end));
                    } else {
                        set.remove(range(start, end));
                    }
                    let expected: Vec<bool> = (0..N)
                        .map(|byte| {
                            if (start..end).contains(&byte) {
                                insert
                            } else {
                                bits & (1 << byte) != 0
                            }
                        })
                        .collect();
                    assert_eq!(set.covered_bytes(), expected.iter().filter(|&&b| b).count());
                    let extents = extents(&set);
                    assert!(extents.windows(2).all(|w| w[0].1 < w[1].0));
                    for a in 0..N {
                        assert_eq!(set.end_covering(a).is_some(), expected[a]);
                        for b in a + 1..=N {
                            let count = expected[a..b].iter().filter(|&&v| v).count();
                            assert_eq!(set.covered_bytes_in(range(a, b)), count);
                            assert_eq!(set.overlaps(range(a, b)), count != 0);
                            assert_eq!(set.covers(range(a, b)), count == b - a);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn every_small_remap_matches_frozen_byte_copy_in_both_directions() {
    const N: usize = 6;
    for bits in 0..(1usize << N) {
        let mut original = PolicyRangeSet::new();
        for byte in 0..N {
            if bits & (1 << byte) != 0 {
                original.insert(range(byte, byte + 1));
            }
        }
        for source_start in 0..N {
            for source_end in source_start + 1..=N {
                for destination_start in 0..N {
                    for destination_end in destination_start + 1..=N {
                        for retain_source in [false, true] {
                            let next = original.remapped(
                                range(source_start, source_end),
                                range(destination_start, destination_end),
                                retain_source,
                            );
                            let mut expected: Vec<bool> =
                                (0..N).map(|byte| bits & (1 << byte) != 0).collect();
                            if !retain_source {
                                expected[source_start..source_end].fill(false);
                            }
                            expected[destination_start..destination_end].fill(false);
                            for offset in 0..(source_end - source_start)
                                .min(destination_end - destination_start)
                            {
                                expected[destination_start + offset] =
                                    bits & (1 << (source_start + offset)) != 0;
                            }
                            assert_eq!(
                                next.covered_bytes(),
                                expected.iter().filter(|&&b| b).count()
                            );
                            for byte in 0..N {
                                assert_eq!(next.end_covering(byte).is_some(), expected[byte]);
                                assert_eq!(
                                    original.end_covering(byte).is_some(),
                                    bits & (1 << byte) != 0
                                );
                            }
                            let extents = extents(&next);
                            assert!(extents.windows(2).all(|w| w[0].1 < w[1].0));
                        }
                    }
                }
            }
        }
    }
}
