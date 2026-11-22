#!/bin/sh
# Private clone only. No pipes or redirections: their syscall paths may be under test.
set -eu
export HOME=/root
export PATH=/sbin:/bin:/usr/sbin:/usr/bin
mkdir -p /dev /proc /sys /tmp /var/tmp /root
chmod 1777 /tmp /var/tmp
mountpoint -q /proc || mount -t proc proc /proc
mountpoint -q /sys || mount -t sysfs sysfs /sys
mountpoint -q /dev || mount -t devtmpfs devtmpfs /dev
cd /tmp
status=0
/abi-independent-specimen || status=$?
printf 'TK_ABI_INDEPENDENT_CARRIER_V1\tEXIT\t%d\n' "$status"
exec /bin/busybox poweroff -f
