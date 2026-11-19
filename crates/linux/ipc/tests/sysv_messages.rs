use tk_linux_ipc::sysv_msg::{
    Message, MessageQueue, MessageSelection, MessageType, ReceiveError, SendError,
};

fn message(mtype: i64, payload: &[u8]) -> Message {
    Message::new(MessageType::new(mtype).unwrap(), payload.to_vec())
}

fn send(queue: &mut MessageQueue, mtype: i64, payload: &[u8]) {
    queue.try_send(message(mtype, payload)).unwrap();
}

#[test]
fn only_positive_message_types_are_valid() {
    assert_eq!(MessageType::new(i64::MIN), None);
    assert_eq!(MessageType::new(0), None);
    assert_eq!(MessageType::new(i64::MAX).unwrap().get(), i64::MAX);
}

#[test]
fn byte_limit_preserves_full_send_for_retry() {
    let mut queue = MessageQueue::new(4);
    send(&mut queue, 3, b"abc");

    assert!(!queue.can_send(2));
    let pending = match queue.try_send(message(7, b"de")) {
        Err(SendError::Full(pending)) => pending,
        result => panic!("expected a full queue, got {result:?}"),
    };
    assert_eq!((queue.len(), queue.bytes()), (1, 3));

    assert!(
        queue
            .try_receive(MessageSelection::First, 3, false)
            .unwrap()
            .is_some()
    );
    assert!(queue.can_send(2));
    queue.try_send(pending).unwrap();
    let received = queue
        .try_receive(MessageSelection::First, 2, false)
        .unwrap()
        .unwrap();
    assert_eq!(received.message.mtype().get(), 7);
    assert_eq!(received.message.payload(), b"de");
}

#[test]
fn byte_limit_also_bounds_zero_length_message_count() {
    let mut queue = MessageQueue::new(2);
    send(&mut queue, 1, b"");
    send(&mut queue, 1, b"");
    assert_eq!((queue.len(), queue.bytes()), (2, 0));
    assert!(!queue.can_send(0));
    assert!(matches!(
        queue.try_send(message(1, b"")),
        Err(SendError::Full(_))
    ));
}

#[test]
fn a_reduced_limit_keeps_already_queued_messages() {
    let mut queue = MessageQueue::new(4);
    send(&mut queue, 1, b"abc");
    queue.set_limit(2);
    assert_eq!(queue.limit(), 2);
    assert!(!queue.can_send(0));
    assert_eq!((queue.len(), queue.bytes()), (1, 3));

    let received = queue
        .try_receive(MessageSelection::First, 3, false)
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
        let mut queue = MessageQueue::new(8);
        for (mtype, payload) in [(4, b"a"), (2, b"b"), (2, b"c"), (7, b"d")] {
            send(&mut queue, mtype, payload);
        }

        for requested in [-1, 8] {
            let missing = MessageSelection::by_type(requested, false);
            assert!(!queue.has_match(missing));
            assert!(queue.try_receive(missing, 1, false).unwrap().is_none());
        }
        let selection = MessageSelection::by_type(requested, except);
        assert!(queue.has_match(selection));
        let received = queue.try_receive(selection, 1, false).unwrap().unwrap();
        assert!(received.removed);
        assert_eq!(received.message.mtype().get(), expected_type);
        assert_eq!(received.message.payload(), &[expected_payload]);
        assert_eq!((queue.len(), queue.bytes()), (3, 3));
    }
}

#[test]
fn destructive_truncation_releases_the_full_original_charge() {
    let mut queue = MessageQueue::new(8);
    send(&mut queue, 4, b"abc");
    send(&mut queue, 7, b"d");
    assert!(matches!(
        queue.try_receive(MessageSelection::First, 1, false),
        Err(ReceiveError::TooLarge)
    ));
    assert_eq!((queue.len(), queue.bytes()), (2, 4));

    let received = queue
        .try_receive(MessageSelection::First, 1, true)
        .unwrap()
        .unwrap();
    assert!(received.removed);
    assert_eq!(received.message.payload(), b"a");
    assert_eq!((queue.len(), queue.bytes()), (1, 1));
}

#[test]
fn ordinal_copy_is_non_destructive_and_never_truncates() {
    let mut queue = MessageQueue::new(8);
    send(&mut queue, 4, b"a");
    send(&mut queue, 1, b"bcd");
    let copy = MessageSelection::CopyAt {
        index: 1,
        max_len: 3,
    };

    assert!(matches!(
        queue.try_receive(copy, 2, false),
        Err(ReceiveError::TooLarge)
    ));
    assert!(matches!(
        queue.try_receive(copy, 2, true),
        Err(ReceiveError::CopyBufferTooSmall)
    ));
    assert!(matches!(
        queue.try_receive(
            MessageSelection::CopyAt {
                index: 1,
                max_len: 2
            },
            8,
            true
        ),
        Err(ReceiveError::CopyBufferTooSmall)
    ));
    let missing = MessageSelection::CopyAt {
        index: usize::MAX,
        max_len: 3,
    };
    assert!(!queue.has_match(missing));
    assert!(queue.try_receive(missing, 3, true).unwrap().is_none());

    let received = queue.try_receive(copy, 3, true).unwrap().unwrap();
    assert!(!received.removed);
    assert_eq!(received.message.mtype().get(), 1);
    assert_eq!(received.message.payload(), b"bcd");
    assert_eq!((queue.len(), queue.bytes()), (2, 4));
    assert_eq!(
        queue
            .try_receive(MessageSelection::First, 3, false)
            .unwrap()
            .unwrap()
            .message
            .payload(),
        b"a"
    );
    let original = queue
        .try_receive(MessageSelection::First, 3, false)
        .unwrap()
        .unwrap();
    assert_eq!(original.message.payload(), b"bcd");
}
