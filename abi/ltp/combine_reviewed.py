"""Combine admitted non-overlapping LTP comparisons within one privilege profile."""

import argparse
from collections import Counter
import csv
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compare_reviewed import ACCEPTED, COUNTERS, OUTCOMES, counts, early_kernel_config, lane

LANES = ('linux', 'thekernel', 'gvisor')
FOUR_LANES = (*LANES, 'asterinas-v0.19.0')


def combine(screen, cohorts, profile):
    with screen.open(newline='') as stream:
        rows = list(csv.DictReader(stream, delimiter='\t'))
    reviewed = {row['case_name'] for row in rows if row['review_state'] == 'allowed'}
    if not reviewed or len({row['case_name'] for row in rows}) != 1506 or len(rows) != 1506:
        raise ValueError('expected exact screened syscall inventory')
    observations = {}
    inputs = {}
    all_runs = {lane: Counter() for lane in LANES}
    assertions = {lane: Counter() for lane in LANES}
    missing = Counter()
    eligible = {lane: Counter() for lane in LANES[1:]}
    excluded = []
    for label, result in cohorts:
        if label in inputs or result.suffix != '.json':
            raise ValueError(f'duplicate cohort or non-JSON comparison: {label}')
        if (result.with_suffix('.accepted').read_text() != ACCEPTED
                or result.with_suffix('.exit').read_text() != '0\n'):
            raise ValueError(f'unaccepted comparison: {result}')
        capture = json.loads(result.read_text())
        if (capture['ltp_release'], capture['suite'], capture['planned']) != (
                '20260529', 'syscalls-reviewed', len(capture['cases'])):
            raise ValueError(f'{label}: wrong release or incomplete comparison')
        for lane in LANES:
            actual = Counter(row[lane] for row in capture['cases'])
            declared = capture['all_invocations'][lane]
            if (set(actual) - set(OUTCOMES)
                    or (dict.fromkeys(OUTCOMES, 0) | dict(actual)) != declared['counts']):
                raise ValueError(f'{label}: {lane} case counts do not reconcile')
            all_runs[lane].update(actual)
            assertions[lane].update(declared['reported_assertions'])
            missing[lane] += declared['without_usable_assertion_counts']
        if sum(r['linux'] == 'PASS' for r in capture['cases']) != capture['comparison_denominator']:
            raise ValueError(f'{label}: Linux PASS denominator differs from recorded rows')
        for row in capture['cases']:
            case = row['case_name']
            if case in observations or case not in reviewed:
                raise ValueError(f'{label}: duplicate or unreviewed invocation {case}')
            observations[case] = {'cohort': label, **row}
            if row['linux'] != 'PASS':
                excluded.append({'cohort': label, 'case_name': case, 'outcome': row['linux']})
                continue
            for lane in LANES[1:]:
                eligible[lane][row[lane]] += 1
        inputs[label] = str(result)
    return {
        'ltp_release': '20260529', 'suite': 'syscalls-reviewed', 'privilege_profile': profile,
        'screen': str(screen), 'review_counts': dict(Counter(row['review_state'] for row in rows)),
        'cohorts': inputs, 'observed': len(observations),
        'reviewed_but_not_observed': sorted(reviewed - observations.keys()),
        'comparison_denominator': all_runs['linux']['PASS'], 'linux_exclusions': excluded,
        'all_invocations': {
            lane: {'counts': dict.fromkeys(OUTCOMES, 0) | dict(all_runs[lane]),
                   'fail_including_timeout': all_runs[lane]['FAIL'] + all_runs[lane]['TIMEOUT'],
                   'reported_assertions': dict.fromkeys(COUNTERS, 0) | dict(assertions[lane]),
                   'without_usable_assertion_counts': missing[lane]}
            for lane in LANES},
        'linux_passing_invocations': {
            lane: dict.fromkeys(OUTCOMES, 0) | dict(eligible[lane]) for lane in LANES[1:]},
        'cases': [observations[row['case_name']] for row in rows if row['case_name'] in observations],
    }


def check_profile(inputs, profile, *, archived_c):
    declared = inputs.get('privilege')
    if profile == 'nobody-v1':
        if declared is None and archived_c:
            # Original C captures predate the structured credentials field.
            return 'archived C nobody-v1 command/guest carrier'
        if (not declared or (declared['profile'], declared['uid'], declared['gid'],
                              declared['supplementary_gids']) != ('nobody-v1', 65534, 65534, [65534])):
            raise ValueError('missing or mismatched nobody-v1 profile')
    else:
        account, identity = {
            'root-ownership-v1': ('root', 0), 'nobody-ownership-v1': ('nobody', 65534)
        }[profile]
        if (inputs.get('profile'), inputs.get('credentials')) != (
                account, {'uid': identity, 'gid': identity, 'supplementary': [identity]}):
            raise ValueError('missing or mismatched ownership credentials')
    return 'recorded inputs.json'


