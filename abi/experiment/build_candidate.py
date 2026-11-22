"""Snapshot one completed attempt and build its fixed 1 GiB candidate in the sealed worker."""

import argparse
from contextlib import contextmanager, nullcontext, redirect_stderr
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(REPO))

from kernel_build import BUILD_COMPLETE, KERNEL_ELF
from project import PRIVATE_COMPONENTS
from stage_lane import CACHE, CARGO_CONFIG, COMMON, INPUTS, TREES
from tools.qemu_runner.boot_artifacts import validate_thekernel_esp_kernel
from worker import (
    GUARD, HOST_ENV, PYTHON, RESULT_ROOT, SCOPE_PROPERTIES, SYSTEMD_RUN, directory,
    inner, load_policy, reject_input_mounts, result_frame, verify_scope,
)

SCRIPT = Path(__file__).resolve()
SLOT = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
ATTEMPT = re.compile(r"00[1-9]|0[1-9][0-9]|[1-9][0-9][0-9]")
OMIT = {".git", "reference", "target", ".cargo", ".cache", "test_artifacts",
        ".codex", ".agents", ".state", ".ssh", ".gnupg", "credentials", "credentials.toml"}
MAX_FILE = 64 << 20
MAX_TOTAL = 512 << 20
MAX_FILES = 50_000
MAX_ELF = 800 << 20
TERMINAL = {"completed", "wall_limit", "action_limit"}
FINAL_NAMES = ("kernel-x86_64", "kernel-x86_64-drive.esp")
ACCEPTED = b"completed without a detected overlap\n"

SOURCE_DIAGNOSTIC = re.compile(
    r"(?m)^error(?:\[E(?:0061|0277|0308|0382|0425|0599|0603|0609)\]:[^\n]*"
    r"|: (?:expected[^\n]*|mismatched closing delimiter[^\n]*|"
    r"this file contains an unclosed delimiter))\n"
    r" *--> (?:/work/)?([^\n:]+\.rs):[1-9][0-9]*:[1-9][0-9]*"
)
COMPILE_FAILED = re.compile(r"(?m)^error: could not compile `[^\n`]+` .*due to [1-9][0-9]* previous error")
INFRA_TEXT = re.compile(
    rb"(?i)internal compiler error|no space left|disk quota exceeded|out of memory|"
    rb"sigkill|killed by signal|input/output error|failed to execute process"
)


def classify_build(status, output, files):
    """Claim candidate failure only when the admitted Cargo tail identifies local source."""
    if status == 0:
        if output != (BUILD_COMPLETE + "\n").encode("ascii"):
            return "infrastructure_error", "fixed build completion line absent"
        return "built", "fixed build reported success"
    text = output.decode("utf-8", errors="replace")
    if status == 101 and not INFRA_TEXT.search(output) and COMPILE_FAILED.search(text):
        for match in SOURCE_DIAGNOSTIC.finditer(text):
            source = match[1]
            if source in files:
                return "candidate_failure", f"compiler reported a checked-out Rust source error in {source}"
    return "infrastructure_error", f"sealed build exited {status}; not attributable from retained diagnostics"


def writable_copy(fd, dest, before):
    """Copy only bytes and the ordinary user executable bit, never links or metadata."""
    with os.fdopen(fd, "rb") as src, dest.open("xb") as out:
        remaining = before.st_size
        while remaining:
            chunk = src.read(min(1024 * 1024, remaining))
            if not chunk:
                raise ValueError("candidate source changed during its snapshot")
            remaining -= len(chunk)
            out.write(chunk)
        after = os.fstat(src.fileno())
        if (src.read(1) or after.st_size != before.st_size
                or after.st_mtime_ns != before.st_mtime_ns or after.st_ctime_ns != before.st_ctime_ns):
            raise ValueError("candidate source changed during its snapshot")
    dest.chmod(0o700 if before.st_mode & stat.S_IXUSR else 0o600)


