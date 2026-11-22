"""Read a complete extended-v2 ledger that includes explicit setup failures."""
import argparse
from contextlib import redirect_stdout
import csv
from dataclasses import dataclass
import io
import json
import os
from pathlib import Path
import re
import sys
from types import SimpleNamespace

from run_lane import ACCEPTED, CONTROL_NAMES, REPO, SPEC, preflight, validate_file, verify_identity

sys.path[:0] = [str(SPEC), str(REPO)]
from calibrate import calibrate
from compare import (
    COMPLETE, LABEL, MAX_ERRNO, OBS, SETUP, Observation, attach_release_profile,
    read_capture, read_registry, report, unique_pairs,
)

PROFILE = "gvisor-release-20261116_0"
RELEASE = "gvisor-release-20261116.0"
PROFILE_FILE = SPEC / "profiles/gvisor-release-20261116.0.json"
UNAVAILABLE = re.compile(rf"FIXTURE_UNAVAILABLE ({LABEL})")
PREPARE_DIAGNOSTIC = re.compile(r"prepare v2: [ -~]+")
CAPTURE_DONE = b"ROUND4_GVISOR_FILE_DONE"


@dataclass(frozen=True)
class Prerequisite:
    setup: str
    controls: tuple[str, ...]


def parse_prerequisites(text, labels):
    rows = csv.DictReader(io.StringIO(text), delimiter="\t")
    if rows.fieldnames != ["label", "setup_cleanup", "controls"]:
        raise ValueError("wrong prospective prerequisite table fields")
    table = {}
    for row in rows:
        label, setup, controls = row["label"], row["setup_cleanup"], row["controls"]
        if (None in row or label in table or not setup
                or not re.fullmatch(r"[a-zA-Z0-9_]+(?:\+[a-zA-Z0-9_]+)*", setup)
                or not controls):
            raise ValueError("malformed or repeated prospective prerequisite")
        markers = tuple(controls.split(",")) if controls != "none" else ()
        if len(set(markers)) != len(markers) or not set(markers) <= set(CONTROL_NAMES):
            raise ValueError("unknown or repeated prerequisite control")
        table[label] = Prerequisite(setup, markers)
    if tuple(table) != tuple(labels):
        raise ValueError("prerequisite table is not the complete ordered frozen registry")
    return table


def ascii_lines(raw):
    if raw and not raw.endswith(b"\n"):
        raise ValueError("unterminated bare stream")
    try:
        return raw.decode("ascii").split("\n")[:-1]
    except UnicodeDecodeError as error:
        raise ValueError("non-ASCII bare stream") from error


def parse_target(stdout, stderr, status, prerequisites):
    lines = ascii_lines(stdout)
    if len(lines) != len(prerequisites) + 1 or lines[-1] != COMPLETE:
        raise ValueError("incomplete target ledger or missing final completion")
    observations = {}
    missing = []
    for label, line in zip(prerequisites, lines[:-1]):
        if m := OBS.fullmatch(line):
            rc, errno = int(m[2]), int(m[3])
            if (m[1] != label or rc > 2**63 - 1 or errno > MAX_ERRNO
                    or (rc == -1) != (errno != 0)):
                raise ValueError(f"{label}: malformed, misordered or inconsistent numeric observation")
            observations[label] = Observation(rc, errno)
        elif (m := SETUP.fullmatch(line)) and m[1] == label and prerequisites[label].setup != "none":
            missing.append(label)
        else:
            raise ValueError(f"{label}: invalid stdout entry or no prospective setup")
    if type(status) is not int or status != int(bool(missing)):
        raise ValueError("actual process exit disagrees with the setup ledger")

    unavailable = {}
    pending = []
    for line in ascii_lines(stderr):
        if item := UNAVAILABLE.fullmatch(line):
            if (len(unavailable) == len(missing) or item[1] != missing[len(unavailable)]
                    or item[1] in unavailable):
                raise ValueError("stderr unavailable labels differ from ordered stdout setup labels")
            unavailable[item[1]] = tuple(pending)
            pending.clear()
        elif PREPARE_DIAGNOSTIC.fullmatch(line):
            pending.append(line)
        else:
            raise ValueError("unexpected stderr or unattested terminal/setup failure")
    if pending or tuple(unavailable) != tuple(missing):
        raise ValueError("missing matching stdout setup and stderr unavailable markers")
    return observations, unavailable


