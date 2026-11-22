"""Inspect isolated errno diagnostics; this does not replace complete ABI acceptance."""

import argparse
from collections import Counter
from dataclasses import dataclass
import json
from pathlib import Path
import re

from derive import CONTROL_LABELS, require_count
from compare import MAX_ERRNO, OBS, SETUP, attach_release_profile, read_registry

STATUS = re.compile(r'DIAG_CASE ([0-9]{4}) ([a-z0-9_:A-Z]+) '
                    r'(exit|signal|timeout|fork-error|transport-error)=([0-9]{1,4}) wait=(-1|[0-9]{1,5})')
# These are the only currently reviewed partial bindings. They are fixed before
# observing a target: pending-signal wait has no fd or cwd setup; fchdir uses a
# descriptor/dir recipe, not a pipe or positioned I/O. Unknown relevance fails
# closed if any nominal control failed.
PARTIAL = {
    'rt_sigtimedwait:' + label: ('rt_sigtimedwait',) for label in (
        'WRONG_SIGSET_SIZE', 'UNREADABLE_WAIT_SIGSET', 'UNREADABLE_WAIT_TIMEOUT',
        'INVALID_WAIT_TIMEOUT', 'WRONG_SIGSET_SIZE_AND_UNREADABLE_WAIT_SIGSET',
        'WRONG_SIGSET_SIZE_AND_UNREADABLE_WAIT_TIMEOUT',
        'UNREADABLE_WAIT_SIGSET_AND_INVALID_WAIT_TIMEOUT',
    )
} | {
    'fchdir:MISSING_FD': ('fchdir', 'fd_table'),
    'fchdir:NOT_DIR_FD': ('fchdir', 'fd_table'),
}


class CaptureError(ValueError):
    pass


@dataclass(frozen=True)
class Result:
    label: str
    status: str
    kind: str
    value: int | None = None
    wait_raw: int | None = None


def capture_file(root, name):
    path = root / name
    if not path.is_file() or path.is_symlink():
        raise CaptureError(f'missing or nonregular capture {path}')
    return path


def ascii_lines(raw):
    if raw and not raw.endswith(b'\n'):
        return None
    try:
        return raw.decode('ascii').split('\n')[:-1]
    except UnicodeDecodeError:
        return None


def observation(line, label):
    match = OBS.fullmatch(line)
    if match is None or match[1] != label:
        return None
    rc, errno = int(match[2]), int(match[3])
    if rc > 2**63 - 1 or errno > MAX_ERRNO or (rc == -1) != (errno != 0):
        return None
    return errno


def interpret(label, status, code, lines, control, wait):
    raw_status = f'{status}={code}'
    if status == 'exit' and lines is not None:
        if control:
            if code == 0 and lines == [f'ERRNO_CONTROL {label} pass']:
                return Result(label, raw_status, 'control-pass', wait_raw=wait)
            if code == 1 and lines == [f'ERRNO_CONTROL {label} fail']:
                return Result(label, raw_status, 'control-fail', wait_raw=wait)
        else:
            errno = observation(lines[0], label) if lines else None
            if code == 0 and len(lines) == 1 and errno is not None:
                return Result(label, raw_status, 'observed', errno, wait)
            if code == 1 and lines and (setup := SETUP.fullmatch(lines[-1])) and setup[1] == label:
                if len(lines) == 1:
                    return Result(label, raw_status, 'unexercised', wait_raw=wait)
                if len(lines) == 2 and errno is not None:
                    return Result(label, raw_status, 'cleanup-error', wait_raw=wait)
    return Result(label, raw_status, 'invalid', wait_raw=wait)


def read_capture(root, exit_status, labels, *, control=False):
    ledger = ascii_lines(capture_file(root, 'status').read_bytes())
    if (ledger is None or len(ledger) != len(labels) + 1
            or ledger[-1] != f'DIAG_COMPLETE {len(labels)}'):
        raise CaptureError(f'{root}: incomplete or malformed diagnostic status; expected {len(labels)} cases')
    rows, child_failed = [], False
    for index, label in enumerate(labels):
        match = STATUS.fullmatch(ledger[index])
        if match is None or (match[1], match[2]) != (f'{index:04d}', label):
            raise CaptureError(f'{root}: missing, unknown, or out-of-order status for {label}')
        status, code, wait = match[3], int(match[4]), int(match[5])
        if (status == 'exit' and (code > 255 or wait != code << 8)) or (
            status in ('signal', 'timeout') and (not 1 <= code <= 64 or (wait & 127) != code)
        ) or (status in ('fork-error', 'transport-error') and not 0 < code <= MAX_ERRNO) or (
            (status == 'fork-error') != (wait == -1) or wait > 65535
        ):
            raise CaptureError(f'{root}: impossible child status for {label}')
        child_failed |= status != 'exit' or code != 0
        raw = capture_file(root, f'{index:04d}.stdout').read_bytes()
        capture_file(root, f'{index:04d}.stderr')
        rows.append(interpret(label, status, code, ascii_lines(raw), control, wait))
    if exit_status != int(child_failed):
        raise CaptureError(f'{root}: actual driver exit contradicts complete child-status records')
    return rows


