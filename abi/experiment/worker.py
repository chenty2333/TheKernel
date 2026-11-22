"""Evaluator-side Bubblewrap worker for one participant tool request."""

import argparse
import ctypes
from dataclasses import dataclass
import json
import os
from pathlib import Path
import pwd
import re
import resource
import selectors
import signal
import stat
import struct
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[2]
GUARD = ROOT / "tools/dev/host_timing_guard.py"
BROKER = ROOT / "abi/experiment/linux_feedback.py"
RESULT_ROOT = Path("/home/ava/Documents/TheKernel/abi-results/round4/experiment")
SCRIPT = Path(__file__).resolve()
sys.path.insert(0, str(SCRIPT.parent))
from study_settings import BUDGETS


PYTHON = "/usr/bin/python3"
BWRAP = "/usr/bin/bwrap"
SYSTEMD_RUN = "/usr/bin/systemd-run"
INPUT = BUDGETS["input_bytes"]
# JSON can escape each source character; limit the encoded frame as well.
FRAME = 6 * INPUT + 256
OUTPUT = BUDGETS["worker_raw_output_bytes"]
RESULT_LIMIT = OUTPUT + len(b"exit=255\n")
RESULT_HEADER = re.compile(rb"exit=(0|[1-9][0-9]{0,2})")
ELF_LIMIT = 16 * 1024 * 1024
SANDBOX_READY = b"kernel-trial-sandbox-ready\n"
# A fixed, actually delegated cgroup bounds the complete action (including
# namespace creation, compiler descendants, and any trusted feedback guest).
SCOPE_PROPERTIES = ("TasksMax=128", "MemoryMax=8G", "MemorySwapMax=0", "CPUQuota=200%")
SCOPE_LIMITS = {"pids.max": "128", "memory.max": str(8 << 30), "memory.swap.max": "0",
                "cpu.max": "200000 100000"}
ENTRY = "/usr/bin/bash"
MOUNTPOINTS = ("work", "cache", "linux", "man", "tmp", "dev", "proc", "home", "root", "run", "sys")
PROC_DIRECTORIES = ("acpi", "bus", "driver", "fs", "irq", "pressure", "scsi", "sys", "sysvipc", "tty")
PROC_FILES = ("bootconfig", "cmdline", "config.gz", "crypto", "diskstats", "iomem", "ioports",
              "interrupts", "kallsyms", "kcore", "keys", "kmsg", "modules",
              "partitions", "schedstat", "slabinfo", "swaps", "sysrq-trigger",
              "timer_list", "vmallocinfo", "zoneinfo")
