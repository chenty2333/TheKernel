# TheKernel

TheKernel is a personal Rust operating system that runs unmodified Linux
userspace. It implements the Linux syscall ABI on top of components derived
from ArceOS, and targets x86_64 only.

The reference machine is QEMU `q35` with UEFI/OVMF. Bring-up on real hardware
(an Intel Core i3-N305 mini PC, `--platform n305`) is in progress; see
[docs/design/n305-platform.md](docs/design/n305-platform.md).

What currently runs on it:

- an interactive shell image, optionally with a native C toolchain
  (`tcc`, glibc, or a distribution `gcc`) and a nested QEMU that boots Linux;
- a Weston desktop with a terminal, file manager, editor, image viewer,
  Python and the WebKitGTK MiniBrowser, using Virgl OpenGL and VirtIO sound;
- VirtIO block/net/input/GPU/sound devices, plus xHCI USB keyboards, mice
  and mass storage.

It is not a claim of complete Linux ABI coverage, distribution or container
compatibility, or general performance parity with Linux.

## Quick start

All local build, test, and QEMU commands use the checked-in development
container (`dev-env/Dockerfile`), the same image that CI uses. The container is
started for one command with `--rm`; it is not a background service, does not
use host networking, and never owns a physical host NIC.

```bash
git clone https://github.com/chenty2333/TheKernel.git
cd TheKernel
make bootstrap                 # first time only: install the pinned helper
make run                       # interactive shell (KVM when /dev/kvm is available)
```

The image is built on first use. Pass `./tools/dev/dev-shell.sh --build -- bash`
to rebuild it after changing the Dockerfile. With rootless Podman behind
`DOCKER_HOST`, set `THEKERNEL_ROOTLESS_PODMAN=1`. The Rust toolchain is pinned
by `rust-toolchain.toml` and is kept in the named `thekernel-home` volume.

Other common commands:

```bash
make run RUN_ARGS="--toolchain gcc" # shell image with a C compiler
make run-gui RUN_ARGS=--build        # build and open the Weston desktop
make run-gui                         # reopen the desktop without rebuilding
./tools/dev/dev-shell.sh -- bash       # optional interactive container shell
```

The first desktop build compiles Buildroot and WebKit and takes a while.
Shut the desktop down from the panel button; killing QEMU can lose pending
writes. The desktop home directory lives on a persistent disk under
`${XDG_DATA_HOME:-~/.local/share}/thekernel/desktop/` and survives rebuilds
and `make clean`. See [docs/graphics-rootfs.md](docs/graphics-rootfs.md) for
desktop build dependencies and options.

## Commands

`tools/thekernel.py` is the single build, boot and test entry point; the
Makefile wraps it with the development container and resource limits for
everyday use. The lower-level `tools/build/build-*.sh` files are deterministic
artifact builders called by `tools/thekernel.py`; they are not alternate user
entry points.

| Command | Purpose |
|---|---|
| `thekernel.py build` | Build the kernel and UEFI ESP |
| `thekernel.py run` | Build and boot (`--profile shell --interactive` for a shell) |
| `thekernel.py run-gui` | Boot the Weston desktop (`--build` to update images) |
| `thekernel.py test --suite …` | `host`, `guest`, `abi`, `apps`, `graphics`, `cpu`, `fbcon`, `all` |
| `thekernel.py bench --suite …` | `scheduler`, `io`, `syscall`, `process`, `ipc`, `memory`, `fs`, `net`, `native`, `graphics`, `all` |
| `thekernel.py lint` | Clippy for the product kernel configuration |
| `thekernel.py verify --tier …` | `daily`, `full`, `hardware` (see below) |
| `thekernel.py clean` | Remove generated run, output and cache directories |

For the usual workflow prefer the equivalent `make` targets (`build`, `lint`,
`test`, `bench`, `verify`, `run`, `run-gui`, and `clean`). `make docker-clean` removes
the development image and its toolchain volume; it does not touch other Docker
projects. `make host-cleanup` only audits/removes the historical exact names
`thekernel-boot`/`thekernel-netboot` and their matching systemd units, if an old
installation left them behind.

