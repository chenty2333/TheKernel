//! Text records for filesystem, swap and block-device inventories.

use alloc::{format, string::String, vec::Vec};
use core::fmt::Write;

/// One registered filesystem type for `/proc/filesystems`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilesystemType<'a> {
    pub name: &'a str,
    pub requires_device: bool,
}

/// Renders the supplied filesystem types in registration order. Types that
/// do not need a block device have a `nodev` marker.
pub fn render_filesystems<'a>(types: impl IntoIterator<Item = FilesystemType<'a>>) -> String {
    let mut out = String::new();
    for FilesystemType {
        name,
        requires_device,
    } in types
    {
        let marker = if requires_device { "" } else { "nodev" };
        let _ = writeln!(out, "{marker}\t{name}");
    }
    out
}

/// Column header for `/proc/swaps`.
pub const SWAPS_HEADER: &[u8] = b"Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

/// One active regular-file swap entry. The path is raw filesystem bytes;
/// capacity and usage are in kB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwapEntry<'a> {
    pub path: &'a [u8],
    pub size_kb: usize,
    pub used_kb: usize,
    pub priority: i16,
}

/// Appends a `/proc/swaps` row, octal-escaping path separators while
/// preserving non-UTF-8 bytes. The path width uses the escaped byte count.
pub fn push_swap_row(out: &mut Vec<u8>, entry: SwapEntry<'_>) {
    let start = out.len();
    for &byte in entry.path {
        let escape: &[u8] = match byte {
            b' ' => b"\\040",
            b'\t' => b"\\011",
            b'\n' => b"\\012",
            b'\\' => b"\\134",
            _ => {
                out.push(byte);
                continue;
            }
        };
        out.extend_from_slice(escape);
    }
    let width = out.len() - start;
    let spacing = 40usize.saturating_sub(width).max(1);
    out.resize(out.len() + spacing, b' ');
    let SwapEntry {
        size_kb,
        used_kb,
        priority,
        ..
    } = entry;
    let tail = format!(
        "file\t\t{size_kb}\t{}{used_kb}\t{}{priority}\n",
        if size_kb < 10_000_000 { "\t" } else { "" },
        if used_kb < 10_000_000 { "\t" } else { "" },
    );
    out.extend_from_slice(tail.as_bytes());
}

/// The seventeen Linux block I/O counters in ABI order.
///
/// The caller supplies read and write groups (operations, merges, sectors,
/// milliseconds), in-flight I/Os, I/O and weighted I/O milliseconds, the
/// discard group (same four units), then flush operations and milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockStat {
    pub fields: [u64; 17],
}

/// Renders a block device's sysfs `stat` attribute.
pub fn render_block_stat(stat: BlockStat) -> String {
    let mut out = String::new();
    push_block_fields(&mut out, stat);
    out
}

/// Appends one `/proc/diskstats` row, using the very same block counter order
/// as its sysfs counterpart.
pub fn push_diskstats_row(out: &mut String, major: u32, minor: u32, name: &str, stat: BlockStat) {
    let _ = write!(out, "{major:4} {minor:7} {name} ");
    push_block_fields(out, stat);
}

fn push_block_fields(out: &mut String, stat: BlockStat) {
    for (index, value) in stat.fields.into_iter().enumerate() {
        let _ = write!(out, "{}{value}", if index == 0 { "" } else { " " });
    }
    out.push('\n');
}
