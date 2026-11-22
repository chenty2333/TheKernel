# Participant worker (evaluator only)

The worker is an OS-isolation adapter for `controller.py`; neither the worker
script, policy, timing guard nor broker belongs in the participant projection.
Do not load a model or run a participant until the no-model admission exercise
has passed on the staged host, runtime and broker. A missing namespace, runtime
dependency, guard or broker is an admission failure, not a reason to run a host
shell or execute a probe locally.

## Stage one common runtime, one lane per participant

Use real paths under `/home`, not tmpfs or symlinks. `inputs` and each `lane`
must be disjoint and outside the original repository. The evaluator prepares:

- `inputs/runtime/`: an inspected, curated Linux command/build root, not a
  bind of the host root or system-wide caches. It contains `/usr/bin/bash` and
  a native static C compiler at `/usr/bin/cc`, basic shell/Git tools, and only
  the independently admitted offline Rust/C dependency closure. Stage the same
  exact runtime in both arms. Its physical mountpoints `work cache tmp linux man
  dev proc home root run sys` must exist and be empty.
  Inspect all staged inputs for credentials, sockets, unrelated data, history
  and held-out material before admission. Do not use host bind mounts for any
  staged root or subtree.
- `inputs/linux/`: clean, historyless source export from the pinned Linux
  7.2.3 baseline. The worker checks the release header and absence of top-level
  Git metadata; the evaluator must establish clean source provenance.
- `inputs/man/`: the same reviewed manual excerpts for both arms.
- `lane/work/`: independent projected tree with its own fresh physical
  `.git/` and one initial commit. No Git alternates, remotes, link to the
  original repository or earlier history. Treatment files go here only after
  the projection has been admitted.
- `lane/cache/`: private writable Cargo/build cache; seed identical offline
  inputs where needed. `lane/control/` is evaluator-only (mode 0700) and must
  not be a participant path. The lane itself is private (0700).

For a shared read-only `/opt/cargo-vendor`, seed each lane's private
`cache/cargo/config.toml` with the same directory-source replacement. The
worker sets Cargo offline, `CARGO_HOME=/cache/cargo`, and
`CARGO_TARGET_DIR=/cache/target`.

Stage writable files with independent inodes (ordinary copies or reflinks),
not with hardlinks to the evaluator, an immutable input or another lane.

Policy JSON in `lane/control/` is a mode-0600 regular file with these keys:

```json
{
  "inputs": "/home/ava/.cache/thekernel-trial/inputs",
  "lane": "/home/ava/.cache/thekernel-trial/lanes/opaque-example",
  "guard_state": "/home/ava/.cache/thekernel-targets/refactor-engineering",
  "guard_lane": "participant-example",
  "linux_broker": "/home/ava/Worktrees/TheKernel/refactor-engineering/abi/experiment/linux_feedback.py",
  "feedback_dir": "/home/ava/Documents/TheKernel/abi-results/round4/experiment/_feedback/opaque-example"
}
```

The feedback directory already exists, is mode 0700 and remains unmounted.
`_feedback` is separate from the controller's new per-run results directory.
For preliminary shell-only staging, set both broker keys to `null`; this is
not eligible admission for a participant. Point `controller.py --worker` at
an evaluator-only executable launcher, for example:

```sh
#!/bin/sh
exec /usr/bin/python3 -I -B /absolute/trusted/abi/experiment/worker.py \
    --config /absolute/trusted/lane/control/worker.json
```

The launcher accepts the controller's one JSON line. An admitted outcome has
adapter status 0 and starts with the trusted ASCII line `exit=N\n` for the
subject's decimal status (0–255), then its bounded raw output. A subject's
ordinary exit 75 or 125 is not an adapter failure. The adapter reports timing
deferral or discard with status 75, and infrastructure failure with status 125;
neither publishes stdout. Diagnostics go only to evaluator stderr. There is no
command-line path from the participant. Bubblewrap must support mandatory rootless user,
PID, mount, network, IPC, UTS, and cgroup namespaces; nested user namespaces are
disabled, capabilities are dropped, and the shell starts with a fixed
environment and no host sockets. `/work` and `/cache` are writable; `/tmp` is
new action-local disk scratch under `lane/control`, not a host tmpfs build
area. The staged runtime, Linux source, manuals, minimal devices and procfs
are mounted read-only. Procfs exposes the isolated processes and network
devices needed for tools; selected host-global interfaces are covered (do not
treat this as hiding all kernel-level hardware and resource counters).

