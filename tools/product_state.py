"""Product artifact layout, disk storage policy, locking and cache validity."""

from __future__ import annotations

import fcntl
import glob as glob_module
import hashlib
import os
import re
import stat
from contextlib import contextmanager, ExitStack
from dataclasses import dataclass
from functools import wraps
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-none"
PLATFORM = "x86-pc"
MEMORY_RE = re.compile(r"([1-9][0-9]*)([KMG])", re.IGNORECASE)


class ProductError(RuntimeError):
    """Raised for an invalid or failed product operation."""


def state_root() -> Path:
    configured = os.environ.get("THEKERNEL_STATE_DIR", "").strip()
    # Product artifacts are intentionally outside the checkout.  Apart from
    # keeping the tree clean, this keeps all large, regenerable targets on the
    # host filesystem rather than a transient mount.
    state = (
        Path(configured).expanduser()
        if configured
        else Path.home() / ".cache" / "thekernel-targets"
    )
    if not state.is_absolute():
        state = REPO_ROOT / state
    state = state.resolve()
    validate_storage(state)
    return state


def validate_storage(path: Path) -> None:
    resolved = path.expanduser().resolve()
    mounts = []
    for line in Path("/proc/self/mountinfo").read_text().splitlines():
        fields = line.split()
        mount = Path(fields[4].replace(r"\040", " "))
        if resolved == mount or mount in resolved.parents:
            mounts.append((len(mount.parts), fields[fields.index("-") + 1]))
    tmpfs = bool(mounts and max(mounts)[1] in {"tmpfs", "ramfs"})
    if tmpfs or any(resolved == base or base in resolved.parents for base in (Path("/tmp"), Path("/dev/shm"))):
        raise ProductError(f"artifacts must be stored on disk, outside tmpfs: {resolved}")


@contextmanager
def state_lock(name: str, *, shared: bool = False, blocking: bool = True, root: Path | None = None):
    directory = (root if root is not None else state_root()) / "locks"
    directory.mkdir(parents=True, exist_ok=True)
    with (directory / f"{name}.lock").open("a+") as handle:
        operation = fcntl.LOCK_SH if shared else fcntl.LOCK_EX
        try:
            fcntl.flock(handle, operation | (0 if blocking else fcntl.LOCK_NB))
        except BlockingIOError as error:
            raise ProductError(f"state lock {name} is active; wait for its current operation to finish") from error
        try:
            yield
        finally:
            fcntl.flock(handle, fcntl.LOCK_UN)


def serialized_build(function):
    @wraps(function)
    def locked(*args, **kwargs):
        with state_lock("build", root=args[0].root):
            return function(*args, **kwargs)
    return locked


def isolated_run(function):
    @wraps(function)
    def locked(artifacts, spec):
        with ExitStack() as stack:
            stack.enter_context(state_lock("build", shared=True, root=artifacts.root))
            if spec.workdir is not None:
                path = str(spec.workdir.expanduser().resolve())
                key = hashlib.sha256(path.encode()).hexdigest()[:24]
                stack.enter_context(state_lock(f"run-{key}", blocking=False, root=artifacts.root))
            validate_artifact_config(artifacts, spec.rootfs, spec.rootfs_transport)
            return function(artifacts, spec)
    return locked


@dataclass(frozen=True)
class Variant:
    memory: str
    asid_fast_switch: bool = False
    rseq_slice_extension: bool = False
    m5_candidate: bool = False
    io_submit_batch: bool = False
    io_notify_fastpath: bool = False
    # Builds the Intel i225/i226 (igc) driver into the product kernel.  It is a
    # separate variant because the product's static NIC type is `virtio-net`
    # and one non-`dyn` build cannot be both; the flag exists so the driver can
    # be built, booted on a machine that has no such part, and seen to reject
    # it -- the only automated run this workstream has.
    net_igc: bool = False
    net_rtl8125: bool = False
    net_rtl8168: bool = False
    usb_dbc: bool = False

    @property
    def memory_bytes(self) -> int:
        match = MEMORY_RE.fullmatch(self.memory)
        assert match is not None
        value = int(match.group(1))
        shift = {"K": 10, "M": 20, "G": 30}[match.group(2).upper()]
        return value << shift

    @property
    def name(self) -> str:
        suffix = "-asid-fast-switch" if self.asid_fast_switch else ""
        if self.rseq_slice_extension:
            suffix += "-rseq-slice-extension"
        if self.m5_candidate:
            suffix += "-m5-candidate"
        if self.io_submit_batch:
            suffix += "-io-submit-batch"
        if self.io_notify_fastpath:
            suffix += "-io-notify-fastpath"
        if self.net_igc:
            suffix += "-net-igc"
        if self.net_rtl8125:
            suffix += "-net-rtl8125"
        if self.net_rtl8168:
            suffix += "-net-rtl8168"
        if self.usb_dbc:
            suffix += "-usb-dbc"
        return f"mem{self.memory.lower()}{suffix}"


