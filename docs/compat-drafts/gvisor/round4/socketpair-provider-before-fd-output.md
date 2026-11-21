# socketpair runs family/type selection before fd and output errors

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

The fixed calls used a full private descriptor table or an unwritable result pair alongside a bad family or a bad masked type. The ordinary family control was AF_UNIX; no bind, connect, or network traffic was part of these observations.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `socketpair:FULL_TABLE_AND_INVALID_SOCKET_FAMILY` | `rc=-1`, EMFILE (`24`) | `rc=-1`, EAFNOSUPPORT (`97`) |
| `socketpair:FULL_TABLE_AND_INVALID_SOCKET_TYPE` | `rc=-1`, EMFILE (`24`) | `rc=-1`, EINVAL (`22`) |
| `socketpair:UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_FAMILY` | `rc=-1`, EFAULT (`14`) | `rc=-1`, EAFNOSUPPORT (`97`) |
| `socketpair:UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_TYPE` | `rc=-1`, EFAULT (`14`) | `rc=-1`, EINVAL (`22`) |

**Source explanation.** Linux checks the type flag mask, then reserves both descriptor numbers and writes the result words before socket creation ([`net/socket.c:1821–1858`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n1821)). runsc calls the socket provider first and reaches fd installation and result copying only after it succeeds ([`pkg/sentry/syscalls/linux/sys_socket.go:220–257`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_socket.go#L220-L257)). [`pkg/sentry/socket/socket.go:350–361`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/socket/socket.go#L350-L361) explains EAFNOSUPPORT for the missing family provider; the UNIX type selection in [`pkg/sentry/socket/unix/unix.go:409–420`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/socket/unix/unix.go#L409-L420) explains EINVAL for the rejected type. One shared provider-first placement explains all four rows.

**Compatibility consequence.** The caller sees family/type diagnostics rather than fd-pressure or result-buffer diagnostics in these overlapping conditions. No application impact, resource leak, or difference for valid socket pairs was measured by these four labels.
