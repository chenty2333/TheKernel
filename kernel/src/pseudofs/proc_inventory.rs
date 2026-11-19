//! Linux-formatted inventories, without inventing loaded modules or providers.
//! Format facts: Linux 7.2.3 fs/filesystems.c and kernel/module/procfs.c.

use alloc::sync::Arc;

use tk_linux_pseudofs::inventory::{FilesystemType, render_filesystems};

use super::{DirMapping, SimpleFile, SimpleFs};

pub(super) fn register(root: &mut DirMapping, fs: &Arc<SimpleFs>) {
    root.add(
        "filesystems",
        SimpleFile::new_regular(fs.clone(), || {
            Ok(render_filesystems(
                crate::syscall::fs::proc_filesystem_types().map(|(name, requires_device)| {
                    FilesystemType {
                        name,
                        requires_device,
                    }
                }),
            ))
        }),
    );
    // All providers are linked into the image. Linux lists loaded modules,
    // not built-in drivers; the empty set is an empty file with no header.
    root.add("modules", SimpleFile::new_regular(fs.clone(), || Ok("")));
}

#[cfg(test)]
mod tests {
    #[test]
    fn filesystem_inventory_uses_unique_mount_providers() {
        let providers: alloc::vec::Vec<_> = crate::syscall::fs::proc_filesystem_types().collect();
        for (index, (name, requires_device)) in providers.iter().enumerate() {
            assert!(!providers[..index].iter().any(|(other, _)| other == name));
            assert_eq!(
                *requires_device,
                matches!(*name, "ext4" | "vfat" | "btrfs" | "xfs")
            );
        }
        assert!(providers.contains(&("proc", false)));
        assert!(providers.contains(&("cgroup2", false)));
    }
}
