# Optional rseq slice-extension profile

The default TheKernel build matches the Linux 7.2.3 oracle with
`CONFIG_RSEQ_SLICE_EXTENSION=n`. The optional build enables the native
`rseq_slice_yield` syscall and `PR_RSEQ_SLICE_EXTENSION`; it has separate
kernel and Cargo artifact paths. Only optimized V2 registrations may opt in.
`rseq_slice_ext=0` disables grants at boot without unrecognizing the compiled
syscall, as in Linux's enabled build.

Run the enabled compatibility lane on both guests with one command:

```sh
tools/thekernel.py test --suite abi --accel kvm --rseq-slice-extension
```

This is not the default ABI suite. It runs the same `rseq-slice-differential`
binary on both guests and requires all five assertions: V2 registration and
prctl, a real IRQ grant and a yield returning 1, expiry without a syscall,
revocation by another syscall, and unregister clearing opt-in. It checks the
exact Linux 7.2.3 boot and clean shutdown on both guests. Neither
`THEKERNEL_ABI_PROGRAMS` nor `--allow-skip` is accepted in this lane. The
default ABI suite still requires `rseq-differential`'s disabled-profile
assertion.

The command builds Linux with the default ABI configuration plus
`config/linux/7.2.3-q35-abi-rseq-slice.config`. The helper can also build that
oracle independently:

```sh
tools/build/build-linux-oracle.sh --rseq-slice-extension --jobs 1
```

To rerun without rebuilding, keep the same product variant (including memory
and SMP) and supply `--no-build --linux-kernel PATH` with the enabled `bzImage`
matching `out/linux-7.2.3/abi-rseq-slice.esp` in the state directory. If the
product was built with `--rootfs PATH`, pass the same image; each guest gets a
private copy. The enabled oracle has a separate build cache, and logs go under
`runs/abi-rseq-slice` by default.

Grants consume an observed pending reschedule on the outer return from a
user-mode hardware interrupt, not on an ordinary syscall or voluntarily
yielded return. A task-local grant expires at a CPU-local monotonic deadline
owned by the existing platform one-shot. An actual switch, a subsequent
reschedule, or another syscall revokes it. The profile uses the upstream
5 µs default; it does not expose Linux's optional debugfs tuning interface.
The IRQ decision declines a grant when the current address-space snapshot
cannot be acquired without waiting or when the word would require a secret
frame mapping window. Normal scheduling and the rseq return path still apply.
