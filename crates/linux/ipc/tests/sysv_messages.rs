use tk_linux_ipc::{
    IpcId, IpcPermission,
    sysv_msg::{Message, MessageQueue, MessageSelection, MessageType, ReceiveError, SendError},
};

fn message(mtype: i64, payload: &[u8]) -> Message {
    Message::new(MessageType::new(mtype).unwrap(), payload.to_vec())
}

fn queue(limit: usize) -> MessageQueue {
    MessageQueue::new(
        IpcId::from_parts(0, 0),
        1,
        IpcPermission {
            uid: 10,
            gid: 20,
            cuid: 10,
            cgid: 20,
            mode: 0o600,
        },
        limit,
        5,
    )
}

fn send(queue: &mut MessageQueue, mtype: i64, payload: &[u8]) {
    queue.try_send(message(mtype, payload), 7, 11).unwrap();
}

#[test]
fn only_positive_message_types_are_valid() {
    assert_eq!(MessageType::new(i64::MIN), None);
    assert_eq!(MessageType::new(0), None);
    assert_eq!(MessageType::new(i64::MAX).unwrap().get(), i64::MAX);
}

#[test]
fn byte_limit_preserves_full_send_for_retry() {
    let mut queue = queue(4);
    send(&mut queue, 3, b"abc");

    assert!(!queue.can_send(2));
    let pending = match queue.try_send(message(7, b"de"), 7, 11) {
        Err(SendError::Full(pending)) => pending,
        result => panic!("expected a full queue, got {result:?}"),
    };
    assert_eq!((queue.len(), queue.bytes()), (1, 3));

    assert!(
        queue
            .try_receive(MessageSelection::First, 3, false, 8, 12)
            .unwrap()
            .is_some()
    );
    assert!(queue.can_send(2));
    queue.try_send(pending, 7, 11).unwrap();
    let received = queue
        .try_receive(MessageSelection::First, 2, false, 8, 12)
        .unwrap()
        .unwrap();
    assert_eq!(received.message.mtype().get(), 7);
    assert_eq!(received.message.payload(), b"de");
}

#[test]
fn byte_limit_also_bounds_zero_length_message_count() {
    let mut queue = queue(2);
    send(&mut queue, 1, b"");
    send(&mut queue, 1, b"");
    assert_eq!((queue.len(), queue.bytes()), (2, 0));
    assert!(!queue.can_send(0));
    assert!(matches!(
        queue.try_send(message(1, b""), 7, 11),
        Err(SendError::Full(_))
    ));
}

#[test]
fn a_reduced_limit_keeps_already_queued_messages() {
    let mut queue = queue(4);
    send(&mut queue, 1, b"abc");
    queue.update_attributes(10, 20, 0o600, 2, 99).unwrap();
    assert_eq!(queue.limit(), 2);
    assert!(!queue.can_send(0));
    assert_eq!((queue.len(), queue.bytes()), (1, 3));

    let received = queue
        .try_receive(MessageSelection::First, 3, false, 8, 12)
        .unwrap()
        .unwrap();
    assert_eq!(received.message.payload(), b"abc");
    assert!(queue.can_send(2));
}

#[test]
fn type_selection_respects_bounds_and_fifo_ties() {
    let cases = [
        (0, false, 4, b'a'),
        (0, true, 4, b'a'),
        (2, false, 2, b'b'),
        (4, true, 2, b'b'),
        (-5, false, 2, b'b'),
        (-5, true, 2, b'b'),
        (i64::MIN, false, 2, b'b'),
    ];
    for (requested, except, expected_type, expected_payload) in cases {
        let mut queue = queue(8);
        for (mtype, payload) in [(4, b"a"), (2, b"b"), (2, b"c"), (7, b"d")] {
            send(&mut queue, mtype, payload);
        }

        for requested in [-1, 8] {
            let missing = MessageSelection::by_type(requested, false);
            assert!(!queue.has_match(missing));
            assert!(
                queue
                    .try_receive(missing, 1, false, 8, 12)
                    .unwrap()
                    .is_none()
            );
        }
        let selection = MessageSelection::by_type(requested, except);
        assert!(queue.has_match(selection));
        let received = queue
            .try_receive(selection, 1, false, 8, 12)
            .unwrap()
            .unwrap();
        assert!(received.removed);
        assert_eq!(received.message.mtype().get(), expected_type);
        assert_eq!(received.message.payload(), &[expected_payload]);
        assert_eq!((queue.len(), queue.bytes()), (3, 3));
    }
}

#[test]
fn destructive_truncation_releases_the_full_original_charge() {
    let mut queue = queue(8);
    send(&mut queue, 4, b"abc");
    send(&mut queue, 7, b"d");
    assert!(matches!(
        queue.try_receive(MessageSelection::First, 1, false, 8, 12),
        Err(ReceiveError::TooLarge)
    ));
    assert_eq!((queue.len(), queue.bytes()), (2, 4));

    let received = queue
        .try_receive(MessageSelection::First, 1, true, 8, 12)
        .unwrap()
        .unwrap();
    assert!(received.removed);
    assert_eq!(received.message.payload(), b"a");
    assert_eq!((queue.len(), queue.bytes()), (1, 1));
}

