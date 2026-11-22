"""Revalidate the evaluator's fixed applications from raw output and route evidence."""

import base64
import json
import re


COLLECTOR = "ptrace-x86_64-v2"
ACCEPTED = b"completed without a detected overlap\n"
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
    if len(lines) < 2 or not re.fullmatch(rb"APPROUTE 2 ([1-9][0-9]*)", lines[0]):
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


def report_from_console(console, anchor, python_version, guest_valid):
    raw, identified, complete = capture_frames(console, anchor, python_version)
    report = {"collector": COLLECTOR, "guest_valid": guest_valid, "python_identified": identified,
              "guest_protocol_complete": complete, "workloads": {}}
    for name, (expected, handlers) in anchor.items():
        if guest_valid and identified and complete:
            status, why, routes = verdict(raw[name], expected, handlers)
        else:
            status, why, routes = "unresolved", "guest or protocol not valid", {}
        report["workloads"][name] = {"status": status, "why": why, "target_routes": routes}
    return raw, report


def project_cases(report):
    return {name: row["status"] for name, row in report["workloads"].items()}


def revalidate(directory, anchor):
    """Recompute the verdict from accepted log frames and exact physical case files."""
    expected, python_version = load_anchor(anchor)
    console_path = directory / "console.log"
    if console_path.resolve(strict=True) != console_path:
        raise ValueError("Non-physical app console")
    console = console_path.read_bytes()
    if b"THEKERNEL_PLATFORM_SERVICES_READY" not in console:
        raise ValueError("Absent TheKernel platform readiness")
    records, report = report_from_console(console, expected, python_version, True)
    if (not report["guest_protocol_complete"] or not report["python_identified"]
            or report != loud_json(directory / "observations.json")):
        raise ValueError("App report does not match this collector and console")
    for name, fields in records.items():
        if fields.keys() != FRAME_FILES.keys():
            raise ValueError(f"Missing raw individual app record: {name}")
        for field, value in fields.items():
            path = directory / name / FRAME_FILES[field]
            if path.resolve(strict=True) != path or path.read_bytes() != value:
                raise ValueError(f"Individual app raw file differs from the actual console: {name}/{field}")
    cases = project_cases(report)
    if loud_json(directory / "cases.json") != cases:
        raise ValueError("App verdicts do not match the collector")
    return cases
