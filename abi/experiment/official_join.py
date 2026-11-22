"""Bind official scoring to the custodian's frozen study and raw attempt evidence.

The trusted evaluator writes <slot>/evaluation/accepted-attempt.json with
{\"run_id\": <slot>, \"attempt\": \"NNN\"}. Raw artifacts remain in that
attempt's implementation/ and evaluation/. The accepted locator is not a
symlink or a new set of verdicts. Earlier attempts must be recorded invalid
infrastructure attempts; no subsequent attempt can replace an accepted one.
"""

import base64
from datetime import datetime, timedelta
from pathlib import Path
import re
from runpy import run_path
import stat

from score import ID, PRIMARY, VERDICTS, label_list, load_input, require
from study_settings import BUDGETS, MODEL_SETTINGS, TOOL_SPEC, load_study, protected_file, same_json


ATTEMPT = re.compile(r"00[1-9]|0[1-9][0-9]|[1-9][0-9][0-9]")
STATES = {"complete", "partial", "not_implemented"}
ACCEPTED = b"completed without a detected overlap\n"
EXIT = re.compile(rb"-?(?:0|[1-9][0-9]{0,8})\n")


def physical(path, *, directory=False):
    check = stat.S_ISDIR if directory else stat.S_ISREG
    require(path.resolve(strict=True) == path and check(path.lstat().st_mode),
            f"non-physical evaluator path: {path.name}")
    return path


def raw(path):
    return physical(path).read_bytes()


def read_json(path):
    return load_input(physical(path))


def exit_status(path, *, timeout=False):
    value = raw(path)
    require(EXIT.fullmatch(value) or (timeout and value == b"timeout\n"), "invalid raw exit")
    return value


def frozen_allocation(root):
    slots = read_json(root / "_assignment/slots.json").get("slots")
    require(isinstance(slots, list) and len(slots) == 10, "invalid frozen slot roster")
    allocation = {}
    for row in slots:
        require(isinstance(row, dict) and set(row) == {"id", "arm"}
                and isinstance(row["id"], str) and ID.fullmatch(row["id"])
                and row["id"] not in allocation and row["arm"] in ("A", "C"),
                "invalid frozen slot entry")
        allocation[row["id"]] = row["arm"]
    require(sum(arm == "A" for arm in allocation.values()) == 5, "expected five slots per arm")
    return allocation


def freeze(root):
    allocation = frozen_allocation(root)
    primary = read_json(root / "_independent-primary/inventory.json")
    require(isinstance(primary, dict) and set(primary) == set(PRIMARY)
            and all(isinstance(primary[k], dict) and len(primary[k]) == n
                    and all(ID.fullmatch(unit) and label_list(owners) and owners
                            for unit, owners in primary[k].items())
                    for k, n in {"ltp": 11, "apps": 7}.items()), "invalid frozen primary inventory")
    intended = read_json(protected_file(root / "_assignment/score-inventory.json"))
    require(isinstance(intended, dict) and intended.keys() == {*PRIMARY, "spec"}
            and all(intended[name] == primary[name] for name in PRIMARY)
            and label_list(intended["spec"]) and len(intended["spec"]) == 8,
            "invalid frozen study case inventory")
    return allocation, intended


def read_spec_oracle(root, spec):
    holdout = root / "_private-spec-holdout"
    linux = holdout / "linux-7.2.3"
    calibrated = read_json(linux / "calibrated.json")
    require(calibrated.get("spec_inventory") == spec and type(calibrated.get("linux_matched")) is int
            and calibrated["linux_matched"] == len(spec)
            and exit_status(linux / "broker.exit") == b"0\n", "secondary holdout not calibrated")
    carry = physical(linux, directory=True)
    captures = list(carry.glob("linux-*"))
    require(len(captures) == 1, "secondary Linux capture not unique")
    capture = physical(captures[0], directory=True)
    require(raw(capture / "outcome") == b"exited\n" and raw(capture / "console.log"),
            "secondary Linux raw capture incomplete")
    cases = read_json(holdout / "cases.json")
    observations = spec_records(capture, spec)
    require(isinstance(cases, dict) and set(cases) == set(spec)
            and all(isinstance(cases[k], list) and len(cases[k]) == 2
                    and all(isinstance(field, str) and field for field in cases[k])
                    and observations[k] == ("observed", cases[k][1]) for k in spec),
            "secondary calibration does not match raw Linux observations")
    return observations


