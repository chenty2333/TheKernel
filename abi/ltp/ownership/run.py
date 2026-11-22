"""In guest only: run one previously reviewed ownership profile on one target."""

import argparse
import json
from pathlib import Path
import re
import shutil
import sys

from freeze import PROFILES

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import run_reviewed as common  # noqa: E402

CARRIER = '/ltp-carrier'
BUNDLE_ROOT = '/opt/gvisor/bundle/rootfs'
PRODUCT = 'round4/fixed-31259e91-shell-mem1g'
CAPS = ['CAP_CHOWN', 'CAP_DAC_OVERRIDE', 'CAP_FOWNER', 'CAP_FSETID', 'CAP_SETUID', 'CAP_SETGID']
PASSWD = 'root:!:0:0:LTP root:/var/empty:/bin/sh\nnobody:!:65534:65534:LTP nobody:/var/empty:/bin/sh\n'
GROUP = 'root:!:0:\nusers:!:100:\nnobody:!:65534:\n'


def add(image, source, guest, mode='0100644', *, replace=False):
    if replace:
        common.fs(image, f'rm {guest}', write=True)
    common.install(image, source, guest, mode)
    return (image, guest, source)


def ownership_oci(make_oci, profile, name, argv):
    spec = make_oci(name, argv)
    proc = spec['process']
    executable = f'{common.INPUT}/bin/{name}'
    if argv or proc['args'][-1] != executable:
        raise ValueError('ownership requires the exact no-argument carrier invocation')
    proc['args'][-1:] = [f'{CARRIER}/busybox', 'sh', f'{CARRIER}/preflight.sh', profile, executable]
    if profile == 'root':
        proc['user'] = {'uid': 0, 'gid': 0, 'additionalGids': [0]}
        for key in ('bounding', 'permitted', 'effective'):
            proc['capabilities'][key] = CAPS
    return spec


def stage(args, cases):
    make_oci = common.oci
    if args.target == 'gvisor':
        common.oci = lambda name, argv: ownership_oci(make_oci, args.profile, name, argv)
    try:
        img, disk, command, capture, original = common.rootfs(args, cases)
    finally:
        common.oci = make_oci
    sources = list(original)
    if args.target == 'gvisor':
        prefix = BUNDLE_ROOT
        if args.profile == 'root':
            for field, number in (('uid', '0'), ('gid', '0'), ('mode', '040755')):
                common.fs(img, f'set_inode_field {prefix}{common.SCRATCH} {field} {number}', write=True)
    else:
        prefix = ''
        common.fs(img, f'mkdir {CARRIER}', write=True)
        binary = args.work / 'carrier-busybox'
        gvisor_seed = args.state / f'{common.GVISOR}/rootfs.img'
        common.fs(gvisor_seed, f'dump /bin/busybox {binary}')
        sources.append(add(img, binary, CARRIER + '/busybox', '0100755'))
        # Keep the shared transport importable but execute only the new adapter.
        sources.append(add(img, HERE.parent / 'guest_reviewed.py', CARRIER + '/guest_reviewed.py'))
        sources.append(add(img, HERE / 'guest.py', CARRIER + '/guest.py'))
        command = f'/usr/bin/python3 -B {CARRIER}/guest.py {args.profile}'
    sources.append(add(img, HERE / 'preflight.sh', prefix + CARRIER + '/preflight.sh'))
    sources.append(add(img, args.identity, prefix + CARRIER + '/groups', '0100555'))
    for name, text in (('passwd', PASSWD), ('group', GROUP)):
        source = args.output / name
        source.write_text(text, encoding='ascii')
        sources.append(add(img, source, f'{prefix}/etc/{name}', replace=True))
    for item in sources:
        common.match_bytes(*item)
    return img, disk, command, capture, sources


