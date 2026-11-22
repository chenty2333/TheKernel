"""Freeze the pinned syscall inventory and a deliberately fail-closed review."""

import argparse
from collections import defaultdict
import csv
import json
from pathlib import Path
import re


RELEASE = '20260529'
NEWER64_LEAVES = frozenset({'fcntl', 'fstat', 'ftruncate', 'pread', 'preadv', 'preadv2', 'pwrite',
                            'pwritev', 'pwritev2', 'sendfile', 'stat'})
TOKEN = re.compile(r"""(?:"[^"]*"|'[^']*'|\S+)""")
PLAIN = re.compile(r'[A-Za-z0-9_.+-]+')
SECURITY = re.compile(
    r'\bCVE\s*[-:]\s*\d{4}-\d{4,}\b|\{\s*"CVE"\s*,|'
    r'\b(?:security (?:vulnerability|bug|regression|flaw)|'
    r'privilege escalation|kernel (?:memory|stack) disclosure|'
    r'use.after.free vulnerability|proof.of.concept exploit)\b', re.I)


def suite(text):
    seen = set()
    for num, original in enumerate(text.splitlines(), 1):
        if not original.strip() or original.lstrip().startswith('#'):
            continue
        fields = TOKEN.findall(original)
        if len(fields) < 2 or fields[0] in seen:
            raise ValueError(f'invalid or duplicate suite row at line {num}')
        name, command, *args = fields
        seen.add(name)
        yield num, name, command, args


def security_hit(path):
    for line_no, line in enumerate(path.read_text(errors='replace').splitlines(), 1):
        if SECURITY.search(line):
            return line_no
    return None


def newer64_base(name, command, args, source):
    """Bind only the reviewed direct form <leaf>NN_64 -> <leaf>NN.c."""
    source = Path(source)
    parts = source.parts
    if (len(parts) != 3 or parts[0] != 'syscalls' or parts[1] not in NEWER64_LEAVES
            or name != command or args or not re.fullmatch(parts[1] + r'[0-9]{2}_64', command)):
        return None
    base = command.removesuffix('_64')
    return base if source.name == base + '.c' else None


def newer64_makefile(path):
    makefile = path.with_name('Makefile')
    if not makefile.is_file() or makefile.is_symlink():
        return False
    text = makefile.read_text()
    return ('include $(abs_srcdir)/../utils/newer_64.mk' in text.splitlines()
            and re.search(r'^%_64:\s*CPPFLAGS\s*\+=\s*-D_FILE_OFFSET_BITS=64(?:\s|$)', text, re.M) is not None)


def gather(source, reviewed):
    calls = list(suite((source / 'runtest/syscalls').read_text()))
    cve = defaultdict(list)
    for num, name, command, _ in suite((source / 'runtest/cve').read_text()):
        cve[name].append(num)
        cve[Path(command).name].append(num)
    paths = defaultdict(list)
    for directory in (source / 'syscalls', source / 'ipc/pipeio'):
        for path in sorted(directory.rglob('*')):
            if path.is_file() and not path.is_symlink() and path.suffix in ('.c', '.sh'):
                paths[path.name if path.suffix == '.sh' else path.stem].append(path)
    if not set(reviewed) <= {name for _, name, _, _ in calls}:
        raise ValueError('review contains names absent from upstream')
    records = []
    for line, name, command, args in calls:
        cmd = Path(command).name
        upstream = f'runtest/syscalls:{line}'
        source_paths = paths[cmd]
        security_sources = {f'runtest/cve:{n}' for n in cve[name] + cve[cmd]}
        safety_paths = source_paths
        if cmd.endswith('_64'):
            base = cmd.removesuffix('_64')
            # Neither a separate upstream invocation nor a build flag hides
            # security evidence for the underlying source or base command.
            safety_paths = source_paths + paths[base]
            security_sources.update(f'runtest/cve:{n}' for n in cve[base])
            source_paths = [p for p in paths[base] if not paths[cmd]
                            and newer64_base(name, command, args, p.relative_to(source))
                            and newer64_makefile(p)]
        if (name.lower().startswith('cve-') or cmd.lower().startswith('cve-')):
            security_sources.add(upstream)
        for path in safety_paths:
            hit = security_hit(path)
            if hit is not None:
                security_sources.add(f'{path.relative_to(source)}:{hit}')
        expected = reviewed.get(name)
        if security_sources:
            if expected:
                raise ValueError(f'{name}: manual allow conflicts with security evidence')
            state = 'security_excluded'
            provenance = ';'.join(sorted(security_sources))
        elif expected:
            candidate = [str(p.relative_to(source)) for p in source_paths]
            if (candidate != [expected['source']] or
                    not all(PLAIN.fullmatch(field) for field in (name, command, *args))):
                raise ValueError(f'{name}: reviewed source or direct invocation does not match release')
            state = 'allowed'
            provenance = expected['source'] + ': ' + expected['reason']
        else:
            state = 'hold_unreviewed'
            provenance = 'no affirmative static review' if source_paths else 'source command not resolved'
        records.append(dict(case_name=name, command=command, args_json=json.dumps(args),
                            upstream_line=line, review_state=state, review_source=provenance))
    return records


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('source', type=Path, help='verified release VERSION, runtest, syscalls')
    cli.add_argument('review', type=Path, help='manual source review TSV')
    cli.add_argument('output', type=Path, help='new freeze directory')
    args = cli.parse_args()
    if (args.source / 'VERSION').read_text().strip() != RELEASE:
        cli.error('wrong upstream VERSION')
    with args.review.open(newline='') as f:
        rows = list(csv.DictReader(f, delimiter='\t'))
    reviewed = {row['case_name']: row for row in rows}
    if len(reviewed) != len(rows) or not rows or any(not r['reason'].strip() for r in rows):
        cli.error('empty, duplicate or undocumented review')
    records = gather(args.source, reviewed)
    if len(records) != 1506:
        cli.error('wrong release syscall inventory size')
    subjects = [dict(name=r['case_name'], command=r['command'], arguments=json.loads(r['args_json']))
                for r in records if r['review_state'] == 'allowed']
    args.output.mkdir(mode=0o700)
    with (args.output / 'screen.tsv').open('x', newline='') as f:
        out = csv.DictWriter(f, fieldnames=list(records[0]), delimiter='\t', lineterminator='\n')
        out.writeheader()
        out.writerows(records)
    with (args.output / 'manifest.json').open('x') as f:
        json.dump(dict(ltp_release=RELEASE, suite='syscalls-reviewed', runner='direct-v1',
                       cases=subjects), f, indent=2)
        f.write('\n')


if __name__ == '__main__':
    main()
