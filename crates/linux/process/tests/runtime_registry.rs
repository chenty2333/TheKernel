use std::sync::{Arc, Weak};

use tk_linux_process::{RuntimeRegistry, RuntimeRegistryError};

#[test]
fn registry_admission_is_key_specific_and_bounded_before_publication() {
    let mut registry = RuntimeRegistry::<Weak<u32>>::new(2);
    let first = Arc::new(11);
    let second = Arc::new(22);
    assert_eq!(registry.try_reserve(0), Err(RuntimeRegistryError::ZeroKey));
    registry.try_reserve(1).unwrap();
    assert!(registry.get(&1).is_none());
    assert_eq!(registry.try_reserve(1), Err(RuntimeRegistryError::Reserved));
    registry.try_reserve(2).unwrap();
    assert_eq!(
        registry.try_reserve(3),
        Err(RuntimeRegistryError::AtCapacity)
    );

    assert!(matches!(
        registry.insert_reserved(3, &second),
        Err(RuntimeRegistryError::NotReserved)
    ));
    assert!(registry.insert_reserved(1, &first).unwrap().is_none());
    assert_eq!(registry.get(&1).as_deref(), Some(&11));
    assert_eq!(
        registry.try_reserve(3),
        Err(RuntimeRegistryError::AtCapacity)
    );
    assert!(!registry.release_reservation(1));
    assert!(registry.release_reservation(2));
    registry.try_reserve(3).unwrap();
    assert!(registry.insert_reserved(3, &second).unwrap().is_none());
    assert_eq!(registry.get(&3).as_deref(), Some(&22));
}

#[test]
fn registry_exact_owner_checks_prevent_a_stale_runtime_from_retiring_reuse() {
    let mut registry = RuntimeRegistry::<Weak<u32>>::new(1);
    let original = Arc::new(55);
    let reused = Arc::new(55);
    registry.try_reserve(3).unwrap();
    registry.insert_reserved(3, &original).unwrap();
    assert!(!registry.try_reserve_or_match(3, &original).unwrap());
    assert_eq!(
        registry.try_reserve_or_match(3, &reused),
        Err(RuntimeRegistryError::AlreadyPublished)
    );
    assert!(registry.remove_matching(&3, &original).is_some());
    assert!(registry.try_reserve_or_match(3, &reused).unwrap());
    registry.insert_reserved(3, &reused).unwrap();
    assert!(registry.remove_matching(&3, &original).is_none());
    assert!(Arc::ptr_eq(&registry.get(&3).unwrap(), &reused));
}

#[test]
fn registry_stale_slot_does_not_consume_live_admission_or_snapshot() {
    let mut registry = RuntimeRegistry::<Weak<u32>>::new(1);
    let old = Arc::new(9);
    registry.try_reserve(1).unwrap();
    registry.insert_reserved(1, &old).unwrap();
    drop(old);
    let new = Arc::new(17);
    registry.try_reserve(2).unwrap();
    registry.insert_reserved(2, &new).unwrap();

    let mut snapshot = Vec::new();
    assert!(!registry.append_live_to(&mut snapshot));
    assert!(snapshot.is_empty());
    snapshot.reserve_exact(1);
    assert!(registry.append_live_to(&mut snapshot));
    assert_eq!(snapshot.len(), 1);
    assert!(Arc::ptr_eq(&snapshot[0], &new));

    for _ in 2..1_000 {
        registry.remove(&2);
        registry.try_reserve(2).unwrap();
        registry.insert_reserved(2, &new).unwrap();
    }
    let expired = registry.take_one_stale_if_due().unwrap();
    assert!(expired.upgrade().is_none());
    assert!(registry.take_one_stale_if_due().is_none());
    assert!(registry.get(&2).is_some());
}
