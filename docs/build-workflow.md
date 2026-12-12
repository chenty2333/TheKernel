# Building and running

Run commands at the checkout root. Make uses a short-lived Docker Compose
service; there is no background VM or host networking setup. Use
`make bootstrap` once per new development volume. It installs the helper
and selects the [pinned Rust toolchain](../rust-toolchain.toml).
The first build needs network access. For rootless Podman behind
`DOCKER_HOST`, set `THEKERNEL_ROOTLESS_PODMAN=1`.

## Choose what boots

| Command | What it prepares |
| --- | --- |
| `make build` | System profile: the kernel and a UEFI disk image with the guest test environment |
| `make run ACCEL=tcg` | Shell profile: BusyBox with interactive serial I/O, no KVM required |
| `make run RUN_ARGS="--toolchain gcc"` | Shell with a distribution compiler, using KVM |
| `make test SUITE=guest RUN_ARGS="--toolchain nested"` | System tests with the nested QEMU payload |
| `make run-gui RUN_ARGS=--build` | Separate [Weston desktop](graphics-rootfs.md), not the BusyBox rootfs |

`make build` prints the kernel and ESP paths **inside the execution
environment**. A system build is not a shell build. To prepare a shell now
and boot it later:

```sh
make build RUN_ARGS="--profile shell" MEMORY=1G
make run-existing MEMORY=1G ACCEL=tcg
```

Use the same profile, payload, memory and build options. `--no-build`
checks existing artifacts; it does not compile source edits. After a
change, drop that flag or use `make run`. `SMP` limits the CPUs available
to a run; `RUN_CPUS` chooses how many to start. For example,
`make run SMP=4 RUN_CPUS=1 ACCEL=tcg` boots one CPU. The [machine
profile](hardware.md) fixes the compiled slot limit.

## Inspect the environment

```sh
./tools/dev/dev-shell.sh -- bash
./tools/thekernel.py build --help
./tools/thekernel.py run --help
ls "$HOME/.cache/thekernel-targets"
```

The last three commands run **inside** the shell. The checkout is
`/workspace`. Host absolute paths are not automatically mounted. To rebuild
the image after changing the Dockerfile, exit and use
`./tools/dev/dev-shell.sh --build -- bash`.

## Where the files go

In Compose, `/home/thekernel` is the persistent `thekernel-home` volume.
The default state root is `$HOME/.cache/thekernel-targets` **in that
volume**. On a native hardware runner the same expression resolves under
the runner's own home. Only native commands accept `THEKERNEL_STATE_DIR`.
Keep build trees and disk images on persistent storage, not tmpfs.

| Under the state root | Purpose |
| --- | --- |
| `out/` | Guest filesystems and staged boot artifacts |
| `target/thekernel/` | Cargo outputs, separated by target and profile |
| `runs/` | Per-run console, kernel and runner output |
| `test-tmp/`, `source-cache/` | Test scratch and regenerable source inputs |
| `graphics-desktop/`, `graphics-downloads/` | Incremental desktop build and downloads |

`make clean` removes the first four rows, not the entire state directory.
It refuses to race a running product command. `make docker-clean` removes
the local development image, not the home volume. **Do not delete that
volume to clear a build cache**: the default [desktop home](graphics-rootfs.md)
is user data in the same volume.

## Where to change the build

[Make](../Makefile) forwards to [dev-run](../tools/dev/dev-run.sh), which
enters the container unless already inside it. The [CLI](../tools/thekernel.py)
parses options. [State](../tools/product_state.py) owns artifact paths,
locks and invalidation; [build](../tools/product_build.py) composes Cargo,
rootfs and ESP builders; [boot](../tools/product_boot.py) selects the VM and
run directory. Add inputs to the owning builder and its cache identity
together. Test rebuilding and reusing the variant before adding a shortcut.
