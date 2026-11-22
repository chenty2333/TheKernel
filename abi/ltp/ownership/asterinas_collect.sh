#!/bin/bash
# Guest only. An ordinary writable file in the disposable overlay is a
# prerequisite; do not remount or work around a denied write.
set -eu
runtime=/run/ltp-runtime
test "$(id -u)" = 0
test "$(uname -srm)" = 'Linux 5.13.0 x86_64'
grep -Fq 'Asterinas NixOS' /etc/os-release
grep -Fq 'root=/dev/vda2' /proc/cmdline
test -d /etc
test ! -L /etc
for file in passwd group; do
    test -f "/etc/$file"
    test ! -L "/etc/$file"
    test -w "/etc/$file"
    cp -- "$runtime/ownership-$file" "/etc/$file"
    cmp -s -- "$runtime/ownership-$file" "/etc/$file"
done
test ! -e /ltp-carrier
test ! -L /ltp-carrier
ln -s -- "$runtime" /ltp-carrier
echo LTP_REVIEWED_ASTERINAS_OWNERSHIP_ACCOUNTS_OK
exec /bin/bash "$runtime/collect-base.sh"
