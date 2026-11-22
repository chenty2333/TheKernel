"""Freeze and read the separate, fixed-435 prerequisite diagnostic lane."""

import argparse
from collections import Counter
from enum import StrEnum
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from derive import (CONTROL_LABELS, canonical, fixture_blocks, generate_controls,
                    generate_fixtures, require_count)
from read import CaptureError, capture_file, read_capture, read_registry, report

COUNT = 435
MANIFEST = HERE / 'fixtures.tsv'
RECIPES = {
    'wait_signal': r'\bprepare_wait_signal\(&wait_signal\)',
    'saved_cwd': r'\bfchdir\(saved_cwd\)',
    'seek_pipe': r'\bpipe\(seek_pipe\)',
    'null_read': r'\bint control_fd = open\("/dev/null"',
    'null_read_write': r'\bint discard_fd = open\("/dev/null"',
    'directory_fd': r'\bint directory_fd = open\("\."',
    'temporary_regular': r'\bregular_file = tmpfile\(',
    'proc_fd_path': r'"/proc/self/fd/%d"',
    'private_dir': r'\bmkdtemp\(private_dir\)',
    'new_timerfd': r'\blong timer_fd = syscall\(SYS_timerfd_create,',
    'new_posix_timer': r'\bsyscall\(SYS_timer_create,.*&timer_id',
    'dup_target': r'\bint dup_target = dup\(',
    'child': r'\bpid_t child_pid = fixture_child\(',
}


class Outcome(StrEnum):
    MATCH = 'numeric-match'
    DIFFERENCE = 'numeric-difference'
    BLOCKED = 'failed-prerequisite'
    REFERENCE = 'unscorable-reference'


def fixture_policy(label, body):
    # Presence is determined by executable setup and cleanup, not by the case
    # label's spelling or the errno (including the spelling FULL_TABLE).
    fills = re.findall(r'\bprepare_fds\(([^)]*)\)', body)
    if fills not in (['0'], ['1']):
        raise CaptureError(f'{label}: expected exactly one recognized descriptor-state setup')
    setup = {name for name, pattern in RECIPES.items() if re.search(pattern, body)}
    syscall = label.split(':', 1)[0]
    controls = set()
    if 'wait_signal' in setup:
        controls.add('rt_sigtimedwait')
    if fills == ['1']:
        controls.add('fd_table')
    if 'seek_pipe' in setup or syscall in ('pwrite64', 'pread64'):
        # The historic positioned-I/O control also includes the pipe positive
        # control; do not separately promote the pipe sub-check to a pass.
        controls.add('pwrite64')
    if 'saved_cwd' in setup or syscall == 'fchdir':
        controls.add('fchdir')
    return '+'.join(sorted(setup)) or 'none', tuple(c for c in CONTROL_LABELS if c in controls)


def inventory(source, registry):
    require_count(registry['cases'], COUNT)
    lines = ['label\tsetup_cleanup\tcontrols']
    for label, body in fixture_blocks(source, registry):
        recipe, controls = fixture_policy(label, body)
        lines.append(f'{label}\t{recipe}\t{",".join(controls) or "none"}')
    return '\n'.join(lines) + '\n'


def validated_metadata(frozen, controls, spec):
    source, control_source, registry = canonical(spec)
    if not capture_file(frozen, '.accepted').stat().st_size:
        raise CaptureError('missing original 435-input acceptance receipt')
    if (capture_file(frozen, 'errno-standalone.c').read_bytes() != source.encode()
            or json.loads(capture_file(frozen, 'registry.json').read_bytes()) != registry
            or controls.read_bytes() != control_source.encode()):
        raise CaptureError('canonical fixtures, controls or registry differ from accepted originals')
    return source, control_source, registry


def load_policy(cases, manifest):
    policy = {}
    lines = manifest.read_text(encoding='ascii').splitlines()
    if lines[:1] != ['label\tsetup_cleanup\tcontrols']:
        raise CaptureError('missing frozen prerequisite manifest header')
    for line in lines[1:]:
        label, recipe, names = line.split('\t')
        controls = () if names == 'none' else tuple(names.split(','))
        if (label in policy or not recipe
                or controls != tuple(c for c in CONTROL_LABELS if c in controls)):
            raise CaptureError(f'{label}: invalid or duplicate frozen binding')
        policy[label] = (recipe, controls)
    if tuple(policy) != tuple(cases):
        raise CaptureError('manifest must bind every ordered frozen label exactly once')
    return policy


def classify(kind, linux_errno, target_errno, required, passing, calibrated):
    if kind != 'observed':
        return kind
    if not calibrated:
        return Outcome.REFERENCE
    if not set(required) <= passing:
        return Outcome.BLOCKED
    return Outcome.MATCH if linux_errno == target_errno else Outcome.DIFFERENCE


