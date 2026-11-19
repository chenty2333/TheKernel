//! The kernel owns the actual namespace objects; this index only binds their IDs.

use tk_linux_process::{
    NamespaceBinding, NamespaceCursor, NamespaceId, NamespaceIdAllocator, NamespaceIndex,
    NamespaceIndexError, NamespaceKind, NamespaceRecord, NamespaceSelection, NamespaceTypes,
};

use super::*;

const NAMESPACE_INDEX_LIMIT: usize = 65_536;
static NAMESPACE_IDS: NamespaceIdAllocator = NamespaceIdAllocator::new();
// Real namespace constructors may sleep; host unit tests have no current
// scheduler task and use the same index under a plain spin mutex.
#[cfg(not(test))]
type RegistryMutex<T> = axsync::Mutex<T>;
#[cfg(test)]
type RegistryMutex<T> = spin::Mutex<T>;
static NAMESPACE_REGISTRY: RegistryMutex<NamespaceIndex<WeakNamespaceObject>> =
    RegistryMutex::new(NamespaceIndex::new(NAMESPACE_INDEX_LIMIT));

/// Lifetime state of one real namespace. A passive Arc (for example, from a
/// socket) keeps the object alive but does not make it visible in listns.
pub(crate) struct NamespaceState {
    id: NamespaceId,
    active: AtomicUsize,
}

impl NamespaceState {
    pub(crate) fn try_new(kind: NamespaceKind, initial: bool) -> AxResult<Self> {
        let id = if initial {
            kind.initial_id()
        } else {
            NAMESPACE_IDS
                .try_allocate()
                .map_err(|_| LinuxError::ENOSPC)?
        };
        Ok(Self {
            id,
            active: AtomicUsize::new(0),
        })
    }

    pub(crate) const fn id(&self) -> NamespaceId {
        self.id
    }

    fn is_initial(&self) -> bool {
        self.id.get() <= NamespaceKind::Mount.initial_id().get()
    }

    fn is_active(&self) -> bool {
        self.is_initial() || self.active.load(Ordering::Acquire) != 0
    }

    pub(super) fn acquire(&self, owner: Option<&UserNamespace>) {
        if !self.is_initial()
            && self.active.fetch_add(1, Ordering::AcqRel) == 0
            && let Some(owner) = owner
        {
            owner.namespace.acquire(owner.domain.parent().as_deref());
        }
    }

    pub(super) fn release(&self, owner: Option<&UserNamespace>) {
        if !self.is_initial() {
            let old = self.active.fetch_sub(1, Ordering::AcqRel);
            debug_assert!(old != 0, "released an inactive namespace");
            if old == 1
                && let Some(owner) = owner
            {
                owner.namespace.release(owner.domain.parent().as_deref());
            }
        }
    }
}

macro_rules! namespace_objects {
    ($($variant:ident($ty:ty)),+ $(,)?) => {
        /// An owned handle to any namespace, independent of its namespace-file alias.
        #[derive(Clone)]
        pub(crate) enum NamespaceObject {
            $($variant(Arc<$ty>)),+
        }

        enum WeakNamespaceObject {
            $($variant(Weak<$ty>)),+
        }

        impl NamespaceObject {
            pub(crate) fn id(&self) -> NamespaceId {
                self.state().id()
            }

            fn state(&self) -> &NamespaceState {
                match self {
                    $(Self::$variant(ns) => ns.namespace_state()),+
                }
            }

            fn kind(&self) -> NamespaceKind {
                match self {
                    $(Self::$variant(_) => NamespaceKind::$variant),+
                }
            }

            fn downgrade(&self) -> WeakNamespaceObject {
                match self {
                    $(Self::$variant(ns) => WeakNamespaceObject::$variant(Arc::downgrade(ns))),+
                }
            }
        }

        impl NamespaceBinding for WeakNamespaceObject {
            type Live = NamespaceObject;

            fn is_bound(&self) -> bool {
                match self {
                    $(Self::$variant(ns) => ns.strong_count() != 0),+
                }
            }

            fn upgrade(&self) -> Option<Self::Live> {
                match self {
                    $(Self::$variant(ns) => ns.upgrade().map(NamespaceObject::$variant)),+
                }
            }
        }
    };
}

