# Linux ABI: what is actually checked?

The target is the native x86_64 ABI of the Linux release in
[linux-abi.toml](../config/linux-abi.toml). A dispatch arm, a source review
and a successful boot answer different questions. Use the one that matches
the claim.

## Follow a syscall

Take `utimensat`. Find its numbered cell in
[linux-contracts.toml](../config/linux-contracts.toml), follow the
`contract` ID and compare `sys_utimensat` and `update_times` in
[fs/ctl.rs](../kernel/src/syscall/fs/ctl.rs). Check where an error is
**returned**, not just where it is computed. A bad timestamp can be decoded
early but reported only after resolving the path. A test with one bad
argument cannot establish which error wins when both are bad.

| Source | Question | Limit |
| --- | --- | --- |
| [Dispatch](../kernel/src/syscall/dispatch.rs) and [inventory](../config/linux-abi.toml) | Is this number routed, or explicitly unsupported? | A routed handler can still reject particular requests. |
| [Product contracts](../config/linux-contracts.toml) | What behavior, limitations and test bindings does the implementation declare? | `implemented` can still have validation gaps. `partial` records a known difference. |
| [Independent errno models](../abi/linux-x86_64/README.md) | Which conditions and error priorities are modeled for Linux? | Entry checks are not a complete audit of later provider failures. |
| [Guest registry](../tools/qemu_runner/abi_differential.py) and [portable programs](../tests/guest/portable/) | Which assertions must both guests produce? | Only a run establishes their outcomes. The [system suite](../tests/guest/system-init.c) also runs programs outside this registry. |

## Change behavior and test it

1. Check the affected Linux path for the pinned release. Update the product
   declaration, including stale limitations, when changing the handler.
   For a reference-model correction, explain it from Linux independently of
   the product result. Keep source citations in `Linux path:line` form.
2. Add a focused case. For precedence, include each error by itself and
   the combination. Make setup failure distinguishable from a syscall
   result. Bind the assertion in the registry and the cell.
3. Run `make verify TIER=static`. The [static gate](../tools/ci/linux_abi_gate.py)
   checks routing, model consistency and allowed gaps. The [binding
   check](../tools/ci/check_abi_contracts.py) cross-checks registered
   assertions and sources. A passing allowlist is not proof of correctness.
4. Run `make test SUITE=abi` on KVM. Check the printed scope and both
   guest logs. `make verify TIER=hardware` also runs CPU tests and clears
   any program filter. Do not describe a filtered reproduction as a full run.

The Linux shell oracle boots with `no5lvl` to match TheKernel's four-level
address bounds. Rebuild old ESPs before using `--no-build`. The hosted KVM
tier runs every program. Only if **both** guests lack shadow stacks in CPUID
and in their advertised features may they instead verify `EOPNOTSUPP` for
both valid and invalid requests. That result is reported separately from
the supported mapping and protection contract. Exit 77, a missing assertion
or a mismatch between guests always fails. The default ABI suite and
`hardware` tier still require the supported path.

The static gate can fetch a sparse release tree for the syscall table. To
check file and line ranges, supply a **full** reference checkout visible
in the execution environment:

```sh
python3 tools/ci/linux_abi_gate.py all --final --linux-tree "$linux_tree"
python3 abi/linux-x86_64/census.py --format summary
```

Confirm the gate names the intended tree. Range checks cannot tell whether
a citation supports the text. A census counts modeled checks, not calls
executed. For standalone comparisons see the [research tools](../abi/README.md).

### Optional rseq profile

`make test SUITE=abi RUN_ARGS=--rseq-slice-extension` builds a separate
enabled kernel and [Linux configuration](../config/linux/7.2.3-q35-abi-rseq-slice.config).
It checks registration, an IRQ grant and yield, expiry, revocation and
unregister on both guests. It does **not** run the default ABI suite.
Do not pass `--allow-skip` or `THEKERNEL_ABI_PROGRAMS` to this profile.

## Recorded application observations

These excerpts retain the original wording from earlier guest runs. They
explain the probes in [linux-app-interfaces.toml](../config/linux-app-interfaces.toml);
they are **not** reports of current failures or whole-application passes.
The static check binds each excerpt to its consumer, provider and system
test. Run `make test SUITE=guest` to exercise the current probes.

### pmap — mapping rows

> Actual Alpine pmap -x exits0 but emits only totals

In the recorded Alpine run, mapping headers and RSS were present, but
procps expected a numeric `Swap` field before printing a row. The
[smaps probe](../tests/guest/tools/proc-smaps-swap-smoke.c) checks the
per-mapping output. A successful process exit alone missed this difference.

### lspci — PCI resources

> `-vvv` prints `pcilib: Cannot open .../resource` for each function.

The USB-backed QEMU run returned success despite this diagnostic.
The [PCI sysfs probe](../tests/guest/tools/pci-sysfs-smoke.c) exercises
the resource file, not every PCI feature or physical device.

### lsns — namespace descriptors

> lsns now returns0 and lists the eight initial namespace types plus the live
> child user namespace, but emits three Unsupported ioctl NS_GET_NSTYPE warnings.

The observation concerned file identity as well as the ioctl. Distinguish
a procfs symlink from the opened namespace it names. The [namespace
probe](../tests/guest/tools/namespace-relationships-smoke.c) checks
relationships and descriptor behavior, not all of util-linux.
