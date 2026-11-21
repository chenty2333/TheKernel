#!/usr/bin/python3 -I
"""Evaluator-only private Linux 7.2.3 feedback; one bounded ELF on stdin."""
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
TOOLS = Path(__file__).resolve().parents[2] / 'tools'
sys.path.insert(0, str(TOOLS / 'dev'))
from host_timing_guard import admission, processes  # noqa: E402

STATE = Path('/home/ava/.cache/thekernel-targets/refactor-engineering/round4/linux-feedback')
RESULT_ROOT = Path('/home/ava/Documents/TheKernel/abi-results/round4/experiment')
LIMIT = 16 * 1024 * 1024
OUTPUT_LIMIT = 30 * 1024
BOOT_SECONDS = 65
STATUS = re.compile(rb'(0|[1-9][0-9]{0,2})\n')
RELEASE = re.compile(rb'^(?:\[\s*\d+\.\d+\]\s+)?Linux version (\S+)', re.MULTILINE)
HOST_ENV = {'PATH': '/usr/bin:/bin', 'LANG': 'C', 'LC_ALL': 'C'}


class BrokerError(ValueError):
    pass


class TimingRejected(BrokerError):
    pass


def requirement(ok, message):
    if not ok:
        raise BrokerError(message)


def guard():
    identity = os.environ.get('ROUND4_GUARD_PID', '')
    require_pid = re.fullmatch(r'[1-9][0-9]{0,9}', identity)
    requirement(require_pid, 'no evaluator timing guard')
    pid = int(identity)
    found = processes()
    current = os.getppid()
    while current in found and current != pid:
        current = found[current][1]
    requirement(current == pid and pid in found, 'no live ancestor timing guard')
    argv = found[pid][4].split(b'\0')
    requirement(os.fsencode(TOOLS / 'dev/host_timing_guard.py') in argv, 'unexpected timing guard')
    lane = os.environ.get('THEKERNEL_LOCAL_LANE', 'default')
    requirement(re.fullmatch(r'[a-z][a-z0-9_-]{0,31}', lane), 'invalid evaluator timing lane')
    lock = STATE.parent / ('.runtime.lock' if lane == 'default' else f'.runtime.{lane}.lock')
    for fd in Path(f'/proc/{pid}/fd').iterdir():
        try:
            if fd.readlink() != lock:
                continue
            info = Path(f'/proc/{pid}/fdinfo/{fd.name}').read_text(encoding='ascii')
            if re.search(rf'(?m)^lock:\s+\d+: FLOCK\s+ADVISORY\s+WRITE\s+{pid}\s', info):
                return pid
        except FileNotFoundError:
            continue
    raise BrokerError('timing guard is not serializing on the private round4 runtime lock')


def check_timing(pid):
    if admission(owned_root=pid):
        raise TimingRejected('timing policy deferred probe')


def results_parent():
    configured = os.environ.get('THEKERNEL_FEEDBACK_DIR')
    requirement(configured, 'no evaluator result directory')
    path = Path(configured)
    requirement(path == path.resolve() and path != RESULT_ROOT and path.is_relative_to(RESULT_ROOT),
                'invalid evaluator result directory')
    metadata = path.stat()
    requirement(stat.S_ISDIR(metadata.st_mode) and metadata.st_uid == os.getuid() and not metadata.st_mode & 0o077,
                'feedback destination is not evaluator-private')
    return path


def validate_elf(data):
    requirement(64 <= len(data) <= LIMIT and data[:7] == b'\x7fELF\x02\x01\x01', 'not a bounded native ELF')
    kind, machine, version = struct.unpack_from('<HHI', data, 16)
    phoff = struct.unpack_from('<Q', data, 32)[0]
    ehsize, phsize, count = struct.unpack_from('<HHH', data, 52)
    requirement(kind in (2, 3) and machine == 62 and version == 1 and ehsize == 64 and phsize == 56 and
                0 < count < 128 and 64 <= phoff <= len(data) - phsize * count, 'invalid native ELF headers')
    types = [struct.unpack_from('<I', data, phoff + phsize * n)[0] for n in range(count)]
    requirement(1 in types and 3 not in types, 'Linux feedback requires a static ELF with no interpreter')


def verify_inputs():
    for name in ('init', 'linux.bzImage', '.accepted'):
        path = STATE / name
        st = path.stat()
        requirement(not path.is_symlink() and stat.S_ISREG(st.st_mode) and st.st_uid == os.getuid() and
                    not st.st_mode & 0o022 and st.st_size, 'private oracle assets are not admitted')


def archive(work, data):
    tree = work / 'root'
    tree.mkdir()
    for name in ('captures', 'dev', 'diskdev', 'proc', 'work'):
        (tree / name).mkdir(mode=0o700 if name in ('captures', 'diskdev') else 0o755)
    (tree / 'tmp').symlink_to('work')
    shutil.copyfile(STATE / 'init', tree / 'init')
    (tree / 'init').chmod(0o700)
    (tree / 'probe').write_bytes(data)
    (tree / 'probe').chmod(0o555)
    path = work / 'initramfs.cpio'
    with path.open('xb') as f:
        subprocess.run(['/usr/bin/cpio', '--quiet', '-o', '-H', 'newc', '--owner=0:0'],
                       input=b'captures\ndev\ndiskdev\nproc\nwork\ntmp\ninit\nprobe\n',
                       cwd=tree, stdout=f, stderr=subprocess.DEVNULL, check=True, env=HOST_ENV)
    return path


