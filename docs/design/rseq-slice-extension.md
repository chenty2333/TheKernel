# Optional rseq slice-extension profile

The default TheKernel build matches the Linux 7.2.3 oracle with
`CONFIG_RSEQ_SLICE_EXTENSION=n`. The optional build enables the native
`rseq_slice_yield` syscall and `PR_RSEQ_SLICE_EXTENSION`; it has separate
kernel and Cargo artifact paths. Only optimized V2 registrations may opt in.
`rseq_slice_ext=0` disables grants at boot without unrecognizing the compiled
syscall, as in Linux's enabled build.

Build and boot the product profile, then run the program shown at the guest
shell. The program requires a real grant, a yield returning 1, and revocation
without another syscall; it does not accept the disabled ABI as a skip.

```sh
tools/thekernel.py build --profile shell --rseq-slice-extension --rootfs-transport drive
tools/thekernel.py run --profile shell --rseq-slice-extension --rootfs-transport drive --accel kvm --no-build
# In the guest:
/opt/thekernel-tests/portable/rseq-slice-differential
```

Build the paired Linux oracle separately from the default ABI oracle:

```sh
state="${THEKERNEL_STATE_DIR:-$HOME/.cache/thekernel-targets}/linux-7.2.3-rseq-slice"
mkdir -p "$state"
cat config/linux/7.2.3-q35-abi.config config/linux/7.2.3-q35-abi-rseq-slice.config > "$state/abi.config"
tools/build/build-linux-oracle.sh --cache "$state" --output "$state/build" \
    --config "$state/abi.config" --jobs 1
```

Run the same guest binary on that Linux build with an enabled boot profile.
Do not replace the default profile's negative differential with this probe.

Grants consume an observed pending reschedule on the outer return from a
user-mode hardware interrupt, not on an ordinary syscall or voluntarily
yielded return. A task-local grant expires at a CPU-local monotonic deadline
owned by the existing platform one-shot. An actual switch, a subsequent
reschedule, or another syscall revokes it. The profile uses the upstream
5 µs default; it does not expose Linux's optional debugfs tuning interface.
The IRQ decision declines a grant when the current address-space snapshot
cannot be acquired without waiting or when the word would require a secret
frame mapping window. Normal scheduling and the rseq return path still apply.