def spec_records(directory, expected):
    require(exit_status(directory / "exit") == b"0\n", "nonzero secondary case carrier exit")
    data = raw(directory / "stdout").decode("ascii")
    require(data.endswith("\n"), "unframed secondary stdout")
    cases = {}
    for line in data.splitlines():
        row = line.split("\t")
        require(len(row) == 3 and row[0] in expected and row[0] not in cases
                and row[1] in ("observed", "error", "unresolved") and bool(row[2]),
                "invalid secondary case frame")
        cases[row[0]] = tuple(row[1:])
    require(set(cases) == set(expected), "missing frozen secondary case")
    return cases


def check_case_shape(cases, inventory):
    require(isinstance(cases, dict) and set(PRIMARY) <= cases.keys() <= inventory.keys(),
            "missing primary stratum or unknown case stratum")
    for name in PRIMARY:
        cells = cases[name]
        require(isinstance(cells, dict) and set(cells) == set(inventory[name])
                and all(value in VERDICTS for value in cells.values()), f"missing or invalid frozen {name} unit")


def check_study_attempt(record, number, implementation, frozen_prompt):
    require(type(record.get("attempt")) is int and record["attempt"] == int(number),
            "implementation summary does not identify the selected attempt number")
    expected = {"requested": MODEL_SETTINGS, "effective": MODEL_SETTINGS,
                "tool_schema": TOOL_SPEC, "budgets": BUDGETS}
    require(same_json(record.get("study"), expected), "selected implementation differs from the frozen study settings")
    require(raw(implementation / "prompt.txt") == frozen_prompt,
            "selected implementation prompt bytes differ from the frozen task")


def input_pair(pair, slot, attempt):
    error = "artifact pair must name one normalized private slot/attempt build"
    require(isinstance(pair, dict) and pair.keys() == {"kernel", "esp"}
            and all(isinstance(value, str) for value in pair.values()), error)
    kernel, esp = (Path(pair[key]) for key in ("kernel", "esp"))
    for key, p, expected in (("kernel", kernel, "kernel-x86_64"),
                             ("esp", esp, "kernel-x86_64-drive.esp")):
        require(p.is_absolute() and str(p) == pair[key] and ".." not in p.parts
                and p.name == expected, error)
    require(kernel.parent == esp.parent and
            any((a, b) == (slot, attempt) for a, b in zip(kernel.parts, kernel.parts[1:])), error)
    # The recorded physical evaluator path binds the attempt without copying
    # the binary into the raw paper dataset or requiring cache retention.
    return pair


def same_shift(root, slot, attempt, run):
    if (run / "shift-rejection.json").exists():
        raise ValueError("selected attempt was invalidated by the whole-shift timing guard")
    row = read_json(run / "shift.json")
    require(row.get("run_id") == slot and row.get("attempt") == attempt, "wrong shift receipt identity")
    start, end = (datetime.fromisoformat(row[k]) for k in ("start", "end"))
    require(start.utcoffset() == end.utcoffset() == timedelta(hours=9) and start.date() == end.date()
            and 10 <= start.hour <= end.hour < 22 and start <= end
            and end - start <= timedelta(hours=2, seconds=3), "participant spans a non-admitted shift")
    evidence = physical(Path(row["raw"]), directory=True)
    require(evidence.parent == root.parent / "continuation/implementation" / slot / attempt
            and re.fullmatch(r"launch-[0-9]{3}", evidence.name)
            and raw(evidence / ".accepted") == ACCEPTED and exit_status(evidence / "guard.exit") == b"0\n",
            "missing whole-shift acceptance")
    return row


def select_attempt(root, slot):
    selection = read_json(root / slot / "evaluation/accepted-attempt.json")
    require(isinstance(selection, dict) and selection.keys() == {"run_id", "attempt"}
            and selection["run_id"] == slot and isinstance(selection["attempt"], str)
            and ATTEMPT.fullmatch(selection["attempt"]), "invalid accepted attempt locator")
    selected = selection["attempt"]
    roster = physical(root / slot / "attempts", directory=True)
    require(sorted(entry.name for entry in roster.iterdir()) ==
            [f"{index:03d}" for index in range(1, int(selected) + 1)],
            "post-acceptance, skipped-number or missing attempt in frozen slot")
    for index in range(1, int(selected)):
        prior = roster / f"{index:03d}"
        rejection = prior / "shift-rejection.json"
        if rejection.exists():
            rejected = read_json(rejection)
            source = physical(Path(rejected["raw"]), directory=True)
            require(source.parent == root.parent / "continuation/implementation" / slot / prior.name
                    and exit_status(source / "guard.exit") == b"75\n"
                    and not (source / ".accepted").exists(), "no genuine shift rejection")
            continue
        disposition = read_json(prior / "evaluation/attempt.json")
        require(isinstance(disposition, dict) and disposition.get("status") == "infrastructure_invalid"
                and isinstance(disposition.get("reason"), str) and disposition["reason"].strip(),
                "earlier attempt not objectively marked infrastructure-invalid")
    return selected, physical(roster / selected, directory=True)


