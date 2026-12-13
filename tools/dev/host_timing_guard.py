"""Stop only this invocation's private work when the OS/12 timing owner becomes live.

Before the shared timing directory is provisioned, use the original conservative
QEMU/experiment discovery. Never create, rewrite, delete or lock the OS marker.
"""
import ctypes
from datetime import datetime, timedelta, timezone
import fcntl
import os
import pwd
from pathlib import Path
import re
import signal
import subprocess
import sys
import time

HOST_HOME = Path(pwd.getpwuid(os.getuid()).pw_dir)
TIMING_DIRECTORY = HOST_HOME / '.cache/host-timing'
OS_PROJECTS = HOST_HOME / 'Desktop/OS'
OS_GUEST = re.compile(rb'os[0-9]{2}-', re.I)
BENCH = re.compile(rb'(?:bench/|after-original\.sh|wall\.lock|\.cache/os[0-9]{2}-)')
_INTERRUPTED = False


def processes():
    found = {}
    for proc in Path('/proc').glob('[0-9]*'):
        try:
            status = (proc / 'stat').read_text(errors='replace')
            comm, fields = status.rsplit(')', 1)
            pid, ppid, age = int(proc.name), int(fields.split()[1]), int(fields.split()[19])
            args = (proc / 'cmdline').read_bytes()
            found[pid] = proc, ppid, age, comm.split('(', 1)[1], args
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue
    return found


def descendants(found, root):
    owned = {root}
    while True:
        more = {pid for pid, (_, ppid, _, _, _) in found.items() if ppid in owned}
        if more <= owned:
            return owned
        owned |= more


def conflict(found, own=frozenset()):
    for pid, (proc, _, _, comm, args) in found.items():
        if pid in own or pid == os.getpid():
            continue
        executable = args.split(b'\0', 1)[0].rsplit(b'/', 1)[-1]
        if comm.startswith('qemu-system') or executable.startswith(b'qemu-system-') or executable in (b'qemu-kvm',):
            if OS_GUEST.search(args):
                return f'protected OS VM pid={pid}'
            return f'another QEMU pid={pid}'
        try:
            cwd = (proc / 'cwd').readlink()
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue
        if cwd.is_relative_to(OS_PROJECTS) and BENCH.search(args):
            return f'protected OS benchmark/orchestrator pid={pid} cwd={cwd}'
    return None


POLL_INTERVAL = 0.1


JST = timezone(timedelta(hours=9))
# Reserve the last two minutes for killing/reaping any late descendants.
HAND_BACK_SECONDS = 120


def available_seconds(now=None):
    """Seconds in this daytime slice; never borrow time from tomorrow."""
    now = (now or datetime.now(JST)).astimezone(JST)
    if not 10 <= now.hour < 22:
        return 0
    close = now.replace(hour=22, minute=0, second=0, microsecond=0)
    return max(0, int((close - now).total_seconds()) - HAND_BACK_SECONDS)


def shift_reason(seconds=1, now=None):
    return None if available_seconds(now) >= seconds else "insufficient time in 10:00-22:00 JST slice"


