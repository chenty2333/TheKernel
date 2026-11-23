"""One evaluator-owned ordinary-corpus lane; no participant or FreeBSD path."""
from __future__ import annotations

import argparse
import base64
import binascii
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile

REPO = Path(__file__).resolve().parents[2]
STATE = Path.home() / ".cache/thekernel-targets/refactor-engineering"
CACHE = STATE / "round4/extended-v2"
RESULTS = Path.home() / "Documents/TheKernel/abi-results/extended-v2"
SPEC = REPO / "abi/linux-x86_64"
ACCEPTED = b"completed without a detected overlap\n"
FILES = ("registry.json", "errno-standalone.c", "probe", "errno-controls")
LANES = {f"{target}-{who}": (target, uid) for target in ("linux", "thekernel")
         for who, uid in (("root", 0), ("nobody", 65534))}
CONTROL_NAMES = ("rt_sigtimedwait", "fd_table", "pwrite64", "fchdir")
MARKER = b"ROUND4_V2_"
STREAMS = {"stdout": "out", "stderr": "err", "identity": "id"}

# No external package or guest account database is needed. fd 3 is a
# credential proof channel, closed before the actual corpus/controls ELF.
IDENTITY_SOURCE = """#define _GNU_SOURCE
#include <grp.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    uid_t uid, ruid, euid, suid;
    gid_t gid, rgid, egid, sgid, groups[1];
    if (argc != 3 || (strcmp(argv[1], "0") && strcmp(argv[1], "65534")) ||
        (strcmp(argv[2], "/round4-controls") && strcmp(argv[2], "/round4-fixture")))
        return 125;
    uid = strcmp(argv[1], "0") ? 65534 : 0;
    gid = uid;
    if (setgroups(1, &gid) || setresgid(gid, gid, gid) || setresuid(uid, uid, uid)) {
        perror("v2 identity transition");
        return 125;
    }
    if (getresuid(&ruid, &euid, &suid) || getresgid(&rgid, &egid, &sgid) ||
        ruid != uid || euid != uid || suid != uid ||
        rgid != gid || egid != gid || sgid != gid ||
        getgroups(1, groups) != 1 || groups[0] != gid) {
        fputs("v2 identity mismatch\\n", stderr);
        return 125;
    }
    if (dprintf(3, "uid=%u gid=%u groups=%u\\n", (unsigned)uid, (unsigned)gid,
                (unsigned)groups[0]) < 0 || close(3))
        return 125;
    execv(argv[2], argv + 2);
    perror("v2 corpus exec");
    return 126;
}
"""


def setup(uid):
    return (
        "umask 077\n"
        'capture_dir=$(/bin/busybox mktemp -d /tmp/round4-v2-capture.XXXXXXXX)\n'
        'CONTROL_dir=$(/bin/busybox mktemp -d /tmp/round4-v2-control.XXXXXXXX)\n'
        'FIXTURE_dir=$(/bin/busybox mktemp -d /tmp/round4-v2-fixture.XXXXXXXX)\n'
        + (f'/bin/busybox chown {uid}:{uid} "$CONTROL_dir" "$FIXTURE_dir"\n' if uid else "")
        + "echo ROUND4_V2_READY\n"
    )


def frame(executable, lane, uid):
    cwd = '$' + lane + '_dir'
    return (f'''
status=0
(cd "{cwd}" && exec /round4-v2-identity {uid} {executable}) </dev/null \\
    >"$capture_dir/{lane}.out" 2>"$capture_dir/{lane}.err" 3>"$capture_dir/{lane}.id" || status=$?
'''
            + "".join(f'''echo ROUND4_V2_{lane}_{stream.upper()}_BEGIN
/bin/busybox base64 "$capture_dir/{lane}.{ext}"
echo ROUND4_V2_{lane}_{stream.upper()}_END
''' for stream, ext in STREAMS.items())
            + f"printf 'ROUND4_V2_{lane}_EXIT=%s\\n' \"$status\"\n"
            + ("echo ROUND4_V2_COMPLETE\n" if lane == "FIXTURE" else ""))


