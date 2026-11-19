//! `/sys/kernel/mm`: transparent hugepage knobs and hugetlb pool counters.
//!
//! Layout and text formats follow Linux `mm/huge_memory.c`,
//! `mm/khugepaged.c` and `mm/hugetlb_sysfs.c`.  The state lives in
//! `crate::mm::thp` and `super::hugetlb`; writes change that state directly.

use alloc::{string::String, sync::Arc, vec::Vec};

use axfs_ng_vfs::VfsError;
use tk_linux_pseudofs::sysfs::{
    match_choice, parse_bounded_u32, parse_decimal, parse_flag, render_choices, render_flag,
};

use super::{DirMapping, RwFile, SimpleDir, SimpleFile, SimpleFileOperation, SimpleFs};
use crate::mm::thp::{
    self, ALLOC_SLEEP_MS, DEFRAG, DEFRAG_NAMES, GlobalEnabled, HPAGE_PMD_SIZE, KHUGEPAGED_DEFRAG,
    KHUGEPAGED_MAX_PTES_LIMIT, MAX_PTES_NONE, MAX_PTES_SHARED, MAX_PTES_SWAP, PAGES_TO_SCAN,
    SCAN_SLEEP_MS, SHMEM_ENABLED, SHMEM_ENABLED_NAMES, USE_ZERO_PAGE,
};

/// A read/write attribute with Linux's `__ATTR_RW` permissions (0644).
fn rw_file(
    fs: Arc<SimpleFs>,
    read: impl Fn() -> String + Send + Sync + 'static,
    write: impl Fn(&[u8]) -> Result<(), VfsError> + Send + Sync + 'static,
) -> Arc<SimpleFile> {
    SimpleFile::new_regular(
        fs,
        RwFile::new_root_writable(move |operation| match operation {
            SimpleFileOperation::Read => Ok::<_, VfsError>(Some(read().into_bytes())),
            SimpleFileOperation::Write(data) => {
                write(data)?;
                Ok(Some(Vec::<u8>::new()))
            }
        }),
    )
}

/// A read-only attribute with Linux's `__ATTR_RO` permissions (0444).
fn ro_file(
    fs: Arc<SimpleFs>,
    read: impl Fn() -> String + Send + Sync + 'static,
) -> Arc<SimpleFile> {
    SimpleFile::new_regular(fs, move || -> Result<String, VfsError> { Ok(read()) })
}

fn transparent_hugepage_dir(fs: Arc<SimpleFs>) -> crate::pseudofs::DirMaker {
    let mut thp_dir = DirMapping::new();
    thp_dir.add(
        "enabled",
        rw_file(
            fs.clone(),
            || {
                render_choices(
                    &GlobalEnabled::NAMES,
                    usize::from(thp::global_enabled().index()),
                )
            },
            |data| {
                let index = match_choice(data, &GlobalEnabled::NAMES)
                    .and_then(|index| GlobalEnabled::from_index(index as u8))
                    .ok_or(VfsError::InvalidInput)?;
                thp::set_global_enabled(index);
                Ok(())
            },
        ),
    );
    thp_dir.add(
        "defrag",
        rw_file(
            fs.clone(),
            || {
                let active = usize::from(DEFRAG.load(core::sync::atomic::Ordering::Relaxed));
                render_choices(&DEFRAG_NAMES, active)
            },
            |data| {
                let index = match_choice(data, &DEFRAG_NAMES).ok_or(VfsError::InvalidInput)?;
                DEFRAG.store(index as u8, core::sync::atomic::Ordering::Relaxed);
                Ok(())
            },
        ),
    );
    thp_dir.add(
        "use_zero_page",
        rw_file(
            fs.clone(),
            || render_flag(USE_ZERO_PAGE.load(core::sync::atomic::Ordering::Relaxed)),
            |data| {
                USE_ZERO_PAGE.store(
                    parse_flag(data).ok_or(VfsError::InvalidInput)?,
                    core::sync::atomic::Ordering::Relaxed,
                );
                Ok(())
            },
        ),
    );
    thp_dir.add(
        "hpage_pmd_size",
        ro_file(fs.clone(), || alloc::format!("{HPAGE_PMD_SIZE}\n")),
    );
    thp_dir.add(
        "shmem_enabled",
        rw_file(
            fs.clone(),
            || {
                let active = usize::from(SHMEM_ENABLED.load(core::sync::atomic::Ordering::Relaxed));
                render_choices(&SHMEM_ENABLED_NAMES, active)
            },
            |data| {
                let index =
                    match_choice(data, &SHMEM_ENABLED_NAMES).ok_or(VfsError::InvalidInput)?;
                SHMEM_ENABLED.store(index as u8, core::sync::atomic::Ordering::Relaxed);
                Ok(())
            },
        ),
    );
    thp_dir.add("khugepaged", khugepaged_dir(fs.clone()));
    SimpleDir::new_maker(fs, Arc::new(thp_dir))
}

