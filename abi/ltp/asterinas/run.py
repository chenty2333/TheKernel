"""Guarded transport of an accepted nobody-v1 LTP batch to Asterinas."""
import argparse
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from build_reviewed import fs, guarded, local, plan
from compare_reviewed import lane
from run_reviewed import APP_ROOT, MARKER, match_bytes, observations

FIRMWARE = Path('/usr/share/edk2/ovmf/OVMF.stateless.fd')
PANIC = re.compile(rb'kernel panic|panicked at|^Oops: |^BUG:', re.I | re.M)
PROMPT = b'root@asterinas:~]#'
DONE = re.compile(rb'(?m)^LTP_REVIEWED_ASTERINAS_TRANSPORT_EXIT ([0-9]{1,3})\r?$')
PRIVILEGE = {'profile': 'nobody-v1', 'uid': 65534, 'gid': 65534,
             'supplementary_gids': [65534], 'oci_no_new_privileges': False}
COMMAND = (b'if mkdir -p /run/ltp-runtime && test -b /dev/vdb && '
           b'mount -t ext2 -o ro /dev/vdb /run/ltp-runtime; then '
           b'echo LTP_REVIEWED_ASTERINAS_SETUP_OK input-mount; '
           b'/bin/bash /run/ltp-runtime/collect.sh; rc=$?; '
           b'else echo LTP_REVIEWED_ASTERINAS_SETUP_BLOCKED input-mount; rc=2; fi; '
           b'printf "LTP_REVIEWED_ASTERINAS_TRANSPORT_EXIT %s\\n" "$rc"')


def tree_entries(image, source):
    for line in fs(image, f'ls -p {source}').splitlines():
        if not line.startswith('/'):
            continue
        _, _, mode, _, _, name, *_ = line.split('/')
        if name not in ('.', '..'):
            yield name, int(mode, 8) & 0o170000


def dump_files(image, source, target, *, recursive=False):
    # debugfs rdump attempts to chown files to guest owners. Plain dump
    # copies bytes without privileged metadata operations on the host.
    lines, copies = [], []

    def visit(disk_path, dest):
        dest.mkdir()
        for name, mode in tree_entries(image, disk_path):
            if not re.fullmatch(r'[A-Za-z0-9_.+-]+', name):
                raise ValueError(f'unexpected disk entry in {disk_path}')
            if recursive and mode == 0o040000 and name not in ('__pycache__', 'site-packages'):
                visit(f'{disk_path}/{name}', dest / name)
            if mode == 0o100000:
                lines.append(f'dump {disk_path}/{name} {dest / name}\n')
                copies.append(dest / name)

    visit(source, target)
    result = local('debugfs', '-f', '/dev/stdin', image, text=True,
                   input=''.join(lines), capture_output=True)
    errors = [line for line in result.stderr.splitlines() if not line.startswith('debugfs ')]
    if errors or any(not path.is_file() for path in copies):
        raise RuntimeError(f'failed to dump files from {source}: {errors[:3]}')


def stage_runtime(seed, stage):
    for directory in ('lib', 'usr/bin', 'usr/lib'):
        (stage / directory).mkdir(parents=True, exist_ok=True)
    for name in ('/usr/bin/python3.14', '/lib/ld-musl-x86_64.so.1',
                 '/usr/lib/libpython3.14.so.1.0', '/bin/busybox'):
        dest = stage / ('busybox' if name.endswith('/busybox') else name[1:])
        fs(seed, f'dump {name} {dest}')
        if not dest.is_file():
            raise ValueError(f'missing evaluator runtime file: {name}')
        dest.chmod(0o755)
    dump_files(seed, '/usr/lib/python3.14', stage / 'usr/lib/python3.14', recursive=True)
    if not (stage / 'usr/lib/python3.14/os.py').is_file():
        raise ValueError('missing expected evaluator Python standard library')
    (stage / 'usr/lib/libc.musl-x86_64.so.1').symlink_to('../../lib/ld-musl-x86_64.so.1')
    for filename in (HERE / 'guest.py', HERE / 'collect.sh', HERE.parent / 'guest_reviewed.py'):
        shutil.copyfile(filename, stage / filename.name)
        (stage / filename.name).chmod(0o444)