def decode(raw):
    lines = raw.replace(b"\r\n", b"\n").split(b"\n")

    def one(word):
        if lines.count(MARKER + word) != 1:
            raise ValueError(f"missing or duplicate {word.decode()} marker")
        return lines.index(MARKER + word)

    pos = one(b"READY")
    complete = one(b"COMPLETE")
    data = {}
    for name, prefix in ((b"CONTROL", "controls."), (b"FIXTURE", "")):
        for stream in STREAMS:
            key = name + b"_" + stream.upper().encode()
            start, end = one(key + b"_BEGIN"), one(key + b"_END")
            if not pos < start < end < complete:
                raise ValueError("misordered v2 capture streams")
            try:
                data[prefix + stream] = base64.b64decode(b"".join(lines[start+1:end]), validate=True)
            except binascii.Error as error:
                raise ValueError("malformed v2 base64 frame") from error
            pos = end
        status = re.compile(MARKER + name + rb"_EXIT=(0|[1-9][0-9]{0,2})")
        hits = [(i, m) for i, line in enumerate(lines) if (m := status.fullmatch(line))]
        if len(hits) != 1 or not pos < hits[0][0] < complete or int(hits[0][1][1]) > 255:
            raise ValueError("missing, duplicate or malformed actual process exit")
        pos, exit_match = hits[0]
        data[prefix + "exit"] = exit_match[1] + b"\n"
    # The caller publishes the originals before checking credentials, so that
    # an early exec/setup failure retains its real stderr and exit.
    return data


def verify_identity(data, uid):
    expected = f"uid={uid} gid={uid} groups={uid}\n".encode()
    if {data["controls.identity"], data["identity"]} != {expected}:
        raise ValueError("unverified actual fixture or controls identity")


def validate_file(path, *, frozen=False):
    meta = path.lstat()
    if (path.resolve(strict=True) != path or not stat.S_ISREG(meta.st_mode) or
            not meta.st_size or (frozen and meta.st_mode & 0o222)):
        raise ValueError(f"expected a nonempty physical {'read-only ' if frozen else ''}file: {path.name}")
    return path


def preflight(args):
    if os.environ.get("ROUND4_GUARD_PID") != str(os.getppid()):
        raise ValueError("direct host_timing_guard.py parent required")
    freeze = args.freeze
    if (not freeze.is_absolute() or freeze.resolve(strict=True) != freeze
            or freeze.name != "freeze" or freeze.parent.parent != RESULTS):
        raise ValueError("expected the physical extended-v2/<revision>/freeze directory")
    for name in FILES:
        validate_file(freeze / name, frozen=True)
    if validate_file(freeze / ".accepted").read_bytes() != ACCEPTED:
        raise ValueError("frozen corpus build is not guard accepted")
    for binary in ("probe", "errno-controls"):
        validate_static(freeze / binary)
    return freeze


def validate_static(path):
    headers = subprocess.check_output(("/usr/bin/readelf", "-h", "-lW", "-dW", path), text=True)
    if ("Advanced Micro Devices X86-64" not in headers or "ELF64" not in headers
            or "INTERP" in headers or "(NEEDED)" in headers or "LOAD" not in headers):
        raise ValueError(f"not a static x86-64 executable: {path.name}")


def artifact_pair(ref, product):
    if product is None:
        return ref.ABI / "linux.bzImage", ref.ABI / "linux.esp"
    if (not product.is_absolute() or product.resolve(strict=True) != product
            or not product.is_relative_to(STATE)):
        raise ValueError("expected the physical frozen product pair under the private cache")
    if validate_file(product.parent / "build.accepted").read_bytes() != ACCEPTED:
        raise ValueError("product build did not receive timing-guard acceptance")
    return tuple(validate_file(product / name) for name in ("kernel-x86_64", "kernel-x86_64-drive.esp"))


def logged(output, stem, argv):
    with (output / f"{stem}.stdout").open("xb") as stdout, (output / f"{stem}.stderr").open("xb") as stderr:
        rc = subprocess.run(argv, stdout=stdout, stderr=stderr, check=False).returncode
    (output / f"{stem}.exit").write_text(f"{rc}\n", encoding="ascii")
    return rc


