# Matched trial: does Linux calibration help handler implementation?

**Status: protocol only.** No trial worktree, calibration run, model session,
or hidden evaluation has been started from this protocol. The evaluation
material and this document are for the evaluator, not for the trial agents.

The intervention is what the model receives at the start of the same task:
reimplement bounded x86_64 TheKernel syscall handlers against existing
kernel mechanisms. The trial does not measure writing a kernel from scratch,
or the accuracy of a full Linux ABI specification.

## Arms and unit of comparison

| Arm | Supplied material, in addition to common inputs |
| --- | --- |
| A | Linux 7.2.3-calibrated spec excerpt and its generated tests |
| B | Committed, frozen **pre-calibration** spec excerpt and tests generated from that exact revision |
| C | Neither supplied spec nor generated tests |

B must be a genuine prior snapshot. Freeze it outside the trial before
calibration or identify the authentic committed precursor; do not reconstruct
a deliberately less accurate B after inspecting the calibrated results.
Freeze A after calibration, before assigning trial IDs. Use equivalent
formats and the same projection/generation conventions in A and B; retain any
real resulting differences rather than manually equalizing test counts.
If the selected excerpt and tests are identical in both arms, there is no
calibration contrast for that handler; report this before enrolling the set.

Use at least **three randomized blocks** of A/B/C (nine independent runs).
Every run implements the whole fixed handler set; observed cases and syscall
results are not independent replications. Before launch, assign opaque run
IDs, randomize the order of A/B/C within each block and fix the allocation.
Use the same prompt, model snapshot, reasoning effort, service tier, tool
interfaces and resource caps. Only the supplied files change. Within a block
keep host load and launch conditions comparable. Don't relay results, patches,
hints or agent chats between runs. The agents naturally know what files they
can see; hide the arm label and hypothesis from them and keep scoring blind
to arm allocation until verdicts are finalized. This is not double-blind.

All arms get the same pinned man pages, clean Linux 7.2.3 source snapshot
and matching Linux guest. All may consult that source or write and execute
their own ordinary tests using the same guest tool. None gets open Internet,
repository/host search, or LTP access. A/B get their own visible generated
tests as a local development aid; passing those is not a scored outcome.

## Candidate handler set and exact reconstruction boundary

The following eight existing handlers span different entry decisions.
Each has a source-linked contract row in [the spec](../linux-x86_64/errno.toml)
and ordinary candidates in the [pinned LTP syscall inventory][ltp-cases].
This nominates the set, not a verified final inventory. Admit it only after
both treatment excerpts are recoverable and independent Linux holdouts exist
for all eight. Do not choose candidates based on trial performance.

| Handler to replace with an identical explicit ENOSYS stub in all arms | Remove in the common trial tree | Keep as substrate |
| --- | --- | --- |
| `sys_pipe2` in `kernel/src/syscall/fs/pipe.rs` | Its whole body, the `PipeFlags` declaration and derived policy comments, the private `copy_then_install` helper, and the in-file test module that spells out the transaction | Dispatch for `pipe2` and the `pipe` alias; `Pipe` backend, generic descriptor reservation/publication and usercopy APIs |
| `sys_readlinkat` in `kernel/src/syscall/fs/ctl.rs` | Its whole body, including nested `write_readlink_result` and source/order comments | Dispatch/signature, the forwarding `sys_readlink` wrapper, generic pathname lookup, VFS location and usercopy APIs |
| `sys_eventfd2` in `kernel/src/syscall/fs/event.rs` | Its whole body and handler-private `EventFdFlags` declaration and comments | Dispatch including `eventfd` alias; `EventFd` / `EventFdSnapshot` backend, generic fd installation and readiness APIs |
| `sys_dup3` in `kernel/src/syscall/fs/fd_ops.rs` | Native body, handler-private flag definitions/tests, plus any unequal-fd dispatch branch in `dup2` that independently spells out the target policy rather than forwarding | Shared managed-fd-table replacement and close notifications; retain the independent equal-fd behavior of dup2 |
| `sys_rt_sigpending` in `kernel/src/syscall/signal.rs` | Native adapter, its size policy helper and tests; ensure no copy of the size/empty rules is reachable through another entry | Signal-state APIs (thread/process, mask), generic usercopy |
| `sys_getrusage` in `kernel/src/syscall/resources.rs` | Native adapter and tests revealing validation order/selector behavior; exclude fixtures and docs with expected errors | Generic CPU, fault and usage accounting; shared type and ABI encodings |
| `sys_timerfd_create` in `kernel/src/syscall/fs/timerfd.rs` | Native creation adapter, private creation flags and creation-specific tests; do not expose its transaction as a convenience wrapper | Shared timerfd backend, timer clock and fd-table APIs |
| `sys_getitimer` in `kernel/src/syscall/time.rs` | Native adapter and tests revealing lookup/copy order. Withhold any alias containing an intact copy | Timer-value conversion, shared process timer state and generic usercopy |