def make_image(image, contents):
    with image.open('xb') as f:
        f.truncate(256 * 1024**2)
    local('mke2fs', '-q', '-F', '-t', 'ext2', '-b', '4096', '-I', '256', '-d', contents, image)


def verify_inputs(drive, manifest, elfs, cases):
    match_bytes(drive, '/manifest.json', manifest)
    for name in {row['command'] for row in cases}:
        match_bytes(drive, f'/bin/{name}', elfs / name)


def expected_uts(uname_a):
    # uname -a emits OS, *node name*, release, and then version/machine.
    fields = uname_a.split()
    return (len(fields) >= 5 and fields[0] == 'Linux' and fields[2] == '5.13.0'
            and 'x86_64' in fields[3:])


def boot(args, output):
    with (output / 'console.log').open('xb') as log, subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
    ) as proc, selectors.DefaultSelector() as poll:
        try:
            poll.register(proc.stdout, selectors.EVENT_READ)
            deadline = time.monotonic() + 900
            stage, rc, pending = 0, None, b''
            while time.monotonic() < deadline:
                if not poll.select(.25):
                    continue
                data = os.read(proc.stdout.fileno(), 65536)
                if not data:
                    # The serial stream can close just before QEMU's process
                    # exits. Reap it with the same deadline, not a single poll.
                    try:
                        proc.wait(timeout=max(0, deadline - time.monotonic()))
                    except subprocess.TimeoutExpired as error:
                        raise RuntimeError(f'guest did not exit before deadline (transport={rc})') from error
                    break
                log.write(data)
                log.flush()
                pending += data
                if PANIC.search(pending):
                    raise RuntimeError('guest kernel fault; stopped without investigation')
                if stage == 0 and PROMPT in pending:
                    proc.stdin.write(COMMAND + b'\r')
                    proc.stdin.flush()
                    pending, stage = b'', 1
                if stage == 1 and (result := DONE.search(pending)):
                    rc = int(result[1])
                    proc.stdin.write(b'umount /run/ltp-runtime; poweroff\r')
                    proc.stdin.flush()
                    pending, stage = b'', 2
                    if rc != 0:
                        deadline = min(deadline, time.monotonic() + 15)
                pending = pending[-131072:]
            if proc.poll() is None:
                raise RuntimeError(f'guest did not exit before deadline (transport={rc})')
            if proc.returncode not in (0, 33) or stage != 2 or rc != 0:
                raise RuntimeError(f'guest did not complete cleanly (qemu={proc.returncode}, transport={rc})')
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            (output / 'qemu.exit').write_text(f'{proc.returncode}\n')


