//! Intrusive exact-task `real_parent` relations, separate from process parentage.
//!
//! Allocation-owned task identities let clone, exit, and ptrace follow a
//! parent or reaper without resolving a potentially reused numeric TID.

use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use axerrno::{AxError, AxResult};
use axsync::spin::SpinNoIrq;
use tk_linux_process_adapter::Pid;

use crate::task::{
    ProcessData,
    creds::{Cred, CredentialSlot, CredentialSnapshotGuard},
};

const TASK_PARENT_RELATION_HARD_LIMIT: usize = tk_linux_process_adapter::PROCESS_MEMBERSHIP_LIMIT;
static LIVE_TASK_PARENT_RELATIONS: AtomicUsize = AtomicUsize::new(0);
static TASK_PARENT_TOPOLOGY: SpinNoIrq<()> = SpinNoIrq::new(());

#[cfg(not(test))]
type TaskParentPublicationMutex<T> = axsync::Mutex<T>;
#[cfg(test)]
type TaskParentPublicationMutex<T> = spin::Mutex<T>;
#[cfg(not(test))]
type TaskParentPublicationMutexGuard<'a, T> = axsync::MutexGuard<'a, T>;
#[cfg(test)]
type TaskParentPublicationMutexGuard<'a, T> = spin::MutexGuard<'a, T>;

static TASK_PARENT_PUBLICATION: TaskParentPublicationMutex<()> =
    TaskParentPublicationMutex::new(());

/// Sleepable outer gate for exact task-parent observation and publication.
///
/// Process lifecycle locks precede this guard. Ptrace action and credential
/// gates follow it. Topology mutations take the short
/// [`TASK_PARENT_TOPOLOGY`] spin guard inside this gate.
pub(crate) struct TaskParentPublicationGuard<'a> {
    _guard: TaskParentPublicationMutexGuard<'a, ()>,
}

pub(crate) fn lock_task_parent_publication() -> TaskParentPublicationGuard<'static> {
    TaskParentPublicationGuard {
        _guard: TASK_PARENT_PUBLICATION.lock(),
    }
}

fn try_reserve_task_parent_relation(counter: &AtomicUsize, limit: usize) -> bool {
    counter
        .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            current.checked_add(1).filter(|next| *next <= limit)
        })
        .is_ok()
}

struct TaskParentState {
    live: bool,
    /// Stable next hop selected when this exact task exits. Keeping the hop
    /// on the dead node lets clone publication and parent snapshots traverse
    /// a bounded reparent chain while exit processes children in short
    /// topology sections.
    exit_reaper: Option<Arc<TaskParentNode>>,
    parent: Option<Arc<TaskParentNode>>,
    first_child: Option<Weak<TaskParentNode>>,
    previous_sibling: Option<Weak<TaskParentNode>>,
    next_sibling: Option<Weak<TaskParentNode>>,
}

impl TaskParentState {
    const fn new() -> Self {
        Self {
            live: true,
            exit_reaper: None,
            parent: None,
            first_child: None,
            previous_sibling: None,
            next_sibling: None,
        }
    }
}

/// Immutable, allocation-owned identity for one Linux task's exact
/// `real_parent` relation. Numeric TID reuse cannot alias this object.
pub(crate) struct TaskParentNode {
    kernel_tid: Pid,
    pdeath_signal: AtomicU32,
    process: Weak<ProcessData>,
    credential: Weak<CredentialSlot>,
    state: SpinNoIrq<TaskParentState>,
}

impl TaskParentNode {
    pub(super) fn try_new(
        kernel_tid: Pid,
        process: Weak<ProcessData>,
        credential: Weak<CredentialSlot>,
    ) -> AxResult<Arc<Self>> {
        if !try_reserve_task_parent_relation(
            &LIVE_TASK_PARENT_RELATIONS,
            TASK_PARENT_RELATION_HARD_LIMIT,
        ) {
            return Err(AxError::NoMemory);
        }
        match Arc::try_new(Self {
            kernel_tid,
            pdeath_signal: AtomicU32::new(0),
            process,
            credential,
            state: SpinNoIrq::new(TaskParentState::new()),
        }) {
            Ok(node) => Ok(node),
            Err(_) => {
                LIVE_TASK_PARENT_RELATIONS.fetch_sub(1, Ordering::AcqRel);
                Err(AxError::NoMemory)
            }
        }
    }

