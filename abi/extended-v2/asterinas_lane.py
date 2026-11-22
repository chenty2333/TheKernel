"""Capture the frozen extended-v2 root lane on the installed Asterinas guest."""

import argparse
import importlib.util
import os
from pathlib import Path
import re
import shutil
from types import SimpleNamespace
import subprocess
import sys
import tempfile

from run_lane import ACCEPTED, IDENTITY_SOURCE, REPO, STATE, logged, preflight, validate_static

WORK = STATE / "round4/asterinas-continuation"
BASE = STATE / "round4/asterinas/installed.raw"
FILES = ("os-release", "cmdline", "version", "uname", "complete", "identity", "stdout", "stderr", "exit",
         "controls.identity", "controls.stdout", "controls.stderr", "controls.exit")
MARKER = b"V2_ASTERINAS_CAPTURE_FLUSHED\n"
COLLECT = r'''#!/bin/bash
set -eu
umask 077
input=/run/ltp-runtime
output=/mnt/v2-asterinas-capture
test "$(id -u)" = 0
test "$(uname -srm)" = 'Linux 5.13.0 x86_64'
grep -Fq 'Asterinas NixOS' /etc/os-release
grep -Fq 'root=/dev/vda2' /proc/cmdline
grep -Fq 'init=/nix/var/nix/profiles/system/init' /proc/cmdline
test -b /dev/vdc
test -c /dev/null
for binary in identity-helper errno-controls probe; do test -x "$input/$binary"; done
mkdir "$output"
mount -t ext2 /dev/vdc "$output"
trap 'umount "$output"' EXIT
test "$(cat "$output/volume")" = 'V2_ASTERINAS_CAPTURE'
test ! -e "$output/complete"
cat /etc/os-release >"$output/os-release"
cat /proc/cmdline >"$output/cmdline"
cat /proc/version >"$output/version"
uname -srm >"$output/uname"
cd "$(mktemp -d /tmp/v2-asterinas.XXXXXXXX)"
mkdir controls corpus
capture() {
    local cwd="$1" name="$2" prefix="$3" status=0
    (cd "$cwd" && exec "$input/identity-helper" 0 "$input/$name") \
        </dev/null >"$output/${prefix}stdout" 2>"$output/${prefix}stderr" 3>"$output/${prefix}identity" || status=$?
    printf '%s\n' "$status" >"$output/${prefix}exit"
    sync
}
capture controls errno-controls controls.
capture corpus probe ''
printf '%s\n' V2_ASTERINAS_CAPTURE_FLUSHED >"$output/complete"
sync
umount "$output"
trap - EXIT
'''


def transport():
    spec = importlib.util.spec_from_file_location("v2_asterinas_transport", REPO / "abi/ltp/asterinas/run.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    module.COMMAND = (
        b"rc=2; if mkdir -p /run/ltp-runtime && test -b /dev/vdb && "
        b"mount -t ext2 -o ro /dev/vdb /run/ltp-runtime; then "
        b"/bin/bash /run/ltp-runtime/collect.sh; rc=$?; fi; "
        b"printf '\\nV2_ASTERINAS_TRANSPORT_EXIT %s\\n' \"$rc\""
    )
    module.DONE = re.compile(rb"(?m)^V2_ASTERINAS_TRANSPORT_EXIT ([0-9]{1,3})\r?$")
    return module


def verify_reference(freeze):
    for lane, uid in (("linux-root", 0), ("linux-nobody", 65534)):
        path = freeze.parent / lane
        identity = f"uid={uid} gid={uid} groups={uid}\n".encode()
        if ((path / ".accepted").read_bytes() != ACCEPTED
                or any((path / name).read_bytes() != b"0\n" for name in
                       ("calibrate.exit", "exit", "controls.exit"))
                or any((path / name).read_bytes() != identity for name in ("identity", "controls.identity"))):
            raise ValueError(f"need same-revision calibrated {lane}")


