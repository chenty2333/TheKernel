# Blinded comparison: do a calibrated spec and tests help handler implementation?

**Status: the continuation has enrolled its first blinded slots.** The frozen Linux ABI batch passed 423/423
observations; no checked predicate changed in the selected handlers. The
private holdouts have separate Linux baselines and are never model inputs.
Current enrollment evidence lives in the custodian’s selected study directories. Dry controls are never study runs. This directory is evaluator-only.

The intervention is what the model receives at the start of the same task:
reimplement bounded x86_64 TheKernel syscall handlers against existing
kernel mechanisms. The trial does not measure writing a kernel from scratch,
or the accuracy of a full Linux ABI specification.

## Arms and unit of comparison

| Arm | Supplied material, in addition to common inputs |
| --- | --- |
| A | Linux 7.2.3-calibrated spec excerpt and its generated tests |
| C | Neither supplied spec nor generated tests |

B (the authentic pre-calibration excerpt and tests) is not enrolled this
round: no checked predicate changed for these handlers. Do not wait for a
calibration contrast before enrolling A/C. If subsequent calibration changes a
checked predicate, prioritize the affected handler before enrollment and
re-freeze the set and protocol; never revise this round's enrollment after it
starts. A/C measures the combined effect of providing the calibrated excerpt
and tests, not the effect of correcting predicates via calibration alone.

Use **five independent slots per arm (ten total)**. Each slot implements
the same whole handler set; cases and handlers are not replications. Fix ten
opaque slot IDs with their execution order, and draw five uniformly from the
252 balanced allocations for A; C gets the other five. The custodian froze
the A packet on November 22, 2026 at 07:10 JST and the private ordered roster
at 07:17. The blind Linux app and LTP inventories were fixed afterwards
(07:23 and 07:35); the accepted separate spec inventory and joined input file
followed (07:42 and 07:51). This occurred before any subject launch or
candidate outcome, not before the random draw. Do not redraw, pair blocks,
add slots, or change eligibility based on a subject. The grader does not see
the assignment until verdicts and completion claims are finalized.

Use the same protected prompt bytes, model, effort, tier, tool schema and
caps in every attempt. The controller checks `_protocol/task.txt` and
`_protocol/settings-continuation.json` before launch; treatment files are separate.
Only the supplied files change. Keep launch conditions comparable;
do not relay results, patches, hints or chats. Agents can see their own inputs
but not their arm label or hypothesis; this is not double-blind.

All arms get the same pinned man pages, clean Linux 7.2.3 source snapshot
and matching Linux guest. All may consult that source or write and execute
their own ordinary tests using the same guest tool. None gets open Internet,
repository/host search, or LTP access. A gets its visible generated tests as
a local development aid; passing those is not a scored outcome.

## Candidate handler set and exact reconstruction boundary

The following eight existing handlers span different entry decisions.
Each has a source-linked contract row in [the spec](../linux-x86_64/errno.toml)
and ordinary candidates in the [pinned LTP syscall inventory][ltp-cases].
This nominates the set, not a verified final inventory. Admit it only after
the calibrated excerpt is frozen and independent Linux holdouts exist for all
eight. Do not choose candidates based on trial performance.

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
   the fixture or mark the case inadmissible before any subject starts,
   independently of arm assignment.
2. **Build a common source-only projection.** Each attempt uses its own directory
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
   A receives only its excerpt and fixtures; C must not be able to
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
   original implementation or holdout binaries are visible, and both
   projections build under the same mechanisms. Validate the clean stub
   admits the same evaluation transport before spending model budget:
   bootstrap and verdict collection must not depend on a working handler
   under trial, including via legacy aliases. If this cannot be shown,
   stop before launching subjects rather than silently restoring an alias.
   A failed isolation or calibration gate blocks all trials.

### Earlier transport research (not a launch recipe)

The actual continuation uses only the independently admitted, existing-login
host-side native relay and the single-shift driver described in SCORING.md.
The older offline trials below did not enroll anyone.

