//! The `/sys/kernel/mm` attribute tree and its write-admission policy.
//!
//! A provider owns live MM state and effects, not text or path policy. This
//! component owns the visible catalog, modes, lookup/iteration, formatting,
//! and validation before invoking that provider. It does not authorize an
//! actor: the embedding VFS must enforce the returned permission modes.

use alloc::{format, string::String};

use crate::sysfs::{match_choice, parse_bounded_u32, parse_decimal, parse_flag, render_choices};

/// A directory relative to `/sys/kernel/mm`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Directory {
    /// `/sys/kernel/mm` itself.
    Root,
    /// Transparent hugepage controls.
    TransparentHugepage,
    /// Background hugepage collapse controls.
    Khugepaged,
    /// The available hugetlb pools.
    Hugepages,
    /// One provider's hugetlb pool, indexed from zero.
    Hugepage(usize),
}

/// Background hugepage collapse attributes.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum KhugepagedAttribute {
    /// Whether background collapse may defragment memory.
    Defrag,
    /// Maximum missing PTEs in a candidate range.
    MaxPtesNone,
    /// Maximum swapped PTEs in a candidate range.
    MaxPtesSwap,
    /// Maximum shared PTEs in a candidate range.
    MaxPtesShared,
    /// Number of pages to scan; zero is rejected.
    PagesToScan,
    /// Delay between scans, in milliseconds.
    ScanSleepMillisecs,
    /// Delay after an allocation failure, in milliseconds.
    AllocSleepMillisecs,
}

/// Counters and sizing requests for one hugetlb pool.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum HugepageAttribute {
    /// Current pool size; writes request resizing, not a guaranteed new size.
    Total,
    /// Maximum overcommit allowance.
    Overcommit,
    /// Free pages, read-only.
    Free,
    /// Reserved pages, read-only.
    Reserved,
    /// Surplus pages, read-only.
    Surplus,
}

/// A typed live-state key, independent of its pathname.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Attribute {
    /// THP mode: always, madvise, never.
    Enabled,
    /// THP defragmentation mode.
    Defrag,
    /// Whether the huge zero page may be used.
    UseZeroPage,
    /// PMD hugepage size in bytes, read-only.
    HpagePmdSize,
    /// Shared-memory hugepage mode.
    ShmemEnabled,
    /// One collapse-worker control.
    Khugepaged(KhugepagedAttribute),
    /// One indexed hugetlb pool counter or sizing request.
    Hugepage(usize, HugepageAttribute),
}

/// A discovered directory or attribute.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Node {
    /// Directory with enumeratable children.
    Directory(Directory),
    /// Attribute backed by a live provider value.
    Attribute(Attribute),
}

impl Node {
    /// Linux permission bits; actor authorization belongs to the embedding VFS.
    pub const fn mode(self) -> u16 {
        match self {
            Self::Directory(_) => 0o755,
            Self::Attribute(attribute) if attribute.read_only() => 0o444,
            Self::Attribute(_) => 0o644,
        }
    }
}

/// One child name and its independently resolvable identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry<'a> {
    /// A single pathname component, never a slash-separated path.
    pub name: &'a str,
    /// The node at this name.
    pub node: Node,
}

/// Live-state binding. Implementations supply synchronization and real effects.
///
/// Pool indices must be contiguous from zero, and names stable and unique for
/// the lifetime of this tree. Names must be nonempty pathname components other
/// than `.` and `..`. Read choice values are indices in the Linux choice order;
/// flags are zero or one. `write` receives only validated writable values.
/// A successful pool-size request need not reach its requested size; the next
/// `read` must report the actual size rather than echoing the request.
pub trait MmProvider {
    /// Provider-specific failure of an admitted state change.
    type Error;

    /// The directory name for a pool, or `None` past the last pool.
    fn hugepage_pool_name(&self, index: usize) -> Option<&str>;
    /// Observes a current value. Called only for existing attributes/pools.
    fn read(&self, attribute: Attribute) -> u64;
    /// Applies one validated request. It must leave state coherent on failure.
    fn write(&self, attribute: Attribute, value: u64) -> Result<(), Self::Error>;
}

/// Write admission or a live provider error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteError<E> {
    /// The indexed pool is not present.
    NotFound,
    /// This attribute is not writable, regardless of the input bytes.
    ReadOnly,
    /// Input does not satisfy the attribute's syntax or bounds.
    InvalidInput,
    /// A valid request failed in the live provider.
    Provider(E),
}

/// The complete MM attribute namespace over a live provider.
pub struct MmSysfs<P> {
    provider: P,
    max_ptes: u32,
}

const ENABLED: &[&str] = &["always", "madvise", "never"];
const DEFRAG: &[&str] = &["always", "defer", "defer+madvise", "madvise", "never"];
const SHMEM: &[&str] = &["always", "within_size", "advise", "never", "deny", "force"];
const THP: &[(&str, Attribute)] = &[
    ("enabled", Attribute::Enabled),
    ("defrag", Attribute::Defrag),
    ("use_zero_page", Attribute::UseZeroPage),
    ("hpage_pmd_size", Attribute::HpagePmdSize),
    ("shmem_enabled", Attribute::ShmemEnabled),
];
const KHUGEPAGED: &[(&str, KhugepagedAttribute)] = &[
    ("defrag", KhugepagedAttribute::Defrag),
    ("max_ptes_none", KhugepagedAttribute::MaxPtesNone),
    ("max_ptes_swap", KhugepagedAttribute::MaxPtesSwap),
    ("max_ptes_shared", KhugepagedAttribute::MaxPtesShared),
    ("pages_to_scan", KhugepagedAttribute::PagesToScan),
    (
        "scan_sleep_millisecs",
        KhugepagedAttribute::ScanSleepMillisecs,
    ),
    (
        "alloc_sleep_millisecs",
        KhugepagedAttribute::AllocSleepMillisecs,
    ),
];
const HUGEPOOL: &[(&str, HugepageAttribute)] = &[
    ("nr_hugepages", HugepageAttribute::Total),
    ("nr_overcommit_hugepages", HugepageAttribute::Overcommit),
    ("free_hugepages", HugepageAttribute::Free),
    ("resv_hugepages", HugepageAttribute::Reserved),
    ("surplus_hugepages", HugepageAttribute::Surplus),
];

