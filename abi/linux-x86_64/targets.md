# Running the same fixed corpus on another implementation

The run interface is an ELF, not a TheKernel disk image or a boot protocol.
Build the standalone static x86-64 Linux probe and controls once; transport
those exact binaries to each target. Do not rebuild with native FreeBSD
headers or substitute libc implementations. With an already booted guest,
copy the probe and `capture.sh` into it, then, **inside the guest**, run e.g.
`sh /opt/conformance/capture.sh /opt/conformance/errno-probe /tmp/errno-before`.
Retrieve `stdout`, `stderr`, `exit`, and `uname` from that new directory.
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
implementation. No lane in this table implies a completed run.
