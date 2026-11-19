//! Active regular-file swap rows. Resolve paths after registry unlock.

use alloc::vec::Vec;

use axfs_ng_vfs::VfsResult;
use tk_linux_pseudofs::inventory::{SWAPS_HEADER, SwapEntry, push_swap_row};

pub(super) fn swaps() -> VfsResult<Vec<u8>> {
    let entries = crate::mm::swap_devices()?;
    let mut out = SWAPS_HEADER.to_vec();
    for entry in entries {
        let path = entry.location.absolute_path()?;
        push_swap_row(
            &mut out,
            SwapEntry {
                path: path.as_bytes(),
                size_kb: entry.total_bytes / 1024,
                used_kb: entry.used_bytes / 1024,
                priority: entry.priority,
            },
        );
    }
    Ok(out)
}
