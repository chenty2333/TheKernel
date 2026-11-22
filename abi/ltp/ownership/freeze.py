"""Derive two non-overlapping invocations and one build selection from the reviewed leaves."""

import argparse
import csv
import json
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from screen import RELEASE, security_hit, suite
from build_reviewed import guarded, plan

PROFILES = {
    'root': ('root-ownership-v1', 'privileged', 31),
    'nobody': ('nobody-ownership-v1', 'nonroot', 6),
}


def rows(path):
    with path.open(newline='') as stream:
        return list(csv.DictReader(stream, delimiter='\t'))


def write_tsv(path, fields, items):
    with path.open('x', newline='') as stream:
        out = csv.DictWriter(stream, fieldnames=fields, delimiter='\t', lineterminator='\n')
        out.writeheader()
        out.writerows(items)


def verify_seed(seed, files):
    if (seed.parent / '.accepted').read_bytes() != b'completed without a detected overlap\n':
        raise ValueError('require the accepted native build seed')
    base = '/alpine-build/work/ltp-20260529-evaluator/src'
    for prefix, relative, local in files:
        raw = subprocess.check_output(['debugfs', '-R', f'cat {base}/{prefix}{relative}', seed],
                                      stderr=subprocess.DEVNULL)
        if not raw or raw != local.read_bytes():
            raise ValueError(f'build seed differs from reviewed source: {relative}')


def freeze(source, out, seed):
    if (source / 'VERSION').read_text().strip() != RELEASE:
        raise ValueError('wrong reviewed LTP release')
    indexed = tuple(suite((source / 'runtest/syscalls').read_text()))
    cve = {item for _, label, cmd, _ in suite((source / 'runtest/cve').read_text())
           for item in (label, Path(cmd).name)}
    checked = set()
    choices = {}
    files = [('', p, source / p) for p in ('VERSION', 'runtest/cve', 'runtest/syscalls')]
    for profile, (identity, name, count) in PROFILES.items():
        reviewed = rows(HERE.parent / f'review-{name}-ownership.tsv')
        if len(reviewed) != count:
            raise ValueError(f'{identity}: expected {count} reviewed rows')
        for row in reviewed:
            label = row['case_name']
            actual = list((source / 'syscalls').glob(f'*/{label}.c'))
            if (row['profile'] != identity or label in checked or label in cve
                or not row['reason'] or not row['guest_ids'] or not row['credential_effect_and_disposition']
                or actual != [source / row['source']] or actual[0].is_symlink()
                or security_hit(actual[0])
                or [(who, cmd, args) for _, who, cmd, args in indexed if who == label or cmd == label]
                    != [(label, label, [])]):
                raise ValueError(f'{identity}: unadmitted leaf {label}')
            checked.add(label)
            files.append(('testcases/kernel/', row['source'], actual[0]))
        choices[profile] = reviewed
    verify_seed(seed, files)
    out.mkdir(mode=0o700)
    choices['build-only'] = choices['root'] + choices['nobody']
    for name, reviewed in choices.items():
        dest = out / name
        dest.mkdir(mode=0o700)
        review = dest / 'review.tsv'
        write_tsv(review, tuple(reviewed[0]), reviewed)
        labels = {row['case_name'] for row in reviewed}
        invocations = [{'name': n, 'command': c, 'arguments': a} for _, n, c, a in indexed if n in labels]
        manifest = {'ltp_release': RELEASE, 'suite': 'syscalls-reviewed', 'runner': 'direct-v1',
                    'ownership_profile': name, 'cases': invocations}
        (dest / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
        screening = [{'case_name': r['name'], 'command': r['command'], 'args_json': '[]',
                      'review_state': 'allowed'} for r in invocations]
        write_tsv(dest / 'screen.tsv', tuple(screening[0]), screening)
        if len(plan(dest, review)) != len(reviewed):
            raise ValueError('reviewed build plan lost a leaf')


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    for name in ('source', 'output', 'seed'):
        cli.add_argument(name, type=Path)
    a = cli.parse_args()
    guarded()
    freeze(a.source, a.output, a.seed)
