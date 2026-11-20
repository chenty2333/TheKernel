//! Exact-task real-parent ownership, independent of process parentage.
//!
//! A process-domain reaper is chosen by the embedding. This graph records
//! the particular task that owns the relation and follows retained dead-task
//! identities, even after their numeric TIDs have been reused.

use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use kspin::SpinNoIrq;

use crate::Pid;

/// The embedding's exclusive publication gate. The guard must exclude other
/// guards from this lock until dropped. Kernels may use a sleepable mutex:
/// reparent delivery and credential work do not run under the topology spinlock.
pub trait TaskParentPublicationLock {
    /// Exclusive permit held across a publication transaction.
    type Guard<'a>
    where
        Self: 'a;

    /// Acquires the publication gate.
    fn lock(&self) -> Self::Guard<'_>;
}

/// Admission and topology errors for the exact-task graph.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskParentError {
    /// The domain has no capacity for another retained task identity.
    Limit,
    /// Allocating the exact task identity failed.
    NoMemory,
    /// An input node belongs to another domain.
    ForeignDomain,
    /// An input would republish a task or make an invalid parent/reaper edge.
    InvalidRelation,
}

struct Topology {
    spin: SpinNoIrq<()>,
    retained: AtomicUsize,
    limit: usize,
}

/// Bounded owner of exact-task topology and its serialization.
///
/// `L` provides the publication gate needed to compose a task-parent edit
/// with the embedding's process or credential transaction. Traversal and
/// short link changes also take a domain-local IRQ/preemption-excluding lock.
pub struct TaskParentDomain<L> {
    topology: Topology,
    publication: L,
}

impl<L: TaskParentPublicationLock> TaskParentDomain<L> {
    /// Creates an empty independent domain with a retained-node ceiling.
    pub const fn new(publication: L, limit: usize) -> Self {
        Self {
            topology: Topology {
                spin: SpinNoIrq::new(()),
                retained: AtomicUsize::new(0),
                limit,
            },
            publication,
        }
    }

    /// Reserves and allocates a private node with caller-owned runtime data.
    ///
    /// Dropping a private node rolls back admission. After publication the
    /// embedding must retain an owning reference until exit unlinks the node.
    /// The charge is returned when the last strong reference disappears,
    /// not at exit: departed nodes may still name the current real parent.
    pub fn try_node<T>(
        &self,
        kernel_tid: Pid,
        binding: T,
    ) -> Result<Arc<TaskParentNode<'_, T>>, TaskParentError> {
        self.topology
            .retained
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(1)
                    .filter(|&next| next <= self.topology.limit)
            })
            .map_err(|_| TaskParentError::Limit)?;
        // Arc::try_new drops the supplied node on allocation failure, so
        // that path refunds the charge through the same Drop as any rollback.
        Arc::try_new(TaskParentNode {
            topology: &self.topology,
            kernel_tid,
            parent_death_signal: AtomicU32::new(0),
            binding,
            state: SpinNoIrq::new(TaskParentState::new()),
        })
        .map_err(|_| TaskParentError::NoMemory)
    }

    /// Starts an exclusive publication transaction.
    pub fn lock(&self) -> TaskParentPublication<'_, L::Guard<'_>> {
        TaskParentPublication {
            topology: &self.topology,
            _guard: self.publication.lock(),
        }
    }

    /// Follows a retained exact identity to the live task it currently names.
    /// This does not require the outer publication gate; a later mutation or
    /// security decision must revalidate any relation it sampled.
    pub fn resolve_retained<'d, T>(
        &self,
        node: &Arc<TaskParentNode<'d, T>>,
    ) -> Option<Arc<TaskParentNode<'d, T>>> {
        if !self.topology.contains(node) {
            return None;
        }
        self.topology.resolve(Some(node.clone()), None)
    }

    /// Samples the candidate used by clone's real-parent selection.
    ///
    /// The caller choice retains the exact task even if it has exited;
    /// the inherited choice samples its parent (or its recorded reaper).
    /// Revalidate when publishing a relation using the returned identity.
    pub fn candidate_for<'d, T>(
        &self,
        choice: &TaskParentChoice<'d, T>,
    ) -> Option<Arc<TaskParentNode<'d, T>>> {
        let node = choice.node();
        if !self.topology.contains(node) {
            return None;
        }
        match choice {
            TaskParentChoice::Caller(caller) => Some(caller.clone()),
            TaskParentChoice::Inherit(caller) => {
                self.topology.resolve(self.topology.inherited(caller), None)
            }
        }
    }
}

