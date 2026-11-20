//! Queued descriptor-transfer ownership, independent of ancillary byte layout.

use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::sync::atomic::{AtomicUsize, Ordering};

use spin::Mutex;

use crate::OfdId;

/// A real, republishable descriptor authority held by a transferred right.
///
/// A custody owns exactly one strong reference to the OFD. These operations
/// supply resource identity and accounting, not graph or queue policy. They
/// must not enter the graph while a node or graph lock is held.
pub trait ScmCustody {
    /// The embedding's actual open file description.
    type Description;

    /// Borrows the exact retained description without adding another root.
    fn description(&self) -> &Arc<Self::Description>;

    /// Stable identity independent of fd number or transport address reuse.
    fn identity(description: &Self::Description) -> OfdId;

    /// Whether the kernel still accounts a live descriptor for this OFD.
    fn has_live_descriptor(description: &Self::Description) -> bool;

    /// Acquires an independent republishable authority for MSG_PEEK.
    fn duplicate(&self) -> Self;
}

/// Admission failures from the queued-right owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScmRightsError {
    /// The in-flight reference limit would be exceeded.
    InflightLimit,
    /// Reserving graph/storage memory failed.
    NoMemory,
    /// No owner is registered for the receive endpoint.
    MissingEndpoint,
    /// A message belongs to another graph domain.
    WrongGraph,
    /// The endpoint-publication generation cannot advance.
    GenerationExhausted,
}

struct EndpointOwner<D> {
    key: usize,
    generation: u64,
    id: OfdId,
    description: Weak<D>,
}

struct RightsNode<C> {
    rights: Mutex<Vec<C>>,
    // None is pending send or PEEK custody retained by its caller. An
    // attached node names a receive queue, not the OFD that once owned it.
    endpoint: Mutex<Option<usize>>,
}

struct GraphState<C: ScmCustody> {
    nodes: Vec<Weak<RightsNode<C>>>,
    endpoints: Vec<EndpointOwner<C::Description>>,
    next_generation: u64,
}

impl<C: ScmCustody> GraphState<C> {
    fn endpoint_slot(&self, key: usize) -> Result<usize, usize> {
        self.endpoints.binary_search_by_key(&key, |entry| entry.key)
    }

    fn endpoint(&self, key: usize) -> Option<&EndpointOwner<C::Description>> {
        self.endpoint_slot(key)
            .ok()
            .map(|index| &self.endpoints[index])
    }
}

/// Explicit owner of in-flight rights, their receive queues and word-level
/// OFD reachability. No global socket namespace or caller is selected here.
pub struct ScmRightsGraph<C: ScmCustody> {
    state: Mutex<GraphState<C>>,
    inflight: AtomicUsize,
    limit: usize,
}

impl<C: ScmCustody> ScmRightsGraph<C> {
    /// Creates one independent domain with a retained-right ceiling.
    pub const fn new(limit: usize) -> Self {
        Self {
            state: Mutex::new(GraphState {
                nodes: Vec::new(),
                endpoints: Vec::new(),
                next_generation: 1,
            }),
            inflight: AtomicUsize::new(0),
            limit,
        }
    }

    /// Number of admitted rights, including snapshots not yet queued.
    pub fn inflight(&self) -> usize {
        self.inflight.load(Ordering::Acquire)
    }