namespace_objects!(
    Time(TimeNamespace),
    Mount(MountNamespace),
    Cgroup(CgroupNamespace),
    Uts(UtsNamespace),
    Ipc(IpcNamespace),
    User(UserNamespace),
    Pid(PidNamespace),
    Net(NetworkNamespace),
);

impl NamespaceObject {
    /// Returns the immediate owning user namespace. Only initial user
    /// namespaces have no owner.
    pub(crate) fn owner_user_ns(&self) -> Option<Arc<UserNamespace>> {
        match self {
            Self::Time(ns) => Some(ns.owner_user_ns().clone()),
            Self::Mount(ns) => Some(ns.owner_user_ns().clone()),
            Self::Cgroup(ns) => Some(ns.owner_user_ns().clone()),
            Self::Uts(ns) => Some(ns.owner_user_ns().clone()),
            Self::Ipc(ns) => Some(ns.owner_user_ns().clone()),
            Self::User(ns) => ns.parent(),
            Self::Pid(ns) => Some(ns.owner_user_ns().clone()),
            Self::Net(ns) => Some(ns.owner_user_ns().clone()),
        }
    }

    pub(crate) fn retain_active(&self) {
        self.state().acquire(self.owner_user_ns().as_deref());
    }

    pub(crate) fn release_active(&self) {
        self.state().release(self.owner_user_ns().as_deref());
    }
}

pub(crate) fn publish_namespace(object: NamespaceObject) -> AxResult<()> {
    let record = NamespaceRecord {
        id: object.id(),
        kind: object.kind(),
        owner: object.owner_user_ns().map(|owner| owner.namespace.id()),
    };
    let result = NAMESPACE_REGISTRY
        .lock()
        .try_insert(record, object.downgrade());
    result.map_err(|error| match error {
        NamespaceIndexError::DuplicateId => AxError::AlreadyExists,
        NamespaceIndexError::Full => LinuxError::ENOSPC.into(),
        NamespaceIndexError::NoMemory => AxError::NoMemory,
    })
}

pub(super) fn lookup_mount_namespace(raw: u64) -> AxResult<Arc<MountNamespace>> {
    let id = NamespaceId::from_raw(raw).ok_or(AxError::NotFound)?;
    let object = NAMESPACE_REGISTRY
        .lock()
        .lookup(id)
        .filter(|entry| entry.record.kind == NamespaceKind::Mount)
        .and_then(|entry| entry.binding.upgrade());
    match object {
        Some(NamespaceObject::Mount(ns)) => Ok(ns),
        _ => Err(AxError::NotFound),
    }
}

/// Mount propagation uses every live bound mount object, even if listns
/// currently considers it inactive; there is no second mount registry.
pub(super) fn live_mount_namespaces() -> AxResult<Vec<Arc<MountNamespace>>> {
    let registry = NAMESPACE_REGISTRY.lock();
    let mut live = Vec::new();
    let mounts = registry.iter().filter_map(|entry| match entry.binding {
        WeakNamespaceObject::Mount(ns) => Some(ns),
        _ => None,
    });
    live.try_reserve_exact(mounts.clone().count())
        .map_err(|_| AxError::NoMemory)?;
    live.extend(mounts.filter_map(Weak::upgrade));
    Ok(live)
}

pub(crate) fn lookup_active_user_namespace(id: NamespaceId) -> Option<Arc<UserNamespace>> {
    let object = NAMESPACE_REGISTRY
        .lock()
        .lookup(id)
        .filter(|entry| entry.record.kind == NamespaceKind::User)
        .and_then(|entry| entry.binding.upgrade())?;
    match object {
        NamespaceObject::User(ns) if ns.namespace.is_active() => Some(ns),
        _ => None,
    }
}

