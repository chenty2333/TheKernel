//! Filesystem providers admitted by TheKernel's mount layer.
//!
//! Keep one catalog for legacy mount and fsopen admission and
//! `/proc/filesystems`. The mount adapters own the caller-specific syntax,
//! capability checks, and access to live devices and namespaces.

use tk_linux_pseudofs::inventory::FilesystemType;

/// Registration order matters for the Linux-style procfs inventory.
/// `requires_device` is FS_REQUIRES_DEV, not whether mount takes a source.
pub(crate) const FILESYSTEM_TYPES: &[FilesystemType<'static>] = &[
    FilesystemType {
        name: "devpts",
        requires_device: false,
    },
    FilesystemType {
        name: "tmpfs",
        requires_device: false,
    },
    FilesystemType {
        name: "hugetlbfs",
        requires_device: false,
    },
    FilesystemType {
        name: "bpf",
        requires_device: false,
    },
    FilesystemType {
        name: "cgroup",
        requires_device: false,
    },
    FilesystemType {
        name: "cgroup2",
        requires_device: false,
    },
    FilesystemType {
        name: "tracefs",
        requires_device: false,
    },
    FilesystemType {
        name: "debugfs",
        requires_device: false,
    },
    FilesystemType {
        name: "mqueue",
        requires_device: false,
    },
    FilesystemType {
        name: "rpc_pipefs",
        requires_device: false,
    },
    FilesystemType {
        name: "proc",
        requires_device: false,
    },
    FilesystemType {
        name: "sysfs",
        requires_device: false,
    },
    FilesystemType {
        name: "vfat",
        requires_device: true,
    },
    FilesystemType {
        name: "ext4",
        requires_device: true,
    },
    FilesystemType {
        name: "btrfs",
        requires_device: true,
    },
    FilesystemType {
        name: "xfs",
        requires_device: true,
    },
    FilesystemType {
        name: "fuse",
        requires_device: false,
    },
    FilesystemType {
        name: "nfs4",
        requires_device: false,
    },
    FilesystemType {
        name: "overlay",
        requires_device: false,
    },
];

/// Whether mount and fsopen recognize the given provider or FAT alias.
pub(crate) fn has_filesystem_type(name: &str) -> bool {
    let canonical = match name {
        "fat" | "msdos" => "vfat",
        _ => name,
    };
    FILESYSTEM_TYPES.iter().any(|entry| entry.name == canonical)
}
