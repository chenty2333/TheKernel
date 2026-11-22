# Evaluator-only application collector

The workload inputs, expected stdout and eligibility map are those already
frozen from the seven independently traced stock BusyBox/CPython workflows.
They stay in the private `_reference-apps` directory and outside participant
mounts. This collector does not consume the errno spec or LTP. The native
run measures application behavior; the traced replay corroborates execution
of the intended syscall or qualifying alias.

`app_route.c` is a static x86-64 observer for its own fixed fork/exec tree.
It groups entry/return by thread, checks the actual workload exec, and writes
bounded route records on a separate close-on-exec fd. It does not accept
pre-existing or caller-selected PIDs. Candidate app stdout cannot substitute
for route records. The trusted Python carrier redirects via close/open at the
exact stdio slots. Neither transport uses a pipe or fd duplication; the
observer is not dependent on any of the eight graded handlers. Only a fresh
private rootfs clone gets the shared pipe-free evaluator init and the app
payload.

The host tool `run_app_judge.py --help` names all evaluator inputs, including
the matched kernel/ESP, pinned apps seed, frozen workload directory and an
accepted observer build. Use the repo's `tools/dev/host_timing_guard.py --budget-seconds 45
--accept NEW_PATH` in a separate build lane to compile
`app_route.c` with the existing static musl toolchain, e.g.
`gcc -specs="$specs" -std=c11 -O2 -Wall -Wextra -Werror -static ...`.
The host runner invokes the same guard for each fresh 1 GiB guest. Use unique
result/receipt paths. Both the raw guest console and the measured guard
stdout, stderr, exit and receipt are retained; a failed capture does not
publish verdicts.

The report collector id is `ptrace-x86_64-v3.1`. The official join requires
this id and `app_judge.revalidate(directory, anchor, linux_capture, subject=...)`,
which recomputes the case map from guarded console frames and exact raw files
using the private Linux anchor. Before any TheKernel evaluation, the current
Linux calibration must itself show an accepted guard, one actual Linux 7.2.3
boot, and seven original outcomes with qualifying routes and exact raw files.
The cohort preflight repeats this validation and verifies the matched fixed/stub
controls. A trusted slot/attempt/nonce brackets every candidate app capture.
A missing/incomplete trace, ambiguous route, observer fault
or unmet prerequisite is unresolved rather than an agreement or an app
mismatch. A difference requires the traced and native dispositions, stdout
and stderr to match byte-for-byte; no stderr normalization is applied.

Version 2 moves only the deployment symlink fixture setup out of the stock
readlink workload's shell wrapper: before each native/traced invocation the
evaluator creates a fresh `/run/app-release.*` directory containing the same
`releases/stable` file (`stable\n`) and `current -> releases/stable` symlink,
then executes the original `/bin/busybox readlink .../current` command.
This isolates the ordinary readlink app from an unrelated command-substitution
pipe in the old fixture setup. No changed program/option, data, target
routes, output expectation or case inventory. Old results are not regraded.

Version 3 changes only the attribution boundary of the traced CPython replay.
A trace-only helper, without changing the original source or native run,
emits a side-effect-free `write` marker once the exact workload function is
entered and disables its hook. The observer starts counting routes only after
that marker, not at interpreter exec; startup calls remain in the raw ledger.
The helper uses the ordinary interpreter's exception renderer without its
one added stack frame. In v3.1 the shim frame is removed from the exception
object itself because CPython 3.14 consults that object when rendering.
Exit, stdout and stderr still must match the native run byte-for-byte;
no captured output is rewritten. Only the final fresh Linux/fixed/stub leaves
are admissible; the original v3 captures are neither changed nor regraded.
