# Running the same fixed corpus on another implementation

**FreeBSD exception:** do not transport the generic, unfiltered ELF to
Linuxulator. The [target-specific exclusion](../freebsd-continuation/exclusions.json)
covers the entire inotify family, setup and controls, and indirect calls in
LTP or any other program. If its whole executed footprint cannot be shown to
avoid that family, do not launch it. Offline reading of pre-existing records
is separate from running anything in this guest.


The run interface is an ELF, not a TheKernel disk image or a boot protocol.
Build the standalone static x86-64 Linux probe and controls once; transport
those exact binaries to each target. Do not rebuild with native FreeBSD
headers or substitute libc implementations. With an already booted guest,
copy the probe, its companion controls and `capture.sh` into it. In **each
guest**, run both binaries in the same account and environment, with separate
new output directories:

```sh
sh /opt/conformance/capture.sh /opt/conformance/errno-controls /tmp/errno-controls-before
sh /opt/conformance/capture.sh /opt/conformance/errno-probe /tmp/errno-before
```

Save `stdout`, `stderr`, `exit`, and `uname` from **both** directories, even
on failure. Before scoring the probe, check the [four nominal control
records and terminal marker](fixture-notes.md) and the actual control exit
status on each side. A numeric comparison alone does not establish that the
guest could create the conditions named in the cases.
The capture uses a private writable current directory. A missing exit record,
setup diagnostic, timeout, partial output or transport failure is not ENOSYS.
Preserve the first sample. For a fixed corpus run the *whole* executable.

For this study the outer boot/transport adapter must also establish which
kernel actually ran. A guest's emulated uname or the launcher's own exit
code is not sufficient. Match filesystem prerequisites, UID/capabilities
and resource limits, and check that the guest and probe completed. A valid
capture says nothing about unexercised error conditions.

| Lane | Required boot and copy boundary |
| --- | --- |
| Linux | Boot the pinned **7.2.3** native x86-64 configuration and verify the kernel release outside the probe. This is the only oracle. Calibrate before running a candidate. |
| TheKernel | Boot the branch's default x86-64 shell image in a private overlay, copy the Linux ELF, then run the same capture. Report optional profiles separately. |
| gVisor | Run **release-20261116.0** inside the Linux guest, not on its host. Identify the runsc version in that guest and run the ELF inside its OCI rootfs, with a writable private work directory. Linux-host execution outside runsc is the oracle lane, not a gVisor sample. |
| Linuxulator | Boot the **FreeBSD 15.1-RELEASE amd64** guest and enable its Linux ABI; check the native host release and actual execution of the Linux ELF. Use its Linux ABI view of /dev and /proc. Do not use a native FreeBSD build of the fixture. |
| Asterinas | Pin [v0.19.0](https://github.com/asterinas/asterinas/releases/tag/v0.19.0). Follow the [distribution installation procedure](https://asterinas.github.io/book/distro/) onto a private guest disk, then **boot the installed kernel**. Executing the probe in the Linux installer environment is not an Asterinas measurement. |

Use [comparison.md](comparison.md) for Linux-first scoring and documented
target exclusions. The launchers are replaceable; the Linux specification,
input constructors, observation parser and scoring never import a target
implementation. No lane in this table implies a completed run. If the strict controls or
setup fail, the [isolated diagnostic lane](../diagnostic/README.md) can
record what happened to later cases without changing the original verdict.

## Shared host schedule

On this host only the handed-off 10:00–22:00 JST slice is available to
TheKernel. OS/12 may still hold its previous group at 10:00; wait for its
timing marker to be released **off the host**, not by starting a sleeping
shell, Python build driver or queued guest. Never remove the marker. In the
other slice leave no TheKernel jobs on the host.

Before starting a job allow for its worst-case execution and cleanup. For
example, the worktree's `tools/dev/host_timing_guard.py --budget-seconds N
--accept NEW_PRIVATE_RECEIPT COMMAND ...` refuses immediately if the budget
does not fit. It terminates its private process tree on overlap or expiration.
There is a two-minute handback margin. Give an orchestration process spanning
several stages a whole-job budget as well as the individual guest guards.
Blind participant runs use one slice for implementation, sealed rebuild and
judging. A historical user-cancelled launch is not a kernel result.