def four_targets(spec):
    profile = spec['privilege_profile']
    if profile not in ('nobody-v1', 'nobody-ownership-v1', 'root-ownership-v1'):
        raise ValueError('unsupported profile')
    reviews = {}
    for filename in spec['reviews']:
        with Path(filename).open(newline='') as stream:
            for review in csv.DictReader(stream, delimiter='\t'):
                name = review['case_name']
                if name in reviews or review.get('profile', 'nobody-v1') != profile:
                    raise ValueError(f'duplicate review or wrong profile: {name}')
                reviews[name] = (filename, review['source'])
    screen_counts = None
    if 'screen' in spec:
        with Path(spec['screen']).open(newline='') as stream:
            screened = list(csv.DictReader(stream, delimiter='\t'))
        if (profile != 'nobody-v1' or len(screened) != 1506
                or len({r['case_name'] for r in screened}) != 1506
                or {r['case_name'] for r in screened if r['review_state'] == 'allowed'} != reviews.keys()):
            raise ValueError('screen and explicit review inventory differ')
        screen_counts = dict(Counter(r['review_state'] for r in screened))
    groups = {}
    observed = {}
    all_rows = {name: [] for name in FOUR_LANES}
    eligible_rows = {name: [] for name in FOUR_LANES}
    excluded = []
    for cohort in spec['cohorts']:
        label = cohort['label']
        manifest = Path(cohort['manifest'])
        original = manifest.read_bytes()
        plan = json.loads(original)
        if (label in groups or set(cohort['lanes']) != set(FOUR_LANES)
                or plan['ltp_release'] != '20260529' or plan['suite'] != 'syscalls-reviewed'):
            raise ValueError(f'{label}: unexpected release, cohort or lanes')
        cases = plan['cases']
        names = [c['name'] for c in cases]
        if not names or not set(names) <= reviews.keys() or len(names) != len(set(names)):
            raise ValueError(f'{label}: missing, duplicate or unreviewed invocation')
        roots, rows, artefacts = {}, {}, {}
        for name in FOUR_LANES:
            capture = cohort['lanes'][name]
            root, readout = Path(capture['directory']), capture['readout']
            if readout not in ('observations.tsv', 'observations-numbered.tsv'):
                raise ValueError(f'{label} {name}: unknown readout')
            inputs, rows[name] = lane(root, original, names, readout)
            if inputs['target'] != name:
                raise ValueError(f'{label} {name}: target mismatch')
            source = check_profile(inputs, profile, archived_c=label == 'c' and len(names) == 85)
            roots[name] = root
            artefacts[name] = {'inputs': str(root / 'inputs.json'),
                               'observations': str(root / readout), 'guard': str(root / '.accepted'),
                               'privilege_evidence': source, 'elfs': inputs['elfs']}
        if len({item['elfs'] for item in artefacts.values()}) != 1:
            raise ValueError(f'{label}: the four lanes did not share one ELF build')
        groups[label] = {'manifest': str(manifest), 'count': len(cases), 'lanes': artefacts}
        for index, invocation in enumerate(cases):
            name = invocation['name']
            if name in observed:
                raise ValueError(f'{label}: duplicate invocation {name} across cohorts')
            accepted = rows['linux'][index]['outcome'] == 'PASS'
            case = {'cohort': label, **invocation, 'source_review': reviews[name][0],
                    'release_source': 'testcases/kernel/' + reviews[name][1], 'linux_pass': accepted}
            case['lanes'] = {}
            for lane_name in FOUR_LANES:
                row = rows[lane_name][index]
                if (row['outcome'] == 'BROK'
                        and early_kernel_config(roots[lane_name] / 'raw', name, int(row['exit']))):
                    row = {**row, **dict.fromkeys(COUNTERS, '0'), 'skipped': '1',
                           'outcome': 'CONF', 'reason': 'explicit early kernel prerequisite'}
                all_rows[lane_name].append(row)
                if accepted:
                    eligible_rows[lane_name].append(row)
                case['lanes'][lane_name] = {
                    'outcome': row['outcome'], 'exit': int(row['exit']), 'reason': row['reason'],
                    'stdout': str(roots[lane_name] / row['stdout_path']),
                    'stderr': str(roots[lane_name] / row['stderr_path']),
                    'exit_path': str(roots[lane_name] / 'raw' / f'{name}.exit'),
                    'assertions': {k: int(row[k]) if row[k] else None for k in COUNTERS},
                }
            observed[name] = case
            if not accepted:
                excluded.append({'name': name, 'outcome': case['lanes']['linux']['outcome']})
    if observed.keys() != reviews.keys():
        raise ValueError('incomplete profile matrix')
    return {
        'ltp_release': '20260529', 'privilege_profile': profile,
        'screen_counts': screen_counts, 'observed': len(observed),
        'comparison_denominator': len(eligible_rows['linux']), 'linux_exclusions': excluded,
        'all_invocations': {name: counts(rows) for name, rows in all_rows.items()},
        'linux_passing_invocations': {name: counts(rows) for name, rows in eligible_rows.items()},
        'cohorts': groups, 'cases': list(observed.values()),
    }


