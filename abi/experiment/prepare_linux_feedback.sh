#!/bin/sh
# Evaluator-only. Invoke under the shared host timing guard, never from worker.
set -eu
[ "${ROUND4_GUARD_PID:-}" = "$PPID" ] || { echo 'Timing guard is required' >&2; exit 1; }
[ "$#" = 0 ] || exit 2
root=$(dirname "$(realpath "$0")")
state=/home/ava/.cache/thekernel-targets/refactor-engineering
out="$state/round4/linux-feedback"
[ ! -e "$out" ] || { echo 'Private feedback assets already exist' >&2; exit 1; }
stage=$(mktemp -d "$state/round4/.linux-feedback.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 75' HUP INT TERM
export TMPDIR="$stage"
# Use the same pre-existing Linux 7.2.3 oracle payload; never build a new kernel
# or derive a boot command from a participant artifact.
cp --reflink=always -- "$state/abi-work/linux.bzImage" "$stage/linux.bzImage"
gcc -std=c11 -O2 -static -Wall -Wextra -Werror \
    "$root/linux_feedback_init.c" -o "$stage/init"
chmod 0400 "$stage/linux.bzImage"
chmod 0500 "$stage/init"
mv -T --no-clobber -- "$stage" "$out"
[ ! -e "$stage" ]
