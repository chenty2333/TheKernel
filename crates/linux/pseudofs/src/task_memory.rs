//! Per-task memory layouts from Linux `fs/proc/task_mmu.c` and `fs/proc/array.c`.

use alloc::{format, string::String};
use core::fmt::Write;

/// The five observed counters in `/proc/<pid>/statm`, in base pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Statm {
    pub size: usize,
    pub resident: usize,
    pub shared: usize,
    pub text: usize,
    pub data_stack: usize,
}

/// Renders the seven-field `statm` record, including the two legacy zeroes.
pub fn render_statm(value: &Statm) -> String {
    format!(
        "{} {} {} {} 0 {} 0\n",
        value.size, value.resident, value.shared, value.text, value.data_stack
    )
}

/// Where a resident page's bytes are accounted, following Linux
/// `smaps_account()`'s anon / file / shmem split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKind {
    Anon,
    File,
    Shmem,
}

/// One resident leaf (a 4 KiB PTE or a 2 MiB PMD) observed in a VMA.
#[derive(Clone, Copy, Debug)]
pub struct ResidentLeaf {
    pub kind: PageKind,
    pub bytes: usize,
    /// CoW owners of the frame; 1 when the frame is not fork-shared.
    pub owners: usize,
    /// The VMA itself is `MAP_SHARED`, so its pages are reported as shared
    /// even when this process is their only mapper.
    pub shared_vma: bool,
    pub huge: bool,
}

/// Linux `struct mem_size_stats`, in bytes. PSS is `bytes / owners` per leaf
/// rather than Linux's fixed-point `PSS_SHIFT` accumulator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemSizeStats {
    pub resident: usize,
    pub pss: usize,
    pub pss_dirty: usize,
    pub pss_anon: usize,
    pub pss_file: usize,
    pub pss_shmem: usize,
    pub shared_clean: usize,
    pub shared_dirty: usize,
    pub private_clean: usize,
    pub private_dirty: usize,
    pub referenced: usize,
    pub anonymous: usize,
    pub lazyfree: usize,
    pub anonymous_thp: usize,
    pub shmem_thp: usize,
    pub file_thp: usize,
    pub swap: usize,
    pub swap_pss: usize,
    pub locked: usize,
}

impl MemSizeStats {
    /// Accounts one leaf, preserving the profile's dirty/reference assumptions.
    pub fn add_leaf(&mut self, leaf: ResidentLeaf) {
        let dirty = match leaf.kind {
            // Anonymous and shmem pages are dirty from first write; this
            // kernel keeps no per-PTE dirty bit to refine file pages.
            PageKind::Anon | PageKind::Shmem => true,
            PageKind::File => false,
        };
        let shared = leaf.shared_vma || leaf.owners > 1;
        let pss = leaf.bytes / leaf.owners.max(1);
        self.resident += leaf.bytes;
        self.pss += pss;
        self.referenced += leaf.bytes;
        if dirty {
            self.pss_dirty += pss;
        }
        match leaf.kind {
            PageKind::Anon => {
                self.pss_anon += pss;
                self.anonymous += leaf.bytes;
                if leaf.huge {
                    self.anonymous_thp += leaf.bytes;
                }
            }
            PageKind::File => {
                self.pss_file += pss;
                if leaf.huge {
                    self.file_thp += leaf.bytes;
                }
            }
            PageKind::Shmem => {
                self.pss_shmem += pss;
                if leaf.huge {
                    self.shmem_thp += leaf.bytes;
                }
            }
        }
        match (shared, dirty) {
            (true, true) => self.shared_dirty += leaf.bytes,
            (true, false) => self.shared_clean += leaf.bytes,
            (false, true) => self.private_dirty += leaf.bytes,
            (false, false) => self.private_clean += leaf.bytes,
        }
    }

    /// Adds the byte counters of another record to this rollup.
    pub fn merge(&mut self, other: &Self) {
        macro_rules! add {
            ($($field:ident),* $(,)?) => { $( self.$field += other.$field; )* };
        }
        add!(
            resident,
            pss,
            pss_dirty,
            pss_anon,
            pss_file,
            pss_shmem,
            shared_clean,
            shared_dirty,
            private_clean,
            private_dirty,
            referenced,
            anonymous,
            lazyfree,
            anonymous_thp,
            shmem_thp,
            file_thp,
            swap,
            swap_pss,
            locked,
        );
    }
}