@dataclass(frozen=True)
class MachineProfile:
    """One machine profile a product image can be built for.

    A profile fixes the machine facts the kernel needs at compile time: which
    configuration file to generate from, how many per-CPU slots the image must
    preallocate, and how many QEMU CPUs a run may request.  Everything the
    firmware can answer instead (installed RAM, the CPUs that actually exist,
    the PCI ECAM base) is deliberately *not* here.
    """

    name: str
    config: str
    max_cpus: int


Q35_UEFI_PROFILE = MachineProfile(
    name="q35-uefi",
    config="config/x86_64/q35-uefi.toml",
    # One product ELF has four preallocated slots; QEMU's `-smp` chooses how
    # many of them come online for an UP or SMP4 run.
    max_cpus=4,
)

# A real machine needs more slots than a QEMU smoke test: the i3-N305 has eight
# E-cores and no SMT, so a four-slot image can never bring the whole machine up.
N305_PROFILE = MachineProfile(
    name="n305",
    config="config/x86_64/n305.toml",
    max_cpus=8,
)

MACHINE_PROFILES = {profile.name: profile for profile in (Q35_UEFI_PROFILE, N305_PROFILE)}


def machine_profile(name: str) -> MachineProfile:
    try:
        return MACHINE_PROFILES[name]
    except KeyError:
        raise ProductError(
            f"unknown machine profile {name!r}; expected one of "
            f"{', '.join(sorted(MACHINE_PROFILES))}"
        ) from None


@dataclass(frozen=True)
class Artifacts:
    root: Path
    variant: Variant
    profile: str = "system"
    machine: MachineProfile = Q35_UEFI_PROFILE

    @property
    def output_dir(self) -> Path:
        return self.root / "out" / "x86_64" / self.machine.name / self.profile / self.variant.name

    @property
    def cargo_target_dir(self) -> Path:
        return (self.root / "target" / "thekernel" / "x86_64" / self.machine.name
                / self.profile / self.variant.name)

    @property
    def config_path(self) -> Path:
        return self.cargo_target_dir / "config" / "axconfig.toml"

    @property
    def linker_script(self) -> Path:
        return self.cargo_target_dir / TARGET / "release" / f"linker_{PLATFORM}.lds"

    @property
    def cargo_elf(self) -> Path:
        return self.cargo_target_dir / TARGET / "release" / "thekernel"

    @property
    def kernel(self) -> Path:
        return self.output_dir / "kernel-x86_64"

    @property
    def esp(self) -> Path:
        return self.output_dir / "kernel-x86_64.esp"

    @property
    def drive_esp(self) -> Path:
        """UEFI ESP for a rootfs supplied exclusively as virtio-blk."""

        return self.output_dir / "kernel-x86_64-drive.esp"

    def esp_for_rootfs_transport(self, rootfs_transport: str) -> Path:
        if rootfs_transport == "module":
            return self.esp
        if rootfs_transport == "drive":
            return self.drive_esp
        raise ProductError(f"unsupported product rootfs transport: {rootfs_transport}")

    @property
    def rootfs(self) -> Path:
        payload = selected_tool_payload()
        # A tool payload changes what the image contains, so it must not share
        # the baseline image: the kernel embeds this file, and a payload image
        # replacing the default one would silently change an unrelated suite.
        name = "rootfs-x86.img" if payload == "none" else f"rootfs-x86-{payload}.img"
        return self.root / "out" / "rootfs" / "x86" / name


def effective_backtrace(artifacts: Artifacts) -> str:
    # N305 bring-up has no early UART; panic must retain frame addresses for
    # symbolization against the corresponding unstripped ELF. Explicit user
    # overrides still apply, including disabling it for a measurement run.
    return os.environ.get("AX_BACKTRACE") or ("y" if artifacts.machine.name == "n305" else "n")