def report(cases, linux, target, linux_controls, target_controls, profile=None):
    passed = {r.label for r in target_controls if r.kind == 'control-pass'}
    oracle_ok = (all(r.kind == 'control-pass' for r in linux_controls)
                 and all(expected.unscored is None and r.kind == 'observed' and r.value == expected.expected_errno
                         for expected, r in zip(cases.values(), linux)))
    all_controls = len(passed) == len(CONTROL_LABELS)
    if (tuple(r.label for r in linux) != tuple(cases) or tuple(r.label for r in target) != tuple(cases)
            or tuple(r.label for r in linux_controls) != CONTROL_LABELS
            or tuple(r.label for r in target_controls) != CONTROL_LABELS):
        raise CaptureError('comparison requires every ordered case and control on both sides')
    rows, absent = [], Counter()
    for a, b in zip(linux, target):
        expected, prereqs = cases[a.label], PARTIAL.get(a.label)
        if b.kind != 'observed':
            outcome = b.kind
        elif not oracle_ok:
            outcome = 'unscorable-reference'
        elif not all_controls and (prereqs is None or not set(prereqs) <= passed):
            outcome = 'failed-or-unreviewed-prerequisite'
        elif a.value == b.value:
            outcome = 'numeric-match'
        elif expected.absence(profile, b.value):
            outcome = 'documented-unsupported'
        else:
            outcome = 'numeric-difference'
        if a.kind == b.kind == 'observed':
            raw = 'numeric-match' if a.value == b.value else 'numeric-difference'
        else:
            raw = 'no-paired-numeric'
            absent[f'linux={a.kind},target={b.kind}'] += 1
        rows.append({'label': a.label, 'expected_errno': expected.expected_errno,
                     'linux': a.__dict__, 'target': b.__dict__, 'outcome': outcome, 'raw_numeric_outcome': raw})
    counts = Counter(row['outcome'] for row in rows)
    full = oracle_ok and all_controls and all(r.kind == 'observed' for r in target)
    return {
        'lane': 'isolated-diagnostic', 'expected_cases': len(cases),
        'comparison_scope': 'complete' if full else 'partial-diagnostic' if oracle_ok else 'uncalibrated',
        'linux_calibrated': oracle_ok, 'all_target_controls_pass': all_controls,
        'complete_diagnostic_comparison': full,
        'counts': dict(counts),
        'raw_numeric_not_validated_coverage': {
            'counts': dict(Counter(row['raw_numeric_outcome'] for row in rows)),
            'no_pair_by_state': dict(absent),
        },
        'linux_controls': [r.__dict__ for r in linux_controls],
        'target_controls': [r.__dict__ for r in target_controls], 'cases': rows,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--expected-cases', type=int, required=True, help='independent size of frozen cohort')
    parser.add_argument('--registry', required=True, type=Path)
    parser.add_argument('--linux', required=True, type=Path, help='Linux guest directory containing cases/ and controls/')
    parser.add_argument('--target', required=True, type=Path, help='target guest directory containing cases/ and controls/')
    for side in ('linux', 'target'):
        for lane in ('cases', 'controls'):
            parser.add_argument(f'--{side}-{lane}-exit', type=int, required=True, help='actual diagnostic driver exit status')
    parser.add_argument('--target-profile', help='independently verified release profile')
    parser.add_argument('--profile-file', type=Path)
    args = parser.parse_args()
    try:
        cases = read_registry(args.registry)
        require_count(cases, args.expected_cases)
        if not PARTIAL.keys() <= cases.keys():
            raise CaptureError('missing previously registered partial-control bindings')
        if bool(args.target_profile) != bool(args.profile_file):
            raise CaptureError('use --target-profile with --profile-file or neither')
        if args.profile_file:
            cases = attach_release_profile(cases, args.profile_file, args.target_profile)
        linux = read_capture(args.linux / 'cases', args.linux_cases_exit, tuple(cases))
        target = read_capture(args.target / 'cases', args.target_cases_exit, tuple(cases))
        linux_controls = read_capture(args.linux / 'controls', args.linux_controls_exit, CONTROL_LABELS, control=True)
        target_controls = read_capture(args.target / 'controls', args.target_controls_exit, CONTROL_LABELS, control=True)
        result = report(cases, linux, target, linux_controls, target_controls, args.target_profile)
    except (OSError, ValueError) as error:
        parser.exit(2, f'diagnostic capture (expected {args.expected_cases} fixed cases): {error}\n')
    print(json.dumps(result, indent=2))
    if not result['complete_diagnostic_comparison']:
        return 2
    if result['counts'].get('numeric-difference'):
        return 1
    if result['counts'].get('documented-unsupported'):
        return 3
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
