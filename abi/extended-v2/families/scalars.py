"""Read-only task queries and admission-order cases on private sockets."""

# Above Linux's architectural PID limit, without opening or signaling a task.
_MISSING_PID = "2147483647"
# Linux's clock-ID encoding complements PID/FD then shifts by three; use
# unsigned arithmetic and a nonexistent PID that fits the encoded PID field.
_MISSING_CPU_CLOCK = "((clockid_t)(((~8388608U) << 3) | 2U))"
_NONCLOCK_FD = "((clockid_t)(((~(unsigned int)v2.fd) << 3) | 3U))"

# Only Linux's native 32-bit compat bit is invalid; keep the other flags valid.
_MSG_NONBLOCK = "MSG_DONTWAIT"
_MSG_COMPAT = "(MSG_DONTWAIT | 0x80000000U)"
_SOCK_BAD_FLAG = "0x20000000U"

# Keep even the oversized sockaddr request entirely in accessible storage.
# The nominal bind would autobind a private AF_UNIX name; the nominal connect
# only disconnects an unconnected private socket. No peer address is used.
_BIND_ADDRESS = "(struct sockaddr_storage[2]){{.ss_family = AF_UNIX}}"
_DISCONNECT_ADDRESS = "(struct sockaddr_storage[2]){{.ss_family = AF_UNSPEC}}"

# Linux UIO_MAXIOV is 1024. Back the invalid count with a complete readable
# array anyway: no test depends on copying from an invalid user pointer.
_ONE_IOV = "&(struct iovec){.iov_base = v2.buf, .iov_len = 1}"
_LARGE_IOV = "(struct iovec[1025]){{.iov_base = v2.buf, .iov_len = 1}}"
_MSG = "&(struct msghdr){.msg_iov = " + _ONE_IOV + ", .msg_iovlen = 1}"
_LARGE_MSG = (
    "&(struct msghdr){.msg_iov = " + _LARGE_IOV + ", .msg_iovlen = 1025}"
)
_MMSG = "&(struct mmsghdr){.msg_hdr = {.msg_iov = " + _ONE_IOV + ", .msg_iovlen = 1}}"
_LARGE_MMSG = (
    "&(struct mmsghdr){.msg_hdr = {.msg_iov = " + _LARGE_IOV + ", .msg_iovlen = 1025}}"
)

