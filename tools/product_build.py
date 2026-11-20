"""Build the x86_64 product artifacts and run the product lint gate."""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from tools import product_state
from tools.product_state import Artifacts, MEMORY_RE, PLATFORM, REPO_ROOT, TARGET
from tools.product_state import ProductError, Variant, machine_profile


PRODUCT_FEATURE = "x86-product"
MAX_KERNEL_BYTES = 800 * 1024 * 1024
KERNEL_LOAD_PADDR = 2 * 1024 * 1024
DWARF_SECTIONS = (
    ".debug_abbrev", ".debug_addr", ".debug_aranges", ".debug_info", ".debug_line",
    ".debug_line_str", ".debug_ranges", ".debug_rnglists", ".debug_str",
    ".debug_str_offsets",
)
DWARF_REQUIRED_SECTIONS = {".debug_abbrev", ".debug_info", ".debug_line", ".debug_str"}
GIB = 1024 * 1024 * 1024
# Q35 reserves the 2--4 GiB PCI hole.  QEMU keeps this amount below 4 GiB
# and places all remaining guest RAM at the high-memory base below.
Q35_PCI_HOLE_LOW_RAM_LIMIT = 2 * GIB
Q35_HIGH_MEMORY_BASE = 4 * GIB
# Keep generated x86_64 physical-memory maps comfortably below the canonical
# 48-bit physical-address envelope while allowing a high-RAM Q35 guest.
X86_64_MAX_MEMORY_BYTES = 1 << 46


def parse_variant(args: argparse.Namespace) -> Variant:
    memory = args.memory.upper()
    if not MEMORY_RE.fullmatch(memory):
        raise ProductError(f"--memory must be a positive K/M/G size: {args.memory}")
    variant = Variant(memory=memory, asid_fast_switch=args.asid_fast_switch,
                      rseq_slice_extension=getattr(args, "rseq_slice_extension", False),
                      m5_candidate=getattr(args, "m5_candidate", False),
                      io_submit_batch=getattr(args, "io_submit_batch", False),
                      io_notify_fastpath=getattr(args, "io_notify_fastpath", False),
                      net_igc=getattr(args, "net_igc", False),
                      net_rtl8125=getattr(args, "net_rtl8125", False),
                      net_rtl8168=getattr(args, "net_rtl8168", False),
                      usb_dbc=getattr(args, "usb_dbc", False))
    if variant.memory_bytes <= KERNEL_LOAD_PADDR:
        raise ProductError("--memory must extend beyond the 2 MiB kernel load address")
    if variant.memory_bytes > X86_64_MAX_MEMORY_BYTES:
        raise ProductError(
            f"--memory must not exceed {X86_64_MAX_MEMORY_BYTES // GIB}G on x86_64"
        )
    max_cpus = machine_profile(getattr(args, "platform", "q35-uefi")).max_cpus
    if args.smp < 1 or args.smp > max_cpus:
        raise ProductError(
            f"--smp must be an integer between 1 and {max_cpus}: {args.smp}"
        )
    return variant


def artifacts_for(args: argparse.Namespace, profile: str | None = None) -> Artifacts:
    """Build the artifact layout for the selected machine profile.

    Parsers that omit `--profile` (the graphics benchmark) still carry the
    default layout, so the attribute is read defensively.
    """

    return Artifacts(
        product_state.state_root(), parse_variant(args),
        profile or getattr(args, "profile", "system"),
        machine_profile(getattr(args, "platform", "q35-uefi")),
    )


