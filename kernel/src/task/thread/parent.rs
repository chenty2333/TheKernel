//! Kernel binding for exact-task real-parent publication.
//!
//! The process crate owns and serializes the intrusive task topology. This
//! adapter pins kernel credentials across authorization and exposes the weak
//! runtime owner used when delivering parent-death signals.

use alloc::sync::{Arc, Weak};

use axerrno::{AxError, AxResult};
use tk_linux_process::{
    PROCESS_MEMBERSHIP_LIMIT, Pid, TaskParentDomain, TaskParentPublication,
    TaskParentPublicationLock,
};

use crate::task::{
    ProcessData,
    creds::{Cred, CredentialSlot, CredentialSnapshotGuard},
};

#[cfg(not(test))]
type PublicationMutex = axsync::Mutex<()>;
#[cfg(test)]
type PublicationMutex = spin::Mutex<()>;
#[cfg(not(test))]
type PublicationMutexGuard<'a> = axsync::MutexGuard<'a, ()>;
#[cfg(test)]
type PublicationMutexGuard<'a> = spin::MutexGuard<'a, ()>;

struct PublicationLock(PublicationMutex);

impl TaskParentPublicationLock for PublicationLock {
    type Guard<'a> = PublicationMutexGuard<'a>;

    fn lock(&self) -> Self::Guard<'_> {
        self.0.lock()
    }
}

static TASK_PARENTS: TaskParentDomain<PublicationLock> = TaskParentDomain::new(
    PublicationLock(PublicationMutex::new(())),
    PROCESS_MEMBERSHIP_LIMIT,
);

/// Process lifecycle locks precede this sleepable guard. Ptrace action and
/// credential gates follow it. The graph takes its own short spin sections
/// inside it, never across runtime callbacks.
pub(crate) type TaskParentPublicationGuard<'a> =
    TaskParentPublication<'a, PublicationMutexGuard<'a>>;

pub(crate) fn lock_task_parent_publication() -> TaskParentPublicationGuard<'static> {
    TASK_PARENTS.lock()
}

pub(crate) struct TaskParentBinding {
    process: Weak<ProcessData>,
    credential: Weak<CredentialSlot>,
}

impl TaskParentBinding {
    pub(crate) fn process_data(&self) -> Option<Arc<ProcessData>> {
        self.process.upgrade()
    }
}

/// Exact kernel task identity with opaque weak runtime bindings.
pub(crate) type TaskParentNode = tk_linux_process::TaskParentNode<'static, TaskParentBinding>;
pub(crate) type TaskParentChoice = tk_linux_process::TaskParentChoice<'static, TaskParentBinding>;

pub(super) fn try_new_task_parent(
    tid: Pid,
    process: Weak<ProcessData>,
    credential: Weak<CredentialSlot>,
) -> AxResult<Arc<TaskParentNode>> {
    TASK_PARENTS
        .try_node(
            tid,
            TaskParentBinding {
                process,
                credential,
            },
        )
        .map_err(|_| AxError::NoMemory)
}

pub(crate) fn resolve_retained_task_parent(
    candidate: &Arc<TaskParentNode>,
) -> Option<Arc<TaskParentNode>> {
    TASK_PARENTS.resolve_retained(candidate)
}

pub(crate) fn real_parent_node_for_choice(
    choice: &TaskParentChoice,
) -> Option<Arc<TaskParentNode>> {
    TASK_PARENTS.candidate_for(choice)
}

/// Stable real-parent identity retained across credential sampling and later
/// publication revalidation (for example `PTRACE_TRACEME`).
pub(crate) struct TaskParentSnapshot {
    parent: Arc<TaskParentNode>,
    credential_slot: Arc<CredentialSlot>,
    credential: Arc<Cred>,
}

/// Outcome of a nonblocking exact-parent credential pin under the graph gate.
pub(crate) enum TaskParentCredentialPin<'a> {
    /// The same relation and immutable credential are pinned for publication.
    Pinned(CredentialSnapshotGuard<'a>),
    /// A credential writer owns the slot; callers must release outer gates,
    /// yield, and retry final revalidation.
    Busy,
    /// The exact relation, slot, or immutable credential no longer matches.
    Stale,
}

impl TaskParentSnapshot {
    pub(crate) fn kernel_tid(&self) -> Pid {
        self.parent.kernel_tid()
    }

    pub(crate) fn parent_node(&self) -> &Arc<TaskParentNode> {
        &self.parent
    }

    /// Immutable exact-parent credential sampled while this parent relation
    /// was current. Authorization may use this snapshot and then revalidate
    /// the node identity before publishing a relationship.
    pub(crate) fn credential(&self) -> &Arc<Cred> {
        &self.credential
    }
}

pub(super) fn task_parent_security_snapshot(
    publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
) -> Option<TaskParentSnapshot> {
    let parent = publication.parent_of(node)?;
    let slot = parent.binding().credential.upgrade()?;
    let credential = slot.current();
    let snapshot = TaskParentSnapshot {
        parent,
        credential_slot: slot,
        credential,
    };
    task_parent_security_snapshot_matches(publication, node, &snapshot).then_some(snapshot)
}