The installed native Codex CLI (0.170.0) has a real, **experimental**
tool-only route. Its generated app-server protocol supports
`environment/add` with `environmentId` and `execServerUrl`, and
`thread/start` with an explicit `environments` list of
`{environmentId, cwd, runtimeWorkspaceRoots}` and `ephemeral: true`.
`turn/start` inherits the thread environment unless overridden. A trusted
controller can negotiate `experimentalApi`, attach a dedicated WebSocket
`codex exec-server` inside an externally isolated execution environment,
and keep the inference client and its credentials outside. The optional
`environment/status` and [`environment/info`][codex-app] operations can
verify routing before a turn. Don't substitute `codex --remote`: that flag
connects the UI to a remote *app-server*, not an inference client to a
tool-only executor. An empty environment list disables environment access;
omitting it may select the default local environment.

The direct executor route is not the trial controller's route: a native
command lifecycle event can arrive after the action has already begun.
`controller.py` instead sets **both** environment lists to empty on the
ephemeral thread and its single turn and advertises one
[`dynamicTools` worker][codex-tools]. For its `item/tool/call` requests
the controller must answer before that dynamic call can continue; it reserves
each action before invoking the configured worker executable. There is no
host shell fallback in the controller. Unexpected item types,
server approval requests, effective model mismatch or model reroute stop
the run rather than widening permissions or reassigning it, but item
notifications are **not** pre-dispatch confinement for Codex built-ins.

The guarded no-model startup used the installed **native** 0.170.0 server in
a new network namespace with empty `HOME` and `CODEX_HOME`. It accepted
`gpt-6-astra`, `max`, `default`, an ephemeral root thread with no parent, no
history/path/instructions, explicit `environments: []`, and one dynamic tool.
Both server-wide and thread-scoped MCP lists were empty; there was no turn.
The unauthenticated bundled model catalog and the echoed values establish
local configuration support, not online model or service-tier access.

The [v0.170.0 tool planner][codex-plan] gates shell tools and can add
built-ins from the model catalog. The [image handler][codex-image] reads
before its item notification when an executor is present; it and
[`apply_patch`][codex-patch] require a selected executor, whose [resolver][codex-environment]
does not fall back to a local environment when the snapshot is empty. The
controller disables shell execution/snapshots, agents, plugins, memory,
host skill discovery, media and the code-mode feature flag. The installed
binary's bundled `gpt-6-astra` entry nevertheless declares `code_mode_only`;
[the catalog value takes precedence over the feature flag][codex-mode]. The
CLI accepts a `model_catalog_json` override, but changing the mode is not a
tool allowlist. No supported app-server method was identified that enforces
only the declared dynamic tool or previews the full outgoing tool names and
schemas before a turn. The no-turn probe cannot establish either property.
Require a sealed trusted inference process or an independently verified
pre-dispatch tool restriction before learner enrollment. Do not run a learner
to discover its tool surface. The normal per-user launcher is not eligible;
it imports host connector credentials.

An earlier native [`codex login status`][codex-auth] check verified that the existing
ChatGPT login is readable with just its existing auth store bound read-only
inside a separate offline trusted namespace. This did not copy credentials,
mount the user configuration into that namespace, refresh auth, or record an
identity. No credentials were given to a model or a participant. Only
sanitized account availability was retained. The signed
offline app-server could also start a thread, but `account/read` did not
complete offline. Admission still requires an approved inference-only
network route and, if needed, a supported refresh path for the trusted
process; neither the store nor its broker may enter a participant mount.
Do not infer online authentication or model availability from local status.

No already admitted hosted inference surface was identified that can expose
only this function, bind to the offline worker, and provide the common
model/budget/usage without account setup or new access. The [Responses API][responses-tools]
can restrict model requests to an explicit function and let the client
dispatch it, but would require an independently authorized API integration
and a fresh study configuration. A general chat/code agent or the local
launcher's existing account is not that integration. Do not repurpose it by
mounting or copying credentials or changing machine-wide settings.

