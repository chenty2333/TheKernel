"""Find syntactic literal errno returns in bounded Linux x86-64 native entry bodies."""

import argparse
from bisect import bisect_right
from collections import Counter, defaultdict
from dataclasses import asdict, dataclass, field
import json
from pathlib import Path
import re

from linux_errno_numbers import LINUX_ERRNO
from linux_errno_spec import ERRNO_SPEC, load_contracts


TABLE = "arch/x86/entry/syscalls/syscall_64.tbl"
NI_FILE = "kernel/sys_ni.c"
X64_NI_FILE = "arch/x86/kernel/process.c"
NI = "sys_ni_syscall"
X64_NI = "__x64_sys_ni_syscall"
EXPLICIT_NI = "linux-explicit-enosys"
RSEQ_OFF = "linux-rseq-slice-disabled"
RSEQ_SYMBOL = "sys_rseq_slice_yield"
IDENT = r"[A-Za-z_][A-Za-z0-9_]*"
LOCATION = re.compile(r"([a-zA-Z0-9_./-]+\.[ch]):([1-9][0-9]*)(?:-([1-9][0-9]*))?")
LEX = re.compile(r'/\*[\s\S]*?(?:\*/|\Z)|//(?:\\\n|[^\n])*|"(?:\\[\s\S]|[^"\\\n])*"|'
                 r"'(?:\\[\s\S]|[^'\\\n])*'|[\"']")
DIRECTIVE = re.compile(r"^[ \t]*#[ \t]*([a-zA-Z_]+)\b(?:\\\n|[^\n])*", re.M)
ENTRY = re.compile(rf"^[ \t]*(?:SYSCALL_DEFINE[0-6]\s*\(\s*({IDENT})\s*(?=[,)])|"
                   rf"(?:(?:asmlinkage|__visible|__noreturn|noinstr)\s+)*long\s+"
                   rf"((?:__x64_)?sys_[A-Za-z0-9_]+)\s*\()", re.M)
LITERAL = re.compile(r"\breturn\b\s*-\s*(E[A-Z0-9_]+)\s*;")


@dataclass(frozen=True)
class Entry:
    number: int
    abi: str
    name: str
    symbol: str | None
    line: int


@dataclass(frozen=True)
class Definition:
    at: str
    literals: tuple[tuple[int, int, str], ...]
    guarded: bool
    path: str
    form: str


@dataclass
class Index:
    definitions: dict[str, list[Definition]] = field(default_factory=lambda: defaultdict(list))
    rseq_fallbacks: list[str] = field(default_factory=list)

    def add(self, other):
        for symbol, defs in other.definitions.items():
            self.definitions[symbol].extend(defs)
        self.rseq_fallbacks.extend(other.rseq_fallbacks)


def parse_table(text):
    entries, seen_names = {}, set()
    for line, original in enumerate(text.splitlines(), 1):
        fields = original.partition("#")[0].split()
        if not fields:
            continue
        if len(fields) < 3 or fields[1] not in {"common", "64", "x32"}:
            raise ValueError(f"bad syscall table row {line}")
        if fields[1] == "x32":
            continue
        entries_at = fields[3] if len(fields) > 3 and fields[3] != "-" else None
        if not (re.fullmatch(r"[0-9]+", fields[0]) and re.fullmatch(IDENT, fields[2])
                and (entries_at is None or re.fullmatch(IDENT, entries_at))):
            raise ValueError(f"bad native syscall table row {line}")
        number, abi, name = int(fields[0]), fields[1], fields[2]
        if number in entries or name in seen_names:
            raise ValueError(f"duplicate native syscall at table line {line}")
        entries[number] = Entry(number, abi, name, entries_at, line)
        seen_names.add(name)
    return list(entries.values())


def bind(contracts, table):
    """Prove that every native numbered table row belongs to exactly one contract ID."""
    groups = defaultdict(list)
    for entry in table:
        if entry.symbol in (None, NI):
            ident = EXPLICIT_NI
        elif entry.name == "rseq_slice_yield" and entry.symbol == RSEQ_SYMBOL:
            ident = RSEQ_OFF
        else:
            ident = f"linux-{entry.name}"
        groups[ident].append(entry)
    wanted = {contract["id"] for contract in contracts}
    if wanted != groups.keys():
        raise ValueError(f"contract/table binding differs: model-only={sorted(wanted - groups.keys())}, "
                         f"table-only={sorted(groups.keys() - wanted)}")
    return groups


def coordinates(path, first, last):
    return f"{path}:{first}" + (f"-{last}" if last != first else "")


def space(value):
    return re.sub(r"[^\n]", " ", value)


def clean_token(match):
    token = match[0]
    if token.startswith("/*") and not token.endswith("*/") or token in ("'", '"'):
        raise ValueError("unterminated comment or literal")
    # A literal is one non-whitespace token, not an erased operand.
    return space(token) if token.startswith("/") else "@" + space(token[1:])


