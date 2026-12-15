"""Host and CPU checks, ABI differential, and kernel benchmark setup."""

from __future__ import annotations

import argparse
from contextlib import contextmanager
import json
import os
import re
import subprocess
import sys
from pathlib import Path

from tools import product_boot, product_build, product_state
from tools.ktap import COMPLETION_MARKER, KtapError, validate_ktap_log
from tools.product_state import REPO_ROOT, ProductError
from tools.qemu_runner.abi_differential import (
    AbiConfig,
    CONTRACTS as ABI_CONTRACTS,
    SHSTK_REJECTION,
    program_cases as abi_program_cases,
    run_abi_differential,
    selected_programs as abi_selected_programs,
)
from tools.qemu_runner.kernel_benchmark import (
    APPLICATION_SUITES, BenchmarkConfig, BenchmarkTarget, run_benchmark_experiment,
)


def component_host_test_command(package: dict) -> list[str]:
    settings = (package.get("metadata") or {}).get("thekernel", {}).get("host-test", {})
    command = ["cargo", "test", "--locked", "-p", package["name"]]
    features = settings.get("features", [])
    if not isinstance(features, list) or any(not isinstance(feature, str) or not feature for feature in features):
        raise ProductError(f"invalid host-test features for {package['name']}")
    if features:
        command.extend(("--features", ",".join(features)))
    if not settings.get("default-features", True):
        command.append("--no-default-features")
    if settings.get("all-targets", False):
        command.append("--all-targets")
    target = settings.get("target", "x86_64-unknown-linux-gnu")
    if target is not None:
        if target != "x86_64-unknown-linux-gnu":
            raise ProductError(f"unsupported host-test target for {package['name']}: {target}")
        command.extend(("--target", target))
    return command


def host_test_selection(packages: list[dict]) -> list[dict]:
    """Return the components the host suite runs, in a fail-closed way.

    `mechanism` and `linux_abi` components are host-tested by construction.
    `platform` components are not, because some of them only build for the
    bare-metal target, so membership there is declared per component.  A
    declaration that may be *omitted* is silent: a platform component can
    accumulate `#[test]` functions that no suite ever runs, and nothing says
    so.  tk-axfs-ng reached 175 unexecuted tests that way, and five more
    components had the same hole.  Every `platform` component therefore has
    to state its decision, and one that states none fails the suite instead
    of disappearing from it.
    """

    selected = []
    undeclared = []
    for package in packages:
        settings = (package.get("metadata") or {}).get("thekernel", {})
        host_test = settings.get("host-test", {})
        selection = host_test.get("selected")
        if settings.get("layer") == "platform" and not isinstance(selection, bool):
            undeclared.append(package["name"])
        if (settings.get("layer") in {"mechanism", "linux_abi"}
                or selection is True
                or package["name"] in {"tk-readiness-adapter", "tk-linux-process-adapter"}):
            selected.append(package)
    if undeclared:
        raise ProductError(
            "platform components must declare whether the host suite runs them; add "
            "[package.metadata.thekernel.host-test] with selected = true or false to: "
            + ", ".join(sorted(undeclared)))
    return selected


def tooling_test_cmd() -> int:
    """Run the repository and standalone ABI tools without building Rust targets."""
    test_tmp = product_state.state_root() / "test-tmp"
    test_tmp.mkdir(parents=True, exist_ok=True)
    python_env = {**os.environ, "TMPDIR": str(test_tmp)}
    product_build.run_checked([sys.executable, "-m", "unittest", "discover", "-s", "tests", "-t", "."], env=python_env)
    # These tools must also be testable when distributed without the product.
    # Separate discovery roots keep their standalone module namespaces isolated.
    for root in ("abi/linux-x86_64", "abi/extended-v2", "abi/ltp", "abi/ltp/crosswalk", "abi/experiment", "abi/diagnostic",
                 "abi/experiment/inference",
                 "abi/diagnostic/prerequisites", "abi/freebsd-continuation", "abi/history"):
        product_build.run_checked([sys.executable, "-m", "unittest", "discover", "-s", root], env=python_env)
    product_build.run_checked([sys.executable, "-m", "unittest", "abi.experiment.independent.test_recordio"],
                              env=python_env)
    return 0