    pub(super) fn pdeath_signal_state(&self) -> &AtomicU32 {
        &self.pdeath_signal
    }

    pub(crate) const fn kernel_tid(&self) -> Pid {
        self.kernel_tid
    }

    pub(crate) fn process_data(&self) -> Option<Arc<ProcessData>> {
        self.process.upgrade()
    }
}

impl Drop for TaskParentNode {
    fn drop(&mut self) {
        LIVE_TASK_PARENT_RELATIONS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Exact parent selection used by clone publication.
pub(crate) enum TaskParentChoice {
    Caller(Arc<TaskParentNode>),
    Inherit(Arc<TaskParentNode>),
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

#[derive(Default)]
struct RetiredTaskParentLinks {
    _parent: Option<Arc<TaskParentNode>>,
    _previous: Option<Weak<TaskParentNode>>,
    _next: Option<Weak<TaskParentNode>>,
    _previous_node: Option<Arc<TaskParentNode>>,
    _next_node: Option<Arc<TaskParentNode>>,
    _displaced_forward: Option<Weak<TaskParentNode>>,
    _displaced_backward: Option<Weak<TaskParentNode>>,
}

fn unlink_task_parent_locked(child: &Arc<TaskParentNode>) -> RetiredTaskParentLinks {
    let (parent, previous, next) = {
        let mut child_state = child.state.lock();
        (
            child_state.parent.take(),
            child_state.previous_sibling.take(),
            child_state.next_sibling.take(),
        )
    };
    let previous_node = previous.as_ref().and_then(Weak::upgrade);
    let next_node = next.as_ref().and_then(Weak::upgrade);
    let displaced_forward = if let Some(previous_node) = previous_node.as_ref() {
        core::mem::replace(
            &mut previous_node.state.lock().next_sibling,
            next.as_ref().map(Weak::clone),
        )
    } else if let Some(parent) = parent.as_ref() {
        core::mem::replace(
            &mut parent.state.lock().first_child,
            next.as_ref().map(Weak::clone),
        )
    } else {
        None
    };
    let displaced_backward = next_node.as_ref().and_then(|next_node| {
        core::mem::replace(
            &mut next_node.state.lock().previous_sibling,
            previous.as_ref().map(Weak::clone),
        )
    });
    RetiredTaskParentLinks {
        _parent: parent,
        _previous: previous,
        _next: next,
        _previous_node: previous_node,
        _next_node: next_node,
        _displaced_forward: displaced_forward,
        _displaced_backward: displaced_backward,
    }
}

fn link_task_parent_locked(
    child: &Arc<TaskParentNode>,
    parent: &Arc<TaskParentNode>,
) -> RetiredTaskParentLinks {
    let old_head = parent.state.lock().first_child.take();
    let old_head_node = old_head.as_ref().and_then(Weak::upgrade);
    let displaced_backward = old_head_node.as_ref().and_then(|old_head| {
        old_head
            .state
            .lock()
            .previous_sibling
            .replace(Arc::downgrade(child))
    });
    let (old_parent, old_previous, old_next) = {
        let mut child_state = child.state.lock();
        (
            child_state.parent.replace(parent.clone()),
            child_state.previous_sibling.take(),
            core::mem::replace(&mut child_state.next_sibling, old_head),
        )
    };
    let displaced_forward = parent
        .state
        .lock()
        .first_child
        .replace(Arc::downgrade(child));
    RetiredTaskParentLinks {
        _parent: old_parent,
        _previous: old_previous,
        _next: old_next,
        _previous_node: None,
        _next_node: old_head_node,
        _displaced_forward: displaced_forward,
        _displaced_backward: displaced_backward,
    }
}

/// Resolves a live exact-task reaper without dropping an `Arc` while the
/// topology spinlock is held. Every hop is an immutable task identity, so
/// numeric TID reuse cannot redirect the traversal.
///
/// `candidate` and `fallback` are the same walk publication uses; this entry
/// point is also reached from readers that hold no publication gate, because
/// each hop is revalidated under the topology lock and the result is only ever
/// compared against another exact task identity.
fn resolve_live_task_parent_chain(
    mut candidate: Option<Arc<TaskParentNode>>,
    fallback: Option<&Arc<TaskParentNode>>,
) -> Option<Arc<TaskParentNode>> {
    let mut used_fallback = false;
    let mut remaining = TASK_PARENT_RELATION_HARD_LIMIT.saturating_add(1);
    loop {
        let Some(current) = candidate else {
            if used_fallback {
                return None;
            }
            used_fallback = true;
            candidate = fallback.cloned();
            continue;
        };
        if remaining == 0 {
            drop(current);
            panic!("cycle in exact task-parent reaper chain");
        }
        remaining -= 1;

        let (live, next) = {
            let topology = TASK_PARENT_TOPOLOGY.lock();
            let state = current.state.lock();
            let live = state.live;
            let next = if live {
                None
            } else {
                state.exit_reaper.clone()
            };
            drop(state);
            drop(topology);
            (live, next)
        };
        if live {
            return Some(current);
        }
        drop(current);
        candidate = next;
    }
}

/// Resolves a retained exact-task identity to the live task it currently names.
///
/// A retained identity is Linux's `p->real_parent`: the parent task may have
/// exited while the child is still waiting to be reaped, and
/// `forget_original_parent()`/`exit_notify()` moved the child to a live
/// replacement before that. The dead node's `exit_reaper` hop is exactly that
/// replacement, so following it yields the task Linux's `real_parent` would
/// name now.
pub(crate) fn resolve_retained_task_parent(
    candidate: &Arc<TaskParentNode>,
) -> Option<Arc<TaskParentNode>> {
    resolve_live_task_parent_chain(Some(candidate.clone()), None)
}

/// The exact Linux `real_parent` a child published with `choice` must retain.
///
/// `copy_process()` sets `p->real_parent = current` unless `CLONE_PARENT` or
/// `CLONE_THREAD` asked for `current->real_parent` (`kernel/fork.c:2441`,
/// `:2504`), which are the same two identities [`TaskParentChoice`] publishes.
pub(crate) fn real_parent_node_for_choice(
    choice: &TaskParentChoice,
) -> Option<Arc<TaskParentNode>> {
    match choice {
        TaskParentChoice::Caller(caller) => Some(caller.clone()),
        TaskParentChoice::Inherit(caller) => {
            let candidate = {
                let topology = TASK_PARENT_TOPOLOGY.lock();
                let state = caller.state.lock();
                let candidate = if state.live {
                    state.parent.clone()
                } else {
                    state.exit_reaper.clone()
                };
                drop(state);
                drop(topology);
                candidate
            };
            resolve_live_task_parent_chain(candidate, None)
        }
    }
}

fn resolve_live_task_parent(
    _publication: &TaskParentPublicationGuard<'_>,
    candidate: Option<Arc<TaskParentNode>>,
    fallback: Option<&Arc<TaskParentNode>>,
) -> Option<Arc<TaskParentNode>> {
    resolve_live_task_parent_chain(candidate, fallback)
}

/// Publishes one private task's exact Linux real-parent relation. Node
/// allocation and the global hard-limit charge happened in `Thread::try_new`;
/// this final publication is allocation-free and has no recoverable failure.
pub(super) fn publish_task_parent_relation(
    publication: &TaskParentPublicationGuard<'_>,
    child: &Arc<TaskParentNode>,
    choice: TaskParentChoice,
) {
    {
        let topology = TASK_PARENT_TOPOLOGY.lock();
        let child_state = child.state.lock();
        let publishable = child_state.live && child_state.parent.is_none();
        drop(child_state);
        drop(topology);
        assert!(publishable, "exact task-parent relation published twice");
    }
    let candidate = match choice {
        TaskParentChoice::Caller(parent) => Some(parent),
        TaskParentChoice::Inherit(caller) => {
            let candidate = {
                let topology = TASK_PARENT_TOPOLOGY.lock();
                let state = caller.state.lock();
                let candidate = if state.live {
                    state.parent.clone()
                } else {
                    state.exit_reaper.clone()
                };
                drop(state);
                drop(topology);
                candidate
            };
            drop(caller);
            candidate
        }
    };
    let mut candidate = resolve_live_task_parent(publication, candidate, None);

    loop {
        let Some(parent) = candidate else {
            // The domain root intentionally has no exact parent. Inheriting
            // that relation for CLONE_THREAD/CLONE_PARENT is valid and must
            // not manufacture a self-Arc cycle.
            return;
        };
        let topology = TASK_PARENT_TOPOLOGY.lock();
        let parent_state = parent.state.lock();
        if !parent_state.live {
            let next = parent_state.exit_reaper.clone();
            drop(parent_state);
            drop(topology);
            drop(parent);
            candidate = resolve_live_task_parent(publication, next, None);
            continue;
        }
        drop(parent_state);

        let child_state = child.state.lock();
        let publishable = child_state.live && child_state.parent.is_none();
        drop(child_state);
        if !publishable {
            drop(topology);
            drop(parent);
            panic!("exact task-parent relation published twice");
        }
        let retired = link_task_parent_locked(child, &parent);
        drop(topology);
        drop(retired);
        drop(parent);
        return;
    }
}

fn task_parent_node_snapshot(
    publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
) -> Option<Arc<TaskParentNode>> {
    let candidate = {
        let topology = TASK_PARENT_TOPOLOGY.lock();
        let state = node.state.lock();
        let candidate = state.live.then(|| state.parent.clone()).flatten();
        drop(state);
        drop(topology);
        candidate
    };
    resolve_live_task_parent(publication, candidate, None)
}

fn task_parent_node_matches(
    publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
    parent: &Arc<TaskParentNode>,
) -> bool {
    task_parent_node_snapshot(publication, node)
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, parent))
}

pub(super) fn task_parent_security_snapshot(
    publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
) -> Option<TaskParentSnapshot> {
    let parent = task_parent_node_snapshot(publication, node)?;
    let slot = parent.credential.upgrade()?;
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
    if !task_parent_node_matches(publication, node, &snapshot.parent) {
        return false;
    }
    let Some(slot) = snapshot.parent.credential.upgrade() else {
        return false;
    };
    if !Arc::ptr_eq(&slot, &snapshot.credential_slot) {
        return false;
    }
    let credential = slot.current();
    let credential_matches = Arc::ptr_eq(&credential, &snapshot.credential);
    drop(credential);
    drop(slot);
    credential_matches && task_parent_node_matches(publication, node, &snapshot.parent)
}

pub(super) fn try_lock_task_parent_security_snapshot<'a>(
    publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
    snapshot: &'a TaskParentSnapshot,
) -> TaskParentCredentialPin<'a> {
    if !task_parent_node_matches(publication, node, &snapshot.parent) {
        return TaskParentCredentialPin::Stale;
    }
    let Some(slot) = snapshot.parent.credential.upgrade() else {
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
        || !task_parent_node_matches(publication, node, &snapshot.parent)
    {
        return TaskParentCredentialPin::Stale;
    }
    TaskParentCredentialPin::Pinned(guard)
}

