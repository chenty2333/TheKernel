"""Extend the frozen A–J crosswalk using only accepted r01 original reports."""

from argparse import ArgumentParser
from collections import Counter
import json
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from a_j import ACCEPTED, accepted, tsv, write


OBS = re.compile(r'^ERRNO_OBS (\S+) rc=(-?\d+) errno=(\d+)$')
DIFFERENCE_TAGS = ('target-difference', 'target-unexpected-enosys')
DIFF = re.compile(r'^(target-difference|target-unexpected-enosys|documented-unsupported) (\S+) linux_rc=(-?\d+) '
                  r'linux_errno=(\d+) target_rc=(-?\d+) target_errno=(\d+)(?: .*)?$')
RELATED = {
    'open': (('open01', 'open03'),
             'O_CREAT and O_DIRECTORY are separate in open01; neither asserted combination includes the long path.'),
    'openat': (('openat01',),
               'Ordinary relative/absolute paths and bad dirfds; not combined directory-create flags and overlong path.'),
    'renameat': (('renameat201',),
                 'Nearby renameat2 invocations do not assert this renameat old-parent/new-dirfd compound condition.'),
    'renameat2': (('renameat201',),
                  'Ordinary flag cases include incompatible known flags, not unknown-flags with this empty or long path '
                  'or the two bad parent selectors together.'),
    'link': (('link02',), 'Successful local hard link; no missing source plus overlong destination.'),
    'linkat': (('linkat01',),
               'Ordinary per-path and dirfd checks; not the paired bad source/destination conditions in this fixture.'),
    'utimensat': (('utime07', 'futimesat01'),
                  'Related clock/file updates are not an assertion of utimensat invalid nanoseconds combined with path or dirfd.'),
    'readv': (('readv02',), 'Bad vector count is tested on a readable fd, separately from descriptor rejection.'),
    'writev': (('writev01',), 'Bad vector count and descriptor failure are tested separately.'),
    'preadv': (('preadv02',),
               'Negative offset/missing fd and nonpositionable descriptor/bad count are not combined in its indexed test.'),
    'pwritev': (('pwritev02',),
                'Negative offset/missing fd and nonpositionable descriptor/bad count are not combined in its indexed test.'),
    'preadv2': (('preadv02',), 'Uses preadv, not the preadv2 flags-bearing entry and these compound predicates.'),
    'pwritev2': (('pwritev02',), 'Uses pwritev, not the pwritev2 flags-bearing entry and these compound predicates.'),
    'flock': (('flock02',), 'Malformed command uses a valid fd; bad fd is tried with a valid command.'),
    'fadvise64': ((), 'No reviewed A–J fadvise geometry assertion.'),
    'fallocate': ((), 'Fallocate cases in cohort K do not belong to the 240 A–J observations.'),
    'sync_file_range': ((), 'The named sync_file_range01 case is in cohort K, not A–J.'),
    'sendfile': (('sendfile02', 'sendfile03', 'sendfile05', 'sendfile06'),
                 'Regular-file input; bad output fd uses a NULL offset and negative offset uses valid endpoints. '
                 'Does not assert the nonpositionable input or combined-fault branches.'),
    'sched_getaffinity': ((), 'No reviewed A–J combined buffer-capacity and target selection assertion.'),
    'connect': ((), 'No reviewed A–J assertion combining address length and a non-socket fd.'),
    'sendmsg': ((), 'No reviewed A–J compat-flag and descriptor precedence assertion.'),
    'recvmsg': ((), 'No reviewed A–J compat-flag and descriptor precedence assertion.'),
    'recvmmsg': ((), 'No reviewed A–J combined timeout-value and descriptor assertion.'),
}


def parse_rows(path, pattern, key, prefix):
    found = {}
    for line_no, line in enumerate(path.read_text().split('\n'), 1):
        if not line.startswith(prefix):
            continue
        parsed = pattern.fullmatch(line)
        if not parsed or parsed[key] in found:
            raise ValueError(f'bad or duplicate record at {path}:{line_no}')
        found[parsed[key]] = (line_no, parsed.groups())
    return found


def observation(path):
    return parse_rows(path, OBS, 1, 'ERRNO_OBS ')


def differences(path):
    return parse_rows(path, DIFF, 2, tuple(tag + ' ' for tag in (*DIFFERENCE_TAGS, 'documented-unsupported')))