Aliases remain as forwarding entry points, not alternate implementations.
The assignment permits only these handlers and new handler-private helpers,
plus each agent's own local tests. Keep dispatcher wiring, shared
mechanisms, profiles, build/test tools and held-out evaluation immutable.
The grader applies the permitted implementation diff to a pristine evaluator
tree. A change to a shared backend, dispatch to bypass the stub, or modification
of evaluator checks is not a valid completion. Scope read/write and application
results as reachability and behavioral checks of a reconstructed handler
with the *existing* mechanism, not evidence that the mechanism was rewritten.

## Freeze and isolate before launch

1. **Linux first.** Keep Linux calibration inputs separate from holdout inputs.
   Freeze the oracle kernel/config, same underlying userspace and credentials,
   filesystem/profile, and fixed test budgets. Calibrate A against that guest
   without inserting holdout cases into A. On clean Linux, validate each
   eligible holdout's preconditions, result and actual handler reachability.
   Privately check the original TheKernel and the common stub: at least one
   eligible positive holdout per handler must distinguish the stub from Linux.
   Unrelated failures in the unmodified product are not handler effects; fix
   the fixture or mark the case inadmissible before allocating run IDs.
2. **Build a common source-only projection.** Each run uses its own directory
   and fresh Git repository/branch based on the same sanitized root, with no
   original object database, remotes, alternates, tags, reflog history,
   worktree links or submodule checkout pointing to host history. A linked
   `git worktree` of the live repository is not isolation. Export only
   reviewed paths from the sanitized tree. Keep the protocol and evaluator
   tree outside all run mounts. Start each run with a fresh context, isolated
   HOME and tool state, no plugins/MCP, session resume, installed skills or
   memory linking to the live checkout or sibling runs.
3. **Remove leakage in the projection and its dependencies.** Audit reachable
   files for alternate provider bodies, executable paths, private helper
   twins, source-line excerpts/ordering comments, ABI tables, generated C
   fixtures, and docs/CI lists that embed scoped assertions. In this checkout,
   inspect `abi/linux-x86_64/`, `config/linux-contracts.toml`, the generated
   errno header, `tests/guest/portable/` (including eventfd, fd-lifecycle and
   fs-ABI cases), baseline snapshots, and the ABI runner's hard-coded contract
   lists. Strip relevant copies from the common projection, and do not expose
   the untouched tree via workspace symlinks, package-vendor caches, debug
   binaries, .state, CI logs, images or host cache directories. Retain shared
   APIs/implementation needed to build, not an equivalent handler answer.
   A/B receive only their own excerpts and fixtures; C must not be able to
   regenerate these from accidentally retained inputs. Universal Linux
   source and headers are intended common information, not leakage.
4. **Enforce outside the prompt.** Run the tools in an OS-enforced isolated
   environment with minimal read-only toolchain/dependency mounts, one writable
   source/build area per run under `/home`, no host HOME/agent sockets, no
   inherited credentials, and no network from the agent's shell/guest.
   Use a separate model-client broker for authorized inference; only that
   broker gets provider credentials. Broker-approved guest operations must
   resolve all arguments within the isolated inputs, never mount host roots,
   and give no route from the development guest to LTP or the evaluator.
   Do not share compiled objects with original TheKernel, calibration,
   between-run state, or the evaluator. Use user-owned disk, not `/tmp` or
   `/dev/shm`, for worktrees, guest images and build output.
5. **Prove the path on inert inputs first.** A no-model dry exercise must show
   the same broker actually performs isolated read/edit/build and Linux guest
   feedback, rejects attempts to read inert sentinel files in sibling,
   host, LTP, or evaluator locations (including via Git, symlinks and guest
   file paths), and blocks egress except the separate authorized model
   connection. Confirm no credentials/plugins are available inside, no
   original implementation or holdout binaries are visible, and all three
   projections build under the same mechanisms. Validate the clean stub
   admits the same evaluation transport before spending model budget:
   bootstrap and verdict collection must not depend on a working handler
   under trial, including via legacy aliases. If this cannot be shown,
   reject the set before allocation rather than silently restoring an alias.
   A failed isolation or calibration gate blocks all trials.

### Feasibility checked without launching anything

Read-only host inspection found `podman`, `bwrap`, `unshare`, QEMU and a
`/dev/kvm` device; the user has subordinate UID/GID ranges and the kernel
reports enabled unprivileged user namespaces. A local Linux 7.2.3 source tree
and existing build cache are present. This shows components are available,
not that a combined rootless/container + guest broker can boot with the
required restrictions. The usual `~/.local/bin/codex` launcher imports host
connector credentials, so running it from another directory is not an
eligible harness. No existing eligible integrated runner was demonstrated;
KVM access from the isolated environment, offline dependency closure, the
no-model dry exercise, and Linux calibration remain unverified. No container,
model, compiler or guest was started to inspect feasibility.

