"""Account for existing LTP results; never run commands from a manifest."""

import argparse
from collections import Counter
import json
import math
from pathlib import Path
import re


LTP_RELEASE = "20260529"
KIRK_VERSION = "v4.2.0"
COUNTERS = ("passed", "failed", "broken", "skipped", "warnings")
INCOMPLETE = ("MISSING", "UNEXECUTED")
OUTCOMES = ("PASS", "FAIL", "BROK", "CONF", "WARN", "TIMEOUT", "PARTIAL", *INCOMPLETE)
KIRK_STATUS = {-1: "brok", 0: "pass", 2: "brok", 4: "warn", 32: "conf"}
LTP_TIMEOUT_LINES = {
    "Test timeouted, sending SIGKILL!",
    "Test timed out, sending SIGTERM!",
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def nonempty_text(value):
    return isinstance(value, str) and bool(value.strip())


def check_duration(value, where):
    require(type(value) in (int, float) and 0 <= value < math.inf,
            f"{where} must be finite and non-negative")


def read_invocation(record, where):
    command, arguments = record.get("command"), record.get("arguments")
    require(nonempty_text(command), f"{where}.command must be nonempty text")
    require(isinstance(arguments, list) and all(isinstance(arg, str) for arg in arguments),
            f"{where}.arguments must be an array of strings")
    return command, arguments


def read_manifest(manifest):
    require(isinstance(manifest, dict), "manifest must be an object")
    require(manifest.get("ltp_release") == LTP_RELEASE,
            f"manifest ltp_release must be {LTP_RELEASE}")
    require(manifest.get("kirk_version") == KIRK_VERSION,
            f"manifest kirk_version must be {KIRK_VERSION}")
    require(nonempty_text(manifest.get("suite")), "manifest suite must be nonempty text")
    cases = manifest.get("cases")
    require(isinstance(cases, list) and cases, "manifest cases must be a nonempty array")

    inventory = {}
    for index, case in enumerate(cases):
        where = f"manifest cases[{index}]"
        require(isinstance(case, dict) and nonempty_text(case.get("name")),
                f"{where} must have a nonempty name")
        name = case["name"]
        require(name not in inventory, f"{where}: duplicate case {name!r}")
        inventory[name] = read_invocation(case, where)
    return inventory


def check_syscalls_inventory(inventory, text):
    """Compare, never execute, complete records from the pinned guest's runtest/syscalls."""
    # Kirk v4.2.0 _get_cmd_args preserves surrounding quotes (not shlex.split).
    token = re.compile(r"""(?:"[^"]*"|'[^']*'|\S+)""")
    upstream = {}
    for num, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        fields = token.findall(line.strip())
        require(len(fields) >= 2 and fields[0] not in upstream, f"invalid/duplicate runtest line {num}")
        upstream[fields[0]] = (fields[1], fields[2:])
    require(len(upstream) == 1506, "expected all 1506 named invocations in LTP 20260529 runtest/syscalls")
    require(upstream == inventory, "manifest differs from the supplied release runtest/syscalls inventory")


def classify(status, retval, counters, duration, log, annotated_timeout):
    if annotated_timeout:
        return "TIMEOUT", "kirk_scheduler_log"
    if not LTP_TIMEOUT_LINES.isdisjoint(log.splitlines()):
        return "TIMEOUT", "ltp_timer_log"
    # A Kirk suite timeout fills unfinished cases with synthetic CONF records.
    if status == "conf" and duration == 0 and not log and counters == {
        "passed": 0, "failed": 0, "broken": 0, "skipped": 1, "warnings": 0,
    }:
        return "UNEXECUTED", "kirk_suite_timeout_placeholder"
    # The LTP result is a bitset. Kirk exports unrecognized combinations as
    # "fail", including WARN|CONF without any failed assertion. Preserve its
    # raw status separately; don't launder unknown nonzero exits as warnings.
    known_bits = not (retval & ~(1 | 2 | 4 | 32))
    if retval < 0 or counters["broken"] or (known_bits and retval & 2):
        return "BROK", None
    if counters["failed"] or not known_bits or retval & 1:
        return "FAIL", None
    if counters["warnings"] or retval & 4:
        return "WARN", None
    if retval & 32:
        return ("PARTIAL", "passed_and_skipped_subcases") if counters["passed"] else ("CONF", None)
    if counters["passed"] and counters["skipped"]:
        return "PARTIAL", "passed_and_skipped_subcases"
    if counters["skipped"]:
        return "CONF", "no_pass_and_skipped_subcases"
    if counters["passed"]:
        return "PASS", None
    return "BROK", "no_pass_reported"


def read_kirk(report, inventory, timeout_names, lane):
    require(isinstance(report, dict), f"{lane}: Kirk report must be an object")
    rows, environment, stats = (report.get(key) for key in ("results", "environment", "stats"))
    require(isinstance(rows, list), f"{lane}: results must be an array")
    require(isinstance(environment, dict) and environment.get("arch") == "x86_64",
            f"{lane}: expected x86_64 in environment.arch")
    if lane == "linux":
        release = environment.get("kernel")
        require(isinstance(release, str) and re.fullmatch(r"7\.2\.3(?:[-+][^\s/]*)?", release),
                "linux: require the pinned 7.2.3 reference kernel in Kirk environment.kernel")
    require(isinstance(stats, dict), f"{lane}: stats must be an object")
    check_duration(stats.get("runtime"), f"{lane} stats.runtime")
    timeouts = set(timeout_names)
    require(len(timeouts) == len(timeout_names), f"{lane}: duplicate timeout annotation")

    results = {}
    for index, row in enumerate(rows):
        where = f"{lane} results[{index}]"
        require(isinstance(row, dict) and nonempty_text(row.get("test_fqn")),
                f"{where} must have a nonempty test_fqn")
        name = row["test_fqn"]
        where += f" ({name!r})"
        require(name in inventory, f"{where}: unplanned case")
        require(name not in results, f"{where}: duplicate case")

        test = row.get("test")
        require(isinstance(test, dict), f"{where}.test must be an object")
        require(read_invocation(test, where) == inventory[name],
                f"{where}: invocation differs from manifest")

        codes = test.get("retval")
        require(isinstance(codes, list) and len(codes) == 1 and isinstance(codes[0], str)
                and re.fullmatch(r"-?(?:0|[1-9][0-9]*)", codes[0]),
                f"{where}.retval must be a one-element array containing an integer string")
        retval = int(codes[0])
        status = row.get("status")
        require(status == KIRK_STATUS.get(retval, "fail") and test.get("result") == status,
                f"{where}: Kirk status disagrees with retval or test.result")
        log, duration = test.get("log"), test.get("duration")
        require(isinstance(log, str), f"{where}.log must be a string")
        check_duration(duration, f"{where}.duration")

        counters = {key: test.get(key) for key in COUNTERS}
        for key, value in counters.items():
            require(type(value) is int and value >= 0, f"{where}.{key} must be a non-negative int")
        annotated_timeout = name in timeouts
        require(not annotated_timeout or retval == -1,
                f"{where}: timeout annotation requires Kirk scheduler retval -1")
        outcome, evidence = classify(status, retval, counters, duration, log, annotated_timeout)
        results[name] = {
            "outcome": outcome,
            "result_index": index,
            "kirk_status": status,
            "retval": retval,
            "duration": duration,
            "counters": counters,
        }
        if evidence:
            results[name]["evidence"] = evidence

    require(timeouts <= results.keys(),
            f"{lane}: timeout annotation without a result: {sorted(timeouts - results.keys())}")
    for key in COUNTERS:
        require(type(stats.get(key)) is int
                and stats[key] == sum(row["counters"][key] for row in results.values()),
                f"{lane}: stats.{key} disagrees with result counters")
    return results


def summarize(rows):
    counts = Counter(row["outcome"] for row in rows)
    return {
        "complete": not any(counts[outcome] for outcome in INCOMPLETE),
        "outcomes": {outcome: counts[outcome] for outcome in OUTCOMES},
    }


def compare(manifest, linux, target, *, linux_timeouts=(), target_timeouts=()):
    inventory = read_manifest(manifest)
    baseline = read_kirk(linux, inventory, linux_timeouts, "linux")
    examined = read_kirk(target, inventory, target_timeouts, "target")
    cases = []
    exclusions = []
    eligible = []
    for name, (command, arguments) in inventory.items():
        left = baseline.get(name, {"outcome": "MISSING"})
        right = examined.get(name, {"outcome": "MISSING"})
        cases.append({
            "name": name, "command": command, "arguments": arguments,
            "linux": left, "target": right,
        })
        outcome = left["outcome"]
        if outcome == "PASS":
            eligible.append(right)
        elif outcome not in INCOMPLETE:
            exclusions.append({"name": name, "outcome": outcome})

    linux_summary = summarize(case["linux"] for case in cases)
    pair_summary = summarize(eligible)
    return {
        "ltp_release": LTP_RELEASE,
        "kirk_version": KIRK_VERSION,
        "suite": manifest["suite"],
        "planned": len(inventory),
        "linux": linux_summary,
        "target": summarize(case["target"] for case in cases),
        "linux_exclusions": exclusions,
        "comparison": {
            "eligible": len(eligible),
            "complete": pair_summary["complete"],
            "target_outcomes": pair_summary["outcomes"],
        } if linux_summary["complete"] else None,
        "cases": cases,
    }


def exit_status(report):
    comparison = report["comparison"]
    if (not comparison or not comparison["eligible"] or not report["target"]["complete"]):
        return 2
    return 0 if comparison["target_outcomes"]["PASS"] == comparison["eligible"] else 1


def no_duplicate_fields(pairs):
    obj = {}
    for key, value in pairs:
        require(key not in obj, f"duplicate JSON field {key!r}")
        obj[key] = value
    return obj


def load_json(path):
    try:
        with path.open(encoding="utf-8") as stream:
            return json.load(stream, object_pairs_hook=no_duplicate_fields)
    except (OSError, ValueError) as error:
        raise ValueError(f"{path}: {error}") from error


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("linux", type=Path, help="untouched Linux Kirk JSON export")
    parser.add_argument("target", type=Path, help="untouched TheKernel Kirk JSON export")
    parser.add_argument("--syscalls-inventory", type=Path,
                        help="untouched runtest/syscalls from the guest's verified LTP 20260529 release")
    parser.add_argument("--linux-timeout", action="append", default=[], metavar="NAME",
                        help="corroborated Kirk scheduler timeout; repeat for each Linux case")
    parser.add_argument("--target-timeout", action="append", default=[], metavar="NAME",
                        help="corroborated Kirk scheduler timeout; repeat for each target case")
    args = parser.parse_args()
    try:
        require(not args.linux.samefile(args.target), "Linux and target must be separate exports")
        manifest = load_json(args.manifest)
        if args.syscalls_inventory is not None:
            require(manifest.get("suite") == "syscalls", "expected suite syscalls")
            check_syscalls_inventory(read_manifest(manifest), args.syscalls_inventory.read_text(encoding="utf-8"))
        report = compare(
            manifest, load_json(args.linux), load_json(args.target),
            linux_timeouts=args.linux_timeout, target_timeouts=args.target_timeout,
        )
    except (OSError, ValueError) as error:
        parser.error(str(error))
    report["inventory_scope"] = "release syscalls inventory" if args.syscalls_inventory else "provided manifest only"
    report["inputs"] = {key: str(getattr(args, key)) for key in ("manifest", "linux", "target")}
    print(json.dumps(report, indent=2))
    return exit_status(report)


if __name__ == "__main__":
    raise SystemExit(main())
