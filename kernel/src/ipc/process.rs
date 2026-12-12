//! Process resources can outlive the task which acquired them or switched
//! namespaces. Only actual SHM mappings (not all retained records) cross fork.

use alloc::{sync::Arc, vec::Vec};

use axerrno::{AxError, AxResult};
use axsync::spin::SpinNoIrq;
use tk_linux_process_adapter::Pid;

use super::{IpcNamespace, mqueue, shm};
use crate::task::ProcessData;

/// The list and its retirement state are serialized together. No manager lock,
/// mapping operation or last reference release runs under this short lock.
pub(crate) struct ProcessIpc {
    live: SpinNoIrq<Option<Vec<Arc<IpcNamespace>>>>,
}

impl ProcessIpc {
    // Merely joining a namespace creates no process-lifetime obligations.
    // A process that never attaches or registers can fork and exit without
    // allocating a list or acquiring any IPC manager locks.
    pub(crate) fn new() -> Self {
        Self {
            live: SpinNoIrq::new(Some(Vec::new())),
        }
    }

    /// Retain before publishing either an attachment or a notification.
    pub(super) fn retain(&self, namespace: &Arc<IpcNamespace>) -> AxResult<()> {
        let mut live = self.live.lock();
        let namespaces = live.as_mut().ok_or(AxError::BadState)?;
        if !namespaces.iter().any(|known| Arc::ptr_eq(known, namespace)) {
            namespaces.try_reserve(1).map_err(|_| AxError::NoMemory)?;
            namespaces.push(namespace.clone());
        }
        Ok(())
    }

    /// Fork and shmdt must search older namespaces even after CLONE_NEWIPC.
    pub(crate) fn snapshot(&self) -> AxResult<NamespaceSnapshot> {
        let live = self.live.lock();
        let namespaces = live.as_ref().ok_or(AxError::BadState)?;
        let mut snapshot = Vec::new();
        snapshot
            .try_reserve_exact(namespaces.len())
            .map_err(|_| AxError::NoMemory)?;
        snapshot.extend(namespaces.iter().cloned());
        Ok(NamespaceSnapshot(snapshot))
    }

    /// Invoke on final exit before zombie publication. The namespace
    /// attachment must disappear before wait returns, not when a deferred
    /// VMA finalizer runs. Shared pages remain pinned through the TLB grace.
    pub(crate) fn retire(&self, pid: Pid) {
        let detached = self.live.lock().take();
        if let Some(namespaces) = detached {
            for namespace in namespaces {
                mqueue::cleanup_process_mqueue_notifications_in(&namespace, pid);
                shm::clear_proc_shm_in_namespace(&namespace, pid);
            }
        }
    }
}

pub(crate) struct NamespaceSnapshot(Vec<Arc<IpcNamespace>>);

impl NamespaceSnapshot {
    pub(super) fn iter(&self) -> impl Iterator<Item = &Arc<IpcNamespace>> {
        self.0.iter()
    }

