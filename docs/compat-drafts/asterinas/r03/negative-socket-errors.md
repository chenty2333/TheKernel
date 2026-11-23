# Asterinas v0.19.0: r03 negative socket errors

Static follow-up to the [r03 readback](README.md). This reviews 11 previously
pending `bind`, `connect`, `getsockopt` and `setsockopt` differences, all with
`rc=-1` on both sides. Linux 7.2.3 root is compared to Asterinas v0.19.0 root.
Line numbers below refer to both raw `stdout` files beneath
`/home/ava/Documents/TheKernel/abi-results/extended-v2/r03/`. The operands
and setup are from that capture's `freeze/errno-standalone.c` and
`freeze/prerequisites.tsv`, not inferred from the labels.

**Eight newly confirmed classifications:** two Tier 1 single-condition
errno differences and six Tier 2 reported-error-order differences. Three
`connect` labels remain mixed and are not promoted. These are eight distinct
existing observations, not eight defects or newly observed r03-versus-r02
differences. No new tests ran. The discussed cases emitted observations;
their recipes do not depend on the failed `fd_table` control. Nothing here
changes the original strict decision or re-counts the older socketpair grades.

## Tier 2 — both single conditions agree

| Exact label | Raw line | Linux / Asterinas | Confirmed order group |
|---|---:|---|---|
| `bind:V2_BAD_FD_AND_ADDRESS_LENGTH` | 756 | `EBADF` (9) / `EINVAL` (22) | B |
| `bind:V2_NOT_SOCKET_AND_ADDRESS_LENGTH` | 757 | `ENOTSOCK` (88) / `EINVAL` (22) | B |
| `getsockopt:V2_BAD_FD_AND_SOL_SOCKET_NEGATIVE_LENGTH` | 778 | `EBADF` (9) / `EINVAL` (22) | G |
| `getsockopt:V2_NOT_SOCKET_AND_SOL_SOCKET_NEGATIVE_LENGTH` | 779 | `ENOTSOCK` (88) / `EINVAL` (22) | G |
| `setsockopt:V2_BAD_FD_AND_NEGATIVE_OPTLEN` | 784 | `EBADF` (9) / `EINVAL` (22) | S |
| `setsockopt:V2_NOT_SOCKET_AND_NEGATIVE_OPTLEN` | 785 | `ENOTSOCK` (88) / `EINVAL` (22) | S |

**B — `bind`.** The singles `bind:V2_BAD_FD` (753), `bind:V2_NOT_SOCKET`
(754), and `bind:V2_ADDRESS_LENGTH` (755) agree at 9, 88, and 22,
respectively. They use the same AF_UNIX family as the pairs. [Linux admits
the fd and checks its socket type first][ln-bind], then applies the generic
[sockaddr length bound][ln-bound]. [Asterinas imports the address before
fd lookup or type checking][as-bind]; its [address reader][as-addr-len]
rejects the oversized length at that point. No protocol bind result is
needed to explain either pair.

**G — `getsockopt`.** `getsockopt:V2_BAD_FD` (775),
`getsockopt:V2_NOT_SOCKET` (776), and
`getsockopt:V2_SOL_SOCKET_NEGATIVE_LENGTH` (777) agree at 9, 88, and 22. In
these recipes the level is `SOL_SOCKET`. [Linux looks up the fd and checks
the file type at entry][ln-get-fd]; its [generic getter][ln-get-len] rejects
the negative output length. [Asterinas reads the supplied length and returns
`EINVAL` for a negative value before either descriptor check][as-get].

