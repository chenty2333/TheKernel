"""Ordinary read-only queries and admission on private socket objects."""

# No Linux PID can be this large. The zero-signal cases below only probe
# existence; none of their mutations can send a signal.
_ABSENT_PID = "2147483647"
_SELF_TID = "syscall(SYS_gettid)"
_NONCLOCK_FD = "((clockid_t)(((~(unsigned int)v2.fd) << 3) | 3U))"

# One packet, no ancillary data and no named destination. Even the excessive
# iov count has complete backing storage. An unexpected delivery can only
# reach the other endpoint of this input's own nonblocking AF_UNIX pair.
_IOV = "&(struct iovec){.iov_base = v2.buf, .iov_len = 1}"
_LARGE_IOV = "(struct iovec[1025]){{.iov_base = v2.buf, .iov_len = 1}}"
_MSG = "&(struct mmsghdr){.msg_hdr = {.msg_iov = " + _IOV + ", .msg_iovlen = 1}}"
_LARGE_MSG = "&(struct mmsghdr){.msg_hdr = {.msg_iov = " + _LARGE_IOV + ", .msg_iovlen = 1025}}"

CALLS = {
    "kill": {
        "args": ["getpid()", "0"],
        "rules": {
            "minimum_pid": {0: "(-2147483647 - 1)"},
            "positive_target": {0: _ABSENT_PID},
        },
    },
    "tkill": {
        "args": [_SELF_TID, "0"],
        "rules": {"positive_ids": {0: "0"}, "target": {0: _ABSENT_PID}},
    },
    "tgkill": {
        "args": ["getpid()", _SELF_TID, "0"],
        "rules": {"positive_ids": {0: "0"}, "target": {1: _ABSENT_PID}},
        "pairs": [("positive_ids", "target")],
    },
    "pidfd_send_signal": {
        # Native PIDFD_SELF_THREAD_GROUP admission; always signal zero and
        # no siginfo, including on the bad-scope and descriptor paths.
        "args": ["-10001", "0", "NULL", "0"],
        "rules": {
            "flag_mask": {3: "0x80000000U"},
            "multiple_scopes": {3: "3U"},  # THREAD | THREAD_GROUP
            "descriptor": {0: "v2.closed"},
            "descriptor_type": {0: "v2.fd"},
        },
        "pairs": [("flag_mask", "descriptor"), ("flag_mask", "descriptor_type"),
                  ("multiple_scopes", "descriptor"), ("multiple_scopes", "descriptor_type")],
    },
    "get_robust_list": {
        # The self query has two distinct native-width output destinations.
        "args": ["0", "v2.buf", "v2.buf + 16"],
        "rules": {"task": {0: _ABSENT_PID}},
    },
    "clock_adjtime": {
        # Zero-initialized native timex (modes=0): query only, never set the
        # system clock. On Linux all selected variants fail at admission.
        "args": ["CLOCK_REALTIME", "v2.buf"],
        "rules": {
            "clock": {0: _ABSENT_PID},  # Positive, out of the clock table.
            "adjust_support": {0: "CLOCK_MONOTONIC"},
            "dynamic_descriptor": {0: _NONCLOCK_FD},
        },
    },
    "getsockopt": {
        # The same admitted AF_UNIX dgram has SOL_SOCKET options but no
        # non-SOL_SOCKET getsockopt/iterator provider. No network connection.
        "args": ["v2.channel", "SOL_SOCKET", "SO_TYPE", "v2.buf", "&(int){sizeof(int)}"],
        "rules": {"missing_provider": {1: "0"}},
    },
    "shutdown": {
        "args": ["v2.channel", "SHUT_WR"],
        "rules": {"bad_fd": {0: "v2.closed"}, "not_socket": {0: "v2.fd"}},
    },
    "sendmmsg": {
        "args": ["v2.channel", _MSG, "1", "MSG_DONTWAIT"],
        "rules": {
            "compat_flag": {3: "(MSG_DONTWAIT | 0x80000000U)"},
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "iov_count": {1: _LARGE_MSG},
        },
        "pairs": [("compat_flag", "bad_fd"), ("compat_flag", "not_socket"),
                  ("compat_flag", "iov_count"), ("bad_fd", "iov_count"), ("not_socket", "iov_count")],
    },
}