def attempt(a, paths, cases):
    base = a.state / 'round4/asterinas/installed.raw'
    if not base.is_file() or base.is_symlink() or not FIRMWARE.is_file():
        raise ValueError('private installed base or OVMF is absent')
    overlay, drive, capture = (paths / f for f in ('guest.qcow2', 'input.ext2', 'capture.ext2'))
    local('qemu-img', 'create', '-q', '-f', 'qcow2', '-F', 'raw', '-b', base, overlay)
    stage, seed = paths / 'in', paths / 'out'
    stage.mkdir()
    seed.mkdir()
    stage.chmod(0o755)
    seed.chmod(0o755)
    stage_runtime(a.state / APP_ROOT, stage)
    (stage / 'bin').mkdir(mode=0o755)
    manifest = a.frozen / 'manifest.json'
    shutil.copyfile(manifest, stage / 'manifest.json')
    (stage / 'manifest.json').chmod(0o644)
    (stage / '.continuation-ltp').write_text('20260529 screened direct-v1\n')
    (stage / 'bin').chmod(0o755)
    for name in {row['command'] for row in cases}:
        dest = stage / 'bin' / name
        shutil.copyfile(a.build / 'bin' / name, dest)
        dest.chmod(0o755)
    (seed / 'volume').write_text('LTP_REVIEWED_ASTERINAS_CAPTURE\n')
    make_image(drive, stage)
    make_image(capture, seed)
    verify_inputs(drive, manifest, a.build / 'bin', cases)
    args = ['qemu-system-x86_64', '-machine', 'q35,accel=kvm', '-cpu', 'host',
            '-smp', '2', '-m', '2G', '-display', 'none', '-no-reboot',
            '-chardev', 'stdio,id=mux,mux=on,signal=off', '-serial', 'chardev:mux',
            '-monitor', 'none', '-device', 'virtio-serial-pci', '-device', 'virtconsole,chardev=mux',
            '-bios', FIRMWARE, '-nic', 'none', '-device', 'isa-debug-exit,iobase=0xf4,iosize=0x04']
    for name, image, fmt, serial, ro in (
            ('system', overlay, 'qcow2', 'ROUND4_ASTERINAS', 'off'),
            ('input', drive, 'raw', 'ROUND4_INPUT', 'off'),
            ('captures', capture, 'raw', 'ROUND4_CAPTURE', 'off')):
        args += ['-drive', f'if=none,id={name},format={fmt},readonly={ro},file={image}',
                 '-device', f'virtio-blk-pci,drive={name},disable-legacy=on,disable-modern=off,serial={serial}']
    try:
        boot(args, a.output)
    finally:
        # A failed driver may already have written files. Extract such raw
        # originals without assigning per-case results or accepting transport.
        available = dict(tree_entries(capture, '/'))
        for name in ('os-release', 'version', 'cmdline', 'driver.stdout', 'driver.stderr',
                     'driver.exit', 'complete', 'credential-u', 'credential-g', 'credential-G'):
            if name in available:
                fs(capture, f'dump /{name} {a.output / name}')
        if 'raw' in available:
            dump_files(capture, '/raw', a.output / 'raw')
    verify_inputs(drive, manifest, a.build / 'bin', cases)
    if ((a.output / 'complete').read_text() != 'LTP_REVIEWED_ASTERINAS_FLUSHED\n'
            or (a.output / 'driver.exit').read_text() != '0\n'
            or 'Asterinas NixOS' not in (a.output / 'os-release').read_text()
            or 'root=/dev/vda2' not in (a.output / 'cmdline').read_text()
            or not expected_uts((a.output / 'raw/kernel-uname').read_text())):
        raise RuntimeError('identity or flushed guest files were not established')
    trace = (a.output / 'driver.stdout').read_text()
    if any(trace.splitlines().count(marker) != 1 for marker in (
            'LTP_REVIEWED_ASTERINAS_INPUT_VFS_RO',
            'LTP_REVIEWED_CASES_BEGIN', 'LTP_REVIEWED_COMPLETE')):
        raise RuntimeError('no complete driver capture')
    observations(a.output, cases, trace)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('state', 'build', 'frozen', 'review', 'linux', 'work', 'output'):
        parser.add_argument(f'--{arg}', required=True, type=Path)
    parser.add_argument('--expected-cases', required=True, type=int)
    a = parser.parse_args()
    guarded()
    cases = plan(a.frozen, a.review)
    if len(cases) != a.expected_cases or (a.build / '.accepted').read_text() != MARKER:
        parser.error('expected the declared frozen cases and an accepted build')
    manifest = (a.frozen / 'manifest.json').resolve()
    linux, _ = lane(a.linux, manifest.read_bytes(), [row['name'] for row in cases], 'observations.tsv')
    if (linux['target'], linux['memory'], linux['cpus'], Path(linux['elfs']).resolve()) != (
            'linux', '2G', 2, (a.build / 'bin').resolve()):
        parser.error('Linux capture does not use these exact inputs and resources')
    if linux.get('privilege', PRIVILEGE) != PRIVILEGE:
        parser.error('Linux capture does not use the native nobody-v1 credentials')
    a.work.mkdir(mode=0o700)
    a.output.mkdir(mode=0o700)
    (a.output / 'inputs.json').write_text(json.dumps({
        'target': 'asterinas-v0.19.0', 'plan': str(manifest), 'elfs': linux['elfs'],
        'memory': '2G', 'cpus': 2, 'privilege': PRIVILEGE, 'linux': str(a.linux),
    }, indent=2) + '\n')
    with tempfile.TemporaryDirectory(dir=a.work, prefix='disks-') as scratch:
        attempt(a, Path(scratch), cases)


if __name__ == '__main__':
    main()