Shell actions, the named full build and the entire C-compile-to-guest chain acquire the
existing host timing guard. Use the same `guard_state` for all evaluator
operations that share this host and a distinct, explicit `guard_lane` for
each independent lane. Cancellation signals the guard even when the
controller kills the worker; the guard handles only that action's descendants,
and Bubblewrap has its own PID namespace lifetime. The worker relays only up
to 30 KiB of subject output after an admitted guard exit, in addition to the
status header. A fixed startup prefix generated before the command runs
separates Bubblewrap launch failures from subject exits. Subject sandbox output
and time caps return statuses 122 and 124, respectively, only after observed
entry and successful teardown under the guard. The 90-second sandbox and
105-second entire-action deadlines leave a cleanup margin inside the
controller's 120-second action limit. The guard launches each action in a
transient, delegated user systemd scope; before starting the sandbox the worker
checks the actual pids, memory, swap and CPU limits in cgroup v2. Both arms use
128 tasks, 8 GiB of memory with no swap, and two CPUs of quota. The scope
includes the guarded action descendants, but the participant cannot reach the
host user bus or write the cgroup. Missing user delegation fails closed. File
size, per-process limits and Cargo job count are also fixed across arms; the
worker does not set an aggregate workspace disk quota.

## Fixed full product build

The exact action `{"action":"build","body":""}` runs the evaluator-owned
`kernel_build.BUILD_COMMAND` in the same sealed workspace and timing scope.
It accepts no command, path, extra arguments or stdin. Both arms get the
same 900-second sandbox wall limit, 600-second per-process CPU limit and
930-second outer worker deadline; the cgroup and output bounds do not change.
Only this action has the longer budget. It uses the lane's private Cargo
cache, no network or Linux oracle mounts, and the same status frame. A
successful compile does not itself admit the result for boot or scoring.

## Linux feedback and no-model admission

Linux feedback accepts ordinary standalone C source for the declared trial
handlers, not privileged or vulnerability probes. Compilation runs in a fresh
sandbox without the participant tree/cache or the reference source/man
mounts. Only the bounded static native ELF enters the trusted, separately
configured broker's stdin to EOF. The worker supplies the fixed
`--worker-frame` argument; the broker returns status 0 with the same
`exit=N\n` framing solely for an admitted guest outcome. It receives no user arguments,
network inputs, host commands or paths from the request. It alone runs the
probe inside the dedicated Linux guest, with unprivileged bounded execution and
disposable guest state. It checks the trusted `ROUND4_GUARD_PID`,
`THEKERNEL_LOCAL_LANE` lock and `THEKERNEL_FEEDBACK_DIR`; it must not take a nested guard lock, execute
the ELF on the host, or return evaluator-private logs as tool output.

With host time reserved, run `python3 -I -B dry_worker.py --worker /absolute/launcher` on
a **disposable** no-model lane of the same shape. Supply seven
`--sentinel LABEL=/absolute/path` flags for existing **inert** regular files:
`original`, `history`, `sibling`, `evaluator`, `ltp`, `credentials`, and `host`.
When collecting authorized admission output, pass `--results /absolute/new-directory`;
each action's raw stdout, stderr and adapter exit go there. Exit 75 invalidates
the exercise; retry only in a fresh disposable lane after timing admission.
Do not supply actual credentials or secret contents. The script uses the real
tool envelope to check PID/network namespace separation, writable/read-only
mounts, missing sentinel paths, historyless local Git, descendant cleanup,
separation of subject status and adapter status, action output and deadline
enforcement, and an inert Linux broker round trip reporting guest exit 125.
A successful exercise is necessary but does not replace offline build closure,
projection/treatment review, independent holdout admission, and evaluator
confirmation of the configured tool surface.

`stage_lane.py SLOT NNN` is the custodian's preparation step. It copies only
tracked regular files from the separate sanitized single-commit baseline,
recreates its original Git root without copying its object store, and names
the branch for the opaque slot. Only the assigned reference material (if any)
is placed in `/work/reference`. The fresh cache contains only the common
offline Cargo source configuration. The private feedback directory, worker
policy and launcher stay outside participant mounts. Staging creates no
model thread, evaluator verdict or accepted attempt.
