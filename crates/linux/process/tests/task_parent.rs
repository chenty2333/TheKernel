use std::sync::{Arc, Mutex, MutexGuard};

use tk_linux_process::{
    TaskParentChoice, TaskParentDomain, TaskParentError, TaskParentPublicationLock,
};

struct PublicationLock(Mutex<()>);

impl TaskParentPublicationLock for PublicationLock {
    type Guard<'a> = MutexGuard<'a, ()>;

    fn lock(&self) -> Self::Guard<'_> {
        self.0.lock().unwrap()
    }
}

fn domain(limit: usize) -> TaskParentDomain<PublicationLock> {
    TaskParentDomain::new(PublicationLock(Mutex::new(())), limit)
}

#[test]
fn retained_dead_parent_never_resolves_through_a_reused_tid() {
    let graph = domain(5);
    let old_parent = graph.try_node(11, ()).unwrap();
    let reused_tid = graph.try_node(11, ()).unwrap();
    let reaper = graph.try_node(22, ()).unwrap();
    let child = graph.try_node(33, ()).unwrap();
    let mut write = graph.lock();
    write
        .exit(&old_parent, Some(reaper.clone()), None, |_, _| {})
        .unwrap();

    write
        .publish(&child, TaskParentChoice::Caller(old_parent.clone()))
        .unwrap();
    let resolved = graph.resolve_retained(&old_parent).unwrap();
    assert!(Arc::ptr_eq(&resolved, &reaper));
    assert!(!Arc::ptr_eq(&resolved, &reused_tid));
    assert!(write.parent_matches(&child, &resolved));

    write.exit(&reaper, None, None, |_, _| {}).unwrap();
    assert!(graph.resolve_retained(&old_parent).is_none());
    assert!(write.parent_of(&child).is_none());
}

#[test]
fn staged_reparent_publishes_one_retirement_hop_and_only_moves_matching_children() {
    let graph = domain(5);
    let departing = graph.try_node(11, ()).unwrap();
    let reaper = graph.try_node(22, ()).unwrap();
    // Numeric identities can match; each delivery is by exact allocation.
    let first_child = graph.try_node(33, ()).unwrap();
    let second_child = graph.try_node(33, ()).unwrap();
    first_child
        .parent_death_signal()
        .store(10, std::sync::atomic::Ordering::Release);
    second_child
        .parent_death_signal()
        .store(12, std::sync::atomic::Ordering::Release);
    let mut write = graph.lock();
    write
        .publish(&first_child, TaskParentChoice::Caller(departing.clone()))
        .unwrap();
    write
        .publish(&second_child, TaskParentChoice::Caller(departing.clone()))
        .unwrap();

    let mut delivered = Vec::new();
    write
        .reparent_children_matching(
            &departing,
            &reaper,
            |candidate| Arc::ptr_eq(candidate, &first_child),
            |child, signal| {
                // Delivery cannot execute under the topology spinlock.
                assert!(Arc::ptr_eq(
                    &graph.resolve_retained(&departing).unwrap(),
                    &reaper
                ));
                delivered.push((child, signal));
            },
        )
        .unwrap();
    assert_eq!(delivered.len(), 1);
    assert!(Arc::ptr_eq(&delivered[0].0, &first_child));
    assert_eq!(delivered[0].1, 10);
    assert!(!write.finish_exit(&departing, None).unwrap());

    write
        .reparent_children_matching(
            &departing,
            &reaper,
            |_| true,
            |child, signal| delivered.push((child, signal)),
        )
        .unwrap();
    assert_eq!(delivered.len(), 2);
    assert!(Arc::ptr_eq(&delivered[1].0, &second_child));
    assert_eq!(delivered[1].1, 12);
    assert!(write.finish_exit(&departing, None).unwrap());
    assert!(write.parent_matches(&first_child, &reaper));
    assert!(write.parent_matches(&second_child, &reaper));
}

