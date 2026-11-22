"""Run one screened LTP cohort using the matching stock x86-64 guest ELF files."""

import argparse
import csv
import json
import math
from pathlib import Path
import re
import shutil
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from build_reviewed import REPO, fs, guarded, install, local, plan
from compare_reviewed import early_kernel_config
from tools.qemu_runner.boot_artifacts import (
    validate_linux_boot, validate_linux_esp_kernel, validate_thekernel_esp_kernel,
)
from tools.qemu_runner.kernel_benchmark import SHELL_MARKER
from tools.qemu_runner.model import Interaction, RunLimits
from tools.qemu_runner.runner import RunConfig, run

HERE = Path(__file__).resolve().parent
APP_ROOT = 'round3/podman-fix.aSwHIe/rootfs.ext4'
GVISOR = 'gvisor-errno-20261116.0'
MARKER = 'completed without a detected overlap\n'
EXT4 = ('none,has_journal,ext_attr,dir_index,filetype,extent,64bit,flex_bg,'
        'sparse_super,large_file,huge_file,dir_nlink,extra_isize,metadata_csum')
RAW = '/mnt/ltp-private/raw'
INPUT = '/mnt/ltp-input'
SCRATCH = '/mnt/ltp-private/run-tmp'
COUNTERS = ('passed', 'failed', 'broken', 'skipped', 'warnings')
EVENT = dict(zip(('TPASS', 'TFAIL', 'TBROK', 'TCONF', 'TWARN'), COUNTERS))
SUMMARY = re.compile(rb'^Summary:\n' + b''.join(
    (rf'{key} +([0-9]+)\n').encode() for key in COUNTERS) + rb'\Z', re.M)
TIMEOUT_LINES = (b'Test timeouted, sending SIGKILL!', b'Test timed out, sending SIGTERM!')


def match_bytes(image, path, original):
    found = local('debugfs', '-R', f'cat {path}', image, stdout=subprocess.PIPE,
                  stderr=subprocess.DEVNULL).stdout
    if found != original.read_bytes():
        raise ValueError(f'guest file differs from frozen input: {path}')


def mkfs(path):
    with path.open('xb') as f:
        f.truncate(256 * 1024**2)
    local('mkfs.ext4', '-q', '-F', '-b', '4096', '-I', '256', '-O', EXT4, path)


def rootfs(args, cases):
    work = args.work
    img = work / 'rootfs.ext4'
    seed = args.state / (f'{GVISOR}/rootfs.img' if args.target == 'gvisor' else APP_ROOT)
    local('cp', '--reflink=always', seed, img)
    disk = work / 'transfer.ext4'
    mkfs(disk)
    elfs = args.build / 'bin'
    frozen = args.frozen / 'manifest.json'
    sources = []
    if args.target == 'gvisor':
        runner, disk_raw, sources = stage_gvisor(img, args.output, cases, elfs)
    else:
        init = '/etc/thekernel/shell-init.sh'
        fs(img, f'rm {init}', write=True)
        install(img, REPO / 'abi/experiment/guest_evaluator_init.sh', init, '0100755')
        install(img, HERE / 'guest_reviewed.py', '/ltp-reviewed.py')
        fs(disk, 'mkdir /bin', write=True)
        sentinel = work / 'sentinel'
        sentinel.write_text('20260529 screened direct-v1\n')
        install(disk, sentinel, '/.continuation-ltp', '0100644')
        install(disk, frozen, '/manifest.json', '0100644')
        for cmd in sorted({r['command'] for r in cases}):
            name = '/bin/' + cmd
            install(disk, elfs / cmd, name, '0100755')
            sources.append((disk, name, elfs / cmd))
        runner, disk_raw = '/usr/bin/python3 -IB /ltp-reviewed.py', (img, RAW)
    for entry in sources:
        match_bytes(*entry)
    return img, disk, runner, disk_raw, sources


