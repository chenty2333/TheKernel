"""Admission-order cases for an isolated, nonblocking POSIX message queue."""

# The ordinary cases do not depend on realtime: the neutral deadline is NULL.
# The malformed value is a complete readable native timespec.
_BAD_TIMEOUT = "&(struct timespec){.tv_nsec = 1000000000L}"
_QUEUE_ATTRS = "&(struct mq_attr){.mq_maxmsg = 4, .mq_msgsize = 8}"
_NONBLOCK_ATTRS = "&(struct mq_attr){.mq_flags = O_NONBLOCK}"

CALLS = {
    "mq_open": {
        # Raw entry receives a slashless, existing private name. An unexpected
        # create would still be private, with modest maxima and mode 0600.
        "args": ["v2.mqname", "(O_RDWR | O_NONBLOCK)", "0600", _QUEUE_ATTRS],
        "rules": {
            "empty_name": {0: '""'},
            "name_too_long": {0: "v2.longpath"},
            "exclusive": {1: "(O_RDWR | O_NONBLOCK | O_CREAT | O_EXCL)"},
            "access_mode": {1: "(O_ACCMODE | O_NONBLOCK)"},
        },
        # A malformed name does not identify the existing queue; the two
        # existing-name conditions cannot be expressed as separate flag
        # assignments in a pair without changing their single conditions.
    },
    "mq_unlink": {
        "args": ["v2.mqname"],
        "rules": {"empty_name": {0: '""'}, "name_too_long": {0: "v2.longpath"}},
    },
    "mq_timedsend": {
        "args": ["v2.mq", "v2.buf", "2", "0", "NULL"],
        "rules": {
            "timeout_value": {4: _BAD_TIMEOUT},
            "priority": {3: "32768U"},  # MQ_PRIO_MAX, exclusive.
            "descriptor": {0: "v2.closed"},
            "access_mode": {0: "v2.mqro"},
            "message_size": {2: "9"},  # Backed by buf, larger than mq_msgsize.
        },
        # Clearing the invalid timeout/priority leaves EBADF or EMSGSIZE;
        # fixing the wrong access mode leaves the same queue's size check.
        # A closed fd selects no queue and is not paired with the size check.
        "pairs": [("timeout_value", "descriptor"), ("timeout_value", "access_mode"),
                  ("timeout_value", "message_size"), ("priority", "descriptor"),
                  ("priority", "access_mode"), ("priority", "message_size"),
                  ("access_mode", "message_size")],
    },
    "mq_timedreceive": {
        "args": ["v2.mq", "v2.buf", "8", "NULL", "NULL"],
        "mq": "seeded",
        "rules": {
            "timeout_value": {4: _BAD_TIMEOUT},
            "descriptor": {0: "v2.closed"},
            "access_mode": {0: "v2.mqwo"},
            # Room for the actual 2-byte message is not enough: the capacity
            # argument has to cover the configured queue message size (8).
            "message_size": {2: "7"},
        },
        # Removing the timeout fault exposes the descriptor/mode/size fault.
        # Switching mqwo to mq still leaves the undersized requested capacity.
        "pairs": [("timeout_value", "descriptor"), ("timeout_value", "access_mode"),
                  ("timeout_value", "message_size"), ("access_mode", "message_size")],
    },
    "mq_getsetattr": {
        # The neutral setter preserves O_NONBLOCK and uses a separate writable
        # output area. No case tries to change the queue's capacity or mode.
        "args": ["v2.mq", _NONBLOCK_ATTRS, "v2.buf"],
        "rules": {
            "flags": {1: "&(struct mq_attr){.mq_flags = O_NONBLOCK | O_CLOEXEC}"},
            "descriptor": {0: "v2.closed"},
        },
        # With valid flags the invalid descriptor is reported as EBADF.
        "pairs": [("flags", "descriptor")],
    },
}