/// Rebinds one exact child only when it still belongs directly to the
/// departing task. The authoritative process core has already moved the
/// child's process to `replacement`; this function mirrors only that supplied
/// identity and never performs subreaper selection itself.
fn reparent_task_parent_if_owned(
    _publication: &TaskParentPublicationGuard<'_>,
    child: &Arc<TaskParentNode>,
    expected_parent: &Arc<TaskParentNode>,
    replacement: &Arc<TaskParentNode>,
) -> Option<u32> {
    let topology = TASK_PARENT_TOPOLOGY.lock();
    let child_state = child.state.lock();
    let owned = child_state.live
        && child_state
            .parent
            .as_ref()
            .is_some_and(|parent| Arc::ptr_eq(parent, expected_parent));
    drop(child_state);
    if !owned {
        drop(topology);
        return None;
    }
    let replacement_state = replacement.state.lock();
    let replacement_live = replacement_state.live;
    drop(replacement_state);
    if !replacement_live || Arc::ptr_eq(child, replacement) {
        drop(topology);
        return None;
    }
    let retired_unlink = unlink_task_parent_locked(child);
    let retired_link = link_task_parent_locked(child, replacement);
    let signo = child.pdeath_signal.load(Ordering::Acquire);
    drop(topology);
    drop(retired_unlink);
    drop(retired_link);
    Some(signo)
}