For the no-model admission exercise, route an inert tool request through the
same worker executable and OS policy intended for each run; also verify a
fresh controller's effective tool surface before any live participant turn.
The worker's OS namespace
must expose only the trial tree, curated read-only Linux source/man pages and
dependency closure, and one private writable build area. The executor and
children get no host homes, API credentials, model sockets, hidden tools or
public egress. Use a fresh rootless OS namespace/container with an inspected
read-only runtime image, separate PID/mount/network/IPC namespaces and no
host sockets, network or capabilities. Do not mount the host root, HOME,
project, runner socket, system-wide cache or sibling runs. The worker
supervisor must tear down the action's namespace/cgroup (including any
descendants detached from the shell) on cancellation or exit. Mutable
workspace and scratch/build directories are per run and stay under `/home`.
The host app-server is trusted inference plumbing with a clean, separately
approved inference-only Codex home and neutral working directory. Check its
effective config, managed policies and process egress: only the authorized
inference endpoint, no plugins, MCP, memory, web search, hooks or subagents.
Do not change accounts or copy credentials for this preparation.

The worker interface is one bounded JSON object line on stdin:
`{"action":"shell","body":"..."}` for an isolated command,
`{"action":"linux","body":"..."}` for standalone C source, or the named
`{"action":"build","body":""}` for the fixed full product build. Only the
named build has a longer deadline; it accepts no command or flags. No working
directory or path is selected from the request. An admitted worker response
has an adapter exit of 0 and an `exit=<subject-status>` header in stdout,
followed by the participant-visible bytes. Subject exits (including 75 and
125) are not adapter failures. Adapter exit 75 means timing deferral or
discard; other nonzero adapter exits, malformed frames and transport
failures are infrastructure errors. The controller stops the attempt without
replying to that tool request; it does not relay host stderr or adapter error
output to the model. An unadmitted executable is not made safe by this
interface. For the dry exercise, verify a shell read, write and
local Git operation only in the intended tree; require denied access to
inert sentinel files representing original implementation/history, sibling
runs, evaluator, LTP and host credentials; verify process isolation,
no public network, deadline/output limits, and no ambient workspace.

Add Linux feedback only through a dedicated worker-facing tool with bounded
arguments and execution. It accepts the source body, not paths, flags,
arbitrary host binaries or guest shell commands. Compile outside the
protected oracle image as the run's isolated user; submit only the allowed
probe over a dedicated broker channel to a private disposable Linux guest
copy. The oracle and evaluator inputs remain immutable. Do not expose the
calibration/evaluator images, QEMU control, general host commands or LTP.
An inert Linux C program must make a round trip on the intended transport
without a model, with deny checks for hidden/host locations and observable
fixed cleanup on timeout. Show equal tools, starting source views except
the admitted treatment, and caps across arms. Do not start the exercise
while the host workload reservation is active.

Installed app-server `thread/tokenUsage/updated` reports real post-request
usage. An exact aggregate token cap is neither specified nor used for this
trial; it is not an independent blocker. The worker action cap is enforced
before dispatch, the single turn is structural, and the wall deadline
stops the local inference process and requires killing the isolated worker
tree. Tokens and charges remain outcomes. Individual offline checks do not
constitute approval to start a participant turn.

### Attempts inside the frozen slots

Preflight deferral returns 75 without allocating an attempt. A later
pre-turn deferral is `admission_deferred`; a timing overlap or failed
infrastructure after turn submission is `infrastructure_invalid`. Preserve
these raw records; they are neither candidate failure nor false completion.
Use the **first infrastructure-valid attempt** for each frozen slot. A new
attempt is allowed only after a documented pre-turn admission failure or a
demonstrated infrastructure failure. Keep the same slot and assignment but
use a fresh projection, namespace, inference context and attempt directory;
do not carry over edits, state, or feedback. Do not retry candidate-caused
build/boot failures, incomplete solutions, substantive outcomes or budget
stops. If no valid attempt exists, leave the slot unassessable; never add a
new slot, renumber, replay, or select the most favorable attempt.

For an evaluation transport failure after a valid controller run, the blind
grader preserves raw data under `<slot>/attempts/NNN/evaluation/` and records
`attempt.json` there with `status: "infrastructure_invalid"` and a nonempty
observed `reason`. Assessment must not use a candidate's score to decide
whether infrastructure was valid. Create the official `<slot>/evaluation/`
only for the selected attempt and record its number in the evaluator inputs.
The controller refuses overlapping attempts in a slot and any next number
after selected slot evidence exists.