struct TaskParentState<'d, T> {
    live: bool,
    published: bool,
    // Keep the stable next hop on a dead node so a retained parent resolves
    // correctly even during a staged handoff of the departing task's children.
    exit_reaper: Option<Arc<TaskParentNode<'d, T>>>,
    parent: Option<Arc<TaskParentNode<'d, T>>>,
    first_child: Option<Weak<TaskParentNode<'d, T>>>,
    previous_sibling: Option<Weak<TaskParentNode<'d, T>>>,
    next_sibling: Option<Weak<TaskParentNode<'d, T>>>,
}

impl<T> TaskParentState<'_, T> {
    const fn new() -> Self {
        Self {
            live: true,
            published: false,
            exit_reaper: None,
            parent: None,
            first_child: None,
            previous_sibling: None,
            next_sibling: None,
        }
    }
}

/// Immutable allocation identity for one task, not an index keyed by TID.
pub struct TaskParentNode<'d, T> {
    topology: &'d Topology,
    kernel_tid: Pid,
    parent_death_signal: AtomicU32,
    binding: T,
    state: SpinNoIrq<TaskParentState<'d, T>>,
}

impl<T> TaskParentNode<'_, T> {
    /// The immutable kernel TID carried by this allocation.
    pub const fn kernel_tid(&self) -> Pid {
        self.kernel_tid
    }

    /// Caller-chosen runtime data, typically weak credential/task bindings.
    pub const fn binding(&self) -> &T {
        &self.binding
    }

    /// Linux's task-local parent-death signal word. A kernel may also
    /// clear it while publishing new credentials under its credential lock.
    /// The graph samples it with Acquire when it detaches an exact child;
    /// the embedding uses Release for writes.
    pub const fn parent_death_signal(&self) -> &AtomicU32 {
        &self.parent_death_signal
    }
}

impl<T> Drop for TaskParentNode<'_, T> {
    fn drop(&mut self) {
        self.topology.retained.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Clone-time selection of the exact parent.
pub enum TaskParentChoice<'d, T> {
    /// The calling task is the real parent.
    Caller(Arc<TaskParentNode<'d, T>>),
    /// CLONE_PARENT or CLONE_THREAD inherits the caller's real parent.
    Inherit(Arc<TaskParentNode<'d, T>>),
}

impl<'d, T> TaskParentChoice<'d, T> {
    fn node(&self) -> &Arc<TaskParentNode<'d, T>> {
        match self {
            Self::Caller(caller) | Self::Inherit(caller) => caller,
        }
    }
}

struct RetiredTaskParentLinks<'d, T> {
    _parent: Option<Arc<TaskParentNode<'d, T>>>,
    _previous: Option<Weak<TaskParentNode<'d, T>>>,
    _next: Option<Weak<TaskParentNode<'d, T>>>,
    _previous_node: Option<Arc<TaskParentNode<'d, T>>>,
    _next_node: Option<Arc<TaskParentNode<'d, T>>>,
    _displaced_forward: Option<Weak<TaskParentNode<'d, T>>>,
    _displaced_backward: Option<Weak<TaskParentNode<'d, T>>>,
}

fn unlink_task_parent_locked<'d, T>(
    child: &Arc<TaskParentNode<'d, T>>,
) -> RetiredTaskParentLinks<'d, T> {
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

fn link_task_parent_locked<'d, T>(
    child: &Arc<TaskParentNode<'d, T>>,
    parent: &Arc<TaskParentNode<'d, T>>,
) -> RetiredTaskParentLinks<'d, T> {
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

impl Topology {
    fn contains<T>(&self, node: &TaskParentNode<'_, T>) -> bool {
        core::ptr::eq(self, node.topology)
    }

    fn inherited<'d, T>(&self, node: &TaskParentNode<'d, T>) -> Option<Arc<TaskParentNode<'d, T>>> {
        let _topology = self.spin.lock();
        let state = node.state.lock();
        if state.live {
            state.parent.clone()
        } else {
            state.exit_reaper.clone()
        }
    }

    fn resolve<'d, T>(
        &self,
        mut candidate: Option<Arc<TaskParentNode<'d, T>>>,
        fallback: Option<&Arc<TaskParentNode<'d, T>>>,
    ) -> Option<Arc<TaskParentNode<'d, T>>> {
        let mut fallback = fallback;
        let mut remaining = self.limit;
        loop {
            let current = candidate.or_else(|| fallback.take().cloned())?;
            // No valid walk can visit more distinct identities than are
            // charged to this domain. Retire pins outside the spin section.
            remaining = remaining.checked_sub(1)?;
            candidate = {
                let topology = self.spin.lock();
                let state = current.state.lock();
                if state.live {
                    drop(state);
                    drop(topology);
                    return Some(current);
                }
                state.exit_reaper.clone()
            };
        }
    }
}

