//! A task slot, not an observer or the IPC namespace, owns a SEM_UNDO share.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering};

use axerrno::{AxError, AxResult};
use axsync::Mutex;
use tk_linux_ipc::sysv_sem::SemUndo;
use tk_linux_process_adapter::Pid;

use super::{IpcNamespace, sem::apply_sem_undo};

/// A Linux `sem_undo` list retained by its task slots and transient observers.
/// Only an attached task owner participates in final adjustment delivery.
pub(crate) struct SemUndoState {
    ipc_ns: Arc<IpcNamespace>,
    undo: Mutex<Option<SemUndo>>,
    task_users: AtomicUsize,
}

impl SemUndoState {
    pub(crate) fn try_new(ipc_ns: Arc<IpcNamespace>) -> AxResult<Arc<Self>> {
        Arc::try_new(Self {
            ipc_ns,
            undo: Mutex::new(Some(SemUndo::new())),
            task_users: AtomicUsize::new(0),
        })
        .map_err(|_| AxError::NoMemory)
    }

    pub(crate) fn undo(&self) -> &Mutex<Option<SemUndo>> {
        &self.undo
    }

    /// Called only for a newly installed task slot or while the forking task
    /// still owns the shared list. An observation Arc is not an owner.
    pub(crate) fn attach_task(self: &Arc<Self>) -> SemUndoTaskOwner {
        self.task_users.fetch_add(1, Ordering::Relaxed);
        SemUndoTaskOwner(Some(self.clone()))
    }

    fn detach_task(&self) -> bool {
        let users = self.task_users.fetch_sub(1, Ordering::AcqRel);
        debug_assert_ne!(users, 0);
        users == 1
    }

    /// `pid` is the detaching owner's `task_tgid()`, which Linux republishes as
    /// each adjusted semaphore's `sempid` (`ipc/sem.c:2430-2438`).
    fn apply_on_final_exit(&self, pid: Pid) {
        let mut undo = self
            .undo
            .lock()
            .take()
            .expect("last SEM_UNDO task retired twice");
        apply_sem_undo(self.ipc_ns.sem_manager(), &mut undo, pid);
    }
}

/// Exactly one published task attachment. The pending boxed child may also
/// hold its initially empty private list before publication.
pub(crate) struct SemUndoTaskOwner(Option<Arc<SemUndoState>>);

impl SemUndoTaskOwner {
    pub(crate) fn state(&self) -> &Arc<SemUndoState> {
        self.0
            .as_ref()
            .expect("installed SEM_UNDO owner must retain its list")
    }

    /// Exit, unshare and setns call this outside the task slot lock.
    pub(crate) fn retire(mut self, pid: Pid) {
        let state = self.0.take().expect("SEM_UNDO owner retired twice");
        if state.detach_task() {
            state.apply_on_final_exit(pid);
        }
    }
}

impl Drop for SemUndoTaskOwner {
    fn drop(&mut self) {
        // Published slots retire explicitly in task context. The only
        // implicit retirement is an unpublished child's empty private list;
        // CLONE_SYSVSEM installs the shared slot after all fallible steps.
        if let Some(state) = self.0.take() {
            state.detach_task();
        }
    }
}