/// A namespace iteration pin, including the first raw-tree entry after a
/// nonzero cursor. It retains object storage, not an active reference.
pub(crate) struct NamespaceEnumeration {
    cursor: NamespaceCursor,
    _first: Option<NamespaceObject>,
}

impl NamespaceEnumeration {
    pub(crate) fn begin(
        owner: Option<&UserNamespace>,
        types: NamespaceTypes,
        previous: u64,
    ) -> AxResult<Self> {
        let selection = NamespaceSelection::new(owner.map(|ns| ns.namespace.id()), types);
        let (cursor, first) = NAMESPACE_REGISTRY
            .lock()
            .prepare_scan(selection, previous, NamespaceBinding::upgrade)
            .map_err(|_| AxError::NotFound)?;
        if first
            .as_ref()
            .is_some_and(|object| !object.state().is_active())
        {
            return Err(AxError::NotFound);
        }
        Ok(Self {
            cursor,
            _first: first,
        })
    }

    pub(crate) fn next_active(&mut self) -> Option<NamespaceObject> {
        loop {
            // Never drop a strong namespace reference while holding the
            // index lock. In particular mount/nsfs teardown can call back
            // into namespace-owning subsystems.
            let object = self
                .cursor
                .next(&NAMESPACE_REGISTRY.lock())?
                .binding
                .upgrade();
            if let Some(object) = object
                && object.state().is_active()
            {
                return Some(object);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_namespace_objects_do_not_keep_active_owner_subtree() {
        let root = UserNamespace::try_new_root().unwrap();
        let child = root
            .try_fork(Kuid::from_raw(0).unwrap(), Kgid::from_raw(0).unwrap(), true)
            .unwrap();
        let uts = UtsNamespace::try_new_root(child.clone()).unwrap();
        let handle = NamespaceObject::Uts(uts);
        let types = NamespaceTypes::only(NamespaceKind::Uts);
        assert!(lookup_active_user_namespace(child.namespace.id()).is_none());

        handle.retain_active();
        assert!(lookup_active_user_namespace(child.namespace.id()).is_some());
        assert!(lookup_active_user_namespace(root.namespace.id()).is_some());
        let mut scan = NamespaceEnumeration::begin(Some(&child), types, 0).unwrap();
        assert_eq!(scan.next_active().unwrap().id(), handle.id());
        assert!(scan.next_active().is_none());

        handle.release_active();
        assert!(lookup_active_user_namespace(child.namespace.id()).is_none());
        assert!(lookup_active_user_namespace(root.namespace.id()).is_none());
        assert!(
            NamespaceEnumeration::begin(Some(&child), types, 0)
                .unwrap()
                .next_active()
                .is_none()
        );
        assert!(matches!(
            NamespaceEnumeration::begin(Some(&child), types, handle.id().get() - 1),
            Err(AxError::NotFound)
        ));
    }

    #[test]
    fn zombie_credential_keeps_user_namespace_active_until_reaped() {
        let user = UserNamespace::try_new_root().unwrap();
        let lease = RetainedZombieUserNamespace::new(user.clone());
        assert!(lookup_active_user_namespace(user.namespace.id()).is_some());
        drop(lease);
        assert!(lookup_active_user_namespace(user.namespace.id()).is_none());
    }

    #[test]
    fn pid_activity_starts_at_binding_commit_and_ends_at_reap() {
        let user = UserNamespace::try_new_root().unwrap();
        let ns = PidNamespace::try_new_root(user.clone()).unwrap();
        let pending = ns.reserve_process(44).unwrap();
        assert!(lookup_active_user_namespace(user.namespace.id()).is_none());
        pending.commit();
        assert!(lookup_active_user_namespace(user.namespace.id()).is_some());
        ns.release_reaped_process(44);
        assert!(lookup_active_user_namespace(user.namespace.id()).is_none());
    }
}