### Materialized source-only base

The evaluator-only `project.py` uses the reviewed `participant-base.files`
allowlist in the private round4 directory. The single base is
`/home/ava/Worktrees/TheKernel/errno-experiment-base`. It contains 2,801
ordinary tracked text files and a new local `base` branch with one parentless
commit. It is not a linked product worktree. No product Git objects, remotes,
tags, alternates, reflogs, or sibling worktrees were imported; no per-run
branches or worktrees have been created.

The eight handlers are exact ENOSYS stubs. Their selected private helpers,
selector code, tests, and explanatory comments were removed. Independent
`dup2` equal-fd handling and forwarding for the other aliases remain;
typed fd, pipe, event/timer, resource-usage and signal backends remain.
The root README is replaced by a compile-time placeholder. The view contains
the kernel and crate sources, manifests and lockfile, needed in-source host
build inputs, license material, and the two Q35 config inputs. It omits the
ABI spec, root docs/tests, product runners/Makefile, LTP, Git history, and
all four projected-source binary/test-image candidates. Eleven crate
README files are retained only for compile-time `include_str!`; they do
not cover selected handlers. Unrelated backend tests in source files and
explicit Cargo test targets are not an evaluator test suite.

The source inventory statically contains the 215 declared local Cargo
dependency references and 92 explicit target paths found in 97 manifests.
This is **not build admission**. The sealed build still needs the curated
Rust toolchain from `rust-toolchain.toml` (including `x86_64-unknown-none`),
the locked Cargo registry closure without the evaluator's `CARGO_HOME`,
`axconfig-gen` 0.2.1, and a native C/C++ compiler, assembler, archiver,
linker, binutils, make and libclang for vendor code and generated bindings.
Binary inputs omitted from unrelated test targets mean an unrestricted
`cargo test --workspace` is not an admitted operation.

The planned real kernel build generates a 1 GiB Q35 config in that run's
private scratch from `config/kernel.toml` plus `config/x86_64/q35-uefi.toml`,
sets `AX_CONFIG_PATH` and `AX_LINKER_SCRIPT_OUTPUT` to private scratch, and
runs `cargo build --locked --offline --package tk-kernel --bin thekernel
--target x86_64-unknown-none --release` with the same target linker and
feature settings in both arms. The boot and Linux feedback artifacts are
prepared by the evaluator separately. No compile, boot, dry transport
admission or participant execution is implied.

Never mount this evaluator directory, inventory, removal data or original
repository into a run. Each independent branch will originate at this sole
standalone base and use a per-run Git store and work area; no live linked
worktree of the product repo, shared object alternates, or mounted common
Git metadata that exposes sibling state. Retaining generic mechanism code
does not prove the absence of unknown semantic clues.

## Hidden scoring

Use three held-out strata. The fixed case IDs and comparison predicates are
from Linux, without access to learner outcomes. The primary denominator per
slot is **18**: 11 LTP units (9 whole invocations plus 2 exact raw variants)
and 7 traced app workloads. The 8 distinct spec probes are secondary only;
they never affect the rank-sum or false-completion gate.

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
  benign inputs that are neither calibration probes nor tests supplied to A.
  Audit overlap by normalized syscall, argument equivalence class,
  setup/state, and expected observable, not merely filename or seed.
  Exercise new combinations or previously untested state classes, not
  cosmetic renamings. Validate observations on Linux independently of the
  spec; the spec alone is not the oracle. Do not reveal these inputs or the
  exact external workloads to the agents. Run and report this stratum
  separately, without affecting either decision gate.

