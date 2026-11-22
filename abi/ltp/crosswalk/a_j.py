"""Assertion-level offline crosswalk for the four accepted ordinary A–J cohorts."""

from argparse import ArgumentParser
from collections import Counter, defaultdict
import csv
from dataclasses import dataclass
import json
from pathlib import Path
import re


ACCEPTED = 'completed without a detected overlap\n'
COHORTS = {'c': 85, 'de': 56, 'fg': 38, 'hij': 61}
LANES = ('linux', 'thekernel', 'gvisor', 'asterinas-v0.19.0')
EVENTS = {'TPASS': 'passed', 'TFAIL': 'failed', 'TBROK': 'broken',
          'TCONF': 'skipped', 'TWARN': 'warnings'}
STATUS = '|'.join(EVENTS)
EVENT = re.compile(rf'^(\S+\.[ch]):(\d+): ({STATUS}):\s*(.*)$')
INFO = re.compile(r'^\S+\.[ch]:\d+: TINFO: (.*)$')
SLEEP = re.compile(r'sleeping for (\d+)us (\d+) iterations')
TIMERS = {'clock_nanosleep02', 'nanosleep01', 'poll02', 'pselect01'}
SAME_INDEX = {'socketpair01': 10, 'splice03': 7, 'vmsplice02': 3}
LABELS = {
    'fcntl05': r'(?:flocks\.(?:l_whence|l_pid))',
    'getpriority01': r'getpriority\([12], 0\)',
    'getpriority02': r'getpriority\([12], -1\)',
    'memfd_create02': r'invalid name fail 2',
    'statx02': r'stx_size',
}


@dataclass(frozen=True)
class Anchor:
    path: Path
    line: int

    def __str__(self):
        return f'{self.path}:{self.line}'


@dataclass(frozen=True)
class Event:
    at: Anchor
    lane: str
    stream: str
    status: str
    weight: int
    message: str
    source: str
    variant: str
    context: str
    context_at: Anchor | None


def parse_events(path, case, lane, stream):
    legacy = re.compile(rf'^{re.escape(case)} +([1-9][0-9]*)(?:-([1-9][0-9]*))? +'
                        rf'({STATUS}) *: +(.*)$')
    variant = context = ''
    context_at = None
    rows = []
    # split only on LF so the coordinates match nl/grep even in older output.
    for num, data in enumerate(path.read_bytes().split(b'\n'), 1):
        line = data.decode('utf8', 'replace').removesuffix('\r')
        at = Anchor(path, num)
        info = INFO.fullmatch(line)
        if info and info[1].startswith('Testing variant:'):
            variant, context, context_at = info[1], '', at
        elif info and SLEEP.search(info[1]):
            context, context_at = info[1], at
        if match := EVENT.fullmatch(line):
            rows.append(Event(at, lane, stream, match[3], 1, match[4],
                              f'{match[1]}:{match[2]}', variant, context, context_at))
        elif match := legacy.fullmatch(line):
            first, last = int(match[1]), int(match[2] or match[1])
            if first <= last < first + 10001:
                rows.append(Event(at, lane, stream, match[3], last - first + 1, match[4],
                                  f'legacy numbered {first}-{last}', variant, context, context_at))
    return rows


def find_pair(name, gvisor, linux_events, gvisor_events):
    """Pair only keyed observations or a reviewed fixed indexed source table."""
    candidates, basis = [], 'no-unique-assertion-pair'
    if name in SAME_INDEX:
        expected = SAME_INDEX[name]
        if len(linux_events) == len(gvisor_events) == expected and all(
                e.weight == 1 and e.source.startswith(name + '.c:') for e in linux_events + gvisor_events):
            candidates = [linux_events[gvisor_events.index(gvisor)]]
            basis = 'reviewed-source-table-index'
    elif name in TIMERS and (request := SLEEP.search(gvisor.context)):
        candidates = [e for e in linux_events if (m := SLEEP.search(e.context))
                      and m.groups() == request.groups() and e.variant == gvisor.variant]
        basis = 'same-sleep-request'
    elif name == 'clock_getres01' and (clock := re.search(r'CLOCK_\w+_ALARM', gvisor.message)):
        candidates = [e for e in linux_events if clock[0] in e.message and e.variant == gvisor.variant]
        basis = 'same-clock-and-declared-variant'
    elif name in LABELS and (label := re.search(LABELS[name], gvisor.message)):
        candidates = [e for e in linux_events if label[0] in e.message]
        basis = 'same-named-field-or-input'
    if len(candidates) != 1 or candidates[0].status != 'TPASS':
        return None, 'no-unique-assertion-pair'
    return candidates[0].at, basis


