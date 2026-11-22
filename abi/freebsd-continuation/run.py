"""Run only the Linux-calibrated, statically admitted FreeBSD continuation cohort."""

import argparse
import base64
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import textwrap
import time

from prepare import EXPECTED, FAMILY, audit_binary
from read import CONTROL_LABELS, read_capture, read_registry, report
from compare import attach_release_profile

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / 'tools/dev'))
from host_timing_guard import refuse_if_busy
from tools.qemu_runner.boot_artifacts import validate_linux_boot, validate_linux_esp_kernel
from tools.qemu_runner.kernel_benchmark import SHELL_MARKER
from tools.qemu_runner.model import Interaction, RunLimits
from tools.qemu_runner.runner import RunConfig, RunnerError, run

COMPLETE = 'ROUND4_CONTINUATION_FLUSHED'
READY = 'ROUND4_CONTINUATION_CASES_READY'
GUEST_MOUNT = '/tmp/round4-continuation-capture'
BINARIES = ('diagnostic-controls', 'diagnostic-cases')


def local(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def copy(original, dest):
    local('cp', '--reflink=always', original, dest)
    dest.chmod(0o600)


def fs_cmd(image, *argv):
    returned = local('debugfs', *argv, image, capture_output=True, text=True)
    errors = [line for line in returned.stderr.splitlines() if not line.startswith('debugfs ')]
    if errors:
        raise RunnerError(f'private Linux disk operation failed: {errors[:3]}')


def capture_disk(path, fs):
    with path.open('xb') as out:
        out.truncate(64 * 1024 * 1024)
    if fs == 'ext4':
        local('mkfs.ext4', '-q', '-F', path)
    else:
        local('mkfs.fat', '-F', '16', '-n', 'ROUND4CAP', path, stdout=subprocess.DEVNULL)


def launch_both(prefix, *, bsd, linux_nobody=False):
    result = GUEST_MOUNT + '/results'
    lines = ['work=$(mktemp -d /tmp/round4-continuation.XXXXXXXX)', 'mkdir ' + result]
    if bsd:
        lines.extend(('chown nobody "$work"', 'printf "%s\\n" "$(id -u nobody)" >' + result + '/uid'))
    elif linux_nobody:
        lines.extend(('chown 65534:65534 "$work" ' + result, '/linux-identity >' + result + '/uid'))
    else:
        lines.extend(("uid=", "while read -r key real effective rest; do", "  case \"$key\" in Uid:) uid=$effective; break;; esac",
                      'done </proc/self/status', '[ -n "$uid" ]', 'printf "%s\\n" "$uid" >' + result + '/uid'))
    lines.extend(('cd "$work"', f'echo {READY}'))
    for lane, tool in zip(('controls', 'cases'), BINARIES):
        command = f'{prefix}/{tool} {result}/{lane}'
        if bsd:
            command = f"/usr/bin/su -m nobody -c 'exec {command}'"
        elif linux_nobody:
            command = "/linux-identity " + command
        lines.extend(('status=0', command + f' </dev/null >{result}/{lane}.stdout 2>{result}/{lane}.stderr || status=$?',
                      f'printf "%s\\n" "$status" >{result}/{lane}.exit', 'sync'))
    lines.extend(('cd /', 'sync', f'printf "%s\\n" {COMPLETE} >{GUEST_MOUNT}/complete',
                  'sync', f'umount {GUEST_MOUNT}', f'echo {COMPLETE}'))
    return '\n'.join(lines) + '\n'


def linux_boot(round4, elf, current, tmp, cases, *, nobody=False):
    base = round4.parent / 'abi-work'
    kernel, esp, root = (tmp / name for name in ('kernel', 'boot.esp', 'rootfs.img'))
    for source, dest in zip(('linux.bzImage', 'linux.esp', 'rootfs.img'), (kernel, esp, root)):
        copy(base / source, dest)
    validate_linux_esp_kernel(kernel, esp)
    script, output = tmp / 'linux-init', tmp / 'results.ext4'
    capture_disk(output, 'ext4')
    script.write_text(f'''#!/bin/sh
set -eu
[ "$(uname -r)" = 7.2.3 ]
mkdir {GUEST_MOUNT}
/bin/busybox mount -t ext4 -o sync /dev/vdb {GUEST_MOUNT}
''' + launch_both('', bsd=False, linux_nobody=nobody))
    files = [(script, '/continuation-init'), *((elf / b, '/' + b) for b in BINARIES)]
    if nobody:
        helper = tmp / 'linux-identity'
        local('/usr/bin/cc', '-O2', '-Wall', '-Wextra', '-Werror', '-static',
              Path(__file__).with_name('linux_identity.c'), '-o', helper)
        files.append((helper, '/linux-identity'))
    for source, guest in files:
        fs_cmd(root, '-w', '-R', f'write {source} {guest}')
        fs_cmd(root, '-w', '-R', f'set_inode_field {guest} mode 0100755')
    commands = current / 'commands'
    commands.write_text('echo 3 > /proc/sys/kernel/printk\n/bin/busybox sh /continuation-init\n/bin/busybox poweroff -f\nexit\n')
    refuse_if_busy()
    boot = run(RunConfig(arch='x86_64', kernel=kernel, esp=esp, rootfs=root, rootfs_transport='drive',
                         rootfs_mode='rw', workdir=current, log_path=current / 'console.log', input_path=commands,
                         limits=RunLimits(total_timeout_secs=300), interaction=Interaction(interactive=True,
                         input_after_marker=SHELL_MARKER, input_line_after_marker=SHELL_MARKER), memory='1G',
                         cpus=4, accel='kvm', graphics_profile='headless', extra_block=output, extra_block_mode='rw'))
    if not boot.guest_clean_shutdown or boot.error_message or boot.runner_termination_reason:
        raise RunnerError('Linux guest did not cleanly shut down')
    validate_linux_boot(boot.log_path.read_text(errors='replace'), boot.log_path)
    names = ['complete', *(f'results/{n}' for n in ('uid', 'controls.exit', 'controls.stdout',
             'controls.stderr', 'cases.exit', 'cases.stdout', 'cases.stderr'))]
    for lane, count in (('controls', len(CONTROL_LABELS)), ('cases', len(cases))):
        (current / 'results' / lane).mkdir(parents=True, mode=0o700)
        names.append(f'results/{lane}/status')
        names.extend(f'results/{lane}/{i:04d}.{stream}' for i in range(count) for stream in ('stdout', 'stderr'))
    commands = tmp / 'extract'
    commands.write_text(''.join(f'dump /{name} {current / name}\n' for name in names))
    fs_cmd(output, '-f', commands)
    verify_complete(current)


def freebsd_userdata(elf):
    # Release rc.d/linux has an optional emulation-path ldconfig launch. It
    # must be absent before the native service can run; no Linux distribution
    # or other compatibility binary is installed in this official guest.
    script = f'''#!/bin/sh
set -eu
trap '/sbin/poweroff' EXIT
umask 077
echo ROUND4_CONTINUATION_NUAGEINIT
mkdir {GUEST_MOUNT}
set -- /dev/msdosfs/[Rr][Oo][Uu][Nn][Dd]4[Cc][Aa][Pp]
if [ "$#" -ne 1 ] || [ ! -c "$1" ]; then exit 1; fi
/sbin/mount_msdosfs -u "$(id -u nobody)" -g "$(id -g nobody)" -m 0600 -M 0700 -o sync -l "$1" {GUEST_MOUNT}
/sbin/mount -p >{GUEST_MOUNT}/mounts
awk '$2 == "{GUEST_MOUNT}" && $3 == "msdosfs" && $4 ~ /(^|,)sync(,|$)/ {{ found=1 }} END {{ exit !found }}' {GUEST_MOUNT}/mounts
freebsd-version -kru >{GUEST_MOUNT}/release
[ "$(wc -l < {GUEST_MOUNT}/release)" -eq 3 ]
[ "$(sort -u {GUEST_MOUNT}/release)" = 15.1-RELEASE ]
/sbin/kldload -n linux64
emul=$(/sbin/sysctl -n compat.linux.emul_path)
[ "$emul" = /compat/linux ]
for potential in "$emul/sbin/ldconfigDisabled" "$emul/sbin/ldconfig"; do
    if [ -e "$potential" ] || [ -L "$potential" ]; then exit 1; fi
done
/usr/sbin/service linux onestart
kldstat -n linux64.ko >{GUEST_MOUNT}/linux64
test -c /dev/null
test -c /compat/linux/dev/null
test -L /compat/linux/proc/self
install -d -m 0755 /var/run/round4-fenced
'''
    for name in BINARIES:
        bits = base64.b64encode((elf / name).read_bytes()).decode('ascii')
        dest = f'/var/run/round4-fenced/{name}'
        script += (f"base64 -d >{dest} <<'PAYLOAD'\n" + '\n'.join(textwrap.wrap(bits, 76))
                   + f'\nPAYLOAD\nchmod 0755 {dest}\n')
    return script + launch_both('/var/run/round4-fenced', bsd=True)


def freebsd_boot(round4, elf, current, tmp):
    stock = round4.parent / 'freebsd-15.1-abi'
    base = stock / 'FreeBSD-15.1-RELEASE-amd64-BASIC-CLOUDINIT-ufs.qcow2'
    if not base.is_file() or base.is_symlink() or base.stat().st_mode & 0o222:
        raise RunnerError('expected the immutable official FreeBSD 15.1 cloud image')
    guest, seed, fat, data = (tmp / f for f in ('guest.qcow2', 'cidata.img', 'results.fat', 'user-data'))
    copy(stock / 'cidata.img', seed)
    capture_disk(fat, 'fat')
    data.write_text(freebsd_userdata(elf))
    local('/bin/sh', '-n', data)
    local('mcopy', '-oi', seed, data, '::/user-data')
    local('qemu-img', 'create', '-q', '-f', 'qcow2', '-F', 'qcow2', '-b', base, guest)
    console = current / 'console.log'
    refuse_if_busy()
    deadline = time.monotonic() + 300
    stopped = timely = False
    with console.open('x+b') as stream:
        with subprocess.Popen(['qemu-system-x86_64', '-machine', 'pc,accel=kvm', '-cpu', 'host',
                        '-smp', '1', '-m', '1024', '-display', 'none', '-serial', 'stdio', '-monitor', 'none',
                        '-nic', 'none', '-no-reboot', '-boot', 'order=c', '-drive', f'file={guest},if=virtio,format=qcow2,cache=none',
                        '-drive', f'file={seed},if=virtio,format=raw', '-drive', f'file={fat},if=virtio,format=raw'],
                        stdin=subprocess.DEVNULL, stdout=stream, stderr=subprocess.STDOUT) as guest_process:
            offset, tail = 0, b''
            while True:
                # pread never disturbs QEMU's shared write offset. Only the
                # generic stop marker is used, never a trace or case identity.
                now = os.pread(stream.fileno(), 65536, offset)
                offset += len(now)
                lines = (tail + now).split(b'\n')
                tail = lines.pop()
                stopped = any(line.startswith((b'panic:', b'Fatal trap ')) for line in (*lines, tail))
                if stopped:
                    break
                if guest_process.poll() is not None and not now:
                    timely = True
                    break
                if time.monotonic() >= deadline:
                    break
                time.sleep(0.05)
            if guest_process.poll() is None:
                guest_process.terminate()
                try:
                    guest_process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    guest_process.kill()
            returncode = guest_process.wait()
    (current / 'qemu.exit').write_text(f'{returncode}\n')
    with (current / 'disk-extract.stderr').open('xb') as errors:
        # Independent copies of synchronous data are useful even when the VM
        # stopped. Preserve them without reading outcomes or localizing a stop.
        files = ('complete', 'release', 'linux64', 'mounts', 'results')
        copied = [subprocess.run(['mcopy', '-s', '-i', fat, f'::/{name}', current],
                                 stdout=subprocess.DEVNULL, stderr=errors).returncode for name in files]
    if stopped:
        raise RunnerError('FreeBSD guest kernel stopped; saved actual logs/captures, no assessment or retry')
    if not timely or returncode != 0:
        raise RunnerError('FreeBSD adapter timeout or unsuccessful exit; no assessment')
    if any(copied):
        raise RunnerError('FreeBSD result export did not complete; no assessment')
    verify_complete(current)
    if ((current / 'release').read_bytes() != b'15.1-RELEASE\n' * 3 or
        not any(l.strip().endswith(b'linux64.ko') for l in (current / 'linux64').read_bytes().splitlines()) or
        not re.fullmatch(rb'[1-9][0-9]*\n', (current / 'results/uid').read_bytes())):
        raise RunnerError('FreeBSD compatibility identity or unprivileged execution not established')


def verify_complete(current):
    if ((current / 'console.log').read_bytes().splitlines().count(COMPLETE.encode()) != 1 or
        (current / 'complete').read_bytes() != COMPLETE.encode() + b'\n'):
        raise RunnerError('clean synchronous result completion was not established')


def parse(current, cases):
    data = current / 'results'
    def exit_status(lane):
        raw = (data / f'{lane}.exit').read_bytes()
        if not re.fullmatch(rb'(0|[1-9][0-9]{0,2})\n', raw) or int(raw) > 255:
            raise RunnerError(f'invalid actual {lane} driver status')
        return int(raw)
    return (read_capture(data / 'cases', exit_status('cases'), tuple(cases)),
            read_capture(data / 'controls', exit_status('controls'), CONTROL_LABELS, control=True))


def calibrated(current, cases):
    seen, ctrl = parse(current, cases)
    if any(r.kind != 'observed' or r.value != cases[r.label].expected_errno for r in seen) or any(
        r.kind != 'control-pass' for r in ctrl
    ):
        raise RunnerError('fenced Linux calibration needs every retained case and all four controls')
    return seen, ctrl


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('round4', type=Path)
    parser.add_argument('target', choices=('linux', 'linux-nobody', 'freebsd'))
    parser.add_argument('--after-native-mount-failure', action='store_true',
                        help='open a fresh slot only after the known pre-input native mount rejection')
    args = parser.parse_args()
    round4 = args.round4.resolve()
    if (round4 != Path.home() / '.cache/thekernel-targets/refactor-engineering/round4' or
        os.environ.get('ROUND4_GUARD_PID') != str(os.getppid())):
        parser.error('use the host timing guard and the private round4 root')
    work = round4 / 'freebsd-continuation'
    elf = work / 'elf'
    if not (elf / '.accepted').is_file():
        parser.error('first build and statically verify the fenced ELFs under the guard')
    for name in BINARIES:
        audit_binary(elf / name)
    original = read_registry(round4 / 'extended-whole-cohort/registry.json')
    cases = read_registry(elf / 'registry.json')
    excluded = json.loads((elf / 'exclusions.json').read_text())['excluded']
    rejected = {row['label'] for row in excluded}
    if len(original) != EXPECTED or len(rejected) != 3 or rejected != {k for k in original if FAMILY.search(k)} or (
        dict((k, v) for k, v in original.items() if k not in rejected) != cases
    ) or tuple(cases) != tuple(k for k in original if k not in rejected):
        parser.error('retained and excluded labels do not exactly partition the frozen cohort')
    linux = work / 'linux'
    current = work / args.target
    if args.after_native_mount_failure:
        if args.target != 'freebsd':
            parser.error('the native mount exception only applies to FreeBSD')
        log = (current / 'console.log').read_bytes()
        expected = b'mount option <sync,longnames> is unknown: Invalid argument'
        if ((current / 'qemu.exit').read_bytes() != b'0\n' or expected not in log or
            READY.encode() in log or b'panic:' in log or b'Fatal trap ' in log or
            (current / 'results').exists()):
            parser.error('no verified pre-input native mount rejection; no further execution')
        current = work / 'freebsd-corrected'
    if args.target == 'freebsd':
        if not (linux / '.accepted').is_file():
            parser.error('first accept the fenced Linux calibration')
        linux_cases, linux_controls = calibrated(linux, cases)
    current.mkdir(mode=0o700, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix='images-', dir=current) as tmp:
        if args.target in ('linux', 'linux-nobody'):
            linux_boot(round4, elf, current, Path(tmp), cases, nobody=args.target == 'linux-nobody')
        else:
            freebsd_boot(round4, elf, current, Path(tmp))
    if args.target == 'linux-nobody':
        if (current / 'results/uid').read_text() != '65534\n':
            raise RunnerError('Linux capture did not prove the requested uid')
        original_rows, _ = calibrated(linux, cases)
        actual, controls = parse(current, cases)
        deviations = [dict(label=r.label, uid0=old.value, uid65534=r.value, kind=r.kind)
                      for old, r in zip(original_rows, actual) if (r.kind, r.value) != (old.kind, old.value)]
        summary = dict(retained=len(cases), effective_uid=65534,
                       controls_pass=sum(r.kind == 'control-pass' for r in controls),
                       numeric_pairs=sum(r.kind == 'observed' for r in actual),
                       differences_from_root=deviations)
        (current / 'identity-comparison.json').write_text(json.dumps(summary, indent=2) + '\n')
        print(json.dumps(summary))
        return
    if args.target == 'linux':
        calibrated(current, cases)
        (current / 'calibration.json').write_text(json.dumps({'frozen': EXPECTED, 'retained': len(cases),
            'calibrated': len(cases), 'controls_pass': 4, 'excluded': excluded}, indent=2) + '\n')
        return
    target, controls = parse(current, cases)
    p = 'freebsd-15_1-linuxulator'
    cases = attach_release_profile(cases, REPO / 'abi/linux-x86_64/profiles/freebsd-15.1-linuxulator.json', p)
    analysis = report(cases, linux_cases, target, linux_controls, controls, p)
    selected = {row['label']: row for row in analysis['cases']}
    skipped = {row['label']: {**row, 'outcome': 'statically-excluded'} for row in excluded}
    analysis['cases'] = [(selected | skipped)[label] for label in original]
    analysis['frozen_cases'] = EXPECTED
    analysis['statically_excluded'] = len(excluded)
    analysis['full_corpus_assessed'] = False
    (current / 'comparison.json').write_text(json.dumps(analysis, indent=2) + '\n')
    print('Complete transport analyzed; strict coverage and raw numeric results are separate; full 435 never scored.')


if __name__ == '__main__':
    main()
