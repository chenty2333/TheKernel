#!/bin/sh
# Within an already provisioned guest: capture only the requested executable.
# Boot/transport diagnostics must not be mixed into the executable's stdout.
set -eu
if [ "$#" != 2 ]; then
    echo "usage: capture.sh /absolute/errno-probe /absolute/new-output-directory" >&2
    exit 2
fi
probe=$1
dest=$2
case "$probe" in /*) ;; *) echo "probe must be an absolute path" >&2; exit 2 ;; esac
case "$dest" in /*) ;; *) echo "capture directory must be an absolute path" >&2; exit 2 ;; esac
if [ ! -f "$probe" ] || [ ! -x "$probe" ]; then
    echo "probe is not an executable regular file" >&2
    exit 2
fi
umask 077
# Deliberately no -p. A second attempt must never replace the first sample.
mkdir "$dest"
export LC_ALL=C
uname -srm >"$dest/uname"
mkdir "$dest/work"
status=0
(cd "$dest/work" && exec "$probe") </dev/null >"$dest/stdout" 2>"$dest/stderr" || status=$?
printf '%s\n' "$status" >"$dest/exit"
exit "$status"
