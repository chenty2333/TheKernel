//! Basic virtual filesystem support

pub(crate) mod block_inventory;
mod block_statistics;
pub mod cgroup;
#[cfg(any(feature="pmu",feature="hwp-uclamp"))]
mod cpu_idle;
#[cfg(any(feature="pmu",feature="hwp-uclamp"))]
mod cpu_frequency;
#[cfg(any(feature="pmu",feature="hwp-uclamp"))]
mod cpu_thermal;
pub mod dev;
mod device;
pub(crate) mod device_registry;
mod graphics_metrics;
mod mm_sysfs;
pub(crate) mod hugetlb;
pub(crate) mod mqueue;
mod pci_sysfs;
mod pci_resources;
mod usb_sysfs;
mod net_sysfs;
mod bluetooth_sysfs;
pub(crate) mod nsfs;
pub(crate) mod proc;
mod proc_exe;
mod proc_capabilities;
mod proc_net_sysctl;
mod proc_ownership;
#[cfg(test)]
mod overlay_userxattr_tests;
mod proc_inventory;
mod proc_interrupts;
mod proc_memory;
mod proc_swap;
mod proc_net;
mod proc_inet;
mod proc_unix;
mod proc_task_memory;
pub(crate) mod rpc_pipefs;
pub(crate) mod sys;
pub(crate) mod tmp;
pub(crate) mod trace;

use alloc::sync::Arc;

use axerrno::LinuxResult;
use axfs::FsContext;
use axfs_ng_vfs::{Filesystem, FsPath, NodePermission};
pub use tmp::MemoryFs;

pub(crate) use self::proc::{
    ProcDirProcess, ProcNamespaceKind, ProcNamespaceObject, ProcNamespaceTarget,
    bpf_network_namespace_from_fd, check_proc_pid_dir_search, namespace_target_from_proc_file,
    proc_namespace_location_from_object, process_data_from_proc_dir,
};
pub use self::device::*;
pub use tk_linux_pseudofs::vfs::{
    ChildNames, DirMaker, DirMapping, NodeOpsMux, RwFile, SimpleDirOps, SimpleFileOperation,
    SimpleFileOps, pseudo_stat_fs, try_boxed_names,
};
use crate::mounts;

/// TheKernel's sleeping lock and wall clock for pseudo-inode state.
pub struct KernelPseudoRuntime;

impl tk_linux_pseudofs::vfs::Runtime for KernelPseudoRuntime {
    type RawMutex = axsync::RawMutex;

    fn wall_time() -> core::time::Duration {
        axhal::time::wall_time()
    }
}

pub type SimpleFs = tk_linux_pseudofs::vfs::SimpleFs<KernelPseudoRuntime>;
pub type SimpleFsNode = tk_linux_pseudofs::vfs::SimpleFsNode<KernelPseudoRuntime>;
pub type SimpleDir<O> = tk_linux_pseudofs::vfs::SimpleDir<O, KernelPseudoRuntime>;
pub type SimpleFile = tk_linux_pseudofs::vfs::SimpleFile<KernelPseudoRuntime>;

const DIR_PERMISSION: NodePermission = NodePermission::from_bits_truncate(0o755);
const VAR_TMP_CAPACITY_BYTES: u64 = 512 * 1024 * 1024;

fn is_missing_path_error(error: axfs_ng_vfs::VfsError) -> bool {
    error.canonicalize() == axfs_ng_vfs::VfsError::NotFound
}

fn ensure_dir(fs: &FsContext, path: &FsPath) -> LinuxResult<()> {
    match fs.resolve(path) {
        Ok(_) => Ok(()),
        Err(error) if is_missing_path_error(error) => {
            fs.create_dir(path, DIR_PERMISSION)?;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn mount_at(fs: &FsContext, path: &FsPath, mount_fs: Filesystem) -> LinuxResult<()> {
    ensure_dir(fs, path)?;
    let target = fs.resolve(path)?;
    let mountpoint = mounts::new_detached_with_flags(
        &mount_fs,
        0,
        mounts::MountMetadata::try_from_parts(
            FsPath::new(mount_fs.name().as_bytes()),
            mount_fs.name(),
            FsPath::new(b"/"),
            "",
        )?,
    )?;
    mounts::attach_tree_and_record(&mountpoint, &target)?;
    info!("Mounted {} at {}", mount_fs.name(), path.as_bytes().escape_ascii());
    Ok(())
}

/// Mount all filesystems
pub fn mount_all(
    fs: &FsContext,
    pid_ns: Arc<crate::task::PidNamespace>,
) -> LinuxResult<()> {
    info!("Initialize pseudofs...");

    mount_at(fs, FsPath::new(b"/dev"), dev::new_devfs())?;
    mount_at(fs, FsPath::new(b"/dev/pts"),
        dev::tty::new_devpts(dev::tty::DevPtsOptions::boot())?)?;
    let tmp_permission = NodePermission::from_bits_truncate(0o1777);
    mount_at(
        fs,
        FsPath::new(b"/dev/shm"),
        tmp::MemoryFs::new_with_permission(tmp_permission)?,
    )?;
    mount_at(
        fs,
        FsPath::new(b"/tmp"),
        tmp::MemoryFs::new_with_permission(tmp_permission)?,
    )?;
    ensure_dir(fs, FsPath::new(b"/var"))?;
    mount_at(
        fs,
        FsPath::new(b"/var/tmp"),
        tmp::MemoryFs::new_with_permission_and_capacity(
            tmp_permission,
            Some(VAR_TMP_CAPACITY_BYTES),
        )?,
    )?;
    mount_at(fs, FsPath::new(b"/proc"), proc::new_procfs(pid_ns))?;

    mount_at(fs, FsPath::new(b"/sys"), sys::new_sysfs())?;
    // fusectl is a real dynamic control filesystem.  Its non-cacheable
    // numeric connection directories disappear as daemon connections die.
    mount_at(
        fs,
        FsPath::new(b"/sys/fs/fuse/connections"),
        dev::fuse::new_fusectl(),
    )?;
    mount_at(
        fs,
        FsPath::new(b"/sys/kernel/tracing"),
        trace::new_tracefs(),
    )?;
    // Linux tooling commonly reaches the same tracefs instance through the
    // debugfs-compatible path.
    mount_at(
        fs,
        FsPath::new(b"/sys/kernel/debug/tracing"),
        trace::new_tracefs(),
    )?;
    mount_at(
        fs,
        FsPath::new(b"/sys/kernel/debug/dri/0"),
        graphics_metrics::new_graphics_metricsfs(),
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use axerrno::{AxError, LinuxError};

    use super::is_missing_path_error;

    #[test]
    fn only_not_found_errors_allow_directory_creation() {
        assert!(is_missing_path_error(AxError::NotFound));
        assert!(is_missing_path_error(AxError::from(LinuxError::ENOENT)));
        assert!(!is_missing_path_error(AxError::from(LinuxError::EIO)));
        assert!(!is_missing_path_error(AxError::from(LinuxError::EEXIST)));
    }
}

mod acpi;

mod acpi_thermal;
