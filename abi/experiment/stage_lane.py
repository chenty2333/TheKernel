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
from project import initialize_git, reviewed_files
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
        shutil.copyfile(path, dest)  # No source timestamps, ACLs or extended attributes.
        dest.chmod(0o700 if path.stat().st_mode & 0o111 else 0o600)
    initialize_git(work)
    if git(work, "rev-parse", "HEAD") != git(source, "rev-parse", "HEAD"):
        raise ValueError("fresh root differs from the admitted projection")
    git(work, "branch", "-m", branch)


def validated_common():
    # The previously admitted no-model worker is independent of the staging
    # input. Compare its sanitized *root*, never copy its cache, work or history.
    dry = HOME / ".cache/thekernel-trial/lanes/worker-20261121T223328Z-2426165/work"
    root = git(dry, "rev-list", "--max-parents=0", "HEAD")
    if root != git(COMMON, "rev-parse", "HEAD"):
        raise ValueError("common source changed since the admitted sealed build")
    allowed = reviewed_files((CACHE / "round4/participant-base.files").read_text())
    tracked = [os.fsdecode(p) for p in git(COMMON, "ls-files", "-z").split(b"\0")[:-1]]
    if set(tracked) != {str(p) for p in allowed}:
        raise ValueError("common source path set differs from projection review")
    return root


def validate_staged(slot, attempt, root):
    roster, _ = freeze(RESULT_ROOT)
    if slot not in roster or not ATTEMPT.fullmatch(attempt):
        raise ValueError("unallocated study slot or invalid attempt")
    lane = TREES / "errno-trials" / slot / attempt
    policy = load_policy(lane / "control/worker.json")
    feedback = RESULT_ROOT / "_feedback" / slot / attempt
    if (policy.work != lane / "work" or policy.cache != lane / "cache" or
            policy.runtime != INPUTS / "runtime" or policy.linux != INPUTS / "linux"
            or policy.man != INPUTS / "man" or policy.feedback != feedback or policy.state != CACHE
            or policy.broker != BROKER or policy.lane != f"subject-{list(roster).index(slot):02d}-{attempt}"):
        raise ValueError("worker policy differs from the allocated isolated lane")
    if (git(policy.work, "rev-list", "--all") != root or
            git(policy.work, "branch", "--show-current").decode().strip() != f"codex/{slot}-{attempt}"):
        raise ValueError("not the fresh projected slot branch")
    material = ("errno.toml", "expected.json", "visible.c") if roster[slot] == "A" else ()
    if sorted(git(policy.work, "status", "--porcelain", "-uall", "--ignored").decode().splitlines()) != [
            f"?? reference/{name}" for name in material]:
        raise ValueError("worktree differs from the assigned intervention")
    for name in material:
        path = policy.work / "reference" / name
        if path.resolve(strict=True) != path or path.read_bytes() != (RESULT_ROOT / "_treatments/A" / name).read_bytes():
            raise ValueError("incorrect treatment material")
    config = policy.cache / "cargo/config.toml"
    if (set(policy.cache.rglob("*")) != {config.parent, config}
            or config.resolve(strict=True) != config or config.read_text() != CARGO_CONFIG):
        raise ValueError("candidate cache not fresh")
    # Do not execute a swappable launcher supplied on the command line.
    return lane


def launcher_bytes(policy):
    return ("#!/bin/sh\nexec /usr/bin/python3 -I -B " +
            shlex.join([str(HERE / "worker.py"), "--config", str(policy)]) + "\n").encode()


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
    validated_common()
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
    runner.write_bytes(launcher_bytes(policy))
    runner.chmod(0o700)
    return runner


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("slot")
    p.add_argument("attempt")
    args = p.parse_args()
    os.umask(0o077)
    print(stage(args.slot, args.attempt))
