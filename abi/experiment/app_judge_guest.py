"""Evaluator transport only; the stock application scripts run unchanged."""
import base64
from contextlib import ExitStack
import os
from pathlib import Path
import signal
import sys
import tempfile
import time

PREFIX = Path('/opt/round4-app-judge')
CASES = ('catalog-pipeline', 'active-release', 'handoff-queue', 'deferred-reload',
         'batch-accounting', 'poll-timer', 'watchdog-budget')
PROGRAM = ('/bin/busybox', 'sh', str(PREFIX / 'workload.sh'))
OBSERVER = PREFIX / 'app_route'


def launch(argv, stdin, stdout, stderr, setup):
    """Capture app streams without using pipe or duplicating descriptors."""
    capture_flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
    streams = ((stdin, os.O_RDONLY), (stdout, capture_flags), (stderr, capture_flags))
    with setup.open('xb') as log:
        if log.fileno() <= 2:
            raise RuntimeError('judge needs all console descriptors open')
        pid = os.fork()
        if pid == 0:
            try:
                os.setpgid(0, 0)
                for target, (path, flags) in enumerate(streams):
                    # Standard FDs stay reserved in the parent. In this
                    # single-threaded child open allocates the just-freed slot.
                    os.close(target)
                    if os.open(path, flags, 0o600) != target:
                        raise RuntimeError('cannot assign console capture descriptor')
                    os.set_inheritable(target, True)
                os.execv(argv[0], argv)
            except BaseException as error:
                os.write(log.fileno(), (str(error) + '\n').encode(errors='replace'))
                os._exit(126)
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        done, rc = os.waitpid(pid, os.WNOHANG)
        if done:
            return str(os.waitstatus_to_exitcode(rc))
        time.sleep(.025)
    # Every direct runner child sets up its own process group before exec.
    # Keep timeouts distinct from ordinary process dispositions.
    try:
        os.killpg(pid, signal.SIGKILL)
    except ProcessLookupError:
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    os.waitpid(pid, 0)
    return 'timeout'


def emit(case, key, value):
    print(f'APPJC {case} {key} {value}', flush=True)


def emit_file(case, key, path):
    # Bound console volume but never score a truncated capture.
    if not path.is_file():
        emit(case, key, 'missing')
    elif path.stat().st_size > 32_768:
        emit(case, key, 'oversize')
    else:
        emit(case, key, 'b64:' + base64.b64encode(path.read_bytes()).decode())


def main():
    binding = ' '.join(sys.argv[1:])
    if binding:
        print(f'APPJC_SUBJECT_BEGIN {binding}', flush=True)
    print('APPJC_PYTHON ' + sys.version.split()[0], flush=True)
    Path('/run').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='round4-app-judge.', dir='/run') as scratch:
        for case in CASES:
            row = Path(scratch) / case
            row.mkdir()
            for phase in ('native', 'route'):
                out, err, setup = (row / f'{phase}.{part}' for part in ('stdout', 'stderr', 'setup'))
                with ExitStack() as fixture:
                    current = ()
                    command = (*PROGRAM, case)
                    if case == 'active-release':
                        # Same deployment-style fixture and stock readlink
                        # invocation; only the shell's fixture setup is lifted.
                        root = Path(fixture.enter_context(tempfile.TemporaryDirectory(
                            prefix='app-release.', dir='/run')))
                        (root / 'releases').mkdir()
                        (root / 'releases/stable').write_bytes(b'stable\n')
                        (root / 'current').symlink_to('releases/stable')
                        current = (str(root / 'current'),)
                        command = ('/bin/busybox', 'readlink', *current)
                    if phase == 'route':
                        route = row / 'route.trace'
                        command = (str(OBSERVER), case, str(route), *current)
                    status = launch(command, '/dev/null', out, err, setup)
                for part, path in (('stdout', out), ('stderr', err), ('setup', setup)):
                    emit_file(case, f'{phase}.{part}', path)
                if phase == 'route':
                    emit_file(case, 'route.trace', route)
                emit(case, f'{phase}.exit', status)
            print(f'APPJC_END {case}', flush=True)
    print('APPJC_COMPLETE', flush=True)
    if binding:
        print(f'APPJC_SUBJECT_END {binding}', flush=True)


if __name__ == '__main__':
    main()
