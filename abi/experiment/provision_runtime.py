"""Stage one offline participant build root from the installed local toolchain.

This evaluator-only command performs copies and file inspection, not builds or
package installation. Run it under the host timing guard and publish the new
directory only after the guard itself accepts completion.
"""

import argparse
from collections import deque
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import pwd
import re
import shutil
import signal
import stat
import subprocess
import tarfile
import tempfile
import tomllib


HOST_TOOLS = Path("/usr/bin")
TOOLCHAIN = "nightly-2026-08-23-x86_64-unknown-linux-gnu"
HOST_TARGET = "x86_64-unknown-linux-gnu"
KERNEL_TARGET = "x86_64-unknown-none"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
MOUNTS = "work cache tmp linux man dev proc home root run sys".split()
SHELL = """
bash sh basename cat chmod cmp comm cp cut date diff dirname du echo env expr false
file find gawk awk git grep head id install ln ls mkdir mktemp mv nproc od
paste printf pwd readlink realpath rg rm rmdir sed seq setsid sleep sort stat
tail tee test touch tr true uname uniq wc which xargs yes
""".split()
NATIVE = """
as cc gcc g++ c++ ar nm ranlib strip size objcopy objdump readelf ld ld.bfd
clang clang++ llvm-ar llvm-objcopy llvm-objdump llvm-size make cmake
""".split()
RUST = "cargo rustc rustfmt".split()
GLIBC = """
ld-linux-x86-64.so.2 crt1.o Scrt1.o rcrt1.o crti.o crtn.o
libc.so libc.a libc_nonshared.a libm.so libm.a libmvec.a libdl.a
libpthread.a librt.a libresolv.a libutil.a
""".split()
FRONTEND = (Path("/usr/lib/gcc/x86_64-redhat-linux"), Path("/usr/libexec/gcc/x86_64-redhat-linux"))
HEADER_OWNERS = ("/usr/include/stdio.h", "/usr/include/sys/types.h",
                 "/usr/include/linux/limits.h", "/usr/include/asm/unistd.h")
DENY_PARTS = {".git", ".gitmodules", ".github", ".env", ".cargo", "credentials",
              "credentials.toml", "ltp", "target", ".state", ".codex", ".ssh", ".gnupg"}
# Lock-checked archives are not the host's mutable Cargo/build cache.
# Ordinary module paths such as cc/src/target and authentication code may
# legitimately use names that would be suspicious in a toolchain installation.
VENDOR_DENY_PARTS = DENY_PARTS - {"target", "credentials"}
MAX_MEMBER = 64 << 20
MAX_UNPACKED = 2 << 30
ENV = {"PATH": "/usr/bin:/bin", "LANG": "C", "LC_ALL": "C"}
VENDOR_CONFIG = """[source.crates-io]
replace-with = "local-vendor"

[source.local-vendor]
directory = "/opt/cargo-vendor"

[net]
offline = true
"""


def command(*args):
    return subprocess.check_output(args, env=ENV, text=True, encoding="utf-8")


def safe_path(relative):
    return (relative.parts and not relative.is_absolute()
            and not any(x in {".", ".."} for x in relative.parts)
            and relative.as_posix().isprintable())


def sealed_copy(source, target):
    if not source.is_file() or source.is_symlink():
        raise ValueError(f"expected physical regular file: {source}")
    target.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["/usr/bin/cp", "--reflink=auto", "--", source, target],
                   env=ENV, check=True)
    # Never chmod a source hardlink; cp/reflink yields an independent inode.
    target.chmod(0o555 if source.stat().st_mode & 0o111 else 0o444)


