# TheKernel handbook

| I want to… | Start here |
| --- | --- |
| Build an image, boot a shell or find the output | [Building and running](build-workflow.md) |
| Choose a test or reproduce a CI failure | [Testing](testing.md) |
| Trace an operation across the kernel | [Components and ownership](components.md) |
| Change syscall behavior or interpret a compatibility claim | [Linux ABI](abi.md) |
| Read guest logs or trace an async request | [Debugging](debugging.md) |
| Compare two builds against Linux | [Benchmarking](benchmarks.md) |
| Run Weston or check a rendered frame | [Graphics](graphics-rootfs.md) |
| Distinguish an emulator check from board bring-up | [Hardware](hardware.md) |

The [application fixtures](../tests/guest/apps/README.md) and
[ABI experiments](../abi/README.md) keep their instructions beside their
inputs. For reuse or distribution, start with [NOTICE](../NOTICE), then
check the package manifest and its own notices. The [licensing](licensing.md)
and [provenance](upstream-provenance.md) records retain historical source
attributions, including superseded paths.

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
