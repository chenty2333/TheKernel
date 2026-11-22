"""Crosswalk the accepted r02 partial readout without scoring unavailable setup."""

from argparse import ArgumentParser
from collections import Counter
import json
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from a_j import ACCEPTED, accepted, tsv, write
from r01 import DIFFERENCE_TAGS, differences, observation


SETUP = re.compile(r'^ERRNO_SETUP_ERROR (\S+)$')
ALLOWED_OLD = {'retained-435': 'retained-435', 'r01-only': 'retained-r01-only'}
RELATED = {
    'epoll_ctl': (('epoll_ctl01', 'epoll_ctl02'),
                  'No reviewed A–J EPOLL_CTL_ADD assertion with the exclusive/incompatible mask and this target type.'),
    'epoll_wait': ((), 'No reviewed A–J wait assertion combining missing epoll fd and invalid maxevents.'),
    'epoll_pwait': ((), 'No reviewed A–J pwait assertion combining missing epoll fd and invalid maxevents.'),
    'epoll_pwait2': ((), 'No reviewed A–J pwait2 timeout/maxevents/fd assertion.'),
    'clock_adjtime': ((), 'No reviewed A–J clock adjustment assertion.'),
    'sendmmsg': ((), 'No reviewed A–J sendmmsg compat/descriptor assertion.'),
    'semctl': ((), 'The IPC cohort is outside A–J; no A–J SETVAL semaphore-index assertion.'),
    'mmap': ((), 'The M memory cohort is outside A–J; no A–J offset-alignment and fd assertion.'),
    'mprotect': ((), 'The M memory cohort is outside A–J; no A–J unsupported-protection assertion.'),
    'madvise': ((), 'No reviewed A–J unaligned madvise start assertion.'),
    'mq_open': ((), 'No reviewed A–J message-queue open access-mode assertion.'),
    'mq_timedsend': ((), 'No reviewed A–J timed message-queue send assertions; numerical ENOSYS is not setup.'),
    'mq_getsetattr': ((), 'No reviewed A–J message-queue attribute assertion; numerical ENOSYS is not setup.'),
    'fchmodat2': (('fchmodat2_02',),
                   'Some single-input errno conditions are close at source level, but gVisor prints TCONF before '
                   'the matching asserted error results; this is not an executed matching failure.'),
    'file_getattr': ((), 'No reviewed A–J file_getattr assertion.'),
    'sysfs': ((), 'No reviewed A–J legacy sysfs syscall assertion.'),
    'timer_settime': (('timerfd_settime01',),
                      'timerfd_settime checks timer descriptors, not the POSIX timer_settime NULL-input predicate.'),
}
FCHMODAT2_SOURCE_CANDIDATES = {
    'V2_DIRFD': 'Both use an invalid dirfd with relative pathname and flags zero, expecting EBADF on Linux.',
    'V2_MISSING_COMPONENT': 'Both use a missing relative leaf with a valid dirfd and flags zero, expecting ENOENT.',
    'V2_FLAGS': 'Both have invalid flag bits and expect EINVAL, but the masks differ (r02 unknown bit; LTP all bits).',
}


def setup_rows(path):
    found = {}
    for i, line in enumerate(path.read_text().split('\n'), 1):
        if line.startswith('ERRNO_SETUP_ERROR'):
            parsed = SETUP.fullmatch(line)
            if not parsed or parsed[1] in found:
                raise ValueError(f'bad setup record {path}:{i}')
            found[parsed[1]] = i
    return found


def compare_summary(path, rows, numeric):
    lines = [line for line in path.read_text().splitlines() if line.startswith('observations=')]
    if len(lines) != 1:
        raise ValueError(f'no unique comparator summary: {path}')
    summary = {k: int(v) for k, v in (item.split('=', 1) for item in lines[0].split())}
    kinds = Counter(row[1][0] for row in rows.values())
    different = sum(kinds[t] for t in DIFFERENCE_TAGS)
    expected = {'observations': numeric, 'scored_match': numeric - len(rows),
                'linux_calibration_disagreement': 0, 'target_difference': different,
                'documented_unsupported': kinds['documented-unsupported'], 'uncalibrated_difference': 0, 'unscored': 0}
    if summary != expected or path.with_suffix('.exit').read_text() != f'{int(different > 0)}\n':
        raise ValueError(f'inconsistent accepted partial comparator: {path}')
    return summary


