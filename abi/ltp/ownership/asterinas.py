"""Run one separately calibrated ownership profile with the Asterinas carrier."""
import argparse
import importlib.util
import json
from pathlib import Path
import re
import shutil
import tempfile

import run as ownership

HERE = Path(__file__).resolve().parent
transport_spec = importlib.util.spec_from_file_location(
    'accepted_asterinas_transport', HERE.parent / 'asterinas/run.py')
transport = importlib.util.module_from_spec(transport_spec)
transport_spec.loader.exec_module(transport)


def credentials(profile):
    target = 0 if profile == 'root' else 65534
    return {'uid': target, 'gid': target, 'supplementary': [target]}


def accepted(path):
    return ((path / '.accepted').read_text() == ownership.common.MARKER
            and (path / 'guard.exit').read_text() == '0\n')


def preflight_proof(path, profile):
    marker = f"OWNERSHIP_CREDENTIALS_OK {credentials(profile)['uid']}".encode()
    return ((path / 'raw/preflight.stderr').read_bytes().splitlines() == [marker]
            and (path / 'console.log').read_bytes().splitlines().count(
                b'LTP_REVIEWED_ASTERINAS_OWNERSHIP_ACCOUNTS_OK') == 1)


def stage(args, stage_runtime):
    def install(seed, path):
        stage_runtime(seed, path)
        (path / 'guest.py').rename(path / 'asterinas_tools.py')
        (path / 'collect.sh').rename(path / 'collect-base.sh')
        for src, name, mode in (
                (HERE / 'guest.py', 'ownership_guest.py', 0o444),
                (HERE / 'asterinas_guest.py', 'guest.py', 0o444),
                (HERE / 'asterinas_collect.sh', 'collect.sh', 0o444),
                (HERE / 'preflight.sh', 'preflight.sh', 0o444),
                (args.groups, 'groups', 0o555)):
            shutil.copyfile(src, path / name)
            (path / name).chmod(mode)
        for name, text in (
                ('ownership-mode', f'{args.mode} {args.profile}\n'),
                ('ownership-passwd', ownership.PASSWD),
                ('ownership-group', ownership.GROUP)):
            (path / name).write_text(text)
            (path / name).chmod(0o444)
        args.staged = path
    return install


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('profile', choices=tuple(ownership.PROFILES))
    parser.add_argument('mode', choices=('preflight', 'cases'))
    parser.add_argument('--batch', required=True)
    args = parser.parse_args()
    if not re.fullmatch(r'[a-z0-9][a-z0-9-]{0,48}', args.batch):
        parser.error('invalid fresh batch label')
    ownership.common.guarded()
    args.state = Path.home() / '.cache/thekernel-targets/refactor-engineering'
    cache = args.state / 'round4/continuation/ltp-ownership'
    results = Path.home() / 'Documents/TheKernel/abi-results/round4/continuation/ltp/ownership'
    baseline = results / 'day17-d'
    args.frozen = baseline / 'frozen' / args.profile
    args.build = cache / 'day17-c/build'
    args.groups = cache / 'day17-d/groups'
    if any(p.read_text() != ownership.common.MARKER for p in
           (args.build / '.accepted', cache / 'day17-d/groups.accepted')):
        raise ValueError('accepted frozen workload and groups helper required')
    cases = ownership.common.plan(args.frozen, args.frozen / 'review.tsv')
    if len(cases) != ownership.PROFILES[args.profile][2]:
        raise ValueError('unexpected ownership inventory')
    manifest = args.frozen / 'manifest.json'
    linux_path = baseline / args.profile / 'linux'
    linux, _ = transport.lane(linux_path, manifest.read_bytes(),
                              [row['name'] for row in cases], 'observations.tsv')
    if (linux['target'], linux['memory'], linux['cpus'], linux['credentials'], linux['elfs']) != (
            'linux', '2G', 2, credentials(args.profile), str(args.build / 'bin')):
        raise ValueError('Linux ownership identity or exact input mismatch')
    ownership.require_profile(linux_path, cases, args.profile)
    args.output = results / args.batch / args.profile / args.mode
    args.work = cache / args.batch / f'{args.profile}-{args.mode}'
    if args.mode == 'cases':
        calibration = args.output.with_name('preflight')
        if not accepted(calibration) or not preflight_proof(calibration, args.profile):
            raise ValueError('matching admitted ownership preflight required')
    args.work.mkdir(mode=0o700, parents=True)
    args.output.mkdir(mode=0o700, parents=True)
    (args.output / 'inputs.json').write_text(json.dumps({
        'target': 'asterinas-v0.19.0', 'profile': args.profile, 'mode': args.mode,
        'plan': str(manifest), 'elfs': linux['elfs'] if args.mode == 'cases' else None,
        'memory': '2G', 'cpus': 2, 'credentials': credentials(args.profile),
    }, indent=2) + '\n')
    transport.stage_runtime = stage(args, transport.stage_runtime)
    verify_inputs = transport.verify_inputs

    def verify(drive, plan, elfs, selected):
        verify_inputs(drive, plan, elfs, selected)
        for name in ('groups', 'preflight.sh', 'ownership-mode', 'ownership-passwd', 'ownership-group',
                     'ownership_guest.py', 'guest.py', 'collect.sh', 'collect-base.sh', 'asterinas_tools.py'):
            transport.match_bytes(drive, '/' + name, args.staged / name)

    transport.verify_inputs = verify
    with tempfile.TemporaryDirectory(prefix='offline-', dir=args.work) as scratch:
        ownership.common.guarded()
        transport.attempt(args, Path(scratch), cases if args.mode == 'cases' else [])
    if args.mode == 'cases':
        ownership.require_profile(args.output, cases, args.profile)
    elif not preflight_proof(args.output, args.profile):
        raise ValueError('no exact ownership credential preflight')
    print(f'Asterinas/{args.profile}/{args.mode}: matching admitted fixture' + (
        ', captured all ' + str(len(cases)) if args.mode == 'cases' else ', no LTP ELF staged'))


if __name__ == '__main__':
    main()
