#![cfg(feature = "alloc")]

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use tk_linux_fd::{OfdId, ScmCustody, ScmRightsError, ScmRightsGraph};

struct File {
    id: OfdId,
    descriptor: AtomicBool,
}

fn file(id: u64) -> Arc<File> {
    Arc::new(File {
        id: OfdId::new(id).unwrap(),
        descriptor: AtomicBool::new(true),
    })
}

struct Custody(Arc<File>);

impl ScmCustody for Custody {
    type Description = File;
    fn description(&self) -> &Arc<File> {
        &self.0
    }
    fn identity(file: &File) -> OfdId {
        file.id
    }
    fn has_live_descriptor(file: &File) -> bool {
        file.descriptor.load(Ordering::Acquire)
    }
    fn duplicate(&self) -> Self {
        Self(self.0.clone())
    }
}

#[test]
fn queued_right_survives_sender_close_and_peek_has_independent_custody() {
    let graph = ScmRightsGraph::new(3);
    let receiver = file(1);
    let transferred = file(2);
    graph.prepare_endpoint(10, &receiver).unwrap().commit();
    let right = graph.admit(vec![Custody(transferred.clone())]).unwrap();
    graph.bind_messages(10, [&right]).unwrap();
    transferred.descriptor.store(false, Ordering::Release);
    drop(transferred);

    graph.collect();
    assert_eq!(right.with_custodies(|fds| fds[0].0.id.get()), 2);
    let peek = right.try_peek().unwrap();
    assert_eq!(graph.inflight(), 2);

    receiver.descriptor.store(false, Ordering::Release);
    drop(receiver);
    graph.collect();
    assert_eq!(right.with_custodies(|fds| fds.len()), 0);
    assert_eq!(peek.with_custodies(|fds| fds[0].0.id.get()), 2);
    drop(right);
    drop(peek);
    assert_eq!(graph.inflight(), 0);
}

#[test]
fn accept_moves_only_the_accepted_receive_queue_from_its_listener() {
    let graph = ScmRightsGraph::new(3);
    let listener = file(1);
    let accepted = file(2);
    graph.register_endpoint(11, &listener).unwrap();
    graph.register_endpoint(12, &listener).unwrap();
    let first = graph.admit(vec![Custody(file(3))]).unwrap();
    let second = graph.admit(vec![Custody(file(4))]).unwrap();
    graph.bind_messages(11, [&first]).unwrap();
    graph.bind_messages(12, [&second]).unwrap();

    graph.register_endpoint(11, &accepted).unwrap();
    drop(listener);
    graph.collect();
    assert_eq!(first.with_custodies(|fds| fds[0].0.id.get()), 3);
    assert_eq!(second.with_custodies(|fds| fds.len()), 0);
    assert_eq!(graph.endpoint_owner(11).unwrap().id.get(), 2);
}

#[test]
fn uncommitted_endpoint_receipt_cannot_remove_a_later_registration() {
    let graph: ScmRightsGraph<Custody> = ScmRightsGraph::new(3);
    let owner = file(1);
    let rollback = graph.prepare_endpoint(13, &owner).unwrap();
    assert!(graph.endpoint_owner(13).is_some());
    drop(rollback);
    assert!(graph.endpoint_owner(13).is_none());

    let old = graph.prepare_endpoint(13, &owner).unwrap();
    graph.prepare_endpoint(13, &owner).unwrap().commit();
    drop(old);
    assert_eq!(graph.endpoint_owner(13).unwrap().id.get(), 1);
}

#[test]
fn inflight_quota_includes_peek_and_refunds_abandoned_messages() {
    let graph = ScmRightsGraph::new(2);
    let first = graph.admit(vec![Custody(file(1))]).unwrap();
    let clone = first.try_peek().unwrap();
    assert!(matches!(
        graph.admit(vec![Custody(file(2))]),
        Err(ScmRightsError::InflightLimit)
    ));
    drop(clone);
    assert!(graph.admit(vec![Custody(file(2))]).is_ok());
    assert_eq!(graph.inflight(), 1);
}

#[test]
fn pending_send_outlives_its_last_descriptor_until_published_or_abandoned() {
    let graph = ScmRightsGraph::new(2);
    let receiver = file(1);
    let source = file(2);
    graph.register_endpoint(21, &receiver).unwrap();
    let pending = graph.admit(vec![Custody(source.clone())]).unwrap();
    drop(source);
    graph.collect();
    assert_eq!(pending.with_custodies(|fds| fds[0].0.id.get()), 2);
    graph.bind_messages(21, [&pending]).unwrap();
    drop(receiver);
    graph.collect();
    assert_eq!(pending.with_custodies(|fds| fds.len()), 0);
}

#[test]
fn dropping_both_receivers_releases_queued_custody_in_both_directions() {
    let graph = ScmRightsGraph::new(2);
    let left = file(1);
    let right = file(2);
    graph.register_endpoint(21, &left).unwrap();
    graph.register_endpoint(22, &right).unwrap();
    let first = graph.admit(vec![Custody(right.clone())]).unwrap();
    let second = graph.admit(vec![Custody(left.clone())]).unwrap();
    graph.bind_messages(21, [&first]).unwrap();
    graph.bind_messages(22, [&second]).unwrap();

    left.descriptor.store(false, Ordering::Release);
    right.descriptor.store(false, Ordering::Release);
    drop(left);
    drop(right);
    graph.collect();
    assert_eq!(first.with_custodies(|fds| fds.len()), 0);
    assert_eq!(second.with_custodies(|fds| fds.len()), 0);
}

#[test]
fn keeping_a_sent_file_open_does_not_keep_the_closed_receiver() {
    let graph = ScmRightsGraph::new(3);
    let receiver = file(1);
    let external = file(2);
    graph.register_endpoint(21, &receiver).unwrap();
    let weak_receiver = Arc::downgrade(&receiver);
    let message = graph
        .admit(vec![Custody(receiver.clone()), Custody(external.clone())])
        .unwrap();
    graph.bind_messages(21, [&message]).unwrap();

    receiver.descriptor.store(false, Ordering::Release);
    drop(receiver);
    graph.collect();
    assert_eq!(message.with_custodies(|fds| fds.len()), 0);
    assert!(weak_receiver.upgrade().is_none());
    assert!(external.descriptor.load(Ordering::Acquire));
}
