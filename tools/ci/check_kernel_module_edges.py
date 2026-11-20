#!/usr/bin/env python3
"""Ratchet kernel module coupling in imports and inline crate-qualified paths.

This is a source-level check, not name resolution. It scans every configuration
(including test sources) together and does not resolve aliases or relative paths.
The default verification gate checks both graphs; --audit-inline explains which
inline paths are not also represented by an import.
"""
from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT / "tools/ci") not in sys.path:
    sys.path.insert(0, str(ROOT / "tools/ci"))

from linux_abi_gate import mask_rust_noncode  # noqa: E402

KERNEL_SRC = ROOT / "kernel/src"
BASELINE = ROOT / "config/kernel-module-edges.toml"
USE = re.compile(r"\buse\s+(?=[{*:\w])([^;]+);")
CRATE_ROOT = re.compile(r"\bcrate\s*::\s*")
IDENTIFIER = re.compile(r"[a-z_][a-z0-9_]*")
INLINE = re.compile(CRATE_ROOT.pattern + "(" + IDENTIFIER.pattern + r")\b")

Graph = dict[str, set[str]]


def module_of(path: Path) -> str:
    relative = path.relative_to(KERNEL_SRC)
    return relative.stem if len(relative.parts) == 1 else relative.parts[0]


def group_items(tree: str):
    """The children of a leading braced use list, ignoring nested commas."""
    depth = 0
    start = 1
    for index, char in enumerate(tree[1:], 1):
        if char == "{":
            depth += 1
        elif char == "}":
            if depth == 0:
                yield tree[start:index]
                return
            depth -= 1
        elif char == "," and depth == 0:
            yield tree[start:index]
            start = index + 1
    raise ValueError("unclosed group in use declaration")


def imports(tree: str, absolute: bool = False) -> set[str]:
    tree = tree.strip()
    if tree.startswith("{"):
        return {module for entry in group_items(tree) for module in imports(entry, absolute)}
    # A leading '::' addresses the extern prelude, not this crate's module tree.
    if not absolute:
        root = CRATE_ROOT.match(tree)
        return imports(tree[root.end():], True) if root else set()
    match = IDENTIFIER.match(tree)
    return {match[0]} if match and match[0] != "self" else set()


def targets(statement: str) -> set[str]:
    """Top-level crate targets from an already masked use statement."""
    return {module for match in USE.finditer(statement) for module in imports(match[1])}


def source_edges(source: str) -> tuple[set[str], set[str]]:
    masked = mask_rust_noncode(source)
    uses, inline = set(), set()
    previous = 0
    for statement in USE.finditer(masked):
        uses.update(imports(statement[1]))
        # Exclude exactly the declaration, not the whole line or enclosing
        # block. For example a scoped visibility path preceding 'use' is still
        # an inline dependency.
        inline.update(match[1] for match in INLINE.finditer(masked, previous, statement.start()))
        previous = statement.end()
    inline.update(match[1] for match in INLINE.finditer(masked, previous))
    return uses, inline


def collect_edges() -> tuple[Graph, Graph]:
    use_graph: Graph = {}
    inline_graph: Graph = {}
    for path in sorted(KERNEL_SRC.rglob("*.rs")):
        uses, inline = source_edges(path.read_text(encoding="utf-8"))
        module = module_of(path)
        for graph, targets_ in ((use_graph, uses), (inline_graph, inline)):
            others = targets_ - {module}
            if others:
                graph.setdefault(module, set()).update(others)
    return use_graph, inline_graph


def pairs(graph: Graph) -> set[tuple[str, str]]:
    return {(source, target) for source, targets_ in graph.items() for target in targets_}


def reciprocal(edges: set[tuple[str, str]]) -> int:
    return sum((target, source) in edges for source, target in edges) // 2


def pair_set(entries: object) -> set[tuple[str, str]]:
    if not isinstance(entries, list):
        raise ValueError("edge inventory must be a list")
    result = set()
    for pair in entries:
        if not isinstance(pair, str):
            raise ValueError("baseline edge must be a string")
        source, separator, target = (part.strip() for part in pair.partition("->"))
        if not separator or not source or not target:
            raise ValueError(f'edge {pair!r} must read "source -> target"')
        if target.startswith("crate::"):
            raise ValueError(f'edge {pair!r} repeats the crate root: both sides name a module under kernel/src')
        if not (IDENTIFIER.fullmatch(source) and IDENTIFIER.fullmatch(target)) or source == target:
            raise ValueError(f"edge {pair!r} must name exactly one distinct module on each side")
        if (source, target) in result:
            raise ValueError("baseline declares a duplicate edge")
        result.add((source, target))
    return result


def label(path: Path) -> str:
    return str(path.relative_to(ROOT)) if path.is_relative_to(ROOT) else str(path)


def describe(edges: set[tuple[str, str]]) -> list[str]:
    return [f"{source} -> {target}" for source, target in sorted(edges)]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--audit-inline", action="store_true", help="list inline paths not covered by imports")
    args = parser.parse_args([] if argv is None else argv)

    try:
        if not args.audit_inline:
            declared = tomllib.loads(BASELINE.read_text(encoding="utf-8"))
            if declared.get("schema") != 2:
                raise ValueError("baseline schema must be 2")
            baseline_use = pair_set(declared["edges"])
            baseline_inline = pair_set(declared["inline_edges"])
        use_graph, inline_graph = collect_edges()
        use, inline = pairs(use_graph), pairs(inline_graph)
    except (OSError, KeyError, ValueError) as error:
        print(f"kernel module edges: {label(BASELINE)} or kernel source is unusable: {error}", file=sys.stderr)
        return 1

    summary = (f"imports={len(use)} ({reciprocal(use)} reciprocal), "
               f"inline={len(inline)} ({reciprocal(inline)} reciprocal), "
               f"union={len(use | inline)} ({reciprocal(use | inline)} reciprocal)")
    if args.audit_inline:
        hidden = inline - use
        print(f"kernel module inline audit: {summary}")
        print(f"kernel module inline audit: {len(hidden)} edges bypass use declarations (hidden coupling):")
        for edge in describe(hidden):
            print(f"  {edge}")
        return 0

    fresh = [(kind, edges - baseline) for kind, edges, baseline in
             (("import", use, baseline_use), ("inline", inline, baseline_inline)) if edges - baseline]
    if fresh:
        for kind, edges in fresh:
            print(f"kernel module edges: {len(edges)} new {kind} edges ({summary}):", file=sys.stderr)
            print(*describe(edges), sep="\n", file=sys.stderr)
        print(f"Lift the boundary instead of widening it, or record the edge in "
              f"{label(BASELINE)} with the reason it is acceptable.", file=sys.stderr)
        return 1
    retired = [f"{kind}: {edge}" for kind, edges in
               (("import", baseline_use - use), ("inline", baseline_inline - inline))
               for edge in describe(edges)]
    if retired:
        print(f"kernel module edges: {summary}; remove retired edges from the list: {retired}", file=sys.stderr)
        return 1
    else:
        print(f"kernel module edges: {summary}, exactly the committed baseline")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
