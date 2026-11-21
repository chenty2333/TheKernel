"""Evaluator-only source projection for the eight-handler trial.

This removes known solutions, not every possible semantic clue. The input list
must be reviewed by the evaluator. The only Git history created is one local
root commit; this tool does not build or launch a trial.
"""

import argparse
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import tempfile


SYSCALL = Path("kernel/src/syscall")
PROCESS = Path("crates/linux/process/src")
STUBS = {
    SYSCALL / path: name for path, name in (
        ("fs/pipe.rs", "pipe2"), ("fs/event.rs", "eventfd2"),
        ("fs/ctl.rs", "readlinkat"), ("fs/fd_ops.rs", "dup3"),
        ("signal.rs", "rt_sigpending"), ("resources.rs", "getrusage"),
        ("fs/timerfd.rs", "timerfd_create"), ("time.rs", "getitimer"),
    )
}
STUB_ERROR = "Err(axerrno::LinuxError::ENOSYS.into())"
ROOT_FILES = {
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "rustfmt.toml",
    "README.md", "LICENSE", "NOTICE",
    "config/kernel.toml", "config/x86_64/q35-uefi.toml",
}
SOURCE_ROOTS = {"kernel", "crates", "LICENSES"}
PRIVATE_COMPONENTS = {
    ".git", ".gitmodules", ".codex", ".agents", ".state", ".github",
    "AGENTS.md", "target", "test_artifacts", "CACHEDIR.TAG", "ltp",
}
COMMENT_SOURCES = {
    Path("README.md"),
    Path("kernel/src/file/pipe.rs"),
    Path("kernel/src/file/timerfd.rs"),
    Path("crates/linux/fd/src/table.rs"),
    Path("crates/linux/time/src/lib.rs"),
}
CHANGED_SOURCES = set(STUBS) | {PROCESS / "lib.rs", PROCESS / "linux_abi.rs"} | COMMENT_SOURCES


def replace_one(source, before, after=""):
    if source.count(before) != 1:
        raise ValueError(f"source anchor is no longer unique: {before.strip()!r}")
    return source.replace(before, after, 1)


def between(source, first, after):
    if source.count(first) != 1 or source.count(after) != 1:
        raise ValueError("source landmarks must be unique")
    start = source.index(first)
    stop = source.index(after, start + len(first))
    return source[:start] + source[stop:]


def function_span(source, name):
    # These known module-level definitions can only end at a column-zero brace.
    # Fail if their ordinary signature/body shape changes; don't guess a span.
    starts = list(re.finditer(rf"(?m)^(?:pub )?fn {name}(?=[<(])", source))
    if len(starts) != 1:
        raise ValueError(f"{name}: expected exactly one module-level definition")
    start = starts[0].start()
    body = source.index("{\n", start)
    end = source.index("\n}\n", body) + 3
    if not re.fullmatch(r"[^{}]*", source[start:body]) or re.search(
        r"(?m)^(?:pub )?fn ", source[body:end]
    ):
        raise ValueError(f"{name}: unsupported function shape")
    return start, body, end


def stub(source, syscall):
    start, body, end = function_span(source, f"sys_{syscall}")
    sig = source[start:body]
    # Preserve parameter types and the calling convention, but keep a
    # stub-only build free of unused-parameter warnings.
    args = re.sub(r"\b([a-z][a-z0-9_]*)(?=:\s)", r"_\1", sig)
    # The generic M bound is uppercase; namespace :: identifiers lack a
    # trailing scalar colon. All stubs share the same explicit error.
    return source[:start] + args + "{\n    " + STUB_ERROR + "\n}\n" + source[end:]