pub(super) fn task_parent_security_snapshot_matches(
    publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
    snapshot: &TaskParentSnapshot,
) -> bool {
    if !publication.parent_matches(node, &snapshot.parent) {
        return false;
    }
    let Some(slot) = snapshot.parent.binding().credential.upgrade() else {
        return false;
    };
    if !Arc::ptr_eq(&slot, &snapshot.credential_slot) {
        return false;
    }
    let credential = slot.current();
    let credential_matches = Arc::ptr_eq(&credential, &snapshot.credential);
    drop(credential);
    drop(slot);
    credential_matches && publication.parent_matches(node, &snapshot.parent)
}

pub(super) fn try_lock_task_parent_security_snapshot<'a>(
    publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
    snapshot: &'a TaskParentSnapshot,
) -> TaskParentCredentialPin<'a> {
    if !publication.parent_matches(node, &snapshot.parent) {
        return TaskParentCredentialPin::Stale;
    }
    let Some(slot) = snapshot.parent.binding().credential.upgrade() else {
        return TaskParentCredentialPin::Stale;
    };
    if !Arc::ptr_eq(&slot, &snapshot.credential_slot) {
        return TaskParentCredentialPin::Stale;
    }
    drop(slot);
    let Some(guard) = snapshot.credential_slot.try_lock_snapshot() else {
        return TaskParentCredentialPin::Busy;
    };
    if !Arc::ptr_eq(guard.credential(), &snapshot.credential)
        || !core::ptr::eq(guard.slot(), &*snapshot.credential_slot)
        || !publication.parent_matches(node, &snapshot.parent)
    {
        return TaskParentCredentialPin::Stale;
    }
    TaskParentCredentialPin::Pinned(guard)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::UserNamespace;

    fn node(tid: Pid) -> Arc<TaskParentNode> {
        try_new_task_parent(tid, Weak::new(), Weak::new()).unwrap()
    }

    fn credential_node(tid: Pid, slot: &Arc<CredentialSlot>) -> Arc<TaskParentNode> {
        try_new_task_parent(tid, Weak::new(), Arc::downgrade(slot)).unwrap()
    }

    fn publish_task_parent_relation(child: &Arc<TaskParentNode>, choice: TaskParentChoice) {
        lock_task_parent_publication()
            .publish(child, choice)
            .unwrap();
    }

    fn task_parent_security_snapshot(node: &Arc<TaskParentNode>) -> Option<TaskParentSnapshot> {
        super::task_parent_security_snapshot(&lock_task_parent_publication(), node)
    }

    fn task_parent_security_snapshot_matches(
        node: &Arc<TaskParentNode>,
        snapshot: &TaskParentSnapshot,
    ) -> bool {
        super::task_parent_security_snapshot_matches(
            &lock_task_parent_publication(),
            node,
            snapshot,
        )
    }

    fn lock_task_parent_security_snapshot<'a>(
        node: &Arc<TaskParentNode>,
        snapshot: &'a TaskParentSnapshot,
    ) -> Option<CredentialSnapshotGuard<'a>> {
        let publication = lock_task_parent_publication();
        match super::try_lock_task_parent_security_snapshot(&publication, node, snapshot) {
            TaskParentCredentialPin::Pinned(guard) => Some(guard),
            TaskParentCredentialPin::Busy | TaskParentCredentialPin::Stale => None,
        }
    }

    fn retire(node: &Arc<TaskParentNode>) {
        lock_task_parent_publication()
            .exit(node, None, None, |_, _| {})
            .unwrap();
    }

    #[test]
    fn security_snapshot_rejects_parent_credential_republication() {
        let namespace = UserNamespace::try_new_root().unwrap();
        let slot = CredentialSlot::try_new(Cred::try_root(namespace).unwrap()).unwrap();
        let parent = credential_node(701, &slot);
        let child = node(702);
        publish_task_parent_relation(&child, TaskParentChoice::Caller(parent.clone()));
        let snapshot = task_parent_security_snapshot(&child).unwrap();
        assert!(task_parent_security_snapshot_matches(&child, &snapshot));

        // Even an otherwise identical credential is a new immutable security
        // publication and invalidates the hook-authorized Arc identity.
        slot.prepare().finish().unwrap().commit();
        assert!(!task_parent_security_snapshot_matches(&child, &snapshot));

        retire(&child);
        retire(&parent);
    }

    #[test]
    fn process_access_parent_credential_guard_matches_exact_snapshot() {
        let namespace = UserNamespace::try_new_root().unwrap();
        let slot = CredentialSlot::try_new(Cred::try_root(namespace).unwrap()).unwrap();
        let parent = credential_node(711, &slot);
        let child = node(712);
        publish_task_parent_relation(&child, TaskParentChoice::Caller(parent.clone()));
        let snapshot = task_parent_security_snapshot(&child).unwrap();

        let guard = lock_task_parent_security_snapshot(&child, &snapshot).unwrap();
        assert!(Arc::ptr_eq(guard.credential(), snapshot.credential()));
        drop(guard);

        slot.prepare().finish().unwrap().commit();
        assert!(lock_task_parent_security_snapshot(&child, &snapshot).is_none());
        retire(&child);
        retire(&parent);
    }
}
