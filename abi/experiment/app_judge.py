"""Revalidate the evaluator's fixed applications from raw output and route evidence."""

import base64
import json
from pathlib import Path
import re


COLLECTOR = "ptrace-x86_64-v3.1"
CONTROL_SUFFIX = "-3-final"
ACCEPTED = b"completed without a detected overlap\n"
SLOT = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
ATTEMPT = re.compile(r"00[1-9]|0[1-9][0-9]|[1-9][0-9][0-9]")
NONCE = re.compile(r"[0-9a-f]{32}")
RELEASE = re.compile(rb"^(?:\[\s*\d+\.\d+\]\s+)?Linux version (\S+)", re.M)
CONTROL_SUBJECTS = {"fixed": ("control-app-fixed", "001"), "stub": ("control-app-stub", "001")}


FRAME_FILES = {
    "native.stdout": "stdout", "native.stderr": "stderr", "native.exit": "exit",
    "native.setup": "native.setup", "route.stdout": "route.stdout", "route.stderr": "route.stderr",
    "route.exit": "route.exit", "route.setup": "route.setup", "route.trace": "route.trace",
}
CALLS = {
    22: "pipe", 33: "dup2", 36: "getitimer", 89: "readlink", 98: "getrusage", 127: "rt_sigpending",
    267: "readlinkat", 283: "timerfd_create", 284: "eventfd", 290: "eventfd2", 292: "dup3", 293: "pipe2",
}
REPEATED = {"rt_sigpending", "getrusage", "getitimer"}
ZERO = REPEATED | {"pipe", "pipe2"}
STAT = re.compile(rb"-?(?:0|[1-9][0-9]{0,2})")
ENTRY = re.compile(rb"CALL ([1-9][0-9]*) ([0-9]+) (-?[0-9]+) (-?[0-9]+) (-?[0-9]+) ([01])")

def linux_capture_path(study):
    return study.parent / "continuation/app-judge" / f"linux{CONTROL_SUFFIX}"


def binding_fields(binding, subject):
    if (not isinstance(binding, dict) or binding.keys() != {"slot", "attempt", "nonce"}
            or not all(isinstance(v, str) for v in binding.values())
            or (binding["slot"], binding["attempt"]) != subject
            or not SLOT.fullmatch(binding["slot"]) or not ATTEMPT.fullmatch(binding["attempt"])
            or not NONCE.fullmatch(binding["nonce"])):
        raise ValueError("Invalid app subject binding")
    return binding["slot"], binding["attempt"], binding["nonce"]


def loud_json(path):
    return json.loads(path.read_bytes())


def load_anchor(directory):
    """Use pinned, Linux-eligible app receipts, not kernel specs, as expectations."""
    linux = directory / "linux"
    old = loud_json(linux / "observations.json")
    inventory = loud_json(linux / "eligible-apps.json")
    declarations = loud_json(directory / "declarations.json")["workloads"]
    if (old["linux_release"] != "7.2.3" or old["guest_protocol_complete"] is not True
            or len(inventory) != 7 or inventory.keys() != declarations.keys()):
        raise ValueError("Invalid original Linux app anchor")
    anchor = {}
    for name, ordered in inventory.items():
        if not re.fullmatch(r"[a-z-]+", name):
            raise ValueError("Invalid anchored app name")
        row = linux / name
        stdout = (row / "stdout").read_bytes()
        checked = declarations[name]
        aliases = checked["handlers"]
        if (old["workloads"][name]["status"] != "eligible" or list(aliases) != ordered
                or not all(paths and all(p in CALLS.values() or p == "dup2:unequal" for p in paths)
                           for paths in aliases.values())
                or (row / "exit").read_bytes() != b"0\n" or (row / "stderr").read_bytes()
                or stdout != checked["stdout"].encode()):
            raise ValueError(f"Inconsistent anchored Linux evidence: {name}")
        anchor[name] = stdout, aliases
    return anchor, old["stock_python"].removeprefix("Python ")


def decode_route(trace, expected):
    """Decode only bounded records written by the separate parent observer."""
    if not trace.endswith(b"\n"):
        return False, []
    lines = trace.splitlines()
    if len(lines) < 2 or not re.fullmatch(rb"APPROUTE 3 ([1-9][0-9]*)", lines[0]):
        return False, []
    if lines[-1] != b"END " + expected.rstrip(b"\n"):
        return False, []
    leader = int(lines[0].split()[-1])
    started = False
    events = []
    for line in lines[1:-1]:
        if line == f"START {leader}".encode() and not started:
            started = True
            continue
        match = ENTRY.fullmatch(line)
        if not match:
            return False, []
        tid, nr, rc, a, b, path = map(int, match.groups())
        if nr not in CALLS:
            return False, []
        # A startup call or a descendant not using the target app route is
        # not interchangeable with the fixed workload leader.
        events.append((started, tid == leader, tid, CALLS[nr], rc, a, b, path))
    return True, events