fn khugepaged_dir(fs: Arc<SimpleFs>) -> crate::pseudofs::DirMaker {
    use core::sync::atomic::Ordering::Relaxed;

    let mut dir = DirMapping::new();
    dir.add(
        "defrag",
        rw_file(
            fs.clone(),
            || render_flag(KHUGEPAGED_DEFRAG.load(Relaxed)),
            |data| {
                KHUGEPAGED_DEFRAG.store(parse_flag(data).ok_or(VfsError::InvalidInput)?, Relaxed);
                Ok(())
            },
        ),
    );
    dir.add(
        "max_ptes_none",
        rw_file(
            fs.clone(),
            || alloc::format!("{}\n", MAX_PTES_NONE.load(Relaxed)),
            |data| {
                MAX_PTES_NONE.store(
                    parse_bounded_u32(data, KHUGEPAGED_MAX_PTES_LIMIT)
                        .ok_or(VfsError::InvalidInput)?,
                    Relaxed,
                );
                Ok(())
            },
        ),
    );
    dir.add(
        "max_ptes_swap",
        rw_file(
            fs.clone(),
            || alloc::format!("{}\n", MAX_PTES_SWAP.load(Relaxed)),
            |data| {
                MAX_PTES_SWAP.store(
                    parse_bounded_u32(data, KHUGEPAGED_MAX_PTES_LIMIT)
                        .ok_or(VfsError::InvalidInput)?,
                    Relaxed,
                );
                Ok(())
            },
        ),
    );
    dir.add(
        "max_ptes_shared",
        rw_file(
            fs.clone(),
            || alloc::format!("{}\n", MAX_PTES_SHARED.load(Relaxed)),
            |data| {
                MAX_PTES_SHARED.store(
                    parse_bounded_u32(data, KHUGEPAGED_MAX_PTES_LIMIT)
                        .ok_or(VfsError::InvalidInput)?,
                    Relaxed,
                );
                Ok(())
            },
        ),
    );
    dir.add(
        "pages_to_scan",
        rw_file(
            fs.clone(),
            || alloc::format!("{}\n", PAGES_TO_SCAN.load(Relaxed)),
            |data| {
                // Linux `pages_to_scan_store()` rejects zero.
                let pages = parse_bounded_u32(data, u32::MAX).ok_or(VfsError::InvalidInput)?;
                if pages == 0 {
                    return Err(VfsError::InvalidInput);
                }
                PAGES_TO_SCAN.store(pages, Relaxed);
                Ok(())
            },
        ),
    );
    dir.add(
        "scan_sleep_millisecs",
        rw_file(
            fs.clone(),
            || alloc::format!("{}\n", SCAN_SLEEP_MS.load(Relaxed)),
            |data| {
                SCAN_SLEEP_MS.store(
                    parse_bounded_u32(data, u32::MAX).ok_or(VfsError::InvalidInput)?,
                    Relaxed,
                );
                Ok(())
            },
        ),
    );
    dir.add(
        "alloc_sleep_millisecs",
        rw_file(
            fs.clone(),
            || alloc::format!("{}\n", ALLOC_SLEEP_MS.load(Relaxed)),
            |data| {
                ALLOC_SLEEP_MS.store(
                    parse_bounded_u32(data, u32::MAX).ok_or(VfsError::InvalidInput)?,
                    Relaxed,
                );
                Ok(())
            },
        ),
    );
    SimpleDir::new_maker(fs, Arc::new(dir))
}