def guest(work, output, data, pid):
    initramfs = archive(work, data)
    drive = work / 'capture.ext4'
    with drive.open('xb') as f:
        f.truncate(16 * 1024 * 1024)
    subprocess.run(['/usr/sbin/mkfs.ext4', '-q', '-F', str(drive)], check=True,
                   env=HOST_ENV, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    check_timing(pid)
    console = output / 'console.log'
    with (output / 'qemu.stderr').open('xb') as errors:
        qemu = subprocess.run(
            ['/usr/bin/qemu-system-x86_64', '-machine', 'q35,accel=kvm', '-cpu', 'host',
             '-smp', '1', '-m', '384M', '-nodefaults', '-display', 'none', '-monitor', 'none',
             '-serial', f'file:{console}', '-nic', 'none', '-no-reboot',
             '-kernel', str(STATE / 'linux.bzImage'), '-initrd', str(initramfs),
             '-append', 'console=ttyS0 rdinit=/init panic=1 loglevel=6',
             '-drive', f'file={drive},format=raw,if=virtio,cache=none'],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=errors,
            cwd=work, env=HOST_ENV, timeout=BOOT_SECONDS,
        )
    (output / 'qemu.exit').write_text(f'{qemu.returncode}\n', encoding='ascii')
    requirement(qemu.returncode == 0, 'oracle VM did not shut down normally')
    text = console.read_bytes().replace(b'\r', b'')
    requirement(RELEASE.findall(text) == [b'7.2.3'], 'oracle did not boot Linux 7.2.3')
    requirement(text.splitlines().count(b'LINUX_FEEDBACK_COMPLETE') == 1,
                'trusted guest supervisor did not complete capture')
    for name in ('stdout', 'stderr', 'exit', 'outcome', 'complete'):
        path = output / name
        # debugfs parses the command text; neither input nor participant paths
        # enter it (the working directory is a broker-created private directory).
        cmd = ['/usr/sbin/debugfs', '-R', f'dump /{name} {name}', str(drive)]
        tool = subprocess.run(cmd, cwd=work, capture_output=True, env=HOST_ENV, check=True)
        extracted = work / name
        errors = [line for line in tool.stderr.splitlines() if not line.startswith(b'debugfs ')]
        requirement(not errors and extracted.is_file(), f'oracle did not produce {name}')
        max_size = OUTPUT_LIMIT if name in ('stdout', 'stderr') else 128
        requirement(extracted.stat().st_size <= max_size, 'guest capture exceeded its bound')
        with path.open('xb') as dest:
            dest.write(extracted.read_bytes())
    requirement((output / 'complete').read_bytes() == b'LINUX_FEEDBACK_COMPLETE\n',
                'durable capture was not sealed by the guest supervisor')
    status = STATUS.fullmatch((output / 'exit').read_bytes())
    requirement(status and int(status[1]) <= 255, 'invalid guest exit status')
    outcome = (output / 'outcome').read_bytes()
    requirement(outcome in (b'exited\n', b'signal\n', b'timeout\n', b'setup-failed\n'), 'invalid oracle outcome')
    requirement(outcome != b'setup-failed\n', 'guest probe did not start within the sandbox')
    check_timing(pid)
    return int(status[1]), (output / 'stdout').read_bytes()


def main():
    try:
        frame = sys.argv[1:] == ['--worker-frame']
        requirement(frame or len(sys.argv) == 1, 'Linux feedback does not accept probe arguments')
        pid = guard()
        check_timing(pid)
        verify_inputs()
        data = sys.stdin.buffer.read(LIMIT + 1)
        validate_elf(data)
        parent = results_parent()
        output = Path(tempfile.mkdtemp(prefix='linux-', dir=parent))
        with tempfile.TemporaryDirectory(prefix='request-', dir=STATE) as scratch:
            status, stdout = guest(Path(scratch), output, data, pid)
        for path in output.iterdir():
            path.chmod(0o400)
        output.chmod(0o500)
    except TimingRejected as error:
        print(f'Linux feedback discarded: {error}', file=sys.stderr)
        return 75
    except (BrokerError, OSError, subprocess.SubprocessError) as error:
        print(f'Linux feedback not available: {error}', file=sys.stderr)
        return 125
    # No host errors, pathnames, boot logs, or participant stderr are exposed.
    # The outer worker admits this response only after the guard returns.
    if frame:
        sys.stdout.buffer.write(f'exit={status}\n'.encode('ascii'))
    sys.stdout.buffer.write(stdout)
    sys.stdout.buffer.flush()
    return 0 if frame else status


if __name__ == '__main__':
    raise SystemExit(main())
