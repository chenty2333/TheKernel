use tk_linux_pseudofs::{
    inventory::{
        BlockStat, FilesystemType, SWAPS_HEADER, SwapEntry, push_diskstats_row, push_swap_row,
        render_block_stat, render_filesystems,
    },
    memory::{
        HugePagePool, MeminfoSnapshot, VmstatSnapshot, render_hugetlb_meminfo, render_meminfo,
        render_vmstat,
    },
    sysfs::{parse_bounded_u32, parse_decimal, parse_flag, render_flag},
    task_memory::{
        HugePageAdvice, MemSizeStats, PageKind, ResidentLeaf, Statm, TaskMemSnapshot, VmaFlags,
        push_smap_record, push_smaps_rollup, render_statm, render_task_mem, render_vm_flags,
    },
};

#[test]
fn meminfo_places_hugetlb_rows_between_gpu_and_direct_map_with_original_widths() {
    let default = HugePagePool {
        size_kb: 2048,
        total: 3,
        free: 2,
        reserved: 1,
        surplus: 1,
    };
    let other = HugePagePool {
        size_kb: 1_048_576,
        total: 1,
        ..HugePagePool::default()
    };
    let values = MeminfoSnapshot {
        dirty_kb: 12,
        slab_kb: 3000,
        ..MeminfoSnapshot::default()
    };
    let text = render_meminfo(&values, default, &[other]);
    assert!(text.contains("\nDirty:                12 kB\n"));
    assert!(text.contains("\nSUnreclaim:         3000 kB\n"));
    assert!(text.ends_with(concat!(
        "GPUReclaim:            0 kB\n",
        "HugePages_Total:       3\n",
        "HugePages_Free:        2\n",
        "HugePages_Rsvd:        1\n",
        "HugePages_Surp:        1\n",
        "Hugepagesize:       2048 kB\n",
        "Hugetlb:         1054720 kB\n",
        "DirectMap4k:           0 kB\n",
        "DirectMap2M:           0 kB\n",
    )));
    assert_eq!(
        render_hugetlb_meminfo(
            HugePagePool {
                size_kb: 2048,
                ..HugePagePool::default()
            },
            &[]
        ),
        concat!(
            "HugePages_Total:       0\n",
            "HugePages_Free:        0\n",
            "HugePages_Rsvd:        0\n",
            "HugePages_Surp:        0\n",
            "Hugepagesize:       2048 kB\n",
            "Hugetlb:               0 kB\n",
        )
    );
}

#[test]
fn vmstat_uses_supplied_reclaim_observations_and_two_column_rows() {
    let text = render_vmstat(&VmstatSnapshot {
        dirty_pages: 7,
        writeback_pages: 2,
        inactive_anon: 16,
        active_anon: 8,
        direct_scanned: 50,
        direct_reclaimed: 20,
        background_scanned: 80,
        background_reclaimed: 70,
        ..VmstatSnapshot::default()
    });
    assert!(text.contains("\nnr_zone_write_pending 9\n"));
    assert!(text.contains("\nnr_inactive_anon 16\nnr_active_anon 8\n"));
    assert!(text.contains("\npgsteal_kswapd 70\npgsteal_direct 20\n"));
    assert!(text.contains("\npgscan_kswapd 80\npgscan_direct 50\n"));
    assert!(text.ends_with("thp_swpout_fallback 0\nnr_unstable 0\n"));
    assert!(text.lines().all(|row| {
        row.split_once(' ')
            .is_some_and(|(_, value)| value.parse::<u64>().is_ok())
    }));
}

#[test]
fn statm_and_task_memory_status_keep_linux_units_and_legacy_zeroes() {
    assert_eq!(
        render_statm(&Statm {
            size: 100,
            resident: 50,
            shared: 10,
            text: 2,
            data_stack: 30
        }),
        "100 50 10 2 0 30 0\n"
    );
    assert_eq!(render_statm(&Statm::default()), "0 0 0 0 0 0 0\n");
    let text = render_task_mem(&TaskMemSnapshot {
        peak_vm_kb: 999_999_999,
        vm_kb: 16,
        peak_rss_kb: 12,
        rss_kb: 8,
        anon_kb: 8,
        ..TaskMemSnapshot::default()
    });
    assert_eq!(
        text,
        concat!(
            "VmPeak:\t999999999 kB\n",
            "VmSize:\t      16 kB\n",
            "VmLck:\t       0 kB\n",
            "VmPin:\t       0 kB\n",
            "VmHWM:\t      12 kB\n",
            "VmRSS:\t       8 kB\n",
            "RssAnon:\t       8 kB\n",
            "RssFile:\t       0 kB\n",
            "RssShmem:\t       0 kB\n",
            "VmData:\t       0 kB\n",
            "VmStk:\t       0 kB\n",
            "VmExe:\t       0 kB\n",
            "VmLib:\t       0 kB\n",
            "VmPTE:\t       0 kB\n",
            "VmSwap:\t       0 kB\n",
            "HugetlbPages:\t       0 kB\n",
        )
    );
}

