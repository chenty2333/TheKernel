"""Build only explicit, screened LTP leaf binaries in the native Linux guest."""

import argparse
import csv
import json
import os
from pathlib import Path
import re
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from screen import PLAIN, RELEASE, newer64_base

REPO = Path(__file__).resolve().parents[2]
SYSV_IPC_LEAVES = frozenset({'msgctl', 'msgget', 'msgrcv', 'msgsnd', 'semctl', 'semop', 'shmctl'})
sys.path.insert(0, str(REPO))
from tools.qemu_runner.boot_artifacts import validate_linux_boot, validate_linux_esp_kernel
from tools.qemu_runner.kernel_benchmark import SHELL_MARKER
from tools.qemu_runner.model import Interaction, RunLimits
from tools.qemu_runner.runner import RunConfig, run


def local(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def fs(img, operation, *, write=False):
    p = local('debugfs', *(['-w'] if write else []), '-R', operation, img,
              capture_output=True, text=True)
    errors = [s for s in p.stderr.splitlines() if not s.startswith('debugfs ')]
    if errors:
        raise RuntimeError(f'debugfs {operation}: {errors}')
    return p.stdout


def install(img, source, dest, mode='0100600'):
    fs(img, f'write {source} {dest}', write=True)
    fs(img, f'set_inode_field {dest} mode {mode}', write=True)


def guarded():
    if os.environ.get('ROUND4_GUARD_PID') != str(os.getppid()):
        raise RuntimeError('requires guarded, evaluator-owned execution')
    KiB = int(re.search(r'^MemAvailable:\s+(\d+) kB$', Path('/proc/meminfo').read_text(), re.M)[1])
    if KiB < 10 * 1024**2:
        raise RuntimeError('wait for >=10 GiB host memory before launching')
    os.umask(0o077)


def plan(frozen, review):
    manifest = json.loads((frozen / 'manifest.json').read_text())
    if (manifest.get('ltp_release'), manifest.get('suite'), manifest.get('runner')) != (
            RELEASE, 'syscalls-reviewed', 'direct-v1'):
        raise ValueError('unexpected frozen suite')
    with (frozen / 'screen.tsv').open(newline='') as f:
        screen = [row for row in csv.DictReader(f, delimiter='\t') if row['review_state'] == 'allowed']
    with review.open(newline='') as f:
        reviews = {row['case_name']: row for row in csv.DictReader(f, delimiter='\t')}
    expected = [dict(name=r['case_name'], command=r['command'], arguments=json.loads(r['args_json']))
                for r in screen]
    if not expected or expected != manifest['cases'] or set(reviews) != {r['name'] for r in expected}:
        raise ValueError('manifest does not match the frozen allow decisions')
    for row in expected:
        cmd = row['command']
        declared = reviews[row['name']]
        source = Path(declared['source'])
        parts = source.parts
        fields = (row['name'], cmd, *row['arguments'], *parts)
        stem = newer64_base(row['name'], cmd, row['arguments'], source) if cmd.endswith('_64') else cmd
        direct = len(parts) == 3 and (parts[0] == 'syscalls' or parts == ('ipc', 'pipeio', 'pipeio.c'))
        # LTP 20260529 nests the SysV leaves under syscalls/ipc. These
        # reviewed invocations are direct, no-argument, numbered family tests.
        sysv = (len(parts) == 4 and parts[:2] == ('syscalls', 'ipc') and parts[2] in SYSV_IPC_LEAVES
                and re.fullmatch(parts[2] + r'[0-9]+', cmd) and row['name'] == cmd and not row['arguments'])
        if (not (direct or sysv) or source.as_posix() != declared['source']
                or not all(PLAIN.fullmatch(field) for field in fields)
                or not all(re.fullmatch(r'[A-Za-z0-9_][A-Za-z0-9_.+-]*', field)
                           for field in (row['name'], cmd, parts[-2]))
                or stem is None or source.name != stem + '.c'):
            raise ValueError('only explicit reviewed leaf C test targets are supported')
        row['leaf'] = '/'.join(parts[:-1])
    return expected


def require_largefile_build(log, commands):
    """A real variant build includes both offset-64 compilation and linking."""
    built, linked = set(), set()
    for line in log.splitlines():
        args = line.split()
        if (not args or Path(args[0]).name not in ('gcc', 'cc')
                or '-o' not in args or args.index('-o') == len(args) - 1):
            continue
        product = Path(args[args.index('-o') + 1]).name
        stem = product.removesuffix('.o').removesuffix('_64')
        inputs = set(Path(token).name for token in args)
        if ('-c' in args and {'-D_FILE_OFFSET_BITS=64', '-DTST_USE_NEWER64_SYSCALL=1'} <= set(args)
                and product == stem + '_64.o' and stem + '.c' in inputs):
            built.add(stem + '_64')
        if '-c' not in args and product == stem + '_64' and product + '.o' in inputs:
            linked.add(product)
    if missing := set(commands) - (built & linked):
        raise RuntimeError('missing upstream _64 compile/link evidence: ' + ', '.join(sorted(missing)))


def guest_config(state, work, output, script, scratch, memory='2G'):
    k, esp = (state / 'abi-work' / name for name in ('linux.bzImage', 'linux.esp'))
    validate_linux_esp_kernel(k, esp)
    root = work / 'rootfs.ext4'
    local('cp', '--reflink=always', state / 'round3/podman-fix.aSwHIe/rootfs.ext4', root)
    install(root, script, '/ltp-build')
    commands = output / 'commands'
    commands.write_text('/bin/busybox sh /ltp-build; ret=$?; printf "LTP_BUILD_GUEST_EXIT=%s\\n" "$ret"\n'
                        '/bin/busybox poweroff -f\nexit\n')
    return RunConfig(arch='x86_64', kernel=k, esp=esp, rootfs=root, extra_block=scratch,
                     extra_block_mode='rw', rootfs_mode='rw', workdir=work,
                     log_path=output / 'console.log', input_path=commands, memory=memory,
                     cpus=2, accel='kvm', graphics_profile='headless',
                     limits=RunLimits(total_timeout_secs=600),
                     interaction=Interaction(interactive=True, input_after_marker=SHELL_MARKER,
                                             input_line_after_marker=SHELL_MARKER))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for arg in ('state', 'frozen', 'review', 'seed', 'work', 'output'):
        p.add_argument(f'--{arg}', required=True, type=Path)
    args = p.parse_args()
    cases = plan(args.frozen, args.review)
    guarded()
    args.work.mkdir(mode=0o700)
    args.output.mkdir(mode=0o700)
    scratch = args.work / 'build.ext4'
    local('cp', '--reflink=always', args.seed, scratch)
    script = args.output / 'guest-build.sh'
    body = '''#!/bin/sh
set -eu
umask 077
test "$(uname -s):$(uname -r):$(uname -m)" = Linux:7.2.3:x86_64
mnt=/mnt/ltp-build
mkdir -p "$mnt"
mount -t ext4 /dev/vdb "$mnt"
test "$(cat "$mnt/.ltp-eval-private")" = guard-owned-scratch
r="$mnt/alpine-build"
mount --bind /dev "$r/dev"
mount -t proc proc "$r/proc"
mkdir "$mnt/continuation-build" "$mnt/continuation-build/bin"
cd /
ret=0
chroot "$r" /bin/sh -s >"$mnt/continuation-build/build.stdout" 2>"$mnt/continuation-build/build.stderr" <<'LTP_BUILD' || ret=$?
set -eu
umask 022
root=/work/ltp-20260529-evaluator/src
cd "$root"
test "$(cat VERSION)" = 20260529
mkdir /work/continuation-elfs
'''
    by_leaf = {}
    for row in cases:
        by_leaf.setdefault(row['leaf'], {})[row['command']] = True
    for leaf, commands in sorted(by_leaf.items()):
        sub = 'testcases/kernel/' + leaf
        variants = [cmd for cmd in sorted(commands) if cmd.endswith('_64')]
        options = ''
        if variants:
            # Listing the configured targets prevents an implicit make rule
            # from synthesizing a test disabled by this release configuration.
            body += (f"targets=$(make -s --no-print-directory -C {sub} "
                     "--eval='screened-targets: ; @echo $(MAKE_TARGETS)' screened-targets)\n")
            for variant in variants:
                body += (f'case " $targets " in *" {variant} "*) ;; '
                         f'*) echo "LTP_VARIANT_NOT_CONFIGURED {variant}"; exit 1 ;; esac\n')
            options = 'VERBOSE=1 ' + ''.join(f'-W {cmd.removesuffix("_64")}.c ' for cmd in variants)
        body += f'make -j2 -C {sub} {options}' + ' '.join(sorted(commands)) + '\n'
        for command in sorted(commands):
            elf = f'{sub}/{command}'
            body += (f'test -x {elf}\n'
                     f'install -m 0755 {elf} /work/continuation-elfs/{command}\n')
    body += '''LTP_BUILD
printf '%s\n' "$ret" >"$mnt/continuation-build/build.exit"
if [ "$ret" = 0 ]; then
    cp -p "$r"/work/continuation-elfs/* "$mnt/continuation-build/bin/"
fi
sync
umount "$r/proc"
umount "$r/dev"
umount "$mnt"
[ "$ret" = 0 ] || exit "$ret"
echo LTP_BUILD_COMPLETE
'''
    script.write_text(body)
    result = run(guest_config(args.state, args.work, args.output, script, scratch))
    trace = result.log_path.read_text(errors='replace').replace('\r', '')
    validate_linux_boot(trace, result.log_path)
    for name in ('build.stdout', 'build.stderr', 'build.exit'):
        fs(scratch, f'dump /continuation-build/{name} {args.output / name}')
    if (not result.guest_clean_shutdown or result.error_message or result.runner_termination_reason
            or trace.splitlines().count('LTP_BUILD_COMPLETE') != 1
            or trace.splitlines().count('LTP_BUILD_GUEST_EXIT=0') != 1
            or (args.output / 'build.exit').read_text() != '0\n'):
        raise RuntimeError('no accepted guest build; existing output is diagnostic')
    binaries = args.work / 'bin'
    binaries.mkdir()
    commands = sorted({r['command'] for r in cases})
    variants = [cmd for cmd in commands if cmd.endswith('_64')]
    if variants:
        require_largefile_build((args.output / 'build.stdout').read_text(), variants)
    for cmd in commands:
        binary = binaries / cmd
        fs(scratch, f'dump /continuation-build/bin/{cmd} {binary}')
        phdr = local('readelf', '-lW', binary, capture_output=True, text=True).stdout
        dynamic = local('readelf', '-dW', binary, capture_output=True, text=True).stdout
        if 'INTERP' in phdr or '(NEEDED)' in dynamic or 'LOAD' not in phdr:
            raise RuntimeError(f'{binary.name}: expected static ELF')
    print(f'{len(cases)} reviewed invocations use {len(commands)} static ELFs in {binaries}')


if __name__ == '__main__':
    main()