def oci(command, arguments):
    # OCI's initial process is PID 1. LTP's unchanged child heartbeat
    # treats PPID 1 as a dead runner, so use a real parent in this namespace.
    # env -i restores the exact test environment after the shell's own setup.
    script = """child=
trap '[ -z "$child" ] || kill -TERM "$child" 2>/dev/null || :; wait "$child"; exit "$?"' TERM
/ltp-carrier/busybox env -i "$@" &
child=$!
wait "$child"
rc=$?
exit "$rc"
"""
    env = ['PATH=/usr/bin:/bin', 'HOME=/var/empty', 'LC_ALL=C',
           f'TMPDIR={SCRATCH}', f'LTPROOT={INPUT}', 'LTP_COLORIZE_OUTPUT=n']
    return {
        'ociVersion': '1.0.2',
        'process': {
            'terminal': False, 'user': {'uid': 65534, 'gid': 65534, 'additionalGids': [65534]},
            'cwd': SCRATCH,
            'args': ['/ltp-carrier/busybox', 'sh', '-c', script, 'ltp-pid1',
                     *env, f'{INPUT}/bin/{command}', *arguments],
            'env': env,
            'noNewPrivileges': True,
            'capabilities': dict.fromkeys(('bounding', 'effective', 'inheritable', 'permitted', 'ambient'), []),
        },
        'root': {'path': 'rootfs', 'readonly': False},
        'hostname': 'ltp-reviewed',
        'mounts': [
            {'destination': '/proc', 'source': 'proc', 'type': 'proc'},
            {'destination': '/dev', 'source': 'tmpfs', 'type': 'tmpfs',
             'options': ['mode=755', 'nosuid', 'strictatime']},
            # The stock LTP library creates an IPC control object here even
            # for ordinary tests that never otherwise use shared memory.
            {'destination': '/dev/shm', 'source': 'shm', 'type': 'tmpfs',
             'options': ['mode=1777', 'nosuid', 'nodev', 'noexec', 'size=64m']},
        ],
        'linux': {'namespaces': [{'type': name} for name in ('pid', 'network', 'ipc', 'uts', 'mount')]},
    }


def stage_gvisor(image, out, cases, elfs):
    bundle = '/opt/gvisor/bundle'
    sandbox = bundle + '/rootfs'
    for path in ('/etc', '/mnt', INPUT, f'{INPUT}/bin', '/mnt/ltp-private', SCRATCH):
        fs(image, f'mkdir {sandbox}{path}', write=True)
    # The root filesystem is otherwise minimal. getegid02/getgid03 need
    # libc getpwuid(65534) to resolve the same guest account as native lanes.
    for name, content in (
        ('passwd', 'root:!:0:0:root:/root:/bin/sh\nnobody:!:65534:65534:ltp runner:/var/empty:/bin/sh\n'),
        ('group', 'root:!:0:\nnobody:!:65534:\n'),
    ):
        database = image.parent / name
        database.write_text(content)
        pathname = f'{sandbox}/etc/{name}'
        install(image, database, pathname, '0100644')
        match_bytes(image, pathname, database)
    for key, value in (('uid', 65534), ('gid', 65534), ('mode', '040700')):
        fs(image, f'set_inode_field {sandbox}{SCRATCH} {key} {value}', write=True)
    carrier = image.parent / 'gvisor-pid1-busybox'
    fs(image, f'dump /bin/busybox {carrier}')
    phdr = local('readelf', '-lW', carrier, capture_output=True, text=True).stdout
    if 'INTERP' in phdr or 'LOAD' not in phdr:
        raise ValueError('gVisor guest BusyBox is not a self-contained ELF')
    fs(image, f'mkdir {sandbox}/ltp-carrier', write=True)
    carrier_path = f'{sandbox}/ltp-carrier/busybox'
    install(image, carrier, carrier_path, '0100755')
    sources = [(image, carrier_path, carrier)]
    for cmd in sorted({r['command'] for r in cases}):
        name = f'{sandbox}{INPUT}/bin/{cmd}'
        install(image, elfs / cmd, name, '0100755')
        sources.append((image, name, elfs / cmd))
    specs = out / 'oci'
    specs.mkdir()
    body = '''#!/bin/sh
set -eu
umask 077
export LC_ALL=C
[ "$(uname -s):$(uname -r):$(uname -m)" = Linux:7.2.3:x86_64 ]
cd /opt/gvisor/bundle
mkdir -p /run/runsc /run/ltp-capture
mount -t ext4 /dev/vdb /run/ltp-capture
raw=/run/ltp-capture/raw
mkdir "$raw"
uname -a >"$raw/kernel-uname"
/usr/local/bin/runsc --version >"$raw/runsc.version"
grep -q '^runsc version release-20261116.0' "$raw/runsc.version"
printf 'case_name\tduration_seconds\tdeadline_signal\n' >"$raw/case-timing.tsv"
echo LTP_REVIEWED_CASES_BEGIN
'''
    for case in cases:
        name = case['name']
        conf = specs / f'{name}.json'
        conf.write_text(json.dumps(oci(case['command'], case['arguments']), indent=2) + '\n')
        install(image, conf, f'{bundle}/{name}.json')
        body += f'''id={name}
cp "$id.json" config.json
IFS=' ' read -r start _ </proc/uptime
rc=0
/bin/busybox timeout -s TERM -k 5 45 /usr/local/bin/runsc --platform=systrap --network=none --ignore-cgroups=true --root=/run/runsc run "ltp-$id" </dev/null >"$raw/$id.stdout" 2>"$raw/$id.stderr" || rc=$?
IFS=' ' read -r end _ </proc/uptime
elapsed=$(awk -v start="$start" -v end="$end" 'BEGIN {{printf "%.2f", end-start}}')
printf '%s\t%s\tunknown\n' "$id" "$elapsed" >>"$raw/case-timing.tsv"
printf '%s\n' "$rc" >"$raw/$id.exit"
printf 'LTP_REVIEWED_CASE_DONE %s %s\n' "$id" "$rc"
/usr/local/bin/runsc --root=/run/runsc delete -force "ltp-$id" >>"$raw/cleanup.stdout" 2>>"$raw/cleanup.stderr" || true
'''
    body += '''sync
umount /run/ltp-capture
echo LTP_REVIEWED_COMPLETE
'''
    driver = out / 'driver.sh'
    driver.write_text(body)
    install(image, driver, '/ltp-reviewed-gvisor')
    return '/bin/busybox sh /ltp-reviewed-gvisor', (None, '/raw'), sources