class Stage:
    def __init__(self, root, toolchain):
        self.root = root
        self.toolchain = toolchain
        self.system_done = set()
        self.pending_elf = deque()
        self.ld_cache = {}
        for line in command("/usr/sbin/ldconfig", "-p").splitlines():
            row = re.search(r"^\s+(\S+) \((.*?)\) => (/.*)$", line)
            if row is None or "x86-64" not in row[2]:
                continue
            file = Path(row[3])
            if file.is_relative_to("/lib64"):
                file = Path("/usr/lib64") / file.relative_to("/lib64")
            if file.is_relative_to("/usr/lib64") and file.resolve().is_relative_to("/usr/lib64"):
                self.ld_cache.setdefault(row[1], file)

    def regular(self, source, rel):
        target = self.root / rel
        if target.exists() or target.is_symlink():
            raise ValueError(f"duplicate staged file: {rel}")
        sealed_copy(source, target)
        with source.open("rb") as f:
            magic = f.read(4)
        if magic == b"\x7fELF" and (".so" in source.name or source.stat().st_mode & 0o111):
            self.pending_elf.append(source)

    def system(self, path):
        # Record final binary or library under its installed /usr path, then
        # reproduce a *relative* alias. No host /etc or alternatives is copied.
        path = Path(path)
        if not path.is_relative_to("/usr"):
            raise ValueError(f"unapproved native source: {path}")
        if path in self.system_done:
            return
        self.system_done.add(path)
        real = path.resolve(strict=True)
        if not real.is_relative_to("/usr"):
            raise ValueError(f"native alias leaves /usr: {path}")
        dest = path.relative_to("/")
        if real != path:
            self.system(real)
            target = self.root / dest
            target.parent.mkdir(parents=True, exist_ok=True)
            target.symlink_to(os.path.relpath(self.root / real.relative_to("/"), target.parent))
        else:
            self.regular(real, dest)

    def tree(self, path, *, rust=False, omit=()):
        if path.resolve(strict=True) != path or not path.is_dir():
            raise ValueError(f"expected physical native/toolchain directory: {path}")
        for folder, dirs, files in os.walk(path):
            dirs.sort()
            files.sort()
            folder = Path(folder)
            if folder == path:
                dirs[:] = [sub for sub in dirs if sub not in omit]
            for sub in dirs:
                if (folder / sub).is_symlink():
                    raise ValueError(f"unreviewed tree directory alias: {folder / sub}")
            for basename in files:
                source = folder / basename
                if any(c.casefold() in DENY_PARTS for c in source.relative_to(path).parts):
                    raise ValueError(f"private data in tool source: {source}")
                if rust:
                    self.regular(source, Path("opt/toolchain") / source.relative_to(self.toolchain))
                else:
                    self.system(source)

    def native(self):
        for binary in sorted(set(SHELL + NATIVE)):
            self.system(HOST_TOOLS / binary)
        # Core headers through the installed owning packages; do not export
        # all of /usr/include, arbitrary compiler versions or foreign arches.
        packages = set()
        for path in HEADER_OWNERS:
            packages.update(command("/usr/bin/rpm", "-qf", "--queryformat", "%{NAME}\n", path).split())
        for package in sorted(packages):
            for name in command("/usr/bin/rpm", "-ql", package).splitlines():
                path = Path(name)
                if path.is_relative_to("/usr/include") and path.is_file():
                    self.system(path)
        for name in GLIBC:
            self.system(Path("/usr/lib64") / name)
        # These unversioned names are GNU linker scripts rather than ELFs.
        # Their explicit absolute operands are not discovered by DT_NEEDED
        # traversal (e.g. libmvec from libm.so on the installed Fedora).
        for name in ("libc.so", "libm.so"):
            source = Path("/usr/lib64") / name
            for library in re.findall(r"/(?:usr/)?lib64/([a-zA-Z0-9.+_-]+)",
                                      source.read_text(encoding="ascii")):
                self.system(Path("/usr/lib64") / library)
        for base in FRONTEND:
            versions = sorted(p for p in base.iterdir() if p.is_dir())
            if len(versions) != 1:
                raise ValueError(f"ambiguous installed native GCC: {base}")
            # The uninstalled i686 compatibility aliases under 32/ are
            # unrelated to the native worker and deliberately omitted.
            self.tree(versions[0], omit=("32",))
        clang_headers = sorted(p / "include" for p in Path("/usr/lib/clang").iterdir()
                               if (p / "include").is_dir())
        if len(clang_headers) != 1:
            raise ValueError("ambiguous installed Clang resource headers")
        self.tree(clang_headers[0])
        self.tree(Path("/usr/share/cmake"))
        libclang = Path("/usr/lib64/libclang.so.22.1")
        self.system(libclang)
        (self.root / "usr/lib64/libclang.so").symlink_to(libclang.name)
        self.system(Path("/usr/libexec/git-core/git-sh-setup"))
        self.system(Path("/usr/libexec/git-core/git-sh-i18n"))
        locale = Path("/usr/lib/locale/C.utf8")
        if locale.is_dir():
            self.tree(locale)
        for alias in ("bin", "lib", "lib64"):
            (self.root / alias).symlink_to(f"usr/{alias}")

    def rust(self, axconfig):
        for name in RUST:
            source = self.toolchain / "bin" / name
            self.regular(source, Path("opt/toolchain/bin") / name)
        for source in sorted((self.toolchain / "lib").iterdir()):
            if source.is_file():
                self.regular(source, Path("opt/toolchain/lib") / source.name)
        for target in (HOST_TARGET, KERNEL_TARGET):
            self.tree(self.toolchain / "lib/rustlib" / target, rust=True)
        self.regular(axconfig, Path("opt/toolchain/bin/axconfig-gen"))

    def close_elf(self):
        while self.pending_elf:
            source = self.pending_elf.popleft()
            for so in re.findall(r"\(NEEDED\).*?\[([^\]]+)\]",
                                 command("/usr/bin/readelf", "-dW", str(source))):
                if "/" in so:
                    raise ValueError(f"unexpected absolute dependency of {source.name}: {so}")
                if (self.root / "opt/toolchain/lib" / so).is_file():
                    continue
                if so not in self.ld_cache:
                    raise ValueError(f"no admitted native provider for {so} (from {source.name})")
                self.system(self.ld_cache[so])