fn hstate_dir(
    fs: Arc<SimpleFs>,
    hstate: &'static super::hugetlb::Hstate,
) -> crate::pseudofs::DirMaker {
    use core::sync::atomic::Ordering::Relaxed;

    let mut dir = DirMapping::new();
    dir.add(
        "nr_hugepages",
        rw_file(
            fs.clone(),
            || alloc::format!("{}\n", hstate.nr_hugepages.load(Relaxed)),
            |data| {
                // Linux `__nr_hugepages_store_common()` parses the request and
                // grows or shrinks the pool.  This kernel has no hugetlb pool
                // allocator, so a request cannot be satisfied and the pool
                // stays at its current size; the write itself succeeds.
                parse_decimal(data).ok_or(VfsError::InvalidInput)?;
                Ok(())
            },
        ),
    );
    dir.add(
        "nr_overcommit_hugepages",
        rw_file(
            fs.clone(),
            || alloc::format!("{}\n", hstate.nr_overcommit_hugepages.load(Relaxed)),
            |data| {
                let value = parse_decimal(data).ok_or(VfsError::InvalidInput)?;
                hstate.nr_overcommit_hugepages.store(value, Relaxed);
                Ok(())
            },
        ),
    );
    for (name, counter) in [
        ("free_hugepages", &hstate.free_hugepages),
        ("resv_hugepages", &hstate.resv_hugepages),
        ("surplus_hugepages", &hstate.surplus_hugepages),
    ] {
        dir.add(
            name,
            ro_file(fs.clone(), move || {
                alloc::format!("{}\n", counter.load(Relaxed))
            }),
        );
    }
    SimpleDir::new_maker(fs, Arc::new(dir))
}

fn hugepages_dir(fs: Arc<SimpleFs>) -> crate::pseudofs::DirMaker {
    let mut dir = DirMapping::new();
    for hstate in &super::hugetlb::HSTATES {
        dir.add(hstate.name, hstate_dir(fs.clone(), hstate));
    }
    SimpleDir::new_maker(fs, Arc::new(dir))
}

/// `/sys/kernel/mm`, the directory `kernel/src/pseudofs/sys.rs` mounts under
/// `kernel/`.
pub(super) fn mm_dir(fs: Arc<SimpleFs>) -> crate::pseudofs::DirMaker {
    let mut dir = DirMapping::new();
    dir.add("transparent_hugepage", transparent_hugepage_dir(fs.clone()));
    dir.add("hugepages", hugepages_dir(fs.clone()));
    SimpleDir::new_maker(fs, Arc::new(dir))
}

#[cfg(test)]
mod tests {
    use core::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn linux_default_knob_values_match_khugepaged_init() {
        // mm/khugepaged.c:khugepaged_init() and the sysfs defaults.
        assert_eq!(PAGES_TO_SCAN.load(Ordering::Relaxed), 4096);
        assert_eq!(MAX_PTES_NONE.load(Ordering::Relaxed), 511);
        assert_eq!(MAX_PTES_SWAP.load(Ordering::Relaxed), 64);
        assert_eq!(MAX_PTES_SHARED.load(Ordering::Relaxed), 256);
        assert_eq!(SCAN_SLEEP_MS.load(Ordering::Relaxed), 10_000);
        assert_eq!(ALLOC_SLEEP_MS.load(Ordering::Relaxed), 60_000);
        assert_eq!(HPAGE_PMD_SIZE, 2 * 1024 * 1024);
    }
}
