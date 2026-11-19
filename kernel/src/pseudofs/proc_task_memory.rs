//! Live VMA observations and task memory counters for procfs.

use alloc::string::String;

use axfs_ng_vfs::{VfsError, VfsResult};
use axhal::paging::{MappingFlags, PageSize};
use memory_addr::{PAGE_SIZE_4K, PhysAddr, VirtAddr};
use tk_linux_pseudofs::task_memory::{
    HugePageAdvice, ResidentLeaf, Statm, TaskMemSnapshot, VmaFlags, render_statm, render_task_mem,
    render_vm_flags,
};
pub(super) use tk_linux_pseudofs::task_memory::{
    MemSizeStats, PageKind, push_smap_record, push_smaps_rollup,
};

use crate::{
    mm::{AddrSpace, Backend, BackendOps, MadviseThp, ProcVmaObservations},
    task::ProcessData,
};

const HUGE_LEAF_BYTES: usize = 2 * 1024 * 1024;

/// Walks one VMA's populated leaves. `query` returns the physical address
/// of `vaddr` and its leaf size; `owners_of` returns the CoW owner count of a
/// leaf. Unpopulated spans advance by `fallback_step`, the VMA's page size.
pub(super) fn account_vma_leaves(
    stats: &mut MemSizeStats,
    (start, end): (usize, usize),
    fallback_step: usize,
    kind: PageKind,
    shared_vma: bool,
    mut query: impl FnMut(VirtAddr) -> Option<(PhysAddr, PageSize)>,
    owners_of: impl Fn(PhysAddr, PageSize) -> usize,
) {
    let mut cursor = start;
    while cursor < end {
        let remaining = end - cursor;
        match query(VirtAddr::from(cursor)) {
            Some((pa, size)) => {
                let leaf = size as usize;
                // query_mapped already adds the in-leaf offset to `pa`.
                let offset = cursor % leaf;
                let bytes = (leaf - offset).min(remaining);
                let base = PhysAddr::from(pa.as_usize() - offset);
                stats.add_leaf(ResidentLeaf {
                    kind,
                    bytes,
                    owners: owners_of(base, size),
                    shared_vma,
                    huge: leaf >= HUGE_LEAF_BYTES,
                });
                cursor += bytes;
            }
            None => cursor += fallback_step.max(1).min(remaining),
        }
    }
}

/// Adapts the kernel's VMA and THP observations to the Linux flags layout.
pub(super) fn vm_flags_text(
    flags: MappingFlags,
    shared: bool,
    obs: &ProcVmaObservations,
    thp: MadviseThp,
) -> String {
    render_vm_flags(&VmaFlags {
        read: flags.contains(MappingFlags::READ),
        write: flags.contains(MappingFlags::WRITE),
        execute: flags.contains(MappingFlags::EXECUTE),
        shared,
        growsdown: obs.growsdown,
        locked: obs.locked,
        dontfork: obs.dontfork,
        wipe_on_fork: obs.wipe_on_fork,
        dontdump: obs.dontdump,
        hugepage_advice: match thp {
            MadviseThp::Default => HugePageAdvice::Default,
            MadviseThp::Huge => HugePageAdvice::Huge,
            MadviseThp::NoHuge => HugePageAdvice::NoHuge,
        },
    })
}

/// Classifies a VMA's resident leaves as Linux would classify its folios.
pub(super) fn page_kind(backend: &Backend) -> PageKind {
    match backend {
        Backend::Shared(_) => PageKind::Shmem,
        _ if backend.has_file_cache_backing() => PageKind::File,
        _ => PageKind::Anon,
    }
}

