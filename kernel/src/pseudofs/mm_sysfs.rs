//! Live MM bindings for the reusable `/sys/kernel/mm` attribute tree.
//!
//! The component owns discovery, permissions, syntax and write admission.
//! This adapter owns VFS allocation and access checks, atomic observations,
//! and actual changes to the MM subsystem; there is no shadow knob state.

use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

use axfs_ng_vfs::VfsError;
use tk_linux_pseudofs::mm_sysfs::{
    Attribute, Directory, HugepageAttribute, KhugepagedAttribute, MmProvider, MmSysfs, Node,
    WriteError,
};

use super::{DirMapping, RwFile, SimpleDir, SimpleFile, SimpleFileOperation, SimpleFs};
use crate::mm::thp::{
    self, ALLOC_SLEEP_MS, DEFRAG, GlobalEnabled, HPAGE_PMD_SIZE, KHUGEPAGED_DEFRAG,
    KHUGEPAGED_MAX_PTES_LIMIT, MAX_PTES_NONE, MAX_PTES_SHARED, MAX_PTES_SWAP, PAGES_TO_SCAN,
    SCAN_SLEEP_MS, SHMEM_ENABLED, USE_ZERO_PAGE,
};

struct LiveMm;
static MM_SYSFS: MmSysfs<LiveMm> = MmSysfs::new(LiveMm, KHUGEPAGED_MAX_PTES_LIMIT);

fn khugepaged_counter(attribute: KhugepagedAttribute) -> &'static core::sync::atomic::AtomicU32 {
    match attribute {
        KhugepagedAttribute::MaxPtesNone => &MAX_PTES_NONE,
        KhugepagedAttribute::MaxPtesSwap => &MAX_PTES_SWAP,
        KhugepagedAttribute::MaxPtesShared => &MAX_PTES_SHARED,
        KhugepagedAttribute::PagesToScan => &PAGES_TO_SCAN,
        KhugepagedAttribute::ScanSleepMillisecs => &SCAN_SLEEP_MS,
        KhugepagedAttribute::AllocSleepMillisecs => &ALLOC_SLEEP_MS,
        KhugepagedAttribute::Defrag => unreachable!("defrag is a boolean counter"),
    }
}

impl MmProvider for LiveMm {
    type Error = VfsError;

    fn hugepage_pool_name(&self, index: usize) -> Option<&str> {
        super::hugetlb::HSTATES.get(index).map(|pool| pool.name)
    }

    fn read(&self, attribute: Attribute) -> u64 {
        match attribute {
            Attribute::Enabled => thp::global_enabled().index().into(),
            Attribute::Defrag => DEFRAG.load(Relaxed).into(),
            Attribute::UseZeroPage => USE_ZERO_PAGE.load(Relaxed).into(),
            Attribute::HpagePmdSize => HPAGE_PMD_SIZE as u64,
            Attribute::ShmemEnabled => SHMEM_ENABLED.load(Relaxed).into(),
            Attribute::Khugepaged(KhugepagedAttribute::Defrag) => {
                KHUGEPAGED_DEFRAG.load(Relaxed).into()
            }
            Attribute::Khugepaged(kind) => khugepaged_counter(kind).load(Relaxed).into(),
            Attribute::Hugepage(index, kind) => {
                let pool = &super::hugetlb::HSTATES[index];
                match kind {
                    HugepageAttribute::Total => &pool.nr_hugepages,
                    HugepageAttribute::Overcommit => &pool.nr_overcommit_hugepages,
                    HugepageAttribute::Free => &pool.free_hugepages,
                    HugepageAttribute::Reserved => &pool.resv_hugepages,
                    HugepageAttribute::Surplus => &pool.surplus_hugepages,
                }
                .load(Relaxed)
            }
        }
    }

