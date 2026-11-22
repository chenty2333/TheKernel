"""Run exactly one frozen participant, implementation through evaluation, in one shift."""
import argparse
from datetime import datetime
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1] / "tools/dev")]
from host_timing_guard import JST, admission, shift_reason
from official_join import ACCEPTED, frozen_allocation
from score import RESULT_ROOT
from stage_lane import CACHE, TREES, validated_common
from study_settings import MODEL_SETTINGS

# 45m actor + fresh 20m build + 15m LTP + 6m apps + 4m independent +
# 6m optional holdout + transfer, teardown and grading headroom.
WHOLE = 2 * 60 * 60
GUARD = HERE.parents[1] / "tools/dev/host_timing_guard.py"
PY = (sys.executable, "-IB")


def save(path, value):
    with path.open("x") as out:
        json.dump(value, out, indent=2)
        out.write("\n")


def execute(cmd, directory, name, env=None, **kwargs):
    with (directory / f"{name}.stdout").open("xb") as so, (directory / f"{name}.stderr").open("xb") as se:
        rc = subprocess.run(cmd, env=env, stdout=so, stderr=se, **kwargs).returncode
    (directory / f"{name}.exit").write_text(f"{rc}\n")
    return rc


def inside(slot, ordinal, number, run):
    if os.environ.get("ROUND4_GUARD_PID") != str(os.getppid()):
        raise ValueError("whole participant run must be a direct child of its timing guard")
    old = validated_common().decode().strip()
    req = [*PY, str(HERE / "controller.py"), "--allow-launch", "--run-id", slot,
           "--attempt", str(int(number)), "--prompt", str(RESULT_ROOT / "_protocol/task.txt")]
    for key, value in MODEL_SETTINGS.items():
        req.extend(["--" + key, value])
    rc = execute(req, run, "implementation")
    attempt = RESULT_ROOT / slot / "attempts" / number
    summary = attempt / "implementation/summary.json"
    if not summary.is_file():
        return rc or 2
    actual = json.loads(summary.read_bytes())
    if not actual["participant_started"] or actual["status"] not in ("completed", "action_limit", "wall_limit"):
        return rc or 2
    config = TREES / "errno-trials" / slot / number / "control/worker.json"
    # The custodian never invokes Git in a subject's tree on the host.
    execute([*PY, str(HERE / "worker.py"), "--config", str(config)], run, "commits",
            input=(json.dumps({"action": "shell", "body": f"git --no-replace-objects merge-base --is-ancestor {old} HEAD && git --no-replace-objects rev-list --count {old}..HEAD"}) + "\n").encode())
    rc = execute([*PY, str(HERE / "build_candidate.py"), "--slot", slot, "--attempt", number], run, "build")
    build = attempt / "candidate-build"
    if not (build / "build-result.json").is_file():
        return rc or 2
    result = json.loads((build / "build-result.json").read_bytes())
    if (rc == 10 and result["status"] == "candidate_failure" and (build / ".accepted").read_bytes() == ACCEPTED
            and (build / "build.exit").read_text().strip() == "101"):
        ev = attempt / "evaluation"
        ev.mkdir(mode=0o700)
        save(ev / "attempt.json", {"status": "candidate_failure", "reason": result["reason"]})
        shutil.copyfile(build / "build.stdout", ev / "stdout")
        shutil.copyfile(build / "build.exit", ev / "exit")
        (ev / "log").write_text("See the original sealed build and source diagnostic: " + str(build) + "\n")
        return 0
    if rc or result["status"] != "ready":
        return rc or 2
    pair = result["artifact_inputs"]
    rc = execute([*PY, str(HERE / "evaluate_attempt.py"), "--slot", slot, "--attempt", number,
                  "--kernel", pair["kernel"], "--esp", pair["esp"], "--with-spec"], run, "evaluation")
    ev = attempt / "evaluation"
    if not (ev / "attempt.json").is_file():
        return rc or 2
    # A completed collection with an unresolved primary is not a measured
    # zero; leave all raw strata available to the independent scorers.
    status = json.loads((ev / "attempt.json").read_bytes())["status"]
    return 0 if status in ("evaluated", "unresolved") else rc or 2


def run_slot(ordinal, attempt_no):
    if shift_reason(WHOLE) or admission():
        return 75  # No process is parked, no work/attempt directory allocated.
    slot = list(frozen_allocation(RESULT_ROOT))[ordinal - 1]
    number = f"{attempt_no:03d}"
    dest = RESULT_ROOT.parent / "continuation/implementation" / slot / number
    dest.mkdir(mode=0o700, parents=True, exist_ok=True)
    if dest.resolve(strict=True) != dest:
        raise ValueError("redirected wrapper output")
    for index in range(1, 1000):
        run = dest / f"launch-{index:03d}"
        try:
            run.mkdir(mode=0o700)
            break
        except FileExistsError:
            continue
    else:
        raise ValueError("too many launcher invocations")
    logs = CACHE / "round4/implementation-receipts"
    logs.mkdir(mode=0o700, exist_ok=True)
    receipt = logs / f"{slot}-{number}-{index:03d}"
    started = datetime.now(JST)
    rc = execute([*PY, str(GUARD), "--budget-seconds", str(WHOLE), "--accept", str(receipt),
                  *PY, str(Path(__file__).resolve()), "--ordinal", str(ordinal), "--attempt", str(attempt_no),
                  "--inside", str(run)], run, "guard",
                 env={**os.environ, "THEKERNEL_STATE_DIR": str(CACHE),
                      "THEKERNEL_LOCAL_LANE": f"trial-outer-{ordinal:02d}"})
    finished = datetime.now(JST)
    if rc == 0 and receipt.is_file():
        if receipt.read_bytes() != ACCEPTED or not (10 <= started.hour and finished.hour < 22
                and started.date() == finished.date()):
            raise ValueError("participant did not complete in one admitted window")
        (run / ".accepted").write_bytes(ACCEPTED)
        attempt = RESULT_ROOT / slot / "attempts" / number
        save(attempt / "shift.json", {"run_id": slot, "attempt": number, "start": started.isoformat(),
                                      "end": finished.isoformat(), "raw": str(run)})
        selection = RESULT_ROOT / slot / "evaluation"
        selection.mkdir(mode=0o700)
        save(selection / "accepted-attempt.json", {"run_id": slot, "attempt": number})
    elif rc == 75:
        attempt = RESULT_ROOT / slot / "attempts" / number
        if attempt.is_dir():
            save(attempt / "shift-rejection.json", {"status": "infrastructure_invalid",
                 "reason": "whole run invalidated by time guard", "raw": str(run)})
    return rc


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--ordinal", type=int, choices=range(1, 11), required=True)
    p.add_argument("--attempt", type=int, choices=range(1, 1000), required=True)
    p.add_argument("--inside", type=Path, help=argparse.SUPPRESS)
    args = p.parse_args()
    os.umask(0o077)
    if args.inside is not None:
        slot = list(frozen_allocation(RESULT_ROOT))[args.ordinal - 1]
        return inside(slot, args.ordinal, f"{args.attempt:03d}", args.inside)
    return run_slot(args.ordinal, args.attempt)


if __name__ == "__main__":
    raise SystemExit(main())