/// Collects live counters for the task status memory block. The caller holds
/// the mm lock.
pub(super) fn task_mem_status(aspace: &AddrSpace, layout: &crate::task::ProcessMmLayout) -> String {
    const PAGE: usize = PAGE_SIZE_4K;
    let (mut anon, mut file, mut shmem) = (0usize, 0usize, 0usize);
    let (mut vm_bytes, mut exec_bytes) = (0usize, 0usize);
    for area in aspace.areas() {
        if !area.flags().contains(MappingFlags::USER) {
            continue;
        }
        vm_bytes += area.size();
        if area.flags().contains(MappingFlags::EXECUTE) {
            exec_bytes += area.size();
        }
        let kind = page_kind(area.backend());
        let mut stats = MemSizeStats::default();
        account_vma_leaves(
            &mut stats,
            (area.start().as_usize(), area.end().as_usize()),
            area.backend().page_size() as usize,
            kind,
            false,
            |va| {
                aspace
                    .page_table()
                    .query_mapped(va)
                    .ok()
                    .map(|(pa, _, size)| (pa, size))
            },
            |_, _| 1,
        );
        match kind {
            PageKind::Anon => anon += stats.resident,
            PageKind::File => file += stats.resident,
            PageKind::Shmem => shmem += stats.resident,
        }
    }
    let rss_kb = (anon + file + shmem) / 1024;
    let vm_kb = vm_bytes / 1024;
    let hiwater_vm = aspace.merge_vm_highwater(vm_kb as u64);
    let hiwater_rss = aspace.merge_resident_highwater(rss_kb as u64);
    // Linux splits exec_vm into text (the ELF text span) and lib.
    let text = layout
        .end_code
        .div_ceil(PAGE)
        .saturating_sub(layout.start_code / PAGE)
        * PAGE;
    let text = text.min(exec_bytes);
    let lib = exec_bytes - text;
    render_task_mem(&TaskMemSnapshot {
        peak_vm_kb: hiwater_vm as usize,
        vm_kb,
        locked_kb: aspace.locked_bytes() / 1024,
        peak_rss_kb: hiwater_rss as usize,
        rss_kb,
        anon_kb: anon / 1024,
        file_kb: file / 1024,
        shmem_kb: shmem / 1024,
        data_kb: aspace.current_data_mapping_bytes() / 1024,
        stack_kb: aspace.current_stack_mapping_bytes() / 1024,
        exe_kb: text / 1024,
        lib_kb: lib / 1024,
        swap_kb: aspace.total_swapped_bytes() / 1024,
    })
}