def command_env(artifacts: Artifacts) -> dict[str, str]:
    target_rustflags = (
        # Keep RustCrypto AES on its scalar backend until the kernel owns the
        # complete SIMD/XSAVE lifecycle for every task and CPU.
        "--cfg aes_force_soft "
        f"-C link-arg=-T{artifacts.linker_script} "
        "-C link-arg=-no-pie -C link-arg=-z -C link-arg=nostart-stop-gc "
        "-C force-frame-pointers -C debuginfo=2 -C strip=none"
    )
    inherited_rustflags = os.environ.get("RUSTFLAGS", "").strip()
    backtrace = product_state.effective_backtrace(artifacts)
    env = {
        **os.environ,
        "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS") or "2",
        "AX_ARCH": "x86_64",
        "AX_PLATFORM": PLATFORM,
        "AX_MODE": "release",
        # Retain useful diagnostics by default.  The kernel drains its log ring
        # to the first serial port it discovers beyond COM1 -- COM2 under QEMU,
        # where the harness captures it as `kernel.log` -- so logs stay off the
        # interactive COM1 terminal on any machine with a second port.
        "AX_LOG": os.environ.get("AX_LOG") or "info",
        "AX_BACKTRACE": backtrace,
        # axhal's linker script reserves loadable section storage only when
        # the matching runtime DWARF support is compiled into the image.
        "DWARF": "y" if backtrace == "y" else "n",
        # QEMU user networking defaults; the N305 target opts out below.
        # axnet-ng consumes optional static configuration at compile time.
        "AX_IP": "10.0.2.15",
        "AX_GW": "10.0.2.2",
        "SMOLTCP_IFACE_MAX_ADDR_COUNT": "4",
        "AX_TARGET": TARGET,
        "AX_START_BANNER": "n",
        "AX_CONFIG_PATH": str(artifacts.config_path),
        "AX_LINKER_SCRIPT_OUTPUT": str(artifacts.linker_script),
        "CARGO_TARGET_DIR": str(artifacts.cargo_target_dir),
        "RUSTFLAGS": " ".join(
            part for part in (inherited_rustflags, target_rustflags) if part
        ),
    }
    if artifacts.machine.name == "n305":
        # Hardware must not inherit Slirp's address or gateway; DHCP/manual
        # configuration owns this interface, including a no-router lease.
        env.update({"AX_IP": "", "AX_GW": ""})
    # Cargo gives this variable precedence over RUSTFLAGS, including the
    # product's required linker script. Accept custom flags via RUSTFLAGS only.
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    return env


def run_checked(argv: list[str], *, env: dict[str, str] | None = None) -> None:
    print("+", " ".join(argv), file=sys.stderr)
    try:
        completed = subprocess.run(argv, cwd=REPO_ROOT, env=env, check=False)
    except OSError as error:
        raise ProductError(f"could not execute {argv[0]}: {error}") from error
    if completed.returncode:
        raise ProductError(f"command failed ({completed.returncode}): {' '.join(argv)}")