def artifact_config_stamp(artifacts: Artifacts, transport: str) -> Path:
    return artifacts.esp_for_rootfs_transport(transport).with_suffix(".config-stamp")


def artifact_input_key(artifacts: Artifacts, rootfs: Path | None, transport: str) -> str:
    digest = hashlib.sha256()
    grub = "grub.cfg" if transport == "module" else "grub-drive.cfg"
    for relative in ("config/kernel.toml", artifacts.machine.config, "rust-toolchain.toml",
                     "tools/build/build-x86-uefi-esp.sh", f"config/x86_64/{grub}"):
        content = (REPO_ROOT / relative).read_bytes()
        digest.update(len(content).to_bytes(8, "little"))
        digest.update(content)
    image = (rootfs or artifacts.rootfs).resolve()
    digest.update(repr((artifacts.variant, artifacts.profile, artifacts.machine.name, transport,
                        str(image))).encode())
    with image.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    settings = (os.environ.get("AX_LOG") or "info", effective_backtrace(artifacts),
                os.environ.get("RUSTFLAGS", "").strip())
    digest.update(repr(settings).encode())
    return digest.hexdigest()


def artifact_config_key(artifacts: Artifacts, rootfs: Path | None, transport: str) -> str:
    digest = hashlib.sha256(artifact_input_key(artifacts, rootfs, transport).encode())
    # The standalone kernel is shared by module/drive boot variants. A rebuild
    # of one must invalidate the other's older embedded kernel, even if its
    # configuration and rootfs did not change.
    for path in (artifacts.kernel, artifacts.esp_for_rootfs_transport(transport)):
        digest.update(path.stat().st_size.to_bytes(8, "little"))
        with path.open("rb") as source:
            for chunk in iter(lambda: source.read(1024 * 1024), b""):
                digest.update(chunk)
    return digest.hexdigest()


def validate_artifact_config(artifacts: Artifacts, rootfs: Path | None, transport: str) -> None:
    image = (rootfs or artifacts.rootfs).resolve()
    if image == artifacts.rootfs.resolve():
        try:
            current_tests = (
                rootfs_stamp_path(artifacts).read_text().strip()
                == rootfs_image_fingerprint(artifacts, selected_tool_payload())
            )
        except OSError:
            current_tests = False
        if not current_tests:
            raise ProductError("guest test sources or rootfs build inputs changed; rebuild before running")
    stamp = artifact_config_stamp(artifacts, transport)
    try:
        matches = stamp.read_text().strip() == artifact_config_key(artifacts, rootfs, transport)
    except OSError:
        matches = False
    if not matches:
        raise ProductError("artifact configuration or rootfs changed; rebuild before running")


# Inputs common to every rootfs image. Hash the producers as well as the files
# they stage: editing a pin or changing how a tree is built must invalidate an
# image even while the previous staged tree is still on disk.
ROOTFS_INPUT_FILES = (
    "LICENSE",
    "NOTICE",
    "tools/build/build-rootfs.sh",
    "tools/build/lib/fetch-source.sh",
    "tools/build/create-rootfs-image.sh",
    "tools/build/stage-rootfs-firmware.sh",
    "tools/build/stage-intel-bt-firmware.sh",
    "tools/build/build-iwx-firmware-payload.sh",
    "tools/hardware/n305-dhcp.script",
    "tests/guest/shell-init.sh",
    "tests/guest/bluetooth-bluez-smoke.sh",
    "tests/guest/system-init.c",
)
ROOTFS_INPUT_GLOBS = (
    "tests/rootfs/busybox-*.config",
    "tests/guest/tools/*.c",
    "tests/guest/tools/*.h",
    "tests/guest/portable/*.c",
    "tests/guest/errno_priority_fixture.h",
    "abi/linux-x86_64/errno_fixture.h",
    "tests/guest/apps/*.sh",
    "tests/guest/apps/*.py",
)
# Explicit compiler/include overrides, not cache locations or verbosity.
ROOTFS_INPUT_ENV = (
    "THEKERNEL_X86_CROSS_COMPILE",
    "THEKERNEL_MUSL_ROOT",
    "THEKERNEL_MUSL_LINUX_UAPI_INCLUDE",
    "THEKERNEL_MUSL_LINUX_ARCH_INCLUDE",
    "PKG_CONFIG_PATH",
    "PKG_CONFIG_LIBDIR",
    "PKG_CONFIG_SYSROOT_DIR",
)

