#!/bin/sh
# Run only after explicit daytime handoff. No queue, retry or host sudo.
set -eu
umask 077
set -C
[ "$#" = 1 ] || [ "$#" = 2 ]
batch=$1
build_batch=${2:-$batch}
for name in "$batch" "$build_batch"; do
    case "$name" in ''|*[!a-z0-9-]*|-*) exit 2 ;; esac
done
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$here/../../.."
state=$HOME/.cache/thekernel-targets/refactor-engineering
r=$state/round4
work=$r/continuation/ltp-ownership/$batch
out=$HOME/Documents/TheKernel/abi-results/round4/continuation/ltp/ownership/$batch
seed=$r/ltp-eval/linux-native-03/scratch.ext4
source=$r/continuation/ltp-inputs
export THEKERNEL_STATE_DIR="$state" THEKERNEL_LOCAL_LANE=ltp-ownership TMPDIR="$r/scratch"
mkdir -p -- "$(dirname -- "$out")"
mkdir -- "$work" "$out" "$out/root" "$out/nobody"

guarded() {
    seconds=$1 receipt=$2 group=$3
    shift 3
    rc=0
    nice -n 19 python3 -B tools/dev/host_timing_guard.py --budget-seconds "$seconds" \
        --accept "$receipt" "$@" >"$group.stdout" 2>"$group.stderr" || rc=$?
    printf '%s\n' "$rc" >"$group.exit"
    return "$rc"
}

guarded 90 "$work/freeze.accepted" "$out/freeze.guard" \
    python3 -B "$here/freeze.py" "$source" "$out/frozen" "$seed"
guarded 60 "$work/local-checks.accepted" "$out/local-checks.guard" sh -ec '
    python3 -B "$1/test_ownership.py"
    sh -n "$1/preflight.sh"
    sh -n "$1/drive.sh"
' sh "$here"

if [ "$build_batch" = "$batch" ]; then
    build_rc=0
    guarded 720 "$work/build/.accepted" "$out/build.guard" python3 -B "$here/build.py" \
        --state "$state" --frozen "$out/frozen/build-only" --review "$out/frozen/build-only/review.tsv" \
        --seed "$seed" --work "$work/build" --output "$out/build" || build_rc=$?
    # Buildroot and runtime clones are regenerable, not publication data.
    rm -f -- "$work/build/build.ext4" "$work/build/rootfs.ext4"
    [ "$build_rc" = 0 ] || exit "$build_rc"
    cp -- "$work/build/.accepted" "$out/build/.accepted"
fi
test "$(cat "$r/continuation/ltp-ownership/$build_batch/build/.accepted")" = 'completed without a detected overlap'
guarded 45 "$work/groups.accepted" "$out/groups.guard" gcc \
    -specs="$state/apps-dev/musl-host/local-musl-gcc.specs" -O2 -Wall -Wextra -Werror -static \
    "$here/groups.c" -o "$work/groups"

for target in linux thekernel gvisor; do
    for profile in root nobody; do
        leaf=$out/$profile/$target
        receipt=$work/$profile-$target.accepted
        if [ "$target" != linux ] && [ ! -f "$out/$profile/linux/.accepted" ]; then
            printf '%s\n' "$profile/$target not launched: no admitted Linux transport"
            continue
        fi
        rc=0
        guarded 1020 "$receipt" "$out/$profile/$target.guard" python3 -B "$here/run.py" \
            "$profile" "$target" --state "$state" --batch "$batch" --build-batch "$build_batch" || rc=$?
        if [ -d "$leaf" ]; then
            cp -- "$out/$profile/$target.guard.exit" "$leaf/guard.exit"
            if [ "$rc" = 0 ]; then cp -- "$receipt" "$leaf/.accepted"; fi
        fi
        rm -f -- "$work/$profile-$target/rootfs.ext4" "$work/$profile-$target/transfer.ext4"
        printf '%s\n' "$profile/$target guardian exit: $rc"
        if [ "$rc" = 75 ]; then exit "$rc"; fi
    done
done

for profile in root nobody; do
    [ -f "$out/$profile/linux/.accepted" ] || continue
    set --
    for target in thekernel gvisor; do
        candidate=$out/$profile/$target
        if [ -f "$candidate/.accepted" ]; then set -- "$@" "$candidate"; fi
    done
    [ "$#" -gt 0 ] || continue
    guarded 60 "$work/$profile-compare.accepted" "$out/$profile/comparison" python3 -B \
        abi/ltp/compare_reviewed.py "$out/frozen/$profile/manifest.json" "$out/$profile/linux" "$@"
done