def accepted(receipt, status):
    if receipt.read_text() != ACCEPTED or status.read_text() != '0\n':
        raise ValueError(f'not admitted: {receipt}')


def tsv(path):
    with path.open(newline='') as f:
        return list(csv.DictReader(f, delimiter='\t'))


def write(path, records):
    with path.open('x', newline='') as f:
        writer = csv.DictWriter(f, list(records[0]), delimiter='\t', lineterminator='\n')
        writer.writeheader()
        writer.writerows(records)


def links(refs):
    return refs.split(';') if refs else []


def group_classes(row):
    if row['class'] == 'indeterminate':
        return ['configuration_or_support', 'insufficient_exact_error_evidence']
    if row['class'] == 'success_or_timing':
        return ['timing_or_resource'] if row['case_name'] in TIMERS else ['success_or_state']
    if row['class'] == 'errno_expressible':
        return ['errno_expressible']
    raise ValueError('unexpected A–J classification')


def assemble(final, previous, adjudication):
    accepted(final / '.accepted', final.with_suffix('.guard.exit'))
    accepted(final / 'index.accepted', final / 'index.guard.exit')
    accepted(previous / 'coverage-crosswalk-publish.accepted', previous / 'coverage-crosswalk-publish.exit')
    matrix = json.loads((final / 'ordinary.json').read_text())
    if (matrix['ltp_release'], matrix['privilege_profile']) != ('20260529', 'nobody-v1'):
        raise ValueError('wrong upstream release or credentials')
    selected = [row for row in matrix['cases'] if row['cohort'] in COHORTS]
    cases = {row['name']: row for row in selected}
    if len(selected) != len(cases) or Counter(row['cohort'] for row in cases.values()) != Counter(COHORTS):
        raise ValueError('incomplete A–J matrix')
    upstream = tsv(final / 'syscalls-coverage-94b0ee95.tsv')
    ordered = [r for r in upstream if r['case_name'] in cases]
    if len(upstream) != 1506 or len(ordered) != 240:
        raise ValueError('wrong source inventory')
    archives = {}
    for label in COHORTS:
        cohort = matrix['cohorts'][label]
        manifest = json.loads(Path(cohort['manifest']).read_text())
        if manifest['cases'] != [{k: row[k] for k in ('name', 'command', 'arguments')}
                                 for row in cases.values() if row['cohort'] == label]:
            raise ValueError(f'{label}: matrix is not the frozen invocation list')
        for name, meta in cohort['lanes'].items():
            receipt = Path(meta['guard'])
            accepted(receipt, receipt.parent / 'guard.exit')
            inputs = json.loads(Path(meta['inputs']).read_text())
            if inputs['target'] != name or Path(inputs['plan']).read_bytes() != Path(cohort['manifest']).read_bytes():
                raise ValueError(f'{label}/{name}: receipt belongs to another run')
            archives[label, name] = meta
        if len({archives[label, name]['elfs'] for name in LANES}) != 1:
            raise ValueError(f'{label}: lanes do not use the same frozen ELF build')
    events = {}
    by_line = {}
    discrepancies = []
    for name, row in cases.items():
        for lane in LANES:
            observation = row['lanes'][lane]
            raw = Path(archives[row['cohort'], lane]['guard']).parent / 'raw'
            for stream, suffix in (('stdout', 'stdout'), ('stderr', 'stderr'), ('exit_path', 'exit')):
                original = Path(observation[stream])
                if original != raw / f'{name}.{suffix}' or not original.is_file() or original.is_symlink():
                    raise ValueError(f'{name}/{lane}: not its original case output')
            if Path(observation['exit_path']).read_text() != f'{observation["exit"]}\n':
                raise ValueError(f'{name}/{lane}: recorded exit differs from original')
            if lane not in ('linux', 'gvisor'):
                continue
            logs = [event for stream in ('stdout', 'stderr') for event in
                    parse_events(Path(observation[stream]), name, lane, stream)]
            events[name, lane] = logs
            by_line.update((str(event.at), (name, event)) for event in logs)
            actual = Counter()
            for e in logs:
                actual[EVENTS[e.status]] += e.weight
            if any(n is not None and n != actual[key] for key, n in observation['assertions'].items()):
                discrepancies.append({'case': name, 'lane': lane,
                                      'published_counts': observation['assertions'], 'logged_events': dict(actual)})

    probes = []
    raw_probe = adjudication.read_text().split('\n')
    population = {i: line.split()[1] for i, line in enumerate(raw_probe, 1)
                  if line.startswith('target-difference ')}
    if len(population) != 57:
        raise ValueError('not the original 57 target differences')
    exact, inverse = defaultdict(list), defaultdict(list)
    for row in tsv(previous / 'gvisor-57-a-l.tsv'):
        label = row['errno_case']
        line = int(row['adjudication_line'])
        if population.get(line) != label:
            raise ValueError(f'{label}: original probe coordinates differed')
        related = sorted(set(links(row['planned_ltp_cases'])) & cases.keys())
        left, right = links(row['linux_assertion']), links(row['gvisor_assertion'])
        if any(a not in by_line for a in left + right):
            raise ValueError(f'{label}: missing original LTP assertion')
        relation = row['ltp_detection']
        if relation in ('detected', 'tested-not-detected'):
            expected = ('TPASS', 'TFAIL' if relation == 'detected' else 'TPASS')
            for lane, anchors, status in zip(('linux', 'gvisor'), (left, right), expected):
                if not anchors or any(by_line[a][0] not in related or by_line[a][1].status != status
                                      or by_line[a][1].lane != lane for a in anchors):
                    raise ValueError(f'{label}: paired original assertions were not confirmed')
            if relation == 'detected':
                if len(left) != 1 or len(right) != 1 or by_line[left[0]][0] != by_line[right[0]][0]:
                    raise ValueError(f'{label}: ambiguous exact target assertion')
                case = cases[by_line[left[0]][0]]
                if not case['linux_pass'] or case['lanes']['gvisor']['outcome'] != 'FAIL':
                    raise ValueError(f'{label}: not a matched Linux PASS / gVisor FAIL case')
                exact[right[0]].append((label, left[0]))
        for name in related:
            inverse[name].append(f'{label}={relation}')
        scope_note = row['a_l_scope_note']
        if label.startswith('lseek:'):
            scope_note = 'llseek02/lseek02 check invalid whence on a regular file, not the device provider or combined-fault condition.'
        probes.append({k: v for k, v in row.items()
                       if k not in {'planned_ltp_cases', 'a_l_related_observed', 'a_l_scope_note'}}
                      | {'a_j_related_invocations': ';'.join(related), 'a_j_scope_note': scope_note,
                         'original_probe': f'{adjudication}:{line}'})
    if len(probes) != 57:
        raise ValueError('the frozen 57 probe rows were not reproduced')

    classes = {r['case_name']: r for r in tsv(previous / 'gvisor-nonpass-a-l-classes.tsv')
               if r['case_name'] in cases}
    denominator = {n for n, r in cases.items() if r['linux_pass'] and r['lanes']['linux']['outcome'] == 'PASS'}
    nonpass = {n for n in denominator if cases[n]['lanes']['gvisor']['outcome'] != 'PASS'}
    if set(classes) != nonpass:
        raise ValueError('the accepted A–J whole-case denominator or difference set drifted')
    invocations, ledger, pairs = [], [], []
    for position, source in enumerate(ordered, 1):
        name = source['case_name']
        case = cases[name]
        left, right = events[name, 'linux'], events[name, 'gvisor']
        observed = {lane: case['lanes'][lane]['outcome'] for lane in LANES}
        usable = name in denominator
        hits = sorted(label for coordinate, entries in exact.items() if by_line[coordinate][0] == name
                      for label, _ in entries)
        classification = ['not_linux_whole_pass'] if not usable else ['no_whole_case_difference']
        if name in classes:
            reviewed = classes[name]
            if case['cohort'] != reviewed['cohort'] or observed['gvisor'] != reviewed['gvisor_outcome']:
                raise ValueError(f'{name}: curated difference is stale')
            classification = group_classes(reviewed)
            for key, lane in (('linux_anchors', 'linux'), ('gvisor_anchors', 'gvisor')):
                if any(a not in by_line or by_line[a][0] != name or by_line[a][1].lane != lane
                       for a in links(reviewed[key])):
                    raise ValueError(f'{name}: curated difference cites another invocation')
        if hits:
            classification = [*classification, 'exact_probe_detected']
        if not left or not right:
            classification = [*classification, 'insufficient_printed_assertions']
        invocations.append({
            'position': position, 'upstream_line': source['upstream_line'], 'case_name': name,
            'command': case['command'], 'arguments_json': json.dumps(case['arguments']),
            'cohort': case['cohort'], 'release_source': case['release_source'],
            **{lane: observed[lane] for lane in LANES}, 'linux_comparable': int(usable),
            'classes': ';'.join(classification), 'associated_probes': ';'.join(inverse[name]),
            'exact_probe_hits': ';'.join(hits), 'linux_assertion_lines': len(left),
            'gvisor_assertion_lines': len(right),
            'raws_json': json.dumps({lane: {
                **{k: case['lanes'][lane][k] for k in ('stdout', 'stderr', 'exit_path', 'exit', 'assertions', 'reason')},
                'receipt': archives[case['cohort'], lane]['guard']} for lane in LANES}, separators=(',', ':')),
        })
        for event in left + right:
            anchor = str(event.at)
            ledger.append({
                'case_name': name, 'cohort': case['cohort'], 'lane': event.lane, 'stream': event.stream,
                'original': anchor, 'status': event.status, 'weight': event.weight,
                'emitting_source': event.source, 'variant': event.variant, 'context': event.context,
                'context_line': str(event.context_at or ''), 'reported': event.message,
            })
            if event.lane != 'gvisor' or event.status == 'TPASS' or name not in classes:
                continue
            if anchor in exact:
                labels, anchors = zip(*exact[anchor])
                if len(set(anchors)) != 1:
                    raise ValueError(f'{name}: exact generated probes cite inconsistent Linux anchors')
                probe, paired_left = ';'.join(labels), anchors[0]
                pair_basis = 'raw-confirmed-same-generated-predicate'
            else:
                probe = ''
                paired_left, pair_basis = find_pair(name, event, left, right)
            row_class = group_classes(classes[name])
            if not paired_left:
                row_class += ['no_one_to_one_assertion_pair']
            pairs.append({
                'case_name': name, 'gvisor_original': anchor, 'gvisor_status': event.status,
                'linux_paired_original': str(paired_left or ''),
                'linux_case_context': classes[name]['linux_anchors'],
                'pair_basis': pair_basis, 'exact_generated_probe': probe,
                'classes': ';'.join(row_class), 'basis': classes[name]['raw_observation'],
            })
    if {label for r in pairs for label in links(r['exact_generated_probe'])} != {
            row['errno_case'] for row in probes if row['ltp_detection'] == 'detected'}:
        raise ValueError('could not attach each exact generated overlap to a raw event')
    return invocations, ledger, pairs, probes, discrepancies