# Each --toolchain selection has its own image and adds only its own producer
# dependencies to the common rootfs recipe. Nonempty selections also use
# build-guest-tools.sh, which contains the TCC producer and dispatches the rest.
ROOTFS_PAYLOAD_FILES = {
    "none": (),
    "tcc": (),
    "nested": (
        "tools/build/build-nested-payload.sh",
        "tools/build/lib/musl-host-compiler.sh",
        "tools/nested/alpine/build-initramfs.sh",
        "tools/nested/hello/boot.S",
        "tools/nested/hello/build.sh",
        "tools/nested/hello/entry64.S",
        "tools/nested/hello/hello.c",
        "tools/nested/hello/kernel64.ld",
        "tools/nested/hello/linker.ld",
        "tools/nested/hello/multiboot.h",
    ),
    "glibc": ("tools/build/build-glibc-payload.sh", "tools/build/lib/fedora44-rpm.sh"),
    "gcc": (
        "tools/build/build-glibc-payload.sh",
        "tools/build/build-gcc-payload.sh",
        "tools/build/lib/fedora44-rpm.sh",
    ),
    "inspect": (
        "tools/build/build-inspect-payload.sh",
        "config/inspect-apks.lock",
        "tests/guest/inspect-tools.sh",
        "tests/guest/block-gpt-tools.sh",
        "tests/guest/block-partition-mkfs-smoke.sh",
        "tests/guest/container-namespace.sh",
    ),
    "containers": (
        "tools/build/build-containers-payload.sh",
        "tools/build/install-container-filecaps.py",
        "config/containers-apks.lock",
        "tests/guest/container-bwrap.sh",
        "tests/guest/container-crun.sh",
        "tests/guest/container-podman.sh",
        "tests/guest/container-namespace.sh",
    ),
    "debug": (
        "tools/build/build-debug-payload.sh",
        "tools/build/build-power-payload.sh",
        "config/guest-debug-apk-pins.tsv",
        "config/guest-power-apk-pins.tsv",
        "tests/guest/power-tools.sh",
        "tests/guest/debugger/basic.gdb",
        "tests/guest/debugger/debug-target.c",
        "tests/guest/debugger/threads-target.c",
        "tests/guest/debugger/threads.gdb",
        "tests/guest/debugger/trace-target.c",
        "tests/guest/debugger/watch-target.c",
        "tests/guest/debugger/watch.gdb",
    ),
    "acpica": ("tools/build/build-acpica-payload.sh",),
    "wireless": ("tools/build/build-wireless-payload.sh", "config/guest-wireless-apk-pins.tsv"),
    "bluez": ("tools/build/build-bluez-payload.sh", "config/guest-bluez-apk-pins.tsv"),
}
TOOL_PAYLOADS = tuple(ROOTFS_PAYLOAD_FILES)


def selected_tool_payload(requested: str | None = None) -> str:
    """The guest tool payload this process is building for.

    `requested` is the parsed `--toolchain` value; it takes precedence over
    THEKERNEL_TOOLCHAIN so the flag is never silently discarded by an exported
    environment variable.  Callers without the flag pass nothing and inherit
    the environment.
    """

    payload = (requested or os.environ.get("THEKERNEL_TOOLCHAIN", "")).strip() or "none"
    if payload not in TOOL_PAYLOADS:
        raise ProductError(
            f"unknown guest tool payload {payload!r}; expected one of "
            f"{', '.join(TOOL_PAYLOADS)}"
        )
    return payload


def rootfs_image_bytes(payload: str) -> int:
    """Image size for a payload.

    These are allocations, not measurements. The baseline is 160 MiB:
    the merged static test corpus leaves fewer free blocks than the root reserve
    in a 128 MiB image, preventing non-root Linux oracle fixtures from writing. Payload sizes include room for their staged build trees.
    """

    # `glibc` stages a loader, a shared libc and one dynamic binary: about
    # 3.5 MiB of content.  160 MiB is deliberate headroom, not a measurement:
    # it matches the `tcc` size class, so adding the payload never makes the
    # image the reason a build or a case fails.
    #
    # `gcc` stages 81 MiB of toolchain on top of a baseline measured at 48.2 MiB
    # used, so it reuses the nested payload's 224 MiB rather than adding a size
    # class; 160 MiB would leave under 30 MiB free, which is not enough room for
    # a compile's intermediate files.
    size_mb = {"none": 160, "tcc": 160, "nested": 224, "glibc": 160,
               "gcc": 224, "inspect": 192, "containers": 384, "debug": 224,
               "acpica": 160, "bluez": 160,
               "wireless": 160}[payload]
    # Intel firmware is decompressed into the offline rootfs.  The Fedora
    # linux-firmware package contains many families, so reserve the same
    # 224-MiB class as the compiler payload when it is explicitly selected.
    if os.environ.get("THEKERNEL_INTEL_BT_FIRMWARE_DIR"):
        size_mb = max(size_mb, 224)
    return size_mb * 1024 * 1024



