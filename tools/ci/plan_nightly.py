"""Run each nightly lane unless its last actual attempt on this SHA succeeded."""
from datetime import UTC, datetime
import json
import os
from pathlib import Path
import subprocess
import time

# Daily runs a subset of full. Its job must never satisfy the nightly gate.
JOB_LANES = {"Full verification": "full", "CPU and Linux ABI (KVM)": "hardware"}
KVM_STEP = "Run repository hardware verification"


def attempt_time(job: dict) -> datetime | None:
    try:
        stamp = datetime.fromisoformat(job.get("completed_at") or job.get("started_at") or "")
    except (TypeError, ValueError):
        return None
    return stamp.astimezone(UTC) if stamp.tzinfo is not None else None


def plan(repository: str, sha: str, current_id: int) -> dict[str, bool]:
    deadline = time.monotonic() + 120

    def history(endpoint: str, key: str) -> list[dict]:
        result = subprocess.run(
            ["gh", "api", "--paginate", "--slurp", f"repos/{repository}/actions/{endpoint}"],
            capture_output=True, text=True, check=True,
            timeout=min(20, max(0, deadline - time.monotonic())),
        )
        pages = json.loads(result.stdout)
        entries = [entry for page in pages for entry in page[key]]
        if not pages or any(page["total_count"] != len(entries) for page in pages):
            raise ValueError("incomplete Actions history")
        return entries

    latest: dict[str, tuple[datetime, bool]] = {}
    undated: set[str] = set()
    lanes = JOB_LANES.values()
    try:
        runs = history(f"workflows/ci.yml/runs?head_sha={sha}&per_page=100", "workflow_runs")
        # Filtered workflow searches are capped at 1,000. An omitted workflow
        # could have rerun later than any returned workflow.
        if len(runs) >= 1000:
            raise ValueError("Actions workflow search limit reached")
        previous = (run for run in runs if run["id"] != current_id
                    and run["head_sha"] == sha and run["event"] in ("schedule", "workflow_dispatch"))
        for run in previous:
            # A rerun can finish later than a newer-numbered workflow. Look
            # at job timestamps across all attempts; skips never replace them.
            jobs = history(f"runs/{run['id']}/jobs?filter=all&per_page=100", "jobs")
            for job in jobs:
                lane = JOB_LANES.get(job["name"])
                if lane is None or job["conclusion"] == "skipped":
                    continue
                if lane == "hardware" and job["conclusion"] == "success":
                    # A missing device skips the guest step, not the entire job.
                    steps = [s["conclusion"] for s in job["steps"] if s["name"] == KVM_STEP]
                    if steps == ["skipped"]:
                        continue
                    if steps != ["success"]:
                        undated.add(lane)
                        continue
                stamp = attempt_time(job)
                if stamp is None:
                    undated.add(lane)
                    continue
                retry = (job["status"], job["conclusion"]) != ("completed", "success")
                # Prefer retry on a tie: the published timestamps can share
                # the same second without establishing the order of outcomes.
                candidate = (stamp, retry)
                latest[lane] = max(latest.get(lane, candidate), candidate)
    except (OSError, subprocess.SubprocessError, ValueError, TypeError, KeyError):
        print("schedule: cannot read complete history; running verification rather than skipping it")
        return dict.fromkeys(lanes, True)
    return {lane: lane in undated or lane not in latest or latest[lane][1] for lane in lanes}


def main() -> None:
    run_lane = plan(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"],
                    int(os.environ["GITHUB_RUN_ID"]))
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
        for lane, needed in run_lane.items():
            print(f"schedule: {lane}: {'run' if needed else 'already passed on this commit'}")
            output.write(f"{lane}={'true' if needed else 'false'}\n")


if __name__ == "__main__":
    main()
