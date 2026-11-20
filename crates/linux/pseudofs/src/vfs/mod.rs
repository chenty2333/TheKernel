//! Live pseudo-filesystem inode, directory and file operations for axfs VFS.
//!
//! Providers supply names and generated values. This module owns inode
//! identity, metadata and xattrs, VFS entry construction and cache-policy
//! forwarding, and bounded value-file operations. Device and actor policy
//! are the caller's responsibility.

mod dir;
mod file;
mod fs;

use alloc::sync::Arc;
use core::time::Duration;

use axfs_ng_vfs::{DirNodeOps, FileNodeOps, WeakDirEntry};
pub use dir::{ChainedDirOps, ChildNames, DirMapping, SimpleDir, SimpleDirOps, try_boxed_names};
pub use file::{RwFile, SimpleFile, SimpleFileOperation, SimpleFileOps};
pub use fs::{SimpleFs, SimpleFsNode, pseudo_stat_fs};
use lock_api::RawMutex;

/// Low-level services available to pseudo-inode state.
///
/// The kernel supplies its existing sleeping lock and clock; hosted callers
/// can use a host lock and a deterministic clock. Neither primitive decides
/// namespace, device, or authorization policy.
pub trait Runtime: 'static {
    /// Lock used for short inode metadata and filesystem bookkeeping operations.
    type RawMutex: RawMutex + Send + Sync;

    /// Current wall-clock time for inode timestamps.
    fn wall_time() -> Duration;
}

/// Builds directory operations for a particular dentry.
/// The maker retains inode state separately from the dentry.
pub type DirMaker = Arc<dyn Fn(WeakDirEntry) -> Arc<dyn DirNodeOps> + Send + Sync>;

/// An enum containing either a directory ([`DirMaker`]) or a file (`Arc<dyn
/// FileNodeOps>`).
#[derive(Clone)]
pub enum NodeOpsMux {
    /// A directory node.
    Dir(DirMaker),
    /// A file node.
    File(Arc<dyn FileNodeOps>),
}

impl From<DirMaker> for NodeOpsMux {
    fn from(maker: DirMaker) -> Self {
        Self::Dir(maker)
    }
}

impl<T: FileNodeOps> From<Arc<T>> for NodeOpsMux {
    fn from(ops: Arc<T>) -> Self {
        Self::File(ops)
    }
}

#[cfg(test)]
struct Host;

#[cfg(test)]
impl Runtime for Host {
    type RawMutex = spin::Mutex<()>;

    fn wall_time() -> Duration {
        Duration::ZERO
    }
}