impl Attribute {
    const fn read_only(self) -> bool {
        matches!(
            self,
            Self::HpagePmdSize
                | Self::Hugepage(
                    _,
                    HugepageAttribute::Free
                        | HugepageAttribute::Reserved
                        | HugepageAttribute::Surplus
                )
        )
    }

    fn choices(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Enabled => Some(ENABLED),
            Self::Defrag => Some(DEFRAG),
            Self::ShmemEnabled => Some(SHMEM),
            _ => None,
        }
    }
}

impl<P: MmProvider> MmSysfs<P> {
    /// Binds a provider and the architecture's inclusive khugepaged PTE limit.
    pub const fn new(provider: P, max_ptes: u32) -> Self {
        Self { provider, max_ptes }
    }

    /// Enumerates a directory without allocating or reading live counter values.
    /// A nonexistent pool has no children. Ordering is stable catalog order.
    pub fn entries(&self, directory: Directory) -> impl Iterator<Item = Entry<'_>> {
        (0..).map_while(move |index| self.entry(directory, index))
    }

    /// Looks up exactly one component; no normalization or path traversal occurs.
    pub fn lookup(&self, directory: Directory, name: &str) -> Option<Node> {
        self.entries(directory)
            .find(|entry| entry.name == name)
            .map(|entry| entry.node)
    }

    fn entry(&self, directory: Directory, index: usize) -> Option<Entry<'_>> {
        let (name, node) = match directory {
            Directory::Root => match index {
                0 => (
                    "transparent_hugepage",
                    Node::Directory(Directory::TransparentHugepage),
                ),
                1 => ("hugepages", Node::Directory(Directory::Hugepages)),
                _ => return None,
            },
            Directory::TransparentHugepage if index == THP.len() => {
                ("khugepaged", Node::Directory(Directory::Khugepaged))
            }
            Directory::TransparentHugepage => {
                let &(name, attr) = THP.get(index)?;
                (name, Node::Attribute(attr))
            }
            Directory::Khugepaged => {
                let &(name, attr) = KHUGEPAGED.get(index)?;
                (name, Node::Attribute(Attribute::Khugepaged(attr)))
            }
            Directory::Hugepages => (
                self.provider.hugepage_pool_name(index)?,
                Node::Directory(Directory::Hugepage(index)),
            ),
            Directory::Hugepage(pool) => {
                self.provider.hugepage_pool_name(pool)?;
                let &(name, attr) = HUGEPOOL.get(index)?;
                (name, Node::Attribute(Attribute::Hugepage(pool, attr)))
            }
        };
        Some(Entry { name, node })
    }

    fn exists(&self, attribute: Attribute) -> bool {
        match attribute {
            Attribute::Hugepage(index, _) => self.provider.hugepage_pool_name(index).is_some(),
            _ => true,
        }
    }

    /// Reads fresh provider state and renders the attribute, or `None` for an
    /// absent pool. No snapshots or shadow values are retained by the tree.
    pub fn read(&self, attribute: Attribute) -> Option<String> {
        if !self.exists(attribute) {
            return None;
        }
        let value = self.provider.read(attribute);
        Some(match attribute.choices() {
            Some(names) => render_choices(names, usize::try_from(value).unwrap_or(usize::MAX)),
            None => format!("{value}\n"),
        })
    }

    /// Checks existence and read-only policy before parsing, then applies one
    /// admitted request. Invalid input never reaches the provider.
    pub fn write(&self, attribute: Attribute, data: &[u8]) -> Result<(), WriteError<P::Error>> {
        if !self.exists(attribute) {
            return Err(WriteError::NotFound);
        }
        if attribute.read_only() {
            return Err(WriteError::ReadOnly);
        }
        let value = if let Some(names) = attribute.choices() {
            match_choice(data, names).map(|index| index as u64)
        } else {
            match attribute {
                Attribute::UseZeroPage | Attribute::Khugepaged(KhugepagedAttribute::Defrag) => {
                    parse_flag(data).map(u64::from)
                }
                Attribute::Khugepaged(kind) => {
                    let max = match kind {
                        KhugepagedAttribute::MaxPtesNone
                        | KhugepagedAttribute::MaxPtesSwap
                        | KhugepagedAttribute::MaxPtesShared => self.max_ptes,
                        _ => u32::MAX,
                    };
                    parse_bounded_u32(data, max)
                        .filter(|value| kind != KhugepagedAttribute::PagesToScan || *value != 0)
                        .map(u64::from)
                }
                _ => parse_decimal(data),
            }
        }
        .ok_or(WriteError::InvalidInput)?;
        self.provider
            .write(attribute, value)
            .map_err(WriteError::Provider)
    }
}