Useful `run` options: `--gdb` exposes a GDB socket and pauses on
shutdown/panic; `--input-backend usb` and `--usb-disk IMAGE` switch input to
xHCI and attach a disk image; `--graphics-profile interactive` uses software
rendering. Kernel output goes to `kernel.log`, separate from the guest
terminal; see [docs/debugging.md](docs/debugging.md).

Build artifacts are written below
`${THEKERNEL_STATE_DIR:-~/.cache/thekernel-targets}`. On non-Debian hosts,
building the rootfs outside the container needs a static C library (Fedora:
`glibc-static`).

## Verification

```bash
./tools/dev/dev-shell.sh -- ./tools/thekernel.py verify --tier daily
./tools/dev/dev-shell.sh -- ./tools/thekernel.py verify --tier full
./tools/thekernel.py verify --tier hardware    # on a KVM host
```

| Tier | Contents | Runs on |
|---|---|---|
| `daily` | Static gates (dependency layers, module edges, ABI declarations and contracts, log surface), host tests, build, Multiboot image and stack-frame checks, Clippy, the guest suite under TCG, framebuffer console | Pull requests and pushes to `main` or `dev` |
| `full` | `daily` plus the pinned Buildroot graphics image and a Pixman rendering check | Nightly until this lane passes on the current commit |
| `hardware` | CPU correctness suite and the complete Linux ABI differential under KVM | Nightly when a KVM runner is available, or on demand; an unavailable runner does not count as a pass |

The guest suite must produce complete KTAP output with no failures or skips
and shut down cleanly. The ABI suite runs every registered contract on both
TheKernel and Linux 7.2.3 and compares the results. The full x86-64 ABI lane
needs a KVM host that exposes CET user shadow stacks to the guests; a generic
KVM runner without that feature cannot produce a full pass. Setting
`THEKERNEL_ABI_PROGRAMS` narrows a direct run, which is then reported as
`PARTIAL`. See [application workloads](tests/guest/apps/README.md) for the
paired `apps` suite, which needs a prepared image with real application
packages and is not part of the default gates. Benchmarks are described in
[docs/benchmarks.md](docs/benchmarks.md).

The [Linux errno specification](abi/linux-x86_64/README.md) can also be used
without building TheKernel. It identifies the Linux version and provider scope
of each rule, generates ordinary x86-64 Linux test inputs, and compares the
same executable's output on Linux and another implementation. See the
[capture instructions](abi/linux-x86_64/targets.md). A passing corpus does
not imply that every error in the specification was exercised.

## Repository layout

| Path | Contents |
|---|---|
| `kernel/` | Linux-compatible kernel library and executable binary, syscall integration, and kernel/include |
| `crates/ax/` | Mechanism and platform crates (scheduler, memory, drivers, HAL, …) |
| `crates/linux/` | Reusable Linux ABI crates (signals, futex, io_uring, VFS, BPF, …) |
| `crates/*-adapter/` | Adapters between the layers |
| `abi/` | Independent Linux errno specification, portable observations, and evaluation tools |
| `config/` | Platform profiles, kernel configuration, ABI declarations |
| `tools/` | `thekernel.py`, the QEMU runner, build/dev/ci/hardware suites and tools |
| `tests/` | Host tests and the guest system suite |
| `docs/` | Debugging, licensing, provenance and design records |

The build/container contract is summarized in
[docs/build-workflow.md](docs/build-workflow.md).

Every workspace package declares its layer in
`package.metadata.thekernel.layer`, and CI enforces the allowed edges:
`mechanism` crates use only mechanisms, `platform` adds platform crates,
`linux_abi` adds Linux ABI crates, and `integration` (the kernel) may use all
of them. Keep Linux objects and product policy out of lower layers.
`tools/ci/check_kernel_module_edges.py` gates both imports and inline
crate-qualified paths between modules
inside the kernel crate; see
[docs/design/kernel-module-coupling.md](docs/design/kernel-module-coupling.md).

Component crates are named `tk-*` and are not published.

## License

TheKernel's own sources are Apache-2.0 ([LICENSE](LICENSE), [NOTICE](NOTICE)).
Vendored and third-party code keeps its upstream license. A distributed
binary built with the default features also links GPL-2.0-or-later C code;
[docs/licensing.md](docs/licensing.md) explains what a redistributor must
ship, and [docs/upstream-provenance.md](docs/upstream-provenance.md) indexes
the upstream sources this repository draws on.
