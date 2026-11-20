#!/bin/sh
# Runs only in the explicitly prepared private desktop test image.
set -eu
[ "${1:-}" = start ] || exit 0

fail() {
    printf '%s\n' "THEKERNEL_MINIBROWSER_SMOKE_FAIL $1" >&2
    exit 1
}

printf '4\n' > /proc/sys/kernel/printk || fail console_loglevel
[ -c /dev/dri/card0 ] || fail graphics_device
uid=$(id -u weston) || fail weston_account
[ "$uid" != 0 ] || fail weston_account
runtime=/run/user/$uid
[ -S "$runtime/wayland-0" ] || {
    tail -n 50 "$runtime/graphics-session.log" "$runtime/weston.log" 2>/dev/null || :
    fail weston_socket
}
grep -Fq 'initializing drm backend' "$runtime/weston.log" &&
    grep -Fq 'using /dev/dri/card0' "$runtime/weston.log" &&
    grep -Fq "Seat opened with backend 'seatd'" "$runtime/weston.log" &&
    grep -Fq 'Using Pixman renderer' "$runtime/weston.log" || {
        tail -n 60 "$runtime/weston.log" 2>/dev/null || :
        fail weston_drm_seatd_pixman
    }
/bin/busybox ifconfig lo up || fail loopback
# Keep the Wayland client's stdout/stderr attached to the guest console.
start-stop-daemon -S -x /usr/bin/python3 -c weston -- \
    -IB /usr/local/bin/thekernel-minibrowser-smoke.py --hold-frame ||
    fail sandboxed_browser
fail browser_exited_before_runner_stop