CALLS = {
    "getpriority": {
        "args": ["PRIO_PROCESS", "0"],
        "rules": {"selector": {0: "-1"}, "no_target": {1: _MISSING_PID}},
        "pairs": [("selector", "no_target")],
    },
    "ioprio_get": {
        # IOPRIO_WHO_PROCESS=1, who=0 selects this process.
        "args": ["1", "0"],
        "rules": {"selector": {0: "0"}, "process_target": {1: _MISSING_PID}},
        "pairs": [("selector", "process_target")],
    },
    "prlimit64": {
        # Omit the new limit; always query a snapshot, never set a limit.
        "args": ["0", "RLIMIT_NOFILE", "NULL", "v2.buf"],
        "rules": {"target": {0: _MISSING_PID}, "resource": {1: "255"}},
        "pairs": [("target", "resource")],
    },
    "sched_getaffinity": {
        "args": ["0", "sizeof(v2.buf)", "v2.buf"],
        "rules": {
            "capacity": {1: "0"},
            # Enough CPU bits, but not aligned to a native unsigned long.
            "size": {1: "sizeof(v2.buf) - 1"},
            "target": {0: _MISSING_PID},
        },
        "pairs": [("capacity", "target"), ("size", "target")],
    },
    "sched_getattr": {
        # 64 is >= SCHED_ATTR_SIZE_VER0 and <= PAGE_SIZE; any tail fits buf.
        "args": ["0", "v2.buf", "64", "0"],
        "rules": {
            "arguments": {2: "0"},
            "target": {0: _MISSING_PID},
            # A normal current task is not SCHED_DEADLINE. Use exactly the
            # permitted deadline flag, so this isn't also a flags_bits case.
            "flags_policy": {3: "1"},
        },
        "pairs": [("arguments", "target")],
    },
    "clock_gettime": {
        "args": ["CLOCK_MONOTONIC", "v2.buf"],
        "rules": {"cpu_target": {0: _MISSING_CPU_CLOCK}, "dynamic_descriptor": {0: _NONCLOCK_FD}},
    },
    "clock_getres": {
        "args": ["CLOCK_MONOTONIC", "v2.buf"],
        "rules": {"cpu_target": {0: _MISSING_CPU_CLOCK}, "dynamic_descriptor": {0: _NONCLOCK_FD}},
    },
    "socket": {
        "args": ["AF_UNIX", "SOCK_DGRAM | SOCK_NONBLOCK", "0"],
        "rules": {
            "unknown_type_flags": {1: f"(SOCK_DGRAM | SOCK_NONBLOCK | {_SOCK_BAD_FLAG})"},
            "family_range": {0: "-1"},
            "type_range": {1: "(0xf | SOCK_NONBLOCK)"},
        },
        "pairs": [("unknown_type_flags", "family_range"), ("family_range", "type_range")],
    },
    "socketpair": {
        "args": ["AF_UNIX", "SOCK_DGRAM | SOCK_NONBLOCK", "0", "v2.buf"],
        "rules": {
            "unknown_type_flags": {1: f"(SOCK_DGRAM | SOCK_NONBLOCK | {_SOCK_BAD_FLAG})"},
            "family_range": {0: "-1"},
            "type_range": {1: "(0xf | SOCK_NONBLOCK)"},
        },
        "pairs": [("unknown_type_flags", "family_range"), ("family_range", "type_range")],
    },
    "bind": {
        "args": ["v2.sock", _BIND_ADDRESS, "sizeof(sa_family_t)"],
        "rules": {
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "address_length": {2: "sizeof(struct sockaddr_storage) + 1"},
        },
        "pairs": [("bad_fd", "address_length"), ("not_socket", "address_length")],
    },
    "connect": {
        "args": ["v2.sock", _DISCONNECT_ADDRESS, "sizeof(sa_family_t)"],
        "rules": {
            "bad_fd": {0: "v2.closed"},
            "address_length": {2: "sizeof(struct sockaddr_storage) + 1"},
            "not_socket": {0: "v2.fd"},
        },
        "pairs": [("bad_fd", "address_length"), ("address_length", "not_socket")],
    },
    "getsockname": {
        "args": ["v2.channel", "v2.buf", "&(int){sizeof(struct sockaddr_storage)}"],
        "rules": {
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "output_negative_length": {2: "&(int){-1}"},
        },
        "pairs": [("bad_fd", "output_negative_length"), ("not_socket", "output_negative_length")],
    },
    "getpeername": {
        "args": ["v2.channel", "v2.buf", "&(int){sizeof(struct sockaddr_storage)}"],
        "rules": {
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "unix_without_peer": {0: "v2.sock"},
            "output_negative_length": {2: "&(int){-1}"},
        },
        "pairs": [("bad_fd", "output_negative_length"), ("not_socket", "output_negative_length"),
                  ("unix_without_peer", "output_negative_length")],
    },
    "getsockopt": {
        "args": ["v2.channel", "SOL_SOCKET", "SO_TYPE", "v2.buf", "&(int){sizeof(int)}"],
        "rules": {
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "sol_socket_negative_length": {4: "&(int){-1}"},
        },
        "pairs": [("bad_fd", "sol_socket_negative_length"), ("not_socket", "sol_socket_negative_length")],
    },
    "setsockopt": {
        "args": ["v2.channel", "SOL_SOCKET", "SO_RCVBUF", "&(int){8192}", "sizeof(int)"],
        "rules": {
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "negative_optlen": {4: "-1"},
            # Non-SOL_SOCKET dispatch on AF_UNIX DGRAM has no provider.
            "missing_provider": {1: "0"},
        },
        "pairs": [("bad_fd", "negative_optlen"), ("not_socket", "negative_optlen"),
                  ("negative_optlen", "missing_provider")],
    },
    "sendto": {
        # NULL destination selects only the peer in the private socketpair.
        "args": ["v2.channel", "v2.buf", "1", _MSG_NONBLOCK, "NULL", "0"],
        "rules": {"bad_fd": {0: "v2.closed"}, "not_socket": {0: "v2.fd"}},
    },
    "recvfrom": {
        "args": ["v2.channel", "v2.buf", "1", _MSG_NONBLOCK, "NULL", "NULL"],
        "datagram": "seeded",
        "rules": {"bad_fd": {0: "v2.closed"}, "not_socket": {0: "v2.fd"}},
    },
    "sendmsg": {
        # If a target unexpectedly accepts a fault, the only destination is
        # the other endpoint of this fixture's own AF_UNIX datagram pair.
        "args": ["v2.channel", _MSG, _MSG_NONBLOCK],
        "rules": {
            "compat_flag": {2: _MSG_COMPAT},
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "iov_count": {1: _LARGE_MSG},
        },
        "pairs": [("compat_flag", "bad_fd"), ("compat_flag", "not_socket"),
                  ("compat_flag", "iov_count"), ("bad_fd", "iov_count"), ("not_socket", "iov_count")],
    },
    "recvmsg": {
        "args": ["v2.channel", _MSG, _MSG_NONBLOCK],
        "datagram": "seeded",
        "rules": {
            "compat_flag": {2: _MSG_COMPAT},
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "iov_count": {1: _LARGE_MSG},
        },
        "pairs": [("compat_flag", "bad_fd"), ("compat_flag", "not_socket"),
                  ("compat_flag", "iov_count"), ("bad_fd", "iov_count"), ("not_socket", "iov_count")],
    },
    "recvmmsg": {
        "args": ["v2.channel", _MMSG, "1", _MSG_NONBLOCK, "&(struct timespec){.tv_sec = 1}"],
        "datagram": "seeded",
        "rules": {
            "compat_flag": {3: _MSG_COMPAT},
            "timeout_value": {4: "&(struct timespec){.tv_sec = 1, .tv_nsec = 1000000000L}"},
            "bad_fd": {0: "v2.closed"},
            "not_socket": {0: "v2.fd"},
            "iov_count": {1: _LARGE_MMSG},
        },
        "pairs": [("compat_flag", "bad_fd"), ("compat_flag", "not_socket"),
                  ("compat_flag", "iov_count"), ("timeout_value", "bad_fd"),
                  ("timeout_value", "not_socket"), ("timeout_value", "iov_count"),
                  ("bad_fd", "iov_count"), ("not_socket", "iov_count")],
    },
}