def host_test_cmd(package_name: str | None = None) -> int:
    """An exact package selection uses the same flags as its full host run."""
    if package_name is None:
        tooling_test_cmd()
    test_tmp = product_state.state_root() / "test-tmp"
    test_tmp.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS") or "2",
           "RUST_TEST_THREADS": "1", "TMPDIR": str(test_tmp),
           "CARGO_TARGET_DIR": str(product_state.state_root() / "target" / "thekernel" / "host")}
    # Product build flags can override target-specific host flags, including
    # the percpu linker script. Host fixtures must always use the hosted ABI.
    for variable in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET",
                     "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS"):
        env.pop(variable, None)
    env.update({"CC": "gcc", "CXX": "g++", "AR": "ar", "AS": "as",
                "OBJCOPY": "objcopy", "OBJDUMP": "objdump", "SIZE": "size",
                "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER":
                    str(REPO_ROOT / "tools/ci/host-test-linker.sh")})
    metadata = subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1", "--no-deps"],
                              cwd=REPO_ROOT, env=env, capture_output=True, text=True, check=False)
    if metadata.returncode:
        raise ProductError(metadata.stderr.strip() or "cannot discover component host tests")
    selected = host_test_selection(json.loads(metadata.stdout)["packages"])
    if package_name is not None:
        selected = [p for p in selected if p["name"] == package_name]
        if not selected and package_name != "tk-kernel":
            raise ProductError(f"not a host-tested package: {package_name}")
    # Separate invocations preserve declared component test features; a
    # workspace-wide union changes scheduler and platform semantics.  A
    # component whose test binary references the per-CPU accessors needs the
    # same host linker image as the kernel tests; opting in keeps that flag
    # from changing every other component's link.
    percpu_rustflags = f"-C link-arg=-T{REPO_ROOT / 'crates/ax/tk-scope-local/percpu.x'}"
    for package in sorted(selected, key=lambda item: item["name"]):
        settings = (package.get("metadata") or {}).get("thekernel", {}).get("host-test", {})
        command_env = env
        if settings.get("percpu-linker", False):
            command_env = {**env, "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": percpu_rustflags}
        product_build.run_checked(component_host_test_command(package), env=command_env)
    if package_name is not None and package_name != "tk-kernel":
        return 0
    env = {**env, "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": percpu_rustflags}
    product_build.run_checked(["cargo", "test", "--locked", "--manifest-path", "kernel/Cargo.toml",
                 "--no-default-features", "--tests", "--features",
                 "bpf,perf-sampling,axtask/test", "--target",
                 "x86_64-unknown-linux-gnu", "--", "--test-threads=1"], env=env)
    return 0


def suite_default_timeout(suite: str) -> float:
    """The whole-run timeout a suite gets when --timeout was not passed.

    An explicit --timeout always wins; this is only the default.  The guest
    suite's case budgets include 330 s for `gcc-smoke` and `nested-linux-boot`,
    which exceed the historical 300 s whole-run default: on a loaded host the
    runner then dies as a total timeout in the middle of a case with no
    transcript, which is the failure the case timeouts exist to report.  900 s
    is three times the worst measured loaded boot.  The other suites keep 300.
    """

    if suite == "apps":
        return 900.0
    if suite == "guest" and product_state.selected_tool_payload() in ("nested", "gcc"):
        return 900.0
    return 300.0


_CPU_VISIBLE_FIELDS = frozenset(
    ("hypervisor", "apic", "pcid", "invpcid", "xsave", "pku", "cet_ss", "mce")
)
_CPU_ENABLED_FIELDS = frozenset(
    (
        "apic",
        "apic_software",
        "x2apic",
        "pcid",
        "osxsave",
        "xcr0",
        "pke",
        "cet_cr4",
        "syscall",
        "mce_cr4",
    )
)


