"""Amalgamate immutable v1 and reviewed ordinary v2 cases; never write v1."""
import argparse
from itertools import chain
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "diagnostic"))
import derive

oracle = derive.oracle
IDENT = re.compile(r"[a-z][a-z0-9_]*")

def expand(contracts, families):
    old = {}
    for name, _, inputs in oracle.observation_groups(contracts, None):
        for marker, combo in inputs:
            old[(name, tuple(row["id"] for row in combo))] = name + ":" + marker
    models = {c["id"].removeprefix("linux-"): c["errno_model"] for c in contracts}
    seen, labels, bodies, records, provenance = set(old), set(old.values()), [], [], []
    for name, call in chain.from_iterable(f.items() for f in families):
        if not IDENT.fullmatch(name) or name not in models:
            raise ValueError(f"unknown syscall: {name}")
        checks = {x["id"]: x for x in models[name]["checks"]}
        index = {key: n for n, key in enumerate(checks)}
        args, rules = call["args"], call["rules"]
        if not 1 <= len(args) <= 6 or rules.keys() - checks.keys():
            raise ValueError(f"{name}: unknown checks or ABI arity: {rules.keys() - checks.keys()}")
        for ids in chain(((key,) for key in rules), call.get("pairs", ())):
            ids = tuple(sorted(ids, key=index.__getitem__))
            if len(ids) not in (1, 2) or len(set(ids)) != len(ids):
                raise ValueError(f"{name}: invalid combination {ids}")
            key = name, ids
            if key in old: continue
            if key in seen: raise ValueError(f"duplicate condition {key}")
            seen.add(key)
            rows = [checks[i] for i in ids]
            if len(rows) == 2:
                a,b = rows
                if (a["errno"] == b["errno"] or
                    (a.get("unordered") is not None and a["unordered"] == b.get("unordered"))):
                    raise ValueError(f"{name}: indistinguishable or unordered {ids}")
            changes = {}
            for i in ids:
                for pos, expr in rules[i].items():
                    if type(pos) != int or not 0 <= pos < len(args) or (pos in changes and changes[pos] != expr):
                        raise ValueError(f"{name}: incompatible arguments {ids}")
                    changes[pos] = expr
            exprs = ", ".join(changes.get(pos, expr) for pos, expr in enumerate(args))
            label = name + ":V2_" + "_AND_".join(i.upper() for i in ids)
            if label in labels: raise ValueError(f"{label}: duplicate label")
            labels.add(label)
            flags = []
            fields = set(re.findall(r"\bv2\.(\w+)", ", ".join(args) + ", " + exprs))
            if fields & {"fd","ro","dfd","file","missing","dir","nondir","dest","linkpath","emptydir"}: flags.append("V2_PATH")
            if "pipefd" in fields: flags.append("V2_PIPE")
            if "sock" in fields: flags.append("V2_SOCK")
            if "channel" in fields:
                flags.append("V2_CHANNEL")
                if call.get("datagram") == "seeded": flags.append("V2_SEED")
            number = call.get("number", "SYS_" + name)
            bodies.append((label, f'''    struct v2_resources v2 = {{0}};
    if (v2_prepare(&v2, {" | ".join(flags) or "0"})) {{ perror("prepare v2"); return 2; }}
    errno = 0;
    long result = syscall({number}, {exprs});
    int saved = result == -1 ? errno : 0;
    if (v2_cleanup(&v2)) {{ perror("cleanup v2"); return 2; }}
    return printf("ERRNO_OBS %s rc=%ld errno=%d\\n", "{label}", result, saved) < 0;'''))
            records.append({"label": label, "expected_errno": oracle.LINUX_ERRNO[rows[0]["errno"]]})
            provenance.append({"label": label, "checks": ids,
                               "source": [r["source"] for r in rows],
                               "report_at": [r.get("report_at", r["source"]) for r in rows]})
    return bodies, records, provenance

def generate(frozen, out):
    if not (frozen / ".accepted").is_file():
        raise ValueError("first supply the accepted v1 build")
    contracts = oracle.load_contracts()
    base_src, _, base_registry = derive.canonical()
    if (len(base_registry["cases"]) != 435 or
            base_src.encode() != (frozen / "errno-standalone.c").read_bytes() or
            base_registry != json.loads((frozen / "registry.json").read_text())):
        raise ValueError("v1 input or registry differs; cannot splice baseline")
    from families import paths, scalars, fds
    additional, records, provenance = expand(contracts, [paths.CALLS, fds.CALLS, scalars.CALLS])
    functions = derive.fixture_blocks(base_src, base_registry) + additional
    source = [base_src.split(derive.MAIN, 1)[0], (HERE / "runtime.h").read_text()]
    source.extend(f"static int run_{i}(void) {{\n{body}\n    return 0;\n}}" for i, (_, body) in enumerate(functions))
    source.append("static const struct {const char *label; int (*run)(void);} inputs[] = {")
    source.extend(f'    {{"{label}", run_{i}}},' for i, (label, _) in enumerate(functions))
    source.append((HERE / "main.h").read_text())
    out.mkdir(parents=True, exist_ok=False)
    (out / "errno-standalone.c").write_text("\n".join(source))
    (out / "registry.json").write_text(json.dumps({"cases": base_registry["cases"] + records}, indent=2)+"\n")
    (out / "bindings.json").write_text(json.dumps(provenance, indent=2)+"\n")
    print(f"baseline: 435; additions: {len(provenance)}; new single conditions: "
          f"{sum(len(r['checks']) == 1 for r in provenance)}; distinct syscalls, combined: "
          f"{len({label.split(':')[0] for label,_ in functions})}")

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("frozen", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    try:
        generate(args.frozen, args.output)
    except (ValueError, KeyError, OSError) as e:
        p.exit(1, str(e)+"\n")
