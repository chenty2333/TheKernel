"""Custodian-side launch gates. No subject input selects a program, account or home."""
import json
import os
from pathlib import Path

from independent.recordio import read_values
from official_join import ACCEPTED, freeze, frozen_allocation, guard_ltp, physical, raw, read_json
from score import require
from stage_lane import CACHE, validated_common, validate_staged
from study_settings import MODEL_SETTINGS, protected_file


NATIVE = Path.home() / ".nvm/versions/node/v26.12.1/lib/node_modules/@openai/codex/node_modules/@openai/codex-linux-x64/vendor/x86_64-unknown-linux-musl/bin/codex"
CATALOG = CACHE / "round4/ir/catalog-0.170.0.json"


def broker_controls(d):
    def lines(name):
        require(raw(d / f"{name}.exit") == b"0\n" and raw(d / f"{name}.accepted") == ACCEPTED,
                "inference control did not finish under timing guard")
        return raw(d / f"{name}.stdout").decode("utf8").splitlines()
    require("direct_egress_blocked=true forbidden_connect_blocked=true auth_not_mounted=true" in
            lines("final-transport"), "unverified inference network boundary")
    for name, calls in (("final-neutral", 0), ("final-neutral-worker", 1)):
        logs = lines(name)
        require(logs.count("account_type=chatgpt") == 1, "unverified signed-in account route")
        data = [json.loads(line) for line in logs if line.startswith("{")]
        require(sum(all(row.get(k) == v for k, v in MODEL_SETTINGS.items())
                    and row.get("ephemeral") is True
                    and row.get("neutral_worker_advertised") is bool(calls) for row in data) == 1,
                "neutral control did not use study settings")
        require(sum(row.get("status") == "completed" and row.get("nonce_matched") is True
                    and row.get("mock_worker_calls") == calls and row.get("command_dispatches") == 0
                    and type(row.get("usage", {}).get("totalTokens")) is int
                    and row["usage"]["totalTokens"] > 0 for row in data) == 1,
                "neutral inference/dedicated action not admitted")
        require(sum(row.get("denied") == row.get("upstream_errors") == 0
                    and row.get("upstream_attempts", 0) > 0 for row in data) == 1,
                "inference control left the authorized route")


def judge_controls(root):
    continuation = root.parent / "continuation"
    d = continuation / "independent"
    bank = protected_file(d / "bank.json")
    linux = read_values(d / "linux", bank, linux=True)
    require(len(linux) == 128 and read_values(d / "linux-replay", bank, linux=True) == linux,
            "unstable independent Linux oracle")
    _, inventory = freeze(root)
    for slot, delta in (("c5e0d197-a", False), ("b973c642-j", True)):
        run = continuation / "evaluator" / slot / "attempts/001/evaluation"
        require(read_json(run / "attempt.json").get("status") == "evaluated"
                and raw(run / "exit") == b"0\n", "incomplete evaluator control")
        ltp = read_json(run / "ltp/cases.json")
        guard_ltp(run / "ltp", ltp, read_json(run / "build-inputs.json"), inventory["ltp"],
                  root / "_evaluators/ltp_score.py")
        require(len(ltp) == 11 and ("differ" in ltp.values() if delta else set(ltp.values()) == {"agree"}),
                "LTP controls did not exercise both product baselines")
        v = read_values(run / "independent", bank, subject=(slot, "001"))
        require(v.keys() == linux.keys() and all((v[k] != linux[k]) == delta for k in linux),
                "independent controls not separated")
    # These projections cannot substitute for the official raw reconstruction.
    from app_judge import preflight_study_controls
    preflight_study_controls(continuation / "app-judge", root / "_reference-apps")


def configure(root, args):
    roster = frozen_allocation(root)
    number = f"{args.attempt:03d}"
    lane = validate_staged(args.run_id, number, validated_common())
    # Both are custodian-only, fresh and physically disjoint for every slot/try.
    parent = CACHE / "i" / f"{list(roster).index(args.run_id):02d}-{number}"
    if parent.resolve() != parent or parent.exists():
        raise ValueError("neutral process state is not fresh for this exact attempt")
    continuation = root.parent / "continuation"
    judge_controls(root)
    broker_controls(continuation / "inference")
    physical(NATIVE)
    protected_file(CATALOG)
    args.codex, args.catalog = NATIVE, CATALOG
    args.worker = lane / "control/worker"
    from stage_lane import launcher_bytes
    if raw(args.worker) != launcher_bytes(lane / "control/worker.json") or not os.access(args.worker, os.X_OK):
        raise ValueError("assigned worker does not match the isolated adapter")
    # Create neutral directories only inside the exclusive attempt reservation.
    args.host_cwd = parent / "neutral"
    args.codex_home = parent / "state"