HOST_ENV = {"PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "LC_ALL": "C.UTF-8"}
SANDBOX_ENV = {
    "PATH": "/opt/toolchain/bin:/usr/bin:/bin",
    "LANG": "C.UTF-8",
    "LC_ALL": "C.UTF-8",
    "HOME": "/cache",
    "TMPDIR": "/tmp",
    "XDG_CACHE_HOME": "/cache/xdg",
    "CARGO_HOME": "/cache/cargo",
    "CARGO_TARGET_DIR": "/cache/target",
    "CARGO_NET_OFFLINE": "true",
    "CARGO_BUILD_JOBS": "1",
    "RUSTUP_HOME": "/opt/rustup",
    "MANPATH": "/man",
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_TERMINAL_PROMPT": "0",
    "GIT_AUTHOR_NAME": "Participant",
    "GIT_AUTHOR_EMAIL": "participant@example.invalid",
    "GIT_COMMITTER_NAME": "Participant",
    "GIT_COMMITTER_EMAIL": "participant@example.invalid",
}


class WorkerError(ValueError):
    pass


class TimingRejected(WorkerError):
    pass


@dataclass(frozen=True)
class Budget:
    sandbox_seconds: int
    cpu_seconds: int
    outer_seconds: int


ORDINARY_BUDGET = Budget(*(BUDGETS["ordinary_action"][name] for name in Budget.__annotations__))
BUILD_BUDGET = Budget(*(BUDGETS["build_action"][name] for name in Budget.__annotations__))
ACTION_BUDGETS = {"shell": ORDINARY_BUDGET, "linux": ORDINARY_BUDGET, "build": BUILD_BUDGET}


def result_frame(status, output):
    if type(status) is not int or not 0 <= status <= 255 or len(output) > OUTPUT:
        raise WorkerError("invalid subject result")
    return f"exit={status}\n".encode("ascii") + output


def parse_result(data):
    header, separator, output = data.partition(b"\n")
    match = RESULT_HEADER.fullmatch(header)
    if not separator or match is None or int(match[1]) > 255 or len(output) > OUTPUT:
        raise WorkerError("invalid subject result frame")
    return int(match[1]), output


def admitted_guard_result(status, output, diagnostics):
    # Before launching its trusted child the shared guard sometimes uses rc 1
    # plus its fixed diagnostic. The guarded child returns only 0, 75 or 125.
    if status == 75 or (status == 1 and diagnostics.startswith(b"deferred:")):
        raise TimingRejected("worker action was deferred or discarded by the timing guard")
    if status != 0:
        raise WorkerError("trusted worker chain failed")
    return parse_result(output)


@dataclass(frozen=True)
class Policy:
    runtime: Path
    linux: Path
    man: Path
    work: Path
    cache: Path
    control: Path
    state: Path
    lane: str
    broker: Path | None
    feedback: Path | None


def private_path(value):
    if not isinstance(value, str):
        raise WorkerError("invalid evaluator path")
    path = Path(value)
    if not path.is_absolute() or len(path.parts) < 4 or not path.is_relative_to("/home"):
        raise WorkerError("evaluator paths require a dedicated directory under /home")
    if path.resolve(strict=True) != path:
        raise WorkerError("evaluator paths must not traverse symlinks")
    return path


def directory(path, *, owned=False, private=False):
    mode = path.lstat()
    if not stat.S_ISDIR(mode.st_mode) or path.resolve(strict=True) != path:
        raise WorkerError("missing physical evaluator directory")
    if (owned or private) and mode.st_uid != os.getuid():
        raise WorkerError("writable roots must belong to the evaluator user")
    if private and mode.st_mode & 0o077:
        raise WorkerError("evaluator control directory is not private")
    return path


def overlaps(left, right):
    return left.is_relative_to(right) or right.is_relative_to(left)


def reject_input_mounts(roots):
    # ro-bind is recursive: never accidentally import a mounted subtree of
    # the staged image, source tree, or mutable participant directory.
    def unescape(raw):
        return re.sub(rb"\\([0-7]{3})", lambda m: bytes([int(m[1], 8)]), raw)

    for line in Path("/proc/self/mountinfo").read_bytes().splitlines():
        fields = line.split(b" ", 5)
        if len(fields) < 6:
            raise WorkerError("cannot determine mount boundaries")
        mount = Path(os.fsdecode(unescape(fields[4])))
        if any(mount.is_relative_to(root) for root in roots):
            raise WorkerError("staged participant inputs must not contain host mounts")


def executable(path):
    mode = path.stat()
    return stat.S_ISREG(mode.st_mode) and bool(mode.st_mode & 0o111)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise WorkerError("duplicate key in worker JSON")
        result[key] = value
    return result


def load_policy(config):
    config = private_path(str(config))
    metadata = config.lstat()
    if (not stat.S_ISREG(metadata.st_mode) or metadata.st_uid != os.getuid()
            or metadata.st_mode & 0o077 or metadata.st_size > 8192):
        raise WorkerError("worker policy should be an evaluator-only regular file")
    data = json.loads(config.read_text(encoding="utf-8"), object_pairs_hook=unique_object)
    if not isinstance(data, dict) or set(data) != {
        "inputs", "lane", "guard_state", "guard_lane", "linux_broker", "feedback_dir"
    }:
        raise WorkerError("wrong worker policy schema")
    inputs = directory(private_path(data["inputs"]))
    lane = directory(private_path(data["lane"]), owned=True, private=True)
    if overlaps(inputs, lane) or overlaps(inputs, ROOT) or overlaps(lane, ROOT):
        raise WorkerError("stage live repo, immutable inputs and participant lane separately")
    runtime, linux, man = (directory(inputs / name) for name in ("runtime", "linux", "man"))
    work = directory(lane / "work", owned=True)
    cache = directory(lane / "cache", owned=True)
    control = directory(lane / "control", private=True)
    state = directory(private_path(data["guard_state"]), owned=True)
    lock_lane = data["guard_lane"]
    if (not isinstance(lock_lane, str) or lock_lane == "default"
            or re.fullmatch(r"[a-z][a-z0-9_-]{0,31}", lock_lane) is None):
        raise WorkerError("worker policy requires an explicit named timing guard lane")
    visible = (runtime, linux, man, work, cache)
    if (config.parent != control
            or any(overlaps(p, state) for p in visible)
            or any(overlaps(p, control) for p in visible)):
        raise WorkerError("worker policy and timing guard state must not be participant mounts")
    git_dir = directory(work / ".git", owned=True)
    directory(git_dir / "objects", owned=True)
    for path in (git_dir / "commondir", git_dir / "gitdir",
                 git_dir / "objects/info/alternates", git_dir / "objects/info/http-alternates"):
        if os.path.lexists(path):
            raise WorkerError("participant repo must not link another Git object store")
    if os.path.lexists(linux / ".git"):
        raise WorkerError("Linux input must be a staged source export without history")
    makefile = linux / "Makefile"
    if makefile.is_symlink():
        raise WorkerError("Linux release manifest must not link elsewhere")
    with makefile.open(encoding="utf-8") as f:
        version = f.read(4096)
    for field, value in (("VERSION", "7"), ("PATCHLEVEL", "2"), ("SUBLEVEL", "3"), ("EXTRAVERSION", "")):
        if re.findall(rf"(?m)^{field}[ \t]*=[ \t]*(.*)$", version) != [value]:
            raise WorkerError("Linux input must be a staged Linux 7.2.3 source tree")
    for name in MOUNTPOINTS:
        directory(runtime / name)
        if next((runtime / name).iterdir(), None) is not None:
            raise WorkerError("curated runtime must have empty sandbox mountpoints")
    for command in (ENTRY, "/usr/bin/cc"):
        entry = (runtime / command.lstrip("/")).resolve(strict=True)
        if not entry.is_relative_to(runtime) or not executable(entry):
            raise WorkerError("missing curated command runtime")
    reject_input_mounts(visible)

    broker = None
    feedback = None
    if data["linux_broker"] is not None:
        broker = private_path(data["linux_broker"])
        bm = broker.lstat()
        if (broker != BROKER or any(overlaps(p, broker) for p in visible) or not executable(broker)
                or bm.st_uid != os.getuid() or bm.st_mode & 0o022):
            raise WorkerError("Linux broker must be a trusted, evaluator-owned executable")
        feedback = directory(private_path(data["feedback_dir"]), private=True)
        if (feedback == RESULT_ROOT or not feedback.is_relative_to(RESULT_ROOT)
                or any(overlaps(p, feedback) for p in visible)):
            raise WorkerError("Linux broker feedback requires a private evaluator-only output directory")
    elif data["feedback_dir"] is not None:
        raise WorkerError("Linux feedback destination requires a broker")
    return Policy(runtime, linux, man, work, cache, control, state, lock_lane, broker, feedback)


def request(stream):
    raw = stream.readline(FRAME + 1)
    if not raw.endswith(b"\n") or len(raw) > FRAME or stream.read(1):
        raise WorkerError("expected one bounded JSON request line")
    obj = json.loads(raw, object_pairs_hook=unique_object)
    if (not isinstance(obj, dict) or set(obj) != {"action", "body"}
            or not isinstance(obj["action"], str) or obj["action"] not in ACTION_BUDGETS
            or not isinstance(obj["body"], str)):
        raise WorkerError("invalid worker action")
    body = obj["body"].encode("utf-8")
    if obj["action"] == "build":
        if body:
            raise WorkerError("named build action takes no body")
        return "build", b""
    if not body.strip() or len(body) > INPUT or b"\0" in body:
        raise WorkerError("invalid worker body")
    return obj["action"], body


def sandbox(policy, work, cache, tmp, *, references):
    if os.stat(BWRAP).st_mode & (stat.S_ISUID | stat.S_ISGID):
        raise WorkerError("setuid/setgid Bubblewrap is not an admitted worker")
    command = [BWRAP, "--unshare-user", "--unshare-pid", "--unshare-net",
               "--unshare-ipc", "--unshare-uts", "--unshare-cgroup",
               "--disable-userns", "--assert-userns-disabled",
               "--die-with-parent", "--new-session", "--cap-drop", "ALL",
               "--uid", "65534", "--gid", "65534", "--hostname", "trial",
               "--clearenv", "--ro-bind", str(policy.runtime), "/",
               "--dev", "/dev", "--remount-ro", "/dev",
               "--proc", "/proc",
               "--bind", str(work), "/work", "--bind", str(cache), "/cache",
               "--bind", str(tmp), "/tmp", "--chdir", "/work"]
    # Keep the private process view needed by the toolchain, but cover
    # host-global interfaces not made private by a new procfs mount.
    for name in PROC_DIRECTORIES:
        if (Path("/proc") / name).is_dir():
            command.extend(("--tmpfs", "/proc/" + name, "--remount-ro", "/proc/" + name))
    for name in PROC_FILES:
        if os.path.lexists(Path("/proc") / name):
            command.extend(("--ro-bind", "/dev/null", "/proc/" + name))
    command.extend(("--remount-ro", "/proc"))
    if references:
        command.extend(("--ro-bind", str(policy.linux), "/linux", "--ro-bind", str(policy.man), "/man"))
    for key, value in SANDBOX_ENV.items():
        command.extend(("--setenv", key, value))
    return command


def limit_child(cpu_seconds=ORDINARY_BUDGET.cpu_seconds):
    for key, ceiling in ((resource.RLIMIT_CORE, 0), (resource.RLIMIT_FSIZE, 2 << 30),
                         (resource.RLIMIT_AS, 8 << 30), (resource.RLIMIT_NOFILE, 1024),
                         # This limit includes the evaluator UID's host
                         # threads before Bubblewrap enters its namespace.
                         (resource.RLIMIT_NPROC, 4096), (resource.RLIMIT_CPU, cpu_seconds)):
        _, hard = resource.getrlimit(key)
        if hard != resource.RLIM_INFINITY:
            ceiling = min(ceiling, hard)
        resource.setrlimit(key, (ceiling, ceiling))


def read_output(stream, maximum, deadline):
    """Read a bounded pipe before an absolute deadline."""
    output = bytearray()
    with selectors.DefaultSelector() as selector:
        selector.register(stream, selectors.EVENT_READ)
        while selector.select(max(0, deadline - time.monotonic())):
            if time.monotonic() >= deadline:
                break
            data = os.read(stream.fileno(), 4096)
            if not data:
                return bytes(output), None
            output.extend(data)
            if len(output) > maximum:
                return bytes(output[:maximum]), "output"
    return bytes(output), "time"


def reap_subject(proc, deadline):
    # Wait for Popen's own child before using waitpid(-1). Otherwise Popen
    # could lose the launcher status. Its orphaned descendants are now our
    # children, not the timing guard's.
    if proc.poll() is None:
        proc.kill()
        proc.wait(timeout=max(0, deadline - time.monotonic()))
    children = Path(f"/proc/self/task/{os.getpid()}/children")
    while True:
        try:
            pid, _ = os.waitpid(-1, os.WNOHANG)
        except ChildProcessError:
            # No child left to wait for, including adopted zombies.
            return
        if pid:
            continue
        if time.monotonic() >= deadline:
            raise WorkerError("sandbox descendants did not exit during cleanup")
        # Inspect only our children and signal their stable identities.
        # No other thread reaps these children, so they cannot be recycled
        # between the proc snapshot and pidfd_open.
        for entry in children.read_text(encoding="ascii").split():
            try:
                fd = os.pidfd_open(int(entry))
                try:
                    signal.pidfd_send_signal(fd, signal.SIGKILL)
                finally:
                    os.close(fd)
            except ProcessLookupError:
                continue
        # The kernel may adopt another generation after this snapshot.
        time.sleep(min(0.01, max(0, deadline - time.monotonic())))


def run_subject(command, script, *, stdin=None, budget=ORDINARY_BUDGET):
    # This is the inner trusted worker, with only one private subprocess
    # tree at a time. Bubblewrap's descendants can outlive the launcher
    # briefly while its PID namespace tears down. Keep them here until reaped.
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(36, 1, 0, 0, 0) != 0:  # PR_SET_CHILD_SUBREAPER
        raise OSError(ctypes.get_errno(), "cannot establish sandbox child reaping")
    # The fixed wrapper writes readiness before the participant can run.
    # Bubblewrap errors before or after entry travel on a different stderr.
    script = f"printf '%s\\n' {SANDBOX_READY.decode().strip()}; exec 2>&1; " + script
    with tempfile.TemporaryFile() as diagnostics:
        proc = subprocess.Popen(command + ["--", ENTRY, "--noprofile", "--norc", "-c", script],
                                stdin=stdin, stdout=subprocess.PIPE, stderr=diagnostics,
                                preexec_fn=lambda: limit_child(budget.cpu_seconds))
        started = time.monotonic()
        deadline = started + budget.sandbox_seconds
        try:
            output, stopped = read_output(proc.stdout, OUTPUT + len(SANDBOX_READY), deadline)
            if stopped is None:
                try:
                    proc.wait(timeout=max(0, deadline - time.monotonic()))
                except subprocess.TimeoutExpired:
                    stopped = "time"
        finally:
            proc.stdout.close()
            # No grace for active work after the subject deadline. The
            # outer guard still owns the existing deadline and timing veto.
            reap_subject(proc, min(started + budget.outer_seconds, time.monotonic() + 5))
        diagnostics.seek(0)
        details = diagnostics.read(4096)
        if details:
            sys.stderr.buffer.write(b"Bubblewrap diagnostics:\n" + details)
            sys.stderr.buffer.flush()
        if details or not output.startswith(SANDBOX_READY):
            raise WorkerError("sandbox did not admit a subject")
    if stopped == "output":
        return 122, b"subject exceeded its visible output limit\n"
    if stopped == "time":
        return 124, b"subject exceeded its time limit\n"
    if not 0 <= proc.returncode <= 255:
        raise WorkerError("sandbox did not report a subject exit")
    return proc.returncode, output[len(SANDBOX_READY):]


def admitted_elf(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    with os.fdopen(fd, "rb") as f:
        info = os.fstat(f.fileno())
        if not stat.S_ISREG(info.st_mode) or not 64 <= info.st_size <= ELF_LIMIT:
            raise WorkerError("compiler did not produce a bounded ELF")
        data = f.read(ELF_LIMIT + 1)
    if (len(data) != info.st_size or data[:7] != b"\x7fELF\x02\x01\x01"
            or struct.unpack_from("<HH", data, 16) not in ((2, 62), (3, 62))):
        raise WorkerError("compiler did not produce a native x86-64 ELF")
    offset = struct.unpack_from("<Q", data, 32)[0]
    phsize, count = struct.unpack_from("<HH", data, 54)
    if (phsize != 56 or not 0 < count < 128 or not 64 <= offset <= len(data) - phsize * count
            or any(struct.unpack_from("<I", data, offset + phsize * n)[0] == 3 for n in range(count))):
        raise WorkerError("Linux feedback requires a bounded static ELF without PT_INTERP")
    return data


def verify_scope(expected):
    if expected is None or re.fullmatch(r"thekernel-participant-[1-9][0-9]*-[1-9][0-9]*\.scope",
                                        expected) is None:
        raise WorkerError("worker action is missing its evaluator resource scope")
    hierarchy = Path("/proc/self/cgroup").read_text(encoding="ascii").splitlines()
    if len(hierarchy) != 1 or not hierarchy[0].startswith("0::/"):
        raise WorkerError("worker requires unified delegated cgroup controls")
    scope = Path(hierarchy[0][3:])
    uid = os.getuid()
    user_scope = Path(f"/user.slice/user-{uid}.slice/user@{uid}.service")
    if not scope.is_relative_to(user_scope) or scope.name != expected:
        raise WorkerError("worker action is outside its evaluator resource scope")
    control = Path("/sys/fs/cgroup") / scope.relative_to("/")
    if any((control / name).read_text(encoding="ascii").strip() != value
           for name, value in SCOPE_LIMITS.items()):
        raise WorkerError("worker resource scope limits were not applied")


def inner(policy, action, scope):
    if os.environ.get("ROUND4_GUARD_PID") != str(os.getppid()):
        raise WorkerError("worker action started without its private timing guard")
    verify_scope(scope)
    with tempfile.TemporaryDirectory(prefix="action-", dir=policy.control) as temporary:
        scratch = Path(temporary)
        tmp = scratch / "tmp"
        tmp.mkdir()
        if action == "shell":
            command = sandbox(policy, policy.work, policy.cache, tmp, references=True)
            return run_subject(command, f"exec {ENTRY} --noprofile --norc -s")
        if action == "build":
            if sys.stdin.buffer.read(1):
                raise WorkerError("named build action takes no body")
            # Python -I intentionally omits the script directory. This one
            # sibling module is evaluator-owned and never a participant mount.
            sys.path.insert(0, str(SCRIPT.parent))
            from kernel_build import BUILD_COMMAND

            command = sandbox(policy, policy.work, policy.cache, tmp, references=False)
            return run_subject(command, BUILD_COMMAND, stdin=subprocess.DEVNULL,
                               budget=ACTION_BUDGETS[action])
        if policy.broker is None:
            raise WorkerError("Linux guest feedback is not configured for this worker")
        body = sys.stdin.buffer.read(INPUT + 1)
        if not body or len(body) > INPUT:
            raise WorkerError("invalid Linux program")
        work, cache = scratch / "source", scratch / "cache"
        work.mkdir()
        cache.mkdir()
        (work / "probe.c").write_bytes(body)
        command = sandbox(policy, work, cache, tmp, references=False)
        status, output = run_subject(command, "exec /usr/bin/cc -std=c11 -static -O1 /work/probe.c -o /work/probe",
                                     stdin=subprocess.DEVNULL)
        if status in (126, 127):
            raise WorkerError("curated native compiler could not start")
        if status:
            return status, output
        binary = admitted_elf(work / "probe")
        observed = subprocess.run([str(policy.broker), "--worker-frame"], input=binary, check=False,
                                  stdout=subprocess.PIPE, cwd=policy.control,
                                  env={**HOST_ENV, "ROUND4_GUARD_PID": os.environ["ROUND4_GUARD_PID"],
                                       "THEKERNEL_LOCAL_LANE": policy.lane,
                                       "THEKERNEL_FEEDBACK_DIR": str(policy.feedback)})
        if observed.returncode == 75:
            raise TimingRejected("Linux feedback was discarded by the timing guard")
        if observed.returncode != 0:
            raise WorkerError("Linux feedback did not produce an admitted observation")
        return parse_result(observed.stdout)


def parent_death(parent):
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(1, signal.SIGTERM, 0, 0, 0) != 0 or os.getppid() != parent:
        os._exit(125)


def stop_guard(proc):
    if proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=8)
    except subprocess.TimeoutExpired:
        # Do not replace the guard's private descendant teardown with a
        # group SIGKILL (its child launched a distinct session).
        pass


def guarded(policy, config, action, body):
    # Work is always potentially a build/test. The shell, named build and
    # entire compile -> broker chain take the existing guarded runtime lock.
    parent = os.getpid()
    name = f"thekernel-participant-{parent}-{time.monotonic_ns()}.scope"
    argv = [PYTHON, "-I", "-B", str(GUARD), SYSTEMD_RUN, "--user", "--scope", "--quiet", "--collect",
            "--unit", name, *[f"--property={prop}" for prop in SCOPE_PROPERTIES], PYTHON, "-I", "-B",
            str(SCRIPT), "--config", str(config), "--inner", action, "--scope", name]
    runtime = f"/run/user/{os.getuid()}"
    env = {**HOST_ENV, "HOME": pwd.getpwuid(os.getuid()).pw_dir, "THEKERNEL_STATE_DIR": str(policy.state),
           "THEKERNEL_LOCAL_LANE": policy.lane, "THEKERNEL_JOB_SECONDS": str(ACTION_BUDGETS[action].outer_seconds),
           "XDG_RUNTIME_DIR": runtime,
           "DBUS_SESSION_BUS_ADDRESS": f"unix:path={runtime}/bus"}
    if action == "linux" and policy.broker is None:
        raise WorkerError("Linux guest feedback is not configured for this worker")
    with (tempfile.TemporaryFile(dir=policy.control) as stdin,
          tempfile.TemporaryFile(dir=policy.control) as diagnostics):
        stdin.write(body)
        stdin.flush()
        with open(f"/proc/self/fd/{stdin.fileno()}", "rb") as readonly:
            proc = subprocess.Popen(argv, env=env, stdin=readonly, stdout=subprocess.PIPE,
                                    stderr=diagnostics, cwd=policy.control,
                                    start_new_session=True, preexec_fn=lambda: parent_death(parent))
        deadline = time.monotonic() + ACTION_BUDGETS[action].outer_seconds
        try:
            output, stopped = read_output(proc.stdout, RESULT_LIMIT, deadline)
            if stopped is not None:
                raise WorkerError("trusted worker chain exceeded its time or output limit")
            result = proc.wait(timeout=max(0, deadline - time.monotonic()))
            diagnostics.seek(0)
            details = diagnostics.read(4096)
            if details:
                sys.stderr.buffer.write(details)
                sys.stderr.buffer.flush()
            return admitted_guard_result(result, output, details)
        finally:
            proc.stdout.close()
            stop_guard(proc)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", type=Path, required=True, help="immutable evaluator-only lane policy")
    parser.add_argument("--inner", choices=ACTION_BUDGETS, help=argparse.SUPPRESS)
    parser.add_argument("--scope", help=argparse.SUPPRESS)
    args = parser.parse_args()
    try:
        if os.getuid() == 0 or os.getuid() != os.geteuid():
            raise WorkerError("worker requires an ordinary rootless evaluator account")
        policy = load_policy(args.config)
        if args.inner:
            status, output = inner(policy, args.inner, args.scope)
        else:
            if args.scope is not None:
                raise WorkerError("unexpected evaluator resource scope")
            action, body = request(sys.stdin.buffer)
            status, output = guarded(policy, args.config, action, body)
        sys.stdout.buffer.write(result_frame(status, output))
        sys.stdout.buffer.flush()
        return 0
    except TimingRejected as e:
        print(str(e), file=sys.stderr, flush=True)
        return 75
    except WorkerError as e:
        print(str(e), file=sys.stderr, flush=True)
    except (ImportError, OSError, ValueError, subprocess.SubprocessError):
        print("worker could not admit or complete the request", file=sys.stderr, flush=True)
    return 125


if __name__ == "__main__":
    raise SystemExit(main())