def live_pid(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    try:
        state = Path(f'/proc/{pid}/stat').read_bytes().rsplit(b')', 1)[1].split()[0]
    except FileNotFoundError:
        return False
    except (PermissionError, IndexError):
        return True
    return state not in {b'Z', b'X', b'x'}


def timing_owner(directory):
    """Return (protocol is provisioned, reason to wait or None)."""
    try:
        directory.stat()
    except FileNotFoundError:
        return False, None
    except OSError as e:
        return True, f'timing directory unreadable: {e}'
    try:
        # Small bounded read; a torn/malformed marker is indeterminate, not
        # permission to start. We never attempt to repair the owner's file.
        with (directory / 'os12.pid').open('rb') as f:
            raw = f.readline(32)  # the owner may append opened_at/batch metadata
    except FileNotFoundError:
        # If the *directory* disappeared too, switch back to discovery.
        return (True, None) if directory.is_dir() else (False, None)
    except OSError as e:
        return True, f'timing marker unreadable: {e}'
    value = raw.strip()
    if len(raw) == 32 or not re.fullmatch(rb'[0-9]{1,10}', value) or not 0 < int(value) < 2**31:
        return True, 'waiting for a valid OS12 timing PID'
    pid = int(value)
    return True, f'OS12 timed window pid={pid}' if live_pid(pid) else None


def admission(directory=None, *, found=None, owned_root=None):
    if reason := shift_reason():
        return reason
    directory = directory if directory is not None else TIMING_DIRECTORY
    provisioned, reason = timing_owner(directory)
    if provisioned:
        return reason
    found = processes() if found is None else found
    own = descendants(found, owned_root) if owned_root is not None else frozenset()
    legacy = conflict(found, own)
    # The OS side can provision the directory while discovery is in flight.
    # Recheck even after a clear scan: a new timing window, as well as a
    # newly irrelevant legacy conflict, takes precedence over that snapshot.
    provisioned, reason = timing_owner(directory)
    return reason if provisioned else legacy


def refuse_if_busy():
    if (why := admission()) is not None:
        raise SystemExit(f'deferred: {why}')


def interrupted(*_):
    global _INTERRUPTED
    _INTERRUPTED = True


def reap_exited_descendants():
    """Reap adopted children and return whether none remain waitable."""
    while True:
        try:
            pid, _ = os.waitpid(-1, os.WNOHANG)
        except ChildProcessError:
            return True
        if pid == 0:
            return False


def signal_private(found, sig):
    # Descendants, including a QEMU with its own session, are ours by
    # ancestry. Use pidfds and start-time checks; never signal other guests.
    root = os.getpid()
    for pid in descendants(found, root) - {root}:
        if pid not in found:
            continue
        try:
            fd = os.pidfd_open(pid)
        except ProcessLookupError:
            continue
        try:
            if processes_fast(pid) == found[pid][2]:
                signal.pidfd_send_signal(fd, sig)
        except ProcessLookupError:
            pass
        finally:
            os.close(fd)


def stop_private(child, initial, *, graceful=True):
    root = os.getpid()
    if graceful and admission(owned_root=root) is None:
        signal_private(initial, signal.SIGTERM)
        end = time.monotonic() + 5
        while child.poll() is None and time.monotonic() < end:
            # A timing owner can appear during an unrelated shutdown as well.
            # Once active, do not spend the rest of the TERM grace on our work.
            if admission(owned_root=root) is not None:
                break
            try:
                child.wait(timeout=max(0, min(POLL_INTERVAL, end - time.monotonic())))
            except subprocess.TimeoutExpired:
                continue
    else:
        signal_private(initial, signal.SIGKILL)

    deadline = time.monotonic() + 5
    while True:
        # Popen must reap its own leader before waitpid(-1) is used for
        # adopted children. Re-snapshot and kill late descendants: a TERM
        # handler can fork after the first snapshot, and adoption can race it.
        no_waitable = child.poll() is not None and reap_exited_descendants()
        remaining = processes()
        if no_waitable and descendants(remaining, root) == {root}:
            return
        signal_private(remaining, signal.SIGKILL)
        left = deadline - time.monotonic()
        if left <= 0:
            raise SystemExit('discard run: private descendants did not exit after SIGKILL')
        time.sleep(min(POLL_INTERVAL, left))


def processes_fast(pid):
    try:
        return int(Path(f'/proc/{pid}/stat').read_text(errors='replace').rsplit(')', 1)[1].split()[19])
    except (FileNotFoundError, ProcessLookupError):
        return None


def main(state_dir=None):
    if len(sys.argv) == 2 and sys.argv[1] == '--status':
        refuse_if_busy()
        print('OS/12 timing policy permits this action.')
        return 0
    if state_dir is None:
        configured = os.environ.get('THEKERNEL_STATE_DIR')
        if not configured:
            raise SystemExit('Set THEKERNEL_STATE_DIR to the private worktree cache directory.')
        state_dir = Path(configured) / 'round4'
    state_dir = state_dir.resolve()
    state_dir.mkdir(parents=True, exist_ok=True)
    argv = sys.argv[1:]
    if argv[:1] == ['--wait']:
        print("deferred: host-side waiting has been disabled; invoke only after handoff", file=sys.stderr)
        return 75
    if len(argv) >= 2 and argv[0] == '--budget-seconds':
        budget_text, argv = argv[1], argv[2:]
    else:
        budget_text = os.environ.get('THEKERNEL_JOB_SECONDS', '')
    if not re.fullmatch(r'[1-9][0-9]{0,4}', budget_text) or int(budget_text) > 12 * 3600:
        raise SystemExit("set --budget-seconds or THEKERNEL_JOB_SECONDS to the realistic whole-job bound")
    budget = int(budget_text)
    receipt = None
    if len(argv) >= 3 and argv[0] == '--accept':
        receipt = Path(argv[1]).resolve()
        argv = argv[2:]
        if not receipt.is_relative_to(state_dir) or receipt.exists():
            raise SystemExit('acceptance path must be new and private to round4')
    if not argv:
        raise SystemExit('usage: guard.py --status | --budget-seconds N [--accept NEW_PATH] COMMAND ...')
    # Independent trials/targets use distinct private outputs. Equal lane
    # names still protect one set of mutable inputs against concurrent writers;
    # this mutex is unrelated to OS/12 admission.
    lane = os.environ.get('THEKERNEL_LOCAL_LANE', 'default')
    if not re.fullmatch(r'[a-z][a-z0-9_-]{0,31}', lane):
        raise SystemExit('invalid private workload lane')
    lock_name = '.runtime.lock' if lane == 'default' else f'.runtime.{lane}.lock'
    with (state_dir / lock_name).open('a') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit('deferred: another guarded round4 command is active')
        if why := (shift_reason(budget) or admission()):
            print(f'deferred: {why}; no child started', file=sys.stderr, flush=True)
            return 75
        expires = time.monotonic() + budget
        for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
            signal.signal(sig, interrupted)
        # Adopt orphaned private descendants so a failed runner cannot leave a
        # detached guest or subprocess after the guard exits.
        libc = ctypes.CDLL(None, use_errno=True)
        if libc.prctl(36, 1, 0, 0, 0) != 0:  # PR_SET_CHILD_SUBREAPER
            raise OSError(ctypes.get_errno(), 'cannot establish private child reaping')
        env = dict(os.environ, ROUND4_GUARD_PID=str(os.getpid()), PYTHONDONTWRITEBYTECODE='1')
        child = subprocess.Popen(argv, start_new_session=True, env=env)
        try:
            while child.poll() is None:
                started = time.monotonic()
                why = admission(owned_root=os.getpid()) or (
                    "declared work budget expired" if started >= expires else None)
                if why or _INTERRUPTED:
                    print(f'discard run: {why or "guard interrupted"}', file=sys.stderr, flush=True)
                    stop_private(child, processes(), graceful=why is None)
                    return 75
                # Wake immediately on child exit, but still check the host marker
                # at least once per interval during a long-running command.
                wake = min(expires, started + POLL_INTERVAL)
                try:
                    child.wait(timeout=max(0, wake - time.monotonic()))
                except subprocess.TimeoutExpired:
                    continue
            no_waitable = reap_exited_descendants()
            remaining = processes()
            if not no_waitable or descendants(remaining, os.getpid()) != {os.getpid()}:
                # Reparenting/exit may race the snapshot. A zombie does not
                # run; still refuse an actually surviving private process.
                no_waitable = reap_exited_descendants()
                remaining = processes()
            if not no_waitable or descendants(remaining, os.getpid()) != {os.getpid()}:
                print('discard run: command left private descendants', file=sys.stderr, flush=True)
                stop_private(child, remaining)
                return 75
            why = admission(found=remaining, owned_root=os.getpid()) or (
                "declared work budget expired" if time.monotonic() >= expires else None)
            if why or _INTERRUPTED:
                print(f'discard run: {why or "guard interrupted"} detected at completion', file=sys.stderr, flush=True)
                return 75
            if child.returncode == 0 and receipt is not None:
                with receipt.open('x') as complete:
                    complete.write('completed without a detected overlap\n')
            return child.returncode
        finally:
            remaining = processes()
            if (child.poll() is None or not reap_exited_descendants()
                    or descendants(remaining, os.getpid()) != {os.getpid()}):
                stop_private(child, remaining)


if __name__ == '__main__':
    raise SystemExit(main())
