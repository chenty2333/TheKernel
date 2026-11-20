#!/usr/bin/env bash
# Build the nine packaged shell applications without installing host packages.
set -euo pipefail
SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/../.." && pwd)

if [ "${1:-}" = --help ]; then
    echo 'usage: build-apps-rootfs.sh --output IMAGE'
    exit 0
fi
if [ "$#" != 2 ] || [ "$1" != --output ] || [ -z "$2" ]; then
    echo 'usage: build-apps-rootfs.sh --output IMAGE' >&2
    exit 2
fi
OUTPUT=$(realpath -m "$2")
STATE=$(realpath -m "${THEKERNEL_STATE_DIR:-$HOME/.cache/thekernel-targets}")
CACHE=$(realpath -m "${THEKERNEL_SOURCE_CACHE:-$STATE/source-cache}")
PYTHONPATH="$REPO_ROOT" python3 - "$STATE" "$CACHE" "$OUTPUT" <<'PY'
import sys
from pathlib import Path
from tools.product_state import validate_storage
for argument in sys.argv[1:]:
    validate_storage(Path(argument))
PY
export THEKERNEL_STATE_DIR="$STATE" THEKERNEL_SOURCE_CACHE="$CACHE"
mkdir -p "$STATE" "$CACHE" "$CACHE/apps-apks"
WORK=$(mktemp -d "$STATE/apps-build.XXXXXX")
trap 'rm -rf -- "$WORK"' EXIT
export TMPDIR="$WORK"

fetch() {
    local uri=$1 file=$2
    if [ ! -f "$file" ]; then
        local part
        part=$(mktemp "$file.XXXXXX")
        if ! curl --fail --location --retry 3 --output "$part" "$uri"; then
            rm -f -- "$part"
            return 1
        fi
        mv -- "$part" "$file"
    fi
}

alpine=https://dl-cdn.alpinelinux.org/alpine/v3.24
mini=alpine-minirootfs-3.24.1-x86_64.tar.gz
fetch "$alpine/releases/x86_64/$mini" "$CACHE/$mini"
# Same release pin as the container payload; its public APK keys are the
# trust anchor for both the install transaction and the offline fixture.
printf '%s  %s\n' 41f73e3cf5fa919b8aa5ca6b30dc48f0da2720776d7423e2a7748211456fe081 \
    "$CACHE/$mini" | sha256sum --check --status
root="$WORK/alpine"
mkdir "$root"
tar -xzf "$CACHE/$mini" -C "$root" --exclude='./dev/*'
env -u LD_PRELOAD -u LD_LIBRARY_PATH "$root/lib/ld-musl-x86_64.so.1" \
    --library-path "$root/lib:$root/usr/lib" "$root/sbin/apk" \
    --root "$root" --keys-dir "$root/etc/apk/keys" \
    --repositories-file "$root/etc/apk/repositories" \
    --cache-dir "$CACHE/apps-apks" --no-scripts --no-chown add \
    make git nginx curl python3 postgresql18 postgresql18-contrib apk-tools-static \
    sqlite=3.53.4-r0 sqlite-libs=3.53.4-r0

fixture=alpine-baselayout-data-3.7.2-r1.apk
fetch "$alpine/main/x86_64/$fixture" "$CACHE/$fixture"
"$root/sbin/apk.static" --keys-dir "$root/etc/apk/keys" --no-network verify "$CACHE/$fixture"

"$SCRIPT_DIR/build-guest-tools.sh" --payload tcc --output "$WORK/tcc"
"$SCRIPT_DIR/build-gcc-payload.sh" --output "$WORK/overlay"

# SQLite does not distribute speedtest1 in the sqlite APK. Build the upstream
# test source against its matching amalgamation with the official SHA3 pins
# from https://sqlite.org/download.html, using the existing musl toolchain.
sqlite=https://www.sqlite.org/2026
src=sqlite-src-3530400
amalgamation=sqlite-amalgamation-3530400
fetch "$sqlite/$src.zip" "$CACHE/$src.zip"
fetch "$sqlite/$amalgamation.zip" "$CACHE/$amalgamation.zip"
python3 - "$CACHE" "$src" "$amalgamation" "$WORK" <<'PY'
import hashlib
from pathlib import Path
import sys
import zipfile