def classification(invocations, pairs):
    """Subtract exact overlaps at assertion level, not by removing a case."""
    eligible = {r['case_name']: r for r in invocations if int(r['linux_comparable']) == 1}
    nonpass = {name for name in eligible if eligible[name]['gvisor'] != 'PASS'}
    if {row['case_name'] for row in pairs} - nonpass:
        raise ValueError('non-pass assertions must be on eligible gVisor non-pass invocations')
    overlap = [row for row in pairs if row['exact_generated_probe']]
    other = [row for row in pairs if not row['exact_generated_probe']]
    seen = {row['case_name'] for row in other}
    classes = defaultdict(list)
    for row in other:
        for label in links(row['classes']):
            classes[label].append(row)
    counts = {
        'whole_nonpass_invocations': dict(Counter(eligible[n]['gvisor'] for n in nonpass)),
        'all_nonpass_assertion_lines': dict(Counter(row['gvisor_status'] for row in pairs)),
        'overlap_assertion_lines_excluded': len(overlap),
        'overlap_probe_ids': sorted({label for row in overlap for label in links(row['exact_generated_probe'])}),
        'non_overlap_invocations_with_printed_assertions': dict(Counter(eligible[n]['gvisor'] for n in seen)),
        'non_overlap_assertion_lines': dict(Counter(row['gvisor_status'] for row in other)),
        'class_breakdown': {key: {
            'assertion_lines': len(rows),
            'invocations': len({row['case_name'] for row in rows}),
            'by_assertion_status': dict(Counter(row['gvisor_status'] for row in rows)),
        } for key, rows in sorted(classes.items())},
        'unpaired_printed_assertions': [row for row in other if not row['linux_paired_original']],
        'nonpass_without_printed_assertions': sorted(nonpass - {row['case_name'] for row in pairs}),
        'class_policy': 'Classes can overlap; exclude only exact assertion rows, not whole cases.',
    }
    return other, counts