def check_comparator(path, rows):
    summaries = [line for line in path.read_text().splitlines() if line.startswith('observations=')]
    if len(summaries) != 1:
        raise ValueError(f'no unique comparator summary: {path}')
    summary = {k: int(v) for k, v in (f.split('=', 1) for f in summaries[0].split())}
    classes = Counter(parts[0] for _, parts in rows.values())
    actual_differences = sum(classes[tag] for tag in DIFFERENCE_TAGS)
    if (summary != {'observations': 821, 'scored_match': 821 - len(rows),
                    'target_difference': actual_differences, 'linux_calibration_disagreement': 0,
                    'uncalibrated_difference': 0, 'documented_unsupported': classes['documented-unsupported'],
                    'unscored': 0} or
            path.with_suffix('.exit').read_text() != f'{int(actual_differences > 0)}\n'):
        raise ValueError(f'comparator result, summary and exit differ: {path}')


def fixture_blocks(path):
    start = -1
    rows = path.read_text().split('\n')
    result = {}
    for i, line in enumerate(rows):
        if line == '    {':
            start = i
        hit = re.search(r'printf\("ERRNO_OBS %s rc=%ld errno=%d\\n", "([^"]+)"', line)
        if hit:
            close = rows.index('    }', i)
            if start == -1 or hit[1] in result:
                raise ValueError(f'unbound fixture {hit[1]} at {path}:{i + 1}')
            result[hit[1]] = (i + 1, tuple(rows[start:close + 1]))
    return result