def coverage(screen, summaries):
    with screen.open(newline='') as stream:
        reviewed = list(csv.DictReader(stream, delimiter='\t'))
    if (len(reviewed) != 1506 or len({item['case_name'] for item in reviewed}) != 1506
            or any(int(b['upstream_line']) <= int(a['upstream_line'])
                   for a, b in zip(reviewed, reviewed[1:]))):
        raise ValueError('screen is not the upstream ordered syscall inventory')
    observed, profiles = {}, set()
    for summary in summaries:
        parent = summary.parent
        if ((parent / '.accepted').read_text() != ACCEPTED
                or parent.with_suffix('.guard.exit').read_text() != '0\n'):
            raise ValueError(f'unaccepted profile summary: {summary}')
        matrix = json.loads(summary.read_text())
        profile = matrix['privilege_profile']
        if profile in profiles:
            raise ValueError(f'duplicate profile: {profile}')
        profiles.add(profile)
        for row in matrix['cases']:
            name = row['name']
            if name in observed:
                raise ValueError(f'duplicate executed name across profiles: {name}')
            lanes = {}
            for label, source in row['lanes'].items():
                raw = {field: source[field] for field in ('stdout', 'stderr', 'exit_path')}
                if not all(Path(p).is_file() for p in raw.values()):
                    raise ValueError(f'{name} {label}: missing original raw data')
                lanes[label] = {**raw, **matrix['cohorts'][row['cohort']]['lanes'][label]}
            observed[name] = (row, profile, str(summary), lanes)
    if profiles != {'nobody-v1', 'nobody-ownership-v1', 'root-ownership-v1'}:
        raise ValueError('expected ordinary and both separate ownership profile summaries')
    unknown = observed.keys() - {item['case_name'] for item in reviewed}
    if unknown:
        raise ValueError(f'observed names outside the upstream inventory: {unknown}')
    for upstream in reviewed:
        case = upstream['case_name']
        disposition = upstream['review_state']
        reason = upstream['review_source']
        profile = summary = release_source = ''
        originals = {}
        if case in observed:
            row, profile, summary, originals = observed[case]
            if disposition == 'security_excluded' or (upstream['command'], json.loads(upstream['args_json'])) != (
                    row['command'], row['arguments']):
                raise ValueError(f'{case}: conflicting security review or executed arguments')
            disposition = 'reviewed_executed'
            release_source = row['release_source']
            if profile != 'nobody-v1':
                reason = 'separate ownership review: ' + row['source_review']
        elif disposition == 'allowed':
            raise ValueError(f'{case}: planned ordinary case has no four-target capture')
        yield dict(case_name=case, command=upstream['command'], args_json=upstream['args_json'],
                   upstream_line=upstream['upstream_line'], disposition=disposition,
                   reason=reason, profile=profile, release_source=release_source,
                   profile_summary=summary, originals_json=json.dumps(originals, separators=(',', ':')),
                   freebsd='excluded_entire_inotify_family' if (
                       case.startswith('inotify') or upstream['command'].startswith('inotify'))
                   else 'not_run_no_verified_safe_ltp_carrier')


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--matrix', type=Path, help='four accepted lane paths and exact readouts per cohort')
    cli.add_argument('--profile', choices=('nobody-v1',),
                     help='unprivileged cohort only; do not supply ownership-root captures')
    cli.add_argument('--coverage', nargs='+', type=Path, metavar='PROFILE_SUMMARY',
                     help='emit coverage TSV, not merged outcome metrics')
    cli.add_argument('screen', type=Path, nargs='?')
    cli.add_argument('--cohort', action='append', nargs=2, metavar=('LABEL', 'COMPARISON'))
    args = cli.parse_args()
    if args.coverage:
        if not args.screen or args.matrix or args.cohort or args.profile:
            cli.error('use SCREEN --coverage PROFILE_SUMMARY …')
        rows = list(coverage(args.screen, args.coverage))
        writer = csv.DictWriter(sys.stdout, fieldnames=list(rows[0]), delimiter='\t', lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)
        return
    elif args.matrix:
        if args.screen or args.cohort or args.profile:
            cli.error('--matrix reads one self-contained profile specification')
        output = four_targets(json.loads(args.matrix.read_text()))
    else:
        if not (args.screen and args.cohort and args.profile):
            cli.error('expected --matrix, or SCREEN --profile and --cohort')
        output = combine(args.screen, [(n, Path(p)) for n, p in args.cohort], args.profile)
    print(json.dumps(output, indent=2))


if __name__ == '__main__':
    main()
