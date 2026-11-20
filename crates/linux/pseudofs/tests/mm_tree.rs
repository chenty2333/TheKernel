use std::{cell::RefCell, collections::BTreeMap};

use tk_linux_pseudofs::mm_sysfs::{
    Attribute, Directory, HugepageAttribute, KhugepagedAttribute, MmProvider, MmSysfs, Node,
    WriteError,
};

#[derive(Default)]
struct LiveMemory {
    values: RefCell<BTreeMap<Attribute, u64>>,
}

impl MmProvider for LiveMemory {
    type Error = &'static str;

    fn hugepage_pool_name(&self, index: usize) -> Option<&str> {
        ["hugepages-2048kB", "hugepages-1048576kB"]
            .get(index)
            .copied()
    }

    fn read(&self, attribute: Attribute) -> u64 {
        self.values.borrow().get(&attribute).copied().unwrap_or(0)
    }

    fn write(&self, attribute: Attribute, value: u64) -> Result<(), Self::Error> {
        if attribute == Attribute::Hugepage(1, HugepageAttribute::Total) {
            return Err("pool allocation failed");
        }
        self.values.borrow_mut().insert(attribute, value);
        Ok(())
    }
}

#[test]
fn discovery_resolves_each_enumerated_entry_and_exposes_only_real_pools() {
    let fs = MmSysfs::new(LiveMemory::default(), 511);
    let root: Vec<_> = fs
        .entries(Directory::Root)
        .map(|entry| entry.name)
        .collect();
    assert_eq!(root, ["transparent_hugepage", "hugepages"]);
    for dir in [
        Directory::Root,
        Directory::TransparentHugepage,
        Directory::Khugepaged,
        Directory::Hugepages,
        Directory::Hugepage(0),
        Directory::Hugepage(1),
    ] {
        let entries: Vec<_> = fs.entries(dir).collect();
        assert!(!entries.is_empty());
        for entry in entries {
            assert_eq!(fs.lookup(dir, entry.name), Some(entry.node));
            assert_eq!(
                entry.node.mode(),
                match entry.node {
                    Node::Directory(_) => 0o755,
                    Node::Attribute(
                        Attribute::HpagePmdSize
                        | Attribute::Hugepage(
                            _,
                            HugepageAttribute::Free
                            | HugepageAttribute::Reserved
                            | HugepageAttribute::Surplus,
                        ),
                    ) => 0o444,
                    Node::Attribute(_) => 0o644,
                }
            );
        }
    }
    assert_eq!(fs.entries(Directory::Hugepages).count(), 2);
    assert!(fs.entries(Directory::Hugepage(2)).next().is_none());
    assert_eq!(fs.lookup(Directory::Root, "enabled"), None);
    assert_eq!(
        fs.read(Attribute::Hugepage(2, HugepageAttribute::Total)),
        None
    );
    assert_eq!(
        fs.write(Attribute::Hugepage(2, HugepageAttribute::Total), b"1"),
        Err(WriteError::NotFound)
    );
    assert_eq!(
        fs.lookup(Directory::TransparentHugepage, "../enabled"),
        None
    );
}

#[test]
fn writes_validate_before_changing_live_state_and_reads_observe_changes() {
    let fs = MmSysfs::new(LiveMemory::default(), 511);
    fs.write(Attribute::Enabled, b"madvise\n").unwrap();
    assert_eq!(
        fs.read(Attribute::Enabled).unwrap(),
        "always [madvise] never\n"
    );
    assert_eq!(
        fs.write(Attribute::Enabled, b"always\n\n"),
        Err(WriteError::InvalidInput)
    );
    assert_eq!(
        fs.read(Attribute::Enabled).unwrap(),
        "always [madvise] never\n"
    );
    fs.write(Attribute::Defrag, b"defer+madvise").unwrap();
    assert_eq!(
        fs.read(Attribute::Defrag).unwrap(),
        "always defer [defer+madvise] madvise never\n"
    );
    fs.write(Attribute::ShmemEnabled, b"force").unwrap();
    assert_eq!(
        fs.read(Attribute::ShmemEnabled).unwrap(),
        "always within_size advise never deny [force]\n"
    );
    fs.write(Attribute::UseZeroPage, b"1\n").unwrap();
    assert_eq!(fs.read(Attribute::UseZeroPage).unwrap(), "1\n");
    assert_eq!(
        fs.write(Attribute::UseZeroPage, b"2"),
        Err(WriteError::InvalidInput)
    );
    assert_eq!(fs.read(Attribute::UseZeroPage).unwrap(), "1\n");
}

#[test]
fn khugepaged_limits_are_admitted_by_the_tree_not_the_provider() {
    let fs = MmSysfs::new(LiveMemory::default(), 511);
    for kind in [
        KhugepagedAttribute::MaxPtesNone,
        KhugepagedAttribute::MaxPtesSwap,
        KhugepagedAttribute::MaxPtesShared,
    ] {
        let attr = Attribute::Khugepaged(kind);
        fs.write(attr, b"511").unwrap();
        assert_eq!(fs.write(attr, b"512"), Err(WriteError::InvalidInput));
        assert_eq!(fs.read(attr).unwrap(), "511\n");
    }
    let pages = Attribute::Khugepaged(KhugepagedAttribute::PagesToScan);
    assert_eq!(fs.write(pages, b"0"), Err(WriteError::InvalidInput));
    fs.write(pages, b"4294967295").unwrap();
    assert_eq!(
        fs.write(pages, b"4294967296"),
        Err(WriteError::InvalidInput)
    );
    assert_eq!(fs.read(pages).unwrap(), "4294967295\n");
    let sleep = Attribute::Khugepaged(KhugepagedAttribute::ScanSleepMillisecs);
    fs.write(sleep, b"0").unwrap();
    assert_eq!(fs.read(sleep).unwrap(), "0\n");
}

#[test]
fn readonly_admission_precedes_parsing_and_provider_failures_remain_distinct() {
    let fs = MmSysfs::new(LiveMemory::default(), 511);
    assert_eq!(
        fs.write(Attribute::HpagePmdSize, b"garbage"),
        Err(WriteError::ReadOnly)
    );
    assert_eq!(
        fs.write(Attribute::Hugepage(0, HugepageAttribute::Free), b"2"),
        Err(WriteError::ReadOnly)
    );
    let overcommit = Attribute::Hugepage(0, HugepageAttribute::Overcommit);
    fs.write(overcommit, b"18446744073709551615").unwrap();
    assert_eq!(fs.read(overcommit).unwrap(), "18446744073709551615\n");
    assert_eq!(
        fs.write(overcommit, b"18446744073709551616"),
        Err(WriteError::InvalidInput)
    );
    assert_eq!(
        fs.write(Attribute::Hugepage(1, HugepageAttribute::Total), b"1"),
        Err(WriteError::Provider("pool allocation failed"))
    );
}