def _validate_cpu_capability_reports(text: str, cpus: int, log: Path | None = None) -> None:
    """Validate the per-CPU boot capability transcript and its implications."""

    def fail(message: str) -> None:
        suffix = f"; log={log}" if log is not None else ""
        raise ProductError(f"invalid per-CPU capability report: {message}{suffix}")

    if cpus < 1:
        fail(f"invalid CPU count {cpus}")

    def parse(category: str, required: frozenset[str]) -> dict[int, dict[str, str]]:
        records = re.findall(
            rf"^THEKERNEL_CPU_{category} cpu=(\d+) (.*)$", text, re.MULTILINE
        )
        cpu_ids = [int(cpu) for cpu, _ in records]
        if sorted(cpu_ids) != list(range(cpus)):
            fail(f"missing or duplicate per-CPU {category} capability report: "
                 f"expected CPUs 0..{cpus - 1}, saw {cpu_ids}")
        parsed: dict[int, dict[str, str]] = {}
        for cpu_text, values in records:
            cpu = int(cpu_text)
            fields: dict[str, str] = {}
            for field in values.split():
                if "=" not in field:
                    fail(f"CPU {cpu} has malformed {category} field {field!r}")
                key, value = field.split("=", 1)
                if not key or not value or key in fields:
                    fail(f"CPU {cpu} has malformed or duplicate {category} field {field!r}")
                fields[key] = value
            missing = sorted(required - fields.keys())
            if missing:
                fail(f"CPU {cpu} is missing {category} fields: {', '.join(missing)}")
            for key in required - {"xcr0"}:
                if fields[key] not in {"0", "1"}:
                    fail(f"CPU {cpu} has non-boolean {category} field {key}={fields[key]!r}")
            if "xcr0" in required:
                try:
                    xcr0 = int(fields["xcr0"], 0)
                except ValueError:
                    fail(f"CPU {cpu} has invalid xcr0={fields['xcr0']!r}")
                if xcr0 < 0:
                    fail(f"CPU {cpu} has negative xcr0={fields['xcr0']!r}")
            parsed[cpu] = fields
        return parsed

    visible = parse("VISIBLE", _CPU_VISIBLE_FIELDS)
    enabled = parse("ENABLED", _CPU_ENABLED_FIELDS)
    for cpu in range(cpus):
        v = visible[cpu]
        e = enabled[cpu]
        xcr0 = int(e["xcr0"], 0)

        required_enabled = [
            key for key in ("apic", "apic_software", "syscall") if e[key] != "1"
        ]
        if required_enabled:
            fail(f"CPU {cpu} lacks required enabled state: {', '.join(required_enabled)}")

        # Privileged state may be disabled despite hardware support being
        # visible, but an enabled state must have the corresponding contract.
        implications = (
            ("apic", "apic"),
            ("pcid", "pcid"),
            ("osxsave", "xsave"),
            ("cet_cr4", "cet_ss"),
            ("mce_cr4", "mce"),
        )
        for enabled_field, visible_field in implications:
            if e[enabled_field] == "1" and v[visible_field] != "1":
                fail(
                    f"CPU {cpu} has enabled {enabled_field}=1 without "
                    f"visible {visible_field}=1"
                )
        if e["apic_software"] == "1" and e["apic"] != "1":
            fail(f"CPU {cpu} has apic_software=1 while apic=0")
        if e["osxsave"] == "0" and xcr0 != 0:
            fail(f"CPU {cpu} reports xcr0={e['xcr0']} while osxsave=0")
        if xcr0 != 0 and e["osxsave"] != "1":
            fail(f"CPU {cpu} reports nonzero xcr0 without osxsave=1")
        if e["osxsave"] == "1" and xcr0 & 0x3 != 0x3:
            fail(f"CPU {cpu} has osxsave=1 without x87/SSE state in xcr0")
        if e["pke"] == "1":
            if v["pku"] != "1":
                fail(f"CPU {cpu} has pke=1 without visible pku=1")
            if e["osxsave"] != "1" or not xcr0 & (1 << 9):
                fail(f"CPU {cpu} has pke=1 without OSXSAVE PKRU state in xcr0")