fn kb_field(out: &mut String, label: &str, bytes: usize) {
    let label = format!("{label}:");
    let _ = writeln!(out, "{label:<16}{:>8} kB", bytes / 1024);
}

/// Linux `__show_smap()`: the field block shared by `smaps` and
/// `smaps_rollup`. The rollup adds the three Pss_{Anon,File,Shmem} rows.
fn push_smap_fields(out: &mut String, stats: &MemSizeStats, rollup: bool) {
    kb_field(out, "Rss", stats.resident);
    kb_field(out, "Pss", stats.pss);
    kb_field(out, "Pss_Dirty", stats.pss_dirty);
    if rollup {
        kb_field(out, "Pss_Anon", stats.pss_anon);
        kb_field(out, "Pss_File", stats.pss_file);
        kb_field(out, "Pss_Shmem", stats.pss_shmem);
    }
    kb_field(out, "Shared_Clean", stats.shared_clean);
    kb_field(out, "Shared_Dirty", stats.shared_dirty);
    kb_field(out, "Private_Clean", stats.private_clean);
    kb_field(out, "Private_Dirty", stats.private_dirty);
    kb_field(out, "Referenced", stats.referenced);
    kb_field(out, "Anonymous", stats.anonymous);
    // KSM merging is not implemented, so the KSM row is structurally zero.
    kb_field(out, "KSM", 0);
    kb_field(out, "LazyFree", stats.lazyfree);
    kb_field(out, "AnonHugePages", stats.anonymous_thp);
    kb_field(out, "ShmemPmdMapped", stats.shmem_thp);
    kb_field(out, "FilePmdMapped", stats.file_thp);
    // Per-VMA hugetlb accounting (Shared_Hugetlb / Private_Hugetlb) belongs
    // to the hugetlb pseudofs owner; it is structurally zero until wired.
    kb_field(out, "Shared_Hugetlb", 0);
    // Linux prints this label with a trailing space and a width-7 value.
    let _ = writeln!(out, "{:<17}{:>7} kB", "Private_Hugetlb:", 0);
    kb_field(out, "Swap", stats.swap);
    kb_field(out, "SwapPss", stats.swap_pss);
    kb_field(out, "Locked", stats.locked);
}

/// `smaps` record for one VMA, in Linux `show_smap()` order.
pub fn push_smap_record(
    out: &mut String,
    size: usize,
    stats: &MemSizeStats,
    thp_eligible: bool,
    vm_flags: &str,
) {
    kb_field(out, "Size", size);
    // The x86_64 profile reports the base page size for both rows.
    kb_field(out, "KernelPageSize", 4096);
    kb_field(out, "MMUPageSize", 4096);
    push_smap_fields(out, stats, false);
    let _ = writeln!(out, "THPeligible:    {:>8}", u8::from(thp_eligible));
    let _ = writeln!(out, "VmFlags: {vm_flags}");
}

/// `smaps_rollup` tail record: one `[rollup]` header, then the summed fields.
pub fn push_smaps_rollup(out: &mut String, vma_start: usize, vma_end: usize, stats: &MemSizeStats) {
    // Linux seq_setwidth(72) pads the header prefix to column 72 before the
    // "[rollup]" tag.
    let prefix = format!("{vma_start:08x}-{vma_end:08x} ---p 00000000 00:00 0 ");
    out.push_str(&prefix);
    out.extend(core::iter::repeat_n(
        ' ',
        72usize.saturating_sub(prefix.len()),
    ));
    out.push_str("[rollup]\n");
    push_smap_fields(out, stats, true);
}

/// Per-VMA transparent-huge-page advice as reported in `VmFlags`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HugePageAdvice {
    #[default]
    Default,
    Huge,
    NoHuge,
}