    /// Admits the complete owned send list or drops it without publication.
    pub fn admit(&self, rights: Vec<C>) -> Result<ScmRights<'_, C>, ScmRightsError> {
        let count = rights.len();
        self.inflight
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(count).filter(|next| *next <= self.limit)
            })
            .map_err(|_| ScmRightsError::InflightLimit)?;
        let mut message = ScmRights {
            graph: self,
            node: None,
            count,
        };
        if count == 0 {
            return Ok(message);
        }

        let node = Arc::try_new(RightsNode {
            rights: Mutex::new(rights),
            endpoint: Mutex::new(None),
        })
        .map_err(|_| ScmRightsError::NoMemory)?;
        {
            let mut state = self.state.lock();
            state.nodes.retain(|node| node.strong_count() != 0);
            state
                .nodes
                .try_reserve(1)
                .map_err(|_| ScmRightsError::NoMemory)?;
            state.nodes.push(Arc::downgrade(&node));
        }
        message.node = Some(node);
        Ok(message)
    }

    /// Publishes an endpoint's new OFD owner, for example on accept.
    ///
    /// Previously queued messages name the queue and immediately follow its
    /// new owner. The embedding must keep the opaque endpoint key bound to
    /// the retained transport used for publication.
    pub fn register_endpoint(
        &self,
        endpoint: usize,
        owner: &Arc<C::Description>,
    ) -> Result<(), ScmRightsError> {
        self.prepare_endpoint(endpoint, owner)?.commit();
        Ok(())
    }

    /// Prepares ownership before publishing the corresponding transport.
    ///
    /// Dropping the receipt rolls back this exact registration, but never
    /// removes a later publication for the endpoint.
    pub fn prepare_endpoint(
        &self,
        endpoint: usize,
        owner: &Arc<C::Description>,
    ) -> Result<ScmEndpointRegistration<'_, C>, ScmRightsError> {
        let mut state = self.state.lock();
        state
            .endpoints
            .retain(|entry| entry.description.strong_count() != 0);
        let generation = state.next_generation;
        let next = generation
            .checked_add(1)
            .ok_or(ScmRightsError::GenerationExhausted)?;
        let binding = EndpointOwner {
            key: endpoint,
            generation,
            id: C::identity(owner),
            description: Arc::downgrade(owner),
        };
        match state.endpoint_slot(endpoint) {
            Ok(index) => state.endpoints[index] = binding,
            Err(index) => {
                state
                    .endpoints
                    .try_reserve(1)
                    .map_err(|_| ScmRightsError::NoMemory)?;
                state.endpoints.insert(index, binding);
            }
        }
        state.next_generation = next;
        Ok(ScmEndpointRegistration {
            graph: self,
            endpoint,
            generation,
            committed: false,
        })
    }

    /// Pins the current real endpoint owner, with no graph lock retained.
    pub fn endpoint_owner(&self, endpoint: usize) -> Option<Arc<C::Description>> {
        let owner = self.state.lock().endpoint(endpoint)?.description.clone();
        owner.upgrade()
    }

    /// Attaches the pending messages of one send to the named receive queue.
    ///
    /// The iterator is expected to contain messages admitted by this graph.
    /// Endpoint replacement and the whole attachment are serialized with GC.
    pub fn bind_messages<'m, 'g: 'm>(
        &self,
        endpoint: usize,
        messages: impl IntoIterator<Item = &'m ScmRights<'g, C>>,
    ) -> Result<(), ScmRightsError>
    where
        C: 'g,
    {
        let mut messages = messages.into_iter().peekable();
        if messages.peek().is_none() {
            return Ok(());
        }
        let state = self.state.lock();
        if state.endpoint(endpoint).is_none() {
            return Err(ScmRightsError::MissingEndpoint);
        }
        for message in messages {
            if !core::ptr::eq(self, message.graph) {
                return Err(ScmRightsError::WrongGraph);
            }
            if let Some(node) = &message.node {
                *node.endpoint.lock() = Some(endpoint);
            }
        }
        Ok(())
    }

    /// Severs unreachable queued rights. Scratch exhaustion leaves their
    /// custody intact. File and message destruction occurs after unlocking.
    pub fn collect(&self) {
        let mut pins = Vec::new();
        let mut retired = Vec::new();
        let mut state = self.state.lock();
        state.nodes.retain(|entry| entry.strong_count() != 0);
        if pins.try_reserve_exact(state.nodes.len()).is_err()
            || retired.try_reserve_exact(state.nodes.len()).is_err()
        {
            return;
        }
        pins.extend(state.nodes.iter().filter_map(Weak::upgrade));
        let _ = collect_reachable(&state, &pins, &mut retired);
        drop(state);
        drop(retired);
        drop(pins);
    }
}

fn mark(marked: &mut Vec<OfdId>, id: OfdId) -> Result<bool, ScmRightsError> {
    match marked.binary_search(&id) {
        Ok(_) => Ok(false),
        Err(index) => {
            marked
                .try_reserve(1)
                .map_err(|_| ScmRightsError::NoMemory)?;
            marked.insert(index, id);
            Ok(true)
        }
    }
}

