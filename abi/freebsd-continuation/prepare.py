"""Build the independent, statically filtered ordinary FreeBSD cohort."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / 'diagnostic'))
from derive import fixture_blocks, generate_controls, program  # noqa: E402
from compare import read_registry  # noqa: E402

EXPECTED = 435
EXCLUSIONS = json.loads(Path(__file__).with_name("exclusions.json").read_text(encoding="utf-8"))
FAMILY = re.compile(re.escape(EXCLUSIONS["family"]), re.I)
REASON = EXCLUSIONS["reason"]
CALL = re.compile(r'\bsyscall\s*\(')
# The pinned compiler headers lack SYS_cachestat; the frozen ordinary
# cachestat blocks use its x86-64 Linux table number explicitly.
NUMBER = re.compile(r'\bsyscall\s*\(\s*(?:SYS_[a-zA-Z0-9_]+|451)\s*[,)]')
UNKNOWN_CODE = re.compile(r'\b(?:__asm__|asm|execve|execv|execvp|system|popen|dlopen|dlmopen|dlsym)\s*\(')


def blocked(label, block):
    return bool(FAMILY.search(label) or FAMILY.search(block))


def check_source(source):
    if FAMILY.search(source) or UNKNOWN_CODE.search(source) or len(CALL.findall(source)) != len(NUMBER.findall(source)):
        raise ValueError('source contains a disallowed family or unresolved syscall/launch path')


def selected(blocks, cases):
    if [label for label, _ in blocks] != [row['label'] for row in cases]:
        raise ValueError('blocks and registry differ')
    keep, excluded, retained = [], [], []
    for row, (label, block) in zip(cases, blocks):
        if blocked(label, block):
            excluded.append({'label': label, 'reason': REASON})
        else:
            keep.append(row)
            retained.append((label, block))
    return keep, excluded, retained


def command(*args):
    return subprocess.check_output(args, text=True, encoding='utf-8')


def audit_binary(binary):
    info = command('readelf', '-hW', binary)
    phdr = command('readelf', '-lW', binary)
    dynamic = command('readelf', '-dW', binary)
    if ('ELF64' not in info or 'Advanced Micro Devices X86-64' not in info or
            re.search(r'\bINTERP\b', phdr) or 'NEEDED' in dynamic):
        raise ValueError('expected a static native x86-64 ELF without an interpreter')
    symbols = command('nm', '--defined-only', binary)
    if FAMILY.search(symbols) or re.search(r'(?m)\b(?:execve|execv|execvp|system|popen|dlopen|dlmopen|dlsym)$', symbols):
        raise ValueError('unexpected linked inotify/dynamic-loader/helper launcher symbol')
    fence = command('objdump', '-d', '--disassemble=__wrap_syscall', binary)
    if ('<__wrap_syscall>:' not in fence or 'ud2' not in fence or
            not all(re.search(r'cmp\s+\$0x' + value + r',%edi', fence) for value in ('fd', '126', 'fe', 'ff')) or
            not re.search(r'jmp\s+[^\n]*<syscall>', fence)):
        raise ValueError('generic libc syscall denial fence was not linked as intended')
    # The only dispatched generic variadic calls are fenced. Separately reject
    # static direct inlines that load one of the denied numbers into RAX.
    text = command('objdump', '-d', '--no-show-raw-insn', binary)
    if re.search(r'\bmov\w*\s+\$0x(?:fd|126|fe|ff),%[er]ax\b', text):
        raise ValueError('possible direct machine-code load of an excluded syscall number')


def build(work, round4):
    if os.environ.get('ROUND4_GUARD_PID') != str(os.getppid()):
        raise ValueError('build only under the host timing guard')
    prior = round4 / 'extended-whole-cohort'
    old = round4 / 'expanded-inputs'
    for receipt in (prior / '.accepted', prior / 'linux/.accepted', old / '.accepted'):
        if not receipt.is_file():
            raise ValueError(f'missing prior frozen-input or calibrated-Linux acceptance: {receipt}')
    frozen = prior / 'registry.json'
    registry = json.loads(frozen.read_text())
    if len(read_registry(frozen)) != EXPECTED:
        raise ValueError(f'expected frozen {EXPECTED} labels')
    c = (prior / 'errno-standalone.c').read_text()
    blocks = fixture_blocks(c, registry)
    kept, exclude, retained = selected(blocks, registry['cases'])
    if len(exclude) != 3 or {row['label'] for row in exclude} != {row['label'] for row in registry['cases'] if FAMILY.search(row['label'])}:
        raise ValueError('unexpected frozen exclusion membership; review before executing')
    controls = generate_controls((old / 'errno-controls.c').read_text())
    sources = {'cases': program(c.split('\nint main(void) {\n', 1)[0], retained), 'controls': controls}
    for source in sources.values():
        check_source(source)
    out = work / 'elf'
    if out.exists():
        raise ValueError(f'will not replace {out}')
    specs = round4.parent / 'apps-dev/musl-host/local-musl-gcc.specs'
    scratch = work / 'scratch'
    scratch.mkdir(exist_ok=True, mode=0o700)
    with tempfile.TemporaryDirectory(prefix='build-', dir=work) as tmp:
        tmp = Path(tmp)
        product = tmp / 'elf'
        product.mkdir(mode=0o700)
        for name, source in sources.items():
            generated = tmp / f'{name}.c'
            generated.write_text(source, encoding='utf-8')
            binary = product / f'diagnostic-{name}'
            subprocess.run(['gcc', f'-specs={specs}', '-std=c11', '-Wall', '-Wextra', '-Werror', '-O2', '-static',
                            '-Wl,--wrap=syscall', generated, HERE / 'deny.S', '-o', binary],
                           check=True, env={**os.environ, 'TMPDIR': str(scratch)})
            audit_binary(binary)
            binary.chmod(0o500)
        (product / 'registry.json').write_text(json.dumps({'cases': kept}, indent=2) + '\n')
        (product / 'exclusions.json').write_text(json.dumps({'expected_cases': EXPECTED, 'excluded': exclude}, indent=2) + '\n')
        product.rename(out)
    print(f'Frozen {EXPECTED}, retained {len(kept)}, excluded {len(exclude)}; two static ELFs verified.')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('round4', type=Path)
    a = p.parse_args()
    r = a.round4.resolve()
    expected = Path.home() / '.cache/thekernel-targets/refactor-engineering/round4'
    if r != expected or not r.is_dir():
        p.error('wrong private round4 root')
    work = r / 'freebsd-continuation'
    work.mkdir(exist_ok=True, mode=0o700)
    try:
        build(work, r)
    except (OSError, ValueError, subprocess.SubprocessError) as e:
        p.exit(2, f'FreeBSD continuation build not admitted: {e}\n')


if __name__ == '__main__':
    main()