def rootfs_stamp_path(artifacts: Artifacts) -> Path:
    return artifacts.rootfs.with_name(artifacts.rootfs.name + ".stamp")


def rootfs_image_fingerprint(artifacts: Artifacts, payload: str) -> str:
    """The rootfs producer inputs and staged data embedded in the image."""

    return f"{rootfs_fingerprint(payload)}:{guest_tools_fingerprint(artifacts.root, payload)}"


def guest_tools_dir(root: Path, payload: str) -> Path:
    """Where build-guest-tools.sh stages `payload` under the state root."""

    return Path(root) / "guest-tools" / payload


def _hash_part(digest, value: bytes) -> None:
    digest.update(len(value).to_bytes(8, "little"))
    digest.update(value)


def _hash_file(digest, path: Path) -> None:
    with path.open("rb") as source:
        digest.update(os.fstat(source.fileno()).st_size.to_bytes(8, "little"))
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)


def _staged_tree_fingerprint(directory: Path) -> str:
    """Hash what cp -a and mke2fs carry into the image, excluding normalized times."""

    if not directory.is_dir():
        return "absent"
    # build-rootfs.sh follows the top-level payload path, but not links inside.
    directory = directory.resolve()
    digest = hashlib.sha256()
    keep_owners = os.environ.get("THEKERNEL_ROOTFS_OWNER_MODE") == "preserve"
    hardlinks = {}
    for path in (directory, *sorted(directory.rglob("*"))):
        relative = os.fsencode(path.relative_to(directory).as_posix())
        metadata = path.lstat()
        _hash_part(digest, relative)
        digest.update(metadata.st_mode.to_bytes(4, "little"))
        if keep_owners:
            digest.update(metadata.st_uid.to_bytes(4, "little"))
            digest.update(metadata.st_gid.to_bytes(4, "little"))
        if not stat.S_ISDIR(metadata.st_mode) and metadata.st_nlink > 1:
            first = hardlinks.setdefault((metadata.st_dev, metadata.st_ino), relative)
            if first != relative:
                digest.update(b"link")
                _hash_part(digest, first)
                continue
        if stat.S_ISLNK(metadata.st_mode):
            _hash_part(digest, os.fsencode(os.readlink(path)))
        elif stat.S_ISREG(metadata.st_mode):
            _hash_file(digest, path)
        elif stat.S_ISBLK(metadata.st_mode) or stat.S_ISCHR(metadata.st_mode):
            digest.update(metadata.st_rdev.to_bytes(8, "little"))
    return digest.hexdigest()


def guest_tools_fingerprint(root: Path, payload: str) -> str:
    """Identify the staged guest trees actually embedded by this selection."""

    if payload == "none":
        return "absent"
    main = _staged_tree_fingerprint(guest_tools_dir(root, payload))
    if payload == "debug":
        power = _staged_tree_fingerprint(guest_tools_dir(root, "power"))
        return hashlib.sha256(f"{power}:{main}".encode()).hexdigest()
    return main


