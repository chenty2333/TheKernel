"""Join reviewed Linux source sites to errno checks. Never infer a denominator from the checks."""

import argparse
import csv
import io
import json
import re
import sys
import tomllib
from collections import Counter
from functools import lru_cache
from pathlib import Path

from linux_errno_spec import ERRNO_SPEC, load_contracts


HERE = Path(__file__).resolve().parent
SITE = re.compile(r'([a-zA-Z0-9_/-]+\.[ch]):([1-9][0-9]*)')


def strings(value):
    return (isinstance(value, list) and all(isinstance(x, str) and x.strip() for x in value)
            and len(value) == len(set(value)))


def load_reviews(folder):
    if not folder.is_dir():
        raise ValueError(f'missing source review directory: {folder}')
    for path in sorted(folder.glob('*.toml')):
        with path.open('rb') as f:
            data = tomllib.load(f)
        if set(data) != {'audit'} or not isinstance(data['audit'], list) or not data['audit']:
            raise ValueError(f'{path}: expected [[audit]] records')
        yield from data['audit']


def join(contracts, reviews, linux=None):
    """One row per contract; only an independently closed source trace gives full_sites."""
    if linux is not None:
        version = (linux / 'Makefile').read_text()
        for field, val in [('VERSION', 7), ('PATCHLEVEL', 2), ('SUBLEVEL', 3)]:
            if not re.search(rf'^{field}\s*=\s*{val}\s*$', version, re.M):
                raise ValueError(f'{linux}: expected a Linux 7.2.3 source tree')

    @lru_cache(None)
    def line_count(rel):
        path = (linux / rel).resolve()
        if not path.is_relative_to(linux.resolve()):
            raise ValueError(f'source outside Linux tree: {rel}')
        return len(path.read_bytes().splitlines())

    models = {c['id']: c['errno_model'] for c in contracts}
    seen = {}
    for a in reviews:
        mandatory = {'contract', 'status', 'boundary', 'providers', 'sites'}
        if not isinstance(a, dict) or not mandatory <= a.keys() <= mandatory | {'omitted'}:
            raise ValueError('malformed independent source audit')
        ident = a['contract']
        if ident not in models or ident in seen:
            raise ValueError(f'unknown or duplicate source audit: {ident}')
        scope, omitted = a['status'], a.get('omitted', [])
        if (scope not in ('complete', 'bounded', 'open') or not strings(omitted)
                or bool(omitted) != (scope != 'complete')
                or not strings(a['providers']) or not a['providers']
                or not isinstance(a['boundary'], str) or not a['boundary'].strip()
                or not isinstance(a['sites'], list)):
            raise ValueError(f'{ident}: ambiguous audit boundary')
        ids = {r['id'] for r in models[ident]['checks']}
        locations = set()
        resolved_sites = set()
        for site in a['sites']:
            if not isinstance(site, dict) or set(site) != {'at', 'checks'}:
                raise ValueError(f'{ident}: expected a physical site and check bindings')
            at, checks = site['at'], site['checks']
            m = SITE.fullmatch(at) if isinstance(at, str) else None
            if (not m or m[1].startswith('/') or Path(m[1]).as_posix() != m[1]
                    or '..' in Path(m[1]).parts or at in locations
                    or not strings(checks) or set(checks) - ids):
                raise ValueError(f'{ident}: invalid/duplicate site or unknown check: {site}')
            if linux is not None:
                if int(m[2]) > line_count(m[1]):
                    raise ValueError(f'{ident}: outside Linux source: {at}')
                physical = (linux.joinpath(m[1]).resolve(), int(m[2]))
                if physical in resolved_sites:
                    raise ValueError(f'{ident}: alias of a previously counted source site: {at}')
                resolved_sites.add(physical)
            locations.add(at)
        model_scope = models[ident]['scope']
        if scope == 'complete' and not locations and models[ident]['checks']:
            raise ValueError(f'{ident}: a model with reported errors cannot have an unexplained closed zero denominator')
        if model_scope in ('no_errno', 'noreturn', 'restores_context') and locations:
            raise ValueError(f'{ident}: errno origins contradict the declared non-errno result')
        if model_scope == 'all_reported' and any(not site['checks'] for site in a['sites']):
            raise ValueError(f'{ident}: all_reported contradicts a known, unmodeled errno site')
        seen[ident] = a
    for ident, model in models.items():
        a = seen.get(ident)
        checks = model['checks']
        row = dict(contract=ident, model=model['scope'], entry=model['source'],
                   conditions=len(checks), fixture_bindings=sum('fixture' in r for r in checks))
        if a is None:
            yield {**row, 'audit': 'untraced', 'full_sites': None,
                   'reviewed_sites': None, 'covered_sites': None, 'providers': [],
                   'boundary': None, 'omitted': ['No independent source-path enumeration yet.']}
            continue
        sites = a['sites']
        yield {**row, 'audit': a['status'], 'providers': a['providers'], 'boundary': a['boundary'],
               'omitted': a.get('omitted', []), 'reviewed_sites': len(sites),
               'covered_sites': sum(bool(s['checks']) for s in sites),
               'full_sites': len(sites) if a['status'] == 'complete' else None}


