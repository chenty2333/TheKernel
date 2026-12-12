# Debugging a boot or a request

Start in the run directory printed by the command. With the standard q35
serial setup the two files answer different questions:

| File | What belongs there |
| --- | --- |
| `console.log` (COM1) | Guest prompts, userspace output, KTAP cases and completion markers |
| `kernel.log` (COM2) | Kernel diagnostics, early clock messages and per-CPU capability reports |

A marker in the kernel log cannot satisfy the userspace test. If the
console ends before the first case, look at boot and panic messages first.
If it stops after the final case, check shutdown and the runner's exit
status. For a serial-less test, inspect the [framebuffer](graphics-rootfs.md)
instead. On physical machines the diagnostic UART may differ or be absent.

## Reproduce with fewer moving parts

```sh
make test SUITE=guest RUN_ARGS="--smp 4 --run-cpus 1 --memory 512M"
make test SUITE=guest RUN_ARGS="--smp 4 --run-cpus 4 --memory 512M"
```

These use the same CPU ceiling with different online counts. A failure
only observed under SMP is a lead, not proof of a race. For a userspace
reproducer, `make run ACCEL=tcg` gives you an interactive shell. Use
`--workdir` to choose a distinct directory in the execution environment.

## Control kernel logging

In the guest, inspect the current settings before changing them:

```sh
cat /proc/sys/kernel/log_filter
cat /proc/sys/kernel/log_stats
cat /proc/sys/kernel/printk
```

The filter controls which messages are captured. For example, use
`echo 'info,tk_kernel::file::io_uring=debug' > /proc/sys/kernel/log_filter`
for an isolated run, then restore the previous filter. The console level
controls which captured messages get printed. Raising it cannot recover
messages the filter rejected. The retained log is bounded, so a missing
early line may also mean the ring wrapped.

In kernel code give a record a severity and a target. Let the
[logger](../crates/ax/tk-axruntime/src/klog.rs) select the destination;
do not duplicate a message with a raw print to make a test see it.
[Log surface checks](../tools/ci/check_log_surface.py) track bypasses.

## Follow an io_uring request

This is a private, global trace facility. Use an isolated guest with
`CAP_SYS_ADMIN` in the initial user namespace. Clearing the buffer loses
earlier events.

```sh
cd /sys/kernel/tracing/io_uring
echo 0 > enable
echo > trace
echo 1 > enable
# Run the reproducer here.
echo 0 > enable
cat trace
cat dropped
```

Match `ring`, `slot` and `generation`, not just `user_data`. A completion
accepted by the kernel is not necessarily a CQE published to userspace;
look for the publication commit or rollback. Head movement alone does not
identify the request consumed. If events were dropped, shorten the capture
before drawing conclusions from a missing transition.
