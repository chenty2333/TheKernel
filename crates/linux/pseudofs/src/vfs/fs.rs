use alloc::{string::String, sync::Arc, vec::Vec};
use core::{
    any::Any,
    sync::atomic::{AtomicU64, Ordering},
};

use axfs_ng_vfs::{
    DeviceId, DirEntry, DirNode, Filesystem, FilesystemOps, Metadata, MetadataUpdate, NodeOps,
    NodePermission, NodeType, NodeUserData, Reference, StatFs, VfsError, VfsResult, XattrProvider,
    XattrSetMode, path::MAX_NAME_LEN,
};
use hashbrown::HashMap;
use lock_api::Mutex;
use slab::Slab;

use super::{DirMaker, Runtime};

/// Returns statistics for a metadata-only pseudo filesystem.
pub fn pseudo_stat_fs(fs_type: u32) -> StatFs {
    StatFs {
        fs_type,
        block_size: 4096,
        blocks: 0,
        blocks_free: 0,
        blocks_available: 0,

        file_count: 0,
        free_file_count: 0,

        name_length: MAX_NAME_LEN as _,
        fragment_size: 4096,
        mount_flags: 0,
    }
}

/// A simple filesystem implementation that uses a slab allocator for inodes.
pub struct SimpleFs<R: Runtime> {
    name: String,
    fs_type: u32,
    inodes: Mutex<R::RawMutex, Slab<()>>,
    next_ephemeral_inode: AtomicU64,
    root: Mutex<R::RawMutex, Option<DirEntry>>,
}

impl<R: Runtime> SimpleFs<R> {
    /// Creates a new simple filesystem.
    pub fn new_with(
        name: String,
        fs_type: u32,
        root: impl FnOnce(Arc<Self>) -> DirMaker,
    ) -> Filesystem {
        let fs = Arc::new(Self {
            name,
            fs_type,
            inodes: Mutex::new(Slab::new()),
            // Keep fallibly constructed, non-cacheable nodes in a disjoint
            // inode range without growing the tracking slab.
            next_ephemeral_inode: AtomicU64::new(1 << 63),
            root: Mutex::new(None),
        });
        let root = root(fs.clone());
        fs.set_root(DirEntry::new_dir(
            |this| DirNode::new(root(this)),
            Reference::root(),
        ));
        Filesystem::new(fs)
    }

    fn set_root(&self, root: DirEntry) {
        *self.root.lock() = Some(root);
    }

    fn alloc_inode(&self) -> u64 {
        self.inodes.lock().insert(()) as u64 + 1
    }

    fn try_alloc_ephemeral_inode(&self) -> VfsResult<u64> {
        self.next_ephemeral_inode
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .map_err(|_| axfs_ng_vfs::VfsError::StorageFull)
    }

    fn release_inode(&self, ino: u64) {
        self.inodes.lock().remove(ino as usize - 1);
    }
}

impl<R: Runtime> FilesystemOps for SimpleFs<R> {
    fn name(&self) -> &str {
        &self.name
    }

    fn root_dir(&self) -> DirEntry {
        self.root.lock().clone().unwrap()
    }

    fn stat(&self) -> VfsResult<StatFs> {
        Ok(pseudo_stat_fs(self.fs_type))
    }

    fn unmount(&self) {
        self.root.lock().take();
    }
}

/// Filesystem node for [`SimpleFs`].
pub struct SimpleFsNode<R: Runtime> {
    fs: Arc<SimpleFs<R>>,
    ino: u64,
    tracked_inode: bool,
    metadata: Mutex<R::RawMutex, Metadata>,
    user_data: NodeUserData,
    // This is inode state, not driver state. An unlinked device Arc retains
    // its xattrs for old descriptors while a re-published generation gets a
    // fresh SimpleFsNode and therefore fresh ACL/xattr storage.
    xattrs: Mutex<R::RawMutex, HashMap<Vec<u8>, Vec<u8>>>,
}