def totals(rows):
    return {
        'contracts': len(rows), 'models': dict(Counter(row['model'] for row in rows)),
        'audits': dict(Counter(row['audit'] for row in rows)),
        'with_known_denominator': sum(row['full_sites'] is not None for row in rows),
        'reviewed_sites': sum(row['reviewed_sites'] or 0 for row in rows),
        'covered_reviewed_sites': sum(row['covered_sites'] or 0 for row in rows),
        'known_zero_denominators': sum(row['full_sites'] == 0 for row in rows),
        'closed_rows_with_all_sites_bound': sum(row['full_sites'] is not None
                                                and row['covered_sites'] == row['full_sites'] for row in rows),
        'all_reported_without_closed_site_count': sum(row['model'] == 'all_reported'
                                                       and row['full_sites'] is None for row in rows),
        'conditions': sum(row['conditions'] for row in rows),
        'fixture_bindings': sum(row['fixture_bindings'] for row in rows),
    }


def table(rows):
    stream = io.StringIO()
    out = csv.writer(stream, delimiter='\t', lineterminator='\n')
    keys = ('contract', 'model', 'entry', 'conditions', 'fixture_bindings', 'audit',
            'covered_sites', 'reviewed_sites', 'full_sites', 'providers', 'boundary', 'omitted')
    if rows and 'entry_scan' in rows[0]:
        keys += ('native_numbers', 'native_names', 'entry_scan', 'entry_literals', 'entry_citation_candidates')
    out.writerow(keys)
    for row in rows:
        out.writerow(' | '.join(v) if isinstance(v, list) else v for v in (row[k] for k in keys))
    return stream.getvalue()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--spec', type=Path, default=ERRNO_SPEC)
    parser.add_argument('--reviews', type=Path, default=HERE / 'sites')
    parser.add_argument('--linux', type=Path, help='check physical site locations in a Linux 7.2.3 tree')
    parser.add_argument('--format', choices=('json', 'tsv', 'summary'), default='json')
    args = parser.parse_args()
    try:
        rows = list(join(load_contracts(args.spec), load_reviews(args.reviews), args.linux))
    except (OSError, ValueError) as e:
        parser.exit(2, f'source census: {e}\n')
    if args.linux:
        from entry_sites import report
        try:
            entry_index = {r['contract']: r for r in report(args.linux, args.spec)['contracts']}
        except (OSError, ValueError) as e:
            parser.exit(2, f'native entry inventory: {e}\n')
        for row in rows:
            entry = entry_index[row['contract']]
            row.update(native_numbers=[str(i['number']) for i in entry['native_entries']],
                       native_names=[i['name'] for i in entry['native_entries']],
                       entry_scan=entry['status'], entry_literals=entry['entry_literal_sites'],
                       entry_citation_candidates=sum(bool(s['candidate_checks']) for s in entry['sites'])
                       if entry['entry_literal_sites'] is not None else None)
    if args.format == 'tsv':
        sys.stdout.write(table(rows))
    else:
        result = totals(rows)
        if args.format == 'json':
            result = {'summary': result, 'contracts': rows}
        print(json.dumps(result, indent=2))


if __name__ == '__main__':
    main()