def require_profile(output, cases, profile):
    expected = b'OWNERSHIP_CREDENTIALS_OK ' + (b'0' if profile == 'root' else b'65534')
    for case in cases:
        status = output / 'raw' / f"{case['name']}.stderr"
        lines = status.read_bytes().splitlines()
        if lines.count(expected) != 1:
            raise ValueError(f"{case['name']}: profile was not verified; capture is not comparable")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('profile', choices=tuple(PROFILES))
    p.add_argument('target', choices=('linux', 'thekernel', 'gvisor'))
    p.add_argument('--state', type=Path, required=True)
    p.add_argument('--batch', required=True)
    p.add_argument('--build-batch', required=True)
    a = p.parse_args()
    if not all(re.fullmatch(r'[a-z0-9][a-z0-9-]{0,48}', b) for b in (a.batch, a.build_batch)):
        p.error('expected valid ownership batches')
    a.state = a.state.resolve()
    if a.state != Path.home() / '.cache/thekernel-targets/refactor-engineering':
        p.error('wrong private state root')
    private = a.state / 'round4/continuation/ltp-ownership' / a.batch
    durable = Path.home() / 'Documents/TheKernel/abi-results/round4/continuation/ltp/ownership' / a.batch
    a.frozen = durable / 'frozen' / a.profile
    a.review = a.frozen / 'review.tsv'
    a.build = private.parent / a.build_batch / 'build'
    a.identity = private / 'groups'
    if (private / 'groups.accepted').read_text() != common.MARKER:
        p.error('require admitted supplementary-group reader')
    compiled_plan = durable.parent / a.build_batch / 'frozen' / 'build-only'
    for name in ('manifest.json', 'review.tsv', 'screen.tsv'):
        if (compiled_plan / name).read_bytes() != (durable / 'frozen' / 'build-only' / name).read_bytes():
            p.error('the accepted ELF build was frozen from different reviewed inputs')
    a.work = private / f'{a.profile}-{a.target}'
    a.output = durable / a.profile / a.target
    cases = common.plan(a.frozen, a.review)
    if len(cases) != PROFILES[a.profile][2] or json.loads(
            (a.frozen / 'manifest.json').read_text()).get('ownership_profile') != a.profile:
        p.error('wrong ownership profile manifest')
    if (a.build / '.accepted').read_text() != common.MARKER:
        p.error('require the admitted guest-only ELF build')
    if a.target != 'linux':
        calibration = durable / a.profile / 'linux'
        if ((calibration / '.accepted').read_text() != common.MARKER
                or (calibration / 'guard.exit').read_text() != '0\n'):
            p.error('require the matching Linux calibration')
        require_profile(calibration, cases, a.profile)
    common.guarded()
    a.work.mkdir(mode=0o700)
    a.output.mkdir(mode=0o700)
    img, disk, command, capture, sources = stage(a, cases)
    if a.target == 'thekernel':
        kernel, esp = (a.state / PRODUCT / name for name in ('kernel-x86_64', 'kernel-x86_64-drive.esp'))
        common.validate_thekernel_esp_kernel(kernel, esp)
    else:
        kernel, esp = (a.state / 'abi-work' / name for name in ('linux.bzImage', 'linux.esp'))
        common.validate_linux_esp_kernel(kernel, esp)
    commands = a.output / 'commands'
    commands.write_text(command + '; ret=$?; printf "LTP_REVIEWED_GUEST_EXIT=%s\\n" "$ret"\n'
                        '/bin/busybox poweroff -f\nexit\n')
    (a.output / 'inputs.json').write_text(json.dumps({
        'profile': a.profile, 'target': a.target, 'kernel': str(kernel), 'esp': str(esp),
        'credentials': {'uid': 0 if a.profile == 'root' else 65534,
                        'gid': 0 if a.profile == 'root' else 65534,
                        'supplementary': [0 if a.profile == 'root' else 65534]},
        'elfs': str(a.build / 'bin'), 'plan': str(a.frozen / 'manifest.json'), 'network': 'none',
        'memory': '2G', 'cpus': 2, 'profile_preflight': 'proc uid/gid and actual getgroups at each invocation',
    }, indent=2) + '\n')
    common.guarded()  # also recheck memory immediately before opening a VM
    result = common.run(common.RunConfig(
        arch='x86_64', kernel=kernel, esp=esp, rootfs=img, extra_block=disk,
        extra_block_mode='rw', rootfs_mode='rw', workdir=a.work, log_path=a.output / 'console.log',
        input_path=commands, memory='2G', cpus=2, accel='kvm', graphics_profile='headless',
        qemu_binary=str(HERE / 'qemu-offline.py'), limits=common.RunLimits(total_timeout_secs=900),
        interaction=common.Interaction(interactive=True, input_after_marker=common.SHELL_MARKER,
                                       input_line_after_marker=common.SHELL_MARKER)))
    trace = result.log_path.read_text(errors='replace').replace('\r', '')
    if (a.work / 'kernel.log').is_file():
        shutil.copyfile(a.work / 'kernel.log', a.output / 'kernel.log')
    if 'LTP_REVIEWED_CASES_BEGIN' in trace.splitlines():
        common.extract(capture[0] or disk, capture[1], a.output, cases, a.target)
    if (not result.guest_clean_shutdown or result.error_message or result.runner_termination_reason
        or any(trace.splitlines().count(marker) != 1 for marker in
               ('LTP_REVIEWED_CASES_BEGIN', 'LTP_REVIEWED_COMPLETE', 'LTP_REVIEWED_GUEST_EXIT=0'))):
        raise RuntimeError('incomplete or unclean guest capture; no comparison')
    if a.target != 'thekernel':
        common.validate_linux_boot(trace, result.log_path)
    for item in sources:
        common.match_bytes(*item)
    common.observations(a.output, cases, trace)
    require_profile(a.output, cases, a.profile)
    print(f'{a.target}/{a.profile}: captured all {len(cases)} verified-identity invocations')


if __name__ == '__main__':
    main()
