# TheKernel handbook

New to TheKernel? [Boot a BusyBox shell](../README.md#boot-a-shell) or
[follow `pipe2` from the syscall handler to its tests](components.md#when-does-a-file-descriptor-become-visible).
For the boot sequence, start at [kernel entry](../kernel/src/entry.rs).

| Task | Guide |
| --- | --- |
| Build an image, boot a shell or find the output | [Building and running](build-workflow.md) |
| Choose a test or reproduce a CI failure | [Testing](testing.md) |
| Find which component owns a resource | [Components and ownership](components.md) |
| Check a syscall against Linux | [Linux ABI](abi.md) |
| Read guest logs or trace an async request | [Debugging](debugging.md) |
| Benchmark a build against Linux | [Benchmarking](benchmarks.md) |
| Run Weston or check a rendered frame | [Graphics](graphics-rootfs.md) |
| Choose a machine profile or plan a board test | [Hardware](hardware.md) |

Run [application workloads](../tests/guest/apps/README.md) on both kernels
or explore the [standalone ABI models and experiments](../abi/README.md).
Each has its own setup instructions.

For reuse or distribution, start with [NOTICE](../NOTICE), then check the
package manifest and its own notices. The [licensing](licensing.md) and
[provenance](upstream-provenance.md) records include historical source
attributions, even for paths that have since changed.

## What belongs here

Keep a procedure here if someone can follow it on the current tree. Keep
an invariant with the object that enforces it, and a regression with its
test. Link to the defining file and name the symbol rather than copying a
changing line number, test count or command reference into prose.

Separate **implemented** (what the code does), **observed** (what a particular
run showed) and **not tested**. For example, a QEMU pass does not validate a
physical controller. A recorded diagnostic can explain a test without being
a claim about today's kernel.

## Finding a retired note

Porting diaries, session handoffs and upstream report drafts live in Git
history, not in a second documentation tree. To read a retired path without
switching branches, find its deletion and read the preceding version:

```sh
path=docs/design/sysv-shm-retirement.md
removed=$(git log -1 --format=%H --diff-filter=D -- "$path")
if [ -n "$removed" ]; then git show "$removed^:$path"; else git show "HEAD:$path"; fi
```

For a subject rather than a known path, use `git log --all --oneline -- docs`
or search earlier changes with `git log -S 'search phrase' -- docs`.
These commands need history, not a shallow snapshot.