impl<R: Runtime> SimpleFsNode<R> {
    /// Creates a new filesystem node.
    pub fn new(fs: Arc<SimpleFs<R>>, node_type: NodeType, mode: NodePermission) -> Self {
        let ino = fs.alloc_inode();
        let now = R::wall_time();
        let metadata = Metadata {
            device: 0,
            inode: ino,
            nlink: 1,
            mode,
            node_type,
            uid: 0,
            gid: 0,
            project_id: 0,
            size: 0,
            block_size: 0,
            blocks: 0,
            rdev: DeviceId::default(),
            atime: now.into(),
            btime: now.into(),
            mtime: now.into(),
            ctime: now.into(),
        };
        Self {
            fs,
            ino,
            tracked_inode: true,
            metadata: Mutex::new(metadata),
            user_data: NodeUserData::new(),
            xattrs: Mutex::new(HashMap::new()),
        }
    }

    /// Creates a userspace-triggered pseudo node without an abort-on-OOM slab
    /// growth. Ephemeral inode numbers are monotonic and intentionally not
    /// reused: a later constructor failure consumes an ID, avoiding rollback
    /// races and identity reuse without retaining any heap allocation.
    pub fn try_new(
        fs: Arc<SimpleFs<R>>,
        node_type: NodeType,
        mode: NodePermission,
    ) -> VfsResult<Self> {
        let ino = fs.try_alloc_ephemeral_inode()?;
        let now = R::wall_time();
        let metadata = Metadata {
            device: 0,
            inode: ino,
            nlink: 1,
            mode,
            node_type,
            uid: 0,
            gid: 0,
            project_id: 0,
            size: 0,
            block_size: 0,
            blocks: 0,
            rdev: DeviceId::default(),
            atime: now.into(),
            btime: now.into(),
            mtime: now.into(),
            ctime: now.into(),
        };
        Ok(Self {
            fs,
            ino,
            tracked_inode: false,
            metadata: Mutex::new(metadata),
            user_data: NodeUserData::new(),
            xattrs: Mutex::new(HashMap::new()),
        })
    }

    /// Set the ownership of a newly created inode before publishing it.
    pub fn with_owner(mut self, uid: u32, gid: u32) -> Self {
        let metadata = self.metadata.get_mut();
        metadata.uid = uid;
        metadata.gid = gid;
        self
    }

    /// Set the size of a newly created inode before publishing it.
    pub fn with_size(mut self, size: u64) -> Self {
        self.metadata.get_mut().size = size;
        self
    }

    /// Set the device ID of a newly created special inode.
    pub fn with_device(mut self, device: DeviceId) -> Self {
        self.metadata.get_mut().rdev = device;
        self
    }

    /// Record the length of the last generated contents.
    pub fn set_observed_size(&self, size: u64) {
        self.metadata.lock().size = size;
    }

    /// Return retained metadata without regenerating file contents.
    pub fn metadata_snapshot(&self) -> Metadata {
        self.metadata.lock().clone()
    }
}

impl<R: Runtime> XattrProvider for SimpleFsNode<R> {
    fn get_xattr(&self, name: &[u8]) -> VfsResult<Vec<u8>> {
        let xattrs = self.xattrs.lock();
        let value = xattrs
            .get(name)
            .ok_or_else(|| VfsError::from(axerrno::LinuxError::ENODATA))?;
        let mut copy = Vec::new();
        copy.try_reserve_exact(value.len())
            .map_err(|_| VfsError::NoMemory)?;
        copy.extend_from_slice(value);
        Ok(copy)
    }

    fn list_xattrs(&self) -> VfsResult<Vec<u8>> {
        let xattrs = self.xattrs.lock();
        let size = xattrs.keys().try_fold(0usize, |size, name| {
            size.checked_add(name.len())
                .and_then(|size| size.checked_add(1))
                .ok_or(VfsError::NoMemory)
        })?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(size)
            .map_err(|_| VfsError::NoMemory)?;
        for name in xattrs.keys() {
            result.extend_from_slice(name);
            result.push(0);
        }
        Ok(result)
    }