/// Exclusive exact-task publication transaction. Callers may hold this across
/// other lifecycle work. Mutating methods borrow it exclusively, so match
/// and delivery callbacks cannot reenter graph publication via the same guard.
pub struct TaskParentPublication<'a, G> {
    topology: &'a Topology,
    _guard: G,
}

impl<G> TaskParentPublication<'_, G> {
    fn require_local<T>(&self, node: &TaskParentNode<'_, T>) -> Result<(), TaskParentError> {
        if self.topology.contains(node) {
            Ok(())
        } else {
            Err(TaskParentError::ForeignDomain)
        }
    }

    /// Publishes a private child's real-parent relation without allocating.
    /// A domain root has no exact parent; inheritance from it is valid.
    pub fn publish<'d, T>(
        &mut self,
        child: &Arc<TaskParentNode<'d, T>>,
        choice: TaskParentChoice<'d, T>,
    ) -> Result<(), TaskParentError> {
        self.require_local(child)?;
        self.require_local(choice.node())?;
        let candidate = match choice {
            TaskParentChoice::Caller(parent) => Some(parent),
            TaskParentChoice::Inherit(caller) => self.topology.inherited(&caller),
        };
        let parent = self.topology.resolve(candidate, None);
        let retired = {
            let _topology = self.topology.spin.lock();
            let mut state = child.state.lock();
            // The embedding publishes an unpublished leaf before making
            // it visible as another caller/parent.
            if !state.live
                || state.published
                || state.first_child.is_some()
                || parent
                    .as_ref()
                    .is_some_and(|parent| Arc::ptr_eq(child, parent))
            {
                return Err(TaskParentError::InvalidRelation);
            }
            state.published = true;
            drop(state);
            parent
                .as_ref()
                .map(|parent| link_task_parent_locked(child, parent))
        };
        drop(retired);
        Ok(())
    }

    /// Pins the live real parent of this live task, if any.
    pub fn parent_of<'d, T>(
        &self,
        node: &TaskParentNode<'d, T>,
    ) -> Option<Arc<TaskParentNode<'d, T>>> {
        if !self.topology.contains(node) {
            return None;
        }
        let candidate = {
            let _topology = self.topology.spin.lock();
            let state = node.state.lock();
            state.live.then(|| state.parent.clone()).flatten()
        };
        self.topology.resolve(candidate, None)
    }

    /// Revalidates the current relation by allocation identity, not TID.
    pub fn parent_matches<'d, T>(
        &self,
        node: &TaskParentNode<'d, T>,
        expected: &Arc<TaskParentNode<'d, T>>,
    ) -> bool {
        self.parent_of(node)
            .as_ref()
            .is_some_and(|parent| Arc::ptr_eq(parent, expected))
    }

    // The supplied replacement is selected by the process domain, but
    // enforce the graph's key topology invariant at the boundary: no task
    // may be placed below itself. A dead node redirects logical ancestry
    // to its exit reaper rather than to its former real parent.
    fn can_select_reaper<'d, T>(
        &self,
        departing: &Arc<TaskParentNode<'d, T>>,
        reaper: &Arc<TaskParentNode<'d, T>>,
    ) -> bool {
        {
            let _topology = self.topology.spin.lock();
            if !reaper.state.lock().live {
                return false;
            }
        }

        let mut cursor = Some(reaper.clone());
        let mut remaining = self.topology.limit;
        while let Some(current) = cursor {
            if Arc::ptr_eq(&current, departing) || remaining == 0 {
                return false;
            }
            remaining -= 1;
            cursor = self.topology.inherited(&current);
        }
        true
    }

    /// Begins or advances a staged exit using an authoritative reaper.
    ///
    /// The first call installs the reaper hop on the dead task. Every call
    /// only moves exact children selected by `matches`, using the child's
    /// signal word at the link change. Callbacks run outside the topology
    /// spinlock; the outer publication gate remains held.
    pub fn reparent_children_matching<'d, T>(
        &mut self,
        departing: &Arc<TaskParentNode<'d, T>>,
        replacement: &Arc<TaskParentNode<'d, T>>,
        mut matches: impl FnMut(&Arc<TaskParentNode<'d, T>>) -> bool,
        mut deliver: impl FnMut(Arc<TaskParentNode<'d, T>>, u32),
    ) -> Result<(), TaskParentError> {
        self.require_local(departing)?;
        self.require_local(replacement)?;
        if !self.can_select_reaper(departing, replacement) {
            return Err(TaskParentError::InvalidRelation);
        }

        let (first, retired) = {
            let _topology = self.topology.spin.lock();
            let mut state = departing.state.lock();
            let first = state.first_child.clone();
            let newly_dead = state.live;
            if newly_dead {
                state.live = false;
                state.exit_reaper = Some(replacement.clone());
            }
            drop(state);
            (
                first,
                newly_dead.then(|| unlink_task_parent_locked(departing)),
            )
        };
        drop(retired);

        let mut child = first.and_then(|child| child.upgrade());
        let mut remaining = self.topology.limit;
        while let Some(current) = child {
            remaining = remaining
                .checked_sub(1)
                .ok_or(TaskParentError::InvalidRelation)?;
            // Preserve the original successor before moving this child to a
            // different list. Neither opaque callback holds the spin guard.
            let next = {
                let _topology = self.topology.spin.lock();
                current.state.lock().next_sibling.clone()
            };
            child = next.and_then(|next| next.upgrade());
            if matches(&current) {
                let (retired_unlink, retired_link, signo) = {
                    let _topology = self.topology.spin.lock();
                    let state = current.state.lock();
                    let owned = state.live
                        && state
                            .parent
                            .as_ref()
                            .is_some_and(|parent| Arc::ptr_eq(parent, departing));
                    drop(state);
                    if !owned {
                        return Err(TaskParentError::InvalidRelation);
                    }
                    (
                        unlink_task_parent_locked(&current),
                        link_task_parent_locked(&current, replacement),
                        current.parent_death_signal.load(Ordering::Acquire),
                    )
                };
                drop(retired_unlink);
                drop(retired_link);
                deliver(current, signo);
            }
        }
        Ok(())
    }

    /// Finishes a staged exit, or retires a childless task directly.
    /// Returns false if the embedding still owes an authoritative child handoff.
    pub fn finish_exit<'d, T>(
        &mut self,
        node: &Arc<TaskParentNode<'d, T>>,
        reaper: Option<Arc<TaskParentNode<'d, T>>>,
    ) -> Result<bool, TaskParentError> {
        self.require_local(node)?;
        if let Some(reaper) = reaper.as_ref() {
            self.require_local(reaper)?;
            if !self.can_select_reaper(node, reaper) {
                return Err(TaskParentError::InvalidRelation);
            }
        }
        let retired = {
            let _topology = self.topology.spin.lock();
            let mut state = node.state.lock();
            if state.first_child.is_some() {
                return Ok(false);
            }
            if state.live {
                state.live = false;
                state.exit_reaper = reaper;
            }
            drop(state);
            unlink_task_parent_locked(node)
        };
        drop(retired);
        Ok(true)
    }

    /// Retires a task and rebinds all its children to the exact live reaper
    /// reached through the primary or fallback identity. With no live reaper
    /// the children become parentless. Delivery occurs outside the spinlock.
    pub fn exit<'d, T>(
        &mut self,
        node: &Arc<TaskParentNode<'d, T>>,
        primary: Option<Arc<TaskParentNode<'d, T>>>,
        fallback: Option<Arc<TaskParentNode<'d, T>>>,
        mut deliver: impl FnMut(Arc<TaskParentNode<'d, T>>, u32),
    ) -> Result<(), TaskParentError> {
        self.require_local(node)?;
        for reaper in primary.iter().chain(&fallback) {
            self.require_local(reaper)?;
        }
        let reaper = self
            .topology
            .resolve(primary, fallback.as_ref())
            .filter(|candidate| self.can_select_reaper(node, candidate))
            .or_else(|| {
                self.topology
                    .resolve(fallback, None)
                    .filter(|candidate| self.can_select_reaper(node, candidate))
            });
        let retired = {
            let _topology = self.topology.spin.lock();
            let mut state = node.state.lock();
            if !state.live {
                return Ok(());
            }
            state.live = false;
            state.exit_reaper = reaper.clone();
            drop(state);
            unlink_task_parent_locked(node)
        };
        drop(retired);

        loop {
            let (child, stale, retired_unlink, retired_link, signo) = {
                let _topology = self.topology.spin.lock();
                let child = node
                    .state
                    .lock()
                    .first_child
                    .as_ref()
                    .and_then(Weak::upgrade);
                if let Some(child) = child {
                    let live = child.state.lock().live;
                    let unlinked = unlink_task_parent_locked(&child);
                    let linked = if live {
                        reaper
                            .as_ref()
                            .map(|reaper| link_task_parent_locked(&child, reaper))
                    } else {
                        None
                    };
                    let signo = child.parent_death_signal.load(Ordering::Acquire);
                    (Some((child, live)), None, Some(unlinked), linked, signo)
                } else {
                    (None, node.state.lock().first_child.take(), None, None, 0)
                }
            };
            drop(retired_unlink);
            drop(retired_link);
            drop(stale);
            match child {
                Some((child, true)) => deliver(child, signo),
                Some((_, false)) => {}
                None => break,
            }
        }
        Ok(())
    }
}
