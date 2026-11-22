#!/ltp-carrier/busybox sh
# Run the identical preflight and replace this process with the same ELF on
# native and sandboxed targets. Never repair an unadmitted identity.
set -eu
[ "$#" -eq 2 ]
case "$1" in
    root) id=0 ;;
    nobody) id=65534 ;;
    *) exit 126 ;;
esac
fixture=$2
case "$fixture" in -|/mnt/ltp-input/bin/*) ;; *) exit 126 ;; esac

uid= gid=
while read -r key a b c d; do
    case "$key" in
        Uid:) uid="$a $b $c $d" ;;
        Gid:) gid="$a $b $c $d" ;;
    esac
done </proc/self/status
expected="$id $id $id $id"
if [ "$uid" != "$expected" ] || [ "$gid" != "$expected" ]; then
    printf 'OWNERSHIP_SETUP_BLOCKED mismatched Uid/Gid: %s / %s\n' "$uid" "$gid" >&2
    exit 126
fi
/ltp-carrier/groups "$id"

umask 077
cd /mnt/ltp-private/run-tmp
printf 'OWNERSHIP_CREDENTIALS_OK %s\n' "$id" >&2
[ "$fixture" != - ] || exit 0
exec /ltp-carrier/busybox env -i 'PATH=/usr/bin:/bin' 'HOME=/var/empty' 'LC_ALL=C' \
    'TMPDIR=/mnt/ltp-private/run-tmp' 'LTPROOT=/mnt/ltp-input' 'LTP_COLORIZE_OUTPUT=n' "$fixture"
