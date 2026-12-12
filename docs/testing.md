# Testing

Use `make test` for **one suite** and `make verify` for a **sequence of
checks**. To see the actual sequence and stage timeouts without starting
Docker, run `make plan TIER=daily`. A plan is not a test result.

## Start with the smallest useful test

```sh
make test PACKAGE=tk-linux-ipc
make test PACKAGE=tk-kernel
make test SUITE=guest RUN_ARGS="--smp 4 --memory 512M --accel tcg"
```

The first command exercises the component on the host. The second runs
the integration crate's hosted configuration. The third boots a product
kernel. Use it when correctness depends on the scheduler, page tables,
device behavior or the userspace boundary. Pass VM options for a test in
`RUN_ARGS`; the shortcut variables for `make run` do not select a test VM.

| `SUITE` | Scope and prerequisites |
| --- | --- |
| `host` (default) | Python tests, selected Cargo packages, then hosted kernel tests. `PACKAGE` restricts this to one exact host-tested package. |
| `tools` | Only the Python tests, including the standalone ABI tools. |
| `guest` | QEMU system suite. Default TCG; checks KTAP, completion and shutdown. |
| `cpu` | KVM CPU capability checks, including the kernel diagnostic channel. |
| `abi` | Static prerequisites plus [paired Linux and TheKernel guests](abi.md), KVM required. |
| `apps` | [Prepared rootfs and explicit accelerator](../tests/guest/apps/README.md). TCG is diagnostic only. |
| `graphics` | [Prepared graphics rootfs and screenshot path](graphics-rootfs.md). |
| `fbcon` | [Firmware framebuffer](graphics-rootfs.md), no serial success shortcut. |

A single package keeps the same features, linker and test thread settings
as a full host run. Mechanism and Linux ABI packages participate by layer;
platform packages must declare `package.metadata.thekernel.host-test.selected`.
The kernel has a separate feature set. See [host selection](../tools/product_suites.py).
A workspace-wide `cargo test` unifies features and is not equivalent.

## Verification tiers

| `make verify TIER=…` | What must pass |
| --- | --- |
| `static` | Whitespace, dependency layers, module edges, log calls, dispatch and ABI declarations, errno census, test bindings and graphics configuration. No kernel build or VM. A cold checkout may fetch sources. |
| `daily` (default) | Toolchain and image checks, the static checks, host suite, product build, boot image and stack checks, lint, TCG guest and framebuffer tests. |
| `full` | Daily plus a Buildroot graphics image and a Pixman rendering check. |
| `hardware` | Separate KVM lane: CPU and full ABI suites. **Not** part of `full`; **not** a physical board test. |

[CI](../.github/workflows/ci.yml) runs daily for pull requests and pushes to
`main`. Scheduled runs consider full and hardware separately. A skipped
runner is not a hardware pass. On a provisioned native KVM host the entry
point is `./tools/thekernel.py verify --tier hardware`.

## When something fails

1. Find the first failing stage. [The plan](../tools/verification.py) fixes
   its command and timeout. Run that command inside the [development
   shell](build-workflow.md) with the same memory, CPU count and profile.
2. For a guest failure, read [both logs](debugging.md) in the printed run
   directory. Distinguish a missing boot marker, a failed test and a guest
   that never shut down. Rebuild if you changed an input.
   A `not ok` case suppresses the success marker. The runner reports the
   first failing case as well as the VM exit. `--allow-skip` is for guest
   previews: the plan must still be complete and no case may fail.
3. Keep the failure visible. A filtered ABI run, a diagnostic boot, or a
   retry that happens to pass is not a replacement for the failed tier.

`make lint` checks the product configuration and selected graphics crates.
`make lint-strict` additionally asks for workspace linting with warnings
denied; it is not the daily gate. Benchmarks never substitute for tests.
