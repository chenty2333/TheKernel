use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use tk_linux_ipc::mqueue::{Message, Names, Queue, Sent};

fn message(priority: u32, sender: u8) -> Message<u8> {
    Message {
        priority,
        sender,
        data: vec![sender],
    }
}

#[test]
fn priority_then_fifo_including_sender_refill() {
    let mut queue = Queue::<_, u8, _>::try_new(3, 8, ()).unwrap();
    queue.send(message(1, 1), || None::<()>).unwrap();
    queue.register(10).unwrap();
    for (priority, sender) in [(3, 2), (3, 3)] {
        queue
            .send(message(priority, sender), || None::<()>)
            .unwrap();
    }
    let Err(staged) = queue.send(message(3, 4), || -> Option<()> { panic!() }) else {
        panic!("full queue accepted send")
    };
    let (first, wake) = queue.receive(|| Some(("sender", staged))).unwrap();
    assert_eq!(first.data, [2]);
    assert_eq!(wake, Some("sender"));
    assert!(queue.is_full());
    for expected in [3, 4, 1] {
        let (next, wake) = queue.receive(|| None::<((), _)>).unwrap();
        assert_eq!(next.data, [expected]);
        assert!(wake.is_none());
    }
    assert!(queue.receive(|| -> Option<((), _)> { panic!() }).is_none());
    assert_eq!(queue.notification(), Some(&10));
}

#[test]
fn direct_and_refill_skip_notification_only_empty_send_consumes_it() {
    let mut queue = Queue::try_new(1, 8, ()).unwrap();
    queue.register(11).unwrap();
    assert_eq!(queue.register(12), Err(12));
    assert_eq!(queue.detach_if(|id| *id == 12), None);
    let sent = queue.send(message(1, 1), || Some(8)).unwrap();
    let Sent::Direct(8, owned) = sent else {
        panic!()
    };
    assert_eq!(owned.data, [1]);
    assert!(queue.is_empty());
    assert_eq!(queue.notification(), Some(&11));
    let sent = queue.send(message(1, 2), || None::<()>).unwrap();
    assert!(matches!(
        sent,
        Sent::Queued {
            notify: Some((11, 2))
        }
    ));
    assert_eq!(queue.notification(), None);
    queue.register(13).unwrap();
    queue.receive(|| Some(((), message(2, 3)))).unwrap();
    assert_eq!(queue.detach_if(|id| *id == 13), Some(13));
}

struct Charge(Arc<AtomicUsize>);
impl Drop for Charge {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn publication_rollback_and_unlink_hold_charge_until_final_reference() {
    let refunds = Arc::new(AtomicUsize::new(0));
    let build = |max| Queue::<u8, (), _>::try_new(max, 8, Charge(refunds.clone())).map(Arc::new);
    let mut names = Names::new();
    assert!(
        names
            .open(&"q", |_| panic!(), |_| build(usize::MAX))
            .is_err()
    );
    assert_eq!(refunds.load(Ordering::Relaxed), 1);
    assert!(names.lookup(&"q").is_none());

    let (old, created) = names
        .open(
            &"q",
            |_| panic!(),
            |count| {
                assert_eq!(count, 0);
                build(1)
            },
        )
        .unwrap();
    assert!(created);
    let (open, created) = names.open(&"q", |_| Ok::<_, ()>(()), |_| panic!()).unwrap();
    assert!(!created);
    assert!(names.unlink(&"q", |_| Err(())).is_err());
    assert!(Arc::ptr_eq(&old, &names.lookup(&"q").unwrap()));
    drop(names.unlink(&"q", |_| Ok::<_, ()>(())).unwrap().unwrap());
    let (new, _) = names.open(&"q", |_| panic!(), |_| build(2)).unwrap();
    names.rollback(&"q", &old);
    drop(old);
    assert!(Arc::ptr_eq(&new, &names.lookup(&"q").unwrap()));
    assert_eq!(open.max_messages(), 1);
    assert_eq!(refunds.load(Ordering::Relaxed), 1);
    drop(open);
    assert_eq!(refunds.load(Ordering::Relaxed), 2);
    names.rollback(&"q", &new);
    assert!(names.lookup(&"q").is_none());
    drop(new);
    assert_eq!(refunds.load(Ordering::Relaxed), 3);
}
