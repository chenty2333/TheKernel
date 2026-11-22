"""Join accepted direct-v1 captures of one reviewed LTP manifest."""

import argparse
from collections import Counter
import csv
import json
from pathlib import Path
import re

OUTCOMES = ('PASS', 'FAIL', 'BROK', 'CONF', 'WARN', 'TIMEOUT', 'PARTIAL')
COUNTERS = ('passed', 'failed', 'broken', 'skipped', 'warnings')
ACCEPTED = 'completed without a detected overlap\n'


def lane(path, manifest, names, readout):
    if ((path / '.accepted').read_text() != ACCEPTED
            or (path / 'guard.exit').read_text() != '0\n'):
        raise ValueError(f'{path}: no accepted transport')
    inputs = json.loads((path / 'inputs.json').read_text())
    if Path(inputs['plan']).read_bytes() != manifest:
        raise ValueError(f'{path}: captured another frozen manifest')
    with (path / readout).open(newline='') as f:
        rows = list(csv.DictReader(f, delimiter='\t'))
    if [r['case_name'] for r in rows] != names:
        raise ValueError(f'{path}: inventory incomplete or reordered')
    for name, row in zip(names, rows):
        raw = path / 'raw'
        if ((raw / f'{name}.exit').read_text() != row['exit'] + '\n'
                or row['outcome'] not in OUTCOMES
                or any(row[f'{suffix}_path'] != f'raw/{name}.{suffix}'
                       or not (raw / f'{name}.{suffix}').is_file() for suffix in ('stdout', 'stderr'))):
            raise ValueError(f'{path}: {name} lacks an original outcome')
    return inputs, rows


def counts(rows):
    values = Counter()
    assertions = Counter(dict.fromkeys(COUNTERS, 0))
    without_summary = 0
    for row in rows:
        values[row['outcome']] += 1
        cells = [row[key] for key in COUNTERS]
        if not any(cells):
            without_summary += 1
        elif not all(cell.isdecimal() for cell in cells):
            raise ValueError(f"{row['case_name']}: partial or invalid assertion counters")
        else:
            assertions.update(dict(zip(COUNTERS, map(int, cells))))
    return {'counts': dict.fromkeys(OUTCOMES, 0) | dict(values),
            'pass': values['PASS'], 'nonpass_including_timeout': values.total() - values['PASS'],
            'fail_including_timeout': values['FAIL'] + values['TIMEOUT'],
            'reported_assertions': dict(assertions), 'without_usable_assertion_counts': without_summary}


def early_kernel_config(raw, name, rc):
    """The pinned LTP version gate can emit TCONF before its version banner."""
    if rc != 32:
        return False
    out = (raw / f'{name}.stdout').read_bytes()
    err = (raw / f'{name}.stderr').read_bytes()
    return not out.strip() and re.fullmatch(
        rb'tst_test\.c:\d+: TCONF: The test requires kernel [0-9.]+ or newer\n'
        rb'(?:\nSummary:\npassed +0\nfailed +0\nbroken +0\nskipped +1\nwarnings +0\n)?\s*',
        err) is not None


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('manifest', type=Path)
    cli.add_argument('linux', type=Path)
    cli.add_argument('targets', nargs='+', type=Path)
    cli.add_argument('--readout', choices=('observations.tsv', 'observations-numbered.tsv'),
                     default='observations.tsv')
    args = cli.parse_args()
    manifest = args.manifest.read_bytes()
    plan = json.loads(manifest)
    if (plan.get('ltp_release'), plan.get('runner'), plan.get('suite')) != (
            '20260529', 'direct-v1', 'syscalls-reviewed'):
        cli.error('not the frozen reviewed direct-v1 cohort')
    names = [r['name'] for r in plan['cases']]
    native, linux = lane(args.linux, manifest, names, args.readout)
    if native['target'] != 'linux' or not names or len(set(names)) != len(names):
        cli.error('invalid Linux baseline or case manifest')
    exclusions = [{'case_name': r['case_name'], 'outcome': r['outcome']}
                  for r in linux if r['outcome'] != 'PASS']
    observed = {
        'ltp_release': plan['ltp_release'], 'suite': plan['suite'], 'planned': len(names),
        'comparison_denominator': len(names) - len(exclusions), 'linux_exclusions': exclusions,
        'all_invocations': {'linux': counts(linux)},
        'linux_passing_invocations': {}, 'cases': [dict(case_name=r['case_name'], linux=r['outcome'])
                                                  for r in linux],
    }
    for path in args.targets:
        target, rows = lane(path, manifest, names, args.readout)
        label = target['target']
        if label in observed['all_invocations'] or target['elfs'] != native['elfs']:
            cli.error('duplicate lane or different executable input')
        observed['all_invocations'][label] = counts(rows)
        observed['linux_passing_invocations'][label] = counts(
            b for a, b in zip(linux, rows) if a['outcome'] == 'PASS')
        for case, row in zip(observed['cases'], rows):
            case[label] = row['outcome']
    print(json.dumps(observed, indent=2))


if __name__ == '__main__':
    main()
