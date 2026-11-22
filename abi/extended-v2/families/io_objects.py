"""Bounded ordinary I/O on private, correctly provisioned open descriptions."""

_BAD_FD = {0: "v2.closed"}

# Native x86-64 epoll_event is packed: four mask bytes followed by eight
# data bytes. Back even invalid-operation inputs with a full readable event.
_EPOLLEVENT = "(uint32_t[3]){1U, 0, 0}"  # EPOLLIN
_EXCLUSIVE_ONESHOT = "(uint32_t[3]){0x50000001U, 0, 0}"
_EMPTY_MASK = "&(unsigned long){0}"
_ZERO_TIME = "&(struct timespec){.tv_sec = 0, .tv_nsec = 0}"
_BAD_TIME = "&(struct timespec){.tv_sec = 0, .tv_nsec = 1000000000L}"

CALLS = {
    "read": {
        # The short-size fixture starts with count one; the empty fixture
        # starts with count zero. Both descriptions are nonblocking.
        "args": ["v2.fd", "v2.buf", "8"],
        "rules": {
            "missing_fd": _BAD_FD,
            "access_mode": {0: "v2.wo"},
            # epoll is opened RDWR but has no read interface.
            "data_capability": {0: "v2.epfd"},
            "directory_provider": {0: "v2.dfd"},
            "eventfd_size": {0: "v2.ready_eventfd", 2: "7"},
            "eventfd_empty": {0: "v2.eventfd"},
        },
        # Each behavior depends on the selected fd; none of these is an
        # independent second error when that descriptor is replaced.
    },
    "write": {
        # Every data source is readable and the request is at most 8 bytes.
        "args": ["v2.fd", "v2.buf", "8"],
        "rules": {
            "missing_fd": _BAD_FD,
            "access_mode": {0: "v2.ro"},
            "data_capability": {0: "v2.epfd"},
            "eventfd_size": {0: "v2.eventfd", 2: "7"},
            "eventfd_value": {0: "v2.eventfd", 1: "&(uint64_t){UINT64_MAX}"},
        },
    },
    "readahead": {
        "args": ["v2.fd", "0", "1"],
        "rules": {
            "missing_fd": _BAD_FD,
            "read_mode": {0: "v2.wo"},
            "generic_offset": {1: "-1L"},
        },
        "pairs": [("missing_fd", "generic_offset"), ("read_mode", "generic_offset")],
    },
    "epoll_ctl": {
        # A genuine empty epoll instance and a genuine, disarmed monotonic
        # timerfd. The neutral ADD is legitimate and never waits for events.
        # ADD=1 and MOD=3; the neutral timerfd is not initially registered.
        "args": ["v2.epfd", "1", "v2.timerfd", _EPOLLEVENT],
        "rules": {
            "bad_epfd": _BAD_FD,
            "bad_target": {2: "v2.closed"},
            "unpollable_target": {2: "v2.ro"},
            "self_or_non_epoll": {0: "v2.fd"},
            "exclusive_add": {3: _EXCLUSIVE_ONESHOT},
            "unknown_op": {1: "255"},
            "missing_interest": {1: "3"},
        },
        "pairs": [
            ("bad_epfd", "unpollable_target"),
            ("bad_target", "self_or_non_epoll"),
            ("unpollable_target", "self_or_non_epoll"),
            ("bad_epfd", "exclusive_add"),
            ("bad_target", "exclusive_add"),
            ("unpollable_target", "exclusive_add"),
            ("bad_epfd", "unknown_op"),
            ("bad_target", "unknown_op"),
            ("unpollable_target", "unknown_op"),
        ],
    },
    "epoll_wait": {
        "args": ["v2.epfd", "v2.buf", "1", "0"],
        "rules": {"bad_epfd": _BAD_FD, "maxevents": {2: "0"}, "not_eventpoll": {0: "v2.fd"}},
        "pairs": [("bad_epfd", "maxevents")],
    },
    "epoll_pwait": {
        "args": ["v2.epfd", "v2.buf", "1", "0", _EMPTY_MASK, "8"],
        "rules": {
            "bad_epfd": _BAD_FD, "maxevents": {2: "0"}, "not_eventpoll": {0: "v2.fd"},
            # The mask is mapped; only the native byte count is invalid.
            "sigset_size": {5: "0"},
        },
        "pairs": [("bad_epfd", "maxevents"), ("bad_epfd", "sigset_size")],
    },
    "epoll_pwait2": {
        "number": 441,
        "args": ["v2.epfd", "v2.buf", "1", _ZERO_TIME, _EMPTY_MASK, "8"],
        "rules": {
            "bad_epfd": _BAD_FD, "maxevents": {2: "0"}, "not_eventpoll": {0: "v2.fd"},
            "sigset_size": {5: "0"}, "timeout_value": {3: _BAD_TIME},
        },
        "pairs": [("bad_epfd", "maxevents"), ("bad_epfd", "sigset_size"),
                  ("bad_epfd", "timeout_value")],
    },
}