def run(freeze):
    preflight(SimpleNamespace(freeze=freeze))
    verify_reference(freeze)
    if (not BASE.is_file() or BASE.is_symlink() or BASE.stat().st_uid != os.getuid()
            or (WORK / "target.accepted").read_bytes() != ACCEPTED):
        raise ValueError("need the previously approved private installed Asterinas carrier")
    carrier = transport()
    if not carrier.FIRMWARE.is_file():
        raise ValueError("missing existing Asterinas OVMF firmware")
    os.umask(0o077)
    output = freeze.parent / "asterinas-v0.19.0-root"
    output.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(dir=WORK, prefix="extended-v2.") as temp:
        work = Path(temp)
        root, capture = work / "inputs", work / "capture"
        root.mkdir()
        capture.mkdir()
        src = work / "identity.c"
        src.write_text(IDENTITY_SOURCE.replace("/round4-controls", "/run/ltp-runtime/errno-controls")
                       .replace("/round4-fixture", "/run/ltp-runtime/probe"))
        if logged(output, "identity-build", ("/usr/bin/cc", "-static", "-O2", "-Wall", "-Wextra", "-Werror",
                                              src, "-o", root / "identity-helper")):
            raise ValueError("Asterinas identity launcher build failed")
        validate_static(root / "identity-helper")
        for name in ("probe", "errno-controls"):
            shutil.copyfile(freeze / name, root / name)
            (root / name).chmod(0o555)
        (root / "collect.sh").write_text(COLLECT)
        (capture / "volume").write_text("V2_ASTERINAS_CAPTURE\n")
        overlay, inputs, data = (work / name for name in ("system.qcow2", "inputs.ext2", "capture.ext2"))
        carrier.local("qemu-img", "create", "-q", "-f", "qcow2", "-F", "raw", "-b", BASE, overlay)
        for directory, image in ((root, inputs), (capture, data)):
            with image.open("xb") as stream:
                stream.truncate(64 * 1024**2)
            carrier.local("mke2fs", "-q", "-F", "-t", "ext2", "-b", "4096", "-I", "256", "-d", directory, image)
        for name in ("probe", "errno-controls"):
            carrier.match_bytes(inputs, "/" + name, freeze / name)
        command = ["qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-smp", "4", "-m", "8G",
                   "-display", "none", "-no-reboot", "-chardev", "stdio,id=mux,mux=on,signal=off",
                   "-serial", "chardev:mux", "-monitor", "none", "-device", "virtio-serial-pci", "-device",
                   "virtconsole,chardev=mux", "-bios", carrier.FIRMWARE, "-nic", "none", "-device",
                   "isa-debug-exit,iobase=0xf4,iosize=0x04"]
        for name, disk, fmt, serial, ro in (("system", overlay, "qcow2", "ROUND4_ASTERINAS", "off"),
                                           ("input", inputs, "raw", "ROUND4_INPUT", "on"),
                                           ("capture", data, "raw", "ROUND4_CAPTURE", "off")):
            command += ["-drive", f"if=none,id={name},format={fmt},readonly={ro},file={disk}", "-device",
                        f"virtio-blk-pci,drive={name},disable-legacy=on,disable-modern=off,serial={serial}"]
        try:
            carrier.boot(command, output)
        finally:
            # Extract only files that actually reached the capture disk. No
            # replay after a fault, and no invented process status or marker.
            files = dict(carrier.tree_entries(data, "/"))
            for name in FILES:
                if files.get(name) == 0o100000:
                    carrier.fs(data, f"dump /{name} {output / name}")
    if ((output / "complete").read_bytes() != MARKER
            or (output / "uname").read_bytes() != b"Linux 5.13.0 x86_64\n"
            or "Asterinas NixOS" not in (output / "os-release").read_text()
            or b"root=/dev/vda2" not in (output / "cmdline").read_bytes()
            or b"init=/nix/var/nix/profiles/system/init" not in (output / "cmdline").read_bytes()
            or any((output / name).read_bytes() != b"uid=0 gid=0 groups=0\n"
                   for name in ("identity", "controls.identity"))):
        raise ValueError("Asterinas capture identity or flush not proved; raw files retained")
    for name in ("exit", "controls.exit"):
        status = (output / name).read_bytes()
        if not re.fullmatch(rb"(?:0|[1-9][0-9]{0,2})\n", status) or int(status) > 255:
            raise ValueError(f"invalid actual process status in {name}")
    if not all((output / name).is_file() for name in FILES):
        raise ValueError("missing raw capture stream")
    print(f"Asterinas transport complete; raw streams: {output}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--freeze", required=True, type=Path)
    try:
        run(parser.parse_args().freeze)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        parser.exit(2, f"Asterinas extended-v2: {error}\n")