    /// Snapshot the child image before taking IPC transactions. The snapshot
    /// pins each manager while its unpublished admission borrows it.
    pub(crate) fn prepare_fork(&self, parent: Pid, child: &ProcessData) -> AxResult<ShmFork<'_>> {
        if self.0.is_empty() {
            return Ok(ShmFork(Vec::new()));
        }
        let image = child.aspace();
        let live = image.lock().mapping_finalizer_identities(|lease| {
            shm::SysvAttachmentFinalizer::owned_by(lease, parent)
        })?;
        self.prepare_live(parent, child.proc.pid(), &live, |namespace, admission| {
            child.ipc.retain(namespace)?;
            for rebind in admission.finalizer_rebinds() {
                let previous = rebind.parent.finalizer_identity;
                if previous == 0 {
                    return Err(AxError::BadState);
                }
                let finalizer = shm::try_new_sysv_attachment_finalizer(
                    namespace.clone(),
                    child.proc.pid(),
                    rebind.child,
                )?;
                shm::bind_shm_attachment_finalizer_identity_in_namespace(
                    namespace,
                    child.proc.pid(),
                    rebind.child,
                    finalizer.identity(),
                )?;
                // A missing finalizer was present in the child snapshot.
                // Abort all hidden admissions instead of publishing a dangling
                // attachment. The caller discards this unpublished child mm.
                let result = image.lock().rebind_mapping_finalizer(previous, finalizer);
                match result {
                    Ok(_) => {}
                    Err(AxError::NotFound) => return Err(AxError::BadState),
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        })
    }

    fn prepare_live(
        &self,
        parent: Pid,
        child: Pid,
        live: &[usize],
        mut rebind: impl FnMut(&Arc<IpcNamespace>, &shm::ProcShmForkAdmission<'_>) -> AxResult<()>,
    ) -> AxResult<ShmFork<'_>> {
        if live.is_empty() {
            return Ok(ShmFork(Vec::new()));
        }
        let mut rebound = 0;
        let mut admissions = Vec::new();
        admissions
            .try_reserve_exact(self.0.len())
            .map_err(|_| AxError::NoMemory)?;
        for namespace in self.iter() {
            let admission = shm::prepare_proc_shm_in_namespace(namespace, parent, child, live)?;
            if admission.finalizer_rebinds().is_empty() {
                continue; // A parent's mq_notify registration is not inherited.
            }
            rebind(namespace, &admission)?;
            rebound += admission.finalizer_rebinds().len();
            admissions.push(admission);
        }
        // A sibling may have detached a mapping after the child copied
        // its VMA but before we inspected the parent's namespace records.
        // Never publish a child still carrying the parent's SHM finalizer.
        // Each successful rebind consumes a distinct identity in the image.
        if rebound != live.len() {
            return Err(AxError::WouldBlock);
        }
        Ok(ShmFork(admissions))
    }
}

/// No allocation or further usercopy is needed once the child is published.
#[must_use = "drop rolls back the child's unpublished SHM attachments"]
pub(crate) struct ShmFork<'a>(Vec<shm::ProcShmForkAdmission<'a>>);

impl ShmFork<'_> {
    pub(crate) fn commit(self) {
        for admission in self.0 {
            admission.commit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::UserNamespace;

    #[test]
    fn fork_with_a_detached_parent_record_cannot_publish_a_shared_lease() {
        let _context = crate::test_support::scheduler_test_context();
        let ns = IpcNamespace::try_new(UserNamespace::try_new_root().unwrap()).unwrap();
        let bindings = ProcessIpc::new();
        bindings.retain(&ns).unwrap();
        let snapshot = bindings.snapshot().unwrap();
        // The copied child lease remains, but the parent's record is gone.
        assert!(matches!(
            snapshot.prepare_live(17, 18, &[123], |_, _| panic!("unexpected lease")),
            Err(AxError::WouldBlock)
        ));
        // No SHM leases: a notification-only namespace need not be inherited.
        snapshot
            .prepare_live(17, 18, &[], |_, _| panic!("unexpected lease"))
            .unwrap()
            .commit();
    }

    #[test]
    fn exit_retires_each_touched_namespace_once_and_cannot_be_reopened() {
        let _context = crate::test_support::scheduler_test_context();
        let user = UserNamespace::try_new_root().unwrap();
        let first = IpcNamespace::try_new(user.clone()).unwrap();
        let second = IpcNamespace::try_new(user).unwrap();
        let bindings = ProcessIpc::new();
        assert_eq!(bindings.snapshot().unwrap().iter().count(), 0);
        bindings.retain(&first).unwrap();
        bindings.retain(&second).unwrap();
        bindings.retain(&first).unwrap();
        let fork = bindings.snapshot().unwrap();
        assert_eq!(fork.iter().count(), 2);
        let old = Arc::downgrade(&first);
        drop(first);
        bindings.retire(17);
        assert!(matches!(bindings.retain(&second), Err(AxError::BadState)));
        assert!(matches!(bindings.snapshot(), Err(AxError::BadState)));
        bindings.retire(17);
        assert!(old.upgrade().is_some());
        drop(fork);
        assert!(old.upgrade().is_none());
    }
}
