# Linux ABI contracts and differential coverage

The target is the native x86_64 Linux **7.2.3** syscall interface. Routing,
implementation limitations, source review, and observed runtime behavior are
separate facts. None should be inferred from the others.

## Owning files

- `config/linux-abi.toml` pins the release and its syscall table, independently
  declares ordinary/ENOSYS routing, and records routing totals.
- `abi/linux-x86_64/errno.toml` owns the structured Linux errno oracle, with
  no TheKernel implementation or test claims.
- `config/linux-contracts.toml` owns product contracts, per-syscall claims,
  validation gaps, implementation limitations, and shrink-only baselines.
- `tools/ci/linux_abi_gate.py` checks the table, dispatch, contract schema,
  bindings, source citations, and static prerequisites. It requires an exact
  contract-ID join between the product ledger and the independent errno oracle.
- `tools/qemu_runner/abi_differential.py` owns the registered guest programs,
  required cases/assertions, completion markers, and syscall-to-case bindings.
- `tools/ci/check_abi_contracts.py` checks markers in both directions and
  attributes registered programs to ledger cells.

The runtime registry now binds every ordinary handler number to an explicit
case. This means **finite behavioral assertions exist**, not that every syscall
argument, provider, failure mode, or race is covered. Several numbers can share
one meaningful case—for example raw fork/clone/vfork return state and exit
status in the ptrace lifecycle program. Incidental setup calls are not enough
to justify such a binding.

## Ledger meaning

A `[[contract]]` records flags, native structures, multiplexed commands,
provider ioctls, errno order, usercopy, state, concurrency, and teardown. A
`[[cell]]` links a syscall number/name to its contract, actual handler,
conditional feature, tests, validation gaps, and limitations.

- `implemented` must not conceal a known behavioral divergence. It may still
  carry validation gaps.
- `partial` must state its concrete implementation limitations.
- `explicit-enosys` must match the dedicated dispatch route and the independent
  routing inventory. A disabled Linux configuration is not evidence that an
  enabled feature is unimplemented upstream.
- `validation_gaps` describe missing evidence. Registration, compilation,
  native-host execution, and a fresh matched guest run are different stages.
- `limitations` describe implementation differences, not missing tests.

`[progress]` is recomputed from cells. A passing static gate never proves that a
guest ran. Likewise, adding one passing case does not remove an unrelated
limitation or retire the full-runtime debt for that syscall.

## Source review and baselines

References use `Linux path/to/source.c:start-end` against the pinned release.
The local routing checkout may contain only the syscall table; its exact
tracked source remains readable with `git show HEAD:<path>`. Verify its tag
before using it. A full source tree can be supplied to the gate for citation
checking. A source location does not by itself establish an errno audit: an
entry-point provenance note and a reviewed sequence of checks have different
scope.

The four `[ratchet]` lists are shrink-only:

- `uncited_contracts`: records without a pinned-source reference.
- `unreviewed_errno_order`: records whose ordering remains explicitly
  unreviewed. A citation must not be used to disguise this placeholder.
- `final_static_allowlist`: declarations still needing review or runtime
  evidence under `--final`.
- `unbound_programs`: registered programs not yet attributed to a ledger cell.

Retire a baseline entry only when its specific debt is resolved. Do not change
`validation_gaps` to `explicit-none` merely because the registry can find the
program.

## Added boundary and lifecycle programs

The focused programs cover different boundaries rather than promising complete
syscall conformance:

- `io-mpx`: poll/select/epoll admission, native records, ready-state copyout,
  temporary-mask restoration, and output-fault retry.
- `robust-list`: registration, ordered length/head copyout, and actual robust
  owner-death cleanup for list and pending entries on raw `exit`.
- `mm-lifecycle`: anonymous remap contents/unmap, shared file-offset aliases,
  munlock accounting, retained secret memory, and feature-matched pkey state.
- `task-admission`: comparison of retained OFDs, internal uprobe syscall
  rejection, and capability-denied task operations. Yield return is not a
  scheduling-fairness measurement.
- `security-boundary`: child-local seccomp enforcement, user-mode userfaultfd
  negotiation/range state, BPF ARRAY lifetime, and software perf counter state.