def redact(relative, source):
    if relative == Path("README.md"):
        # The kernel's compile-time include needs the file, not the original
        # documentation, examples, or capability summary.
        return "# Kernel source workspace\n\nNative x86-64 kernel and supporting crates.\n"
    if relative == Path("kernel/src/file/pipe.rs"):
        source = between(source, "/// (`include/linux/pipe_fs_i.h:12`).  Its only producer is",
                         "const PIPE_BUF_FLAG_WHOLE")
        return replace_one(source,
                           "// `S_ISFIFO(inode->i_mode)` explicitly (fs/fcntl.c:61-65), and through\n"
                           "        // `pipe2(O_DIRECT)` for anonymous pipes (fs/pipe.c:1042-1056).",
                           "// `S_ISFIFO(inode->i_mode)` explicitly (fs/fcntl.c:61-65).")
    if relative == Path("kernel/src/file/timerfd.rs"):
        return between(
            source,
            "            assert_eq!(\n                tk_linux_time::admit_wake_alarm(",
            "        }\n        assert_eq!(TimerFd::try_new(TimerClock::Realtime).unwrap().alarm_clock_id(), None);",
        )
    if relative == Path("crates/linux/fd/src/table.rs"):
        start = "    /// Atomically implements the table part of"
        fn = "    pub fn duplicate_replace("
        source = between(source, start, fn)
        return replace_one(source, fn, "    /// Atomically replaces a descriptor table entry.\n"
                           "    /// A reserved target is never stolen.\n" + fn)
    if relative == Path("crates/linux/time/src/lib.rs"):
        source = replace_one(source,
                             "/// `kernel/time/alarmtimer.c:651-665,766-790`), and `timerfd_create(2)` checks\n"
                             "/// only the capability (`fs/timerfd.c:424-444`).",
                             "/// `kernel/time/alarmtimer.c:651-665,766-790`).")
        source = replace_one(source,
                             "    /// `timerfd_create(2)`: EPERM without `CAP_WAKE_ALARM`, no RTC test.",
                             "    /// Alarm admission for timer descriptors.")
        fn = "pub const fn admit_wake_alarm("
        source = between(source, "/// The single wake-alarm admission rule shared by", fn)
        source = replace_one(source, fn, "/// Checks admission for a wake-alarm clock use.\n" + fn)
        source = replace_one(source, "use WakeAlarmUse::{Arm, Read, TimerFd};", "use WakeAlarmUse::{Arm, Read};")
        source = replace_one(source, "for usage in [Read, Arm, TimerFd] {", "for usage in [Read, Arm] {")
        return between(source,
                       "        // ... and timerfd_create(2) never tests the RTC.",
                       "        assert!(is_wake_alarm_clock(CLOCK_REALTIME_ALARM));\n"
                       "        assert!(is_wake_alarm_clock(CLOCK_BOOTTIME_ALARM));")
    if relative in STUBS:
        name = STUBS[relative]
        source = stub(source, name)
        if name == "pipe2":
            start, _, end = function_span(source, "sys_pipe2")
            return ("use core::ffi::c_int;\n\nuse axerrno::AxResult;\n"
                    "use tk_linux_usercopy::{UserMemory, UserMemoryContext};\n\n"
                    + source[start:end])
        if name == "eventfd2":
            start, _, end = function_span(source, "sys_eventfd2")
            return "use axerrno::AxResult;\n\n" + source[start:end]
        if name == "dup3":
            return between(source, "bitflags::bitflags! {\n    #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n"
                           "    struct Dup3Flags:", "pub fn sys_dup3(")
        if name == "rt_sigpending":
            source = between(source, "fn check_sigpending_size(", "pub(crate) fn parse_signo(")
            source = replace_one(source, ", check_sigpending_size")
            source = replace_one(source, ", pending_mask_for_sigpending")
            source = between(source, "\n\n        assert!(check_sigpending_size(0).is_ok());",
                             "\n    }\n\n    #[test]\n    fn sigpending_only_reports_blocked_pending_signals")
            return between(source, "    #[test]\n    fn sigpending_only_reports_blocked_pending_signals",
                           "    #[test]\n    fn canonical_sigaction_raw_roundtrip_preserves_record_semantics")
        if name == "getrusage":
            source = replace_one(source, "use tk_linux_process::RusageSelector;\n")
            source = replace_one(source, "AsThread, ProcessData, TaskUsage, ", "AsThread, ProcessData, ")
            return replace_one(source, "nr_open_limit, poll_timer,", "nr_open_limit,")
        if name == "timerfd_create":
            source = between(source, "bitflags! {\n", "fn itimerspec_to_durations(")
            source = replace_one(source, "use bitflags::bitflags;\n")
            source = replace_one(source, "    CLOCK_BOOTTIME, CLOCK_BOOTTIME_ALARM, CLOCK_MONOTONIC, CLOCK_REALTIME, CLOCK_REALTIME_ALARM,\n"
                                 "    O_NONBLOCK, O_RDWR, TFD_CLOEXEC, TFD_NONBLOCK, TFD_TIMER_ABSTIME, TFD_TIMER_CANCEL_ON_SET,\n",
                                 "    TFD_TIMER_ABSTIME, TFD_TIMER_CANCEL_ON_SET,\n")
            return replace_one(source, "FileLike, add_file_like_with_flags, timerfd::TimerFd",
                               "FileLike, timerfd::TimerFd")
        if name == "getitimer":
            source = replace_one(source, "TaskUsage, get_process_itimer, get_visible_task",
                                 "TaskUsage, get_visible_task")
            return between(source,
                           "/// The rule itself (`rtc_available` then `CAP_WAKE_ALARM`, or capability only",
                           "/// `clock_gettime(2)`/`clock_getres(2)` report a missing RTC as EINVAL")
        return source
    if relative == PROCESS / "linux_abi.rs":
        source = between(source, "/// Valid x86-64 Linux `getrusage` selectors.",
                         "#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]\npub struct TimeVal")
        return replace_one(source, "    InvalidRusageSelector,\n")
    if relative == PROCESS / "lib.rs":
        return replace_one(source, "Rusage, RusageSelector, SAVED_AUXV_BYTES",
                           "Rusage, SAVED_AUXV_BYTES")
    raise ValueError(f"unexpected redaction target: {relative}")