pub(super) fn statm(process: &ProcessData) -> VfsResult<String> {
    let layout = process.mm_layout();
    let aspace = process.aspace();
    let aspace = aspace.lock();
    let mut value = Statm::default();
    for area in aspace.areas() {
        if !area.flags().contains(MappingFlags::USER) {
            continue;
        }
        value.size = value.size.saturating_add(area.size() / PAGE_SIZE_4K);
        let resident = aspace
            .page_table()
            .mapped_bytes(area.start(), area.size())
            .map_err(|_| VfsError::Io)?
            / PAGE_SIZE_4K;
        value.resident = value.resident.saturating_add(resident);
        // Private COW file/ELF leaves own copied frames here; they are not
        // cache aliases. Anonymous COW shared by fork is also not Linux's
        // file/shmem RSS, so it must not inflate statm's third field.
        if matches!(area.backend(), Backend::Shared(_) | Backend::File(_)) {
            value.shared = value.shared.saturating_add(resident);
        }
    }
    value.text = layout
        .end_code
        .div_ceil(PAGE_SIZE_4K)
        .saturating_sub(layout.start_code / PAGE_SIZE_4K);
    value.data_stack = aspace
        .current_data_mapping_bytes()
        .saturating_add(aspace.current_stack_mapping_bytes())
        / PAGE_SIZE_4K;
    Ok(render_statm(&value))
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;

    #[test]
    fn vm_flags_follow_linux_bit_order_and_trailing_space() {
        let obs = ProcVmaObservations {
            locked: true,
            wipe_on_fork: true,
            dontdump: true,
            ..ProcVmaObservations::default()
        };
        let flags = MappingFlags::READ | MappingFlags::WRITE;
        assert_eq!(
            vm_flags_text(flags, false, &obs, MadviseThp::Default),
            "rd wr mr mw lo ac wf dd "
        );
        assert_eq!(
            vm_flags_text(
                MappingFlags::READ,
                true,
                &ProcVmaObservations::default(),
                MadviseThp::Huge
            ),
            "rd sh mr ms hg "
        );
    }

    #[test]
    fn leaf_walk_counts_huge_leaf_once_and_skips_holes_by_fallback_step() {
        let mut stats = MemSizeStats::default();
        let base = 0x20_0000usize;
        account_vma_leaves(
            &mut stats,
            (base, base + 0x20_0000 + 0x2000),
            0x1000,
            PageKind::Anon,
            false,
            |va| {
                let va = va.as_usize();
                if va < base + 0x20_0000 {
                    Some((PhysAddr::from(0x4000_0000 + (va - base)), PageSize::Size2M))
                } else {
                    None
                }
            },
            |_, _| 1,
        );
        assert_eq!(stats.resident, 0x20_0000);
        assert_eq!(stats.anonymous_thp, 0x20_0000);
    }

    #[test]
    fn task_mem_status_block_is_linux_task_mem_order_with_live_counters() {
        use crate::mm::{AddrSpace, Backend};
        let start = VirtAddr::from(0x40_0000usize);
        let mut aspace = AddrSpace::new_empty(start, 0x100_0000).unwrap();
        let user = MappingFlags::USER | MappingFlags::READ | MappingFlags::WRITE;
        aspace
            .map(
                start,
                PAGE_SIZE_4K * 4,
                user,
                false,
                Backend::new_alloc(start, PageSize::Size4K),
            )
            .unwrap();
        aspace.populate_area(start, PAGE_SIZE_4K * 2, user).unwrap();
        let layout = crate::task::ProcessMmLayout {
            start_code: 0x40_0000,
            end_code: 0x40_1000,
            start_data: 0,
            end_data: 0,
            start_brk: 0,
            brk: 0,
            start_stack: 0,
            arg_start: 0,
            arg_end: 0,
            env_start: 0,
            env_end: 0,
            auxv: alloc::vec::Vec::new(),
            heap_mapping_base: 0,
            heap_mapping_initial_end: 0,
        };
        let text = task_mem_status(&aspace, &layout);
        let names: alloc::vec::Vec<&str> = text
            .lines()
            .map(|line| line.split(':').next().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "VmPeak",
                "VmSize",
                "VmLck",
                "VmPin",
                "VmHWM",
                "VmRSS",
                "RssAnon",
                "RssFile",
                "RssShmem",
                "VmData",
                "VmStk",
                "VmExe",
                "VmLib",
                "VmPTE",
                "VmSwap",
                "HugetlbPages",
            ]
        );
        let value = |name: &str| -> usize {
            text.lines()
                .find(|line| line.starts_with(&format!("{name}:")))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse().ok())
                .unwrap()
        };
        // Four pages are mapped and two are resident: 16 kB of VM, 8 kB RSS.
        assert_eq!(value("VmSize"), 16);
        assert_eq!(value("VmRSS"), 8);
        assert_eq!(value("RssAnon"), 8);
        assert_eq!(value("RssFile"), 0);
        assert_eq!(value("RssShmem"), 0);
        assert_eq!(value("VmSwap"), 0);
        // Peak is at least the current value (publish before lowering).
        assert_eq!(value("VmPeak"), 16);
        assert_eq!(value("VmHWM"), 8);
        // Tab after the label, then a width-8 kB value, as Linux prints it.
        assert!(text.contains(&format!("VmSize:\t{:>8} kB\n", 16)));
        for line in text.lines() {
            assert!(line.ends_with(" kB"), "missing unit: {line:?}");
        }
    }
}
