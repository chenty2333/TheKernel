#!/bin/bash
# Guest only, running on the isolated installed Asterinas disk.
set -eu
umask 077
input=/run/ltp-runtime
capture=/mnt/ltp-private
need() {
    step=$1
    shift
    if ! "$@"; then
        printf 'LTP_REVIEWED_ASTERINAS_SETUP_BLOCKED %s\n' "$step" >&2
        exit 2
    fi
    printf 'LTP_REVIEWED_ASTERINAS_SETUP_OK %s\n' "$step"
}
need root-user test "$(id -u)" = 0
need guest-uts test "$(uname -srm)" = 'Linux 5.13.0 x86_64'
need installed-distro grep -Fq 'Asterinas NixOS' /etc/os-release
need installed-root grep -Fq 'root=/dev/vda2' /proc/cmdline
need installed-init grep -Fq 'init=/nix/var/nix/profiles/system/init' /proc/cmdline
need dev-null test -c /dev/null
need proc-self test -r /proc/self/status
need capture-device test -b /dev/vdc
if ! test -d /dev/shm; then
    need shm-directory mkdir -m 1777 /dev/shm
fi
need shm-mode chmod 1777 /dev/shm
need shm-sticky test -k /dev/shm
need capture-directory mkdir "$capture"
need capture-mount mount -t ext2 /dev/vdc "$capture"
need capture-label test "$(cat "$capture/volume")" = 'LTP_REVIEWED_ASTERINAS_CAPTURE'
need new-capture test ! -e "$capture/complete"
cat /etc/os-release >"$capture/os-release"
cat /proc/cmdline >"$capture/cmdline"
cat /proc/version >"$capture/version"
need loader test -x "$input/lib/ld-musl-x86_64.so.1"
need interpreter test -x "$input/usr/bin/python3.14"
rc=0
"$input/lib/ld-musl-x86_64.so.1" --library-path "$input/usr/lib" \
    "$input/usr/bin/python3.14" -IB "$input/guest.py" \
    </dev/null >"$capture/driver.stdout" 2>"$capture/driver.stderr" || rc=$?
printf '%s\n' "$rc" >"$capture/driver.exit"
if [ "$rc" != 0 ]; then
    printf 'LTP_REVIEWED_ASTERINAS_SETUP_BLOCKED interpreter-or-driver\n' >&2
fi
sync
if [ "$rc" = 0 ]; then
    printf '%s\n' LTP_REVIEWED_ASTERINAS_FLUSHED >"$capture/complete"
fi
sync
need capture-unmount umount "$capture"
exit "$rc"