def legacy_counts(raw, name, stderr):
    # Some pinned 20260529 C programs still use test.h rather than the
    # modern summary-producing API. Require numbered, case-bound events;
    # exit 0 with just TINFO or no output never synthesizes a success.
    record = re.compile(rb'^' + re.escape(name.encode()) +
                        rb' +([1-9][0-9]*)(?:-([1-9][0-9]*))? +'
                        rb'(TPASS|TFAIL|TBROK|TCONF|TWARN) *: +[^\r\n]+$', re.M)
    counts = dict.fromkeys(COUNTERS, 0)
    streams = [matches for data in ((raw / f'{name}.stdout').read_bytes(), stderr)
               if (matches := record.findall(data))]
    if len(streams) != 1:
        return {}
    expected = 1
    for lo, hi, label in streams[0]:
        low, high = int(lo), int(hi or lo)
        # Legacy suites reset tst_count for a new mode (e.g. fcntl09
        # write-lock then read-lock). Otherwise numbering is consecutive.
        if low not in (1, expected) or high < low or high - low > 10000:
            return {}
        expected = high + 1
        counts[EVENT[label.decode()]] += high - low + 1
    return counts


def outcome(raw, name, rc, duration, signalled):
    content = (raw / f'{name}.stderr').read_bytes()
    m = SUMMARY.search(content)
    counts = (dict(zip(COUNTERS, (int(field) for field in m.groups()))) if m
              else legacy_counts(raw, name, content))
    deadline = (signalled is True or signalled is None and duration >= 45
                or any(s in content.splitlines() for s in TIMEOUT_LINES)
                or duration >= 44 and rc in (124, 137, 143) and not m)
    if deadline:
        return 'TIMEOUT', counts, 'deadline or LTP timer'
    if early_kernel_config(raw, name, rc):
        return 'CONF', {**dict.fromkeys(COUNTERS, 0), 'skipped': 1}, 'explicit early kernel prerequisite'
    if not counts or (m and not re.search(
            rb'^\S+\.c:\d+: TINFO: LTP version: 20260529$', content, re.M)):
        return 'BROK', counts, 'no usable modern summary or legacy numbered assertions'
    reason = '' if m else 'legacy numbered assertions'
    if rc < 0 or rc & 2 or counts['broken']:
        return 'BROK', counts, reason
    if rc & 1 or counts['failed']:
        return 'FAIL', counts, reason
    if rc & 4 or counts['warnings']:
        return 'WARN', counts, reason
    if counts['passed'] and counts['skipped']:
        return 'PARTIAL', counts, reason
    if counts['skipped'] and rc == 32:
        return 'CONF', counts, reason
    if counts['passed'] and rc == 0:
        return 'PASS', counts, reason
    return 'BROK', counts, 'status and assertion counts do not identify a pass'


def observations(output, cases, trace, filename='observations.tsv'):
    raw = output / 'raw'
    statuses = re.findall(r'^LTP_REVIEWED_CASE_DONE (\w+) (\d+)$', trace, re.M)
    with (raw / 'case-timing.tsv').open(newline='') as f:
        timing = list(csv.DictReader(f, delimiter='\t'))
    if [s[0] for s in statuses] != [r['name'] for r in cases] or [
            r['case_name'] for r in timing] != [r['name'] for r in cases]:
        raise ValueError('case captures do not match the reviewed plan')
    header = ('case_name', 'outcome', 'exit', 'duration_seconds', 'stdout_path', 'stderr_path',
              *COUNTERS, 'reason')
    with (output / filename).open('x', newline='') as f:
        table = csv.writer(f, delimiter='\t', lineterminator='\n')
        table.writerow(header)
        for (name, status), row in zip(statuses, timing):
            rc = int(status)
            duration = float(row['duration_seconds'])
            if ((raw / f'{name}.exit').read_text() != f'{rc}\n'
                    or not 0 <= rc <= 255 or not math.isfinite(duration) or duration < 0
                    or row['deadline_signal'] not in ('0', '1', 'unknown')
                    or not (raw / f'{name}.stdout').is_file()):
                raise ValueError(f'{name}: capture status or duration inconsistent')
            signalled = {'0': False, '1': True, 'unknown': None}[row['deadline_signal']]
            result, counts, reason = outcome(raw, name, rc, duration, signalled)
            table.writerow((name, result, rc, row['duration_seconds'],
                            f'raw/{name}.stdout', f'raw/{name}.stderr',
                            *(counts.get(k, '') for k in COUNTERS), reason))


