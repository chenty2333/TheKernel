"""Calibrate one immutable input set on Linux before looking at a candidate."""

import argparse
import json
from collections import Counter
from pathlib import Path
import sys

from compare import read_capture, read_registry, reason, unique_pairs
from generate_errno import LOCATION


def adjudications(path):
    if path is None:
        return {}
    rows = json.loads(path.read_text(encoding='utf8'), object_pairs_hook=unique_pairs)
    if not isinstance(rows, list):
        raise ValueError('triage must be an array of observation decisions')
    by_label = {}
    for r in rows:
        keys = {'label', 'kind', 'previous_errno', 'linux_errno', 'cause', 'why', 'source'}
        if not isinstance(r, dict) or set(r) != keys or not all(reason(r[k]) for k in ('label', 'cause', 'why', 'source')):
            raise ValueError('invalid triage record')
        if r['label'] in by_label or r['kind'] not in ('contract', 'fixture'):
            raise ValueError('duplicate observation decision or invalid kind')
        for k in ('previous_errno', 'linux_errno'):
            if type(r[k]) is not int or not 0 <= r[k] <= 4095:
                raise ValueError(f'invalid {k}')
        m = LOCATION.fullmatch(r['source'])
        if (not m or m[1].startswith('/') or '..' in Path(m[1]).parts
                or (m[3] and int(m[3]) < int(m[2]))):
            raise ValueError('provide a pinned Linux source location supporting the decision')
        by_label[r['label']] = r
    return by_label


def calibrate(cases, observed, decisions):
    result = []
    counts = Counter()
    causes = {'contract': set(), 'fixture': set()}
    pending = set(decisions)
    for label, case in cases.items():
        linux, want = observed[label].errno, case.expected_errno
        if case.unscored is not None:
            counts['observation_only'] += 1
        elif linux == want:
            counts['agree'] += 1
        else:
            entry = {'label': label, 'previous_errno': want, 'linux_errno': linux, 'kind': 'unclassified'}
            if label in decisions:
                d = decisions[label]
                if (d['previous_errno'], d['linux_errno']) != (want, linux):
                    raise ValueError(f'{label}: stale triage; errno pair no longer matches the capture')
                entry = d
                pending.remove(label)
                causes[d['kind']].add(d['cause'])
            counts[entry['kind']] += 1
            result.append(entry)
    if pending:
        raise ValueError(f'triage contradicts current input/capture: {sorted(pending)}')
    return {'observations': len(cases), **{k: counts[k] for k in
            ('agree', 'observation_only', 'contract', 'fixture', 'unclassified')},
            'distinct_contract_causes': len(causes['contract']), 'distinct_fixture_causes': len(causes['fixture']),
            'disagreements': result}


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--registry', required=True, type=Path)
    p.add_argument('--linux-exit', type=int, required=True)
    p.add_argument('--triage', type=Path, help='optional source-backed decisions for THIS pre-fix capture')
    p.add_argument('linux', type=Path, help='bare fixture stdout from the verified Linux 7.2.3 guest')
    a = p.parse_args(argv)
    try:
        cases = read_registry(a.registry)
        results = calibrate(cases, read_capture(a.linux, a.linux_exit, cases), adjudications(a.triage))
    except (ValueError, OSError) as e:
        print(f'calibration: {e}', file=sys.stderr)
        return 2
    print(json.dumps(results, indent=2))
    return int(bool(results['disagreements']))


if __name__ == '__main__':
    raise SystemExit(main())
