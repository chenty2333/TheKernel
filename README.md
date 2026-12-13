# TheKernel

TheKernel is an x86_64 operating system written in Rust. It runs unmodified
Linux programs on its own kernel. Boot a BusyBox shell or build a
[Weston desktop](docs/graphics-rootfs.md#use-the-desktop).

[ArceOS-derived mechanisms](crates/ax/) and [Linux ABI components](crates/linux/)
link into one monolithic kernel. You can test a component in isolation
without booting a VM. To check what an application sees, run the same
userspace tests on TheKernel and Linux.

[Handbook](docs/README.md) · [Components](docs/components.md) ·
[Linux ABI](docs/abi.md) · [ABI experiments](abi/README.md) ·
[Benchmarks](docs/benchmarks.md)

## Boot a shell

On an x86_64 Linux host with Git, Make and Docker Compose v2:

```sh
git clone https://github.com/chenty2333/TheKernel.git
cd TheKernel
make bootstrap
make run ACCEL=tcg
```

The first run builds the development image and downloads the pinned tools.
At the guest prompt, try `uname -a`, then `ls -l /proc/$$/fd` to see where
the shell's file descriptors point. Type `exit` to shut down.

The reference machine is QEMU q35 with UEFI. TCG works without KVM.
If you have access to `/dev/kvm`, use `make run` for hardware acceleration.
[Physical hardware](docs/hardware.md) support is experimental. For a guest
compiler or a desktop image, see [Building and running](docs/build-workflow.md).

## Follow a system call

What if `pipe2` can't write the two file descriptor numbers back to the
caller? The [handler](kernel/src/syscall/fs/pipe.rs)
reserves both numbers but installs neither descriptor until the copy
succeeds. If it fails, the [descriptor table](crates/linux/fd/src/managed.rs)
releases both slots.

[Trace the failure path](docs/components.md#when-does-a-file-descriptor-become-visible)
or choose a test after `make bootstrap`:

```sh
make test PACKAGE=tk-linux-fd  # descriptor table on the host
make test PACKAGE=tk-kernel    # kernel integration on the host
make test SUITE=guest          # system tests in QEMU with TCG
make test SUITE=abi            # paired TheKernel and Linux guests, requires KVM
```

Run `make` for the command list. Use `make plan` (host Python 3) to preview
the daily checks and `make verify` to run them. The [testing guide](docs/testing.md)
explains what each suite covers. A daily pass does not establish Linux
compatibility or performance parity.

## Licensing

TheKernel's own sources are under [Apache-2.0](LICENSE). Upstream components
retain their own licenses. The default image includes GPL-licensed code;
the root license does not describe the whole binary. See [NOTICE](NOTICE),
[component licensing](docs/licensing.md) and [source origins](docs/upstream-provenance.md).
