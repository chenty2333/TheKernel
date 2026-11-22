"""Structured Linux errno report order and bounded, fixed ABI fixtures.

Rows are in *report* order. source locates the check; report_at can locate a
later consumer of its stored result. A named, contiguous unordered group does
not specify a priority among its members. Only checks with a known fixture
participate in executable comparisons. In particular, partial models are not
general specifications for the syscall.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass, field, replace
import json
import re
from itertools import combinations
from pathlib import Path

from linux_errno_numbers import LINUX_ERRNO
from linux_errno_spec import ERRNO_SPEC, load_contracts

FIXTURE_HEADER = Path(__file__).with_name("errno_fixture.h")
CONTROLS_SOURCE = Path(__file__).with_name("errno_controls.c")
IDENT = re.compile(r"[a-z][a-z0-9_]*")
LOCATION = re.compile(r"([a-zA-Z0-9_/-]+\.[ch]):([1-9][0-9]*)(?:-([1-9][0-9]*))?")
MEMFD_NAME_FLAGS_ZERO = "memfd-name-flags-zero"

# These values are trusted, fixed C expressions, never TOML-supplied code.
# A fixture supplies input only; expected errno comes from the model.
@dataclass(frozen=True)
class Fixture:
    arg: str
    value: str = ""
    mask_test: str | None = None
    setup: str | None = None
    conflicts: tuple[str, ...] = ()


FAULT = "(void *)1"  # unmapped low address in the ordinary Linux user process
BAD_NAME = "(const char *)1"
BAD_ID = "0x7fffffff"  # above Linux PID_MAX_LIMIT, and not a clock/resource ID
FIXTURES = {
    "create_directory": Fixture("flags", mask_test="all_set"),
    "full_table": Fixture("files", setup="full_table"),
    "full_timer_table": Fixture("resources", setup="full_table"),
    "unreadable_name": Fixture("filename", BAD_NAME),
    "empty_name": Fixture("filename", '""'),
    "invalid_mode": Fixture("mode", mask_test="outside"),
    "invalid_at_flags": Fixture("flags", mask_test="outside"),
    "invalid_fd_flags": Fixture("flags", mask_test="outside"),
    "invalid_stat_flag": Fixture("flag", mask_test="outside"),
    "statx_reserved_mask": Fixture("mask", mask_test="all_set"),
    "statx_bad_sync": Fixture("flags", mask_test="all_set"),
    "wrong_signal_size": Fixture("sizemask", "9"),
    "unreadable_mask": Fixture("user_mask", FAULT),
    "oversize_output_mask": Fixture("sigsetsize", "9"),
    "unwritable_mask": Fixture("uset", FAULT),
    "invalid_who": Fixture("who", "9"),
    "unwritable_usage": Fixture("ru", FAULT),
    "invalid_clock": Fixture("which_clock", BAD_ID),
    "unwritable_resolution": Fixture("tp", FAULT),
    "unsleepable_clock": Fixture("which_clock", "4"),  # CLOCK_MONOTONIC_RAW
    "unreadable_sleep": Fixture("rqtp", FAULT),
    "invalid_sleep": Fixture("rqtp", "invalid_nsec"),
    "unwritable_timeval": Fixture("tv", FAULT),
    "unwritable_timezone": Fixture("tz", FAULT),
    "invalid_itimer": Fixture("which", "3"),
    "unwritable_itimer": Fixture("value", FAULT),
    "unreadable_itimer": Fixture("value", FAULT),
    "invalid_itimer_value": Fixture("value", "negative_time"),
    "unwritable_old_itimer": Fixture("ovalue", FAULT),
    "missing_timer": Fixture("timer_id", "-1"),
    "unwritable_timer_setting": Fixture("setting", FAULT),
    "invalid_timer_clock": Fixture("clockid", BAD_ID),
    "unreadable_new_timer": Fixture("utmr", FAULT),
    "invalid_timer_interval": Fixture("utmr", "negative_time"),
    "invalid_timer_expiration": Fixture("utmr", "negative_expiration"),
    "missing_timer_fd": Fixture("ufd", "-1"),
    "non_timer_fd": Fixture("ufd", "control_fd"),
    "unwritable_timer": Fixture("otmr", FAULT),
    "wrong_sigset_size": Fixture("sigsetsize", "9"),
    "unreadable_action": Fixture("act", FAULT),
    "invalid_signal": Fixture("sig", "0"),
    "unwritable_action": Fixture("oact", FAULT),
    "unreadable_new_sigset": Fixture("nset", FAULT),
    "invalid_sigmask_operation": Fixture("how", "3"),
    "unwritable_old_sigset": Fixture("oset", FAULT),
    "unreadable_wait_sigset": Fixture("uthese", FAULT),
    "unreadable_wait_timeout": Fixture("uts", FAULT),
    "invalid_wait_timeout": Fixture("uts", "invalid_nsec"),
    "unreadable_altstack": Fixture("uss", FAULT),
    "invalid_altstack_flags": Fixture("uss", "&invalid_altstack"),
    "tiny_altstack": Fixture("uss", "&small_altstack"),
    "unwritable_altstack": Fixture("uoss", FAULT),
    "missing_pid": Fixture("pid", BAD_ID),
    "invalid_priority_selector": Fixture("which", "3"),
    "missing_priority_pid": Fixture("who", BAD_ID),
    "negative_pid": Fixture("pid", "-1"),
    "null_sched_param": Fixture("param", "NULL"),
    "unwritable_sched_param": Fixture("param", FAULT),
    "misaligned_affinity_size": Fixture("len", "1"),
    "unwritable_affinity": Fixture("user_mask_ptr", FAULT),
    "unwritable_interval": Fixture("interval", FAULT),
    "invalid_resource": Fixture("resource", BAD_ID),
    "unwritable_rlimit": Fixture("rlim", FAULT),
    "unreadable_new_rlimit": Fixture("new_rlim", FAULT),
    "unwritable_old_rlimit": Fixture("old_rlim", FAULT),
    "unwritable_utsname": Fixture("name", FAULT),
    "unwritable_sysinfo": Fixture("info", FAULT),
    "unwritable_tms": Fixture("tbuf", FAULT),
    "missing_fd": Fixture("fd", "-1"),
    "unwritable_stat": Fixture("statbuf", FAULT),
    "unwritable_statx": Fixture("buffer", FAULT),
    "empty_readlink_buffer": Fixture("bufsiz", "0"),
    "regular_path": Fixture("filename", '"/proc/self/status"'),
    "not_dir_fd": Fixture("fd", "control_fd"),
    "negative_length": Fixture("length", "-1L"),
    "not_regular_fd": Fixture("fd", "control_fd"),
    "directory_path": Fixture("path", "private_dir"),
    "nonregular_path": Fixture("path", '"/dev/null"'),
    "invalid_whence": Fixture("whence", "5"),
    "nonseekable_fd": Fixture("fd", "seek_pipe[0]"),
    "negative_offset": Fixture("offset", "-1L"),
    "short_dirent_buffer": Fixture("count", "1"),
    "unwritable_dirent": Fixture("dirent", FAULT),
    "missing_source_fd": Fixture("oldfd", "-1"),
    "same_dup_fd": Fixture("newfd", "STDOUT_FILENO", conflicts=("missing_source_fd",)),
    "invalid_new_fd": Fixture("newfd", "-1"),
    "unwritable_fd_pair": Fixture("fildes", FAULT),
    "nonpositive_epoll_size": Fixture("size", "0"),
    "conflicting_memfd_flags": Fixture("flags", mask_test="all_set"),
    "unreadable_memfd_name": Fixture("uname", BAD_NAME),
    "long_memfd_name": Fixture("uname", '"' + 'x' * 250 + '"'),
    "conflicting_random_flags": Fixture("flags", mask_test="all_set"),
    "unwritable_random": Fixture("ubuf", FAULT),
    "unreadable_pollfds": Fixture("ufds", FAULT),
    "unreadable_poll_timeout": Fixture("tsp", FAULT),
    "invalid_poll_timeout": Fixture("tsp", "invalid_nsec"),
    "unreadable_poll_sigset": Fixture("sigmask", FAULT),
    "unreadable_select_timeout": Fixture("tvp", FAULT),
    "invalid_select_timeout": Fixture("tvp", "negative_usec"),
    "negative_select_nfds": Fixture("n", "-1"),
    "unreadable_select_fdset": Fixture("inp", FAULT),
    "invalid_wait_options": Fixture("options", "0x11"),  # WNOHANG + unsupported bit 4
    "minimum_wait_pid": Fixture("upid", "(-2147483647 - 1)"),
    "absent_wait_pid": Fixture("upid", BAD_ID),
    "unsupported_sched_policy": Fixture("policy", BAD_ID),
    "missing_sched_attrs": Fixture("uattr", "NULL"),
    "unwritable_sched_attrs": Fixture("uattr", FAULT),
    "unwritable_cpu": Fixture("cpup", FAULT),
    "negative_group_count": Fixture("gidsetsize", "-1"),
    "unwritable_ruid": Fixture("ruidp", FAULT),
    "unwritable_euid": Fixture("euidp", FAULT),
    "unwritable_suid": Fixture("suidp", FAULT),
    "unwritable_rgid": Fixture("rgidp", FAULT),
    "unwritable_egid": Fixture("egidp", FAULT),
    "unwritable_sgid": Fixture("sgidp", FAULT),
    "unreadable_pathname": Fixture("pathname", BAD_NAME),
    "empty_pathname": Fixture("pathname", '""'),
    "unwritable_statfs": Fixture("buf", FAULT),
    "unsupported_fcntl_cmd": Fixture("cmd", BAD_ID),
    "non_fsync_fd": Fixture("fd", "discard_fd"),
    "too_many_iovecs": Fixture("iovcnt", "1025UL"),  # UIO_MAXIOV + 1
    "unreadable_iovecs": Fixture("iov", FAULT),
    "signed_negative_iov_len": Fixture("iov", "negative_iov"),
    "invalid_socket_bits": Fixture("type", "SOCK_STREAM", mask_test="outside"),
    "invalid_socket_family": Fixture("family", BAD_ID),
    "invalid_socket_type": Fixture("type", "15"),  # inside SOCK_TYPE_MASK but >= SOCK_MAX
    "unwritable_socket_pair": Fixture("usockvec", FAULT),
    "nonpositive_pid": Fixture("pid", "0"),
    "unreadable_cache_range": Fixture("cstat_range", FAULT),
    "nonzero_cache_flags": Fixture("flags", "1U"),
    "unwritable_cachestat": Fixture("cstat", FAULT),
    "short_cwd_buffer": Fixture("size", "1UL"),
    "unwritable_cwd": Fixture("buf", FAULT),
}


@dataclass(frozen=True)
class Call:
    args: dict[str, str]
    returns_fd: bool = False
    full_table: bool = False
    resources: tuple[str, ...] = ()
    fixture_values: dict[str, str] = field(default_factory=dict)
    native_number: int | None = None


DEFAULT_PATH = '"/dev/null"'
CALLS = {
    "open": Call(dict(filename=DEFAULT_PATH, flags="0", mode="0"), True, True),
    "openat": Call(dict(dfd="AT_FDCWD", filename=DEFAULT_PATH, flags="0", mode="0"), True, True),
    "creat": Call(dict(filename=DEFAULT_PATH, mode="0"), True, True),
    "access": Call(dict(filename=DEFAULT_PATH, mode="0")),
    "faccessat": Call(dict(dfd="AT_FDCWD", filename=DEFAULT_PATH, mode="0")),
    "faccessat2": Call(dict(dfd="AT_FDCWD", filename=DEFAULT_PATH, mode="0", flags="0")),
    "eventfd2": Call(dict(initial="0", flags="0"), True, True),
    "signalfd": Call(dict(fd="-1", user_mask="scratch", sizemask="8"), True, True),
    "signalfd4": Call(dict(fd="-1", user_mask="scratch", sizemask="8", flags="0"), True, True),
    "getrusage": Call(dict(who="0", ru="scratch")),
    "clock_getres": Call(dict(which_clock="1", tp="scratch")),
    "rt_sigpending": Call(dict(uset="scratch", sigsetsize="8")),
    "clock_gettime": Call(dict(which_clock="1", tp="scratch")),
    "clock_nanosleep": Call(dict(which_clock="1", flags="0", rqtp="zero_time", rmtp="NULL")),
    "nanosleep": Call(dict(rqtp="zero_time", rmtp="NULL")),
    "gettimeofday": Call(dict(tv="NULL", tz="NULL")),
    "getitimer": Call(dict(which="0", value="scratch")),
    "setitimer": Call(dict(which="0", value="zero_time", ovalue="NULL")),
    "timer_gettime": Call(dict(timer_id="timer_id", setting="scratch")),
    "timerfd_create": Call(dict(clockid="1", flags="0"), True, True),
    "timerfd_settime": Call(dict(ufd="timer_fd", flags="0", utmr="zero_time", otmr="NULL")),
    "timerfd_gettime": Call(dict(ufd="timer_fd", otmr="scratch")),
    "rt_sigaction": Call(dict(sig="SIGUSR1", act="NULL", oact="NULL", sigsetsize="8")),
    "rt_sigprocmask": Call(dict(how="SIG_BLOCK", nset="&empty_sigset", oset="NULL", sigsetsize="8")),
    "rt_sigtimedwait": Call(dict(uthese="&wait_sigset", uinfo="NULL", uts="zero_time", sigsetsize="8"),
                           resources=("pending_wait_signal",)),
    "sigaltstack": Call(dict(uss="NULL", uoss="NULL")),
    "getpgid": Call(dict(pid="0")),
    "getsid": Call(dict(pid="0")),
    "getpriority": Call(dict(which="0", who="0")),
    "sched_getscheduler": Call(dict(pid="0")),
    "sched_getparam": Call(dict(pid="0", param="scratch")),
    "sched_getaffinity": Call(dict(pid="0", len="sizeof(scratch)", user_mask_ptr="scratch")),
    "sched_rr_get_interval": Call(dict(pid="0", interval="scratch")),
    "getrlimit": Call(dict(resource="RLIMIT_CPU", rlim="scratch")),
    "prlimit64": Call(dict(pid="0", resource="RLIMIT_CPU", new_rlim="NULL", old_rlim="NULL")),
    "uname": Call(dict(name="scratch")),
    "sysinfo": Call(dict(info="scratch")),
    "times": Call(dict(tbuf="scratch")),
    "close": Call(dict(fd="control_fd")),
    "fstat": Call(dict(fd="control_fd", statbuf="scratch")),
    "stat": Call(dict(filename=DEFAULT_PATH, statbuf="scratch")),
    "lstat": Call(dict(filename=DEFAULT_PATH, statbuf="scratch")),
    "newfstatat": Call(dict(dfd="AT_FDCWD", filename=DEFAULT_PATH, statbuf="scratch", flag="0")),
    "statx": Call(dict(dfd="AT_FDCWD", filename=DEFAULT_PATH, flags="0", mask="0", buffer="scratch")),
    "readlink": Call(dict(filename='"/proc/self"', buf="scratch", bufsiz="1")),
    "readlinkat": Call(dict(dfd="AT_FDCWD", filename='"/proc/self"', buf="scratch", bufsiz="1")),
    "fchdir": Call(dict(fd="directory_fd")),
    "ftruncate": Call(dict(fd="regular_fd", length="0L")),
    "truncate": Call(dict(path="temporary_path", length="0L")),
    "lseek": Call(dict(fd="control_fd", offset="0L", whence="SEEK_SET")),
    "pread64": Call(dict(fd="regular_fd", buffer="scratch", count="0UL", offset="0L")),
    "pwrite64": Call(dict(fd="regular_fd", buffer="scratch", count="0UL", offset="0L"),
                     fixture_values={"nonseekable_fd": "seek_pipe[1]"}),
    "getdents": Call(dict(fd="directory_fd", dirent="scratch", count="sizeof(scratch)")),
    "getdents64": Call(dict(fd="directory_fd", dirent="scratch", count="sizeof(scratch)")),
    "dup": Call(dict(oldfd="STDOUT_FILENO"), True, True),
    "dup3": Call(dict(oldfd="STDOUT_FILENO", newfd="dup_target", flags="0")),
    "pipe": Call(dict(fildes="result_pair"), full_table=True),
    "pipe2": Call(dict(fildes="result_pair", flags="0"), full_table=True),
    "eventfd": Call(dict(initial="0"), True, True),
    "epoll_create": Call(dict(size="1"), True, True),
    "epoll_create1": Call(dict(flags="0"), True, True),
    "inotify_init1": Call(dict(flags="0"), True, True),
    "memfd_create": Call(dict(uname='"ordinary"', flags="8"), True, True,
                         fixture_values={"invalid_fd_flags": "8"}),  # MFD_NOEXEC_SEAL
    "getrandom": Call(dict(ubuf="scratch", len="1UL", flags="4"),
                      fixture_values={"invalid_fd_flags": "4"}),  # GRND_INSECURE, never wait
    "poll": Call(dict(ufds="&ignored_pollfd", nfds="1", timeout="0")),
    "ppoll": Call(dict(ufds="&ignored_pollfd", nfds="1", tsp="immediate_timeout",
                       sigmask="NULL", sigsetsize="8")),
    "select": Call(dict(n="1", inp="NULL", outp="NULL", exp="NULL", tvp="immediate_timeout")),
    "wait4": Call(dict(upid="child_pid", stat_addr="NULL", options="1", ru="NULL")),  # WNOHANG
    "sched_get_priority_min": Call(dict(policy="0")),
    "sched_get_priority_max": Call(dict(policy="0")),
    "sched_getattr": Call(dict(pid="0", uattr="scratch", usize="48", flags="0")),
    "getcpu": Call(dict(cpup="scratch", nodep="NULL", unused="NULL")),
    "getgroups": Call(dict(gidsetsize="0", grouplist="NULL")),
    "getresuid": Call(dict(ruidp="&ids[0]", euidp="&ids[1]", suidp="&ids[2]")),
    "getresgid": Call(dict(rgidp="&ids[0]", egidp="&ids[1]", sgidp="&ids[2]")),
    "timer_getoverrun": Call(dict(timer_id="timer_id")),
    "timer_delete": Call(dict(timer_id="timer_id")),
    "statfs": Call(dict(pathname='"."', buf="scratch")),
    "fstatfs": Call(dict(fd="directory_fd", buf="scratch")),
    "fcntl": Call(dict(fd="STDOUT_FILENO", cmd="F_GETFD", arg="0UL")),
    "fsync": Call(dict(fd="regular_fd")),
    "fdatasync": Call(dict(fd="regular_fd")),
    "syncfs": Call(dict(fd="directory_fd")),
    "readv": Call(dict(fd="discard_fd", iov="empty_iovs", iovcnt="1UL")),
    "writev": Call(dict(fd="discard_fd", iov="empty_iovs", iovcnt="1UL")),
    "socket": Call(dict(family="AF_UNIX", type="SOCK_STREAM", protocol="0"), True, True),
    "socketpair": Call(dict(family="AF_UNIX", type="SOCK_STREAM", protocol="0",
                            usockvec="result_pair"), full_table=True),
    "pidfd_open": Call(dict(pid="getpid()", flags="0"), True, True),
    # Pinned native x86-64 ABI, independent of the host libc's syscall headers:
    # Linux 7.2.3 arch/x86/entry/syscalls/syscall_64.tbl:378.
    "cachestat": Call(dict(fd="regular_fd", cstat_range="cache_range",
                           cstat="scratch", flags="0"), native_number=451),
    "getcwd": Call(dict(buf="scratch", size="sizeof(scratch)"),
                   resources=("private_cwd",)),
}


def validate(ident, model, tree=None, *, source_lengths=None):
    """Validate a model independently of whether executable fixtures exist."""
    def fail(reason):
        raise ValueError(f"{ident}: {reason}")

    if source_lengths is None:
        source_lengths = {}

    def location(value):
        m = LOCATION.fullmatch(value) if isinstance(value, str) else None
        if not m or m[1].startswith("/") or ".." in Path(m[1]).parts:
            fail(f"invalid Linux source location {value!r}")
        start, end = int(m[2]), int(m[3] or m[2])
        if end < start:
            fail(f"reversed source location {value}")
        if tree is not None:
            path = tree / m[1]
            if path not in source_lengths:
                source_lengths[path] = len(path.read_bytes().splitlines())
            if end > source_lengths[path]:
                fail(f"source location outside Linux file {value}")

    if not isinstance(model, dict) or set(model) - {"result_encoding"} != {"scope", "source", "checks"}:
        fail("expected scope, source, checks")
    if "result_encoding" in model and model["result_encoding"] != "zero_extended_i32":
        fail("unsupported result encoding")
    location(model["source"])
    if model["scope"] not in ("entry_subset", "all_reported", "no_errno", "noreturn", "restores_context"):
        fail("invalid scope")
    checks = model["checks"]
    if not isinstance(checks, list) or (not checks) != (model["scope"] in ("no_errno", "noreturn", "restores_context")):
        fail("empty check list requires a verified no_errno or noreturn syscall")
    ids, groups, fixtures = set(), [], set()
    for row in checks:
        required = {"id", "errno", "arg", "when", "source"}
        optional = {"mask", "mask_test", "report_at", "unordered", "fixture"}
        if not isinstance(row, dict) or not required <= row.keys() <= required | optional:
            fail("malformed errno check")
        if not all(isinstance(row[k], str) and row[k].strip() for k in required):
            fail("invalid check field")
        if not IDENT.fullmatch(row["id"]) or row["id"] in ids:
            fail("invalid or duplicate check id")
        ids.add(row["id"])
        if row["errno"] not in LINUX_ERRNO:
            fail("invalid errno")
        if not IDENT.fullmatch(row["arg"]):
            fail("invalid argument name")
        for k in ("source", "report_at"):
            if k in row:
                location(row[k])
        if "mask" in row or "mask_test" in row:
            if type(row.get("mask")) is not int or not 0 < row["mask"] <= 2**64 - 1 or row.get("mask_test") not in ("all_set", "outside"):
                fail("mask needs a positive bit mask and a mask_test")
        group = row.get("unordered")
        if group is not None and (not isinstance(group, str) or not IDENT.fullmatch(group)):
            fail("invalid unordered group")
        groups.append(group)
        if "fixture" in row:
            fixture = row["fixture"]
            name = ident.removeprefix("linux-")
            cfg = FIXTURES.get(fixture) if isinstance(fixture, str) else None
            call = CALLS.get(name)
            if (cfg is None or call is None or "result_encoding" in model or fixture in fixtures
                    or cfg.arg != row["arg"] or cfg.mask_test != row.get("mask_test")
                    or (cfg.setup == "full_table" and not call.full_table)
                    or (cfg.setup is None and cfg.arg not in call.args)):
                fail("fixture does not fit syscall/check")
            fixtures.add(fixture)
    for group in set(groups) - {None}:
        pos = [i for i, g in enumerate(groups) if g == group]
        if len(pos) < 2 or pos[-1] - pos[0] + 1 != len(pos):
            fail("unordered group must contain adjacent alternatives")


def scenarios(checks):
    rows = [r for r in checks if "fixture" in r]
    for n in (1, 2):
        for combo in combinations(rows, n):
            if len({r["arg"] for r in combo}) != n:
                continue
            if n == 2:
                first, second = combo
                if (LINUX_ERRNO[first["errno"]] == LINUX_ERRNO[second["errno"]]
                        or (first.get("unordered") and first["unordered"] == second.get("unordered"))
                        or first["fixture"] in FIXTURES[second["fixture"]].conflicts
                        or second["fixture"] in FIXTURES[first["fixture"]].conflicts):
                    continue  # indistinguishable, unspecified or one input defeats the other
            yield combo


def probe_cases(contracts):
    for contract in contracts:
        model = contract.get("errno_model")
        if model is None:
            continue
        validate(contract["id"], model)
        cases = list(scenarios(model["checks"]))
        if cases:
            yield contract["id"].removeprefix("linux-"), cases


def select_contracts(contracts, names):
    """Select exact canonical IDs without reordering the source corpus."""
    if names is None:
        return contracts
    if not names:
        raise ValueError("empty contract selection")
    if len(names) != len(set(names)):
        raise ValueError("duplicate contract selection")
    known = {contract["id"] for contract in contracts}
    unknown = set(names) - known
    if unknown:
        raise ValueError("unknown contract selection: " + ", ".join(sorted(unknown)))
    selected = [contract for contract in contracts if contract["id"] in names]
    for contract in selected:
        if not list(scenarios(contract["errno_model"]["checks"])):
            raise ValueError(f"selected contract has no executable fixtures: {contract['id']}")
    return selected


def probe_marker(combo):
    return "_AND_".join(row["fixture"].upper() for row in combo)


def observation_groups(contracts, cohort):
    """Attach the baseline call and marker to each generated scenario."""
    if cohort is None:
        for name, cases in probe_cases(contracts):
            yield name, CALLS[name], [(probe_marker(combo), combo) for combo in cases]
        return
    if cohort != MEMFD_NAME_FLAGS_ZERO:
        raise ValueError(f"unknown standalone cohort {cohort!r}")
    name, cases = next(probe_cases(select_contracts(contracts, ["linux-memfd_create"])))
    call = CALLS[name]
    for combo in cases:
        if (len(combo) == 1 and combo[0]["id"] == "name_length"
                and combo[0]["fixture"] == "long_memfd_name"):
            # Avoid the optional flag in the historical memfd fixtures; the
            # same readable name must reach the same Linux length predicate.
            call = replace(call, args={**call.args, "flags": "0"})
            yield name, call, [(probe_marker(combo) + "_WITH_ZERO_FLAGS", combo)]
            return
    raise ValueError(f"{cohort}: missing memfd name-length fixture")


def expected_errnos(contracts):
    """Model expectation for every executable observation, in program order."""
    return {
        f"{name}:{probe_marker(combo)}": LINUX_ERRNO[combo[0]["errno"]]
        for name, cases in probe_cases(contracts)
        for combo in cases
    }



# Resources are allocated only when an observation actually uses their value.
# In particular the bounded full-table setup must not prevent other setups.
SEEK_PIPE = (("int seek_pipe[2];",), "pipe(seek_pipe)", "close_pair(seek_pipe)")
RESOURCES = {
    "cache_range": (
        ("const unsigned long cache_range[2] = {0, 1};",), "", "",
    ),
    "private_cwd": (
        ('int saved_cwd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);',
         'char cwd_directory[] = "/tmp/errno-getcwd.XXXXXX";',
         "char cwd_path[PATH_MAX];",
         "int made_cwd = 0;"),
        # Resolve an absolute, bounded path without invoking getcwd as a
        # setup control. On any failed admission, release only our resources.
        "(saved_cwd < 0 || !(made_cwd = mkdtemp(cwd_directory) != NULL) || "
        "!realpath(cwd_directory, cwd_path) || chdir(cwd_path)) && "
        "(made_cwd ? rmdir(cwd_directory) : 0, "
        "saved_cwd >= 0 ? close(saved_cwd) : 0, 1)",
        "fchdir(saved_cwd) || close(saved_cwd) || rmdir(cwd_directory)",
    ),
    "control_fd": (
        ('int control_fd = open("/dev/null", O_RDONLY | O_CLOEXEC);',),
        "control_fd < 0", "close(control_fd)",
    ),
    "discard_fd": (
        ('int discard_fd = open("/dev/null", O_RDWR | O_CLOEXEC);',),
        "discard_fd < 0", "close(discard_fd)",
    ),
    "directory_fd": (
        ('int directory_fd = open(".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);',),
        "directory_fd < 0", "close(directory_fd)",
    ),
    "regular_fd": (
        ("FILE *regular_file = tmpfile();",
         "int regular_fd = regular_file ? fileno(regular_file) : -1;"),
        "regular_fd < 0", "fclose(regular_file)",
    ),
    "temporary_path": (
        ("FILE *regular_file = tmpfile();",
         "int regular_fd = regular_file ? fileno(regular_file) : -1;",
         "char temporary_path[64];"),
        'regular_fd < 0 || snprintf(temporary_path, sizeof(temporary_path),'
        ' "/proc/self/fd/%d", regular_fd) < 0', "fclose(regular_file)",
    ),
    "private_dir": (
        ('char private_dir[] = "/tmp/errno-priority-dir.XXXXXX";',),
        "!mkdtemp(private_dir)", "rmdir(private_dir)",
    ),
    "seek_pipe[0]": SEEK_PIPE,
    "seek_pipe[1]": SEEK_PIPE,
    "pending_wait_signal": (
        ("struct wait_signal_state wait_signal;",),
        "prepare_wait_signal(&wait_signal)", "restore_wait_signal(&wait_signal)",
    ),
    "timer_fd": (
        ("long timer_fd = syscall(SYS_timerfd_create, 1, 0);",),
        "timer_fd < 0", "close((int)timer_fd)",
    ),
    "timer_id": (
        ("int timer_id;",),
        "syscall(SYS_timer_create, 1, NULL, &timer_id)", "syscall(SYS_timer_delete, timer_id)",
    ),
    "dup_target": (
        ("int dup_target = dup(STDOUT_FILENO);",),
        "dup_target < 0", "close(dup_target)",
    ),
    # socketpair can publish the descriptor numbers to userspace but then
    # refund both reservations without installing them when it returns an error.
    "result_pair": (("int result_pair[2] = {-1, -1};",), "", "rc == 0 && close_pair(result_pair)"),
    "child_pid": (("pid_t child_pid = fixture_child();",), "child_pid < 0", "reap_child(child_pid)"),
}


def arguments(call, combo):
    args = dict(call.args)
    full = False
    for row in combo:
        cfg = FIXTURES[row["fixture"]]
        value = call.fixture_values.get(row["fixture"], cfg.value)
        if cfg.setup == "full_table":
            full = True
        elif cfg.mask_test == "outside":
            # Choose the first unsupported bit within the signed int argument.
            bad = ~row["mask"] & 0x7fffffff
            if not bad:
                raise ValueError("no representable invalid bit")
            bit = hex(bad & -bad)
            args[cfg.arg] = f"{value} | {bit}" if value else bit
        elif cfg.mask_test == "all_set":
            args[cfg.arg] = hex(row["mask"])
        else:
            args[cfg.arg] = value
    if call is CALLS["ppoll"] and args["sigmask"] == "NULL" and args["sigsetsize"] != "8":
        # ppoll checks the size only with an actual mask. For the other
        # fixtures avoid even a temporary change to the inherited mask.
        args["sigmask"] = "&empty_sigset"
    return args, full


def fixture_preamble(body=None):
    """Instantiate the shared C fixture library for a selected program.

    The full/default and control renderings remove only the library's named
    feature-guard lines, retaining their historical bytes. A selected program
    keeps those guards and enables symbols referenced by its real case body;
    helper dependencies are explicit, not dummy calls or warning suppression.
    """
    header = FIXTURE_HEADER.read_text(encoding="utf-8")
    opening = re.compile(
        r"^#if !defined\(ERRNO_SELECTED_FIXTURES\) \|\| defined\(ERRNO_NEED_([a-z_]+)\)$"
    )
    closing = re.compile(r"^#endif /\* ERRNO_NEED_([a-z_]+) \*/$")
    lines = header.splitlines(keepends=True)
    if body is None:
        return "".join(line for line in lines
                       if not opening.fullmatch(line.rstrip("\n"))
                       and not closing.fullmatch(line.rstrip("\n"))).rstrip()
    features = {match[1] for line in lines
                if (match := opening.fullmatch(line.rstrip("\n")))}
    symbols = set(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", body))
    needed = features & symbols
    for feature, users in {
        "wait_signal": {"prepare_wait_signal", "restore_wait_signal"},
        "child": {"fixture_child", "reap_child"},
    }.items():
        if symbols & users:
            needed.add(feature)
    dependencies = {
        "wait_signal": {"wait_sigset"},
        "close_pair": {"close_unexpected_fd"},
        "small_altstack": {"scratch"},
        "negative_iov": {"scratch"},
    }
    while True:
        expanded = needed | set().union(*(dependencies.get(key, set()) for key in needed))
        if expanded == needed:
            break
        needed = expanded
    if not needed <= features:
        raise ValueError("fixture library is missing a required feature guard")
    defines = ["#define ERRNO_SELECTED_FIXTURES"]
    defines.extend(f"#define ERRNO_NEED_{key}" for key in sorted(needed))
    return "\n".join((*defines, header.rstrip()))


def generate(contracts, *, standalone=False, selective=False, cohort=None):
    if (selective or cohort is not None) and not standalone:
        raise ValueError("selective fixture rendering requires standalone output")
    out = ['/* Generated from abi/linux-x86_64/errno.toml by generate_errno.py. */']
    if standalone:
        out.extend(['#define ERRNO_STANDALONE', ''])
    else:
        out.append('#include "../errno_priority_fixture.h"')
    out.extend(['', 'int main(void) {'])
    if not standalone:
        out.append('    int failed = 0, case_failed;')
    for name, call, cases in observation_groups(contracts, cohort):
        case = f"priority-{name}.raw-differential"
        if not standalone:
            out.extend(['    case_failed = 0;', f'    puts("THEKERNEL_ABI_CASE {case}");'])
        for marker, combo in cases:
            label = f"{name}:{marker}"
            failure = f'setup_failure("{label}")' if standalone else "1"
            args, full = arguments(call, combo)
            expr = ", ".join(args.values())
            resources = [
                RESOURCES[value]
                for value in dict.fromkeys((*call.resources, *args.values()))
                if value in RESOURCES
            ]
            block = standalone or bool(resources)
            indent = "        " if block else "    "

            def emit(line):
                out.append(indent + line)

            def checked(condition):
                emit(f"if ({condition}) return {failure};")

            if block:
                out.append("    {")
            for declarations, condition, _ in resources:
                for declaration in declarations:
                    emit(declaration)
                if condition:
                    checked(condition)
            checked(f"prepare_fds({int(full)})")
            emit("errno = 0;")
            number = call.native_number if call.native_number is not None else f"SYS_{name}"
            syscall = f"syscall({number}, {expr})"
            result = syscall
            if standalone or "result_pair" in args.values():
                emit(f"const long rc = {syscall};")
                result = "rc"
            if standalone:
                emit("const int saved_errno = errno;")
                emit(f'if (printf("ERRNO_OBS %s rc=%ld errno=%d\\n", "{label}",')
                emit("           rc, rc == -1 ? saved_errno : 0) < 0) return 1;")
                if call.returns_fd:
                    checked("rc >= 0 && close_unexpected_fd(rc)")
            else:
                emit(f'if (check_result("{label}", {result}, {combo[0]["errno"]}, {int(call.returns_fd)}))')
                emit('    case_failed = 1;')
                emit('else')
                emit(f'    puts("THEKERNEL_ABI_ASSERT {case} {marker} pass");')
            checked("restore_fds()")
            for _, _, cleanup in reversed(resources):
                if cleanup:
                    checked(cleanup)
            if block:
                out.append("    }")
        if not standalone:
            out.extend(['    if (case_failed) {',
                        f'        puts("THEKERNEL_ABI_RESULT {case} fail");',
                        '        failed = 1;',
                        '    } else',
                        f'        puts("THEKERNEL_ABI_RESULT {case} pass");'])
    if standalone:
        out.append('    return puts("ERRNO_COMPLETE") == EOF || fflush(stdout) == EOF;')
    else:
        out.extend(['    puts("THEKERNEL_ERRNO_COMPLETE");', '    if (failed) return 1;',
                    '    puts("THEKERNEL_ERRNO_PRIORITY_OK");', '    return 0;'])
    out.extend(['}', ''])
    if standalone:
        out[2] = fixture_preamble("\n".join(out[3:]) if selective or cohort is not None else None)
    return "\n".join(out)


def registry_for(contracts, *, cohort=None):
    """Public registry for the exact generated cases, including native NI reasons."""
    cases = []
    for name, _, inputs in observation_groups(contracts, cohort):
        for marker, combo in inputs:
            first = combo[0]
            record = {"label": f"{name}:{marker}", "expected_errno": LINUX_ERRNO[first["errno"]]}
            if first["errno"] == "ENOSYS":
                record["reference_enosys"] = f'{first["when"]} (Linux 7.2.3 {first["source"]})'
            cases.append(record)
    return {"cases": cases}


def generate_controls():
    """Emit a separate program for four fixed nominal construction checks."""
    return "\n".join((
        "/* Nominal fixture controls, not errno observations. */",
        "#define ERRNO_CONTROLS",
        fixture_preamble(),
        "",
        CONTROLS_SOURCE.read_text(encoding="utf-8").rstrip(),
        "",
    ))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spec", type=Path)
    parser.add_argument("--output", type=Path, required=True, help="self-contained x86-64 Linux C source")
    parser.add_argument("--registry", type=Path, help="expected numeric observations (JSON; required without --controls)")
    parser.add_argument("--controls", action="store_true", help="emit nominal construction controls instead of errno observations")
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--contract", action="append", metavar="LINUX-ID",
                           help="select an exact canonical contract ID; repeat for several, in spec order")
    selection.add_argument("--cohort", choices=(MEMFD_NAME_FLAGS_ZERO,),
                           help="emit one separate supplemental cohort, not part of the default corpus")
    args = parser.parse_args()
    try:
        if args.controls:
            if any(option is not None for option in (args.registry, args.spec, args.contract, args.cohort)):
                parser.error("--controls does not accept --registry, --spec, --contract or --cohort")
            if args.output.resolve() in {path.resolve() for path in (FIXTURE_HEADER, CONTROLS_SOURCE, ERRNO_SPEC)}:
                parser.error("--output must not overwrite a generator input")
            args.output.write_text(generate_controls(), encoding="utf-8")
            return
        if args.registry is None:
            parser.error("--registry is required without --controls")
        spec = args.spec or ERRNO_SPEC
        if len({args.output.resolve(), args.registry.resolve(), spec.resolve()}) != 3:
            parser.error("--output, --registry, and --spec must name different files")

        contracts = select_contracts(load_contracts(spec), args.contract)
        source = generate(contracts, standalone=True, selective=args.contract is not None, cohort=args.cohort)
        registry = registry_for(contracts, cohort=args.cohort)
        if not registry["cases"]:
            raise ValueError("no executable cases in the errno spec")
        args.output.write_text(source, encoding="utf-8")
        args.registry.write_text(json.dumps(registry, indent=2) + "\n", encoding="utf-8")
    except (OSError, ValueError) as error:
        parser.exit(1, f"errno generator: {error}\n")


if __name__ == "__main__":
    main()
