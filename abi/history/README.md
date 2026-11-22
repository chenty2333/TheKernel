# Weekly x86-64 errno replay

The cohort is fixed at first-parent tip `296040a3` (2026-11-22 JST). Weeks are
Monday 00:00 to the following Monday 00:00, JST. Commits are bucketed by their
committer timestamp, and the last node on the **first-parent chain** within
each occupied week is selected. An empty week carries the preceding revision
and its result; it is not counted as another run. March 30 through November
22 contains 26 selected and eight carried rows, including the final week only
up to the pinned tip. Build results do not affect selection.

This is one finite, separately Linux-calibrated set, not a general Linux ABI
compatibility score. Every scored guest runs the same calibrated 435-case
static x86-64 probe and four companion construction controls, without a
filter or dynamic regeneration. Read the reference registry, captures and
acceptance receipt from `calibration/extended-435-linux`; the probe and
controls are the accepted binaries in the round4 cache. The ext image is
reflinked per attempt, and the frozen programs are added only to that private
copy. The guest records separate stdout, stderr and exit status for both
programs. The host validates that the ESP contains the selected build's ELF,
uses Q35 KVM at 1 GiB and four CPUs, and requires orderly guest shutdown.
BIOS/direct and UEFI boots are separate transport strata.

## Running the selected history

From the branch worktree:

```sh
python3 -I -B abi/history/replay.py --select
python3 -I -B abi/history/replay.py --next
python3 -I -B abi/history/replay.py --retry-discarded 65ec56c8
python3 -I -B abi/history/replay.py --report
```

Only run after the daytime handoff. Each invocation attempts **one** selected
revision: an explicit ID or the newest pending one with `--next`. There is
no host waiting for admission and no background loop or automatic retry.
The parent checks the OS/12 marker, local memory and space, and that a full
build plus boot can finish by 21:58 JST; it rechecks before boot. The build
and boot phases use separate guarded budgets of 900 and 315 seconds, named
`history-replay` and with their own acceptance paths. If available host
memory drops below 4 GiB while running, the parent requests teardown of
only its own guard. A return of 75 invalidates an interrupted stage even
if partial output exists. Explicit `--retry-discarded REV` starts a new
detached checkout, cache, image and output directory after an interrupted
attempt. It does not resume or overwrite the earlier attempt.
`--retry-prerequisite REV` is only for an explicitly supplied missing
dependency after a failed admission; it does not retry a guest that stopped.

Each revision uses its native build entry point: explicit drive-rootfs
product CLI where present, the August 24 CLI's implicit separate drive, or
the original Q35 shell Make target. The Q35/UEFI shell path first appears
in `a97b4058` (Aug. 16). Selected pre-UEFI snapshots with both the historical
x86-64 Q35 `-kernel` path and the `boot-shell` feature use their original
ELF-only Make recipe and BIOS/direct transport. For the first of these the
private image aliases the frozen BusyBox at the historical init path.
Earlier native x86 build targets can produce a build-only row. Do not run
their embedded competition plan in place of a shell. The lack of a suitable
shell/profile does not establish general historical build impossibility.
No historical source is patched to make it pass.

The version's locked dependencies are resolved offline from the installed
local Cargo source cache; compiled targets are never shared. Dated Rust
channels are not changed. A missing dated toolchain can be installed, using
the real timing guard, under `round4/history-replay/toolchains/<channel>/rustup`
with the minimal x86-64 target and native build components. A private
toolchain is used only with its adjacent `.accepted` receipt. The two older
floating `nightly` declarations use `nightly-2026-08-23`, the first dated
nightly pinned by the next selected revision, not a trial-and-error choice.
When an archived workspace resolves sibling Cargo paths, these come from the
exact local Git objects pinned by that version's CI, materialized below the
private attempt, not from current checkouts. A missing or ambiguous pin is
reported as an unavailable source dependency, not a compile error.
A pinned Cargo patch with a missing package or requested feature is an
incompatible source combination; do not substitute a later pin.
For the selected July BIOS revisions and the two June build-only attempts,
a receipt-bearing private Cargo home can supply only the exact,
SHA-256-verified registry archives in their archived locks. The replay still
builds offline with `--locked`. The native
BIOS platform config comes unchanged from the exact locked x86 crate, rather
than from the current product or an incompatible old Cargo helper.
The ELF-only build selects the host's native x86-64 GNU compiler and binutils
through the archived ext4 build's explicit tool environment, without installing
global compiler aliases.

Detached worktrees reside under `~/Worktrees/TheKernel/abi-history/`, and
disposable per-attempt products, Cargo targets, receipts and disks under the
branch's `round4/history-replay/` cache. The runner refuses to start an
attempt below 20 GiB free. Only review/clean your own regenerable per-attempt
build cache, after its guarded processes are done; neither original reference
inputs nor other branch/lane caches are replay outputs.

## Reading results

The selection table and new raw records are under:

```text
~/Documents/TheKernel/abi-results/round4/continuation/history/
```

Each actual attempted revision has separate build and boot streams, process
exit statuses, and the gate's receipts on successful phases. When a guest
starts, its console and command stream are also retained. Boot failure and
guest capture failure are distinct; failed construction controls and invalid
whole-probe observations are never compared. Build tooling/profile absence,
an unavailable offline dependency, a compiler/build failure, a timing discard,
and an unattempted week are also different statuses.

Only accepted, complete captures with passing controls can contribute
numeric matches or disagreements. A returned ENOSYS in such a case is
normally a calibrated difference, not a skip; this replay supplies no
historical unsupported-profile waivers. Leave cells blank for unscored
attempts. Carried rows display the status of their same revision, not another
measurement. A complete observation or an independently resolved chronology
does not prove the cause or source location of a disagreement.

The 2026-09-21 guest stopped; no score and no repeat. Older unqualified
snapshots can only receive a normal shell boot and shutdown, without the
probe or construction controls installed. A successful boot-only sample
does not establish a comparable denominator.
The 2026-07-13 guest also stopped during its ordinary BIOS boot; no repeat.
The adjacent 2026-07-20 sample is limited to its build, without boot.