/// Observations about one VMA used to emit the `VmFlags` row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VmaFlags {
    pub read: bool,
    pub write: bool,
    pub execute: bool,
    pub shared: bool,
    pub growsdown: bool,
    pub locked: bool,
    pub dontfork: bool,
    pub wipe_on_fork: bool,
    pub dontdump: bool,
    pub hugepage_advice: HugePageAdvice,
}

/// Emits the modelled `VmFlags` bits in Linux order, with a trailing space
/// after each flag. Without distinct VM_MAY* observations, the profile
/// approximates `mr`/`mw`/`me` from the current protection.
pub fn render_vm_flags(flags: &VmaFlags) -> String {
    let items = [
        (flags.read, "rd"),
        (flags.write, "wr"),
        (flags.execute, "ex"),
        (flags.shared, "sh"),
        (true, "mr"),
        (flags.write, "mw"),
        (flags.execute, "me"),
        (flags.shared, "ms"),
        (flags.growsdown, "gd"),
        (flags.locked, "lo"),
        (flags.dontfork, "dc"),
        (!flags.shared && flags.write, "ac"),
        (flags.wipe_on_fork, "wf"),
        (flags.dontdump, "dd"),
        (matches!(flags.hugepage_advice, HugePageAdvice::Huge), "hg"),
        (
            matches!(flags.hugepage_advice, HugePageAdvice::NoHuge),
            "nh",
        ),
    ];
    let mut text = String::new();
    for (on, name) in items {
        if on {
            text.push_str(name);
            text.push(' ');
        }
    }
    text
}

/// Observations for the memory block of `/proc/<pid>/status`, all in kB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskMemSnapshot {
    pub peak_vm_kb: usize,
    pub vm_kb: usize,
    pub locked_kb: usize,
    pub peak_rss_kb: usize,
    pub rss_kb: usize,
    pub anon_kb: usize,
    pub file_kb: usize,
    pub shmem_kb: usize,
    pub data_kb: usize,
    pub stack_kb: usize,
    pub exe_kb: usize,
    pub lib_kb: usize,
    pub swap_kb: usize,
}

