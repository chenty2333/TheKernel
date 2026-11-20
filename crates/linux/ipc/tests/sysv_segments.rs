use tk_linux_ipc::{
    IpcId, ipcid_compose,
    sysv_shm::{PublishError, ShmSegments},
};

fn publish(
    registry: &mut ShmSegments<&'static str>,
    key: Option<i32>,
    pages: usize,
    requested: Option<i32>,
    payload: &'static str,
) -> IpcId {
    registry
        .try_publish(key, pages, || requested, |_| Ok::<_, ()>(payload))
        .unwrap()
}

#[test]
fn failed_creation_does_not_publish_an_id_or_charge() {
    let mut registry = ShmSegments::<()>::new();
    let failed = registry.try_publish(
        Some(7),
        5,
        || None,
        |id| {
            assert_eq!(id, IpcId::from_parts(0, 0));
            Err::<(), _>("object allocation failed")
        },
    );
    assert_eq!(failed, Err(PublishError::Build("object allocation failed")));
    assert_eq!(
        (registry.len(), registry.max_index(), registry.total_pages()),
        (0, -1, 0)
    );
    assert_eq!(registry.id_for_key(7), None);
    assert_eq!(
        registry.try_publish(Some(7), 3, || None, |_| Ok::<_, ()>(())),
        Ok(IpcId::from_parts(0, 0))
    );
}

#[test]
fn removal_by_old_sequence_is_a_noop_after_slot_reuse() {
    let mut registry = ShmSegments::new();
    let retired = publish(&mut registry, Some(3), 2, Some(ipcid_compose(5, 12)), "old");
    assert_eq!(registry.remove(retired.raw()), Ok(Some("old")));
    let successor = publish(&mut registry, Some(3), 5, Some(ipcid_compose(5, 13)), "new");
    assert_eq!(registry.get_by_index(5), Some(&"new"));
    assert_eq!(registry.get_by_id(retired.raw()), None);
    assert!(!registry.unlink(retired.raw()));
    assert_eq!(registry.remove(retired.raw()), Ok(None));
    assert_eq!(registry.id_for_key(3), Some(successor.raw()));
    assert_eq!(registry.total_pages(), 5);
}

#[test]
fn unlink_keeps_old_segment_charged_and_allows_key_reuse() {
    let mut registry = ShmSegments::new();
    let original = publish(
        &mut registry,
        Some(42),
        3,
        Some(ipcid_compose(10, 2)),
        "old",
    );
    assert!(registry.unlink(original.raw()));
    assert_eq!(registry.get_by_id(original.raw()), Some(&"old"));
    assert_eq!(registry.id_for_key(42), None);
    assert_eq!(registry.total_pages(), 3);

    let replacement = publish(&mut registry, Some(42), 4, None, "new");
    assert_eq!(registry.len(), 2);
    assert_eq!(registry.max_index(), 10);
    assert_eq!(registry.total_pages(), 7);
    assert_eq!(registry.remove(original.raw()), Ok(Some("old")));
    assert_eq!(registry.id_for_key(42), Some(replacement.raw()));
    assert_eq!(registry.max_index(), replacement.index());
    assert_eq!(registry.total_pages(), 4);
}

#[test]
fn page_overflow_and_duplicate_key_do_not_consume_requested_id() {
    let mut registry = ShmSegments::new();
    let initial = publish(&mut registry, Some(7), usize::MAX, None, "first");
    let mut consumed = false;
    let mut take_request = || {
        consumed = true;
        Some(ipcid_compose(3, 13))
    };
    assert_eq!(
        registry.try_publish(Some(7), 0, &mut take_request, |_| Ok::<_, ()>("second")),
        Err(PublishError::KeyExists)
    );
    assert_eq!(
        registry.try_publish(None, 1, &mut take_request, |_| Ok::<_, ()>("third")),
        Err(PublishError::NoSpace)
    );
    assert!(!consumed);
    assert_eq!(registry.len(), 1);
    assert_eq!(registry.id_for_key(7), Some(initial.raw()));
    assert_eq!(registry.total_pages(), usize::MAX);
}