#[test]
fn node_charges_follow_retained_identity_lifetime_in_each_domain() {
    let first = domain(1);
    let second = domain(1);
    let first_node = first.try_node(42, ()).unwrap();
    let second_node = second.try_node(42, ()).unwrap();
    assert!(matches!(first.try_node(3, ()), Err(TaskParentError::Limit)));
    let mut write = first.lock();
    assert_eq!(
        write.publish(&first_node, TaskParentChoice::Caller(second_node.clone())),
        Err(TaskParentError::ForeignDomain),
    );
    write.exit(&first_node, None, None, |_, _| {}).unwrap();
    assert!(matches!(first.try_node(3, ()), Err(TaskParentError::Limit)));
    drop(first_node);
    assert!(first.try_node(42, ()).is_ok());
    assert!(matches!(
        second.try_node(3, ()),
        Err(TaskParentError::Limit)
    ));
}

#[test]
fn descendant_cannot_become_its_own_reaper() {
    let graph = domain(3);
    let parent = graph.try_node(1, ()).unwrap();
    let child = graph.try_node(2, ()).unwrap();
    let mut write = graph.lock();
    write
        .publish(&child, TaskParentChoice::Caller(parent.clone()))
        .unwrap();
    assert_eq!(
        write.reparent_children_matching(&parent, &child, |_| true, |_, _| unreachable!()),
        Err(TaskParentError::InvalidRelation),
    );
    assert!(write.parent_matches(&child, &parent));
}

#[test]
fn clone_parent_and_thread_inherit_the_caller_parent_not_the_caller() {
    let graph = domain(5);
    let root = graph.try_node(1, ()).unwrap();
    let caller = graph.try_node(2, ()).unwrap();
    let direct = graph.try_node(3, ()).unwrap();
    let inherited = graph.try_node(4, ()).unwrap();
    let root_sibling = graph.try_node(5, ()).unwrap();
    let mut write = graph.lock();

    write
        .publish(&caller, TaskParentChoice::Caller(root.clone()))
        .unwrap();
    write
        .publish(&direct, TaskParentChoice::Caller(caller.clone()))
        .unwrap();
    let inherited_choice = TaskParentChoice::Inherit(caller.clone());
    assert!(Arc::ptr_eq(
        &graph.candidate_for(&inherited_choice).unwrap(),
        &root
    ));
    write.publish(&inherited, inherited_choice).unwrap();
    write
        .publish(&root_sibling, TaskParentChoice::Inherit(root.clone()))
        .unwrap();
    assert!(write.parent_matches(&direct, &caller));
    assert!(write.parent_matches(&inherited, &root));
    assert!(write.parent_of(&root_sibling).is_none());
}

#[test]
fn nested_reapers_emit_each_exact_parent_death_and_invalidate_parent_pins() {
    use std::sync::atomic::Ordering;

    let graph = domain(4);
    let init = graph.try_node(1, ()).unwrap();
    let subreaper = graph.try_node(2, ()).unwrap();
    let parent = graph.try_node(3, ()).unwrap();
    let child = graph.try_node(4, ()).unwrap();
    let mut write = graph.lock();
    child.parent_death_signal().store(10, Ordering::Release);
    write
        .publish(&child, TaskParentChoice::Caller(parent.clone()))
        .unwrap();
    let original = write.parent_of(&child).unwrap();

    let mut signals = Vec::new();
    let mut deliver = |target, signo| {
        assert!(Arc::ptr_eq(&target, &child));
        signals.push(signo);
    };
    write
        .exit(
            &parent,
            Some(subreaper.clone()),
            Some(init.clone()),
            &mut deliver,
        )
        .unwrap();
    assert!(!write.parent_matches(&child, &original));
    assert!(write.parent_matches(&child, &subreaper));

    child.parent_death_signal().store(12, Ordering::Release);
    write
        .exit(&subreaper, Some(init.clone()), None, &mut deliver)
        .unwrap();
    assert!(write.parent_matches(&child, &init));
    assert!(Arc::ptr_eq(
        &graph.resolve_retained(&original).unwrap(),
        &init
    ));
    assert_eq!(signals, [10, 12]);
}

#[test]
fn finishing_childless_exit_preserves_the_hop_for_retained_users() {
    let graph = domain(2);
    let departing = graph.try_node(1, ()).unwrap();
    let replacement = graph.try_node(2, ()).unwrap();
    assert!(
        graph
            .lock()
            .finish_exit(&departing, Some(replacement.clone()))
            .unwrap()
    );
    assert!(Arc::ptr_eq(
        &graph.resolve_retained(&departing).unwrap(),
        &replacement
    ));
}
