"""Stop only this invocation's private work when the OS/12 timing owner becomes live.

Before the shared timing directory is provisioned, use the original conservative
QEMU/experiment discovery. Never create, rewrite, delete or lock the OS marker.
"""
import ctypes
import fcntl
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time

OS_PROJECTS = Path.home() / 'Desktop/OS'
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
            raw = f.read(64)
    except FileNotFoundError:
        # If the *directory* disappeared too, switch back to discovery.
        return (True, None) if directory.is_dir() else (False, None)
    except OSError as e:
        return True, f'timing marker unreadable: {e}'
    value = raw.strip()
    if len(raw) == 64 or not re.fullmatch(rb'[0-9]{1,10}', value) or not 0 < int(value) < 2**31:
        return True, 'waiting for a valid OS12 timing PID'
    pid = int(value)
    return True, f'OS12 timed window pid={pid}' if live_pid(pid) else None


def admission(directory=None, *, found=None, owned_root=None):
    directory = directory if directory is not None else Path.home() / '.cache/host-timing'
    provisioned, reason = timing_owner(directory)
    if provisioned:
        return reason
    found = processes() if found is None else found
    own = descendants(found, owned_root) if owned_root is not None else frozenset()
    legacy = conflict(found, own)
    # The OS side can provision the directory while discovery is in flight.
    # Don't stop for an unrelated VM after handover to the marker.
    if legacy is not None:
        provisioned, reason = timing_owner(directory)
        if provisioned:
            return reason
    return legacy


def refuse_if_busy():
    if (why := admission()) is not None:
        raise SystemExit(f'deferred: {why}')


def interrupted(*_):
    global _INTERRUPTED
    _INTERRUPTED = True


def stop_private(child, initial):
    # Descendants, including a QEMU with its own session, are ours by
    # ancestry. Use pidfds and start-time checks; never signal other guests.
    owned = []
    for pid in descendants(initial, os.getpid()) - {os.getpid()}:
        if pid not in initial:
            continue
        try:
            fd = os.pidfd_open(pid)
            if processes_fast(pid) == initial[pid][2]:
                owned.append(fd)
            else:
                os.close(fd)
        except ProcessLookupError:
            continue
    try:
        for fd in owned:
            try:
                signal.pidfd_send_signal(fd, signal.SIGTERM)
            except ProcessLookupError:
                pass
        try:
            child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass
        for fd in owned:
            try:
                signal.pidfd_send_signal(fd, signal.SIGKILL)
            except ProcessLookupError:
                pass
        child.wait()
    finally:
        for fd in owned:
            os.close(fd)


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
    receipt = None
    if len(argv) >= 3 and argv[0] == '--accept':
        receipt = Path(argv[1]).resolve()
        argv = argv[2:]
        if not receipt.is_relative_to(state_dir) or receipt.exists():
            raise SystemExit('acceptance path must be new and private to round4')
    if not argv:
        raise SystemExit('usage: guard.py --status | [--accept NEW_PATH] COMMAND ...')
    with (state_dir / '.runtime.lock').open('a') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit('deferred: another guarded round4 command is active')
        refuse_if_busy()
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
                why = admission(owned_root=os.getpid())
                if why or _INTERRUPTED:
                    print(f'discard run: {why or "guard interrupted"}', file=sys.stderr, flush=True)
                    stop_private(child, processes())
                    return 75
                time.sleep(max(0, POLL_INTERVAL - (time.monotonic() - started)))
            remaining = processes()
            if descendants(remaining, os.getpid()) != {os.getpid()}:
                print('discard run: command left private descendants', file=sys.stderr, flush=True)
                stop_private(child, remaining)
                return 75
            why = admission(found=remaining, owned_root=os.getpid())
            if why or _INTERRUPTED:
                print(f'discard run: {why or "guard interrupted"} detected at completion', file=sys.stderr, flush=True)
                return 75
            if child.returncode == 0 and receipt is not None:
                with receipt.open('x') as complete:
                    complete.write('completed without a detected overlap\n')
            return child.returncode
        finally:
            remaining = processes()
            if child.poll() is None or descendants(remaining, os.getpid()) != {os.getpid()}:
                stop_private(child, remaining)


if __name__ == '__main__':
    raise SystemExit(main())