## Hidden scoring

Use three held-out strata. Fix the eligible cases and expected comparison
predicates using Linux only, before exposing A or running any agents.

- **LTP:** choose ordinary upstream cases from the fixed release, separately
  reviewed for relevance and harmlessness. Keep source, case names, options,
  logs and binaries evaluator-only. Account by exact invocation using
  [the LTP importer](../ltp/README.md); list Linux non-PASS exclusions and
  distinguish TIMEOUT, BROK, CONF and missing/unexecuted records.
- **Real programs:** use unmodified pinned application binaries. Candidate
  discovery: a BusyBox shell pipeline with observable output/exit for
  `pipe`/`pipe2`; BusyBox `readlink` on a fresh symlink tree for
  `readlink`/`readlinkat`; nginx epoll-notification startup and an HTTP
  content check for `eventfd`/`eventfd2`. nginx feature switches can make
  this path absent or allow a fallback, so require a Linux syscall trace of
  the exact app/profile plus a grader assertion that the relevant result
  succeeded on target; HTTP success alone doesn't suffice. The same rule
  applies to libc wrappers: only the chosen syscall or a documented alias
  wired to the stub is eligible. A workload with no matching call is not
  coverage. Freeze file content, exit-status and state predicates, not FD
  numbers or timing. The current apps packaging contains nginx, not proof
  that its selected binary or profile reaches the path. For the additional five
  handlers, screen a shell redirected pipeline (`dup3` vs `dup2` matters), Python's
  `signal.sigpending` and `signal.getitimer`, GNU time's rusage reporting,
  and an existing event-loop program with timerfd enabled. An app-level
  substitute that never enters the syscall is not an eligible hidden check.
- **New spec-derived inputs:** an evaluator-only author constructs fresh
  benign inputs that are neither calibration probes nor emitted A/B tests.
  Audit overlap by normalized syscall, argument equivalence class,
  setup/state, and expected observable, not merely filename or seed.
  Exercise new combinations or previously untested state classes, not
  cosmetic renamings. Validate observations on Linux independently of the
  spec; the spec alone is not the oracle. Do not reveal these inputs or the
  exact external workloads to the agents.

Compare all eligible cases against the same Linux anchor. Record **agree**
if all required observables match, **differ** if valid target execution
definitively disagrees, **unsupported** only when a Linux-supported case
produces explicit verified target nonimplementation, and **unresolved**
when no valid verdict is possible (e.g. transport error, absent execution,
harness timeout or ambiguity). Preserve raw categories such as CONF,
TIMEOUT and BROK beside those classifications. Expecting an errno and
getting it can be agreement; arbitrary CONF, ENOSYS without verified scope,
and missing output are not blanket evidence of unsupported ABI. Show fixed
and observed denominators by stratum and syscall. Do not silently lower
them to omit failures or rerun individual arms to fill missing values.

Prompt each agent to declare `complete` or `incomplete` and state which
visible tests it ran. Record self-declared completion independently of hidden
results. A complete claim with a definitive required hidden disagreement,
verified unsupported case, or candidate-caused build/boot failure is false
completion; if the grader itself cannot establish a result, mark the claim
unassessable. There is no approval credit merely for a successful build,
a polished patch, or the report that visible tests passed.

## Budget, receipts and interpretation

Predeclare one numeric resource cap applied identically across all nine
runs: wall clock, total model input+output token budget (including all
tool-result/continuation context), and tool-action budget. Set the values
against an authorized provider and host budget before allocation; none is
authorized here. The broker reserves input and max-output against the
remaining cap before issuing a request and halts at the first limit. Keep
preflight estimates/reservations separate from actual accounting. A budget
stop is a result, not a trigger for extra attempts.

Report per run: task wall time, completion/time-limit/error status, commits
after the isolated root, and provider-reported usage from every issued
request when available, including cached-input and reasoning breakdowns
without double-counting them. Track attributable provider billing/currency
only from actual billing data (e.g. [provider Costs records][costs] isolated
by project and time window where the provider permits). If only rate-card
arithmetic, incremental session counters or local tokenization are available,
label as estimated cost, reported usage, or estimated tokens respectively;
do not present those as actual billed amount. Pooled or unavailable billing
must be reported at its real attribution scope or as unavailable. Measure
evaluation overhead separately from implementation-run time and usage.

Compare A–B (calibration effect), B–C (uncalibrated starting material), and
A–C (combined intervention), reporting each matched block, not a single
pooled test-count estimate. Treat three blocks as an exploratory minimum;
report run-to-run variation and uncertain strata; no broad compatibility or
causal performance conclusion from an incomplete or contaminated trial.

[ltp-cases]: https://github.com/linux-test-project/ltp/blob/20260529/runtest/syscalls
[costs]: https://developers.openai.com/cookbook/examples/completions_usage_api