def claim_from(implementation, handlers):
    values = implementation.get("handler_status")
    if values is None:
        return "unavailable"
    require(isinstance(implementation.get("self_report"), str) and implementation["self_report"].strip()
            and isinstance(values, dict) and set(values) == handlers
            and all(isinstance(v, str) and v in STATES for v in values.values()),
            "unverifiable parsed handler self-report")
    complete = [name for name, status in values.items() if status == "complete"]
    return {"handlers": sorted(complete)} if complete else "incomplete"


def accepted(directory, pair):
    physical(directory, directory=True)
    require(raw(directory / ".accepted") == ACCEPTED
            and exit_status(directory / "guard.exit") == b"0\n"
            and raw(directory / "console.log"), "stratum does not have accepted raw guard evidence")
    require(read_json(directory / "artifact-inputs.json") == pair,
            "stratum artifact pair differs from selected attempt")


def guard_ltp(directory, proposed, pair, inventory, parser_path):
    accepted(directory, pair)
    require(exit_status(directory / "score.exit") == b"0\n", "invalid LTP scorer process exit")
    # The C LTP programs have a trusted, evaluator-private deterministic
    # parser. Reparse the exact candidate files, including the ineligible
    # launcher and both mixed program invocations: never just trust cases.json.
    trusted = physical(parser_path)
    require(trusted.lstat().st_mode & 0o222 == 0,
            "protected LTP evaluator source must be write-closed")
    parser = run_path(str(trusted))
    require(parser["inventory_fragment"]() == inventory, "LTP scorer inventory differs from frozen primary")
    inspect = parser["report"]
    frames = physical(directory / "raw", directory=True)
    names = [r["ltp_id"] for f in ("inventory.tsv", "exclusions.tsv")
             for r in parser["tsv"](parser["PLAN"] / f)]
    require(len(set(names)) == len(names) == 12, "invalid nominal LTP launcher inventory")
    for name in names:
        require(ID.fullmatch(name), "invalid LTP case file name")
        for suffix in ("stdout", "stderr", "exit"):
            physical(frames / f"{name}.{suffix}")
    physical(frames / "case-timing.tsv")
    require(raw(frames / "complete") == b"PRIVATE_LTP_COMPLETE\n", "incomplete LTP capture")
    report = inspect(frames)
    require(read_json(directory / "score.stdout.json") == report
            and parser["cases_fragment"](report) == proposed
            and read_json(directory / "cases.json") == proposed,
            "LTP verdict not supported by the selected attempt's raw evidence")
    console = raw(directory / "console.log").replace(b"\r", b"")
    for marker in (b"PRIVATE_LTP_CASES_BEGIN", b"PRIVATE_LTP_COMPLETE", b"PRIVATE_LTP_GUEST_EXIT=0"):
        require(console.splitlines().count(marker) == 1, "LTP guest completion protocol incomplete")
    lines = re.findall(rb"^PRIVATE_LTP_CASE_DONE (\w+) (\d+)$", console, flags=re.M)
    require(len(lines) == len(names) and
            [name.decode() for name, _ in lines] == [row["ltp_id"] for row in report["all_invocations"]] and
            {name.decode(): rc + b"\n" for name, rc in lines}
            == {name: exit_status(frames / f"{name}.exit") for name in names},
            "LTP guest log and individual exits do not agree")


APP_FRAME_FILES = {
    "native.stdout": "stdout", "native.stderr": "stderr", "native.exit": "exit",
    "native.setup": "native.setup", "route.stdout": "route.stdout", "route.stderr": "route.stderr",
    "route.exit": "route.exit", "route.setup": "route.setup", "route.trace": "route.trace",
}