def cpu_test_cmd(args: argparse.Namespace) -> int:
    if args.accel != "kvm":
        raise ProductError("CPU suite requires --accel kvm")
    if args.smp < 4:
        raise ProductError("CPU suite requires --smp 4 for its 1/4 vCPU matrix")
    product_build.run_checked(["lscpu"])
    for cpus in (1, 4):
        result, log = product_boot.guest_tool_run(args,
            f"/opt/thekernel-tests/bin/thekernel-cpu-smoke --expected-cpus {cpus} --require-kvm",
            "THEKERNEL_CPU_EXIT_ZERO", cpus)
        if result:
            return result
        text = log.read_text()
        diagnostic_log = log.with_name("kernel.log")
        try:
            diagnostics = diagnostic_log.read_text(encoding="utf-8", errors="replace")
        except OSError as error:
            raise ProductError(f"cannot read CPU diagnostics: {diagnostic_log}: {error}") from error
        _validate_cpu_capability_reports(diagnostics, cpus, diagnostic_log)
        try:
            validate_ktap_log(text.replace("# THEKERNEL_CPU_TEST_COMPLETE", COMPLETION_MARKER))
        except KtapError as error:
            raise ProductError(str(error)) from error
    return 0


def abi_selection(*, rseq_slice_extension: bool = False) -> tuple[tuple[str, ...], tuple[str, ...]]:
    """The ABI programs and contract cases the current environment selects.

    ``selected_programs`` is the runner's single filter authority, so the
    summary below reports the set the guests really ran instead of the size of
    the whole registry.
    """
    programs = abi_selected_programs(rseq_slice_extension=rseq_slice_extension)
    return programs, tuple(case for name in programs for case in abi_program_cases(name))


def abi_summary(programs: tuple[str, ...], cases: tuple[str, ...], directory: Path) -> str:
    label = "PARTIAL " if len(cases) < len(ABI_CONTRACTS) else ""
    return (f"ABI portable differential: {label}{len(cases)}/{len(ABI_CONTRACTS)} contracts "
            f"passed on both guests; programs={','.join(programs)}; logs={directory}")