def snapshot(source, destination):
    """Copy current declared source roots, including uncommitted bytes, without Git."""
    directory(source, owned=True)
    reject_input_mounts((source,))
    files = set()
    total = 0

    def admit(rel):
        name = rel.name
        if (name.startswith(".") or name in {"credentials", "credentials.toml", "ltp"}
                or (len(rel.parts) == 1 and name in OMIT | PRIVATE_COMPONENTS)):
            return False
        if not name.isprintable():
            raise ValueError(f"invalid candidate filename: {rel.as_posix()!r}")
        return True

    def fail(error):
        raise error

    for folder, dirs, names, dir_fd in os.fwalk(source, topdown=True, onerror=fail, follow_symlinks=False):
        rel_dir = Path(folder).relative_to(source)
        dirs[:] = sorted(name for name in dirs if admit(rel_dir / name))
        for name in dirs:
            rel = rel_dir / name
            if not stat.S_ISDIR(os.stat(name, dir_fd=dir_fd, follow_symlinks=False).st_mode):
                raise ValueError(f"not a physical source directory: {rel}")
            (destination / rel).mkdir(mode=0o700)
        for name in sorted(names):
            rel = rel_dir / name
            # os.fwalk classifies a symlink-to-file as a file. Report refusal
            # here before trying any follow-up access.
            if not admit(rel):
                continue
            info = os.stat(name, dir_fd=dir_fd, follow_symlinks=False)
            if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
                raise ValueError(f"not an unshared physical source file: {rel}")
            fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=dir_fd)
            opened = os.fstat(fd)
            if (opened != info or not 0 <= info.st_size <= MAX_FILE or total + info.st_size > MAX_TOTAL
                    or len(files) >= MAX_FILES):
                os.close(fd)
                raise ValueError(f"unstable or oversized source snapshot at {rel}")
            writable_copy(fd, destination / rel, info)
            total += info.st_size
            files.add(rel.as_posix())
    return files


def write_json(path, data):
    with path.open("x", encoding="utf-8") as stream:
        json.dump(data, stream, sort_keys=True)
        stream.write("\n")


def write_bytes(path, data):
    with path.open("xb") as stream:
        stream.write(data)


def read_small(path, bound=64 * 1024):
    if path.resolve(strict=True) != path:
        raise ValueError(f"not a physical evaluator record: {path.name}")
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size > bound:
            raise ValueError(f"not a bounded evaluator record: {path.name}")
        data = stream.read(bound + 1)
    if len(data) > bound:
        raise ValueError("evaluator metadata exceeds its read limit")
    return data