def write_classification(out, invocations, pairs):
    assertions, counts = classification(invocations, pairs)
    if assertions:
        write(out / 'ltp-only-assertions.tsv', assertions)
    with (out / 'classification.json').open('x') as f:
        f.write(json.dumps(counts, indent=2) + '\n')


def main():
    cli = ArgumentParser(description=__doc__)
    cli.add_argument('final', type=Path, help='accepted final four-target matrix')
    cli.add_argument('previous', type=Path, help='accepted A–L raw assertion review')
    cli.add_argument('adjudication', type=Path, help='original 435 gVisor adjudication stdout')
    cli.add_argument('output', type=Path, help='new durable output directory')
    args = cli.parse_args()
    invocations, ledger, pairs, probes, discrepancies = assemble(args.final, args.previous, args.adjudication)
    out = args.output
    out.mkdir(mode=0o700)
    write(out / 'invocations.tsv', invocations)
    write(out / 'assertions.tsv', ledger)
    write(out / 'gvisor-nonpass-assertions.tsv', pairs)
    write(out / 'probes57.tsv', probes)
    write(out / 'linux-nonpass.tsv', [r for r in invocations if not r['linux_comparable']])
    write_classification(out, invocations, pairs)
    totals = {
        'matrix_inputs': str(args.final / 'matrix-inputs.json'),
        'invocations': len(invocations), 'linux_common_pass': sum(r['linux_comparable'] for r in invocations),
        'whole_status_counts': {lane: dict(Counter(r[lane] for r in invocations)) for lane in LANES},
        'printed_result_lines': dict(Counter(r['lane'] for r in ledger)),
        'printed_result_weights': {lane: dict(Counter({tag: sum(r['weight'] for r in ledger
                                                                 if r['lane'] == lane and r['status'] == tag)
                                                      for tag in EVENTS})) for lane in ('linux', 'gvisor')},
        'raw_vs_published_counter_disagreements': discrepancies,
        'gvisor_nonpass_linux_pass_invocations': len({p['case_name'] for p in pairs}),
        'gvisor_nonpass_lines_on_linux_pass_invocations': len(pairs),
        'gvisor_lines_with_a_paired_linux_assertion': sum(bool(p['linux_paired_original']) for p in pairs),
        'exact_generated_overlap': [r['errno_case'] for r in probes if r['ltp_detection'] == 'detected'],
    }
    (out / 'summary.json').write_text(json.dumps(totals, indent=2) + '\n')
    print(json.dumps(totals, indent=2))


if __name__ == '__main__':
    main()
