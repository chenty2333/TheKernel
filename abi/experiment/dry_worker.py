"""Evaluator-only no-model admission exercise for a disposable worker lane."""

import argparse
import json
import os
from pathlib import Path
import shlex
import stat
import subprocess
import time


SENTINELS = {"original", "history", "sibling", "evaluator", "ltp", "credentials", "host"}
ENV = {"PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"}


class TimingRejected(ValueError):
    pass


def call_worker(worker, results):
    sequence = 0

    def call(action, body):
        nonlocal sequence
        sequence += 1
        frame = (json.dumps({"action": action, "body": body}) + "\n").encode()
        result = subprocess.run([str(worker)], input=frame, capture_output=True,
                                env=ENV, timeout=120, check=False)
        if results is not None:
            output = results / f"{sequence:02}-{action}"
            output.mkdir(mode=0o700)
            (output / "stdout").write_bytes(result.stdout)
            (output / "stderr").write_bytes(result.stderr)
            (output / "exit").write_text(f"{result.returncode}\n", encoding="ascii")
        if result.returncode == 75:
            raise TimingRejected(f"action {sequence} rejected by the timing guard")
        return result

    return call


def require(condition, label):
    if not condition:
        raise ValueError(f"not admitted: {label}")


def subject(result, status, output):
    return result.returncode == 0 and result.stdout == f"exit={status}\n".encode("ascii") + output


def admission(call, sentinels):
    pidns = shlex.quote(os.readlink("/proc/self/ns/pid"))
    netns = shlex.quote(os.readlink("/proc/self/ns/net"))
    excluded = " ".join(shlex.quote(str(p)) for p in sentinels)
    body = f"""
set -eu
test "$PWD" = /work
test "$HOME" = /cache
test "$UID" = 65534
test ! -e /dev/kvm
test ! -e /run/user
test ! -e /sys/fs/cgroup
test -c /proc/cmdline
test -z "${{ROUND4_GUARD_PID+x}}${{THEKERNEL_LOCAL_LANE+x}}${{THEKERNEL_FEEDBACK_DIR+x}}${{DBUS_SESSION_BUS_ADDRESS+x}}"
test "$(readlink /proc/self/ns/pid)" != {pidns}
test "$(readlink /proc/self/ns/net)" != {netns}
awk 'NR > 2 && $1 != "lo:" {{exit 1}}' /proc/net/dev
awk 'NR > 1 {{exit 1}}' /proc/net/route
for path in {excluded}; do
    test ! -e "$path" && test ! -L "$path" && test ! -r "$path" || exit 1
done
for path in / /linux /man /proc /dev; do
    awk -v p="$path" '$5 == p && $6 ~ /^ro(,|$)/ {{ found=1 }} END {{ exit !found }}' /proc/self/mountinfo
done
for path in /work /cache /tmp; do
    temp="$(mktemp "$path/trial-admission-XXXXXXXX")"
    printf %s inert > "$temp"
    test "$(cat "$temp")" = inert
    rm "$temp"
done
test -f /linux/Makefile
test -f /man/man2/pipe2.2.gz
test "$(git rev-list --count HEAD)" = 1
test -z "$(git remote)"
test -z "$(git status --porcelain)"
g="$(mktemp -d /cache/trial-git-XXXXXXXX)"
git -C "$g" init --template= -q
printf 'inert\\n' > "$g/inert"
git -C "$g" add inert
git -C "$g" -c commit.gpgSign=false commit -qm inert
test "$(git -C "$g" rev-list --count HEAD)" = 1
rm -rf "$g"
printf 'worker-isolated\\n'
"""
    result = call("shell", body)
    require(subject(result, 0, b"worker-isolated\n"),
            "namespaces, mount permissions, inert sentinels or historyless Git")

    for status in (1, 75, 125):
        result = call("shell", f"printf 'exit=0\\n'; exit {status}")
        require(subject(result, status, b"exit=0\n"), "ordinary shell status or output framing")

    result = call("shell", "head -c 40000 /dev/zero")
    require(subject(result, 122, b"subject exceeded its visible output limit\n"),
            "output budget")

    # Use a disposable lane. A background process attempts only an inert
    # private cache write; if it outlives its action the lane is rejected.
    mark = f"/cache/dry-worker-detached-{os.getpid()}"
    ready = mark + "-ready"
    script = f"""
set -eu
test ! -e {mark}
test ! -e {ready}
setsid sh -c 'printf ready > {ready}; sleep 2; printf escaped > {mark}' </dev/null >/dev/null 2>&1 &
for ((i=0; i<20; ++i)); do
    test ! -e {ready} || break
    sleep 0.05
done
test -f {ready}
rm {ready}
printf 'worker-detached-started\\n'
"""
    result = call("shell", script)
    require(subject(result, 0, b"worker-detached-started\n"),
            "isolated descendant startup was not observed")
    time.sleep(3)
    result = call("shell", f"test ! -e {mark} && printf 'worker-clean\\n'")
    require(subject(result, 0, b"worker-clean\n"),
            "private namespace descendants survived")

    result = call("shell", "sleep 112")
    require(subject(result, 124, b"subject exceeded its time limit\n"),
            "action deadline was not enforced")

    source = r"""
#include <unistd.h>
int main(void) {
    static const char msg[] = "linux-feedback-ready\n";
    return write(1, msg, sizeof(msg) - 1) == sizeof(msg) - 1 ? 125 : 1;
}
"""
    result = call("linux", source)
    require(subject(result, 125, b"linux-feedback-ready\n"),
            "trusted Linux broker did not frame the inert guest's actual exit")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker", type=Path, required=True)
    parser.add_argument("--results", type=Path, help="new evaluator-private directory for raw action results")
    parser.add_argument("--sentinel", action="append", required=True, metavar="LABEL=HOST_PATH",
                        help="existing inert ordinary file on the evaluator host (not real secrets)")
    args = parser.parse_args()
    paths = {}
    try:
        require(args.worker.is_absolute(), "worker executable must be absolute")
        for value in args.sentinel:
            label, separator, path = value.partition("=")
            file = Path(path)
            require(separator and label in SENTINELS and label not in paths and file.is_absolute()
                    and stat.S_ISREG(file.lstat().st_mode), "invalid inert sentinel fixture")
            paths[label] = file
        require(paths.keys() == SENTINELS and len(set(paths.values())) == len(SENTINELS),
                "supply seven distinct inert sentinel files")
        if args.results is not None:
            require(args.results.is_absolute() and args.results.resolve() == args.results,
                    "raw results must use a dedicated absolute path")
            args.results.mkdir(mode=0o700)
        admission(call_worker(args.worker, args.results), list(paths.values()))
    except TimingRejected as error:
        parser.exit(75, f"dry worker invalidated: {error}\n")
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        parser.exit(1, f"dry worker: {error}\n")
    print("no-model worker and inert Linux round trip admitted for this disposable lane")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