fn collect_reachable<C: ScmCustody>(
    state: &GraphState<C>,
    nodes: &[Arc<RightsNode<C>>],
    retired: &mut Vec<Vec<C>>,
) -> Result<(), ScmRightsError> {
    let mut incoming: Vec<(OfdId, usize)> = Vec::new();
    let mut marked = Vec::new();
    for node in nodes {
        for right in node.rights.lock().iter() {
            let id = C::identity(right.description());
            match incoming.binary_search_by_key(&id, |&(known, _)| known) {
                Ok(index) => incoming[index].1 += 1,
                Err(index) => {
                    incoming
                        .try_reserve(1)
                        .map_err(|_| ScmRightsError::NoMemory)?;
                    incoming.insert(index, (id, 1));
                }
            }
        }
    }
    let edges = |id| {
        incoming
            .binary_search_by_key(&id, |&(known, _)| known)
            .map_or(0, |index| incoming[index].1)
    };
    for node in nodes {
        let endpoint = *node.endpoint.lock();
        for right in node.rights.lock().iter() {
            let file = right.description();
            let id = C::identity(file);
            if endpoint.is_none()
                || C::has_live_descriptor(file)
                || Arc::strong_count(file) > edges(id)
            {
                mark(&mut marked, id)?;
            }
        }
        if let Some(owner) = endpoint.and_then(|key| state.endpoint(key))
            // A Weak count excludes collector pins. A live descriptor has
            // its own Arc; a queue owner need not itself be a queued target.
            && owner.description.strong_count() > edges(owner.id)
        {
            mark(&mut marked, owner.id)?;
        }
    }

    loop {
        let mut changed = false;
        for node in nodes {
            let endpoint = *node.endpoint.lock();
            if let Some(owner) = endpoint.and_then(|key| state.endpoint(key))
                && marked.binary_search(&owner.id).is_ok()
            {
                // Only owner -> target. An externally rooted target never
                // roots the receiver or other targets of its message.
                for right in node.rights.lock().iter() {
                    changed |= mark(&mut marked, C::identity(right.description()))?;
                }
            }
        }
        if !changed {
            break;
        }
    }

    for node in nodes {
        let endpoint = *node.endpoint.lock();
        let Some(endpoint) = endpoint else {
            continue;
        };
        if state
            .endpoint(endpoint)
            .is_some_and(|owner| marked.binary_search(&owner.id).is_ok())
        {
            continue;
        }
        let mut rights = node.rights.lock();
        if !rights.is_empty() {
            // The caller admitted one retirement entry for every live node.
            retired.push(core::mem::take(&mut *rights));
        }
    }
    Ok(())
}

/// One admitted rights message. It retains the exact custody and charge
/// until the consuming receive, pending PEEK snapshot, or queue owner drops it.
pub struct ScmRights<'g, C: ScmCustody> {
    graph: &'g ScmRightsGraph<C>,
    node: Option<Arc<RightsNode<C>>>,
    count: usize,
}

impl<C: ScmCustody> ScmRights<'_, C> {
    /// Borrows the current custody under its message lock. The consumer
    /// must not enter graph mutation or collection from the callback.
    pub fn with_custodies<R>(&self, consume: impl FnOnce(&[C]) -> R) -> R {
        if let Some(node) = &self.node {
            consume(&node.rights.lock())
        } else {
            consume(&[])
        }
    }

    /// Makes an independent pending snapshot; the source queue is untouched.
    pub fn try_peek(&self) -> Result<Self, ScmRightsError> {
        let rights = self.with_custodies(|source| {
            let mut rights = Vec::new();
            rights
                .try_reserve_exact(source.len())
                .map_err(|_| ScmRightsError::NoMemory)?;
            rights.extend(source.iter().map(C::duplicate));
            Ok(rights)
        })?;
        self.graph.admit(rights)
    }
}

impl<C: ScmCustody> Drop for ScmRights<'_, C> {
    fn drop(&mut self) {
        let node = self.node.take();
        if node.is_some() {
            self.graph.collect();
        }
        // Release the owned message before making its quota reusable.
        drop(node);
        self.graph.inflight.fetch_sub(self.count, Ordering::AcqRel);
    }
}

/// Exact rollback receipt for endpoint publication.
#[must_use = "dropping an uncommitted receipt removes the endpoint registration"]
pub struct ScmEndpointRegistration<'g, C: ScmCustody> {
    graph: &'g ScmRightsGraph<C>,
    endpoint: usize,
    generation: u64,
    committed: bool,
}

impl<C: ScmCustody> ScmEndpointRegistration<'_, C> {
    /// Keeps the endpoint registered after the transport transaction commits.
    pub fn commit(mut self) {
        self.committed = true;
    }
}

impl<C: ScmCustody> Drop for ScmEndpointRegistration<'_, C> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut state = self.graph.state.lock();
        if let Ok(index) = state.endpoint_slot(self.endpoint)
            && state.endpoints[index].generation == self.generation
        {
            state.endpoints.remove(index);
        }
    }
}