    fn set_xattr(&self, name: &[u8], value: &[u8], mode: XattrSetMode) -> VfsResult<()> {
        let mut owned_name = Vec::new();
        owned_name
            .try_reserve_exact(name.len())
            .map_err(|_| VfsError::NoMemory)?;
        owned_name.extend_from_slice(name);
        let mut owned_value = Vec::new();
        owned_value
            .try_reserve_exact(value.len())
            .map_err(|_| VfsError::NoMemory)?;
        owned_value.extend_from_slice(value);
        let mut xattrs = self.xattrs.lock();
        match (mode, xattrs.contains_key(name)) {
            (XattrSetMode::Create, true) => return Err(axerrno::LinuxError::EEXIST.into()),
            (XattrSetMode::Replace, false) => return Err(axerrno::LinuxError::ENODATA.into()),
            _ => {}
        }
        if let Some(previous) = xattrs.get_mut(name) {
            *previous = owned_value;
        } else {
            xattrs.try_reserve(1).map_err(|_| VfsError::NoMemory)?;
            xattrs.insert(owned_name, owned_value);
        }
        Ok(())
    }

    fn remove_xattr(&self, name: &[u8]) -> VfsResult<()> {
        self.xattrs
            .lock()
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| axerrno::LinuxError::ENODATA.into())
    }
}

impl<R: Runtime> Drop for SimpleFsNode<R> {
    fn drop(&mut self) {
        if self.tracked_inode {
            self.fs.release_inode(self.ino);
        }
    }
}

impl<R: Runtime> NodeOps for SimpleFsNode<R> {
    fn inode(&self) -> u64 {
        self.ino
    }

    fn metadata(&self) -> VfsResult<Metadata> {
        let mut metadata = self.metadata.lock().clone();
        metadata.size = self.len()?;
        Ok(metadata)
    }

    fn len(&self) -> VfsResult<u64> {
        Ok(0)
    }

    fn update_metadata(&self, update: MetadataUpdate) -> VfsResult<()> {
        let mut metadata = self.metadata.lock();
        let mut status_changed = false;
        if let Some(mode) = update.mode {
            metadata.mode = mode;
            status_changed = true;
        }
        if let Some((uid, gid)) = update.owner {
            metadata.uid = uid;
            metadata.gid = gid;
            status_changed = true;
        }
        if let Some(project_id) = update.project_id {
            metadata.project_id = project_id;
            status_changed = true;
        }
        if let Some(rdev) = update.rdev {
            metadata.rdev = rdev;
            status_changed = true;
        }
        if let Some(atime) = update.atime {
            metadata.atime = atime;
        }
        if let Some(mtime) = update.mtime {
            metadata.mtime = mtime;
            status_changed = true;
        }
        if let Some(ctime) = update.ctime {
            metadata.ctime = ctime;
        } else if status_changed {
            metadata.ctime = R::wall_time().into();
        }
        Ok(())
    }

    fn filesystem(&self) -> &dyn FilesystemOps {
        self.fs.as_ref()
    }

    fn sync(&self, _data_only: bool) -> VfsResult<()> {
        Ok(())
    }

    fn into_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }

    fn persistent_user_data(&self) -> Option<&NodeUserData> {
        Some(&self.user_data)
    }
}

#[cfg(test)]
mod tests {
    use super::{super::Host, *};

    #[test]
    fn ephemeral_nodes_use_unique_allocation_free_inode_range() {
        let fs = Arc::new(SimpleFs::<Host> {
            name: String::new(),
            fs_type: 0,
            inodes: Mutex::new(Slab::new()),
            next_ephemeral_inode: AtomicU64::new(1 << 63),
            root: Mutex::new(None),
        });

        let first = SimpleFsNode::try_new(fs.clone(), NodeType::Symlink, NodePermission::default())
            .unwrap();
        let second =
            SimpleFsNode::try_new(fs, NodeType::Symlink, NodePermission::default()).unwrap();

        assert_eq!(first.inode(), 1 << 63);
        assert_eq!(second.inode(), (1 << 63) + 1);
    }
}