#[test]
fn smaps_and_rollup_keep_different_field_sets_and_pad_the_rollup_path() {
    let mut stats = MemSizeStats::default();
    stats.add_leaf(ResidentLeaf {
        kind: PageKind::Anon,
        bytes: 4096,
        owners: 2,
        shared_vma: false,
        huge: false,
    });
    let mut full = String::new();
    let flags = render_vm_flags(&VmaFlags {
        read: true,
        write: true,
        locked: true,
        wipe_on_fork: true,
        dontdump: true,
        hugepage_advice: HugePageAdvice::NoHuge,
        ..VmaFlags::default()
    });
    push_smap_record(&mut full, 32768, &stats, false, &flags);
    assert!(full.starts_with(
        "Size:                 32 kB\nKernelPageSize:        4 kB\nMMUPageSize:           4 \
         kB\nRss:                   4 kB\nPss:                   2 kB\n"
    ));
    assert!(!full.contains("Pss_Anon:"));
    assert!(full.ends_with("THPeligible:           0\nVmFlags: rd wr mr mw lo ac wf dd nh \n"));

    let mut rollup = String::new();
    push_smaps_rollup(&mut rollup, 0x40_0000, 0x40_9000, &stats);
    assert!(rollup.starts_with("00400000-00409000 ---p 00000000 00:00 0 "));
    assert_eq!(rollup.find("[rollup]"), Some(72));
    assert!(rollup.contains(
        "\nPss_Anon:              2 kB\nPss_File:              0 kB\nPss_Shmem:             0 kB\n"
    ));
    assert!(!rollup.contains("VmFlags:"));
}

#[test]
fn inventory_rows_keep_prefixes_and_preserve_raw_swap_paths() {
    assert_eq!(
        render_filesystems([
            FilesystemType {
                name: "proc",
                requires_device: false
            },
            FilesystemType {
                name: "ext4",
                requires_device: true
            },
        ]),
        "nodev\tproc\n\text4\n"
    );
    assert_eq!(render_filesystems([]), "");

    let mut bytes = SWAPS_HEADER.to_vec();
    push_swap_row(
        &mut bytes,
        SwapEntry {
            path: b"/swap \t\n\\\xff",
            size_kb: 10_000_000,
            used_kb: 999,
            priority: -1,
        },
    );
    assert_eq!(
        &bytes[SWAPS_HEADER.len()..],
        b"/swap\\040\\011\\012\\134\xff                  file\t\t10000000\t999\t\t-1\n"
    );
    let mut wide = Vec::new();
    push_swap_row(
        &mut wide,
        SwapEntry {
            path: &[b'x'; 40],
            size_kb: 0,
            used_kb: 0,
            priority: 0,
        },
    );
    assert_eq!(&wide[40..], b" file\t\t0\t\t0\t\t0\n");
}

#[test]
fn block_stat_and_diskstats_share_the_unpadded_seventeen_counters() {
    let stat = BlockStat {
        fields: core::array::from_fn(|index| index as u64),
    };
    assert_eq!(
        render_block_stat(stat),
        "0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"
    );
    let mut rows = String::new();
    push_diskstats_row(&mut rows, 8, 16, "sdb", stat);
    push_diskstats_row(&mut rows, 7, 0, "loop0", stat);
    assert_eq!(
        rows,
        concat!(
            "   8      16 sdb 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n",
            "   7       0 loop0 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n",
        )
    );
}

#[test]
fn sysfs_stores_allow_one_newline_and_reject_signs_whitespace_and_overflow() {
    assert_eq!(parse_decimal(b"18446744073709551615\n"), Some(u64::MAX));
    for data in [
        b"".as_slice(),
        b"\n",
        b" 1",
        b"1 ",
        b"+1",
        b"-1",
        b"1\0",
        b"1\n\n",
        b"1\r\n",
        b"\xff",
        b"18446744073709551616",
    ] {
        assert_eq!(parse_decimal(data), None, "{data:?}");
    }
    assert_eq!(parse_bounded_u32(b"511\n", 511), Some(511));
    assert_eq!(parse_bounded_u32(b"512\n", 511), None);
    assert_eq!(parse_bounded_u32(b"4294967296", u32::MAX), None);
    assert_eq!(parse_flag(b"2"), None);
    assert_eq!(parse_flag(b"01\n"), Some(true));
    assert_eq!(parse_flag(b"0"), Some(false));
    assert_eq!(render_flag(true), "1\n");
    assert_eq!(render_flag(false), "0\n");
}

#[test]
fn sysfs_choices_bracket_only_the_active_value_and_match_exact_names() {
    use tk_linux_pseudofs::sysfs::{match_choice, render_choices};

    let names = ["always", "madvise", "never"];
    assert_eq!(render_choices(&names, 0), "[always] madvise never\n");
    assert_eq!(render_choices(&names, 1), "always [madvise] never\n");
    assert_eq!(render_choices(&names, 2), "always madvise [never]\n");
    assert_eq!(render_choices(&names, 3), "always madvise never\n");
    assert_eq!(match_choice(b"madvise\n", &names), Some(1));
    assert_eq!(match_choice(b"never", &names), Some(2));
    for invalid in [
        b"".as_slice(),
        b"Never",
        b" never",
        b"never\n\n",
        b"never\x00",
        b"never\xff",
    ] {
        assert_eq!(match_choice(invalid, &names), None, "{invalid:?}");
    }
}
