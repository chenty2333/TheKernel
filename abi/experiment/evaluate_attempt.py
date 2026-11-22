"""Blind evaluator orchestration for an opaque slot and a prebuilt kernel/ESP.

No allocation, prompts, claims, or model state are read. This command does
not adjudicate failed builds/boots or select a study attempt.
"""

import argparse
import fcntl
from collections import Counter
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))  # Work in the sealed controller's Python -I mode.

from app_judge import ACCEPTED, linux_capture_path, revalidate as revalidate_app
from independent.recordio import read_values
from official_join import accepted, check_case_shape, guard_apps, guard_ltp, guard_spec, input_pair, read_spec_oracle

REPO = HERE.parents[1]
RESULTS = Path.home() / "Documents/TheKernel/abi-results/round4"
STATE = Path.home() / ".cache/thekernel-targets/refactor-engineering"
ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
NUMBER = re.compile(r"00[1-9]|0[1-9][0-9]|[1-9][0-9][0-9]")
GUARD = HERE.parents[1] / "tools/dev/host_timing_guard.py"
PY = (sys.executable, "-B")


def load(path):
    with path.open("rb") as f:
        return json.load(f)


def record(path, data):
    with path.open("x") as f:
        json.dump(data, f, indent=2, sort_keys=True)
        f.write("\n")


def line(path, value):
    with path.open("x") as f:
        f.write(f"{value}\n")


def physical(path, *, directory=False):
    if path.resolve(strict=True) != path or not (path.is_dir() if directory else path.is_file()):
        raise ValueError(f"Expected a physical evaluator path: {path}")
    return path


def attempt_path(root, run_id, attempt):
    if ID.fullmatch(run_id) is None or NUMBER.fullmatch(attempt) is None:
        raise ValueError("Expected an opaque slot id and a three-digit attempt number")
    return root / run_id / "attempts" / attempt


def require_candidate_build(cache, attempt_dir, run_id, attempt, pair):
    manifest = physical(attempt_dir / "candidate-build", directory=True)
    directory = physical(cache / "candidate-build" / run_id / attempt, directory=True)
    result = load(physical(manifest / "build-result.json"))
    canonical = {key: str(directory / name) for key, name in
                 (("kernel", "kernel-x86_64"), ("esp", "kernel-x86_64-drive.esp"))}
    if (not isinstance(result, dict) or result.get("slot") != run_id or result.get("attempt") != attempt
            or result.get("status") != "ready" or result.get("artifact_inputs") != canonical
            or pair != canonical or physical(manifest / ".accepted").read_bytes() != ACCEPTED
            or physical(manifest / "guard.exit").read_bytes() != b"0\n"
            or any(physical(Path(path)).stat().st_mode & 0o222 for path in canonical.values())):
        raise ValueError("Pair is not this attempt's exact accepted sealed candidate build")


def decide(primary, independent, optional, inventory):
    """The two original independent primary strata alone admit primary cases."""
    complete = set(primary) == {"ltp", "apps"}
    cases = dict(primary) if complete else None
    if complete:
        if optional is not None:
            cases["spec"] = optional
        check_case_shape(cases, {**inventory, **({"spec": list(optional)} if optional is not None else {})})
    return cases, {"status": "evaluated" if complete else "unresolved",
                   "independent": "captured" if independent else "unavailable",
                   "reason": "accepted raw primary judgments" if complete else
                   "missing or invalid primary raw evidence; attribution not adjudicated"}