def native_truth(directive, expression, config):
    if directive == "if" and expression in ("0", "1"):
        return expression == "1"
    if directive in ("ifdef", "ifndef") and expression in config:
        return config[expression] == (directive == "ifdef")
    if directive == "if" and (defined := re.fullmatch(rf"(!?)\s*defined\s*\(\s*({IDENT})\s*\)", expression)):
        if defined[2] in config:
            return config[defined[2]] != bool(defined[1])
    return None


def without_directives(text):
    directives = list(DIRECTIVE.finditer(text))
    config = {"CONFIG_X86_64": True, "CONFIG_X86_32": False}
    for match in directives:
        if match[1] in {"define", "undef"}:
            name = re.match(rf"\s*({IDENT})", text[match.end(1):match.end()])
            if name:
                config.pop(name[1], None)
    stack, uncertain, discard = [], [], []
    for match in directives:
        directive = match[1]
        if directive in {"if", "ifdef", "ifndef"}:
            stack.append([match, []])
        elif directive in {"elif", "elifdef", "elifndef", "else"}:
            if not stack or (stack[-1][1] and stack[-1][1][-1][1] == "else"):
                raise ValueError(f"unmatched #{directive}")
            stack[-1][1].append(match)
        elif directive == "endif":
            if not stack:
                raise ValueError("unmatched #endif")
            opening, branches = stack.pop()
            expression = text[opening.end(1):opening.end()].strip()
            choice = native_truth(opening[1], expression, config)
            if choice is None or any(branch[1] != "else" for branch in branches):
                uncertain.append((opening.start(), match.end()))
            elif not choice:
                boundary = branches[0] if branches else match
                discard.append((opening.end(), boundary.start()))
            elif branches:
                discard.append((branches[0].end(), match.start()))
    if stack:
        raise ValueError("unterminated conditional")
    intervals = [(start, stop) for start, stop in uncertain
                 if not any(left <= start and right >= stop for left, right in discard)]
    spans = sorted(discard + [m.span() for m in directives])
    parts, end = [], 0
    for start, stop in spans:
        if stop <= end:
            continue
        start = max(start, end)
        parts.extend((text[end:start], space(text[start:stop])))
        end = stop
    parts.append(text[end:])
    return "".join(parts), intervals


def balanced_end(text, start, opening, closing):
    depth = 0
    for pos in range(start, len(text)):
        if text[pos] == opening:
            depth += 1
        elif text[pos] == closing:
            depth -= 1
            if not depth:
                return pos
    return None


def index_source(path, source):
    text, intervals = without_directives(LEX.sub(clean_token, source))
    newlines = [m.start() for m in re.finditer("\n", text)]

    def lineno(offset):
        return bisect_right(newlines, offset - 1) + 1

    def guarded(start, stop):
        return any(left < stop and right > start for left, right in intervals) or "\\\n" in text[start:stop]

    index = Index()
    if path == NI_FILE:
        for match in re.finditer(r"^[ \t]*COND_SYSCALL\s*\(\s*rseq_slice_yield\s*\)\s*;", text, re.M):
            if not guarded(match.start(), match.end()):
                index.rseq_fallbacks.append(coordinates(path, lineno(match.start()), lineno(match.end() - 1)))
    for match in ENTRY.finditer(text):
        symbol = f"sys_{match[1]}" if match[1] is not None else match[2].removeprefix("__x64_")
        form = "syscall-macro" if match[1] is not None else (
            "x64-function" if match[2].startswith("__x64_") else "plain-function")
        opening = text.index("(", match.start(), match.end())
        signature_end = balanced_end(text, opening, "(", ")")
        if signature_end is None:
            continue
        next_token = re.match(r"\s*\{", text[signature_end + 1:])
        if not next_token:  # Prototype or an unsupported definition form.
            continue
        body = signature_end + next_token.end()
        end = balanced_end(text, body, "{", "}")
        uncertain = end is None or guarded(match.start(), end + 1)
        at = coordinates(path, lineno(match.start()), lineno(end if end is not None else body))
        literals = () if uncertain else tuple((lineno(m.start()), lineno(m.end() - 1), m[1])
                                             for m in LITERAL.finditer(text, body + 1, end))
        index.definitions[symbol].append(Definition(at, literals, uncertain, path, form))
    return index


def location(value):
    match = LOCATION.fullmatch(value) if isinstance(value, str) else None
    if not match or match[1].startswith("/") or ".." in Path(match[1]).parts:
        raise ValueError(f"invalid source location {value!r}")
    first, last = int(match[2]), int(match[3] or match[2])
    if first > last:
        raise ValueError(f"reversed source location {value!r}")
    return match[1], first, last