    fn write(&self, attribute: Attribute, value: u64) -> Result<(), VfsError> {
        // The component has already admitted the type/range of each value.
        match attribute {
            Attribute::Enabled => thp::set_global_enabled(
                GlobalEnabled::from_index(value as u8).ok_or(VfsError::InvalidInput)?,
            ),
            Attribute::Defrag => DEFRAG.store(value as u8, Relaxed),
            Attribute::UseZeroPage => USE_ZERO_PAGE.store(value != 0, Relaxed),
            Attribute::ShmemEnabled => SHMEM_ENABLED.store(value as u8, Relaxed),
            Attribute::Khugepaged(KhugepagedAttribute::Defrag) => {
                KHUGEPAGED_DEFRAG.store(value != 0, Relaxed)
            }
            Attribute::Khugepaged(kind) => khugepaged_counter(kind).store(value as u32, Relaxed),
            Attribute::Hugepage(_, HugepageAttribute::Total) => {
                // TheKernel has no hugetlb pool allocator. As before, accept
                // the resizing request but report the unchanged actual pool.
            }
            Attribute::Hugepage(index, HugepageAttribute::Overcommit) => super::hugetlb::HSTATES
                [index]
                .nr_overcommit_hugepages
                .store(value, Relaxed),
            _ => return Err(VfsError::PermissionDenied),
        }
        Ok(())
    }
}

fn write_attribute(attribute: Attribute, data: &[u8]) -> Result<(), VfsError> {
    MM_SYSFS
        .write(attribute, data)
        .map_err(|error| match error {
            WriteError::NotFound => VfsError::NotFound,
            WriteError::ReadOnly => VfsError::PermissionDenied,
            WriteError::InvalidInput => VfsError::InvalidInput,
            WriteError::Provider(error) => error,
        })
}

fn attribute_file(fs: Arc<SimpleFs>, attribute: Attribute) -> Arc<SimpleFile> {
    let read = move || MM_SYSFS.read(attribute).ok_or(VfsError::NotFound);
    if Node::Attribute(attribute).mode() & 0o222 == 0 {
        return SimpleFile::new_regular(fs, read);
    }
    SimpleFile::new_regular(
        fs,
        RwFile::new_root_writable(move |operation| match operation {
            SimpleFileOperation::Read => read().map(|text| Some(text.into_bytes())),
            SimpleFileOperation::Write(data) => {
                write_attribute(attribute, data)?;
                Ok(Some(Vec::<u8>::new()))
            }
        }),
    )
}

fn directory(fs: Arc<SimpleFs>, id: Directory) -> super::DirMaker {
    let mut dir = DirMapping::new();
    for entry in MM_SYSFS.entries(id) {
        match entry.node {
            Node::Directory(child) => dir.add(entry.name, directory(fs.clone(), child)),
            Node::Attribute(attribute) => {
                dir.add(entry.name, attribute_file(fs.clone(), attribute))
            }
        }
    }
    SimpleDir::new_maker(fs, Arc::new(dir))
}

/// Mount the component's root beneath `/sys/kernel`.
pub(super) fn mm_dir(fs: Arc<SimpleFs>) -> super::DirMaker {
    directory(fs, Directory::Root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_default_knob_values_match_khugepaged_init() {
        assert_eq!(PAGES_TO_SCAN.load(Relaxed), 4096);
        assert_eq!(MAX_PTES_NONE.load(Relaxed), 511);
        assert_eq!(MAX_PTES_SWAP.load(Relaxed), 64);
        assert_eq!(MAX_PTES_SHARED.load(Relaxed), 256);
        assert_eq!(SCAN_SLEEP_MS.load(Relaxed), 10_000);
        assert_eq!(ALLOC_SLEEP_MS.load(Relaxed), 60_000);
        assert_eq!(HPAGE_PMD_SIZE, 2 * 1024 * 1024);
    }

    #[test]
    fn pool_resize_accepts_request_without_echoing_unallocated_pages() {
        let attribute = Attribute::Hugepage(1, HugepageAttribute::Total);
        let before = MM_SYSFS.read(attribute);
        write_attribute(attribute, b"1\n").unwrap();
        assert_eq!(MM_SYSFS.read(attribute), before);
        assert!(matches!(
            write_attribute(attribute, b"-1"),
            Err(VfsError::InvalidInput)
        ));
    }
}
