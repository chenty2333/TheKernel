use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use axfs_ng_vfs::{FsName, VfsError, VfsResult};
use tk_linux_pseudofs::vfs::{
    ChildNames, DirMapping, NodeOpsMux, Runtime, RwFile, SimpleDir, SimpleDirOps, SimpleFile,
    SimpleFileOperation, SimpleFs,
};

struct Host;

impl Runtime for Host {
    type RawMutex = spin::Mutex<()>;

    fn wall_time() -> Duration {
        Duration::from_secs(123)
    }
}

#[test]
fn tree_value_file_keeps_live_reads_and_bounded_writes() {
    let value = Arc::new(std::sync::Mutex::new(b"initial".to_vec()));
    let filesystem = SimpleFs::<Host>::new_with("test".into(), 0x9fa0, |fs| {
        let mut root = DirMapping::new();
        let value = value.clone();
        root.add(
            "control",
            SimpleFile::new_regular(
                fs.clone(),
                RwFile::new_root_writable(move |operation| {
                    let mut value = value.lock().unwrap();
                    match operation {
                        SimpleFileOperation::Read => Ok(Some(value.clone())),
                        SimpleFileOperation::Write(data) => {
                            *value = data.to_vec();
                            Ok(None)
                        }
                    }
                }),
            ),
        );
        SimpleDir::new_maker(fs, Arc::new(root))
    });

    let root = filesystem.root_dir();
    let control = root
        .as_dir()
        .unwrap()
        .lookup(FsName::new(b"control"))
        .unwrap();
    let initial = control.metadata().unwrap();
    assert_eq!(initial.mode.bits(), 0o644);
    assert_eq!(initial.mtime, Duration::from_secs(123).into());
    assert_eq!(initial.size, 0, "lookup and stat must not render the file");

    let file = control.as_file().unwrap();
    let mut buf = [0; 4];
    assert_eq!(file.read_at(&mut buf, 3), Ok(4));
    assert_eq!(&buf, b"tial");
    assert_eq!(file.write_at(b"fresh", u64::MAX), Ok(5));
    assert_eq!(*value.lock().unwrap(), b"fresh");
    assert_eq!(file.write_at(&[0; 4096], 0), Err(VfsError::InvalidInput));
    assert_eq!(file.read_at(&mut buf, 1), Ok(4));
    assert_eq!(&buf, b"resh");
}

struct EpochEntries {
    children: DirMapping,
    epoch: Arc<AtomicU64>,
}

impl SimpleDirOps for EpochEntries {
    fn child_names(&self) -> VfsResult<ChildNames<'_>> {
        self.children.child_names()
    }

    fn lookup_child(&self, name: &FsName) -> VfsResult<NodeOpsMux> {
        self.children.lookup_child(name)
    }

    fn namespace_epoch(&self) -> u64 {
        self.epoch.load(Relaxed)
    }
}

#[test]
fn refreshed_dentry_preserves_directory_inode_and_userdata() {
    let epoch = Arc::new(AtomicU64::new(0));
    let filesystem = SimpleFs::<Host>::new_with("test".into(), 0x6265_6572, |fs| {
        let mut children = DirMapping::new();
        children.add(
            "child",
            SimpleDir::new_maker(fs.clone(), Arc::new(DirMapping::new())),
        );
        SimpleDir::new_maker(
            fs,
            Arc::new(EpochEntries {
                children,
                epoch: epoch.clone(),
            }),
        )
    });
    let root = filesystem.root_dir();
    let root_dir = root.as_dir().unwrap();
    let name = FsName::new(b"child");
    let original = root_dir.lookup(name).unwrap();
    let cached = root_dir.lookup(name).unwrap();
    assert!(original.ptr_eq(&cached));

    epoch.fetch_add(1, Relaxed);
    let refreshed = root_dir.lookup(name).unwrap();
    assert!(!refreshed.ptr_eq(&original));
    assert_eq!(
        refreshed.metadata().unwrap().inode,
        original.metadata().unwrap().inode
    );
    assert!(std::ptr::eq(
        refreshed.as_dir().unwrap().persistent_user_data().unwrap(),
        original.as_dir().unwrap().persistent_user_data().unwrap()
    ));
}