def driver_exit(root, lane):
    raw = capture_file(root, lane + '.exit').read_bytes()
    if not re.fullmatch(rb'(?:0|[1-9][0-9]{0,2})\n', raw) or int(raw) > 255:
        raise CaptureError(f'{root}: invalid actual {lane} driver exit')
    return int(raw)


def capture(root, cases):
    return (
        read_capture(root / 'cases', driver_exit(root, 'cases'), tuple(cases)),
        read_capture(root / 'controls', driver_exit(root, 'controls'), CONTROL_LABELS, control=True),
    )


def calibration(cases, linux, controls):
    bad_cases = [r.label for r in linux if (r.kind != 'observed'
                 or cases[r.label].unscored is not None or r.value != cases[r.label].expected_errno)]
    bad_controls = [r.label for r in controls if r.kind != 'control-pass']
    return {'calibrated': not (bad_cases or bad_controls),
            'cases_calibrated': len(linux) - len(bad_cases), 'failing_cases': bad_cases,
            'passing_controls': len(controls) - len(bad_controls), 'failing_controls': bad_controls}


def comparison(cases, policy, linux, target, linux_controls, target_controls):
    strict = report(cases, linux, target, linux_controls, target_controls)
    passing = {r.label for r in target_controls if r.kind == 'control-pass'}
    counts, rows = Counter(), []
    for old in strict['cases']:
        label = old['label']
        recipe, required = policy[label]
        outcome = classify(old['target']['kind'], old['linux']['value'], old['target']['value'],
                           required, passing, strict['linux_calibrated'])
        counts[outcome] += 1
        rows.append({**old, 'strict_outcome': old['outcome'], 'outcome': outcome,
                     'setup_cleanup': recipe, 'required_controls': required,
                     'failed_required_controls': [c for c in required if c not in passing]})
    return {
        'lane': 'isolated-fixture-prerequisites-435', 'official_conformance': False,
        **{key: strict[key] for key in (
            'expected_cases', 'linux_calibrated', 'all_target_controls_pass',
            'linux_controls', 'target_controls', 'raw_numeric_not_validated_coverage')},
        'counts': dict(counts), 'strict_same_capture': {
            'comparison_scope': strict['comparison_scope'],
            'complete_diagnostic_comparison': strict['complete_diagnostic_comparison'],
            'counts': strict['counts'],
        },
        'cases': rows,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest='mode', required=True)
    for name in ('inventory', 'prepare'):
        action = modes.add_parser(name)
        action.add_argument('--frozen-inputs', type=Path, required=True)
        action.add_argument('--control-source', type=Path, required=True)
        action.add_argument('--spec', type=Path, required=True)
        if name == 'prepare':
            action.add_argument('--output', type=Path, required=True)
    action = modes.add_parser('read')
    action.add_argument('--registry', type=Path, required=True)
    action.add_argument('--linux', type=Path, required=True, help='Linux capture results/ directory')
    action.add_argument('--target', type=Path, help='target capture results/ directory')
    args = parser.parse_args()
    try:
        if args.mode == 'read':
            cases = read_registry(args.registry)
            require_count(cases, COUNT)
            policy = load_policy(cases, MANIFEST)
            linux, controls = capture(args.linux, cases)
            if not args.target:
                calibrated = calibration(cases, linux, controls)
                print(json.dumps(calibrated, indent=2))
                return 0 if calibrated['calibrated'] else 2
            target, target_controls = capture(args.target, cases)
            result = comparison(cases, policy, linux, target, controls, target_controls)
            print(json.dumps(result, indent=2))
            return 0 if result['linux_calibrated'] else 2

        source, control_source, registry = validated_metadata(args.frozen_inputs, args.control_source, args.spec)
        table = inventory(source, registry)
        if args.mode == 'inventory':
            print(table, end='')
            return 0
        if table != MANIFEST.read_text(encoding='ascii'):
            raise CaptureError('actual canonical fixtures differ from the frozen individual bindings')
        out = args.output.resolve()
        if not out.is_relative_to('/home') or out.is_relative_to(args.frozen_inputs.resolve()):
            raise CaptureError('output must be a separate new directory under /home')
        out.mkdir(mode=0o700)
        (out / 'fixtures.c').write_text(generate_fixtures(source, registry))
        (out / 'controls.c').write_text(generate_controls(control_source))
        return 0
    except (OSError, ValueError) as error:
        parser.exit(2, f'prerequisite diagnostic: {error}\n')


if __name__ == '__main__':
    raise SystemExit(main())