def rootfs_fingerprint(payload: str | None = None) -> str:
    payload = selected_tool_payload(payload)
    digest = hashlib.sha256()
    files = ROOTFS_INPUT_FILES + ROOTFS_PAYLOAD_FILES[payload]
    if payload != "none":
        files += ("tools/build/build-guest-tools.sh",)
    inputs = [REPO_ROOT / relative for relative in files]
    for pattern in ROOTFS_INPUT_GLOBS:
        inputs.extend(
            path for match in sorted(glob_module.glob(str(REPO_ROOT / pattern)))
            if (path := Path(match)).is_file()
        )
    for path in inputs:
        _hash_part(digest, os.fsencode(path.relative_to(REPO_ROOT).as_posix()))
        digest.update(stat.S_IMODE(path.stat().st_mode).to_bytes(4, "little"))
        _hash_file(digest, path)

    owner_mode = os.environ.get("THEKERNEL_ROOTFS_OWNER_MODE") or "root"
    settings = (payload, rootfs_image_bytes(payload), owner_mode,
                os.environ.get("SOURCE_DATE_EPOCH") or "1704067200",
                os.environ.get("THEKERNEL_ROOTFS_DIAGNOSTICS") == "1",
                os.environ.get("THEKERNEL_USE_LOCAL_MUSL") == "1")
    _hash_part(digest, repr(settings).encode())
    if owner_mode == "preserve":
        _hash_part(digest, f"{os.geteuid()}:{os.getegid()}".encode())

    for name in ROOTFS_INPUT_ENV:
        _hash_part(digest, os.fsencode(os.environ.get(name, "")))
    if payload == "acpica":
        _hash_part(digest, os.fsencode(os.environ.get("THEKERNEL_ACPICA_CC") or "gcc"))
    if payload in {"nested", "tcc"}:
        _hash_part(digest, os.fsencode(os.environ.get("REALGCC") or "gcc"))
    if payload == "nested":
        for name, default in (("CC", "gcc"), ("AS", "as"), ("LD", "ld"), ("OBJCOPY", "")):
            _hash_part(digest, os.fsencode(os.environ.get(name) or default))
        qemu_tarball = os.environ.get("THEKERNEL_QEMU_TARBALL", "")
        _hash_part(digest, os.fsencode(qemu_tarball))
        if qemu_tarball:
            _hash_file(digest, Path(qemu_tarball))

    for variable, names in (
        ("THEKERNEL_RTL8168_FIRMWARE_DIR", ("rtl8168h-2.fw", "LICENSE.r8169")),
        ("THEKERNEL_IWX_FIRMWARE_DIR", (
            "iwlwifi-so-a0-gf-a0-89.ucode", "iwlwifi-so-a0-gf-a0.pnvm",
            "LICENCE.iwlwifi_firmware",
        )),
        ("THEKERNEL_I915_UC_FIRMWARE_DIR", ("adlp_guc_70.bin", "tgl_guc_70.bin", "tgl_huc.bin", "LICENSE.i915")),
        ("THEKERNEL_I915_DMC_FIRMWARE_DIR", (
            "adlp_dmc.bin", "adlp_dmc_ver2_16.bin", "adls_dmc_ver2_01.bin",
            "rkl_dmc_ver2_03.bin", "tgl_dmc_ver2_12.bin", "LICENSE.i915",
        )),
    ):
        firmware_dir = os.environ.get(variable, "")
        _hash_part(digest, os.fsencode(firmware_dir))
        if firmware_dir:
            for name in names:
                path = Path(firmware_dir) / name
                if not path.is_file():
                    raise ProductError(f"missing firmware input: {path}")
                _hash_file(digest, path)
    intel_dir = os.environ.get("THEKERNEL_INTEL_BT_FIRMWARE_DIR", "")
    _hash_part(digest, os.fsencode(intel_dir))
    if intel_dir:
        intel_license = (os.environ.get("THEKERNEL_INTEL_BT_FIRMWARE_LICENSE")
                         or "/usr/share/licenses/linux-firmware/LICENSE.intel")
        _hash_part(digest, os.fsencode(intel_license))
        source = Path(intel_dir)
        if not source.is_dir():
            raise ProductError(f"Intel Bluetooth firmware directory does not exist: {source}")
        license_path = Path(intel_license)
        if not license_path.is_file():
            raise ProductError(f"missing Intel Bluetooth firmware license: {license_path}")
        _hash_file(digest, license_path)
        files = set()
        for pattern in (
            "ibt-*.sfi", "ibt-*.sfi.xz", "ibt-*.ddc", "ibt-*.ddc.xz",
            "ibt-*.bseq", "ibt-*.bseq.xz",
        ):
            files.update(path for path in source.glob(pattern) if path.is_file())
        if not files:
            raise ProductError(f"no Intel ibt SFI/DDC files found in {source}")
        for path in sorted(files):
            _hash_part(digest, os.fsencode(path.name))
            _hash_file(digest, path)
    return digest.hexdigest()