@contextmanager
def paired_guest(args: argparse.Namespace, lane: str, requested_rootfs: str | None,
                 *, profile: str = "shell"):
    """Prepare the same drive-rootfs/q35 boot inputs for a comparison lane.

    Keep each lane's Linux ESP separate: an externally supplied oracle for
    applications must not replace the kernel used by ABI or benchmarks.
    The caller consumes the paths while the shared build lock is held.
    """
    artifacts = product_build.artifacts_for(args, profile)
    rootfs = Path(requested_rootfs).expanduser().resolve() if requested_rootfs else artifacts.rootfs
    if not args.no_build:
        if not requested_rootfs:
            product_build.build_rootfs(artifacts)
        product_build.build_kernel(artifacts, rootfs=rootfs, rootfs_transport="drive")
    label = {"abi": "ABI differential", "abi-rseq-slice": "enabled rseq slice ABI differential",
             "apps": "application comparison", "desktop-browser": "desktop browser comparison",
             "apps-tcg": "application TCG diagnostic", "benchmark": "comparison"}[lane]
    linux_kernel = Path(args.linux_kernel).expanduser().resolve() if args.linux_kernel else None
    if linux_kernel is None:
        if args.no_build:
            raise ProductError(f"--no-build {label} requires --linux-kernel")
        if lane == "abi-rseq-slice":
            oracle_config = ["--rseq-slice-extension"]
        elif lane in {"apps", "apps-tcg"}:
            oracle_config = ["--apps"]
        else:
            oracle_config = ["--config", str(REPO_ROOT / "config/linux/7.2.3-q35-abi.config")]
        completed = subprocess.run(
            ["bash", str(REPO_ROOT / "tools/build/build-linux-oracle.sh"),
             *oracle_config,
             "--jobs", os.environ.get("CARGO_BUILD_JOBS", "2")],
            cwd=REPO_ROOT, stdout=subprocess.PIPE, text=True, check=False,
        )
        if completed.returncode:
            raise ProductError("Linux oracle build failed")
        linux_kernel = Path(completed.stdout.strip()).resolve()
    if not linux_kernel.is_file():
        raise ProductError(f"Linux oracle kernel is missing: {linux_kernel}")
    output = Path(args.workdir).expanduser().resolve() if args.workdir else artifacts.root / "runs"
    if not args.workdir and lane == "abi-rseq-slice":
        output /= lane
    product_state.validate_storage(output)
    linux_esp = artifacts.root / f"out/linux-7.2.3/{lane}.esp"
    if args.no_build:
        if not linux_esp.is_file():
            raise ProductError(f"--no-build {label} requires existing Linux ESP: {linux_esp}")
    else:
        with product_state.state_lock("build", root=artifacts.root):
            linux_esp.parent.mkdir(parents=True, exist_ok=True)
            product_build.run_checked([
                "bash", str(REPO_ROOT / "tools/build/build-x86-uefi-esp.sh"), "--mode", "linux",
                "--kernel", str(linux_kernel), "--output", str(linux_esp),
                "--grub-config", str(REPO_ROOT / "config/x86_64" /
                                     ("grub-linux.cfg" if profile == "system" else "grub-linux-shell.cfg")),
            ])
    with product_state.state_lock("build", shared=True, root=artifacts.root):
        product_state.validate_artifact_config(artifacts, rootfs, "drive")
        yield (BenchmarkTarget("baseline", artifacts.kernel, artifacts.drive_esp),
               BenchmarkTarget("linux", linux_kernel, linux_esp)), rootfs, output


def apps_test_cmd(args: argparse.Namespace) -> int:
    if args.accel not in ("kvm", "tcg"):
        raise ProductError("application comparison requires explicit --accel kvm or --accel tcg (diagnostic only)")
    if args.platform != "q35-uefi":
        raise ProductError("application comparison requires the q35-uefi platform")
    if not args.rootfs or not Path(args.rootfs).expanduser().is_file():
        raise ProductError("application comparison requires a prepared shared ext4 shell rootfs (--rootfs)")
    if args.allow_skip:
        raise ProductError("application comparison does not accept --allow-skip")

    from tools.qemu_runner.app_acceptance import APP_PROGRAMS, AppConfig, run_app_acceptance

    programs = tuple(args.app or APP_PROGRAMS)
    if len(set(programs)) != len(programs) or set(programs) - set(APP_PROGRAMS):
        raise ProductError(f"select distinct apps from {', '.join(APP_PROGRAMS)}")
    tcg = args.accel == "tcg"
    with paired_guest(args, "apps-tcg" if tcg else "apps", args.rootfs) as (targets, rootfs, output):
        directory = run_app_acceptance(AppConfig(
            targets=targets, rootfs=rootfs, workdir=output, programs=programs,
            cpus=product_boot.resolve_run_cpus(args.smp, args.run_cpus),
            memory=args.memory, timeout=args.timeout, accel=args.accel,
        ))
    kind = "" if set(programs) == set(APP_PROGRAMS) else "PARTIAL "
    scope = " (TCG diagnostic only; not KVM acceptance)" if tcg else ""
    verdict = "matched on both emulated guests" if tcg else "passed on both guests"
    print(f"application comparison{scope}: {kind}{len(programs)}/{len(APP_PROGRAMS)} {verdict}; "
          f"programs={','.join(programs)}; logs={directory}")
    return 0