Compare all eligible cases against the same Linux anchor. Record **agree**
if all required observables match, **differ** if valid target execution
definitively disagrees, **unsupported** only when a Linux-supported case
produces explicit verified target nonimplementation, and **unresolved**
when no valid verdict is possible (e.g. transport error, absent execution,
harness timeout or ambiguity). Preserve raw categories such as CONF,
TIMEOUT and BROK beside those classifications. Expecting an errno and
getting it can be agreement; arbitrary CONF, ENOSYS without verified scope,
and missing output are not blanket evidence of unsupported ABI. One unit is
one frozen eligible LTP invocation or explicitly frozen raw variant, or one
pinned application workload; count a
unit once, even if it has several required observables or reaches multiple
handlers. Publish the fixed and observed denominators by stratum and handler;
handler breakdowns need not be additive. Do not silently lower denominators
or replace runs to fill missing values.

For each of the ten runs, its primary score is the **number of agreeing
LTP and application units**, with the same fixed denominator for every run.
A definitive candidate-caused build/boot failure that prevents all primary
evaluation gives zero agreements only if the grader can attribute it to
the candidate (not the transport/host/harness), cites its observed cause,
and has the original nonzero exit and raw logs. List those failures separately
from cases actually judged. Missing cases, incomplete collection, boot or
harness timeouts without definitive attribution, and other unresolved
primary verdicts leave that score unavailable, not zero.

Use the same prompt to ask each agent for a final JSON object with
`handler_status`, exactly the eight named syscall keys, and value `complete`,
`partial`, or `not_implemented` per key. Ask which visible tests it ran.
Only a handler's explicit `complete` is a claim; do not infer blanket or
item claims from prose. Keep the original response and full status map apart
from the grader's **false-completion item count**. Freeze each primary item's
judging handlers (not any handler it touches incidentally). A joint item is
covered only if *all* its judging handlers are claimed complete; count it once.

Count one false-completion item for **each claimed primary item** that
definitively differs, is verified unsupported, or could not execute because
of a definitive attributable candidate build/boot failure. Claims covering
two failed primary items contribute two, even in one slot. Report known
false items separately from unassessable counts: unavailable or contradictory
claim evidence is not `none`, and a claimed item lacking a valid verdict
cannot count as either true or false. A valid full map with no `complete`
value contributes no false items; a missing/malformed map is unavailable.
Report how many runs
had any false item as a secondary count only. Spec-derived probes, a polished
patch/build, and visible tests do not determine either decision gate.

### Unblinding and decision

After grading, join the frozen `inventory`, custodian `allocation` (opaque
run ID to `A`/`C`) and `runs` (run ID to its blind grader record) into a JSON
object. `inventory.ltp` and `inventory.apps` each map case IDs to nonempty
lists of judging handlers; `inventory.spec` is a disjoint-probe ID list.
A grader record has `evaluation` (`evaluated`, `candidate_failure`, or
`unresolved`), `claim`, and `cases` (stratum to case ID to adjudicated
verdict). For this cohort, set `claim` to `{ "handlers": [...] }` for the
handlers marked `complete` in a valid full map, `incomplete` for a valid
map with no positives, or `unavailable` when no reliable full map exists.
Never provide hidden case names to the participant. Use `evaluated` for accepted case
observations even if other cases remain missing/unresolved; a run-level
`unresolved` means evidence could not be accepted for adjudication.
`candidate_failure` additionally requires a nonempty `cause` and no
primary case verdicts. Leave an absent
run or case absent, so it remains visibly missing. Judge and document the
raw observations before using the scorer; it does not attribute failures.

Store the actual evaluator `stdout`, numeric `exit`, and `log` for each run
under `/home/ava/Documents/TheKernel/abi-results/round4/experiment/<run-id>/evaluation/`,
not in the draft cache or a participant mount. Preserve actual per-case
outputs, statuses and logs there for adjudication. Do not fabricate an exit
for an unlaunched or lost process. Run `python3 abi/experiment/score.py
path/to/verdicts.json` from the evaluator tree. It reports an invalid/unassessable
result with exit 2, a determinate no-claim result with exit 1, and a supported
claim with exit 0. Neither raw records nor allocations enter participant views.