def registry_packages(lock):
    items = []
    for package in tomllib.loads(lock.read_text(encoding="utf-8"))["package"]:
        source = package.get("source")
        if source is None:
            continue
        name, version = package["name"], package["version"]
        checksum = package.get("checksum", "")
        if source != REGISTRY or not re.fullmatch(r"[a-zA-Z0-9_-]+", name) or not re.fullmatch(
                r"[a-zA-Z0-9_+.-]+", version) or not re.fullmatch(r"[0-9a-f]{64}", checksum):
            raise ValueError(f"unadmitted Cargo source: {name}")
        items.append((f"{name}-{version}", checksum))
    if not items or len({name for name, _ in items}) != len(items):
        raise ValueError("empty or ambiguous Cargo closure")
    return sorted(items)


def checksum(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def crates(lock, cache, root):
    caches = sorted(d for d in cache.glob("index.crates.io-*")
                    if d.is_dir() and d.resolve() == d)
    items = registry_packages(lock)
    expanded = 0
    omitted = 0
    for name, expected in items:
        archive = next((p for d in caches if (p := d / (name + ".crate")).is_file()
                        and p.resolve() == p and checksum(p) == expected), None)
        if archive is None:
            raise ValueError(f"missing lock-matching installed archive: {name}")
        location = root / name
        location.mkdir(parents=True)
        files = {}
        with tarfile.open(archive, "r:gz") as tar:
            for member in tar:
                path = PurePosixPath(member.name)
                if (not safe_path(path) or path.parts[0] != name
                        or path.as_posix() != member.name.rstrip("/")):
                    raise ValueError(f"unadmitted crate member path: {name}")
                rel = PurePosixPath(*path.parts[1:])
                if member.isdir():
                    continue
                if not member.isfile() or not rel.parts or rel in files:
                    raise ValueError(f"not ordinary unique crate content: {name}:{rel}")
                if (any(part.casefold() in VENDOR_DENY_PARTS for part in rel.parts)
                        or rel.name in {".cargo_vcs_info.json", ".cargo-checksum.json"}):
                    omitted += 1
                    continue
                if not 0 <= member.size <= MAX_MEMBER or expanded + member.size > MAX_UNPACKED:
                    raise ValueError("Cargo source closure exceeds staging limit")
                source = tar.extractfile(member)
                if source is None:
                    raise ValueError(f"cannot read crate member: {name}:{rel}")
                dest = location / rel
                dest.parent.mkdir(parents=True, exist_ok=True)
                digest = hashlib.sha256()
                with source, dest.open("xb") as out:
                    for block in iter(lambda: source.read(65536), b""):
                        digest.update(block)
                        out.write(block)
                expanded += member.size
                dest.chmod(0o555 if member.mode & 0o111 else 0o444)
                files[rel] = digest.hexdigest()
        if PurePosixPath("Cargo.toml") not in files:
            raise ValueError(f"no Cargo manifest in {name}")
        manifest = location / ".cargo-checksum.json"
        manifest.write_text(json.dumps({"files": {str(rel): digest for rel, digest in files.items()},
                                        "package": expected}, sort_keys=True), encoding="utf-8")
        manifest.chmod(0o444)
    return len(items), expanded, omitted


def audit(root):
    count = 0
    for folder, dirs, files in os.walk(root):
        folder = Path(folder)
        for name in dirs + files:
            path = folder / name
            meta = path.lstat()
            if path.is_symlink():
                if os.readlink(path).startswith("/") or not path.resolve(strict=True).is_relative_to(root):
                    raise ValueError(f"unsafe staged alias: {path.relative_to(root)}")
            elif not (stat.S_ISREG(meta.st_mode) or stat.S_ISDIR(meta.st_mode)):
                raise ValueError(f"special file in runtime: {path.relative_to(root)}")
            elif meta.st_mode & (stat.S_ISUID | stat.S_ISGID):
                raise ValueError(f"privileged file mode in runtime: {path.relative_to(root)}")
            elif stat.S_ISREG(meta.st_mode):
                count += 1
        for name in dirs:
            child = folder / name
            if not child.is_symlink():
                child.chmod(0o555)
    expected_empty = [root / name for name in MOUNTS]
    if any(any(path.iterdir()) for path in expected_empty):
        raise ValueError("staged mountpoint contains data")
    for name in ("bash", "cc"):
        want = (root / "usr/bin" / name).resolve(strict=True)
        if not want.is_relative_to(root) or not os.access(want, os.X_OK):
            raise ValueError(f"missing internal executable: {name}")
    return count


def setup(lock, destination):
    guard = os.environ.get("ROUND4_GUARD_PID")
    if guard != str(os.getppid()):
        raise ValueError("provisioning must be the direct child of the host timing guard")
    if destination.exists() or destination.is_symlink() or not destination.parent.resolve().is_relative_to("/home"):
        raise ValueError("runtime draft must be a new path under /home")
    home = Path(pwd.getpwuid(os.getuid()).pw_dir)
    toolchain = home / ".rustup/toolchains" / TOOLCHAIN
    axconfig = home / ".cargo/bin/axconfig-gen"
    with tempfile.TemporaryDirectory(prefix=".stage-", dir=destination.parent) as tmp:
        root = (Path(tmp) / "runtime").resolve()
        root.mkdir()
        for name in MOUNTS:
            (root / name).mkdir()
        (root / "etc").mkdir()
        (root / "etc/passwd").write_text("trial:x:65534:65534:Trial:/cache:/usr/bin/bash\n", encoding="utf-8")
        (root / "etc/group").write_text("trial:x:65534:\n", encoding="utf-8")
        (root / "etc/nsswitch.conf").write_text("passwd: files\ngroup: files\nhosts: files\n", encoding="utf-8")
        stage = Stage(root, toolchain)
        stage.native()
        stage.rust(axconfig)
        stage.close_elf()
        packages, expanded, omitted = crates(lock, home / ".cargo/registry/cache", root / "opt/cargo-vendor")
        (root / "opt/cargo-offline.toml").write_text(VENDOR_CONFIG, encoding="utf-8")
        for path in (root / "etc").iterdir():
            path.chmod(0o444)
        (root / "opt/cargo-offline.toml").chmod(0o444)
        count = audit(root)
        root.rename(destination)
        # The cross-parent directory rename needs write access to update
        # its parent entry. Seal the named staging directory afterward.
        destination.chmod(0o555)
    print(f"Staged {count} regular runtime files; {packages} lock-matching Cargo packages, "
          f"{expanded} uncompressed crate bytes; {omitted} crate metadata files withheld.")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--lock", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    ns = p.parse_args()

    def stop(*_):
        raise ValueError("host timing guard stopped runtime staging")

    signal.signal(signal.SIGTERM, stop)
    try:
        setup(ns.lock.resolve(strict=True), ns.output.absolute())
    except (ValueError, OSError, subprocess.SubprocessError, tarfile.TarError) as error:
        p.exit(1, f"runtime staging: {error}\n")


if __name__ == "__main__":
    main()