/// Renders the Linux `task_mem()` memory block, from VmPeak to HugetlbPages.
pub fn render_task_mem(v: &TaskMemSnapshot) -> String {
    let mut out = String::new();
    let rows: [(&str, usize); 16] = [
        ("VmPeak", v.peak_vm_kb),
        ("VmSize", v.vm_kb),
        ("VmLck", v.locked_kb),
        // mm->pinned_vm (FOLL_LONGTERM pins) is not tracked per mm.
        ("VmPin", 0),
        ("VmHWM", v.peak_rss_kb),
        ("VmRSS", v.rss_kb),
        ("RssAnon", v.anon_kb),
        ("RssFile", v.file_kb),
        ("RssShmem", v.shmem_kb),
        ("VmData", v.data_kb),
        ("VmStk", v.stack_kb),
        ("VmExe", v.exe_kb),
        ("VmLib", v.lib_kb),
        // Page-table bytes are a global allocator class, not per mm.
        ("VmPTE", 0),
        ("VmSwap", v.swap_kb),
        // HUGETLB_PENDING: hugetlb's per-mm usage belongs to the hugetlb
        // pseudofs owner; structurally zero until that wiring lands.
        ("HugetlbPages", 0),
    ];
    for (name, kb) in rows {
        let _ = writeln!(out, "{name}:\t{kb:>8} kB");
    }
    out
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;

    use super::*;

    fn leaf(kind: PageKind, bytes: usize, owners: usize, shared_vma: bool) -> ResidentLeaf {
        ResidentLeaf {
            kind,
            bytes,
            owners,
            shared_vma,
            huge: false,
        }
    }

    fn field(text: &str, name: &str) -> String {
        text.lines()
            .find(|line| line.split(':').next() == Some(name))
            .unwrap_or_else(|| panic!("missing smaps row {name}"))
            .to_string()
    }

    #[test]
    fn smaps_record_uses_linux_order_and_eight_wide_kb_values() {
        let mut stats = MemSizeStats::default();
        stats.add_leaf(leaf(PageKind::Anon, 8192, 1, false));
        stats.swap = 16384;
        stats.swap_pss = 16384;
        stats.locked = 4096;
        let mut text = String::new();
        push_smap_record(&mut text, 32768, &stats, true, "rd wr mr mw ac ");
        let names: alloc::vec::Vec<&str> = text
            .lines()
            .filter_map(|line| line.split(':').next())
            .collect();
        assert_eq!(
            names,
            [
                "Size",
                "KernelPageSize",
                "MMUPageSize",
                "Rss",
                "Pss",
                "Pss_Dirty",
                "Shared_Clean",
                "Shared_Dirty",
                "Private_Clean",
                "Private_Dirty",
                "Referenced",
                "Anonymous",
                "KSM",
                "LazyFree",
                "AnonHugePages",
                "ShmemPmdMapped",
                "FilePmdMapped",
                "Shared_Hugetlb",
                "Private_Hugetlb",
                "Swap",
                "SwapPss",
                "Locked",
                "THPeligible",
                "VmFlags",
            ]
        );
        // Rows are "label:" padded to 16, then a width-8 value and " kB".
        assert_eq!(
            field(&text, "Size"),
            format!("Size:{}32 kB", " ".repeat(17))
        );
        assert_eq!(
            field(&text, "Swap"),
            format!("Swap:{}16 kB", " ".repeat(17))
        );
        assert_eq!(
            field(&text, "Private_Hugetlb"),
            format!("Private_Hugetlb:{}0 kB", " ".repeat(7))
        );
        assert_eq!(
            field(&text, "THPeligible"),
            format!("THPeligible:{}1", " ".repeat(11))
        );
        assert_eq!(field(&text, "VmFlags"), "VmFlags: rd wr mr mw ac ");
    }

    #[test]
    fn anon_private_leaf_is_dirty_and_fork_shared_leaf_is_shared_with_pss_divided() {
        let mut stats = MemSizeStats::default();
        stats.add_leaf(leaf(PageKind::Anon, 4096, 1, false));
        stats.add_leaf(leaf(PageKind::Anon, 4096, 2, false));
        assert_eq!(stats.resident, 8192);
        assert_eq!(stats.anonymous, 8192);
        assert_eq!(stats.private_dirty, 4096);
        assert_eq!(stats.shared_dirty, 4096);
        // PSS: a 4 KiB leaf shared by two owners contributes 2 KiB.
        assert_eq!(stats.pss, 4096 + 2048);
        assert_eq!(stats.pss_anon, 4096 + 2048);
    }

    #[test]
    fn file_leaves_are_clean_and_shmem_leaves_are_dirty_in_the_right_bucket() {
        let mut stats = MemSizeStats::default();
        stats.add_leaf(leaf(PageKind::File, 4096, 1, false));
        stats.add_leaf(leaf(PageKind::Shmem, 4096, 1, true));
        assert_eq!(stats.private_clean, 4096);
        assert_eq!(stats.shared_dirty, 4096);
        assert_eq!(stats.pss_file, 4096);
        assert_eq!(stats.pss_shmem, 4096);
        assert_eq!(stats.pss_dirty, 4096);
    }

    #[test]
    fn rollup_header_pads_to_column_72_and_adds_per_kind_pss_rows() {
        let mut stats = MemSizeStats::default();
        stats.add_leaf(leaf(PageKind::Anon, 4096, 1, false));
        let mut text = String::new();
        push_smaps_rollup(&mut text, 0x40_0000, 0x40_9000, &stats);
        let header = text.lines().next().unwrap();
        assert_eq!(header.find("[rollup]"), Some(72));
        assert!(header.starts_with("00400000-00409000 ---p 00000000 00:00 0 "));
        assert!(text.contains("\nPss_Anon:"));
        assert!(text.contains("\nPss_Shmem:"));
        let names: alloc::vec::Vec<&str> = text
            .lines()
            .skip(1)
            .filter_map(|line| line.split(':').next())
            .collect();
        assert_eq!(names.first(), Some(&"Rss"));
        assert_eq!(names.last(), Some(&"Locked"));
    }
}