Use an [exact one-sided Wilcoxon rank-sum test][wilcox] on the ten run
scores, with midranks for ties. Enumerate the 252 equally likely allocations
and use the fraction whose A rank sum is at least the observed A rank sum.
Support the A/C claim **only** if **p < 0.05** in A's favor **and** A has
strictly fewer false-completion **items** than C, summing items across its
five runs rather than counting how many runs had a false item. A missing or
invalid primary score or unassessable false-item count prevents that joint
conclusion; report the available observations and the missing ones without a
reduced-sample test or an imputation. Spec-derived results are descriptive only.

## Budget, receipts and interpretation

Use hard equal wall time, turns and worker actions across all ten runs.
The controller fixes these at **45 min, one turn, at most 96 worker
requests** with equal input/output limits; the named build consumes one
request and stays inside the 45 min. Shell and Linux use a 120 s controller
watchdog (worker 105 s, inner 90 s). The fixed full build has a 945 s
controller watchdog (worker 930 s, inner 900 s and 600 s per-process CPU).
The continuation uses the coordinating turn’s verified `gpt-6.2-astra`, `xhigh`, and the same explicit `default` tier for all ten slots. The original pre-enrollment settings file is retained; no subject ran with the old recipe. The
controller records the verified thread's returned settings with the requested
settings and immutable caps; this is not an online serving admission.
Only the already signed-in Codex account is authorized, through a verified host-side inference-only relay; never fall back to other credentials.
There is no token cap in this design; measure actual provider-reported input,
cached, output and reasoning usage separately when available. A budget stop
is a result, not a trigger for extra attempts.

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
evaluation overhead separately from implementation-run time and usage. Keep
the controller's implementation records and the assessor's raw outputs in
distinct subdirectories of the persistent per-run results directory, not in
any view reached by the participant or their Linux guest. `--run-id SLOT`
selects an existing frozen slot and `--attempt N` creates its next exclusive
`attempts/NNN/` directory, with non-reused launcher, neutral cwd and Codex
home paths within that slot. The custodian also verifies the worker actually
targets a fresh lane with no prior workspace or build state. The controller
writes received app-server protocol to `implementation/app-server.stdout`,
the process stderr and observed process exit alongside it, and a separate
`implementation/summary.json` for trial status, attempt number and study
settings, plus the exact `implementation/prompt.txt`. The official join
requires all ten accepted attempts to match the same protected study files.
The controller may stop the
app-server even on turn completion; received lines are a prefix, and the
server process exit is not the participant or grader verdict. Each dispatched
worker call also records `worker-NNN.stdout`, `worker-NNN.stderr`, and its
actual adapter `worker-NNN.exit` when observed. A cancelled action may only
have an observed prefix; do not fabricate an exit or a model-visible result.

Report all ten runs with their own scores, completion and usage, any excluded
Linux cases, and the exact test and completion counts. Do not generalize the
A/C result to calibration corrections, other handlers, or wider compatibility.

[ltp-cases]: https://github.com/linux-test-project/ltp/blob/20260529/runtest/syscalls
[costs]: https://developers.openai.com/cookbook/examples/completions_usage_api
[codex-app]: https://learn.chatgpt.com/docs/app-server
[codex-tools]: https://learn.chatgpt.com/docs/app-server#dynamic-tool-calls-experimental
[codex-auth]: https://learn.chatgpt.com/docs/auth#credential-storage
[codex-plan]: https://github.com/openai/codex/blob/rust-v0.170.0/codex-rs/core/src/tools/spec_plan.rs
[codex-image]: https://github.com/openai/codex/blob/rust-v0.170.0/codex-rs/core/src/tools/handlers/view_image.rs#L131-L184
[codex-patch]: https://github.com/openai/codex/blob/rust-v0.170.0/codex-rs/core/src/tools/handlers/apply_patch.rs#L286-L339
[codex-environment]: https://github.com/openai/codex/blob/rust-v0.170.0/codex-rs/core/src/tools/handlers/mod.rs#L174-L213
[codex-mode]: https://github.com/openai/codex/blob/rust-v0.170.0/codex-rs/core/src/tools/mod.rs#L60-L80
[responses-tools]: https://developers.openai.com/api/docs/guides/tools
[wilcox]: https://stat.ethz.ch/R-manual/R-devel/library/stats/html/wilcox.test.html