def read(r01, aj, original):
    accepted(aj / '.accepted', aj.with_suffix('.guard.exit'))
    accepted(aj / 'classification.accepted', aj / 'classification.guard.exit')
    if (r01 / 'freeze/.accepted').read_text() != ACCEPTED or (r01 / 'compile.exit').read_text() != '0\n':
        raise ValueError('unaccepted frozen r01')
    linux = {}
    for identity, number in (('root', 0), ('nobody', 65534)):
        lane = r01 / f'linux-{identity}'
        accepted(lane / '.accepted', lane.with_suffix('.guard.exit'))
        for name in ('exit', 'controls.exit', 'calibrate.exit'):
            if (lane / name).read_text() != '0\n':
                raise ValueError(f'unaccepted Linux raw lane: {lane}/{name}')
        if any((lane / name).read_text() != f'uid={number} gid={number} groups={number}\n'
               for name in ('identity', 'controls.identity')):
            raise ValueError(f'wrong Linux identity: {lane}')
        calibration = json.loads((lane / 'calibrate.stdout').read_text())
        if calibration['observations'] != 821 or calibration['agree'] != 821 or calibration['disagreements']:
            raise ValueError(f'uncalibrated Linux lane: {lane}')
        linux[identity] = observation(lane / 'stdout')
    gov = r01 / 'gvisor-release-20261116.0'
    accepted(gov / '.accepted', r01 / 'gvisor.guard.exit')
    for name in ('exit', 'controls.exit'):
        if (gov / name).read_text() != '0\n':
            raise ValueError(f'unaccepted gVisor raw lane: {gov}/{name}')
    if ((gov / 'outer-linux-release').read_text().strip() != '7.2.3'
            or (gov / 'runsc-version').read_text().splitlines()[0] != 'runsc version release-20261116.0'):
        raise ValueError('wrong gVisor release or hosting kernel')
    if (gov / 'capture-complete').read_text() != 'ROUND4_GVISOR_FILE_DONE\n':
        raise ValueError('incomplete gVisor transport')
    target = observation(gov / 'stdout')
    raw = differences(gov / 'raw.stdout')
    profiled = differences(gov / 'profiled.stdout')
    check_comparator(gov / 'raw.stdout', raw)
    check_comparator(gov / 'profiled.stdout', profiled)
    registry = json.loads((r01 / 'freeze/registry.json').read_text())['cases']
    inventory = {r['label'] for r in registry}
    if len(registry) != 821 or len(inventory) != 821 or not all(x.keys() == inventory
                                                               for x in (*linux.values(), target)):
        raise ValueError('821-case raw inventories did not reconcile')
    old = {r['errno_case']: r for r in tsv(aj / 'probes57.tsv')}
    if len(old) != 57 or set(raw) != set(profiled) or not old.keys() <= profiled.keys():
        raise ValueError('r01 differences and baseline-57 membership do not reconcile')
    fixtures = fixture_blocks(r01 / 'freeze/errno-standalone.c')
    if (original.parent / '.accepted').read_text() != ACCEPTED:
        raise ValueError('unaccepted original generated source')
    legacy = fixture_blocks(original)
    bindings = {r['label']: r for r in json.loads((r01 / 'freeze/bindings.json').read_text())}
    invocations = {r['case_name']: r for r in tsv(aj / 'invocations.tsv')}
    if len(invocations) != 240 or sum(int(r['linux_comparable']) for r in invocations.values()) != 229:
        raise ValueError('wrong A–J LTP denominator')
    events = tsv(aj / 'assertions.tsv')
    anchored = {r['original']: r for r in events}
    by_case = {}
    for event in events:
        by_case.setdefault((event['case_name'], event['lane']), []).append(event['original'])
    eligible_nonpass = {r['case_name'] for r in tsv(aj / 'gvisor-nonpass-assertions.tsv')}
    rows = []
    for label, (line, entry) in profiled.items():
        disposition, _, lrc, lerr, grc, gerr = entry
        raw_entry = raw[label][1]
        if raw_entry[0] not in DIFFERENCE_TAGS or raw_entry[1:] != entry[1:]:
            raise ValueError(f'{label}: raw and profiled comparator do not reconcile')
        if any(items[label][1][1:] != (lrc, lerr) for items in linux.values()) or target[label][1][1:] != (grc, gerr):
            raise ValueError(f'{label}: original observations do not match comparator')
        if disposition == 'documented-unsupported':
            continue
        baseline = old.get(label)
        if baseline:
            if fixtures[label][1] != legacy[label][1] or (lrc, lerr, grc, gerr) != tuple(
                    baseline[k] for k in ('linux_rc', 'linux_errno', 'gvisor_rc', 'gvisor_errno')):
                raise ValueError(f'{label}: changed baseline fixture/observation cannot inherit old overlap')
            related = tuple(filter(None, baseline['a_j_related_invocations'].split(';')))
            verdict, why = baseline['ltp_detection'], baseline['source_reason']
            la, ga = baseline['linux_assertion'], baseline['gvisor_assertion']
            if any(a not in anchored for a in filter(None, (la + ';' + ga).split(';'))):
                raise ValueError(f'{label}: inherited raw evidence is missing')
            predicates = []
        else:
            related, why = RELATED[label.split(':', 1)[0]]
            predicates = bindings[label]['checks']
            if not predicates or not set(related) <= invocations.keys() or set(related) & eligible_nonpass:
                raise ValueError(f'{label}: related failing assertions need independent assessment')
            verdict = 'no-confirmed-same-assertion'
            la = ga = ''
        rows.append(dict(
            errno_case=label, scope='retained-435' if baseline else 'r01-only',
            checks=json.dumps(predicates), linux_rc=lrc, linux_errno=lerr, gvisor_rc=grc, gvisor_errno=gerr,
            linux_root=f'{r01}/linux-root/stdout:{linux["root"][label][0]}',
            linux_nobody=f'{r01}/linux-nobody/stdout:{linux["nobody"][label][0]}',
            gvisor_original=f'{gov}/stdout:{target[label][0]}', raw_comparator=f'{gov}/raw.stdout:{raw[label][0]}',
            profiled_comparator=f'{gov}/profiled.stdout:{line}',
            frozen_source=f'{r01}/freeze/errno-standalone.c:{fixtures[label][0]}',
            baseline_adjudication=baseline['original_probe'] if baseline else '',
            related_ltp_invocations=';'.join(related), ltp_detection=verdict, reason=why,
            exact_linux_assertion=la, exact_gvisor_assertion=ga,
            linux_related_case_context=';'.join(x for n in related for x in by_case.get((n, 'linux'), ())),
            gvisor_related_case_context=';'.join(x for n in related for x in by_case.get((n, 'gvisor'), ())),
        ))
    summary = {
        'calibrated_linux_cases_each_identity': len(inventory),
        'raw_difference_rows': len(raw),
        'profiled_documented_unsupported': sum(v[1][0] == 'documented-unsupported' for v in profiled.values()),
        'profiled_divergence_union': len(rows), 'by_scope': dict(Counter(r['scope'] for r in rows)),
        'exact_overlap_ids': [r['errno_case'] for r in rows if r['ltp_detection'] == 'detected'],
        'r01_only_exact_overlap_ids': [r['errno_case'] for r in rows if r['scope'] == 'r01-only'
                                       and r['ltp_detection'] == 'detected'],
        'a_j_invocations': len(invocations), 'a_j_linux_whole_pass': 229,
        'limits': 'Bounded to the archived A–J assertion data; related contexts are not paired exact assertions.',
    }
    return rows, summary


def main():
    p = ArgumentParser(description=__doc__)
    for name in ('r01', 'crosswalk_a_j', 'original_generated_source', 'output'):
        p.add_argument(name, type=Path)
    arg = p.parse_args()
    rows, summary = read(arg.r01, arg.crosswalk_a_j, arg.original_generated_source)
    arg.output.mkdir(mode=0o700)
    write(arg.output / 'probes-r01-union.tsv', rows)
    write(arg.output / 'r01-only.tsv', [r for r in rows if r['scope'] == 'r01-only'])
    (arg.output / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(json.dumps(summary, indent=2))


if __name__ == '__main__':
    main()