def extract(image, source, output, cases, target):
    names = ['kernel-uname', 'case-timing.tsv'] + [
        f"{r['name']}.{suffix}" for r in cases for suffix in ('stdout', 'stderr', 'exit')]
    if target == 'gvisor':
        names += ['runsc.version', 'cleanup.stdout', 'cleanup.stderr']
    raw = output / 'raw'
    raw.mkdir()
    errors = []
    for name in names:
        try:
            fs(image, f'dump {source}/{name} {raw / name}')
        except RuntimeError as exc:
            errors.append(str(exc))
    if errors:
        raise RuntimeError('incomplete extraction: ' + '\n'.join(errors))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('target', choices=('linux', 'thekernel', 'gvisor'))
    for arg in ('state', 'frozen', 'review', 'build', 'work', 'output'):
        p.add_argument(f'--{arg}', required=True, type=Path)
    p.add_argument('--product', type=Path)
    a = p.parse_args()
    cases = plan(a.frozen, a.review)
    if (a.build / '.accepted').read_text() != MARKER:
        p.error('require an admitted guest ELF build')
    guarded()
    a.work.mkdir(mode=0o700)
    a.output.mkdir(mode=0o700)
    image, disk, runner, capture, sources = rootfs(a, cases)
    if a.target == 'thekernel':
        if a.product is None:
            p.error('--product required')
        kernel, esp = (a.product / n for n in ('kernel-x86_64', 'kernel-x86_64-drive.esp'))
        validate_thekernel_esp_kernel(kernel, esp)
    else:
        kernel, esp = (a.state / 'abi-work' / n for n in ('linux.bzImage', 'linux.esp'))
        validate_linux_esp_kernel(kernel, esp)
    commands = a.output / 'commands'
    commands.write_text(runner + '; ret=$?; printf "LTP_REVIEWED_GUEST_EXIT=%s\\n" "$ret"\n'
                        '/bin/busybox poweroff -f\nexit\n')
    (a.output / 'inputs.json').write_text(json.dumps(
        {'target': a.target, 'kernel': str(kernel), 'esp': str(esp), 'elfs': str(a.build / 'bin'),
         'plan': str(a.frozen / 'manifest.json'), 'memory': '2G', 'cpus': 2,
         'privilege': {'profile': 'nobody-v1', 'uid': 65534, 'gid': 65534,
                       'supplementary_gids': [65534],
                       'oci_no_new_privileges': a.target == 'gvisor'}}, indent=2) + '\n')
    result = run(RunConfig(arch='x86_64', kernel=kernel, esp=esp, rootfs=image, extra_block=disk,
                           extra_block_mode='rw', rootfs_mode='rw', workdir=a.work,
                           log_path=a.output / 'console.log', input_path=commands,
                           memory='2G', cpus=2, accel='kvm', graphics_profile='headless',
                           limits=RunLimits(total_timeout_secs=900),
                           interaction=Interaction(interactive=True, input_after_marker=SHELL_MARKER,
                                                   input_line_after_marker=SHELL_MARKER)))
    trace = result.log_path.read_text(errors='replace').replace('\r', '')
    if (a.work / 'kernel.log').is_file():
        shutil.copyfile(a.work / 'kernel.log', a.output / 'kernel.log')
    if 'LTP_REVIEWED_CASES_BEGIN' in trace.splitlines():
        extract(capture[0] or disk, capture[1], a.output, cases, a.target)
    if (not result.guest_clean_shutdown or result.error_message or result.runner_termination_reason
            or any(trace.splitlines().count(marker) != 1 for marker in
                   ('LTP_REVIEWED_CASES_BEGIN', 'LTP_REVIEWED_COMPLETE', 'LTP_REVIEWED_GUEST_EXIT=0'))):
        raise RuntimeError('incomplete or unclean guest capture; original diagnostics only')
    if a.target != 'thekernel':
        validate_linux_boot(trace, result.log_path)
        if '7.2.3' not in (a.output / 'raw/kernel-uname').read_text().split():
            raise RuntimeError('wrong native Linux release')
    for entry in sources:
        match_bytes(*entry)
    observations(a.output, cases, trace)
    print(f'{a.target}: captured all {len(cases)} reviewed cases')


if __name__ == '__main__':
    main()
