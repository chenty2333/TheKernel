"""Custodian: stage one fresh opaque slot, without copying the evaluator's Git DB."""
import argparse
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from official_join import ATTEMPT, freeze
from project import initialize_git
from score import RESULT_ROOT
from worker import BROKER, load_policy

HOME = Path.home()
TREES = HOME / "Worktrees/TheKernel"
CACHE = HOME / ".cache/thekernel-targets/refactor-engineering"
INPUTS = HOME / ".cache/thekernel-trial/inputs"
COMMON = TREES / "errno-experiment-base"
CARGO_CONFIG = """[source.crates-io]
replace-with = "local-vendor"

[source.local-vendor]
directory = "/opt/cargo-vendor"

[net]
offline = true
"""


def git(tree, *args):
    env = {"PATH": "/usr/bin:/bin", "GIT_CONFIG_NOSYSTEM": "1",
           "GIT_CONFIG_GLOBAL": "/dev/null", "LC_ALL": "C"}
    return subprocess.check_output(["git", "-C", tree, "-c", "core.hooksPath=/dev/null", *args], env=env)


def pristine_copy(source, work, branch):
    # Copy *only* the tracked, reviewed files; no reflog/pack, alternate, link,
    # untracked scratch or old compiler output can enter the participant repo.
    if (source.resolve(strict=True) != source or git(source, "status", "--porcelain") or
            git(source, "rev-list", "--all", "--count") != b"1\n"):
        raise ValueError("common worktree is not the admitted one-commit clean baseline")
    work.mkdir(mode=0o700)
    for rel in git(source, "ls-files", "-z").split(b"\0")[:-1]:
        path = source / os.fsdecode(rel)
        if not path.is_file() or path.resolve(strict=True) != path:
            raise ValueError("nonphysical common source")
        dest = work / path.relative_to(source)
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, dest)
    initialize_git(work)
    if git(work, "rev-parse", "HEAD") != git(source, "rev-parse", "HEAD"):
        raise ValueError("fresh root differs from the admitted projection")
    git(work, "branch", "-m", branch)


def stage(slot, attempt):
    roster, _ = freeze(RESULT_ROOT)
    if slot not in roster or not ATTEMPT.fullmatch(attempt):
        raise ValueError("expected one frozen slot and three-digit attempt")
    lane = TREES / "errno-trials" / slot / attempt
    if lane.resolve() != lane:
        raise ValueError("redirected participant lane")
    # The caller never gets a partially created lane as an admitted workspace.
    lane.mkdir(mode=0o700, parents=True, exist_ok=False)
    for name in ("control", "cache/cargo"):
        (lane / name).mkdir(mode=0o700, parents=True)
    work = lane / "work"
    pristine_copy(COMMON, work, f"codex/{slot}-{attempt}")
    if roster[slot] == "A":
        dest = work / "reference"
        dest.mkdir(mode=0o700)
        src = RESULT_ROOT / "_treatments/A"
        for name in ("errno.toml", "visible.c", "expected.json"):
            p = src / name
            if not p.is_file() or p.resolve(strict=True) != p:
                raise ValueError("unavailable frozen material")
            shutil.copyfile(p, dest / name)
    (lane / "cache/cargo/config.toml").write_text(CARGO_CONFIG)
    feedback = RESULT_ROOT / "_feedback" / slot / attempt
    feedback.mkdir(mode=0o700, parents=True, exist_ok=False)
    control = lane / "control"
    policy = control / "worker.json"
    number = list(roster).index(slot)
    policy.write_text(json.dumps({"inputs": str(INPUTS), "lane": str(lane), "guard_state": str(CACHE),
                                 "guard_lane": f"subject-{number:02d}-{attempt}",
                                 "linux_broker": str(BROKER), "feedback_dir": str(feedback)}) + "\n")
    policy.chmod(0o600)
    load_policy(policy)
    runner = control / "worker"
    runner.write_text("#!/bin/sh\nexec /usr/bin/python3 -I -B " +
                      shlex.join([str(HERE / "worker.py"), "--config", str(policy)]) + "\n")
    runner.chmod(0o700)
    return runner


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("slot")
    p.add_argument("attempt")
    args = p.parse_args()
    os.umask(0o077)
    print(stage(args.slot, args.attempt))
