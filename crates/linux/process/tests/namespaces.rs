use std::sync::{Arc, Weak};

use tk_linux_process::{
    NamespaceBinding, NamespaceId, NamespaceIdAllocator, NamespaceIndex, NamespaceIndexError,
    NamespaceKind, NamespaceRecord, NamespaceSeekError, NamespaceSelection, NamespaceTypes,
};

fn id(raw: u64) -> NamespaceId {
    NamespaceId::from_raw(raw).unwrap()
}

fn record(raw: u64, kind: NamespaceKind, owner: Option<u64>) -> NamespaceRecord {
    NamespaceRecord {
        id: id(raw),
        kind,
        owner: owner.map(id),
    }
}

type Index = NamespaceIndex<Weak<bool>>;

fn bind(index: &mut Index, record: NamespaceRecord, active: bool) -> Arc<bool> {
    let payload = Arc::new(active);
    index.try_insert(record, Arc::downgrade(&payload)).unwrap();
    payload
}

fn active_pin(binding: &Weak<bool>) -> Option<Arc<bool>> {
    binding.upgrade().filter(|active| **active)
}

fn selection(owner: Option<u64>, bits: u32) -> NamespaceSelection {
    NamespaceSelection::new(owner.map(id), NamespaceTypes::from_bits(bits).unwrap())
}

#[test]
fn namespace_ids_reserved_and_monotonic_across_kinds() {
    use NamespaceKind::*;

    assert_eq!(
        [Ipc, Uts, User, Pid, Cgroup, Time, Net, Mount].map(|kind| kind.initial_id().get()),
        [1, 2, 3, 4, 5, 6, 7, 8]
    );
    let first = NamespaceIdAllocator::new();
    assert_eq!(first.try_allocate().unwrap().get(), 10);
    assert_eq!(first.try_allocate().unwrap().get(), 11);
    assert_eq!(
        NamespaceIdAllocator::new().try_allocate().unwrap().get(),
        10
    );
    assert_eq!(NamespaceId::from_raw(0), None);
    assert!(NamespaceTypes::from_bits(1).is_none());
}

#[test]
fn namespace_index_reclaims_dead_binding_without_replacing_live_id() {
    let mut index = Index::new(2);
    let mount = bind(&mut index, record(10, NamespaceKind::Mount, Some(3)), true);
    let ipc = bind(&mut index, record(11, NamespaceKind::Ipc, Some(3)), false);
    assert_eq!(
        index.try_insert(
            record(10, NamespaceKind::Pid, Some(3)),
            Arc::downgrade(&mount)
        ),
        Err(NamespaceIndexError::DuplicateId)
    );
    assert_eq!(
        index.try_insert(
            record(12, NamespaceKind::Pid, Some(3)),
            Arc::downgrade(&mount)
        ),
        Err(NamespaceIndexError::Full)
    );
    drop(ipc);
    assert!(index.lookup(id(11)).is_none());
    let _pid = bind(&mut index, record(12, NamespaceKind::Pid, Some(3)), true);
    let found = index.lookup(id(10)).unwrap();
    assert_eq!(found.record.kind, NamespaceKind::Mount);
    assert!(Arc::ptr_eq(
        &NamespaceBinding::upgrade(found.binding).unwrap(),
        &mount
    ));
    assert!(index.remove(id(10)));
    assert!(index.lookup(id(10)).is_none());
}

#[test]
fn namespace_scan_matches_owner_type_and_numeric_cursor_in_id_order() {
    let mut index = Index::new(8);
    let _net = bind(&mut index, record(22, NamespaceKind::Net, Some(3)), true);
    let _mount = bind(&mut index, record(17, NamespaceKind::Mount, Some(3)), true);
    let _owning_user = bind(&mut index, record(3, NamespaceKind::User, None), true);
    let _child_user = bind(&mut index, record(13, NamespaceKind::User, Some(3)), true);
    let _other_mount = bind(&mut index, record(19, NamespaceKind::Mount, Some(13)), true);
    let _other_ut = bind(&mut index, record(21, NamespaceKind::Uts, Some(3)), true);

    let query = selection(Some(3), (1 << 17) | (1 << 30));
    let (mut scan, pin) = index.prepare_scan(query, 15, active_pin).unwrap();
    assert_eq!(*pin.unwrap(), true);
    assert_eq!(scan.next(&index).unwrap().record.id, id(17));
    assert_eq!(scan.next(&index).unwrap().record.id, id(22));
    assert!(scan.next(&index).is_none());

    let (mut scan, _) = index
        .prepare_scan(selection(Some(3), 0), 0, active_pin)
        .unwrap();
    assert_eq!(scan.next(&index).unwrap().record.id, id(13));
}

#[test]
fn namespace_scan_seeks_before_type_mask_filter_and_does_not_skip_inactive_start() {
    let mut index = Index::new(8);
    let _root = bind(&mut index, record(10, NamespaceKind::User, None), true);
    let _inactive = bind(&mut index, record(16, NamespaceKind::Net, Some(10)), false);
    let _active = bind(&mut index, record(18, NamespaceKind::Mount, Some(10)), true);

    // Only the unowned singleton-mask query seeks directly in the per-type tree.
    let mount = selection(None, 1 << 17);
    let (mut scan, _) = index.prepare_scan(mount, 12, active_pin).unwrap();
    assert_eq!(scan.next(&index).unwrap().record.id, id(18));
    assert!(matches!(
        index.prepare_scan(selection(None, (1 << 17) | (1 << 26)), 12, active_pin),
        Err(NamespaceSeekError)
    ));
    assert!(matches!(
        index.prepare_scan(selection(Some(10), 1 << 17), 12, active_pin),
        Err(NamespaceSeekError)
    ));

    let (mut scan, pin) = index
        .prepare_scan(mount, 0, |_| -> Option<()> { panic!("zero is not a seek") })
        .unwrap();
    assert!(pin.is_none());
    assert_eq!(scan.next(&index).unwrap().record.id, id(18));
    assert!(matches!(
        index.prepare_scan(mount, 18, active_pin),
        Err(NamespaceSeekError)
    ));
    let (mut scan, pin) = index.prepare_scan(mount, u64::MAX, active_pin).unwrap();
    assert!(pin.is_some());
    assert_eq!(scan.next(&index).unwrap().record.id, id(18));
}

#[test]
fn namespace_scan_resumes_at_the_pinned_start_despite_late_publication() {
    let mut index = Index::new(4);
    let _original = bind(&mut index, record(18, NamespaceKind::Mount, Some(3)), true);
    let (mut scan, _) = index
        .prepare_scan(selection(None, 1 << 17), 10, active_pin)
        .unwrap();
    let _earlier = bind(&mut index, record(16, NamespaceKind::Mount, Some(3)), true);

    assert_eq!(scan.next(&index).unwrap().record.id, id(18));
    assert!(scan.next(&index).is_none());
}