cache, source, amalgamation, work = sys.argv[1:]
for bundle, expected, names in (
    (source, "b834d474b9b393d85a9e3ee4cc11f1329e007e9376a424ee740796f5c4bda3a8", ("test/speedtest1.c",)),
    (amalgamation, "628a44cfe82c66aed1ccbbe85a562d2e33ebe64b3288981ed76285612227934e", ("sqlite3.c", "sqlite3.h")),
):
    path = Path(cache) / (bundle + ".zip")
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha3_256").hexdigest() != expected:
            raise SystemExit(f"SQLite checksum mismatch: {path}")
    with zipfile.ZipFile(path) as archive:
        for name in names:
            (Path(work) / Path(name).name).write_bytes(archive.read(f"{bundle}/{name}"))
PY
gcc -specs "$STATE/musl-host/local-musl-gcc.specs" -static -O2 \
    -DSQLITE_ENABLE_RTREE -DSQLITE_ENABLE_STAT4 -I"$WORK" \
    "$WORK/speedtest1.c" "$WORK/sqlite3.c" -lm -pthread -o "$WORK/speedtest1"

python3 - "$root" "$WORK" "$CACHE/$fixture" <<'PY'
from pathlib import Path
import os
import shutil
import sys

root, work, fixture = map(Path, sys.argv[1:])
overlay = work / "overlay"

def add(source, target):
    """Merge directories but refuse files at colliding paths."""
    if source.is_dir() and not source.is_symlink():
        if target.is_symlink() or (target.exists() and not target.is_dir()):
            raise SystemExit(f"application payload path conflict: {target}")
        target.mkdir(parents=True, exist_ok=True)
        for child in source.iterdir():
            add(child, target / child.name)
        return
    if target.exists() or target.is_symlink():
        raise SystemExit(f"application payload path conflict: {target}")
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, target, follow_symlinks=False)

# Only TCC's own configured include directory is needed. GCC owns
# /usr/include and /usr/lib64; the Alpine shared objects go to /usr/lib.
for relative in ("usr/bin/tcc", "usr/lib/tcc", "usr/lib/crt1.o", "usr/lib/crti.o",
                 "usr/lib/crtn.o", "usr/lib/libc.a"):
    add(work / "tcc" / relative, overlay / relative)
for relative in (
    "lib/ld-musl-x86_64.so.1", "usr/lib", "usr/libexec/git-core",
    "usr/libexec/postgresql18", "usr/share/git-core", "usr/share/postgresql18",
    # Alpine splits ICU data out of the libraries. PostgreSQL 18 initializes
    # its Unicode collation even for a cluster otherwise configured for C.
    "usr/share/icu", "usr/share/zoneinfo", "usr/bin/curl", "usr/bin/git", "usr/bin/git-upload-pack",
    "usr/bin/make", "usr/bin/python3", "usr/bin/python3.14", "usr/bin/sqlite3",
    "usr/sbin/nginx",
):
    add(root / relative, overlay / relative)
for library in (root / "lib").glob("lib*.so*"):
    add(library, overlay / "lib" / library.name)
add(work / "speedtest1", overlay / "usr/bin/speedtest1")
assets = overlay / "opt/thekernel-app-assets"
add(root / "sbin/apk.static", assets / "apk/apk.static")
add(root / "etc/apk/keys", assets / "apk/keys")
add(fixture, assets / "apk" / fixture.name)
(assets / "postgresql").mkdir()
(assets / "postgresql/bin").symlink_to("/usr/libexec/postgresql18")
PY

# Keep the initialized product accounts, BusyBox and boot entry points.
THEKERNEL_TOOLCHAIN=gcc THEKERNEL_ROOTFS_TOOLS_DIR="$WORK/overlay" \
    "$SCRIPT_DIR/build-rootfs.sh" --arch x86_64 --output "$OUTPUT" --size-mb 768