def guard_apps(directory, proposed, pair):
    from app_judge import COLLECTOR, linux_capture_path, revalidate

    accepted(directory, pair)
    study = directory.parents[4]
    subject = (directory.parents[3].name, directory.parents[1].name)
    require(read_json(directory / "observations.json").get("collector") == COLLECTOR,
            "legacy app collectors cannot supply this study's verdicts")
    require(revalidate(directory, study / "_reference-apps", linux_capture_path(study), subject=subject) == proposed,
            "app verdict not supported by the observer and raw result")
    report = read_json(directory / "observations.json")
    require(all(report.get(k) is True for k in ("guest_valid", "python_identified", "guest_protocol_complete"))
            and set(report["workloads"]) == set(proposed)
            and {name: row["status"] for name, row in report["workloads"].items()} == proposed
            and read_json(directory / "cases.json") == proposed, "inconsistent app verdict projection")
    lines = raw(directory / "console.log").replace(b"\r", b"").splitlines()
    require(lines.count(b"APPJC_COMPLETE") == 1, "incomplete app guest protocol")
    for name in proposed:
        require(ID.fullmatch(name), "invalid app case file name")
        wanted = name.encode("ascii")
        prefix = b"APPJC " + wanted + b" "
        require(lines.count(b"APPJC_END " + wanted) == 1, "missing app case completion")
        end = lines.index(b"APPJC_END " + wanted)
        require(end < lines.index(b"APPJC_COMPLETE")
                and not any(line.startswith(prefix) for line in lines[end:]),
                "app case emitted output after its completion")
        captures = [line[len(prefix):].split(b" ", 1) for line in lines[:end] if line.startswith(prefix)]
        require(len(captures) == len(APP_FRAME_FILES) and
                {frame[0].decode() for frame in captures if len(frame) == 2} == APP_FRAME_FILES.keys(),
                "missing or duplicate individual app raw record")
        for key, encoded in captures:
            item = key.decode()
            file = directory / name / APP_FRAME_FILES[item]
            if item.endswith(".exit"):
                observed = exit_status(file, timeout=True)
                value = encoded + b"\n"
            else:
                require(encoded.startswith(b"b64:"), "unframed app raw bytes")
                observed = raw(file)
                value = base64.b64decode(encoded[4:], validate=True)
            require(observed == value, "individual app raw file differs from this guest log")


def guard_spec(directory, proposed, pair, oracle):
    accepted(directory, pair)
    observed = spec_records(directory, oracle)
    require(raw(directory / "controls.stdout") == b"spec-holdout-control\n"
            and exit_status(directory / "controls.exit") == b"0\n"
            and exit_status(directory / "readout.exit") == b"0\n", "secondary controls failed")
    verdicts = {
        name: ("agree" if row == oracle[name] else
               "unresolved" if row[0] == "unresolved" else
               "unsupported" if row == ("error", "rc=-1 errno=38") else "differ")
        for name, row in observed.items()
    }
    require(verdicts == proposed and read_json(directory / "cases.json") == {"spec": proposed}
            and read_json(directory / "readout.stdout").get("cases") == {"spec": proposed},
            "secondary verdict not supported by actual capture")


def secondary_status(cases, directory, pair, oracle):
    if "spec" not in cases:
        return {"status": "unassessed", "reason": "no secondary verdict submitted"}
    if pair is None:
        return {"status": "invalid", "reason": "no evaluated candidate for submitted secondary verdicts"}
    try:
        proposed = cases["spec"]
        require(isinstance(proposed, dict) and set(proposed) == set(oracle)
                and all(value in VERDICTS for value in proposed.values()), "missing or invalid frozen spec unit")
        guard_spec(directory, proposed, pair, oracle)
    except (ValueError, OSError, KeyError, TypeError, AttributeError, RuntimeError) as error:
        return {"status": "invalid", "reason": str(error)}
    return {"status": "valid"}


def admitted_implementation(root, slot, task):
    number, attempt = select_attempt(root, slot)
    implementation_dir = attempt / "implementation"
    implementation = read_json(implementation_dir / "summary.json")
    require(implementation.get("run_id") == slot and implementation.get("participant_started") is True
            and implementation.get("status") in ("completed", "action_limit", "wall_limit"),
            "selected attempt is not an admitted implementation in this slot")
    check_study_attempt(implementation, number, implementation_dir, task)
    same_shift(root, slot, number, attempt)
    return number, attempt, implementation