#[test]
fn ordinal_copy_is_non_destructive_and_never_truncates() {
    let mut queue = queue(8);
    send(&mut queue, 4, b"a");
    send(&mut queue, 1, b"bcd");
    let copy = MessageSelection::CopyAt {
        index: 1,
        max_len: 3,
    };

    assert!(matches!(
        queue.try_receive(copy, 2, false, 8, 12),
        Err(ReceiveError::TooLarge)
    ));
    assert!(matches!(
        queue.try_receive(copy, 2, true, 8, 12),
        Err(ReceiveError::CopyBufferTooSmall)
    ));
    assert!(matches!(
        queue.try_receive(
            MessageSelection::CopyAt {
                index: 1,
                max_len: 2
            },
            8,
            true,
            8,
            12
        ),
        Err(ReceiveError::CopyBufferTooSmall)
    ));
    let missing = MessageSelection::CopyAt {
        index: usize::MAX,
        max_len: 3,
    };
    assert!(!queue.has_match(missing));
    assert!(
        queue
            .try_receive(missing, 3, true, 8, 12)
            .unwrap()
            .is_none()
    );

    let received = queue.try_receive(copy, 3, true, 8, 12).unwrap().unwrap();
    assert!(!received.removed);
    assert_eq!(received.message.mtype().get(), 1);
    assert_eq!(received.message.payload(), b"bcd");
    assert_eq!((queue.len(), queue.bytes()), (2, 4));
    assert_eq!(
        queue
            .try_receive(MessageSelection::First, 3, false, 8, 12)
            .unwrap()
            .unwrap()
            .message
            .payload(),
        b"a"
    );
    let original = queue
        .try_receive(MessageSelection::First, 3, false, 8, 12)
        .unwrap()
        .unwrap();
    assert_eq!(original.message.payload(), b"bcd");
}

#[test]
fn removal_releases_wait_predicates_but_never_reopens_the_queue() {
    let mut queue = queue(1);
    send(&mut queue, 1, b"x");
    let absent = MessageSelection::Exact(2);
    assert!(!queue.send_ready(1));
    assert!(!queue.receive_ready(absent));
    assert!(queue.mark_removed(20));
    assert!(queue.send_ready(1));
    assert!(queue.receive_ready(absent));
    assert!(matches!(
        queue.try_send(message(1, b"y"), 9, 21),
        Err(SendError::Removed(_))
    ));
    assert!(matches!(
        queue.try_receive(MessageSelection::First, 1, false, 9, 21),
        Err(ReceiveError::Removed)
    ));
    assert!(queue.update_attributes(30, 40, 0o666, 100, 22).is_err());
    let snapshot = queue.snapshot();
    assert!(snapshot.removed);
    assert_eq!(
        (snapshot.bytes, snapshot.messages, snapshot.limit),
        (1, 1, 1)
    );
    assert_eq!(snapshot.change_time, 20);
    assert_eq!((snapshot.permission.uid, snapshot.permission.gid), (10, 20));
    assert!(!queue.mark_removed(30));
    assert_eq!(queue.snapshot().change_time, 20);
}

#[test]
fn copy_and_failed_receive_leave_all_metadata_unchanged() {
    let mut queue = queue(8);
    send(&mut queue, 3, b"abc");
    let before = queue.snapshot();
    assert_eq!((before.send_time, before.last_sender), (11, 7));
    assert!(matches!(
        queue.try_receive(MessageSelection::First, 1, false, 9, 15),
        Err(ReceiveError::TooLarge)
    ));
    assert_eq!(queue.snapshot(), before);
    let copy = queue
        .try_receive(
            MessageSelection::CopyAt {
                index: 0,
                max_len: 3,
            },
            3,
            false,
            9,
            15,
        )
        .unwrap()
        .unwrap();
    assert!(!copy.removed);
    assert_eq!(copy.message.payload(), b"abc");
    assert_eq!(queue.snapshot(), before);
    let taken = queue
        .try_receive(MessageSelection::First, 2, true, 9, 17)
        .unwrap()
        .unwrap();
    assert!(taken.removed);
    assert_eq!(taken.message.payload(), b"ab");
    let after = queue.snapshot();
    assert_eq!((after.receive_time, after.last_receiver), (17, 9));
    assert_eq!((after.bytes, after.messages), (0, 0));
    assert_eq!(
        (after.change_time, after.send_time, after.last_sender),
        (5, 11, 7)
    );
}

#[test]
fn attribute_update_preserves_identity_creators_and_queued_bytes() {
    let mut queue = queue(8);
    send(&mut queue, 1, b"abc");
    queue.update_attributes(30, 40, 0o640, 2, 21).unwrap();
    let status = queue.snapshot();
    assert_eq!((status.id, status.key), (IpcId::from_parts(0, 0), 1));
    assert_eq!(
        (
            status.permission.uid,
            status.permission.gid,
            status.permission.mode
        ),
        (30, 40, 0o640)
    );
    assert_eq!((status.permission.cuid, status.permission.cgid), (10, 20));
    assert_eq!(
        (
            status.bytes,
            status.messages,
            status.limit,
            status.change_time
        ),
        (3, 1, 2, 21)
    );
    assert!(!queue.can_send(0));
    assert!(matches!(
        queue.try_send(message(2, b""), 99, 99),
        Err(SendError::Full(_))
    ));
    assert_eq!(queue.snapshot(), status);
}