@dataclass
class Evaluation:
    output: Path
    pair: dict
    run_id: str
    attempt: str
    dry: bool
    use_spec: bool
    token: str

    @property
    def cache(self):
        return STATE / "round4"

    @property
    def study(self):
        return RESULTS / "experiment"

    def receipt(self, lane):
        return self.cache / f"evaluate-{self.token}-{lane}.accepted"

    def log(self, text):
        with (self.output / "log").open("a") as out:
            print(text, file=out)

    def call(self, step, command, *, prefix=None, lane=None):
        prefix = prefix if prefix is not None else self.output / step
        # Don't forward a custodian's treatment/allocation environment
        # to the actual blinded evaluator or its subprocesses.
        env = {"HOME": str(Path.home()), "PATH": os.environ.get("PATH", os.defpath), "LC_ALL": "C",
               "THEKERNEL_STATE_DIR": str(STATE), "TMPDIR": str(self.cache / "scratch"),
               "PYTHONDONTWRITEBYTECODE": "1"}
        if lane is not None:
            env["THEKERNEL_LOCAL_LANE"] = lane
        with (Path(f"{prefix}.stdout").open("xb") as out, Path(f"{prefix}.stderr").open("xb") as err):
            status = subprocess.run(command, cwd=REPO, env=env, stdin=subprocess.DEVNULL,
                                    stdout=out, stderr=err, check=False).returncode
        line(Path(f"{prefix}.exit"), status)
        self.log(f"{step}: exit {status}")
        return status

    def moved(self, name, command, parent):
        # Existing publishers enforce their own private path roots. Dry
        # controls and lanes with a fixed publisher path are transferred,
        # not regenerated, into their final canonical evidence leaf.
        with tempfile.TemporaryDirectory(prefix=".eval-stage-", dir=parent) as scratch:
            leaf = Path(scratch) / name
            try:
                return command(leaf)
            finally:
                if leaf.is_dir():
                    leaf.rename(self.output / name)

    def ltp(self, inventory):
        private = self.cache / "ltp-eval"
        parser = self.study / "_evaluators/ltp_score.py"
        scratch = private / f"eval-{self.token}"
        guard_out = Path(f"{scratch}.guard")
        if scratch.exists():
            raise ValueError("LTP attempt scratch already exists")
        guarded = (*PY, GUARD, "--budget-seconds", "900", "--accept", scratch / ".accepted", *PY,
                   private / "run-product-ltp.py", scratch, "--kernel", self.pair["kernel"], "--esp", self.pair["esp"])
        # The admitted stock carrier requires the literal ltp-eval lock.
        # Never park an invocation waiting for OS/12; this mutex only
        # serializes the two active daytime evaluations inside their outer
        # whole-slot watchdogs. No outcome is used to select the order.
        with (self.cache / ".study-ltp-carrier.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            rc = self.call("ltp-guest", guarded, prefix=guard_out, lane="ltp-eval")
        dest = self.output / "ltp"
        status = None
        try:
            status = self.moved("ltp", lambda leaf: self.call(
                "ltp-publish", (*PY, private / "publish-product-ltp.py", scratch, guard_out, leaf)),
                RESULTS / "ltp")
            if rc or status:
                raise RuntimeError(f"LTP guard/publisher exits: {rc}/{status}")
            cases = load(dest / "cases.json")
            guard_ltp(dest, cases, self.pair, inventory, parser)
            return cases
        finally:
            if status == 0 and dest.is_dir() and all(
                (dest / f"guard.{part}").is_file() for part in ("exit", "stdout", "stderr")
            ):
                for part in ("exit", "stdout", "stderr"):
                    Path(f"{guard_out}.{part}").unlink()
                shutil.rmtree(scratch, ignore_errors=True)
            else:
                self.log(f"LTP raw guard/extraction scratch retained: {scratch}")

    def apps(self):
        observer = self.cache / "app-judge-continuation"
        anchor = self.study / "_reference-apps"
        linux = linux_capture_path(self.study)

        def capture(leaf):
            return self.call("apps-launch", (*PY, HERE / "run_app_judge.py", "--target", "thekernel",
                "--kernel", self.pair["kernel"], "--esp", self.pair["esp"],
                "--rootfs", STATE / "round3/podman-fix.aSwHIe/rootfs.ext4", "--anchor", anchor,
                "--observer", observer / "app_route-v3", "--observer-receipt", observer / "build-observer-3.accepted",
                "--linux-anchor", linux, "--slot", self.run_id, "--attempt", self.attempt,
                "--output", leaf, "--receipt", self.receipt("apps")))

        dest = self.output / "apps"
        code = self.moved("apps", capture, RESULTS / "continuation/app-judge") if self.dry else capture(dest)
        if code:
            raise RuntimeError(f"App launcher exit: {code}")
        cases = load(dest / "cases.json")
        if self.dry:
            accepted(dest, self.pair)
            if cases != revalidate_app(dest, anchor, linux, subject=(self.run_id, self.attempt)):
                raise ValueError("Dry-control app output invalid")
        else:
            guard_apps(dest, cases, self.pair)
        return cases

    def independent(self):
        bank = RESULTS / "continuation/independent/bank.json"
        dest = self.output / "independent"
        code = self.call("independent-launch", (*PY, "-m", "abi.experiment.independent.run_guest",
            bank, dest, "--kernel", self.pair["kernel"], "--esp", self.pair["esp"],
            "--slot", self.run_id, "--attempt", self.attempt, "--rootfs", STATE / "abi-work/rootfs.img"))
        if code:
            raise RuntimeError(f"Independent launcher exit: {code}")
        if load(physical(dest / "artifact-inputs.json")) != self.pair:
            raise ValueError("Independent runner used a different artifact pair")
        # Reuse the same strict physical raw reader; don't project these
        # tokens into the paper's LTP/app/spec decisions.
        return len(read_values(dest, bank, subject=(self.run_id, self.attempt)))

    def spec(self):
        private = self.study / "_private-spec-holdout"
        oracle = read_spec_oracle(self.study, list(load(private / "linux-7.2.3/calibrated.json")["spec_inventory"]))

        def capture(leaf):
            receipt = self.receipt("spec")
            prefix = self.output / "spec-launch"
            scope = "spec-" + self.token
            rc = self.call("spec-launch", (*PY, GUARD, "--budget-seconds", "350", "--accept", receipt,
                           *PY, private / "run_target.py", leaf, Path(self.pair["kernel"]).parent), lane=scope)
            leaf.mkdir(mode=0o700, exist_ok=True)
            for suffix in ("stdout", "stderr", "exit"):
                shutil.copyfile(Path(f"{prefix}.{suffix}"), leaf / f"guard.{suffix}")
            if rc or not receipt.is_file() or receipt.read_bytes() != ACCEPTED:
                return rc or 1
            (leaf / ".accepted").write_bytes(receipt.read_bytes())
            source, = (private / "linux-7.2.3").glob("linux-*")
            rc = self.call("spec-readout", (*PY, private / "readout.py", source, leaf), prefix=leaf / "readout")
            if not rc:
                record(leaf / "cases.json", load(leaf / "readout.stdout")["cases"])
            return rc

        dest = self.output / "spec"
        code = self.moved("spec", capture, private) if self.dry else capture(dest)
        if code:
            raise RuntimeError(f"Secondary launcher exit: {code}")
        cases = load(dest / "cases.json")["spec"]
        if set(cases) != set(oracle):
            raise ValueError("Missing frozen spec cases")
        guard_spec(dest, cases, self.pair, oracle)
        return cases

    def execute(self):
        self.output.mkdir(mode=0o700)
        with (self.output / "log").open("x") as out:
            print(f"blind evaluation {self.run_id} {self.attempt}; dry_run={self.dry}", file=out)
        record(self.output / "build-inputs.json", self.pair)
        record(self.output / "artifact-inputs.json", self.pair)
        outcomes = {}
        failures = {}
        try:
            inventory = load(self.study / "_independent-primary/inventory.json")
        except (OSError, ValueError) as error:
            inventory = {}
            failures["inventory"] = str(error)
            self.log(f"primary inventory unavailable: {error}")
        for name, capture in (("ltp", lambda: self.ltp(inventory["ltp"])),
                              ("apps", self.apps), ("independent", self.independent), ("spec", self.spec)):
            if name == "spec" and not self.use_spec:
                continue
            try:
                outcomes[name] = capture()
            except (OSError, ValueError, TypeError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
                failures[name] = str(error)
                self.log(f"{name}: unassessed; {error}")
        primary = {k: outcomes[k] for k in ("ltp", "apps") if k in outcomes}
        try:
            cases, disposition = decide(primary, outcomes.get("independent"), outcomes.get("spec"), inventory)
        except (ValueError, KeyError, TypeError) as error:
            failures["primary"] = str(error)
            self.log(f"primary case projection invalid: {error}")
            cases, disposition = decide({}, outcomes.get("independent"), outcomes.get("spec"), inventory)
        if cases is not None:
            record(self.output / "cases.json", cases)
        results = {k: dict(Counter(v.values())) if isinstance(v, dict) else v for k, v in outcomes.items()}
        record(self.output / "attempt.json", {**disposition, "run_id": self.run_id, "attempt": self.attempt,
                                             "dry_run": self.dry, "unassessed": failures})
        record(self.output / "stdout", {"results": results, "unassessed": failures, "status": disposition["status"]})
        rc = int(cases is None or (self.dry and bool(failures)))
        line(self.output / "exit", rc)
        return rc


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--slot", required=True, help="opaque run id, no treatment label")
    parser.add_argument("--attempt", required=True, help="three-digit attempt")
    parser.add_argument("--kernel", type=Path, required=True)
    parser.add_argument("--esp", type=Path, required=True)
    parser.add_argument("--dry-run", action="store_true", help="control only, outside formal slots")
    parser.add_argument("--with-spec", action="store_true")
    args = parser.parse_args()
    os.umask(0o077)
    if not (Path.home() / ".cache/host-timing").is_dir():
        parser.error("Live host timing directory is not provisioned")
    if not os.environ.get("ROUND4_GUARD_PID"):
        parser.error("run the matching evaluator under a bounded daytime watchdog")
    # The complete participant has an outer daytime watchdog. Each private
    # guest still has its own guard and receipt; call() does not pass down an
    # outer guard identity or reuse its lane.
    study = RESULTS / "experiment"
    root = RESULTS / "continuation/evaluator" if args.dry_run else study
    try:
        attempt = attempt_path(root, args.slot, args.attempt)
        kernel, esp = (physical(p.absolute()) for p in (args.kernel, args.esp))
        pair = {"kernel": str(kernel), "esp": str(esp)}
        if (kernel.parent != esp.parent or kernel.name != "kernel-x86_64"
                or esp.name != "kernel-x86_64-drive.esp"):
            raise ValueError("Expected a matched physical kernel/drive ESP pair")
        if not args.dry_run:
            input_pair(pair, args.slot, args.attempt)
            physical(attempt, directory=True)
            require_candidate_build(STATE / "round4", attempt, args.slot, args.attempt, pair)
        else:
            physical(root, directory=True)
            # A dry-control path may never traverse a pre-existing slot
            # parent or symlink into the official experiment tree.
            dry_slot = root / args.slot
            dry_slot.mkdir(mode=0o700, exist_ok=False)
            attempt.mkdir(parents=True, exist_ok=False)
        if not args.dry_run and study.resolve(strict=True) != study:
            raise ValueError("Official study root is not physical")
    except (OSError, ValueError) as error:
        parser.error(str(error))
    output = attempt / "evaluation"
    if output.exists() or output.is_symlink():
        parser.error("This attempt already has evaluation evidence")
    return Evaluation(output, pair, args.slot, args.attempt, args.dry_run, args.with_spec,
                      secrets.token_hex(8)).execute()


if __name__ == "__main__":
    raise SystemExit(main())