def actual_exit(path):
    raw = path.read_bytes()
    if re.fullmatch(rb"(0|[1-9][0-9]{0,2})\n", raw) is None or int(raw) > 255:
        raise ValueError(f"invalid original exit: {path.name}")
    return int(raw)


def verify_controls(path):
    expected = ("".join(f"ERRNO_CONTROL {name} pass\n" for name in CONTROL_NAMES)
                + "ERRNO_CONTROLS_COMPLETE\n").encode()
    if ((path / "controls.exit").read_bytes() != b"0\n"
            or (path / "controls.stdout").read_bytes() != expected
            or (path / "controls.stderr").read_bytes()):
        raise ValueError(f"missing complete nominal controls: {path.name}")


def accepted(path):
    return path.read_bytes() == ACCEPTED


def reference_data(freeze):
    cases = read_registry(freeze / "registry.json")
    table = validate_file(freeze / "prerequisites.tsv", frozen=True).read_text(encoding="ascii")
    prereqs = parse_prerequisites(table, cases)
    lane = freeze.parent / "linux-root"
    if (not accepted(lane / ".accepted") or actual_exit(freeze.parent / "linux-root.guard.exit") != 0
            or actual_exit(lane / "calibrate.exit") != 0 or (lane / "calibrate.stderr").read_bytes()
            or (lane / "stderr").read_bytes()):
        raise ValueError("missing accepted original Linux-root calibration")
    verify_controls(lane)
    verify_identity({name: (lane / name).read_bytes() for name in ("identity", "controls.identity")}, 0)
    identity = json.loads((lane / "inputs.json").read_text(), object_pairs_hook=unique_pairs)
    if (not isinstance(identity, dict) or identity.get("freeze") != str(freeze)
            or identity.get("target") != "linux" or type(identity.get("uid")) is not int
            or identity["uid"] != 0):
        raise ValueError("Linux source calibration bound to another freeze or identity")
    expected = json.loads((lane / "calibrate.stdout").read_text(), object_pairs_hook=unique_pairs)
    linux = read_capture(lane / "stdout", actual_exit(lane / "exit"), cases)
    if (not isinstance(expected, dict) or expected.get("disagreements") != []
            or calibrate(cases, linux, {}) != expected):
        raise ValueError("Linux calibration does not match the same frozen registry and actual ledger")
    return cases, prereqs, linux


def target_data(capture, prereqs):
    from tools.qemu_runner.boot_artifacts import validate_linux_boot

    verify_controls(capture)
    console = capture / "console.log"
    trace = console.read_text(errors="replace")
    validate_linux_boot(trace, console)
    version = (capture / "runsc-version").read_bytes().splitlines()
    if ((capture / "capture-complete").read_bytes() != CAPTURE_DONE + b"\n"
            or (capture / "outer-linux-release").read_bytes() != b"7.2.3\n"
            or trace.splitlines().count(CAPTURE_DONE.decode()) != 1
            or not version or version[0] != b"runsc version release-20261116.0"):
        raise ValueError("missing original synced capture or unexpected target release")
    return parse_target((capture / "stdout").read_bytes(), (capture / "stderr").read_bytes(),
                        actual_exit(capture / "exit"), prereqs)


def in_revision(freeze, capture):
    if (not capture.is_absolute() or capture.resolve(strict=True) != capture
            or capture.parent != freeze.parent
            or not re.fullmatch(re.escape(RELEASE) + r"(?:-[0-9]{2,})?", capture.name)):
        raise ValueError("expected a physical release capture sibling of this freeze")