def old_blocks(path, labels):
    lines = path.read_text().split('\n')
    result = {}
    start = -1
    for i, line in enumerate(lines):
        if line == '    {':
            start = i
        hit = re.search(r'if \(printf\("ERRNO_OBS %s rc=%ld errno=%d\\n", "([^"]+)"', line)
        if hit and hit[1] in labels:
            end = lines.index('    }', i)
            if start == -1 or hit[1] in result:
                raise ValueError(f'bad legacy source block at {path}:{i + 1}')
            result[hit[1]] = lines[start:end + 1]
    if result.keys() != labels:
        raise ValueError(f'no complete retained source: {path}')
    return result


def read(r02, prior, aj, comparator):
    accepted(comparator / '.accepted', comparator / 'guard.exit')
    accepted(prior / '.accepted', prior.with_suffix('.guard.exit'))
    accepted(aj / '.accepted', aj.with_suffix('.guard.exit'))
    accepted(aj / 'classification.accepted', aj / 'classification.guard.exit')
    if (r02 / 'freeze/.accepted').read_text() != ACCEPTED or (r02 / 'compile.exit').read_text() != '0\n':
        raise ValueError('unaccepted r02 frozen build')
    registry = json.loads((r02 / 'freeze/registry.json').read_text())['cases']
    inventory = {row['label'] for row in registry}
    if len(registry) != len(inventory) or len(inventory) != 1036:
        raise ValueError('not the frozen 1,036-case inventory')
    linux = {}
    for name, ident in (('root', 0), ('nobody', 65534)):
        lane = r02 / f'linux-{name}'
        accepted(lane / '.accepted', lane.with_suffix('.guard.exit'))
        if any((lane / k).read_text() != '0\n' for k in ('exit', 'controls.exit', 'calibrate.exit')):
            raise ValueError(f'{lane}: unaccepted raw or calibration')
        if any((lane / k).read_text() != f'uid={ident} gid={ident} groups={ident}\n'
               for k in ('identity', 'controls.identity')):
            raise ValueError(f'{lane}: incorrect capture identity')
        cal = json.loads((lane / 'calibrate.stdout').read_text())
        linux[name] = observation(lane / 'stdout')
        if cal['observations'] != 1036 or cal['agree'] != 1036 or cal['disagreements'] or linux[name].keys() != inventory:
            raise ValueError(f'{lane}: Linux calibration is incomplete')

    report = json.loads((comparator / 'summary.json').read_text())
    gvisor = Path(report['capture'])
    if (gvisor.parent != r02 or not re.fullmatch(r'gvisor-release-20261116\.0-\d+', gvisor.name)
            or report['basis'] != 'guard_accepted_capture_only' or report['profile'] != 'gvisor-release-20261116_0'):
        raise ValueError('the independent readout does not cite an accepted capture-only lane')
    accepted(gvisor / '.accepted', gvisor / 'guard.exit')
    origin = json.loads((gvisor / 'inputs.json').read_text())
    if (Path(origin['freeze']), origin['target'], origin['mode']) != (
            r02 / 'freeze', 'gvisor-release-20261116.0', 'capture-only'):
        raise ValueError('capture-only lane belongs to different inputs')
    # In a clean partial capture the program reports nonzero for the
    # missing setup; transport and controls have their own dispositions.
    if ((gvisor / 'exit').read_text(), (gvisor / 'controls.exit').read_text()) != ('1\n', '0\n'):
        raise ValueError('unexpected original partial capture disposition')
    if ((gvisor / 'capture-complete').read_text() != 'ROUND4_GVISOR_FILE_DONE\n'
            or (gvisor / 'outer-linux-release').read_text().strip() != '7.2.3'
            or (gvisor / 'runsc-version').read_text().splitlines()[0] != 'runsc version release-20261116.0'):
        raise ValueError('wrong original gVisor transport or release')
    target = observation(gvisor / 'stdout')
    missing = setup_rows(gvisor / 'stdout')
    if (set(target) & missing.keys() or target.keys() | missing.keys() != inventory
            or len(target) != 1028 or len(missing) != 8):
        raise ValueError('original numeric and setup-unavailable populations do not reconcile')
    raw, profiled = (differences(comparator / f'{tag}.stdout') for tag in ('raw', 'profiled'))
    raw_summary, profiled_summary = (compare_summary(comparator / f'{tag}.stdout', rows, len(target))
                                     for tag, rows in (('raw', raw), ('profiled', profiled)))
    if ((report['total_inputs'], report['numeric'], report['setup_unavailable'], report['raw'], report['profiled']) !=
            (len(inventory), len(target), len(missing), raw_summary, profiled_summary)
            or Path(report['capture']) != gvisor or Path(report['freeze']) != r02 / 'freeze'):
        raise ValueError('independent normalized summary and original capture do not reconcile')
    if set(raw) != set(profiled) or set(raw) & missing.keys():
        raise ValueError('the reported numeric differences include unavailable setup or moved labels')
    reported_setup = tsv(comparator / 'setup-unavailable.tsv')
    if {r['label'] for r in reported_setup} != missing.keys() or len(reported_setup) != len(missing):
        raise ValueError('setup-unavailable annex differs from original records')
    old = {row['errno_case']: row for row in tsv(prior / 'probes-r01-union.tsv')}
    legacy = {k for k, r in old.items() if r['scope'] == 'retained-435'}
    if len(old) != 102 or len(legacy) != 57 or not old.keys() <= profiled.keys():
        raise ValueError('the retained ordinary scopes are not the accepted 57+45')
    invocations = {r['case_name']: r for r in tsv(aj / 'invocations.tsv')}
    if len(invocations) != 240 or sum(int(r['linux_comparable']) for r in invocations.values()) != 229:
        raise ValueError('wrong A–J input')
    events = tsv(aj / 'assertions.tsv')
    anchored = {r['original']: r for r in events}
    indexed = {}
    for event in events:
        indexed.setdefault((event['case_name'], event['lane']), []).append(event['original'])
    partial = {r['case_name'] for r in tsv(aj / 'gvisor-nonpass-assertions.tsv')}
    bindings = {b['label']: b['checks'] for b in json.loads((r02 / 'freeze/bindings.json').read_text())}
    source = r02 / 'freeze/errno-standalone.c'
    prev_c = r02.with_name('r01') / 'freeze/errno-standalone.c'
    before, after = old_blocks(prev_c, legacy), old_blocks(source, legacy)
    earlier_inventory = {r['label'] for r in json.loads(
        prev_c.with_name('registry.json').read_text())['cases']}
    source_lines = {}
    for i, line in enumerate(source.read_text().split('\n'), 1):
        if hit := re.search(r'printf\("ERRNO_OBS %s rc=%ld errno=%d\\n", "([^"]+)"', line):
            if hit[1] in source_lines:
                raise ValueError(f'duplicate generated source: {hit[1]}')
            source_lines[hit[1]] = i
    rows = []
    for label, (line, values) in profiled.items():
        disposition, _, lrc, lerr, grc, gerr = values
        if (raw[label][1][0] not in DIFFERENCE_TAGS or raw[label][1][1:] != values[1:]
                or target[label][1][1:] != (grc, gerr)
                or any(side[label][1][1:] != (lrc, lerr) for side in linux.values())):
            raise ValueError(f'{label}: accepted report mismatches original rc/errno')
        if disposition == 'documented-unsupported':
            if label in old:
                raise ValueError(f'{label}: an inherited ordinary row changed classification')
            continue
        prior_row = old.get(label)
        possible, la, ga = '', '', ''
        if prior_row:
            if (lrc, lerr, grc, gerr) != tuple(prior_row[k] for k in ('linux_rc', 'linux_errno', 'gvisor_rc', 'gvisor_errno')):
                raise ValueError(f'{label}: retained row original observations changed')
            scope = ALLOWED_OLD[prior_row['scope']]
            related = tuple(filter(None, prior_row['related_ltp_invocations'].split(';')))
            verdict, reason = prior_row['ltp_detection'], prior_row['reason']
            la, ga = prior_row['exact_linux_assertion'], prior_row['exact_gvisor_assertion']
            if label in legacy and before[label] != after[label]:
                raise ValueError(f'{label}: legacy generated fixture block changed')
            if any(ref not in anchored for ref in filter(None, (la + ';' + ga).split(';'))):
                raise ValueError(f'{label}: inherited assertion is not in original LTP output')
        else:
            scope = 'r02-only'
            if label in earlier_inventory:
                raise ValueError(f'{label}: old fixture newly diverged rather than being an r02-only input')
            handler, predicate = label.split(':', 1)
            related, reason = RELATED[handler]
            possible = FCHMODAT2_SOURCE_CANDIDATES.get(predicate, '') if handler == 'fchmodat2' else ''
            verdict = 'source-related-but-gvisor-conf' if possible else 'no-confirmed-same-assertion'
            unexpected = set(related) & partial
            if unexpected - {'fchmodat2_02'} or 'fchmodat2_02' in unexpected and invocations['fchmodat2_02']['gvisor'] != 'CONF':
                raise ValueError(f'{label}: related original failure needs independent assessment')
        if not set(related) <= invocations.keys():
            raise ValueError(f'{label}: reviewed LTP context not in accepted A–J')
        rows.append(dict(
            errno_case=label, scope=scope, target_class=disposition, checks=json.dumps(bindings.get(label, [])),
            linux_rc=lrc, linux_errno=lerr, gvisor_rc=grc, gvisor_errno=gerr,
            linux_root=f'{r02}/linux-root/stdout:{linux["root"][label][0]}',
            linux_nobody=f'{r02}/linux-nobody/stdout:{linux["nobody"][label][0]}',
            gvisor_original=f'{gvisor}/stdout:{target[label][0]}',
            raw_comparator=f'{comparator}/raw.stdout:{raw[label][0]}',
            profiled_comparator=f'{comparator}/profiled.stdout:{line}',
            frozen_source=f'{source}:{source_lines[label]}',
            earlier_crosswalk=prior_row['profiled_comparator'] if prior_row else '',
            related_ltp_invocations=';'.join(related), ltp_detection=verdict, reason=reason,
            source_only_candidate_note=possible, exact_linux_assertion=la, exact_gvisor_assertion=ga,
            linux_related_case_context=';'.join(x for n in related for x in indexed.get((n, 'linux'), ())),
            gvisor_related_case_context=';'.join(x for n in related for x in indexed.get((n, 'gvisor'), ())),
        ))
    summary = dict(
        linux_calibrated_each_identity=len(inventory), numeric_observations=len(target), setup_unavailable=len(missing),
        raw_comparator=raw_summary, profiled_comparator=profiled_summary, ordinary_divergence_union=len(rows),
        by_scope=dict(Counter(r['scope'] for r in rows)),
        exact_overlap=[r['errno_case'] for r in rows if r['ltp_detection'] == 'detected'],
        r02_new_exact_overlap=[r['errno_case'] for r in rows if r['scope'] == 'r02-only' and r['ltp_detection'] == 'detected'],
        ambiguous_new_source_only=[r['errno_case'] for r in rows if r['source_only_candidate_note']],
        a_j_invocations=len(invocations), a_j_linux_whole_pass=229,
        accepted_partial_report=str(comparator / 'summary.json'), accepted_partial_summary=report,
        original_gvisor_guard_exit=str(gvisor / 'guard.exit'), original_gvisor_probe_exit=str(gvisor / 'exit'),
    )
    setup = [{'label': label, 'original': f'{gvisor}/stdout:{number}',
              'accepted_annex': str(comparator / 'setup-unavailable.tsv'), 'status': 'setup-unavailable/not-scored'}
             for label, number in missing.items()]
    return rows, setup, summary


def main():
    cli = ArgumentParser(description=__doc__)
    for name in ('r02', 'r01_crosswalk', 'a_j', 'partial', 'output'):
        cli.add_argument(name, type=Path)
    args = cli.parse_args()
    rows, setup, summary = read(args.r02, args.r01_crosswalk, args.a_j, args.partial)
    args.output.mkdir(mode=0o700)
    write(args.output / 'probes-r02-union.tsv', rows)
    write(args.output / 'r02-only.tsv', [r for r in rows if r['scope'] == 'r02-only'])
    write(args.output / 'setup-unavailable.tsv', setup)
    (args.output / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(json.dumps(summary, indent=2))


if __name__ == '__main__':
    main()