pub(super) fn reparent_task_parent_children_matching(
    publication: &TaskParentPublicationGuard<'_>,
    departing: &Arc<TaskParentNode>,
    replacement: &Arc<TaskParentNode>,
    mut matches: impl FnMut(&Arc<TaskParentNode>) -> bool,
    mut deliver: impl FnMut(Arc<TaskParentNode>, u32),
) {
    let first = {
        let topology = TASK_PARENT_TOPOLOGY.lock();
        let mut state = departing.state.lock();
        // Install the reaper hop in the same transaction that takes the
        // children, as Linux's forget_original_parent() does under
        // tasklist_lock: a child's retained `real_parent` identity must
        // resolve to the replacement reaper from the moment it leaves this
        // node's child list, never to this dead node while it is still marked
        // live.
        if state.live {
            state.live = false;
            state.exit_reaper = Some(replacement.clone());
        }
        let first = state.first_child.clone();
        drop(state);
        drop(topology);
        first
    };
    let mut child = first.and_then(|child| child.upgrade());
    let mut remaining = TASK_PARENT_RELATION_HARD_LIMIT.saturating_add(1);
    while let Some(current) = child {
        assert!(remaining != 0, "cycle in exact task-parent child list");
        remaining -= 1;

        // Publication serialization keeps the list stable except for the
        // current node we may unlink below. Retain its original successor
        // before performing that mutation, and destroy the Weak outside the
        // topology spin section.
        let next = {
            let topology = TASK_PARENT_TOPOLOGY.lock();
            let next = current.state.lock().next_sibling.clone();
            drop(topology);
            next
        };
        let next = next.and_then(|next| next.upgrade());
        if matches(&current) {
            let signo =
                reparent_task_parent_if_owned(publication, &current, departing, replacement)
                    .expect("matching exact child left departing parent under publication gate");
            deliver(current, signo);
        } else {
            drop(current);
        }
        child = next;
    }
}