def provenance(freeze, capture, allow_original):
    if allow_original:
        if (capture.name != RELEASE or (capture / ".accepted").exists()
                or actual_exit(freeze.parent / "gvisor.guard.exit") != 1
                or (freeze.parent / "gvisor.guard.stderr").read_bytes() != b"incomplete raw readout, rc=2\n"
                or actual_exit(capture / "raw.exit") != 2):
            raise ValueError("not the unaccepted original diagnostic capture")
        return "original_clean_transport_whole_readout_rejected"
    if not accepted(capture / ".accepted") or actual_exit(capture / "guard.exit") != 0:
        raise ValueError("missing fresh capture-only guard acceptance")
    inputs = json.loads((capture / "inputs.json").read_text(), object_pairs_hook=unique_pairs)
    if inputs != {"freeze": str(freeze), "target": RELEASE, "mode": "capture-only"}:
        raise ValueError("capture-only input provenance does not match")
    return "guard_accepted_capture_only"


def numeric_report(output, name, cases, linux, observations, profile=None):
    selected = {label: cases[label] for label in observations}
    buffer = io.StringIO()
    with redirect_stdout(buffer):
        rc = report(selected, linux, observations, profile)
    text = buffer.getvalue()
    counts = {}
    for field in text.splitlines()[-1].split():
        key, value = field.split("=", 1)
        counts[key] = int(value)
    if counts.get("observations") != len(observations):
        raise ValueError("numeric comparison denominator changed")
    with (output / f"{name}.stdout").open("x") as file:
        file.write(text)
    (output / f"{name}.stderr").touch(exist_ok=False)
    with (output / f"{name}.exit").open("x") as file:
        file.write(f"{rc}\n")
    return counts


def readout(freeze, capture, output, *, allow_original=False):
    freeze = preflight(SimpleNamespace(freeze=freeze))
    in_revision(freeze, capture)
    basis = provenance(freeze, capture, allow_original)
    cases, prereqs, linux = reference_data(freeze)
    rows, missing = target_data(capture, prereqs)
    profiled = attach_release_profile(cases, PROFILE_FILE, PROFILE)
    if output.parent != freeze.parent or output.resolve() != output or output.exists():
        raise ValueError("use a fresh physical readout directory beside the frozen inputs")
    output.mkdir(mode=0o700)
    raw = numeric_report(output, "raw", cases, linux, rows)
    release = numeric_report(output, "profiled", profiled, linux, rows, PROFILE)
    with (output / "setup-unavailable.tsv").open("x", newline="") as file:
        writer = csv.writer(file, delimiter="\t", lineterminator="\n")
        writer.writerow(("label", "setup_cleanup", "controls", "diagnostic"))
        for label, diagnostics in missing.items():
            prerequisite = prereqs[label]
            writer.writerow((label, prerequisite.setup, ",".join(prerequisite.controls) or "none",
                             "; ".join(diagnostics)))
    summary = {"freeze": str(freeze), "capture": str(capture), "basis": basis, "profile": PROFILE,
               "total_inputs": len(cases), "numeric": len(rows), "setup_unavailable": len(missing),
               "raw": raw, "profiled": release}
    with (output / "summary.json").open("x") as file:
        json.dump(summary, file, indent=2)
        file.write("\n")
    print(json.dumps(summary), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--freeze", required=True, type=Path)
    parser.add_argument("--capture", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--original-diagnostic", action="store_true",
                        help="read original unaccepted clean export, without assigning acceptance")
    args = parser.parse_args()
    os.umask(0o077)
    try:
        readout(args.freeze, args.capture, args.output, allow_original=args.original_diagnostic)
    except (OSError, ValueError, RuntimeError) as error:
        print(f"partial readout: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