def verdict(raw, expected, handlers):
    observations = {handler: [] for handler in handlers}
    ok = {handler: 0 for handler in handlers}
    if not (FRAME_FILES.keys() <= raw.keys() and raw["native.setup"] == raw["route.setup"] == b""
            and all(STAT.fullmatch(raw[f"{part}.exit"].rstrip(b"\n")) for part in ("native", "route"))):
        return "unresolved", "app/observer setup, raw capture or deadline", observations
    traced, events = decode_route(raw["route.trace"], raw["route.exit"])
    if not traced:
        return "unresolved", "observer not complete or mismatched replay disposition", observations
    for started, leader, tid, call, rc, a, b, path in events:
        if not started or (not leader and "pipe2" not in handlers):
            continue
        alias = call
        accepted = rc >= 0
        if call in ("dup2", "dup3"):
            if a == b or b not in (0, 1):
                continue
            alias = "dup2:unequal" if call == "dup2" else call
            accepted = rc == b
        if call in ("readlink", "readlinkat"):
            if path != 1:
                continue
            accepted = rc == len(expected.rstrip(b"\n"))
        elif call in ZERO:
            accepted = rc == 0
        for handler, aliases in handlers.items():
            if alias in aliases:
                observations[handler].append({"call": alias, "tid": tid, "result": rc,
                                              **({"fds": [a, b]} if call in ("dup2", "dup3") else {})})
                ok[handler] += accepted
    target_ok = all(count >= (2 if h in REPEATED else 1) for h, count in ok.items())
    native = tuple(raw["native." + field] for field in ("exit", "stdout", "stderr"))
    replay = tuple(raw["route." + field] for field in ("exit", "stdout", "stderr"))
    success = b"0\n", expected, b""
    if native == replay == success and target_ok:
        return "agree", "raw Linux match and confirmed non-fallback routes", observations
    if native == success or replay == success:
        return "unresolved", "successful display not corroborated with target routes", observations
    if not any(observations.values()):
        return "unresolved", "no intended handler reached", observations
    if native != replay:
        return "unresolved", "native failure not repeated under tracing", observations
    return "differ", "native app output differs from Linux after an intended call", observations


def capture_frames(console, names, python_version):
    frames = {name: {} for name in names}
    finished = set()
    identified = []
    complete = 0
    invalid = False
    for line in console.replace(b"\r", b"").splitlines():
        if line == b"APPJC_COMPLETE":
            complete += 1
        elif line.startswith(b"APPJC_PYTHON "):
            identified.append(line.removeprefix(b"APPJC_PYTHON "))
        elif line.startswith(b"APPJC_END "):
            name = line.removeprefix(b"APPJC_END ").decode("ascii", errors="replace")
            if complete or name not in frames or name in finished:
                invalid = True
            else:
                finished.add(name)
        elif line.startswith(b"APPJC "):
            parts = line.split(b" ", 3)
            if len(parts) != 4:
                invalid = True
                continue
            _, key, kind, payload = parts
            name, field = (p.decode("ascii", errors="replace") for p in (key, kind))
            if (complete or name not in frames or name in finished or field not in FRAME_FILES
                    or field in frames[name]):
                invalid = True
                continue
            try:
                if field.endswith(".exit"):
                    if not (STAT.fullmatch(payload) or payload == b"timeout"):
                        raise ValueError
                    data = payload + b"\n"
                elif payload.startswith(b"b64:"):
                    data = base64.b64decode(payload[4:], validate=True)
                    if len(data) > 32768:
                        raise ValueError
                else:
                    # 'missing'/'oversize' are truthful transport errors, not
                    # zero-byte raw files or a complete proof.
                    raise ValueError
                frames[name][field] = data
            except ValueError:
                invalid = True
    whole = (not invalid and complete == 1 and finished == frames.keys()
             and all(row.keys() == FRAME_FILES.keys() for row in frames.values()))
    return frames, identified == [python_version.encode()], whole


def binding_matches(console, binding):
    lines = console.replace(b"\r", b"").splitlines()
    markers = [(i, line) for i, line in enumerate(lines) if line.startswith(b"APPJC_SUBJECT_")]
    if binding is None:
        return not markers
    token = " ".join(binding_fields(binding, (binding["slot"], binding["attempt"]))).encode("ascii")
    events = [i for i, line in enumerate(lines)
              if line.startswith((b"APPJC ", b"APPJC_END ", b"APPJC_PYTHON ")) or line == b"APPJC_COMPLETE"]
    return (len(markers) == 2 and bool(events)
            and markers[0][0] < events[0] <= events[-1] < markers[1][0]
            and [line for _, line in markers] ==
                [b"APPJC_SUBJECT_" + phase + b" " + token for phase in (b"BEGIN", b"END")])


def report_from_console(console, anchor, python_version, guest_valid, binding=None):
    raw, identified, complete = capture_frames(console, anchor, python_version)
    complete = complete and binding_matches(console, binding)
    report = {"collector": COLLECTOR, "guest_valid": guest_valid, "python_identified": identified,
              "guest_protocol_complete": complete, "subject_binding": binding, "workloads": {}}
    for name, (expected, handlers) in anchor.items():
        if guest_valid and identified and complete:
            status, why, routes = verdict(raw[name], expected, handlers)
        else:
            status, why, routes = "unresolved", "guest or protocol not valid", {}
        report["workloads"][name] = {"status": status, "why": why, "target_routes": routes}
    return raw, report