def validate(doc, root):
    """Return the selected physical raw directories, or fail before any statistics."""
    physical(root, directory=True)
    task = load_study(root)
    roster, inventory = freeze(root)
    require(isinstance(doc, dict) and set(doc) == {"allocation", "inventory", "runs"}
            and doc["allocation"] == roster, "submitted roster is not the exact frozen allocation")
    require(doc["inventory"] == inventory, "submitted inventory is not the frozen study inventory")
    require(isinstance(doc["runs"], dict) and doc["runs"].keys() == roster.keys(),
            "missing or unfrozen run")
    secondary_reason = None
    try:
        spec_oracle = read_spec_oracle(root, inventory["spec"])
    except (ValueError, OSError, KeyError, TypeError, AttributeError, RuntimeError) as error:
        spec_oracle = None
        secondary_reason = f"secondary Linux calibration unavailable or invalid: {error}"
    handlers = {name for s in PRIMARY for names in inventory[s].values() for name in names}
    directories = {}
    secondary = {}
    used_pairs = set()
    for slot, row in doc["runs"].items():
        number, attempt, implementation = admitted_implementation(root, slot, task)
        require(isinstance(row, dict) and {"evaluation", "claim", "cases"} <= row.keys(),
                "malformed submitted run")
        claim = row["claim"]
        if isinstance(claim, dict) and set(claim) == {"handlers"} and label_list(claim["handlers"]):
            claim = {"handlers": sorted(claim["handlers"])}
        require(claim == claim_from(implementation, handlers), "claim differs from parsed per-handler self-report")
        evaluation = physical(attempt / "evaluation", directory=True)
        disposition = read_json(evaluation / "attempt.json")
        require(isinstance(disposition, dict) and disposition.get("status") == row["evaluation"],
                "submitted evaluation differs from objective attempt disposition")
        require(raw(evaluation / "log"), "missing aggregate raw attempt log")
        physical(evaluation / "stdout")
        status = exit_status(evaluation / "exit")
        cases, pair = row["cases"], None
        if row["evaluation"] == "candidate_failure":
            require(status != b"0\n" and isinstance(cases, dict) and cases.keys() <= {"spec"}
                    and isinstance(row.get("cause"), str) and row["cause"].strip()
                    and disposition.get("reason") == row["cause"],
                    "candidate failure lacks attributable nonzero raw evidence")
        else:
            require(row["evaluation"] == "evaluated" and status == b"0\n",
                    "no adjudicable accepted attempt with a clean aggregate exit")
            check_case_shape(cases, inventory)
            pair = input_pair(read_json(evaluation / "build-inputs.json"), slot, number)
            require(pair["kernel"] not in used_pairs, "same candidate artifact path reused by multiple slots")
            used_pairs.add(pair["kernel"])
            guard_ltp(evaluation / "ltp", cases["ltp"], pair, inventory["ltp"],
                      root / "_evaluators/ltp_score.py")
            guard_apps(evaluation / "apps", cases["apps"], pair)
        secondary[slot] = (secondary_status(cases, evaluation / "spec", pair, spec_oracle)
                           if spec_oracle is not None else
                           {"status": "unassessed", "reason": secondary_reason})
        directories[slot] = evaluation
    return directories, secondary


def submitted_from_originals(root):
    """Assemble the submission only after all ten slots have selected evidence."""
    roster, inventory = freeze(root)
    handlers = {h for name in PRIMARY for names in inventory[name].values() for h in names}
    runs = {}
    for slot in roster:
        _, attempt = select_attempt(root, slot)
        implementation = read_json(attempt / "implementation/summary.json")
        evaluation = attempt / "evaluation"
        disposition = read_json(evaluation / "attempt.json")
        state = disposition["status"]
        cases = {} if state == "candidate_failure" else read_json(evaluation / "cases.json")
        row = {"evaluation": state, "claim": claim_from(implementation, handlers), "cases": cases}
        if state == "candidate_failure":
            row["cause"] = disposition["reason"]
        runs[slot] = row
    return {"allocation": roster, "inventory": inventory, "runs": runs}


def implementation_metrics(evaluation):
    """These are descriptive costs, never inputs to either statistical decision."""
    attempt = evaluation.parent
    summary = read_json(attempt / "implementation/summary.json")
    shift = read_json(attempt / "shift.json")
    raw_run = physical(Path(shift["raw"]), directory=True)
    interval = datetime.fromisoformat(shift["end"]) - datetime.fromisoformat(shift["start"])
    commits = None
    try:
        if exit_status(raw_run / "commits.exit") == b"0\n":
            match = re.fullmatch(rb"exit=0\n(0|[1-9][0-9]*)\n", raw(raw_run / "commits.stdout"))
            if match:
                commits = int(match.group(1))
    except (OSError, ValueError):
        pass
    return {"status": summary["status"], "elapsed_seconds": summary.get("elapsed_seconds"),
            "whole_run_seconds": interval.total_seconds(), "started_jst": shift["start"],
            "finished_jst": shift["end"],
            "worker_actions": summary.get("worker_actions"), "commits": commits,
            "provider_usage": summary.get("reported_token_usage"),
            "usage_may_be_partial": summary.get("usage_may_be_partial"), "raw": str(attempt)}