def reviewed_files(text):
    paths = set()
    for line in text.splitlines():
        if not line or line.startswith("#"):
            continue
        p = PurePosixPath(line)
        if (not line.isprintable() or p.is_absolute() or p.as_posix() != line or not p.parts or
                any(part.startswith(".") or part in PRIVATE_COMPONENTS for part in p.parts) or
                (line not in ROOT_FILES and (len(p.parts) < 2 or p.parts[0] not in SOURCE_ROOTS))):
            raise ValueError(f"projection excludes {line!r}")
        if p in paths:
            raise ValueError(f"duplicate entry: {p}")
        paths.add(p)
    return sorted(paths)


def initialize_git(base):
    # Do not inherit CLI re-routing, alternate object directories, hooks,
    # external filters, commit signing or credential-related configuration.
    env = {
        "PATH": os.environ.get("PATH", os.defpath), "LC_ALL": "C", "TZ": "UTC",
        "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_AUTHOR_NAME": "Source Baseline", "GIT_COMMITTER_NAME": "Source Baseline",
        "GIT_AUTHOR_EMAIL": "baseline@example.invalid", "GIT_COMMITTER_EMAIL": "baseline@example.invalid",
        "GIT_AUTHOR_DATE": "2000-01-01T00:00:00+00:00",
        "GIT_COMMITTER_DATE": "2000-01-01T00:00:00+00:00",
    }

    def git(*args):
        out = subprocess.run(
            ["git", "-C", str(base), "-c", "core.hooksPath=/dev/null", "-c", "core.autocrlf=false", *args],
            env=env, capture_output=True, text=True, check=False,
        )
        if out.returncode:
            raise ValueError(f"standalone git {args[0]} failed: {out.stderr.strip()}")

    git("init", "--quiet", "--template=", "--initial-branch=base")
    git("config", "--local", "core.logAllRefUpdates", "false")
    git("add", "--force", "--", ".")
    git("commit", "--quiet", "--no-gpg-sign", "-m", "Initial source baseline")


def project(source, inventory, destination):
    source = source.resolve(strict=True)
    parent = destination.parent.resolve(strict=True)
    if (not parent.is_relative_to("/home") or parent.is_relative_to(source)
            or destination.exists() or destination.is_symlink()):
        raise ValueError("destination must be a new path outside the source and under /home")
    paths = reviewed_files(inventory.read_text(encoding="utf-8"))
    required = CHANGED_SOURCES | {Path(name) for name in ROOT_FILES}
    if not required <= set(paths):
        raise ValueError(f"inventory omits required sources: {sorted(required - set(paths))}")
    # No writes are made in the repository. Failed exports do not leave a
    # partially projected directory at the requested destination.
    with tempfile.TemporaryDirectory(prefix=".draft-projection-", dir=parent) as d:
        stage = Path(d) / "tree"
        stage.mkdir(mode=0o700)
        for rel in paths:
            original = source / rel
            if original.resolve(strict=True) != original or not original.is_file():
                raise ValueError(f"not an ordinary source file (symlinks forbidden): {rel}")
            target = stage / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            data = original.read_bytes()
            if b"\0" in data:
                raise ValueError(f"binary artifact is not source: {rel}")
            code = data.decode("utf-8")
            target.write_bytes(redact(rel, code).encode("utf-8") if rel in CHANGED_SOURCES else data)
            # Preserve only the executable bit, not special or group modes.
            target.chmod(0o700 if original.stat().st_mode & 0o111 else 0o600)
        initialize_git(stage)
        stage.rename(parent / destination.name)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=Path)
    p.add_argument("reviewed_inventory", type=Path, help="one relative file per line, independently reviewed")
    p.add_argument("destination", type=Path, help="new draft directory in the private round4 cache")
    ns = p.parse_args()
    try:
        project(ns.source, ns.reviewed_inventory, ns.destination)
    except (OSError, ValueError) as e:
        p.error(str(e))


if __name__ == "__main__":
    main()