@contextmanager
def selected_source(slot, attempt):
    slot_root = RESULT_ROOT / slot
    directory(slot_root, owned=True)
    lock = slot_root / ".attempt.lock"
    with os.fdopen(os.open(lock, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
            raise ValueError("invalid controller attempt lock")
        fcntl.flock(stream.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        controller = slot_root / "attempts" / attempt
        summary = json.loads(read_small(controller / "implementation/summary.json", 1 << 20))
        inputs = json.loads(read_small(controller / "controller-inputs.json"))
        lane = TREES / "errno-trials" / slot / attempt
        if (summary.get("run_id") != slot or type(summary.get("attempt")) is not int
                or summary["attempt"] != int(attempt) or summary.get("participant_started") is not True
                or summary.get("status") not in TERMINAL or inputs.get("worker") != str(lane / "control/worker")
                or not re.fullmatch(rb"-?[0-9]{1,3}\n",
                                    read_small(controller / "implementation/app-server.exit", 32))):
            raise ValueError("controller has not stopped this exact staged attempt")
        yield lane / "work"


def prepare_workspace(workspace, source, guard_lane):
    work = workspace / "work"
    control = workspace / "control"
    cargo = workspace / "cache/cargo"
    for path in (work, control, cargo):
        path.mkdir(mode=0o700, parents=True)
    # Initialize an empty local Git object store before any copied candidate
    # bytes exist. No candidate config, Git history or hooks are consulted.
    subprocess.run(["/usr/bin/git", "-c", "core.hooksPath=/dev/null", "init",
                    "--quiet", "--template=", "--initial-branch=build", str(work)],
                   env={**HOST_ENV, "HOME": str(control), "GIT_CONFIG_NOSYSTEM": "1",
                        "GIT_CONFIG_GLOBAL": "/dev/null"},
                   cwd=control, check=True)
    files = snapshot(source, work)
    (cargo / "config.toml").write_text(CARGO_CONFIG, encoding="ascii")
    config = control / "worker.json"
    write_json(config, {"inputs": str(INPUTS), "lane": str(workspace), "guard_state": str(CACHE),
                        "guard_lane": guard_lane, "linux_broker": None, "feedback_dir": None})
    config.chmod(0o600)
    return config, files


def package(policy, pending, output):
    generated = policy.cache / Path(KERNEL_ELF).relative_to("/cache")
    if generated.resolve(strict=True) != generated:
        raise ValueError("linked candidate ELF traverses a link")
    fd = os.open(generated, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    kernel, esp = (pending / name for name in FINAL_NAMES)
    with os.fdopen(fd, "rb") as source:
        info = os.fstat(source.fileno())
        # Cargo may legitimately hardlink this output to its deps/ artifact in
        # the same fresh cache. We always copy into a new evaluator inode.
        if not stat.S_ISREG(info.st_mode) or not 64 <= info.st_size <= MAX_ELF:
            raise ValueError("expected a bounded independent kernel ELF")
        header = source.read(64)
        if (len(header) != 64 or header[:7] != b"\x7fELF\x02\x01\x01"
                or struct.unpack_from("<HH", header, 16) != (2, 62)):
            raise ValueError("not a linked x86-64 kernel ELF")
        with kernel.open("xb") as dest:
            dest.write(header)
            shutil.copyfileobj(source, dest, 1024 * 1024)
    # No participant environment, command, entry point, config or hook runs
    # here. The kernel is data for the evaluator's official drive-mode packer.
    with (output / "pack.stdout").open("xb") as stdout, (output / "pack.stderr").open("xb") as stderr:
        code = subprocess.run(
            ["/usr/bin/bash", str(REPO / "tools/build/build-x86-uefi-esp.sh"),
             "--mode", "multiboot-drive", "--kernel", str(kernel), "--output", str(esp)],
            cwd=policy.control,
            env={**HOST_ENV, "PATH": "/usr/bin:/usr/sbin:/bin", "HOME": str(policy.control),
                 "TMPDIR": str(pending)},
            stdin=subprocess.DEVNULL, stdout=stdout, stderr=stderr, timeout=120,
        ).returncode
    write_bytes(output / "pack.exit", f"{code}\n".encode("ascii"))
    if code:
        raise ValueError(f"official ESP packaging exited {code}")
    validate_thekernel_esp_kernel(kernel, esp)
    kernel.chmod(0o400)
    esp.chmod(0o400)


def guarded_main(args):
    if os.environ.get("ROUND4_GUARD_PID") != str(os.getppid()):
        raise ValueError("requires the direct guarded, delegated scope")
    verify_scope(args.scope)
    output = args.output
    pending = args.pending
    status, reason = "infrastructure_error", "build setup did not complete"
    try:
        source = (nullcontext(args.dry_source) if args.dry_source is not None
                  else selected_source(args.slot, args.attempt))
        with source as root:
            config, files = prepare_workspace(args.workspace, root, os.environ["THEKERNEL_LOCAL_LANE"])
            policy = load_policy(config)
            with (output / "build.stderr").open("x", encoding="utf-8") as err, redirect_stderr(err):
                code, transcript = inner(policy, "build", args.scope)
            write_bytes(output / "build.stdout", result_frame(code, transcript))
            write_bytes(output / "build.exit", f"{code}\n".encode("ascii"))
            status, reason = classify_build(code, transcript, files)
            if status == "built":
                status = "infrastructure_error"
                package(policy, pending, output)
                status, reason = "ready", "sealed build and exact drive-mode ESP verified"
    except (OSError, ValueError, TypeError, RuntimeError, subprocess.SubprocessError) as exc:
        status, reason = "infrastructure_error", str(exc)
    write_json(output / "observed.json", {"status": status, "reason": reason})
    # Successful guard admission records the observation, including ordinary
    # build failure; CLI disposition is derived only after that guard exits.
    return 0


def run_guarded_build(args, output, artifacts):
    workspace_root = TREES / "evaluator-candidate-build"
    workspace_root.mkdir(mode=0o700, exist_ok=True)
    directory(workspace_root, owned=True, private=True)
    with tempfile.TemporaryDirectory(prefix="build-", dir=workspace_root) as raw_workspace, \
            tempfile.TemporaryDirectory(prefix=".pack-", dir=artifacts) as raw_pending:
        workspace, pending = Path(raw_workspace), Path(raw_pending)
        receipt = pending / ".accepted"
        scope = f"thekernel-participant-{os.getpid()}-{time.monotonic_ns()}.scope"
        runtime = f"/run/user/{os.getuid()}"
        env = {**HOST_ENV, "HOME": str(TREES.parent.parent), "THEKERNEL_STATE_DIR": str(CACHE),
               "THEKERNEL_LOCAL_LANE": "candidate-" + secrets.token_hex(6),
               "XDG_RUNTIME_DIR": runtime, "DBUS_SESSION_BUS_ADDRESS": f"unix:path={runtime}/bus"}
        command = [
            PYTHON, "-I", "-B", str(GUARD), "--budget-seconds", "1200", "--accept", str(receipt),
            SYSTEMD_RUN, "--user", "--scope", "--quiet", "--collect", "--unit", scope,
            *[f"--property={prop}" for prop in SCOPE_PROPERTIES],
            PYTHON, "-I", "-B", str(SCRIPT), "--slot", args.slot, "--attempt", args.attempt,
            "--scope", scope, "--workspace", str(workspace), "--pending", str(pending),
            "--output", str(output),
        ]
        if args.dry_source is not None:
            command.extend(("--dry-source", str(args.dry_source)))
        with (output / "guard.stdout").open("xb") as stdout, (output / "guard.stderr").open("xb") as stderr:
            status = subprocess.run(command, cwd=workspace, stdin=subprocess.DEVNULL,
                                    stdout=stdout, stderr=stderr, env=env).returncode
        write_bytes(output / "guard.exit", f"{status}\n".encode("ascii"))
        if status:
            return {"status": "timing_rejected" if status == 75 else "infrastructure_error",
                    "reason": f"sealed candidate build not admitted by timing guard (exit {status})"}
        receipt_data = read_small(receipt, 64)
        if receipt_data != ACCEPTED:
            raise ValueError("sealed candidate build lacked the timing guard receipt")
        write_bytes(output / ".accepted", receipt_data)

        observed = json.loads(read_small(output / "observed.json"))
        if (not isinstance(observed, dict) or observed.keys() != {"status", "reason"}
                or observed["status"] not in {"ready", "candidate_failure", "infrastructure_error"}
                or not isinstance(observed["reason"], str)):
            raise ValueError("untrusted guarded build observation")
        if observed["status"] == "ready":
            kernel, esp = (artifacts / name for name in FINAL_NAMES)
            for name in FINAL_NAMES:
                (pending / name).rename(artifacts / name)
            observed["artifact_inputs"] = {"kernel": str(kernel), "esp": str(esp)}
        return observed


def launch(args):
    mode = "candidate-build-dry" if args.dry_source is not None else "candidate-build"
    artifacts = CACHE / "round4" / mode / args.slot / args.attempt
    if args.dry_source is None:
        output = RESULT_ROOT / args.slot / "attempts" / args.attempt / "candidate-build"
        directory(output.parent, owned=True)
    else:
        output = RESULT_ROOT.parent / "continuation" / mode / args.slot / args.attempt
        output.parent.mkdir(mode=0o700, exist_ok=True, parents=True)
    if output.resolve() != output or artifacts.resolve() != artifacts:
        raise ValueError("redirected candidate output")
    output.mkdir(mode=0o700)
    try:
        artifacts.mkdir(mode=0o700, parents=True)
        observed = run_guarded_build(args, output, artifacts)
    except (OSError, ValueError, TypeError, RuntimeError, subprocess.SubprocessError) as exc:
        observed = {"status": "infrastructure_error", "reason": str(exc)}
    result = {"slot": args.slot, "attempt": args.attempt, **observed}
    write_json(output / "build-result.json", result)
    print(json.dumps(result, sort_keys=True))
    return {"ready": 0, "candidate_failure": 10, "timing_rejected": 75}.get(result["status"], 2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--slot", required=True)
    parser.add_argument("--attempt", required=True)
    parser.add_argument("--dry-source", type=Path)
    parser.add_argument("--scope", help=argparse.SUPPRESS)
    for arg in ("workspace", "pending", "output"):
        parser.add_argument("--" + arg, type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not SLOT.fullmatch(args.slot) or not ATTEMPT.fullmatch(args.attempt):
        parser.error("expected an opaque slot and a three-digit attempt")
    if args.dry_source is not None and args.dry_source != COMMON:
        parser.error("use the admitted neutral baseline only for the no-model dry")
    inner_inputs = (args.scope, args.workspace, args.pending, args.output)
    if any(inner_inputs) and not all(inner_inputs):
        parser.error("incomplete private guard invocation")
    try:
        os.umask(0o077)
        return guarded_main(args) if args.scope is not None else launch(args)
    except (OSError, ValueError, TypeError, RuntimeError, subprocess.SubprocessError) as exc:
        parser.exit(2, f"sealed candidate build: {exc}\n")


if __name__ == "__main__":
    raise SystemExit(main())
