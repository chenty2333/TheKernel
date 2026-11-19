//! Live system-wide memory and reclaim observations for procfs.

use alloc::{string::String, sync::Arc};

use axalloc::UsageKind;
use memory_addr::PAGE_SIZE_4K;
use tk_linux_pseudofs::memory::{MeminfoSnapshot, VmstatSnapshot, render_meminfo, render_vmstat};

use super::{DirMapping, SimpleFile, SimpleFs};

fn bytes_to_kb(bytes: usize) -> u64 {
    (bytes / 1024) as u64
}

fn pages_to_kb(pages: usize) -> u64 {
    (pages * PAGE_SIZE_4K / 1024) as u64
}

/// Renders `/proc/meminfo` from the live allocator, page-cache, shmem,
/// pressure, and swap counters.
pub(super) fn meminfo_text() -> String {
    let reclaim = axfs::cached_file_reclaim_estimate();
    let stats =
        crate::mm::system_memory_stats_with_reclaimable_file_cache(reclaim.reclaimable_pages);
    let usage = axalloc::global_allocator().usages();
    let swap = crate::mm::swap_usage();
    let shmem_pages = crate::mm::shmem_resident_pages() + axfs::in_memory_page_cache_pages();
    let values = MeminfoSnapshot {
        total_kb: bytes_to_kb(stats.total_bytes),
        free_kb: bytes_to_kb(stats.free_bytes),
        available_kb: bytes_to_kb(stats.available_bytes),
        cached_kb: bytes_to_kb(stats.cached_bytes),
        swap_total_kb: bytes_to_kb(swap.total_bytes),
        swap_free_kb: bytes_to_kb(swap.free_bytes),
        dirty_kb: pages_to_kb(axfs::dirty_file_page_cache_pages()),
        writeback_kb: pages_to_kb(axfs::writeback_page_cache_pages()),
        anon_kb: bytes_to_kb(usage.get(UsageKind::VirtMem)),
        shmem_kb: pages_to_kb(shmem_pages),
        // Kernel heap bytes are the unreclaimable slab-class usage.
        slab_kb: bytes_to_kb(usage.get(UsageKind::RustHeap)),
        page_tables_kb: bytes_to_kb(stats.page_table_bytes),
        commit_limit_kb: bytes_to_kb(crate::mm::commit_limit_bytes()),
        committed_as_kb: bytes_to_kb(crate::mm::committed_as_bytes()),
    };
    let pools = super::hugetlb::meminfo_pools();
    render_meminfo(&values, pools[0], &pools[1..])
}

fn snapshot() -> VmstatSnapshot {
    let allocator = axalloc::global_allocator();
    let usage = allocator.usages();
    let pressure = crate::mm::memory_pressure_snapshot();
    let (faults, major_faults) = crate::mm::vm_events::snapshot();
    let (swap_reads, swap_writes) = crate::mm::swap_io_events::snapshot();
    let lru = crate::mm::reclaim_counters();
    VmstatSnapshot {
        free_pages: allocator.available_pages() as u64,
        anon_pages: (usage.get(UsageKind::VirtMem) / PAGE_SIZE_4K) as u64,
        file_pages: (usage.get(UsageKind::PageCache) / PAGE_SIZE_4K) as u64,
        dirty_pages: axfs::dirty_file_page_cache_pages() as u64,
        writeback_pages: axfs::writeback_page_cache_pages() as u64,
        shmem_pages: (crate::mm::shmem_resident_pages() + axfs::in_memory_page_cache_pages())
            as u64,
        page_table_pages: (usage.get(UsageKind::PageTable) / PAGE_SIZE_4K) as u64,
        slab_unreclaimable_bytes: usage.get(UsageKind::RustHeap) as u64,
        faults,
        major_faults,
        swap_reads,
        swap_writes,
        background_scanned: pressure.scanned_pages,
        background_reclaimed: pressure.reclaimed_pages,
        inactive_anon: lru.inactive_anon,
        active_anon: lru.active_anon,
        direct_scanned: lru.pgscan_direct,
        direct_reclaimed: lru.pgsteal_direct,
    }
}

pub(super) fn register(root: &mut DirMapping, fs: &Arc<SimpleFs>) {
    root.add(
        "vmstat",
        SimpleFile::new_regular(fs.clone(), || Ok(render_vmstat(&snapshot()))),
    );
}