def project_cases(report):
    return {name: row["status"] for name, row in report["workloads"].items()}


def raw_file(path):
    if path.resolve(strict=True) != path or not path.is_file():
        raise ValueError(f"Non-physical app evidence: {path}")
    return path.read_bytes()


def read_capture(directory, anchor, python_version, *, linux=False, subject=None):
    """Verify the guard, genuine boot, console protocol and individual raw files."""
    if raw_file(directory / ".accepted") != ACCEPTED or raw_file(directory / "guard.exit") != b"0\n":
        raise ValueError("Missing an accepted app timing guard")
    console = raw_file(directory / "console.log")
    if linux:
        if RELEASE.findall(console.replace(b"\r", b"")) != [b"7.2.3"]:
            raise ValueError("App calibration did not boot exactly one Linux 7.2.3 kernel")
    elif b"THEKERNEL_PLATFORM_SERVICES_READY" not in console:
        raise ValueError("Absent TheKernel platform readiness")
    binding_path = directory / "subject-binding.json"
    if subject is None:
        if binding_path.exists() or binding_path.is_symlink():
            raise ValueError("Unexpected binding on Linux app calibration")
        binding = None
    else:
        binding = json.loads(raw_file(binding_path))
        binding_fields(binding, subject)
    records, report = report_from_console(console, anchor, python_version, True, binding)
    if (not report["guest_protocol_complete"] or not report["python_identified"]
            or report != json.loads(raw_file(directory / "observations.json"))):
        raise ValueError("App report does not match this collector and console")
    for name, fields in records.items():
        if fields.keys() != FRAME_FILES.keys():
            raise ValueError(f"Missing raw individual app record: {name}")
        for field, value in fields.items():
            if raw_file(directory / name / FRAME_FILES[field]) != value:
                raise ValueError(f"Individual app raw file differs from the actual console: {name}/{field}")
    cases = project_cases(report)
    if json.loads(raw_file(directory / "cases.json")) != cases:
        raise ValueError("App verdicts do not match the collector")
    return cases


def load_calibrated(anchor, linux_capture):
    """Old declarations define the units; current Linux raw proves expected outcomes."""
    expected, python_version = load_anchor(anchor)
    cases = read_capture(linux_capture, expected, python_version, linux=True)
    if set(cases.values()) != {"agree"}:
        raise ValueError("Current app collector is not calibrated on every Linux unit")
    # The expected bytes now come from the revalidated current collector,
    # not merely the prior declarations captured in load_anchor.
    return {name: (raw_file(linux_capture / name / "stdout"), handlers)
            for name, (_, handlers) in expected.items()}, python_version


def revalidate(directory, anchor, linux_capture, *, subject):
    """Recompute bound candidate app verdicts using revalidated Linux receipts."""
    expected, python_version = load_calibrated(anchor, linux_capture)
    return read_capture(directory, expected, python_version, subject=subject)


def preflight_study_controls(directory, anchor):
    """Admission requires all three genuine, current-version app controls."""
    cache = Path.home() / ".cache/thekernel-targets/refactor-engineering"
    round4 = cache / "round4"
    fixed = round4 / "fixed-31259e91-shell-mem1g"
    stub = round4 / "experiment-stub-shell-mem1g"
    if any(raw_file(receipt) != ACCEPTED for receipt in (
            round4 / "app-judge-continuation/build-observer-3.accepted",
            round4 / "fixed-31259e91-shell-mem1g.accepted", stub / ".accepted")):
        raise ValueError("Current app controls require accepted observer and kernel assets")
    expected_pairs = {
        "linux": (cache / "linux-7.2.3-apps-oracle/build-7.2.3/arch/x86/boot/bzImage",
                  cache / "out/linux-7.2.3/apps.esp"),
        **{name: (products / "kernel-x86_64", products / "kernel-x86_64-drive.esp")
           for name, products in (("fixed", fixed), ("stub", stub))},
    }
    for label, (kernel, esp) in expected_pairs.items():
        pair = json.loads(raw_file(directory / f"{label}{CONTROL_SUFFIX}/artifact-inputs.json"))
        if pair != {"kernel": str(kernel.resolve(strict=True)), "esp": str(esp.resolve(strict=True))}:
            raise ValueError(f"Unexpected kernel/ESP in app control: {label}")
    expected, python_version = load_calibrated(anchor, directory / f"linux{CONTROL_SUFFIX}")
    controls = {"linux": len(expected)}
    for label, subject in CONTROL_SUBJECTS.items():
        scored = read_capture(directory / f"{label}{CONTROL_SUFFIX}", expected, python_version, subject=subject)
        required = "agree" if label == "fixed" else "differ"
        if set(scored.values()) != {required}:
            raise ValueError(f"Incomplete app control: {label}")
        controls[label] = len(scored)
    return controls
