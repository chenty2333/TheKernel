"""Ordinary admission conflicts on private, already provisioned descriptors."""

# Both pointers name full, accessible storage, including if the kernel
# reaches vector import instead of rejecting the oversized descriptor count.
_IOV = "&(struct iovec){.iov_base = v2.buf, .iov_len = 1}"
_BIG_IOV = "(struct iovec[1025]){{.iov_base = v2.buf, .iov_len = 1}}"
_BAD_COUNT = {1: _BIG_IOV, 2: "1025"}
_BAD_FD = {0: "v2.closed"}
_UNKNOWN_RWF = "0x40000000U"
_OFFSET = "&(long long){0}"  # x86-64 loff_t

CALLS = {}
for _name, _pipe in (("pread64", "v2.pipefd[0]"), ("pwrite64", "v2.pipefd[1]")):
    CALLS[_name] = {
        "args": ["v2.fd", "v2.buf", "1", "0"],
        "rules": {
            "missing_fd": _BAD_FD,
            "negative_offset": {3: "-1L"},
            "positioned_capability": {0: _pipe},
        },
        "pairs": [("negative_offset", "missing_fd"),
                  ("negative_offset", "positioned_capability")],
    }

for _name, _wrong_mode in (("readv", "v2.wo"), ("writev", "v2.ro")):
    CALLS[_name] = {
        "args": ["v2.fd", _IOV, "1"],
        "rules": {"missing_fd": _BAD_FD, "access_mode": {0: _wrong_mode}, "iov_count": _BAD_COUNT},
        "pairs": [("missing_fd", "iov_count"), ("access_mode", "iov_count")],
    }

for _name, _pipe in (("preadv", "v2.pipefd[0]"), ("pwritev", "v2.pipefd[1]"),
                     ("preadv2", "v2.pipefd[0]"), ("pwritev2", "v2.pipefd[1]")):
    _v2 = _name.endswith("2")
    _args = ["v2.fd", _IOV, "1", "0", "0"]
    _rules = {"missing_fd": _BAD_FD, "negative_offset": {3: "-2L"},
              "positioned_capability": {0: _pipe}, "iov_count": _BAD_COUNT}
    _pairs = [("negative_offset", "missing_fd"), ("negative_offset", "positioned_capability"),
              ("missing_fd", "iov_count"), ("positioned_capability", "iov_count")]
    if _v2:
        _args += ["0"]
        _rules["rwf_unknown"] = {5: _UNKNOWN_RWF}
        _pairs.extend([("rwf_unknown", "missing_fd"), ("rwf_unknown", "negative_offset"),
                       ("rwf_unknown", "iov_count"), ("rwf_unknown", "positioned_capability")])
        if _name == "pwritev2":
            _rules["access_mode"] = {0: "v2.ro"}
            _pairs.extend([("rwf_unknown", "access_mode"), ("iov_count", "access_mode")])
    CALLS[_name] = {"args": _args, "rules": _rules, "pairs": _pairs}

CALLS.update({
    "lseek": {
        "args": ["v2.fd", "0", "0"],  # SEEK_SET
        "rules": {"missing_fd": _BAD_FD, "whence": {2: "255"},
                  "nonseekable": {0: "v2.pipefd[0]"}, "generic_negative_offset": {1: "-1L"}},
        "pairs": [("missing_fd", "whence"), ("nonseekable", "whence"),
                  ("missing_fd", "generic_negative_offset"), ("nonseekable", "generic_negative_offset")],
    },
    "ftruncate": {
        "args": ["v2.fd", "0"],
        "rules": {"negative_length": {1: "-1L"}, "missing_fd": _BAD_FD},
        "pairs": [("negative_length", "missing_fd")],
    },
    "fcntl": {
        "args": ["v2.fd", "F_DUPFD", "0"],
        "rules": {"missing_fd": _BAD_FD, "unsupported_command": {1: "0x7fffffff"},
                  "dup_lower_bound": {2: "-1L"}},
        "pairs": [("missing_fd", "unsupported_command"), ("missing_fd", "dup_lower_bound")],
    },
    "flock": {
        # Include LOCK_NB even in the invalid operation.
        "args": ["v2.fd", "12"],  # LOCK_UN | LOCK_NB
        "rules": {"command": {1: "7"}, "descriptor": _BAD_FD},  # SH | EX | NB
        "pairs": [("command", "descriptor")],
    },
    "fadvise64": {
        "args": ["v2.fd", "0", "1", "0"],
        "rules": {"missing_fd": _BAD_FD, "generic_pipe": {0: "v2.pipefd[0]"},
                  "generic_geometry": {1: "-1L"}, "generic_advice": {3: "255"}},
        "pairs": [("missing_fd", "generic_geometry"), ("generic_pipe", "generic_geometry"),
                  ("missing_fd", "generic_advice"), ("generic_pipe", "generic_advice")],
    },
    "fallocate": {
        "args": ["v2.fd", "0", "0", "1"],
        "rules": {"descriptor": _BAD_FD, "range": {2: "-1L"},
                  "mode_mask": {1: "0x40000000U"}, "mode_combination": {1: "2U"},
                  "write_mode": {0: "v2.ro"}, "pipe": {0: "v2.pipefd[1]"}},
        "pairs": [("descriptor", "range"), ("descriptor", "mode_mask"), ("range", "mode_mask"),
                  ("range", "write_mode"), ("mode_mask", "write_mode"), ("mode_combination", "write_mode"),
                  ("range", "pipe"), ("mode_mask", "pipe"), ("mode_combination", "pipe")],
    },
    "dup3": {
        # A fixed target, if ever admitted, is another private test fd.
        "args": ["v2.fd", "v2.ro", "0"],
        "rules": {"source_fd": _BAD_FD, "target_limit": {1: "-1"}, "flags": {2: "O_NONBLOCK"}},
        "pairs": [("source_fd", "flags"), ("target_limit", "flags")],
    },
    "sync_file_range": {
        # No waits or writes are requested by the nominal flags.
        "args": ["v2.fd", "0", "0", "0"],
        "rules": {"descriptor": _BAD_FD, "flags": {3: "0x40000000U"}, "range": {1: "-1L"},
                  "file_type": {0: "v2.pipefd[0]"}},
        "pairs": [("descriptor", "flags"), ("descriptor", "range"),
                  ("file_type", "flags"), ("file_type", "range")],
    },
    "sendfile": {
        # No byte transfer even if a target fails to reject this combination.
        "args": ["v2.second_pipe[1]", "v2.ro", _OFFSET, "0"],
        "rules": {"input_positioned": {1: "v2.pipefd[0]"}, "output_fd": _BAD_FD,
                  "input_fd": {1: "v2.closed"}, "negative_position": {2: "&(long long){-1}"}},
        "pairs": [("input_positioned", "output_fd"), ("input_fd", "negative_position"),
                  ("output_fd", "negative_position")],
    },
})
for _name in ("getdents", "getdents64"):
    CALLS[_name] = {
        "args": ["v2.dfd", "v2.buf", "sizeof(v2.buf)"],
        "rules": {"descriptor": _BAD_FD, "iterator": {0: "v2.fd"}, "record_space": {2: "1"}},
        "pairs": [("iterator", "record_space"), ("descriptor", "record_space")],
    }
