"""Native, private-guest adapter for one separated ownership profile."""

import json
import os
from pathlib import Path
import sys
import time

from guest_reviewed import ROOT, INPUT, RAW, TEMP, account, busybox, launch

CARRIER = '/ltp-carrier/busybox'
PREFLIGHT = '/ltp-carrier/preflight.sh'


def setup(profile):
    if profile not in ('root', 'nobody'):
        raise ValueError('expected the frozen root or nobody profile')
    os.umask(0o077)
    os.environ['LC_ALL'] = 'C'
    for path in (INPUT, RAW, TEMP):
        path.mkdir(parents=True, exist_ok=True)
    for path in (Path('/mnt'), ROOT, INPUT):
        path.chmod(0o755)
    busybox('mount', '-t', 'ext4', '-o', 'ro', '/dev/vdb', str(INPUT))
    manifest = json.loads((INPUT / 'manifest.json').read_text())
    if ((INPUT / '.continuation-ltp').read_bytes() != b'20260529 screened direct-v1\n'
            or manifest.get('ownership_profile') != profile):
        raise ValueError('wrong screened private input disk')
    if profile == 'nobody':
        account()  # the host seals the exact fixture account file in the image
    else:
        if os.getresuid() != (0, 0, 0) or os.getresgid() != (0, 0, 0):
            raise ValueError('native test supervisor is not guest root')
        os.setgroups([0])
        TEMP.chmod(0o755)
    os.chdir(TEMP)
    return manifest


def main(profile, *, preflight_only=False):
    manifest = setup(profile)
    write = os.O_WRONLY | os.O_CREAT | os.O_EXCL
    busybox('uname', '-a', streams=((1, RAW / 'kernel-uname', write),))
    if preflight_only:
        rc, _ = launch((CARRIER, 'test', '-w', '/dev/shm'), nobody=(profile == 'nobody'))
        if rc:
            raise ValueError('private /dev/shm is not writable by the selected profile')
        rc, deadline = launch((CARRIER, 'sh', PREFLIGHT, profile, '-'),
                              nobody=(profile == 'nobody'), timed=True, streams=(
                              (0, '/dev/null', os.O_RDONLY),
                              (1, RAW / 'preflight.stdout', write),
                              (2, RAW / 'preflight.stderr', write)))
        if rc or deadline:
            raise ValueError('ownership prerequisite process did not complete')
    with (RAW / 'case-timing.tsv').open('x', buffering=1) as timing:
        timing.write('case_name\tduration_seconds\tdeadline_signal\n')
        print('LTP_REVIEWED_CASES_BEGIN', flush=True)
        for row in (() if preflight_only else manifest['cases']):
            name = row['name']
            if name != row['command'] or row['arguments']:
                raise ValueError('no argument or alias substitutions are allowed')
            executable = str(INPUT / 'bin' / name)
            start = time.monotonic()
            rc, stopped = launch((CARRIER, 'sh', PREFLIGHT, profile, executable),
                                 nobody=(profile == 'nobody'), timed=True, streams=(
                                 (0, '/dev/null', os.O_RDONLY),
                                 (1, RAW / f'{name}.stdout', write),
                                 (2, RAW / f'{name}.stderr', write)))
            timing.write(f'{name}\t{time.monotonic() - start:.6f}\t{int(stopped)}\n')
            (RAW / f'{name}.exit').write_text(f'{rc}\n')
            print(f'LTP_REVIEWED_CASE_DONE {name} {rc}', flush=True)
    os.chdir('/')
    busybox('umount', str(INPUT))
    os.sync()
    print('LTP_REVIEWED_COMPLETE', flush=True)


if __name__ == '__main__':
    try:
        main(*sys.argv[1:])
    except Exception as e:
        print(f'LTP_REVIEWED_SETUP_BLOCKED {e}', file=sys.stderr, flush=True)
        sys.exit(2)