def reference():
    sys.path.insert(0, str(STATE / "round4"))
    import run_reference
    if Path(run_reference.__file__).resolve() != STATE / "round4/run_reference.py":
        raise ValueError("expected the worktree-private run_reference module")
    return run_reference


def guest(ref, output, scratch, freeze, product, target, uid):
    source, identity = scratch / "identity.c", scratch / "identity"
    source.write_text(IDENTITY_SOURCE)
    if logged(output, "identity-build", ("/usr/bin/cc", "-static", "-O2", "-Wall", "-Wextra",
                                         "-Werror", source, "-o", identity)):
        raise ValueError("identity helper build failed")
    validate_static(identity)
    prior_install, prior_setup, prior_frame = ref.install, ref.setup_cwd, ref.frame

    def verify_installed(image, host, dest):
        prior_install(image, host, dest)
        readback = subprocess.check_output(("/usr/sbin/debugfs", "-R", f"cat {dest}", image),
                                           stderr=subprocess.DEVNULL)
        if readback != host.read_bytes():
            raise ValueError(f"private guest differs from frozen input at {dest}")

    def install(image, host, dest):
        verify_installed(image, host, dest)
        if dest == "/round4-controls":
            verify_installed(image, identity, "/round4-v2-identity")

    try:
        ref.install = install
        ref.setup_cwd = lambda: setup(uid)
        ref.frame = lambda executable, lane: frame(executable, lane, uid)
        ref.shell_guest(output, scratch, "expanded", target,
                        fixture=freeze / "probe", controls=freeze / "errno-controls", kernel_dir=product)
    finally:
        ref.install, ref.setup_cwd, ref.frame = prior_install, prior_setup, prior_frame


def run(args):
    freeze = preflight(args)
    os.umask(0o077)
    ref = reference()
    ref.refuse_if_busy()
    target, uid = LANES[args.lane]
    kernel, esp = artifact_pair(ref, args.product)
    output = freeze.parent / args.lane
    if args.attempt > 1:
        output = freeze.parent / f"{args.lane}-{args.attempt:02d}"
    output.mkdir(mode=0o700)
    (output / "inputs.json").write_text(json.dumps({
        "freeze": str(freeze), "target": target, "uid": uid, "gid": uid, "groups": [uid],
        "kernel": str(kernel), "esp": str(esp), "cpus": 4, "memory": "1G",
    }, indent=2) + "\n")
    CACHE.mkdir(mode=0o700, exist_ok=True)
    target_name = "linux" if target == "linux" else "thekernel-after"
    with tempfile.TemporaryDirectory(dir=CACHE, prefix="lane.") as work:
        guest(ref, output, Path(work), freeze, args.product, target_name, uid)
    data = decode((output / "console.log").read_bytes())
    for filename, payload in data.items():
        with (output / filename).open("xb") as f:
            f.write(payload)
    if target == "linux":
        # Preserve even a calibration disagreement (status 1) or invalid
        # protocol summary (status 2). These are never relabeled as matches.
        calibration = logged(output, "calibrate", (
            sys.executable, "-B", SPEC / "calibrate.py", "--registry", freeze / "registry.json",
            "--linux-exit", data["exit"].decode().strip(), output / "stdout",
        ))
        print(f"{args.lane}: calibrate exit={calibration}; see {output}", flush=True)
    else:
        sys.path.insert(0, str(SPEC))
        from compare import read_capture, read_registry
        read_capture(output / "stdout", int(data["exit"]), read_registry(freeze / "registry.json"))
    verify_identity(data, uid)
    if not ref.controls_passed(output):
        raise ValueError("one or more nominal controls did not pass")
    if target == "linux" and calibration not in (0, 1):
        raise ValueError("invalid Linux calibration capture")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lane", choices=tuple(LANES))
    parser.add_argument("--freeze", type=Path, required=True)
    parser.add_argument("--product", type=Path, help="private accepted TheKernel ELF/ESP directory")
    parser.add_argument("--attempt", type=int, default=1, help="new attempt suffix, never overwrite existing output")
    args = parser.parse_args()
    if args.attempt < 1 or (LANES[args.lane][0] == "thekernel") != (args.product is not None):
        parser.error("positive attempt required; --product is present only for a TheKernel lane")
    try:
        return run(args)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"extended-v2: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