pub(super) fn finish_task_parent_exit(
    _publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
    reaper: Option<Arc<TaskParentNode>>,
) -> bool {
    let (replaced, retired) = {
        let topology = TASK_PARENT_TOPOLOGY.lock();
        let mut state = node.state.lock();
        if state.first_child.is_some() {
            drop(state);
            drop(topology);
            return false;
        }
        // A child born under this task retains it as its `real_parent`, and
        // Linux keeps that name until the child is reaped: `forget_original_parent()`
        // reparents every child to the selected live reaper before
        // `release_task()` (`kernel/exit.c:684-728`). The reparent batch has
        // normally already retired this node and installed that hop in the
        // same transaction that moved the children; only an exit without a
        // batch still publishes the hop here.
        let replaced = if state.live {
            state.live = false;
            match reaper {
                Some(reaper) => state.exit_reaper.replace(reaper),
                None => state.exit_reaper.take(),
            }
        } else {
            None
        };
        // `unlink_task_parent_locked` takes this same node's state lock, so the
        // guard must be released first: a `SpinNoIrq` is not recursive.
        drop(state);
        let retired = unlink_task_parent_locked(node);
        drop(topology);
        (replaced, retired)
    };
    drop(replaced);
    drop(retired);
    true
}

/// Marks one exact parent task dead, detaches it from its own parent, and
/// processes every exact child. Each child relation is rebound under the
/// topology lock; signal delivery runs only after that lock is released.
pub(super) fn exit_task_parent_relation(
    publication: &TaskParentPublicationGuard<'_>,
    node: &Arc<TaskParentNode>,
    primary_reaper: Option<Arc<TaskParentNode>>,
    fallback_reaper: Option<Arc<TaskParentNode>>,
    mut deliver: impl FnMut(Arc<TaskParentNode>, u32),
) {
    let primary_reaper =
        resolve_live_task_parent(publication, primary_reaper, fallback_reaper.as_ref());
    let fallback_reaper = resolve_live_task_parent(publication, fallback_reaper, None);
    let (retired, old_exit_reaper) = {
        let topology = TASK_PARENT_TOPOLOGY.lock();
        let selected_reaper = primary_reaper
            .as_ref()
            .filter(|candidate| !Arc::ptr_eq(candidate, node) && candidate.state.lock().live)
            .cloned()
            .or_else(|| {
                fallback_reaper
                    .as_ref()
                    .filter(|candidate| {
                        !Arc::ptr_eq(candidate, node) && candidate.state.lock().live
                    })
                    .cloned()
            });
        let old_exit_reaper = {
            let mut state = node.state.lock();
            if !state.live {
                drop(state);
                drop(topology);
                drop(selected_reaper);
                drop(primary_reaper);
                drop(fallback_reaper);
                return;
            }
            state.live = false;
            core::mem::replace(&mut state.exit_reaper, selected_reaper)
        };
        let retired = unlink_task_parent_locked(node);
        drop(topology);
        (retired, old_exit_reaper)
    };
    drop(retired);
    drop(old_exit_reaper);
    drop(primary_reaper);

    loop {
        let reaper = {
            let topology = TASK_PARENT_TOPOLOGY.lock();
            let candidate = node.state.lock().exit_reaper.clone();
            drop(topology);
            resolve_live_task_parent(publication, candidate, fallback_reaper.as_ref())
        };
        let delivery = {
            let topology = TASK_PARENT_TOPOLOGY.lock();
            let child = node
                .state
                .lock()
                .first_child
                .as_ref()
                .and_then(Weak::upgrade);
            let Some(child) = child else {
                let stale = node.state.lock().first_child.take();
                drop(topology);
                drop(stale);
                drop(reaper);
                break;
            };
            if reaper
                .as_ref()
                .is_some_and(|candidate| !candidate.state.lock().live)
            {
                drop(topology);
                drop(child);
                drop(reaper);
                continue;
            }
            let child_live = child.state.lock().live;
            let retired_unlink = unlink_task_parent_locked(&child);
            let retired_link = if child_live {
                reaper
                    .as_ref()
                    .map(|reaper| link_task_parent_locked(&child, reaper))
            } else {
                None
            };
            let signo = child.pdeath_signal.load(Ordering::Acquire);
            drop(topology);
            drop(retired_unlink);
            drop(retired_link);
            drop(reaper);
            child_live.then_some((child, signo))
        };
        if let Some((child, signo)) = delivery {
            deliver(child, signo);
        }
    }
    drop(fallback_reaper);
}