def llvm_objcopy() -> Path:
    """Locate the rust-toolchain LLVM objcopy without a cargo-binutils shim."""

    try:
        completed = subprocess.run(
            ["rustc", "--print", "target-libdir"],
            cwd=REPO_ROOT,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
    except OSError as error:
        raise ProductError(f"could not execute rustc to locate llvm-objcopy: {error}") from error
    target_libdir = completed.stdout.strip()
    if completed.returncode or not target_libdir:
        detail = completed.stderr.strip() or f"exit status {completed.returncode}"
        raise ProductError(f"could not locate rust-toolchain llvm-objcopy: {detail}")
    objcopy = Path(target_libdir).resolve().parent / "bin" / "llvm-objcopy"
    if not objcopy.is_file():
        raise ProductError(
            f"rust-toolchain llvm-objcopy is missing: {objcopy}; "
            "ensure rust-toolchain.toml includes the llvm-tools component"
        )
    return objcopy


def generate_config(artifacts: Artifacts) -> None:
    artifacts.config_path.parent.mkdir(parents=True, exist_ok=True)
    generator = shutil.which("axconfig-gen")
    if generator is None:
        raise ProductError("axconfig-gen is required for the x86_64 product build")
    # Generate next to the target and publish only on content change: Cargo
    # tracks the config by mtime, so an identical rewrite would otherwise
    # force a full rebuild of every configuration-dependent crate.
    temp_path = artifacts.config_path.with_name(artifacts.config_path.name + ".tmp")
    run_checked(
        [
            generator,
            str(REPO_ROOT / "config" / "kernel.toml"),
            str(REPO_ROOT / artifacts.machine.config),
            "-w",
            'arch="x86_64"',
            "-w",
            # The machine profile owns the admission limit: a four-slot ELF is
            # the q35 shape, an eight-core machine needs eight.  QEMU's `-smp`
            # chooses how many of the preallocated slots come online.
            f"plat.max-cpu-num={artifacts.machine.max_cpus}",
            "-w",
            f"plat.phys-memory-size={artifacts.variant.memory_bytes}",
            "-o",
            str(temp_path),
        ]
    )
    if (
        artifacts.config_path.is_file()
        and artifacts.config_path.read_bytes() == temp_path.read_bytes()
    ):
        temp_path.unlink()
        return
    temp_path.replace(artifacts.config_path)


def embed_dwarf_sections(objcopy: Path, source: Path, output: Path,
                         output_dir: Path, env: dict[str, str]) -> None:
    """Copy linker-resolved DWARF into axhal's reserved loadable sections."""
    readelf = shutil.which("readelf")
    if readelf is None:
        raise ProductError("readelf is required to identify linked DWARF sections")
    try:
        sections = subprocess.run(
            [readelf, "-W", "-S", str(source)], env=env,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, check=False,
        )
    except OSError as error:
        raise ProductError(f"could not inspect kernel DWARF sections: {error}") from error
    if sections.returncode:
        detail = sections.stderr.strip() or f"exit status {sections.returncode}"
        raise ProductError(f"could not inspect kernel DWARF sections: {detail}")

    present = set(re.findall(
        r"^\s*\[\s*\d+\]\s+(\.debug_[A-Za-z0-9_]+)\s+",
        sections.stdout,
        re.MULTILINE,
    ))
    missing = DWARF_REQUIRED_SECTIONS - present
    if missing:
        raise ProductError(
            "N305 backtrace ELF is missing required DWARF sections: "
            + ", ".join(sorted(missing))
        )

    with tempfile.TemporaryDirectory(prefix=".dwarf-", dir=output_dir) as temp:
        raw_sections = {name: Path(temp) / f"{name[1:]}.bin"
                        for name in DWARF_SECTIONS if name in present}
        dump = [str(objcopy)]
        for name, path in raw_sections.items():
            dump.extend(("--dump-section", f"{name}={path}"))
        dump.append(str(source))
        run_checked(dump, env=env)

        for name in DWARF_REQUIRED_SECTIONS:
            if raw_sections[name].stat().st_size == 0:
                raise ProductError(f"N305 backtrace DWARF section is empty: {name}")

        update = [str(objcopy), "--strip-all"]
        for name, path in raw_sections.items():
            if path.stat().st_size:
                # The linker script reserves an ALLOC/LOAD section without the
                # leading dot; the original dot-prefixed section is non-loadable.
                update.extend(("--update-section", f"{name[1:]}={path}"))
        update.extend((str(source), str(output)))
        run_checked(update, env=env)


def kernel_features(artifacts: Artifacts) -> str:
    variant = artifacts.variant
    # Keep the product hardware surface explicit and centralized.  The
    # corresponding platform implementations treat unsupported CPUs as a
    # runtime no-op, so a single product ELF still boots on non-Intel and
    # virtualized machines.
    features = [PRODUCT_FEATURE]
    if product_state.effective_backtrace(artifacts) == "y":
        features.append("axfeat/dwarf")
    features.append("nvme")
    features.append("ahci")
    features.append("sdhci")
    features.append("e1000")
    features.append("intel-hda")
    features.append("watchdog-itco")
    if variant.usb_dbc:
        features.append("usb-dbc")
    if artifacts.profile == "shell":
        features.append("boot-shell")
    if variant.asid_fast_switch:
        features.append("asid-fast-switch")
    if variant.rseq_slice_extension:
        features.append("rseq-slice-extension")
    if variant.m5_candidate:
        features.append("sched-wake-locality")
    if variant.m5_candidate or variant.io_submit_batch:
        features.append("io-submit-batch")
    if variant.io_notify_fastpath:
        features.append("io-notify-fastpath")
    if variant.net_igc:
        features.append("net-igc")
    if variant.net_rtl8125:
        features.append("net-rtl8125")
    if variant.net_rtl8168 or artifacts.machine.name == "n305":
        features.append("net-rtl8168")
    if artifacts.machine.name == "n305" or (variant.net_igc and variant.net_rtl8125):
        features.append("net-n305")
    return " ".join(features)


@product_state.serialized_build
def build_kernel(
    artifacts: Artifacts,
    *,
    rootfs: Path | None = None,
    rootfs_transport: str = "module",
) -> None:
    staged_rootfs = rootfs if rootfs is not None else artifacts.rootfs
    if not staged_rootfs.is_file():
        raise ProductError("rootfs is required before building the UEFI ESP")
    if rootfs_transport not in {"module", "drive"}:
        raise ProductError(f"unsupported product rootfs transport: {rootfs_transport}")
    product_state.artifact_config_stamp(artifacts, rootfs_transport).unlink(missing_ok=True)
    build_inputs = product_state.artifact_input_key(artifacts, rootfs, rootfs_transport)
    generate_config(artifacts)
    env = command_env(artifacts)
    run_checked(
        [
            "cargo",
            "build",
            "--locked",
            "--package",
            "tk-kernel",
            "--bin",
            "thekernel",
            "--target",
            TARGET,
            "--release",
            "--features",
            kernel_features(artifacts),
        ],
        env=env,
    )
    if not artifacts.cargo_elf.is_file():
        raise ProductError(f"Cargo did not produce the expected ELF: {artifacts.cargo_elf}")
    artifacts.output_dir.mkdir(parents=True, exist_ok=True)
    staged_kernel = artifacts.kernel.with_name(artifacts.kernel.name + ".tmp")
    staged_kernel.unlink(missing_ok=True)
    objcopy = llvm_objcopy()
    if env["DWARF"] == "y":
        embed_dwarf_sections(
            objcopy,
            artifacts.cargo_elf,
            staged_kernel,
            artifacts.output_dir,
            env,
        )
    else:
        run_checked(
            [str(objcopy), "--strip-all", str(artifacts.cargo_elf), str(staged_kernel)],
            env=env,
        )
    if not staged_kernel.is_file() or staged_kernel.stat().st_size == 0:
        raise ProductError(f"kernel output is empty: {staged_kernel}")
    if staged_kernel.stat().st_size > MAX_KERNEL_BYTES:
        raise ProductError(f"kernel exceeds {MAX_KERNEL_BYTES} bytes: {staged_kernel}")
    low_ram_bytes = min(artifacts.variant.memory_bytes, Q35_PCI_HOLE_LOW_RAM_LIMIT)
    if KERNEL_LOAD_PADDR + staged_kernel.stat().st_size > low_ram_bytes:
        raise ProductError(
            "kernel does not fit below the q35 PCI hole "
            f"({low_ram_bytes // (1024 * 1024)} MiB of low RAM)"
        )
    run_checked(["bash", str(REPO_ROOT / "tools" / "build" / "check-x86-multiboot.sh"), str(staged_kernel)], env=env)
    staged_kernel.replace(artifacts.kernel)
    esp_command = [
        "bash",
        str(REPO_ROOT / "tools" / "build" / "build-x86-uefi-esp.sh"),
        "--kernel",
        str(artifacts.kernel),
        "--output",
        str(artifacts.esp_for_rootfs_transport(rootfs_transport)),
    ]
    if rootfs_transport == "module":
        esp_command.extend((
            "--rootfs", str(staged_rootfs),
            "--grub-config", str(REPO_ROOT / "config" / "x86_64" / "grub.cfg"),
        ))
    else:
        esp_command.extend((
            "--mode", "multiboot-drive",
            "--grub-config", str(REPO_ROOT / "config" / "x86_64" / "grub-drive.cfg"),
        ))
    run_checked(esp_command, env=env)
    if product_state.artifact_input_key(artifacts, rootfs, rootfs_transport) != build_inputs:
        raise ProductError("kernel configuration or rootfs changed during build; rebuild before running")
    product_state.artifact_config_stamp(artifacts, rootfs_transport).write_text(
        product_state.artifact_config_key(artifacts, rootfs, rootfs_transport) + "\n"
    )


@product_state.serialized_build
def build_rootfs(artifacts: Artifacts) -> None:
    artifacts.rootfs.parent.mkdir(parents=True, exist_ok=True)
    payload = product_state.selected_tool_payload()
    tools_dir = product_state.guest_tools_dir(artifacts.root, payload)
    # The image's identity is the repository inputs plus the staged payload the
    # image embeds, read from disk before anything is rebuilt so the decision to
    # reuse an image is made against what is actually there.
    git_before = product_state.rootfs_fingerprint(payload)
    payload_before = product_state.guest_tools_fingerprint(artifacts.root, payload)
    fingerprint = f"{git_before}:{payload_before}"
    stamp = product_state.rootfs_stamp_path(artifacts)
    if (
        artifacts.rootfs.is_file()
        and stamp.is_file()
        and stamp.read_text(encoding="utf-8").strip() == fingerprint
    ):
        print(f"thekernel: rootfs unchanged, reusing {artifacts.rootfs}", file=sys.stderr)
        return
    stamp.unlink(missing_ok=True)
    # The builders must use the same resolved state root as the artifact layout.
    build_env = {
        **os.environ,
        "THEKERNEL_STATE_DIR": str(artifacts.root),
        "THEKERNEL_SOURCE_CACHE": str(artifacts.root / "source-cache"),
    }
    if payload != "none":
        run_checked(
            [
                "bash",
                str(REPO_ROOT / "tools" / "build" / "build-guest-tools.sh"),
                "--payload",
                payload,
                "--output",
                str(tools_dir),
            ],
            env=build_env,
        )
    env = {
        **build_env,
        "THEKERNEL_TOOLCHAIN": payload,
        "THEKERNEL_ROOTFS_SIZE_MB": str(product_state.rootfs_image_bytes(payload) // (1024 * 1024)),
        # A diagnostic image carries cases the accepted image does not, so the
        # opt-in is passed through explicitly rather than inherited.
        "THEKERNEL_ROOTFS_DIAGNOSTICS": os.environ.get("THEKERNEL_ROOTFS_DIAGNOSTICS", "0"),
    }
    if payload != "none":
        env["THEKERNEL_ROOTFS_TOOLS_DIR"] = str(tools_dir)
    else:
        env.pop("THEKERNEL_ROOTFS_TOOLS_DIR", None)
    run_checked(
        [
            "bash",
            str(REPO_ROOT / "tools" / "build" / "build-rootfs.sh"),
            "--arch",
            "x86",
            "--output",
            str(artifacts.rootfs),
        ],
        env=env,
    )
    # The stamp records what the image was actually made from: both inputs are
    # re-read now, because the payload was normally rebuilt just above and
    # describing it from the pre-build read would name a tree that no longer
    # exists.  This is the value the next run's reuse decision compares against.
    #
    # Nothing here requires the *build* to be reproducible, and that distinction
    # matters: the tcc payload contains an archive whose bytes differ between
    # two builds of identical inputs, so demanding pre-build == post-build would
    # refuse every tcc image.  What has to hold is that the image and its stamp
    # describe the same tree, and they do, because both are read after the
    # build.
    git_after = product_state.rootfs_fingerprint(payload)
    payload_after = product_state.guest_tools_fingerprint(artifacts.root, payload)
    rebuilt = f"{git_after}:{payload_after}"
    if git_after != git_before:
        # The repository side must not change while its own image is being
        # built; if it did, the image is a mixture of two revisions and no
        # single stamp describes it.  The payload side is deliberately not
        # compared: it is rebuilt above, on purpose, and its bytes need not be
        # reproducible for the image and the stamp to agree.
        if os.environ.get("THEKERNEL_DEBUG_FINGERPRINT"):
            print(
                f"fingerprint before: repo={git_before[:16]} payload={payload_before[:16]}\n"
                f"fingerprint after : repo={git_after[:16]} payload={payload_after[:16]}",
                file=sys.stderr,
            )
        raise ProductError("rootfs build inputs changed during compilation; rebuild before running")
    if os.environ.get("THEKERNEL_DEBUG_FINGERPRINT"):
        print(
            f"fingerprint before: repo={git_before[:16]} payload={payload_before[:16]}\n"
            f"fingerprint after : repo={git_after[:16]} payload={payload_after[:16]}",
            file=sys.stderr,
        )
    stamp.write_text(f"{rebuilt}\n", encoding="utf-8")


# The enforced lint policy, as data, so the comment in the root `Cargo.toml` and
# the gate cannot drift apart again.  This is *not* a workspace-wide Clippy run:
# it covers the three packages below (the kernel crate and the two adapters
# whose lint policy the workspace owns) for the product target, denies two
# Clippy groups, and never promotes an ordinary warning to an error.
LINT_PACKAGES = (
    "tk-kernel",
    "tk-linux-process-adapter",
    "tk-readiness-adapter",
)
LINT_DENIED = ("clippy::correctness", "clippy::suspicious")
LINT_ALLOWED = ("dead-code", "clippy::drop-non-drop", "clippy::too-many-arguments")


def _lint_env(artifacts: Artifacts, *, workspace: bool) -> dict[str, str]:
    """The environment one Clippy invocation sees.

    A workspace run is a host build: the product's linker script and target
    `RUSTFLAGS` are per-target and would break every mechanism crate that is
    only ever compiled for the host, so the escalation path clears them exactly
    as `host_test_cmd` does and keeps the caches apart.
    """

    if not workspace:
        return command_env(artifacts)
    env = {
        **os.environ,
        "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS") or "2",
        "CARGO_TARGET_DIR": str(product_state.state_root() / "target" / "thekernel" / "host"),
    }
    for variable in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET",
                     "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS"):
        env.pop(variable, None)
    return env