The local continuation run executed the 60-program registry twice without a
filter on the same q35 KVM candidate and Linux 7.2.3 reference. All 310 cases
and 1,822 required assertions passed on each guest in each run, including the
enabled shadow-stack data path. The independently repeated zombie test uses
WNOWAIT to observe an unreaped task. These are observations of this registry
and machine, not proof of every possible interleaving or provider.

## Reference profile and hardware

`sysfs-catalog` requires `CONFIG_SYSFS_SYSCALL`; `kexec-file-admission` requires
`CONFIG_KEXEC_FILE`. The latter submits only invalid descriptors/flags, an
empty non-image file, and capability-denied calls. It never installs a valid
image, unloads one, modifies a crash image, or reboots.

`shadow-stack` requires `CONFIG_X86_USER_SHADOW_STACK` **and** effective CET
support. It checks CPUID and the committed `user_shstk` advertisement used by
Linux and TheKernel. Only a real mapped restore token, normal-write fault, and
teardown produce its success markers. If the effective feature is absent, it
checks `EOPNOTSUPP` and exits 77 without a supported-path success. The ordinary
runner rejects that result; it is not a skip or an empty pass.

The rseq slice extension remains a separately described disabled profile.
Normal rseq restart coverage does not implement grants, expiry, revocation,
or the enabled slice-yield protocol.

A different host release is useful for finding probe mistakes but is not the
7.2.3 oracle. For example, external `uprobe` admission differs on the native
7.3.3 host. Restricted host BPF/perf permissions must fail rather than silently
substitute a permissive or disabled-profile assertion.

## Running the existing workflow

Static checks, which do not boot guests:

```sh
nice -n 19 python3 tools/ci/linux_abi_gate.py schema --final
nice -n 19 python3 tools/ci/check_abi_contracts.py
nice -n 19 python3 -m unittest tests.qemu_runner.test_abi_differential
```

For a focused paired run, use the ordinary runner with its explicit filter and
an isolated persistent state directory. An example for two programs is:

```sh
nice -n 19 env CARGO_BUILD_JOBS=1 \
  THEKERNEL_STATE_DIR=/home/ava/.cache/thekernel-targets/refactor-engineering \
  THEKERNEL_ABI_PROGRAMS=io-mpx,robust-list \
  python3 tools/thekernel.py test --suite abi --smp 4 --accel kvm
```

Omit the filter for the full registered suite. A filtered success is reported
as partial coverage; it must not be presented as full acceptance. Use the
matching configured Linux image and the same root filesystem for both guests.
Build/cache directories and guest images belong under `/home`, never tmpfs.

### Executable errno priority
In `abi/linux-x86_64/errno.toml`, the required `[contract.errno_model]`
describes **report** order, not the order values are fetched. Each check names
its errno, argument (or named process resource), condition, and a Linux 7.2.3
source line. `report_at` locates a deferred result consumer. For example,
`openat` imports the filename before allocating a descriptor; it only returns
the saved filename error if reservation succeeded. A bit check records its
numeric `mask` and whether bits outside it, or all named bits, trigger the
error. Adjacent rows with the same `unordered` label do not promise an order
among themselves. `no_errno` and `noreturn` require an empty check list and a
source location. `restores_context` covers trampolines whose nominal return register is restored user state rather than a syscall error. A `zero_extended_i32` result encoding describes a 32-bit logical error returned zero-extended in RAX; it is not an ordinary libc errno fixture. `entry_subset` is explicitly not a complete syscall contract.

A supported `fixture` builds a fixed invalid input or process state; it does
not supply the expected errno. `python3 tools/ci/errno_priority.py --write`
regenerates the portable program. Single conditions check the fixture;
compatible pairs with distinct errors test the order in the spec. Cases
whose outcomes are indistinguishable or unspecified do not count as priority
comparisons. The runner has an independent inventory: removing a check or
assertion must not silently shrink acceptance. The standard ABI gate rejects
stale generated code. Each program must publish one numeric result per
registered observation, within its watchdog interval and before the
completion record. The runner checks both guests' reported expectations
against the model and checks case markers and exit status against the numeric
results even when both report success. On a completed pair the pinned Linux
result determines whether the kernel differs and whether the contract
differs. Both can be wrong; an incomplete boot/program is neither finding.
