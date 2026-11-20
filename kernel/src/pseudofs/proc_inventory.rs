//! Linux-formatted inventories, without inventing loaded modules or providers.
//! Format facts: Linux 7.2.3 fs/filesystems.c and kernel/module/procfs.c.

use alloc::sync::Arc;

use tk_linux_pseudofs::inventory::render_filesystems;

use super::{DirMapping, SimpleFile, SimpleFs};
use crate::mounts::filesystems::FILESYSTEM_TYPES;

pub(super) fn register(root: &mut DirMapping, fs: &Arc<SimpleFs>) {
    root.add(
        "filesystems",
        SimpleFile::new_regular(fs.clone(), || {
            Ok(render_filesystems(FILESYSTEM_TYPES.iter().copied()))
        }),
    );
    // All providers are linked into the image. Linux lists loaded modules,
    // not built-in drivers; the empty set is an empty file with no header.
    root.add("modules", SimpleFile::new_regular(fs.clone(), || Ok("")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mounts::filesystems::has_filesystem_type;

    #[test]
    fn inventory_and_mount_share_unique_providers() {
        for (index, entry) in FILESYSTEM_TYPES.iter().enumerate() {
            assert!(
                !FILESYSTEM_TYPES[..index]
                    .iter()
                    .any(|other| other.name == entry.name)
            );
            assert!(has_filesystem_type(entry.name));
            assert_eq!(
                entry.requires_device,
                matches!(entry.name, "ext4" | "vfat" | "btrfs" | "xfs")
            );
        }
        for needed in ["proc", "cgroup2"] {
            assert!(
                FILESYSTEM_TYPES
                    .iter()
                    .any(|entry| entry.name == needed && !entry.requires_device)
            );
        }
        for alias in ["fat", "msdos"] {
            assert!(has_filesystem_type(alias));
            assert!(!FILESYSTEM_TYPES.iter().any(|entry| entry.name == alias));
        }
        assert!(!has_filesystem_type("not-a-filesystem"));
    }
}