@product_state.serialized_build
def lint_kernel(artifacts: Artifacts, *, workspace: bool = False,
                deny_warnings: bool = False) -> None:
    """Run Clippy: the CI gate by default, the opt-in escalation on request.

    `--workspace` adds every member crate on the host target and
    `--deny-warnings` promotes every warning that survives the in-code
    allowances.  Both are developer-only: the tree does not pass the escalated
    form today, and the gate stays the narrow one until someone pays for the
    difference.
    """

    command = ["cargo", "clippy", "--locked"]
    if workspace:
        command += ["--workspace", "--all-targets", "--release"]
    else:
        generate_config(artifacts)
        for package in LINT_PACKAGES:
            command += ["--package", package]
        command += ["--target", TARGET, "--release", "--features",
                    kernel_features(artifacts)]
    command.append("--")
    if deny_warnings:
        command += ["-D", "warnings"]
    for lint in LINT_DENIED:
        command += ["-D", lint]
    for lint in LINT_ALLOWED:
        command += ["-A", lint]
    run_checked(command, env=_lint_env(artifacts, workspace=workspace))


def build_cmd(args: argparse.Namespace) -> int:
    artifacts = artifacts_for(args)
    rootfs = Path(args.rootfs).expanduser().resolve() if args.rootfs else None
    if rootfs is None:
        build_rootfs(artifacts)
    elif not rootfs.is_file():
        raise ProductError(f"rootfs does not exist: {rootfs}")
    transport = getattr(args, "rootfs_transport", "module")
    build_kernel(artifacts, rootfs=rootfs, rootfs_transport=transport)
    print(artifacts.kernel)
    print(artifacts.esp_for_rootfs_transport(transport))
    return 0


