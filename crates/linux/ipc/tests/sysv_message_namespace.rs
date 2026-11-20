use std::sync::{Arc, Mutex};

use tk_linux_ipc::{
    IpcId, IpcPermission, ipcid_compose,
    sysv_msg::{
        MSGMNB, Message, MessageQueue, MessageQueues, MessageSelection, MessageType, PublishError,
        ReceiveError, SendError, message_queue_byte_limit,
    },
};

type Queues = MessageQueues<Arc<Mutex<MessageQueue>>>;

fn publish(queues: &mut Queues, key: Option<i32>) -> IpcId {
    queues
        .try_publish(key, |id| {
            Ok::<_, ()>(Arc::new(Mutex::new(MessageQueue::new(
                id,
                key.unwrap_or(0),
                IpcPermission {
                    uid: 10,
                    gid: 20,
                    cuid: 10,
                    cgid: 20,
                    mode: 0o600,
                },
                4,
                5,
            ))))
        })
        .unwrap()
}

#[test]
fn keyed_lookup_sequence_reuse_and_stat_index_have_one_owner() {
    let mut queues = Queues::new();
    queues.set_requested_id(ipcid_compose(5, 7)).unwrap();
    let old = publish(&mut queues, Some(17));
    assert_eq!(old, IpcId::from_parts(5, 7));
    assert_eq!(queues.requested_id(), -1);
    assert_eq!(queues.id_for_key(17), Some(old.raw()));
    assert!(queues.get_by_id(5).is_none());
    assert!(queues.get_by_id(ipcid_compose(5, 8)).is_none());
    assert!(queues.get_by_index(5).is_some());
    assert_eq!(queues.max_index(), 5);
    assert!(queues.remove(old.raw()).is_some());
    assert_eq!(queues.id_for_key(17), None);
    assert_eq!(queues.max_index(), -1);
    queues.set_requested_id(ipcid_compose(5, 8)).unwrap();
    let new = publish(&mut queues, Some(17));
    assert!(queues.remove(old.raw()).is_none());
    assert!(queues.get_by_id(old.raw()).is_none());
    assert!(queues.get_by_id(new.raw()).is_some());
    assert_eq!(queues.id_for_key(17), Some(new.raw()));
}

#[test]
fn removed_queue_keeps_waiter_handles_without_retargeting_their_id() {
    let mut queues = Queues::new();
    let id = publish(&mut queues, Some(3));
    let blocked_sender = queues.get_by_id(id.raw()).unwrap().clone();
    let blocked_receiver = blocked_sender.clone();
    {
        let mut queue = blocked_sender.lock().unwrap();
        queue
            .try_send(
                Message::new(MessageType::new(1).unwrap(), b"full".to_vec()),
                10,
                11,
            )
            .unwrap();
        assert!(!queue.send_ready(1));
        assert!(!queue.receive_ready(MessageSelection::Exact(2)));
        assert!(queue.mark_removed(12));
    }
    assert!(queues.remove(id.raw()).is_some());
    let replacement = publish(&mut queues, Some(3));
    assert_ne!(replacement, id);
    let mut sender = blocked_sender.lock().unwrap();
    assert!(sender.send_ready(1));
    assert!(matches!(
        sender.try_send(Message::new(MessageType::new(1).unwrap(), vec![1]), 10, 13),
        Err(SendError::Removed(_))
    ));
    drop(sender);
    let mut receiver = blocked_receiver.lock().unwrap();
    assert!(receiver.receive_ready(MessageSelection::Exact(2)));
    assert_eq!(
        receiver
            .try_receive(MessageSelection::First, 4, false, 10, 13)
            .unwrap_err(),
        ReceiveError::Removed
    );
    assert_eq!(
        queues
            .statistics(|queue| queue.lock().unwrap().snapshot())
            .messages,
        0
    );
}

#[test]
fn namespace_limits_and_failed_publication_do_not_leak_keys_or_ids() {
    let mut queues = Queues::new();
    queues.set_limit(0).unwrap();
    queues.set_requested_id(ipcid_compose(8, 6)).unwrap();
    assert!(matches!(
        queues.try_publish(None, |_| unreachable!()),
        Err(PublishError::<()>::NoSpace)
    ));
    assert_eq!(queues.requested_id(), ipcid_compose(8, 6));
    queues.set_limit(2).unwrap();
    assert!(queues.set_limit(usize::MAX).is_err());
    assert_eq!(queues.limit(), 2);
    assert!(queues.set_requested_id(-1).is_err());
    let failed = queues.try_publish(Some(7), |_| {
        Err::<Arc<Mutex<MessageQueue>>, _>("allocation")
    });
    assert!(matches!(failed, Err(PublishError::Build("allocation"))));
    assert_eq!(queues.requested_id(), -1);
    assert_eq!(queues.len(), 0);
    assert_eq!(queues.max_index(), -1);
    assert_eq!(queues.id_for_key(7), None);
    let id = publish(&mut queues, Some(7));
    assert_eq!(id, IpcId::from_parts(0, 0));
    queues.set_requested_id(29).unwrap();
    assert!(matches!(
        queues.try_publish(Some(7), |_| unreachable!()),
        Err(PublishError::<()>::KeyExists)
    ));
    assert_eq!(queues.requested_id(), 29);
    let private = publish(&mut queues, None);
    assert_eq!(private.raw(), 29);
    assert_eq!(queues.id_for_key(0), None);
    assert_eq!(
        queues
            .entries()
            .map(|(id, _)| id.index())
            .collect::<Vec<_>>(),
        vec![0, 29]
    );
}

#[test]
fn statistics_exclude_removed_payloads_but_keep_slots_until_unpublication() {
    let mut queues = Queues::new();
    let first = publish(&mut queues, Some(1));
    let second = publish(&mut queues, Some(2));
    for (id, bytes) in [(first, b"abc".as_slice()), (second, b"z".as_slice())] {
        queues
            .get_by_id(id.raw())
            .unwrap()
            .lock()
            .unwrap()
            .try_send(
                Message::new(MessageType::new(1).unwrap(), bytes.to_vec()),
                1,
                1,
            )
            .unwrap();
    }
    let snapshot = queues.statistics(|queue| queue.lock().unwrap().snapshot());
    assert_eq!(
        (snapshot.queues, snapshot.messages, snapshot.bytes),
        (2, 2, 4)
    );
    queues
        .get_by_id(first.raw())
        .unwrap()
        .lock()
        .unwrap()
        .mark_removed(2);
    let snapshot = queues.statistics(|queue| queue.lock().unwrap().snapshot());
    assert_eq!(
        (snapshot.queues, snapshot.messages, snapshot.bytes),
        (2, 1, 1)
    );
    queues.remove(first.raw()).unwrap();
    assert_eq!(queues.len(), 1);
    assert_eq!(queues.id_for_key(1), None);
}

#[test]
fn msgctl_byte_limit_keeps_native_signed_int_conversion() {
    assert_eq!(message_queue_byte_limit(MSGMNB as i32, false), Ok(MSGMNB));
    assert!(message_queue_byte_limit(MSGMNB as i32 + 1, false).is_err());
    assert!(message_queue_byte_limit(-1, false).is_err());
    assert_eq!(message_queue_byte_limit(-1, true), Ok(usize::MAX));
    assert_eq!(message_queue_byte_limit(0, false), Ok(0));
}