def scan_contract(contract, entries, index, errno_numbers=LINUX_ERRNO):
    ident, model = contract["id"], contract["errno_model"]
    symbol = NI if ident in {EXPLICIT_NI, RSEQ_OFF} else entries[0].symbol
    row = {"contract": ident, "native_entries": [asdict(e) for e in entries],
           "effective_symbol": X64_NI if ident == EXPLICIT_NI else symbol,
           "entry_literal_sites": None, "full_path_sites": None, "sites": []}
    if ident == EXPLICIT_NI:
        row["profile"] = "Native table selects the x64 NI stub (arch/x86/entry/syscall_64.c:34-39)."
    if ident == RSEQ_OFF:
        row["profile"] = "Assumes CONFIG_RSEQ_SLICE_EXTENSION is disabled; enabled body is not counted."
        if len(index.rseq_fallbacks) != 1:
            return {**row, "status": "unresolved", "reason": "weak-fallback-not-unique"}
        row["profile_source"], = index.rseq_fallbacks
    defs = index.definitions.get(symbol, ())
    if ident == EXPLICIT_NI:
        defs = [d for d in defs if d.form in {"syscall-macro", "x64-function"}]
    elif ident == RSEQ_OFF:
        # The architecture's weak COND_SYSCALL stub calls the plain C symbol,
        # not the x64 entry stub generated from SYSCALL_DEFINE0(ni_syscall).
        defs = [d for d in defs if d.form == "plain-function"]
    row["definition_candidates"] = [d.at for d in defs]
    if len(defs) != 1:
        return {**row, "status": "unresolved", "reason": "multiple-definitions" if defs else "missing-definition"}
    definition = defs[0]
    if definition.guarded:
        return {**row, "status": "unresolved", "reason": "preprocessor"}
    checks = [(check["id"], errno_numbers.get(check["errno"]),
               [location(check[k]) for k in ("source", "report_at") if k in check]) for check in model["checks"]]
    for first, last, name in definition.literals:
        errno = errno_numbers.get(name)
        linked = [ident for ident, expected, ranges in checks if errno is not None and errno == expected and any(
            path == definition.path and start <= last and end >= first for path, start, end in ranges)]
        row["sites"].append({"at": coordinates(definition.path, first, last), "errno": name,
                             "errno_number": errno, "candidate_checks": linked})
    return {**row, "status": "scanned-entry", "entry_literal_sites": len(row["sites"])}


def source_hints(contracts):
    paths = {NI_FILE, X64_NI_FILE}
    for contract in contracts:
        model = contract["errno_model"]
        paths.add(location(model["source"])[0])
        for check in model["checks"]:
            paths.update(location(check[k])[0] for k in ("source", "report_at") if k in check)
    return sorted(path for path in paths if path.endswith(".c"))


def report(linux, spec):
    makefile = (linux / "Makefile").read_text(encoding="utf-8")
    for field, value in (("VERSION", 7), ("PATCHLEVEL", 2), ("SUBLEVEL", 3)):
        if re.findall(rf"^{field}[ \t]*=[ \t]*(\d+)[ \t]*$", makefile, re.M) != [str(value)]:
            raise ValueError(f"{linux}: expected the Linux 7.2.3 source tree")
    contracts = load_contracts(spec)
    table = parse_table((linux / TABLE).read_text(encoding="utf-8"))
    groups = bind(contracts, table)
    if (len(table), len(contracts), len(groups[EXPLICIT_NI])) != (385, 369, 17):
        raise ValueError("expected 385 native rows, 369 contracts and 17 table-selected NI rows for Linux 7.2.3")
    errno_numbers = dict(LINUX_ERRNO)
    internal = (linux / "include/linux/errno.h").read_text(encoding="utf-8")
    errno_numbers.update((name, int(number)) for name, number in re.findall(
        r"^#define[ \t]+(E[A-Z0-9_]+)[ \t]+([0-9]+)\b", internal, re.M) if name not in errno_numbers)
    index, unavailable = Index(), {}
    paths = source_hints(contracts)
    for path in paths:
        try:
            actual = (linux / path).resolve()
            if not actual.is_relative_to(linux.resolve()):
                raise ValueError("source path resolves outside the Linux tree")
            index.add(index_source(path, actual.read_text(encoding="utf-8")))
        except (OSError, ValueError) as error:
            unavailable[path] = str(error)
    rows = [scan_contract(c, groups[c["id"]], index, errno_numbers) for c in contracts]
    return {"linux_release": "7.2.3", "native_table_rows": len(table), "contract_ids": len(rows),
            "scan_statuses": dict(Counter(row["status"] for row in rows)), "hint_files": len(paths),
            "unavailable_hint_files": unavailable, "contracts": rows}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux", required=True, type=Path, help="Linux v7.2.3 source tree")
    parser.add_argument("--spec", type=Path, default=ERRNO_SPEC, help="standalone errno specification")
    parser.add_argument("--summary", action="store_true", help="omit detailed contract rows")
    args = parser.parse_args()
    try:
        result = report(args.linux, args.spec)
    except (OSError, ValueError) as error:
        parser.exit(2, f"entry sites: {error}\n")
    if args.summary:
        del result["contracts"]
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
