#!/bin/sh
# Entrypoint for a fresh drive-backed shell guest. Live intervals are consumed
# by the ordinary QEMU runner's watchdog rather than by a second guest timer.
set -eu

export PATH=/usr/sbin:/usr/bin:/sbin:/bin
export LC_ALL=C TZ=UTC
unset LD_PRELOAD LD_LIBRARY_PATH ENV BASH_ENV
[ "$#" -gt 0 ] || exit 2
# Linux's DEBUG_STACK_USAGE informational printk can cut serial records in
# two. Make the same standard console setting on both disposable guests.
if ! printf '4\n' > /proc/sys/kernel/printk; then
    printf '%s\n' 'THEKERNEL_APP_ERROR setup console_loglevel'
    exit 1
fi
index=0
failed=0
for name; do
    case "$name" in
        tcc|sqlite) seconds=120 ;;
        gcc-make|postgresql|podman) seconds=360 ;;
        glibc|python|nginx|apk|git) seconds=60 ;;
        *) printf 'THEKERNEL_APP_ERROR setup unknown=%s\n' "$name"; exit 2 ;;
    esac

    index=$((index + 1))
    printf '# THEKERNEL_TEST_BEGIN %s app-%s timeout_seconds=%s\n' "$index" "$name" "$seconds"
    status=0
    /bin/sh /opt/thekernel-tests/apps/workload.sh "$name" </dev/null || status=$?
    printf '\n# THEKERNEL_TEST_END %s app-%s result=%s\n' "$index" "$name" "$status"
    [ "$status" = 0 ] || failed=1
done
[ "$failed" = 0 ] || exit 1
printf '%s\n' THEKERNEL_APP_EXIT_ZERO
