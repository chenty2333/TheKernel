"""Lift frozen standalone errno blocks into an isolated diagnostic program."""

import argparse
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / 'linux-x86_64'))
import generate_errno as oracle

CONTROL_LABELS = ('rt_sigtimedwait', 'fd_table', 'pwrite64', 'fchdir')
MAIN = '\nint main(void) {\n'
TAIL = '    return puts("ERRNO_COMPLETE") == EOF || fflush(stdout) == EOF;\n}\n'
OBS_LINE = re.compile(r'        if \(printf\("ERRNO_OBS %s rc=%ld errno=%d\\n", "([a-z][a-z0-9_]*:[A-Z0-9_]+)",')
CTL_LINE = re.compile(r'        \{"([a-z0-9_]+)", (control_[a-z0-9_]+)\},')


def canonical(spec=oracle.ERRNO_SPEC):
    contracts = oracle.load_contracts(spec)
    return oracle.generate(contracts, standalone=True), oracle.generate_controls(), oracle.registry_for(contracts)


def fixture_blocks(source, registry):
    _, marker, body = source.partition(MAIN)
    if marker != MAIN or not body.endswith(TAIL):
        raise ValueError('canonical standalone main has changed')
    lines = body.removesuffix(TAIL).splitlines()
    result, start = [], 0
    while start < len(lines):
        if lines[start] != '    {':
            raise ValueError('unexpected line outside canonical observation block')
        try:
            stop = lines.index('    }', start + 1)
        except ValueError as error:
            raise ValueError('unterminated canonical observation block') from error
        block = lines[start:stop + 1]
        labels = [m[1] for line in block if (m := OBS_LINE.fullmatch(line))]
        if len(labels) != 1 or sum('const long rc = syscall(' in line for line in block) != 1:
            raise ValueError('expected exactly one canonical observation and syscall expression')
        result.append((labels[0], '\n'.join(block)))
        start = stop + 1
    expected = [c['label'] for c in registry['cases']]
    observed = [label for label, _ in result]
    if not expected or len(set(expected)) != len(expected) or observed != expected:
        raise ValueError('canonical observations differ from the frozen ordered registry')
    return result


def program(prefix, functions):
    out = [prefix, (HERE / 'driver.h').read_text(encoding='utf-8').rstrip(), '']
    for index, (_, body) in enumerate(functions):
        out.extend([f'static int diagnostic_{index}(void) {{', body, '    return 0;', '}', ''])
    out.append('static const struct diag_case cases[] = {')
    out.extend(f'    {{{json.dumps(label)}, diagnostic_{index}}},' for index, (label, _) in enumerate(functions))
    out.extend(['};', '', 'int main(int argc, char **argv) {',
                '    return diag_run(argc, argv, cases, sizeof(cases) / sizeof(cases[0]));', '}', ''])
    return '\n'.join(out)


def generate_fixtures(source, registry):
    return program(source.split(MAIN, 1)[0], fixture_blocks(source, registry))


def generate_controls(source):
    prefix, marker, body = source.partition(MAIN)
    _, opening, body = body.partition('    } controls[] = {\n')
    table, closing, _ = body.partition('\n    };\n')
    entries = [CTL_LINE.fullmatch(line) for line in table.splitlines()]
    if (not marker or not opening or not closing or not all(entries)
            or tuple(m[1] for m in entries) != CONTROL_LABELS):
        raise ValueError('canonical nominal controls have changed')
    functions = []
    for m in entries:
        label, func = m.groups()
        functions.append((label, f'''    const char *error = {func}();
    if (error) fprintf(stderr, "errno-controls %s: %s\\n", "{label}", error);
    if (printf("ERRNO_CONTROL %s %s\\n", "{label}", error ? "fail" : "pass") < 0 || error)
        return EXIT_FAILURE;'''))
    return program(prefix, functions)


def require_count(cases, expected):
    if expected < 1 or len(cases) != expected:
        raise ValueError(f'expected exactly {expected} frozen cases, got {len(cases)}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--frozen-inputs', type=Path, required=True, help='accepted round4 expanded-inputs directory')
    parser.add_argument('--spec', type=Path, default=oracle.ERRNO_SPEC,
                        help='independently frozen spec corresponding to this corpus')
    parser.add_argument('--expected-cases', type=int, required=True, help='original declared cohort size')
    parser.add_argument('--output', type=Path, required=True, help='new private source directory under /home')
    args = parser.parse_args()
    try:
        frozen = args.frozen_inputs
        if not (frozen / '.accepted').is_file():
            raise ValueError('missing accepted frozen-input receipt')
        source, controls, registry = canonical(args.spec)
        require_count(registry['cases'], args.expected_cases)
        if ((frozen / 'errno-standalone.c').read_bytes() != source.encode()
                or (frozen / 'errno-controls.c').read_bytes() != controls.encode()
                or json.loads((frozen / 'registry.json').read_bytes()) != registry):
            raise ValueError('current canonical output differs from frozen C/controls/registry')
        out = args.output.resolve()
        if not out.is_relative_to('/home') or out.is_relative_to(frozen.resolve()):
            raise ValueError('output must be a separate new directory under /home')
        fixture_source, control_source = generate_fixtures(source, registry), generate_controls(controls)
        out.mkdir(mode=0o700, exist_ok=False)
        (out / 'fixtures.c').write_text(fixture_source, encoding='utf-8')
        (out / 'controls.c').write_text(control_source, encoding='utf-8')
    except (OSError, ValueError) as error:
        parser.exit(2, f'diagnostic generator: {error}\n')


if __name__ == '__main__':
    main()
