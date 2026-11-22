#!/bin/sh
# Evaluator-only private rootfs copy of the basic setup and readiness handshake
# in tests/guest/shell-init.sh. Do not parse hardware options or create pipes:
# pipe2 is one of the handlers being evaluated, not a bootstrap prerequisite.
set -eu

export HOME=${HOME:-/root}
export PATH=${PATH:-/opt/thekernel-tests/bin:/sbin:/bin:/usr/sbin:/usr/bin}
export TERM=${TERM:-vt100}

mkdir -p /dev /proc /sys /tmp /var/tmp /root
chmod 1777 /tmp /var/tmp
mountpoint -q /proc || mount -t proc proc /proc
mountpoint -q /sys || mount -t sysfs sysfs /sys
mountpoint -q /dev || mount -t devtmpfs devtmpfs /dev

export PS1='
THEKERNEL_SHELL_READY
# '
cd /root
shell_status=0
/bin/sh -i || shell_status=$?
if [ "$shell_status" -ne 0 ]; then
    echo "THEKERNEL_SHELL_FAIL status=${shell_status}" >&2
fi
exec /bin/busybox poweroff -f