def lint_cmd(args: argparse.Namespace) -> int:
    artifacts = artifacts_for(args)
    lint_kernel(artifacts, workspace=args.workspace,
                deny_warnings=args.deny_warnings)
    # The i915 source translations are part of the product; check them with
    # host flags/cache, not the kernel's bare-metal linker.
    run_checked(["cargo", "check", "--locked", "-p", "tk-linux-kapi", "-p", "tk-drm-upstream", "-p", "tk-intel-gt"],
                env=_lint_env(artifacts, workspace=True))
    return 0


# Known generated subdirectories below the state root.  The state root itself
# and anything else under it are user data and are never removed.
CLEAN_STATE_DIRS = ("test-tmp", "runs", "out", "target/thekernel", "source-cache")


def clean_cmd(_args: argparse.Namespace) -> int:
    removed = False
    root = product_state.state_root()
    for name in CLEAN_STATE_DIRS:
        path = root / name
        if path.is_dir():
            shutil.rmtree(path)
            print(path)
            removed = True
    if not removed:
        print("thekernel: nothing to clean")
    return 0


@product_state.serialized_build
def build_desktop_rootfs(artifacts: Artifacts) -> Path:
    """Use the graphics builder's incremental Buildroot output for the desktop."""
    output = artifacts.root / "graphics-desktop"
    source = Path(os.environ.get("THEKERNEL_BUILDROOT_DIR") or
                  str(artifacts.root / "buildroot" / "source")).expanduser().resolve()
    downloads = Path(os.environ.get("THEKERNEL_GRAPHICS_DL_DIR") or
                     str(artifacts.root / "graphics-downloads")).expanduser().resolve()
    for path in (output, source, downloads):
        product_state.validate_storage(path)
    command = [
        str(REPO_ROOT / "tools" / "build" / "build-graphics-rootfs.sh"),
        "--flavor", "q35-software-desktop", "--output", str(output),
        "--buildroot-dir", str(source), "--fetch-buildroot",
        "--download-dir", str(downloads),
    ]
    host_deps = Path(os.environ.get("THEKERNEL_GRAPHICS_HOST_DEPS_DIR") or
                     str(artifacts.root / "graphics-host-deps")).expanduser().resolve()
    if (host_deps / "bin" / "perl").is_file():
        command.extend(["--host-deps-dir", str(host_deps)])
    run_checked(command)
    return output / "images" / "rootfs.ext2"