#[cfg(test)]
mod task_parent_tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;
    use crate::task::UserNamespace;

    fn node(tid: Pid) -> Arc<TaskParentNode> {
        TaskParentNode::try_new(tid, Weak::new(), Weak::new()).unwrap()
    }

    fn credential_node(tid: Pid, slot: &Arc<CredentialSlot>) -> Arc<TaskParentNode> {
        TaskParentNode::try_new(tid, Weak::new(), Arc::downgrade(slot)).unwrap()
    }

    fn publish_task_parent_relation(child: &Arc<TaskParentNode>, choice: TaskParentChoice) {
        let publication = lock_task_parent_publication();
        super::publish_task_parent_relation(&publication, child, choice)
    }

    fn task_parent_node_snapshot(node: &Arc<TaskParentNode>) -> Option<Arc<TaskParentNode>> {
        let publication = lock_task_parent_publication();
        super::task_parent_node_snapshot(&publication, node)
    }

    fn task_parent_node_matches(node: &Arc<TaskParentNode>, parent: &Arc<TaskParentNode>) -> bool {
        let publication = lock_task_parent_publication();
        super::task_parent_node_matches(&publication, node, parent)
    }

    fn task_parent_security_snapshot(node: &Arc<TaskParentNode>) -> Option<TaskParentSnapshot> {
        let publication = lock_task_parent_publication();
        super::task_parent_security_snapshot(&publication, node)
    }

    fn task_parent_security_snapshot_matches(
        node: &Arc<TaskParentNode>,
        snapshot: &TaskParentSnapshot,
    ) -> bool {
        let publication = lock_task_parent_publication();
        super::task_parent_security_snapshot_matches(&publication, node, snapshot)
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

    fn exit_task_parent_relation(
        node: &Arc<TaskParentNode>,
        primary_reaper: Option<Arc<TaskParentNode>>,
        fallback_reaper: Option<Arc<TaskParentNode>>,
        deliver: impl FnMut(Arc<TaskParentNode>, u32),
    ) {
        let publication = lock_task_parent_publication();
        super::exit_task_parent_relation(
            &publication,
            node,
            primary_reaper,
            fallback_reaper,
            deliver,
        )
    }

    fn retire(node: &Arc<TaskParentNode>) {
        exit_task_parent_relation(node, None, None, |_, _| {});
    }

    #[test]
    fn exact_parent_publication_distinguishes_caller_and_inherited_parent() {
        let grandparent = node(101);
        let caller = node(102);
        let direct_child = node(103);
        let inherited_child = node(104);

        publish_task_parent_relation(&caller, TaskParentChoice::Caller(grandparent.clone()));
        publish_task_parent_relation(&direct_child, TaskParentChoice::Caller(caller.clone()));
        publish_task_parent_relation(&inherited_child, TaskParentChoice::Inherit(caller.clone()));

        let direct = task_parent_node_snapshot(&direct_child).unwrap();
        let inherited = task_parent_node_snapshot(&inherited_child).unwrap();
        assert!(Arc::ptr_eq(&direct, &caller));
        assert!(Arc::ptr_eq(&inherited, &grandparent));

        retire(&direct_child);
        retire(&inherited_child);
        retire(&caller);
        retire(&grandparent);
    }

    #[test]
    fn parent_thread_exit_notifies_and_reparents_to_live_sibling() {
        let parent = node(201);
        let sibling = node(202);
        let child = node(203);
        child.pdeath_signal.store(12, Ordering::Release);
        publish_task_parent_relation(&child, TaskParentChoice::Caller(parent.clone()));

        let mut delivered = Vec::new();
        exit_task_parent_relation(&parent, Some(sibling.clone()), None, |target, signo| {
            delivered.push((target, signo));
        });
        assert_eq!(delivered.len(), 1);
        assert!(Arc::ptr_eq(&delivered[0].0, &child));
        assert_eq!(delivered[0].1, 12);
        assert!(Arc::ptr_eq(
            &task_parent_node_snapshot(&child).unwrap(),
            &sibling
        ));

        delivered.clear();
        exit_task_parent_relation(&sibling, None, None, |target, signo| {
            delivered.push((target, signo));
        });
        assert_eq!(delivered.len(), 1);
        assert!(Arc::ptr_eq(&delivered[0].0, &child));
        assert_eq!(delivered[0].1, 12);
        assert!(task_parent_node_snapshot(&child).is_none());

        retire(&child);
    }

    #[test]
    fn authoritative_batch_reparents_only_the_supplied_exact_child() {
        let parent = node(211);
        let other_parent = node(212);
        let reaper = node(213);
        let child = node(214);
        let unrelated = node(215);
        child.pdeath_signal.store(15, Ordering::Release);

        let publication = lock_task_parent_publication();
        super::publish_task_parent_relation(
            &publication,
            &child,
            TaskParentChoice::Caller(parent.clone()),
        );
        super::publish_task_parent_relation(
            &publication,
            &unrelated,
            TaskParentChoice::Caller(other_parent.clone()),
        );
        assert!(!super::finish_task_parent_exit(&publication, &parent, None));
        let mut delivered = None;
        super::reparent_task_parent_children_matching(
            &publication,
            &parent,
            &reaper,
            |candidate| Arc::ptr_eq(candidate, &child),
            |candidate, signo| delivered = Some((candidate, signo)),
        );
        let (delivered_child, delivered_signo) = delivered.unwrap();
        assert!(Arc::ptr_eq(&delivered_child, &child));
        assert_eq!(delivered_signo, 15);
        assert!(Arc::ptr_eq(
            &super::task_parent_node_snapshot(&publication, &child).unwrap(),
            &reaper
        ));
        assert!(Arc::ptr_eq(
            &super::task_parent_node_snapshot(&publication, &unrelated).unwrap(),
            &other_parent
        ));
        assert!(super::finish_task_parent_exit(&publication, &parent, None));
        super::exit_task_parent_relation(&publication, &child, None, None, |_, _| {});
        super::exit_task_parent_relation(&publication, &unrelated, None, None, |_, _| {});
        super::exit_task_parent_relation(&publication, &other_parent, None, None, |_, _| {});
        super::exit_task_parent_relation(&publication, &reaper, None, None, |_, _| {});
        drop(publication);
    }

    #[test]
    fn finished_parent_retains_the_reaper_its_children_resolve_through() {
        let parent = node(221);
        let reaper = node(222);
        let publication = lock_task_parent_publication();
        assert!(super::finish_task_parent_exit(
            &publication,
            &parent,
            Some(reaper.clone())
        ));
        // A child's retained `real_parent` identity resolves through the dead
        // node's hop to the live replacement, as `forget_original_parent()`
        // installed it (kernel/exit.c:684-728).
        let resolved = super::resolve_retained_task_parent(&parent).expect("reaper hop");
        assert!(Arc::ptr_eq(&resolved, &reaper));
        drop(resolved);
        drop(publication);
    }

    #[test]
    fn root_parent_inheritance_is_valid_and_does_not_create_a_self_cycle() {
        let root = node(301);
        let sibling = node(302);

        publish_task_parent_relation(&sibling, TaskParentChoice::Inherit(root.clone()));
        assert!(task_parent_node_snapshot(&sibling).is_none());
        assert!(root.state.lock().first_child.is_none());

        retire(&sibling);
        retire(&root);
    }

    #[test]
    fn publication_after_parent_exit_follows_the_exact_reaper_chain() {
        let parent = node(301);
        let reaper = node(302);
        let child = node(303);
        exit_task_parent_relation(&parent, Some(reaper.clone()), None, |_, _| {});

        publish_task_parent_relation(&child, TaskParentChoice::Caller(parent.clone()));
        assert!(Arc::ptr_eq(
            &task_parent_node_snapshot(&child).unwrap(),
            &reaper
        ));
        assert!(parent.state.lock().first_child.is_none());

        retire(&child);
        retire(&reaper);
    }

    #[test]
    fn relation_charge_limit_rolls_back_exactly() {
        let counter = AtomicUsize::new(0);
        assert!(try_reserve_task_parent_relation(&counter, 2));
        assert!(try_reserve_task_parent_relation(&counter, 2));
        assert!(!try_reserve_task_parent_relation(&counter, 2));
        assert_eq!(counter.load(Ordering::Acquire), 2);
    }

    #[test]
    fn numeric_tid_reuse_cannot_alias_group_delivery_trigger_identity() {
        let parent = node(401);
        let old_child = node(402);
        let reused_tid_child = node(402);
        old_child.pdeath_signal.store(9, Ordering::Release);
        publish_task_parent_relation(&old_child, TaskParentChoice::Caller(parent.clone()));

        let mut delivered = None;
        exit_task_parent_relation(&parent, None, None, |target, _| delivered = Some(target));
        let delivered = delivered.unwrap();
        assert!(Arc::ptr_eq(&delivered, &old_child));
        assert!(!Arc::ptr_eq(&delivered, &reused_tid_child));

        retire(&old_child);
        retire(&reused_tid_child);
    }

    #[test]
    fn nested_subreaper_exit_reparents_and_notifies_at_each_exact_death() {
        let init = node(501);
        let subreaper = node(502);
        let parent = node(503);
        let child = node(504);
        child.pdeath_signal.store(10, Ordering::Release);
        publish_task_parent_relation(&child, TaskParentChoice::Caller(parent.clone()));

        let mut deliveries = Vec::new();
        exit_task_parent_relation(
            &parent,
            Some(subreaper.clone()),
            Some(init.clone()),
            |target, signo| deliveries.push((target, signo)),
        );
        assert!(Arc::ptr_eq(
            &task_parent_node_snapshot(&child).unwrap(),
            &subreaper
        ));
        exit_task_parent_relation(
            &subreaper,
            Some(init.clone()),
            Some(init.clone()),
            |target, signo| deliveries.push((target, signo)),
        );
        assert!(Arc::ptr_eq(
            &task_parent_node_snapshot(&child).unwrap(),
            &init
        ));
        assert_eq!(deliveries.len(), 2);
        assert!(
            deliveries
                .iter()
                .all(|(target, signo)| Arc::ptr_eq(target, &child) && *signo == 10)
        );

        retire(&child);
        retire(&init);
    }

    #[test]
    fn stale_parent_snapshot_fails_after_exact_reparent() {
        let parent = node(601);
        let reaper = node(602);
        let child = node(603);
        publish_task_parent_relation(&child, TaskParentChoice::Caller(parent.clone()));
        let snapshot = task_parent_node_snapshot(&child).unwrap();

        exit_task_parent_relation(&parent, Some(reaper.clone()), None, |_, _| {});
        assert!(!task_parent_node_matches(&child, &snapshot));
        assert!(task_parent_node_matches(&child, &reaper));

        retire(&child);
        retire(&reaper);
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
