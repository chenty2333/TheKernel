"""Native guest launch transport; never executes an upstream suite file."""

import json
import os
from pathlib import Path
import pwd
import signal
import sys
import time

ROOT = Path('/mnt/ltp-private')
INPUT = Path('/mnt/ltp-input')
RAW = ROOT / 'raw'
TEMP = ROOT / 'run-tmp'
UID = GID = 65534
CASE_ENV = {'PATH': '/usr/bin:/bin', 'HOME': '/var/empty', 'LC_ALL': 'C',
            'TMPDIR': str(TEMP), 'LTPROOT': str(INPUT), 'LTP_COLORIZE_OUTPUT': 'n'}


def reap(pid, timed):
    if not timed:
        return os.waitpid(pid, 0)[1], False
    deadline = time.monotonic() + 45
    signalled = False
    for sig, grace in ((signal.SIGTERM, 5), (signal.SIGKILL, 0)):
        while True:
            done, status = os.waitpid(pid, os.WNOHANG)
            if done:
                return status, signalled
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                break
            time.sleep(min(remaining, .025))
        try:
            os.kill(pid, sig)
            signalled = True
        except ProcessLookupError:
            pass
        deadline = time.monotonic() + grace
    return os.waitpid(pid, 0)[1], signalled


def launch(argv, *, streams=(), nobody=False, timed=False):
    with (ROOT / 'exec-setup').open('w+b') as setup:
        if setup.fileno() <= 2:
            raise RuntimeError('standard descriptors must be open')
        pid = os.fork()
        if pid == 0:
            try:
                for slot, path, flags in streams:
                    os.close(slot)
                    if os.open(path, flags, 0o600) != slot:
                        raise RuntimeError(f'could not open exact standard descriptor {slot}')
                    os.set_inheritable(slot, True)
                if nobody:
                    os.initgroups('nobody', GID)
                    os.setgid(GID)
                    os.setuid(UID)
                    os.chdir(TEMP)
                signal.signal(signal.SIGPIPE, signal.SIG_DFL)
                os.execve(argv[0], argv, CASE_ENV if nobody else os.environ)
            except BaseException as error:
                os.write(setup.fileno(), str(error).encode('ascii', 'backslashreplace')[:512])
                os._exit(126)
        status, stopped = reap(pid, timed)
        setup.seek(0)
        diagnostic = setup.read(512)
        if diagnostic:
            raise RuntimeError(f'{argv[0]}: {diagnostic!r}')
    code = os.waitstatus_to_exitcode(status)
    return (code if code >= 0 else 128 - code), stopped


def busybox(*args, **kwargs):
    rc, _ = launch(('/bin/busybox', *args), **kwargs)
    if rc:
        raise RuntimeError(f'busybox {args[0]} failed in setup: {rc}')


def account():
    for name, row in (
        ('passwd', 'nobody:!:65534:65534:ltp runner:/var/empty:/bin/sh\n'),
        ('group', 'nobody:!:65534:\n'),
    ):
        database = Path('/etc') / name
        if not any(line.startswith('nobody:') for line in database.read_text().splitlines()):
            with database.open('a') as f:
                f.write(row)
    user = pwd.getpwnam('nobody')
    if (user.pw_uid, user.pw_gid) != (UID, GID):
        raise RuntimeError('nonstandard guest account')
    os.chown(TEMP, UID, GID)
    TEMP.chmod(0o700)


def main():
    os.umask(0o077)
    os.environ['LC_ALL'] = 'C'
    for path in (INPUT, RAW, TEMP):
        path.mkdir(parents=True, exist_ok=True)
    for path in (Path('/mnt'), ROOT, INPUT):
        path.chmod(0o755)
    busybox('mount', '-t', 'ext4', '-o', 'ro', '/dev/vdb', str(INPUT))
    if (INPUT / '.continuation-ltp').read_bytes() != b'20260529 screened direct-v1\n':
        raise RuntimeError('wrong screened disk')
    plan = json.loads((INPUT / 'manifest.json').read_text())
    account()
    for row in plan['cases']:
        busybox('test', '-x', str(INPUT / 'bin' / row['command']), nobody=True)
    write = os.O_WRONLY | os.O_CREAT | os.O_EXCL
    busybox('uname', '-a', streams=((1, RAW / 'kernel-uname', write),))
    with (RAW / 'case-timing.tsv').open('x', buffering=1) as timing:
        timing.write('case_name\tduration_seconds\tdeadline_signal\n')
        print('LTP_REVIEWED_CASES_BEGIN', flush=True)
        for row in plan['cases']:
            name = row['name']
            executable = str(INPUT / 'bin' / row['command'])
            start = time.monotonic()
            rc, stopped = launch((executable, *row['arguments']), nobody=True, timed=True, streams=(
                (0, '/dev/null', os.O_RDONLY),
                (1, RAW / f'{name}.stdout', write),
                (2, RAW / f'{name}.stderr', write),
            ))
            timing.write(f'{name}\t{time.monotonic()-start:.6f}\t{int(stopped)}\n')
            (RAW / f'{name}.exit').write_text(f'{rc}\n')
            print(f'LTP_REVIEWED_CASE_DONE {name} {rc}', flush=True)
    os.chdir('/')
    busybox('umount', str(INPUT))
    os.sync()
    print('LTP_REVIEWED_COMPLETE', flush=True)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print(f'LTP_REVIEWED_SETUP_BLOCKED {str(error)[:768]}', file=sys.stderr, flush=True)
        sys.exit(2)