def abi_test_cmd(args: argparse.Namespace) -> int:
    if args.accel != "kvm":
        raise ProductError("ABI differential requires --accel kvm")
    # Resolve THEKERNEL_ABI_PROGRAMS before any build: an invalid filter must
    # fail without paying for artifacts, and the summary must name exactly the
    # programs the differential runs.
    enabled = getattr(args, "rseq_slice_extension", False)
    if enabled and args.allow_skip:
        raise ProductError("enabled rseq slice ABI lane does not accept --allow-skip")
    hosted = getattr(args, "hosted_kvm", False)
    if hosted and (enabled or args.allow_skip or "THEKERNEL_ABI_PROGRAMS" in os.environ):
        raise ProductError("hosted KVM requires all default ABI programs")
    programs, cases = abi_selection(rseq_slice_extension=enabled)
    lane = "abi-rseq-slice" if enabled else "abi"
    with paired_guest(args, lane, args.rootfs if enabled else None) as (targets, rootfs, output):
        directory = run_abi_differential(AbiConfig(
            targets=targets, rootfs=rootfs, workdir=output,
            cpus=product_boot.resolve_run_cpus(args.smp, args.run_cpus),
            memory=args.memory, timeout=args.timeout, rseq_slice_extension=enabled, hosted=hosted,
        ))
    if hosted and SHSTK_REJECTION in (directory / "linux/console.log").read_text(errors="replace").splitlines():
        print(f"Hosted KVM: {len(cases)-1}/{len(ABI_CONTRACTS)} default contracts plus "
              f"map_shadow_stack rejection on both guests; SHSTK support NOT TESTED; logs={directory}")
    elif enabled:
        print("ABI portable differential (enabled rseq slice compatibility lane, not the default ABI suite): "
              f"{len(cases)} contract passed on both guests; programs={','.join(programs)}; logs={directory}")
    else:
        print(abi_summary(programs, cases, directory))
    return 0


def kernel_benchmark_cmd(args: argparse.Namespace) -> int:
    if args.accel != "kvm":
        raise ProductError("benchmark comparisons require --accel kvm")
    if not 32 <= args.iterations <= 1_000_000 or args.trials < 1:
        raise ProductError("benchmark requires 32..1000000 iterations and positive trials")
    if args.suite in APPLICATION_SUITES:
        if not args.rootfs:
            raise ProductError("application benchmarks require an explicitly prepared apps-dev --rootfs")
        if args.iterations > 4096:
            raise ProductError("application benchmarks require 32..4096 iterations")
    if bool(args.candidate_kernel) != bool(args.candidate_esp):
        raise ProductError("candidate comparison requires both --candidate-kernel and --candidate-esp")
    try:
        host_cpus = tuple(int(cpu) for cpu in args.host_cpus.split(",")) if args.host_cpus else ()
    except ValueError as error:
        raise ProductError("--host-cpus must be a comma-separated list of CPU numbers") from error
    with paired_guest(args, "benchmark", args.rootfs) as (targets, rootfs, output):
        if args.candidate_kernel:
            targets += (BenchmarkTarget("candidate", Path(args.candidate_kernel).resolve(),
                                        Path(args.candidate_esp).resolve()),)
        result = run_benchmark_experiment(BenchmarkConfig(
            targets=targets, rootfs=rootfs, workdir=output, suite=args.suite,
            iterations=args.iterations, trials=args.trials,
            io_target=getattr(args, "io_target", False), io_trace=getattr(args, "io_trace", False),
            cpus=product_boot.resolve_run_cpus(args.smp, args.run_cpus), memory=args.memory,
            host_cpus=host_cpus, timeout=args.timeout,
        ))
    result_path = Path(result["workdir"]) / "results.json"
    result_path.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(result_path)
    return 0