**S — `setsockopt`.** `setsockopt:V2_BAD_FD` (780),
`setsockopt:V2_NOT_SOCKET` (781), and `setsockopt:V2_NEGATIVE_OPTLEN` (782)
agree at 9, 88, and 22. [Linux checks the descriptor and socket type][ln-set-fd]
before reaching the [setter's negative-length check][ln-set-provider];
[Asterinas checks the signed length before looking up the file][as-set].
These pairs use `SOL_SOCKET`; neither is a missing-provider comparison.

## Tier 1 — the provider/option result differs by itself

| Exact label | Raw line | Linux / Asterinas | Captured ordinary socket |
|---|---:|---|---|
| `setsockopt:V2_MISSING_PROVIDER` | 783 | `EOPNOTSUPP` (95) / `ENOPROTOOPT` (92) | AF_UNIX datagram, `SOL_IP`, selector `SO_RCVBUF` |
| `getsockopt:V2_MISSING_PROVIDER` | 891 | `EOPNOTSUPP` (95) / `ENOPROTOOPT` (92) | AF_UNIX datagram, `SOL_IP`, selector `SO_TYPE` |

These are admitted AF_UNIX datagram descriptors with nonnegative option
lengths. Linux uses its socket-level table for `SOL_SOCKET`, but these
requests use `SOL_IP`; the [AF_UNIX datagram operations][ln-unix] supply
neither an applicable getter nor a setter. The native dispatch therefore
returns `EOPNOTSUPP` in the captured profile ([getter][ln-get-provider],
[setter][ln-set-provider]). This is not a descriptor failure.

In Asterinas, the [option factory][as-level] accepts `SOL_IP` and treats
the numeric name as an IP selector. For `setsockopt`, `SO_RCVBUF` has value
8, read as `IP_PKTINFO`; the [IP factory][as-ip] does not implement that
option and gives `ENOPROTOOPT` before the socket's setter is called.
For `getsockopt`, `SO_TYPE` has value 3, read as `IP_HDRINCL`; the same
factory constructs that option, but the [UNIX datagram getter][as-unix-get]
does not serve it and returns `ENOPROTOOPT`. These are different points in
the Asterinas dispatch, not additional ordering findings. The combined
`setsockopt:V2_NEGATIVE_OPTLEN_AND_MISSING_PROVIDER` (786) agrees at
`EINVAL` and is not counted.

## Mixed — `connect` does not isolate the descriptor condition

| Exact label | Raw line | Linux / Asterinas | Reason not promoted |
|---|---:|---|---|
| `connect:V2_BAD_FD` | 758 | `EBADF` (9) / `EAFNOSUPPORT` (97) | The target rejects the fixed address family before looking up the descriptor. |
| `connect:V2_NOT_SOCKET` | 760 | `ENOTSOCK` (88) / `EAFNOSUPPORT` (97) | The same pre-lookup address rejection prevents observing the target's file-type check. |
| `connect:V2_BAD_FD_AND_ADDRESS_LENGTH` | 761 | `EBADF` (9) / `EINVAL` (22) | The oversized-length single (759) agrees at `EINVAL`; its purported bad-fd single (758) already differs. |

The fixed address in each recipe is `AF_UNSPEC`; the two nominal descriptor
singles have an in-range length, which is **not** evidence that the address
is accepted on both sides. [Linux rejects an absent fd before generic
sockaddr import][ln-connect-fd]; for an admitted regular file it imports
the bounded bytes, then [returns `ENOTSOCK` before provider
dispatch][ln-connect-file]. [Asterinas imports and interprets the
address first][as-connect]. Its [family parser][as-addr-family] does not
map `AF_UNSPEC` to a supported address; increasing the length instead hits
the earlier length limit. The `connect:V2_ADDRESS_LENGTH_AND_NOT_SOCKET`
pair (762) agrees at `EINVAL` and is not counted. A descriptor-only
counterpart with a mutually admitted address isn't in this capture. These
returns do not establish behavior of an actual socket's connect provider.

[ln-bind]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n1934
[ln-bound]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n249
[ln-connect-fd]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2141
[ln-connect-file]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2118
[ln-get-fd]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2493
[ln-get-len]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/core/sock.c?h=v7.2.3#n1731
[ln-get-provider]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2453
[ln-set-fd]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2379
[ln-set-provider]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2335
[ln-unix]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/unix/af_unix.c?h=v7.2.3#n993
[as-bind]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/bind.rs#L15-L21
[as-connect]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/connect.rs#L15-L22
[as-addr-len]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/util/net/addr/family.rs#L139-L148
[as-addr-family]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/util/net/addr/family.rs#L149-L190
[as-get]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/getsockopt.rs#L19-L35
[as-set]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/setsockopt.rs#L17-L38
[as-level]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/util/net/options/mod.rs#L154-L175
[as-ip]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/util/net/options/ip.rs#L22-L76
[as-unix-get]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/net/socket/unix/datagram/socket.rs#L197-L225
