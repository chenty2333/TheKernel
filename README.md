# TheKernel

TheKernel is an x86_64 operating system written in Rust. It runs unmodified
Linux userspace on a monolithic kernel built from ArceOS-derived mechanisms
and independently testable Linux components. The reference machine is QEMU
q35 with UEFI. Physical hardware support is experimental.

## Boot a shell

On an x86_64 Linux host with Docker Compose v2, Git and Make:

```sh
git clone https://github.com/chenty2333/TheKernel.git
cd TheKernel
make bootstrap
make run ACCEL=tcg
```

The first run builds the development image and downloads the pinned tools.
At the guest prompt, try `uname -a` and `ls /proc/self`. Exit the shell to
shut down. Use `make run` for KVM when the host exposes a usable `/dev/kvm`.
For a native compiler or the Weston desktop, see [Building and running](docs/build-workflow.md).

## Change a component

```sh
make test PACKAGE=tk-linux-ipc  # one package, with the host suite's settings
make test SUITE=guest          # boot the system tests under TCG
make plan                      # inspect the daily verification stages
make verify                    # run them
```

Run `make` for the command list. [Testing](docs/testing.md) explains when
to use host tests, a product boot or a paired run against Linux. A passing
daily run does not establish Linux compatibility or performance parity.

## Read the code

Start at [kernel entry](kernel/src/entry.rs) for boot, or the
[syscall boundary](kernel/src/syscall/mod.rs) for a request. The
[component guide](docs/components.md) follows state across that boundary.
The [ABI guide](docs/abi.md) explains how dispatch, known differences and
guest observations are recorded.

[Documentation](docs/README.md) · [Benchmarking](docs/benchmarks.md) ·
[ABI research tools](abi/README.md)

## Licensing

TheKernel's own sources are under [Apache-2.0](LICENSE). Upstream components
retain their own licenses. The default image includes GPL-licensed code;
the root license does not describe the whole binary. See [NOTICE](NOTICE),
[component licensing](docs/licensing.md) and [source origins](docs/upstream-provenance.md).
