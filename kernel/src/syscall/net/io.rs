use alloc::vec::Vec;
use core::{
    mem::{MaybeUninit, size_of},
    net::IpAddr,
};

use axerrno::{AxError, AxResult, LinuxError};
use axhal::time::{NANOS_PER_SEC, monotonic_time};
use axio::prelude::*;
use axnet::{
    CMsgData, RecvFlags, RecvOptions, SendFlags, SendOptions, Socket as AxSocket, SocketAddrEx,
    SocketOps,
    options::{Configurable, GetSocketOption, SocketCredentials, SocketFault},
    sctp::{SctpRecvMetadata, SctpSendMetadata},
    unix::UnixSocketAddr,
};
use linux_raw_sys::{
    general::{CAP_SETGID, CAP_SETUID, CAP_SYS_ADMIN, UIO_MAXIOV, timespec},
    net::{
        __kernel_sockaddr_storage, AF_NETLINK, MSG_CMSG_CLOEXEC, MSG_CONFIRM, MSG_CTRUNC,
        MSG_DONTROUTE, MSG_DONTWAIT, MSG_EOR, MSG_ERRQUEUE, MSG_MORE, MSG_NOSIGNAL, MSG_OOB,
        MSG_PEEK, MSG_TRUNC, MSG_WAITALL, SCM_CREDENTIALS, SOL_SOCKET, cmsghdr, mmsghdr, msghdr,
        sockaddr, socklen_t, ucred,
    },
};
use memory_addr::PAGE_SIZE_4K;
use tk_linux_net::{
    BatchDeadline, PendingErrorPolicy, ReceiveStep, SocketWaitKind, Timespec64, absolute_deadline,
    batch_deadline, compat_flag_errno, plan_pending_error, receive_wait_target, waitall_continues,
};
use tk_linux_packet::ReceiveFlags as PacketReceiveFlags;
use tk_linux_signal::{SignalInfo, Signo};

use super::{
    SocketSyscallSnapshot,
    addr::SocketAddrExt,
    packet::{decode_send_address, snapshot_address, write_received_address},
    socket::{map_socket_send_error, socket_failure, validate_network_address},
};
use crate::{
    file::{
        FileLike, PacketSocket, PinnedSocketDescription, PreparedSocketMessage, SocketBackendKind,
        WriteBuf, af_alg::AfAlgSendRequest, netlink::SockaddrNl, permission::VfsSecurityContext,
    },
    mm::{
        IoVec, IoVectorBuf, IoVectorBufIo, MAX_RW_COUNT, UserConstPtr, UserMemoryCapability, UserPtr,
        check_io_user_range, map_usercopy_error,
    },
    syscall::net::{CMsg, CMsgBuilder, SCM_MAX_FD},
    task::{
        security::{SocketSecurityContext, dispatch_socket},
        send_signal_to_process,
    },
};

const MAX_RECVMSG_IOVCNT: usize = 1024;
const MAX_MMSG_VLEN: usize = 1024;
const MSG_WAITFORONE: u32 = 0x1_0000;
// Linux bounds ancillary allocation with net.core.optmem_max. TheKernel only
// uses 64 KiB to leave ample room for fragmented ancillary headers
// while imposing a hard parsing/work bound.
const MAX_SENDMSG_CONTROL_LEN: usize = 64 * 1024;
const SOL_SCTP: u32 = 132;
const SOL_DCCP: u32 = 269;
const SOL_HCI: u32 = 0;
const HCI_CMSG_DIR: u32 = 1;
const HCI_CMSG_TSTAMP: u32 = 2;
const DCCP_SCM_PRIORITY: u32 = 1;
const SCTP_SNDRCV: u32 = 1;
const SCTP_SNDINFO: u32 = 2;
const SCTP_RCVINFO: u32 = 3;
const SCTP_NXTINFO: u32 = 4;
const SCTP_PRINFO: u32 = 5;

fn remember_socket_error(socket: &PinnedSocketDescription, error: AxError) {
    if socket.backend() == Ok(SocketBackendKind::Network)
        && let Ok(socket) = socket.network()
    {
        socket.set_pending_error(SocketFault::from_ax_error(error));
    }
}

fn take_pending_socket_error(socket: &PinnedSocketDescription) -> AxResult {
    if socket.backend()? != SocketBackendKind::Network {
        return Ok(());
    }
    let mut error = None;
    socket
        .network()?
        .get_option(GetSocketOption::Error(&mut error))?;
    let Some(error) = error else {
        return Ok(());
    };
    Err(super::opt::socket_fault_error(error).into())
}

fn admitted_sendmmsg_vlen(vlen: u32) -> Option<usize> {
    if vlen == 0 {
        None
    } else {
        Some((vlen as usize).min(MAX_MMSG_VLEN))
    }
}

fn admitted_recvmmsg_vlen(vlen: u32) -> Option<usize> {
    if vlen == 0 {
        None
    } else {
        // Linux do_recvmmsg does not apply sendmmsg's UIO_MAXIOV batch cap.
        // Each contained msghdr still has its own bounded iov admission.
        Some(vlen as usize)
    }
}

const fn recvmmsg_consumes_pending_error(flags: u32) -> bool {
    matches!(
        plan_pending_error(SocketWaitKind::Receive),
        PendingErrorPolicy::ConsumeBeforeAttempt
    ) && flags & MSG_ERRQUEUE == 0
}

fn read_user_copy<T: tk_linux_usercopy::UserAbiValue>(
    capability: &UserMemoryCapability,
    ptr: UserConstPtr<T>,
) -> AxResult<T> {
    capability
        .read_abi_value(ptr.address().as_usize() as *const T)
        .map_err(map_usercopy_error)
}

fn snapshot_user_bytes(
    capability: &UserMemoryCapability,
    ptr: *const u8,
    len: usize,
    limit: usize,
) -> AxResult<Vec<u8>> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if ptr.is_null() {
        return Err(AxError::BadAddress);
    }
    if len > limit {
        return Err(AxError::from(LinuxError::ENOBUFS));
    }

    let mut snapshot = Vec::new();
    snapshot
        .try_reserve_exact(len)
        .map_err(|_| AxError::NoMemory)?;
    snapshot.resize(len, 0);
    capability
        .read_into(ptr, &mut snapshot)
        .map_err(map_usercopy_error)?;
    Ok(snapshot)
}

fn snapshot_iov_payload(iov: IoVectorBuf) -> AxResult<Vec<u8>> {
    let len = iov.len();
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(len)
        .map_err(|_| AxError::NoMemory)?;
    payload.resize(len, 0);
    let read = iov.into_io().read(&mut payload)?;
    if read != len {
        return Err(AxError::BadState);
    }
    Ok(payload)
}

fn write_user_copy<T: tk_linux_usercopy::UserAbiPod>(
    capability: &UserMemoryCapability,
    ptr: UserPtr<T>,
    value: T,
) -> AxResult {
    capability
        .write_bytes(
            ptr.address().as_usize(),
            tk_linux_usercopy::abi_bytes(&value),
        )
        .map_err(map_usercopy_error)
}

fn write_user_field<T: tk_linux_usercopy::UserAbiPod>(
    capability: &UserMemoryCapability,
    base: usize,
    offset: usize,
    value: T,
) -> AxResult {
    let address = base.checked_add(offset).ok_or(AxError::BadAddress)?;
    write_user_copy(capability, UserPtr::<T>::from(address), value)
}

/// A userspace byte source that reports a successfully copied page prefix as
/// ordinary I/O progress. The generic VM buffer performs one all-or-nothing
/// range access; that is correct for snapshots but would make a TCP send lose
/// bytes that preceded a later unmapped page.
struct ProgressiveVmBytes {
    capability: UserMemoryCapability,
    ptr: usize,
    len: usize,
}

impl ProgressiveVmBytes {
    fn new(capability: UserMemoryCapability, ptr: *const u8, len: usize) -> Self {
        Self {
            capability,
            ptr: ptr as usize,
            len,
        }
    }

    fn advance(&mut self, count: usize) {
        self.ptr = self.ptr.wrapping_add(count);
        self.len -= count;
    }
}

impl Read for ProgressiveVmBytes {
    fn read(&mut self, output: &mut [u8]) -> AxResult<usize> {
        let target = self.len.min(output.len());
        let mut copied = 0;
        while copied < target {
            let address = match self.ptr.checked_add(copied) {
                Some(address) => address,
                None => {
                    self.advance(copied);
                    return if copied != 0 {
                        Ok(copied)
                    } else {
                        Err(AxError::BadAddress)
                    };
                }
            };
            let page_offset = address & (PAGE_SIZE_4K - 1);
            let chunk = (target - copied).min(PAGE_SIZE_4K - page_offset);
            if let Err(error) = self
                .capability
                .read_into(address as *const u8, &mut output[copied..copied + chunk])
                .map_err(map_usercopy_error)
            {
                self.advance(copied);
                return if copied != 0 { Ok(copied) } else { Err(error) };
            }
            copied += chunk;
        }
        self.advance(copied);
        Ok(copied)
    }
}

impl IoBuf for ProgressiveVmBytes {
    fn remaining(&self) -> usize {
        self.len
    }
}

/// A userspace destination with page-granular progress. Stream receives use
/// the short-count behavior, while datagram callers set `strict_fault` so a
/// later copyout fault remains an error after the datagram has been consumed.
struct ProgressiveVmBytesMut {
    capability: UserMemoryCapability,
    ptr: usize,
    len: usize,
    strict_fault: bool,
}

impl ProgressiveVmBytesMut {
    fn new(capability: UserMemoryCapability, ptr: *mut u8, len: usize, strict_fault: bool) -> Self {
        Self {
            capability,
            ptr: ptr as usize,
            len,
            strict_fault,
        }
    }

    fn advance(&mut self, count: usize) {
        self.ptr = self.ptr.wrapping_add(count);
        self.len -= count;
    }
}

impl Write for ProgressiveVmBytesMut {
    fn write(&mut self, input: &[u8]) -> AxResult<usize> {
        let target = self.len.min(input.len());
        let mut copied = 0;
        while copied < target {
            let address = match self.ptr.checked_add(copied) {
                Some(address) => address,
                None => {
                    self.advance(copied);
                    return if copied != 0 && !self.strict_fault {
                        Ok(copied)
                    } else {
                        Err(AxError::BadAddress)
                    };
                }
            };
            let page_offset = address & (PAGE_SIZE_4K - 1);
            let chunk = (target - copied).min(PAGE_SIZE_4K - page_offset);
            if let Err(error) = self
                .capability
                .write_bytes(address, &input[copied..copied + chunk])
                .map_err(map_usercopy_error)
            {
                self.advance(copied);
                return if copied != 0 && !self.strict_fault {
                    Ok(copied)
                } else {
                    Err(error)
                };
            }
            copied += chunk;
        }
        self.advance(copied);
        Ok(copied)
    }

    fn flush(&mut self) -> AxResult {
        Ok(())
    }
}

impl IoBufMut for ProgressiveVmBytesMut {
    fn remaining_mut(&self) -> usize {
        self.len
    }
}

// Receive backends that consume a datagram need the destination capacity as
// well as its writable cursor.  This writer has no readable side, but its
// remaining capacity is exactly the `IoBuf` fact required by `WriteBuf`.
impl IoBuf for ProgressiveVmBytesMut {
    fn remaining(&self) -> usize {
        self.remaining_mut()
    }
}

/// Adds page-sized read/write requests around the capability-backed iovec
/// cursor. `IoVectorBufIo` already preserves progress at iovec boundaries;
/// this adapter extends the same rule to a fault in the middle of one iovec.
struct PageProgressIo {
    inner: IoVectorBufIo,
    entries: Vec<IoVec>,
    position: usize,
}

impl PageProgressIo {
    fn new(iov: IoVectorBuf) -> AxResult<Self> {
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(iov.iovcnt())
            .map_err(|_| AxError::NoMemory)?;
        for index in 0..iov.iovcnt() {
            entries.push(iov.entry(index)?);
        }
        Ok(Self {
            inner: iov.into_io(),
            entries,
            position: 0,
        })
    }

    fn chunk_len(&self, requested: usize) -> usize {
        let mut position = self.position;
        for entry in &self.entries {
            let len = entry.iov_len as usize;
            if position >= len {
                position -= len;
                continue;
            }
            let address = (entry.iov_base as usize).wrapping_add(position);
            let page_remaining = PAGE_SIZE_4K - (address & (PAGE_SIZE_4K - 1));
            return requested.min(len - position).min(page_remaining);
        }
        0
    }

    fn advance(&mut self, count: usize) {
        self.position = self.position.saturating_add(count);
    }
}

impl Read for PageProgressIo {
    fn read(&mut self, output: &mut [u8]) -> AxResult<usize> {
        let target = self.inner.remaining().min(output.len());
        let mut copied = 0;
        while copied < target {
            let chunk = self.chunk_len(target - copied);
            if chunk == 0 {
                break;
            }
            match self.inner.read(&mut output[copied..copied + chunk]) {
                Ok(count) => {
                    self.advance(count);
                    copied += count;
                    if count < chunk {
                        break;
                    }
                }
                Err(error) => {
                    return if copied != 0 { Ok(copied) } else { Err(error) };
                }
            }
        }
        Ok(copied)
    }
}

impl Write for PageProgressIo {
    fn write(&mut self, input: &[u8]) -> AxResult<usize> {
        let target = self.inner.remaining_mut().min(input.len());
        let mut copied = 0;
        while copied < target {
            let chunk = self.chunk_len(target - copied);
            if chunk == 0 {
                break;
            }
            match self.inner.write(&input[copied..copied + chunk]) {
                Ok(count) => {
                    self.advance(count);
                    copied += count;
                    if count < chunk {
                        break;
                    }
                }
                Err(error) => {
                    return if copied != 0 { Ok(copied) } else { Err(error) };
                }
            }
        }
        Ok(copied)
    }

    fn flush(&mut self) -> AxResult {
        self.inner.flush()
    }
}

impl IoBuf for PageProgressIo {
    fn remaining(&self) -> usize {
        self.inner.remaining()
    }
}

impl IoBufMut for PageProgressIo {
    fn remaining_mut(&self) -> usize {
        self.inner.remaining_mut()
    }
}

/// `IoVectorBufIo` reports a prefix when a later iovec faults. Datagram
/// transports must turn that prefix back into EFAULT (after consuming the
/// datagram); a short destination caused solely by capacity remains valid.
struct StrictDatagramWrite<T> {
    inner: T,
}

impl<T> StrictDatagramWrite<T> {
    fn new(inner: T) -> Self {
        Self { inner }
    }
}

impl<T: Write + IoBufMut> Write for StrictDatagramWrite<T> {
    fn write(&mut self, input: &[u8]) -> AxResult<usize> {
        let copied = self.inner.write(input)?;
        if copied < input.len() && self.inner.remaining_mut() != 0 {
            return Err(AxError::BadAddress);
        }
        Ok(copied)
    }

    fn flush(&mut self) -> AxResult {
        self.inner.flush()
    }
}

impl<T: Write + IoBufMut> IoBufMut for StrictDatagramWrite<T> {
    fn remaining_mut(&self) -> usize {
        self.inner.remaining_mut()
    }
}

impl<T: Write + IoBufMut> IoBuf for StrictDatagramWrite<T> {
    fn remaining(&self) -> usize {
        self.remaining_mut()
    }
}

/// `MSG_WAITALL` is a byte-stream completion rule.  Linux sets the receive
/// target to the whole request only through `sock_rcvlowat()` in
/// `tcp_recvmsg_locked()` and `unix_stream_read_generic()`; every datagram
/// protocol returns exactly one record whatever the flag says.  A UNIX
/// `SOCK_SEQPACKET` endpoint keeps its record boundaries here.
fn is_byte_stream(socket: &AxSocket) -> bool {
    match socket {
        AxSocket::Tcp(_) => true,
        AxSocket::Unix(unix) => !unix.is_record_oriented(),
        _ => false,
    }
}

fn recv_copyout_requires_error(socket: &PinnedSocketDescription) -> AxResult<bool> {
    // axnet's UDP receive dequeues before invoking `dst.write`, while MSG_PEEK
    // takes the non-consuming peek path. Unix datagrams follow the same
    // consume-before-copy contract. Keep a usercopy fault an error here so a
    // consumed datagram is not reported as a successful short message, while
    // the lower peek path still retains its record.
    match socket.backend()? {
        SocketBackendKind::Packet | SocketBackendKind::Netlink => Ok(true),
        SocketBackendKind::Network => {
            let socket = socket.network()?;
            Ok(match &socket.inner {
                AxSocket::Raw(_) | AxSocket::Udp(_) | AxSocket::Sctp(_) => true,
                AxSocket::Unix(unix) => unix.is_record_oriented(),
                _ => false,
            })
        }
        _ => Ok(false),
    }
}

#[derive(Clone, Copy, Debug)]
struct ValidatedRecvFlags {
    raw: u32,
    generic: RecvFlags,
    defer_packet_mechanism: bool,
}

impl ValidatedRecvFlags {
    fn packet_flags(self) -> AxResult<PacketReceiveFlags> {
        debug_assert!(self.defer_packet_mechanism);
        // `net/packet/af_packet.c:packet_recvmsg()` is the one protocol that
        // refuses receive flags it does not consume, with its own allow-list:
        //   err = -EINVAL;
        //   if (flags & ~(MSG_PEEK|MSG_DONTWAIT|MSG_TRUNC|MSG_CMSG_COMPAT|MSG_ERRQUEUE))
        //           goto out;
        // so `MSG_WAITALL`, `MSG_OOB` and `MSG_CMSG_CLOEXEC` are EINVAL here
        // even though the other families ignore them.
        if let Some(errno) = tk_linux_net::packet_recvmsg_flag_errno(self.raw) {
            return Err(LinuxError::try_from(errno)
                .map_err(|_| AxError::InvalidInput)?
                .into());
        }
        if self.raw & MSG_ERRQUEUE != 0 {
            return Err(LinuxError::EAGAIN.into());
        }
        let mut bits = 0;
        if self.generic.contains(RecvFlags::PEEK) {
            bits |= MSG_PEEK;
        }
        if self.generic.contains(RecvFlags::TRUNCATE) {
            bits |= MSG_TRUNC;
        }
        PacketReceiveFlags::from_bits(bits).map_err(crate::file::packet_socket::packet_error)
    }

    fn insert_dont_wait(&mut self) {
        self.raw |= MSG_DONTWAIT;
        self.generic |= RecvFlags::DONT_WAIT;
    }
}

/// Maps the raw `MSG_*` receive bits onto the transport-neutral
/// [`RecvFlags`].
///
/// Linux has no socket-layer receive allow-list: `__sys_recvfrom()`
/// (`net/socket.c:2293-2302`) and `____sys_recvmsg()` (`:2895-2904`) hand
/// `flags` to the protocol unchanged, and each protocol reads only the bits it
/// consumes: `udp_recvmsg()` tests `MSG_PEEK`, `MSG_ERRQUEUE` and `MSG_TRUNC`
/// (`net/ipv4/udp.c:2031-2131`) and leaves `MSG_DONTWAIT` to
/// `__skb_recv_udp()` (`:1933`), while `tcp_recvmsg_locked()` tests
/// `MSG_DONTWAIT`, `MSG_OOB`, `MSG_PEEK` and `MSG_WAITALL`
/// (`net/ipv4/tcp.c:2678-2706`), `MSG_TRUNC` in the copy path (`:2834`) and
/// `MSG_SOCK_DEVMEM` in the devmem path (`:2849`).  Bits that no layer knows are
/// therefore accepted and ignored; the one bit whose *meaning* is per-transport,
/// `MSG_OOB`, is answered by [`check_msg_oob`] once the transport is known.
///
/// `MSG_WAITALL` is not a rejection anywhere either: only the byte-stream
/// transports honour it through `sock_rcvlowat(sk, flags & MSG_WAITALL, len)`,
/// and the completion loop lives in `recv_impl`.
fn validate_recvmsg_flags(
    flags: u32,
    defer_packet_mechanism: bool,
) -> AxResult<ValidatedRecvFlags> {
    let mut recv_flags = RecvFlags::empty();
    if flags & MSG_PEEK != 0 {
        recv_flags |= RecvFlags::PEEK;
    }
    if flags & MSG_TRUNC != 0 {
        recv_flags |= RecvFlags::TRUNCATE;
    }
    if flags & MSG_DONTWAIT != 0 {
        recv_flags |= RecvFlags::DONT_WAIT;
    }
    Ok(ValidatedRecvFlags {
        raw: flags,
        generic: recv_flags,
        defer_packet_mechanism,
    })
}

/// The protocol `MSG_OOB` reaches for the concrete transport behind `socket`.
fn msg_oob_transport(socket: &AxSocket) -> tk_linux_net::MsgOobTransport {
    match socket {
        AxSocket::Tcp(_) => tk_linux_net::MsgOobTransport::Tcp,
        AxSocket::Udp(_) => tk_linux_net::MsgOobTransport::Udp,
        AxSocket::Raw(_) => tk_linux_net::MsgOobTransport::Raw,
        // `unix_seqpacket_sendmsg()`/`unix_seqpacket_recvmsg()` are thin
        // wrappers over the datagram pair (`net/unix/af_unix.c:2522-2550`), so
        // both record-oriented AF_UNIX types share its `MSG_OOB` answer.
        AxSocket::Unix(unix) if unix.is_datagram() || unix.is_seqpacket() => {
            tk_linux_net::MsgOobTransport::UnixDatagram
        }
        AxSocket::Unix(_) => tk_linux_net::MsgOobTransport::UnixStream,
        AxSocket::Sctp(_) => tk_linux_net::MsgOobTransport::Sctp,
        // Linux v7.2.3 has no DCCP: `net/dccp` and its `IP_DCCP` Kconfig entry
        // are absent from the tree, so there is no reference answer to copy.
        // This transport keeps the pre-existing `EOPNOTSUPP`.
        AxSocket::Dccp(_) => tk_linux_net::MsgOobTransport::UnixDatagram,
    }
}

/// `CONFIG_AF_UNIX_OOB` is set in the pinned v7.2.3 oracle's config
/// (`build-7.2.3/.config`), so the answers this kernel owes are the ones
/// `unix_stream_sendmsg()`/`unix_stream_recv_urg()` give under that option.
///
/// This kernel's AF_UNIX stream has no single-byte urgent queue, so the only
/// representable state is "nothing queued": a receive answers `EINVAL` exactly
/// as `unix_stream_recv_urg()` does for a NULL `u->oob_skb`, and a send
/// consumes the bit and reports the whole length while the final octet travels
/// in band instead of being held back.  That divergence is recorded, not
/// hidden: `MSG_OOB` on an AF_UNIX stream is a real answer, but a peer reading
/// the urgent octet back out of band is not modelled.
const UNIX_OOB_SUPPORTED: bool = true;

/// Linux's per-protocol `MSG_OOB` answer for one concrete transport.
///
/// The table itself is [`tk_linux_net::msg_oob_errno`]; this function only
/// names the transport.  `AF_PACKET` is deliberately absent: its receive-side
/// refusal is the `packet_recvmsg()` allow-list that
/// [`ValidatedRecvFlags::packet_flags`] already applies, and answering here
/// would move it ahead of the error-queue diversion that allow-list orders it
/// after.
fn check_msg_oob(
    transport: tk_linux_net::MsgOobTransport,
    direction: tk_linux_net::MessageDirection,
    flags: u32,
) -> AxResult<()> {
    if flags & MSG_OOB == 0 {
        return Ok(());
    }
    match tk_linux_net::msg_oob_errno(transport, direction, UNIX_OOB_SUPPORTED) {
        Some(errno) => Err(LinuxError::try_from(errno)
            .map_err(|_| AxError::InvalidInput)?
            .into()),
        None => Ok(()),
    }
}

/// The receive-side `MSG_OOB` admission for a resolved socket.
///
/// The network backend's answer depends on the concrete transport, so the
/// socket must already be resolved before this runs.
fn check_receive_oob(socket: &PinnedSocketDescription, flags: u32) -> AxResult<()> {
    match socket.backend()? {
        SocketBackendKind::Network => check_msg_oob(
            msg_oob_transport(&socket.network()?.inner),
            tk_linux_net::MessageDirection::Receive,
            flags,
        ),
        SocketBackendKind::Netlink => check_msg_oob(
            tk_linux_net::MsgOobTransport::Netlink,
            tk_linux_net::MessageDirection::Receive,
            flags,
        ),
        // AF_PACKET's allow-list and the XDP doorbell answer for themselves.
        // AF_ALG has no receive operation at all — `crypto/af_alg.c:488` binds
        // `.recvmsg = sock_no_recvmsg` — so its refusal is not a `MSG_OOB`
        // answer and belongs to whichever stage owns that operation.
        SocketBackendKind::Packet
        | SocketBackendKind::Xdp
        | SocketBackendKind::AfAlg
        | SocketBackendKind::Bluetooth => Ok(()),
    }
}

/// `net/socket.c` gives the `msghdr`-shaped entry points
/// (`__sys_sendmsg`, `__sys_sendmmsg`, `__sys_recvmsg` and
/// `SYSCALL_DEFINE5(recvmmsg)`) a `forbid_cmsg_compat` rule that returns
/// `EINVAL` before the descriptor lookup, so a bad descriptor and a compat flag
/// together report `EINVAL`.  `sendto` and `recvfrom` never check it.
fn reject_compat_sendmsg_flags(flags: u32) -> AxResult {
    match compat_flag_errno(flags) {
        Some(errno) => Err(LinuxError::try_from(errno)
            .map_err(|_| AxError::InvalidInput)?
            .into()),
        None => Ok(()),
    }
}

/// Maps the raw `MSG_*` send bits onto the transport-neutral [`SendFlags`].
///
/// `__sys_sendto()` clears only `MSG_INTERNAL_SENDMSG_FLAGS` and passes the rest
/// through — `flags &= ~MSG_INTERNAL_SENDMSG_FLAGS; … msg.msg_flags = flags;`
/// (`net/socket.c:2248-2252`) — and `____sys_sendmsg()` does the same
/// (`:2666-2684`).  There is no socket-layer send allow-list, so each protocol
/// decides:
///
/// * UDP rejects only `MSG_OOB` (`net/ipv4/udp.c:1260-1261`), corks on
///   `MSG_MORE` (`:1235`), narrows the route on `MSG_DONTROUTE`
///   (`include/net/ip.h:251-260`) and confirms the neighbour on `MSG_CONFIRM`
///   (`:1426-1427`).
/// * TCP rejects nothing: `MSG_OOB` is consumed by `tcp_mark_urg()`
///   (`net/ipv4/tcp.c:715-718`), `MSG_EOR` marks the segment (`:1382`),
///   `MSG_ZEROCOPY` is inert without `SO_ZEROCOPY` (`:1140-1156`), and
///   `MSG_FASTOPEN` needs the fast-open machinery this kernel does not have.
/// * Bits no protocol reads (for example `MSG_SYN`, `MSG_RST`, `MSG_FIN` or
///   `MSG_BATCH`) are accepted and ignored.
///
/// `MSG_OOB` carries no [`SendFlags`] bit of its own: the transports that
/// consume it treat it as a marker on the payload rather than as transfer
/// policy, and the transports that refuse it are answered by [`check_msg_oob`]
/// once the socket is resolved.
fn validate_sendmsg_flags(flags: u32) -> AxResult<SendFlags> {
    let mut send_flags = SendFlags::empty();
    if flags & MSG_DONTWAIT != 0 {
        send_flags |= SendFlags::DONT_WAIT;
    }
    if flags & MSG_MORE != 0 {
        send_flags |= SendFlags::MORE;
    }
    if flags & MSG_DONTROUTE != 0 {
        send_flags |= SendFlags::DONT_ROUTE;
    }
    if flags & MSG_CONFIRM != 0 {
        send_flags |= SendFlags::CONFIRM;
    }
    if flags & MSG_EOR != 0 {
        send_flags |= SendFlags::EOR;
    }
    if flags & tk_linux_net::MSG_PROBE != 0 {
        send_flags |= SendFlags::PROBE;
    }
    if flags & tk_linux_net::MSG_ZEROCOPY != 0 {
        send_flags |= SendFlags::ZEROCOPY;
    }
    if flags & tk_linux_net::MSG_FASTOPEN != 0 {
        send_flags |= SendFlags::FASTOPEN;
    }
    Ok(send_flags)
}

fn validate_recvmsg_iovlen(iovlen: usize) -> AxResult {
    if iovlen > MAX_RECVMSG_IOVCNT {
        Err(LinuxError::EMSGSIZE.into())
    } else {
        Ok(())
    }
}

fn raise_sigpipe(process: u32) {
    let _ = send_signal_to_process(process, Some(SignalInfo::new_kernel(Signo::SIGPIPE)));
}

fn cmsg_align(len: usize) -> Option<usize> {
    len.checked_add(size_of::<usize>() - 1)
        .map(|len| len & !(size_of::<usize>() - 1))
}

fn native_u16(bytes: &[u8], offset: usize) -> AxResult<u16> {
    Ok(u16::from_ne_bytes(
        bytes
            .get(offset..offset + 2)
            .ok_or(AxError::InvalidInput)?
            .try_into()
            .unwrap(),
    ))
}

fn native_u32(bytes: &[u8], offset: usize) -> AxResult<u32> {
    Ok(u32::from_ne_bytes(
        bytes
            .get(offset..offset + 4)
            .ok_or(AxError::InvalidInput)?
            .try_into()
            .unwrap(),
    ))
}

fn read_cmsg_body(
    capability: &UserMemoryCapability,
    header_address: usize,
    header: &cmsghdr,
    exact_len: usize,
) -> AxResult<Vec<u8>> {
    let body_len = header
        .cmsg_len
        .checked_sub(size_of::<cmsghdr>())
        .ok_or(AxError::InvalidInput)?;
    if body_len != exact_len {
        return Err(AxError::InvalidInput);
    }
    let data_address = header_address
        .checked_add(size_of::<cmsghdr>())
        .ok_or(AxError::BadAddress)?;
    snapshot_user_bytes(capability, data_address as *const u8, body_len, exact_len)
}

/// Decodes Linux's three send-side SCTP cmsghdr formats.  The `sndrcv` and
/// `sndinfo` alternatives are mutually exclusive; PRINFO may refine either.
fn parse_sctp_send_cmsg(
    capability: &UserMemoryCapability,
    header_address: usize,
    header: &cmsghdr,
    metadata: &mut Option<SctpSendMetadata>,
    send_info_seen: &mut bool,
    pr_info_seen: &mut bool,
) -> AxResult<()> {
    let replace = |mut value: SctpSendMetadata,
                   metadata: &mut Option<SctpSendMetadata>,
                   send_info_seen: &mut bool|
     -> AxResult<()> {
        if *send_info_seen {
            Err(AxError::InvalidInput)
        } else {
            if let Some(pr) = metadata.take() {
                value.pr_policy = pr.pr_policy;
                value.pr_value = pr.pr_value;
            }
            *metadata = Some(value);
            *send_info_seen = true;
            Ok(())
        }
    };
    match header.cmsg_type as u32 {
        SCTP_SNDRCV => {
            let body = read_cmsg_body(capability, header_address, header, 32)?;
            let flags = native_u16(&body, 4)?;
            replace(
                SctpSendMetadata {
                    stream: native_u16(&body, 0)?,
                    flags,
                    ppid: native_u32(&body, 8)?,
                    context: native_u32(&body, 12)?,
                    pr_policy: flags & 0x0030,
                    pr_value: native_u32(&body, 16)?,
                    ..Default::default()
                },
                metadata,
                send_info_seen,
            )
        }
        SCTP_SNDINFO => {
            let body = read_cmsg_body(capability, header_address, header, 16)?;
            replace(
                SctpSendMetadata {
                    stream: native_u16(&body, 0)?,
                    flags: native_u16(&body, 2)?,
                    ppid: native_u32(&body, 4)?,
                    context: native_u32(&body, 8)?,
                    ..Default::default()
                },
                metadata,
                send_info_seen,
            )
        }
        SCTP_PRINFO => {
            if *pr_info_seen {
                return Err(AxError::InvalidInput);
            }
            let body = read_cmsg_body(capability, header_address, header, 8)?;
            let value = metadata.get_or_insert_with(Default::default);
            value.pr_policy = native_u16(&body, 0)?;
            value.pr_value = native_u32(&body, 4)?;
            *pr_info_seen = true;
            Ok(())
        }
        _ => Err(AxError::InvalidInput),
    }
}

fn validate_send_credentials(
    snapshot: &SocketSyscallSnapshot,
    supplied: ucred,
) -> AxResult<SocketCredentials> {
    let actor = snapshot.actor();
    let namespace = actor.user_ns();
    let uid = namespace
        .make_kuid(supplied.uid)
        .ok_or(AxError::InvalidInput)?;
    let gid = namespace
        .make_kgid(supplied.gid)
        .ok_or(AxError::InvalidInput)?;
    let ids = actor.ids();
    let pid_namespace = snapshot.pid_namespace();
    // Linux checks IDs against real, effective and saved IDs, and checks
    // capabilities in the owning namespaces before resolving an alternate PID.
    if (pid_namespace.visible_pid_checked(snapshot.pid()) != Some(supplied.pid as u32)
        && !crate::task::ns_capable(actor, pid_namespace.owner_user_ns(), CAP_SYS_ADMIN))
        || (uid != ids.ruid
            && uid != ids.euid
            && uid != ids.suid
            && !crate::task::ns_capable(actor, namespace, CAP_SETUID))
        || (gid != ids.rgid
            && gid != ids.egid
            && gid != ids.sgid
            && !crate::task::ns_capable(actor, namespace, CAP_SETGID))
    {
        return Err(AxError::OperationNotPermitted);
    }
    let pid = (supplied.pid > 0 && supplied.pid <= i32::MAX as u32)
        .then(|| pid_namespace.resolve_visible_pid(supplied.pid as u32))
        .flatten()
        .ok_or(AxError::from(LinuxError::ESRCH))?;
    Ok(SocketCredentials::new(pid, uid.into_raw(), gid.into_raw()))
}

fn parse_send_control(
    capability: &UserMemoryCapability,
    msg: &msghdr,
    sctp: bool,
    dccp: bool,
    unix: bool,
    snapshot: &SocketSyscallSnapshot,
) -> AxResult<(Vec<CMsgData>, Option<SocketCredentials>)> {
    if msg.msg_controllen == 0 {
        return Ok((Vec::new(), None));
    }
    if msg.msg_control.is_null() {
        return Err(AxError::BadAddress);
    }
    if msg.msg_controllen > MAX_SENDMSG_CONTROL_LEN {
        return Err(AxError::from(LinuxError::ENOBUFS));
    }

    let base = msg.msg_control as usize;
    base.checked_add(msg.msg_controllen)
        .ok_or(AxError::BadAddress)?;

    let mut rights = Vec::new();
    let mut credentials = None;
    let mut sctp_metadata = None;
    let mut dccp_priority = None;
    let mut sctp_send_info_seen = false;
    let mut sctp_pr_info_seen = false;
    rights
        .try_reserve_exact(SCM_MAX_FD)
        .map_err(|_| AxError::NoMemory)?;

    let mut offset = 0usize;
    while msg.msg_controllen - offset >= size_of::<cmsghdr>() {
        let hdr_addr = base.checked_add(offset).ok_or(AxError::BadAddress)?;
        let hdr = read_user_copy(capability, UserConstPtr::<cmsghdr>::from(hdr_addr))?;
        let remaining = msg.msg_controllen - offset;
        if hdr.cmsg_len < size_of::<cmsghdr>() || hdr.cmsg_len > remaining {
            return Err(AxError::InvalidInput);
        }
        if hdr.cmsg_level as u32 == SOL_SOCKET && hdr.cmsg_type as u32 == SCM_CREDENTIALS {
            if !unix {
                return Err(AxError::InvalidInput);
            }
            let body = read_cmsg_body(capability, hdr_addr, &hdr, size_of::<ucred>())?;
            let supplied = ucred {
                pid: u32::from_ne_bytes(body[0..4].try_into().unwrap()),
                uid: u32::from_ne_bytes(body[4..8].try_into().unwrap()),
                gid: u32::from_ne_bytes(body[8..12].try_into().unwrap()),
            };
            // Linux validates every occurrence; the final credentials win.
            credentials = Some(validate_send_credentials(snapshot, supplied)?);
        } else if (hdr.cmsg_level as u32) == SOL_SCTP {
            if !sctp {
                return Err(AxError::InvalidInput);
            }
            parse_sctp_send_cmsg(
                capability,
                hdr_addr,
                &hdr,
                &mut sctp_metadata,
                &mut sctp_send_info_seen,
                &mut sctp_pr_info_seen,
            )?;
        } else if (hdr.cmsg_level as u32) == SOL_DCCP {
            if !dccp || (hdr.cmsg_type as u32) != DCCP_SCM_PRIORITY {
                return Err(AxError::InvalidInput);
            }
            if dccp_priority.is_some() {
                return Err(AxError::InvalidInput);
            }
            let body = read_cmsg_body(capability, hdr_addr, &hdr, size_of::<u32>())?;
            dccp_priority = Some(u32::from_ne_bytes(
                body.try_into().expect("exact cmsg body"),
            ));
        } else {
            CMsg::append_rights(capability, hdr_addr, &hdr, &mut rights)?;
        }

        let aligned = cmsg_align(hdr.cmsg_len).ok_or(AxError::InvalidInput)?;
        if aligned > remaining {
            // A final cmsg needs CMSG_LEN bytes; trailing CMSG_SPACE padding is
            // optional when there is no following header.
            break;
        }
        offset = offset.checked_add(aligned).ok_or(AxError::InvalidInput)?;
    }

    let mut cmsg = Vec::new();
    if let Some(rights) = CMsg::from_rights(rights)? {
        cmsg.try_reserve_exact(1).map_err(|_| AxError::NoMemory)?;
        cmsg.push(rights);
    }
    if let Some(metadata) = sctp_metadata {
        if !cmsg.is_empty() || dccp_priority.is_some() {
            // SCTP ancillary data is protocol metadata, not Unix descriptor
            // passing; reject a mixed control buffer before payload transfer.
            return Err(AxError::InvalidInput);
        }
        cmsg.try_reserve_exact(1).map_err(|_| AxError::NoMemory)?;
        cmsg.push(CMsg::sctp_send(
            metadata.stream,
            metadata.flags,
            metadata.ppid,
            metadata.context,
            metadata.pr_policy,
            metadata.pr_value,
        )?);
    }
    if let Some(priority) = dccp_priority {
        if !cmsg.is_empty() {
            return Err(AxError::InvalidInput);
        }
        cmsg.try_reserve_exact(1).map_err(|_| AxError::NoMemory)?;
        cmsg.push(CMsg::dccp_priority(priority)?);
    }
    Ok((cmsg, credentials))
}

fn mmsg_address(base: usize, index: usize) -> AxResult<usize> {
    let offset = index
        .checked_mul(size_of::<mmsghdr>())
        .ok_or(AxError::BadAddress)?;
    base.checked_add(offset).ok_or(AxError::BadAddress)
}

const fn partial_receive_transport_fault(error: AxError) -> bool {
    // A partial receive return suppresses the immediate error, but only a
    // fault reported by the transport belongs to the socket's SO_ERROR state.
    // Importing a later mmsghdr or publishing its result can fail locally
    // (EFAULT, EINVAL, address arithmetic, etc.); turning those into
    // SocketFault::Other would leak a spurious EIO into the next operation.
    matches!(error, AxError::ConnectionRefused | AxError::ConnectionReset)
}

/// Leaves a transport fault observable to the next admitted operation after a
/// partial receive return, the way Linux leaves `sk_err` set.
fn remember_receive_fault(socket: &PinnedSocketDescription, error: AxError) {
    if !partial_receive_transport_fault(error) {
        return;
    }
    remember_socket_error(socket, error);
}

const fn rights_push_was_truncated(expected: usize, result: super::cmsg::RightsPushResult) -> bool {
    result.installed < expected || !result.published
}

fn should_raise_sigpipe(error: AxError, flags: u32) -> bool {
    error == AxError::BrokenPipe && flags & MSG_NOSIGNAL == 0
}

fn hci_timestamp_timeval(timestamp_nanos: u64) -> [u8; 16] {
    let mut timeval = [0u8; 16];
    let seconds = (timestamp_nanos / 1_000_000_000) as i64;
    let microseconds = ((timestamp_nanos % 1_000_000_000) / 1_000) as i64;
    timeval[..8].copy_from_slice(&seconds.to_ne_bytes());
    timeval[8..].copy_from_slice(&microseconds.to_ne_bytes());
    timeval
}

const fn effective_message_flags(flags: u32, nonblocking: bool) -> u32 {
    if nonblocking {
        flags | MSG_DONTWAIT
    } else {
        flags
    }
}

/// Completes the AF_PACKET mechanism phase after policy admission.
///
/// The lower-device/MTU plan is prepared before allocation or payload copy.
/// This is the ordering Linux's `packet_snd` relies on: an invalid explicit
/// interface remains `ENXIO` even when the payload mapping would later fault.
fn send_packet_after_security(
    socket: &PacketSocket,
    mut src: impl Read + IoBuf,
    destination: Option<tk_linux_packet::PacketSendAddress>,
    ancillary_items: usize,
) -> AxResult<usize> {
    // A TPACKET_TX_RING is producer-owned by userspace and has no separate
    // submission syscall.  Linux observes SEND_REQUEST frames at the next
    // packet send boundary, before admitting this ordinary sendmsg payload.
    // Keep that ordering so an invalid explicit destination still leaves a
    // subsequently submitted ring frame visible to the packet device.
    socket.flush_tx_ring()?;
    let len = src.remaining();
    let plan = socket.prepare_send(len, destination)?;
    if ancillary_items != 0 {
        return Err(LinuxError::EOPNOTSUPP.into());
    }
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(len)
        .map_err(|_| AxError::NoMemory)?;
    payload.resize(len, 0);
    src.read_exact(&mut payload)?;
    socket.send_prepared(plan, &payload)
}

fn take_sctp_send_metadata(cmsg: Vec<CMsgData>) -> AxResult<SctpSendMetadata> {
    let mut metadata = SctpSendMetadata::default();
    let mut found = false;
    for cmsg in cmsg {
        let cmsg = cmsg.downcast::<CMsg>().map_err(|_| AxError::InvalidInput)?;
        match *cmsg {
            CMsg::SctpSend {
                stream,
                flags,
                ppid,
                context,
                pr_policy,
                pr_value,
            } if !found => {
                metadata = SctpSendMetadata {
                    stream,
                    flags,
                    ppid,
                    context,
                    pr_policy,
                    pr_value,
                };
                found = true;
            }
            _ => return Err(AxError::InvalidInput),
        }
    }
    Ok(metadata)
}

/// Consumes the one DCCP per-record priority ancillary value.  Parsing has
/// already rejected mixed/duplicate control messages; keep this second check
/// so internal callers cannot bypass the ABI boundary and silently lose one.
fn take_dccp_send_priority(cmsg: Vec<CMsgData>) -> AxResult<Option<u32>> {
    let mut priority = None;
    for cmsg in cmsg {
        let cmsg = cmsg.downcast::<CMsg>().map_err(|_| AxError::InvalidInput)?;
        let CMsg::DccpPriority(value) = *cmsg else {
            return Err(AxError::InvalidInput);
        };
        if priority.replace(value).is_some() {
            return Err(AxError::InvalidInput);
        }
    }
    Ok(priority)
}

fn sctp_rcvinfo_bytes(metadata: SctpRecvMetadata) -> [u8; 32] {
    let mut bytes = [0_u8; 32];
    bytes[0..2].copy_from_slice(&metadata.stream.to_ne_bytes());
    bytes[2..4].copy_from_slice(&metadata.ssn.to_ne_bytes());
    bytes[4..6].copy_from_slice(&metadata.flags.to_ne_bytes());
    bytes[8..12].copy_from_slice(&metadata.ppid.to_ne_bytes());
    bytes[12..16].copy_from_slice(&metadata.tsn.to_ne_bytes());
    bytes[16..20].copy_from_slice(&metadata.cumtsn.to_ne_bytes());
    bytes[20..24].copy_from_slice(&metadata.context.to_ne_bytes());
    bytes[24..28].copy_from_slice(&metadata.assoc_id.to_ne_bytes());
    bytes
}

fn sctp_nxtinfo_bytes(metadata: axnet::sctp::SctpNextMetadata) -> [u8; 16] {
    let mut bytes = [0_u8; 16];
    bytes[0..2].copy_from_slice(&metadata.stream.to_ne_bytes());
    bytes[2..4].copy_from_slice(&metadata.flags.to_ne_bytes());
    bytes[4..8].copy_from_slice(&metadata.ppid.to_ne_bytes());
    bytes[8..12].copy_from_slice(&metadata.length.to_ne_bytes());
    bytes[12..16].copy_from_slice(&metadata.assoc_id.to_ne_bytes());
    bytes
}

fn send_impl(
    capability: &UserMemoryCapability,
    socket: &PinnedSocketDescription,
    snapshot: &SocketSyscallSnapshot,
    fd: i32,
    mut src: impl Read + IoBuf,
    flags: u32,
    addr: UserConstPtr<sockaddr>,
    addrlen: socklen_t,
    cmsg: Vec<CMsgData>,
    credentials: Option<SocketCredentials>,
    packet_control_length: usize,
    iov_count: usize,
    control_length: usize,
) -> AxResult<isize> {
    let backend = socket.backend()?;
    let send_flags = if backend == SocketBackendKind::Packet {
        None
    } else {
        Some(validate_sendmsg_flags(flags)?)
    };
    let (network_addr, packet_address, netlink_address) = match backend {
        SocketBackendKind::Network if !addr.is_null() && addrlen != 0 => (
            Some(SocketAddrEx::read_from_user(capability, addr, addrlen)?),
            None,
            None,
        ),
        SocketBackendKind::Packet if !addr.is_null() => (
            None,
            Some(snapshot_address(capability, addr, addrlen)?),
            None,
        ),
        SocketBackendKind::Netlink if !addr.is_null() || addrlen != 0 => (
            None,
            None,
            Some(read_netlink_send_address(capability, addr, addrlen)?),
        ),
        _ => (None, None, None),
    };
    let mut message = PreparedSocketMessage::new(
        flags,
        iov_count,
        if network_addr.is_some() || packet_address.is_some() || netlink_address.is_some() {
            addrlen as usize
        } else {
            0
        },
        control_length,
        cmsg.len(),
    );
    if let Some(address) = packet_address.clone() {
        message = message.with_packet_address(address);
    }
    let socket_ref = socket.security_ref()?;
    dispatch_socket(&SocketSecurityContext::send_message(
        snapshot.actor(),
        &socket_ref,
        &message,
        src.remaining(),
    ))?;

    if backend == SocketBackendKind::Netlink {
        let socket = socket.netlink()?;
        debug!("sys_send <= fd: {fd}, flags: {flags}, netlink");
        // `netlink_sendmsg()` refuses `MSG_OOB` before it looks at anything
        // else in the message (`net/netlink/af_netlink.c:1830-1831`).
        check_msg_oob(
            tk_linux_net::MsgOobTransport::Netlink,
            tk_linux_net::MessageDirection::Send,
            flags,
        )?;
        if !cmsg.is_empty() {
            return Err(AxError::OperationNotSupported);
        }
        return socket
            .write_to_with_actor(
                &mut src,
                snapshot.actor(),
                snapshot.pid(),
                netlink_address,
                flags & MSG_DONTWAIT != 0,
            )
            .map(|sent| sent as isize);
    }

    if backend == SocketBackendKind::Packet {
        // Linux packet_snd consumes MSG_DONTWAIT for allocation policy and
        // otherwise leaves ordinary send flags uninterpreted. This bounded
        // adapter does not wait for transmit capacity, so the raw flags need
        // only remain visible to policy above; do not apply stream/datagram
        // protocol whitelists to AF_PACKET.
        let destination = packet_address
            .as_ref()
            .map(decode_send_address)
            .transpose()?;
        debug!("sys_send <= fd: {fd}, flags: {flags}, packet: {destination:?}");
        let ancillary_items = usize::from(packet_control_length != 0 || !cmsg.is_empty());
        return send_packet_after_security(socket.packet()?, src, destination, ancillary_items)
            .map(|sent| sent as isize);
    }

    debug!("sys_send <= fd: {fd}, flags: {flags}, addr: {network_addr:?}");

    if backend == SocketBackendKind::Xdp {
        // AF_XDP transmit data lives exclusively in the UMEM TX ring.  A
        // sendmsg/sendto is its doorbell, not a byte-stream write; consuming
        // iovecs here would create a second, incompatible data path.
        socket.xdp()?.endpoint().kick_tx()?;
        return Ok(0);
    }
    if backend == SocketBackendKind::Bluetooth {
        if !cmsg.is_empty() {
            return Err(AxError::OperationNotSupported);
        }
        return socket
            .bluetooth()?
            .write(&mut src)
            .map(|sent| sent as isize);
    }
    if backend != SocketBackendKind::Network {
        return Err(AxError::NotASocket);
    }
    let nonblocking = socket.nonblocking();
    let socket = socket.network()?;
    if let Some(address) = network_addr.as_ref() {
        validate_network_address(&socket.inner, address)?;
    }
    // Linux runs the Landlock socket_sendmsg hook after the protocol-level
    // address admission and before the transport sees the payload.
    super::socket::check_landlock_sendmsg(&socket.inner, network_addr.as_ref())?;
    if matches!(&socket.inner, AxSocket::Udp(_)) && src.remaining() > axnet::udp::MAX_UDP_SEND_LEN {
        return Err(socket_failure(tk_linux_net::SocketFailure::MessageTooLarge));
    }
    // The per-protocol `MSG_OOB` answer.  `udp_sendmsg()` tests the bit only
    // after its `len > 0xFFFF` bound (`net/ipv4/udp.c:1254-1261`), and every
    // rejecting protocol returns before its transmit path, so this must precede
    // the namespace output policy below.
    check_msg_oob(
        msg_oob_transport(&socket.inner),
        tk_linux_net::MessageDirection::Send,
        flags,
    )?;
    // Socket transports hand payload to axnet after this boundary, where the
    // IP header is constructed.  Run the namespace OUTPUT policy here so
    // TCP/UDP/raw traffic cannot bypass the same nft/iptables graph that
    // AF_PACKET uses; raw and TUN packet paths additionally provide headers
    // to the conntrack/NAT traversal entry.
    crate::syscall::iptables_output_verdict(socket.net_namespace())?;
    crate::file::netlink::nft_output_verdict(socket.net_namespace())?;
    let mut options = SendOptions {
        to: network_addr,
        flags: send_flags.ok_or(AxError::BadState)?,
        cmsg,
        credentials_explicit: credentials.is_some(),
        credentials: Some(credentials.unwrap_or_else(|| snapshot.automatic_unix_credentials())),
        nonblocking_override: Some(nonblocking),
    };
    if let AxSocket::Unix(unix) = &socket.inner
        && !unix.is_datagram()
        && let Some(endpoint) = unix.peer_endpoint_identity()
    {
        super::cmsg::set_scm_rights_endpoint_owner(&mut options.cmsg, endpoint.raw())?;
    }
    let sent = match &socket.inner {
        AxSocket::Unix(unix) if unix.is_datagram() => {
            let mut reservation = match options.to.as_ref() {
                Some(SocketAddrEx::Unix(UnixSocketAddr::Path(path))) => {
                    let security = VfsSecurityContext::new(snapshot.actor().clone());
                    let target = crate::file::unix_socket::resolve_peer(
                        path.clone(),
                        &security,
                        crate::file::unix_socket::UnixPeerKind::of(unix),
                    )?;
                    unix.prepare_send_to_resolved(options, target)
                        .map_err(|error| map_socket_send_error(&socket.inner, error))?
                }
                _ => unix
                    .prepare_may_send(options)
                    .map_err(|error| map_socket_send_error(&socket.inner, error))?,
            };
            let receiving = crate::file::UnixEndpointSecurityRef::new(
                reservation.receiving_identity(),
                socket.net_namespace(),
                &reservation,
            );
            dispatch_socket(&SocketSecurityContext::unix_may_send(
                snapshot.actor(),
                &socket_ref,
                &receiving,
            ))?;
            let receiving_endpoint = reservation.receiving_identity().raw();
            super::cmsg::set_scm_rights_endpoint_owner(reservation.cmsg_mut(), receiving_endpoint)?;
            reservation.commit(&mut src)
        }
        AxSocket::Sctp(sctp) => {
            let metadata = take_sctp_send_metadata(core::mem::take(&mut options.cmsg))?;
            // SCTP consumes its cmsg as record metadata.  Pass a fresh empty
            // list to the transport so kernel-only ancillary state can never
            // leak through the generic axnet interface.
            sctp.send_with_metadata(&mut src, options, metadata)
        }
        AxSocket::Dccp(dccp) => {
            let priority = take_dccp_send_priority(core::mem::take(&mut options.cmsg))?;
            dccp.send_with_priority(&mut src, options, priority)
        }
        _ => socket.send(&mut src, options),
    };
    let sent = match sent {
        Err(error) => {
            if should_raise_sigpipe(error, flags) {
                raise_sigpipe(snapshot.pid());
            }
            return Err(map_socket_send_error(&socket.inner, error));
        }
        Ok(sent) => sent,
    };

    Ok(sent as isize)
}

/// `sendto`/`sendmsg` use the same fixed-size AF_NETLINK address layout as
/// bind.  In particular, do not silently discard `sockaddr_nl`: udevd uses a
/// port-ID-only destination to hand an event from its main process to a worker.
fn read_netlink_send_address(
    capability: &UserMemoryCapability,
    addr: UserConstPtr<sockaddr>,
    addrlen: socklen_t,
) -> AxResult<SockaddrNl> {
    // sockaddr APIs accept a larger caller buffer and consume only the
    // address's defined prefix.  Reject truncation, not harmless extension.
    // `__sys_sendto` imports the address through `move_addr_to_kernel` before
    // the protocol runs (`net/socket.c:2241-2247`), so the same
    // `sockaddr_storage` ceiling that bounds bind also bounds this copy.
    if addr.is_null()
        || !tk_linux_net::address_import_admitted(addrlen as i32)
        || (addrlen as usize) < size_of::<SockaddrNl>()
    {
        return Err(AxError::InvalidInput);
    }
    let address = capability
        .read_value(addr.address().as_usize() as *const SockaddrNl)
        .map_err(map_usercopy_error)?;
    if address.nl_family as u32 != AF_NETLINK {
        return Err(LinuxError::EINVAL.into());
    }
    Ok(address)
}

/// Linux's import_ubuf clamps the count before access_ok (lib/iov_iter.c).
/// This check admits a virtual address range, not the pages within it.
fn socket_user_buffer_len(address: usize, requested: usize) -> AxResult<usize> {
    let len = requested.min(MAX_RW_COUNT);
    check_io_user_range(address, len)?;
    Ok(len)
}

pub fn sys_sendto(
    capability: UserMemoryCapability,
    fd: i32,
    buf: *const u8,
    len: usize,
    flags: u32,
    addr: UserConstPtr<sockaddr>,
    addrlen: socklen_t,
) -> AxResult<isize> {
    let len = socket_user_buffer_len(buf as usize, len)?;
    let snapshot = SocketSyscallSnapshot::capture();
    // Payload access is deliberately deferred to the transport's actual
    // read. Stream transports can then report bytes copied before a later page
    // fault instead of turning the whole send into an eager EFAULT.
    let socket = PinnedSocketDescription::from_fd(fd)?;
    let flags = effective_message_flags(flags, socket.nonblocking());
    send_impl(
        &capability,
        &socket,
        &snapshot,
        fd,
        ProgressiveVmBytes::new(capability.clone(), buf, len),
        flags,
        addr,
        addrlen,
        Vec::new(),
        None,
        0,
        1,
        0,
    )
}

struct ImportedAfAlgSend {
    request: AfAlgSendRequest,
    message: PreparedSocketMessage,
}

impl ImportedAfAlgSend {
    fn import(capability: &UserMemoryCapability, msg: &msghdr, flags: u32) -> AxResult<Self> {
        let send_iov = IoVectorBuf::new(
            capability.clone(),
            msg.msg_iov.cast::<IoVec>(),
            msg.msg_iovlen,
        )?;
        send_iov.check_readable()?;
        let iov_count = send_iov.iovcnt();
        let control = snapshot_user_bytes(
            capability,
            msg.msg_control.cast::<u8>(),
            msg.msg_controllen,
            MAX_SENDMSG_CONTROL_LEN,
        )?;
        let payload = snapshot_iov_payload(send_iov)?;
        let request = AfAlgSendRequest::prepare(
            payload,
            &control,
            !msg.msg_name.is_null() || msg.msg_namelen != 0,
        )?;
        let message = PreparedSocketMessage::new(
            flags,
            iov_count,
            if msg.msg_name.is_null() {
                0
            } else {
                msg.msg_namelen as usize
            },
            msg.msg_controllen,
            request.ancillary_items(),
        );
        Ok(Self { request, message })
    }

    fn payload_len(&self) -> usize {
        self.request.payload_len()
    }
}

fn import_send_after_socket_hook<I, O>(
    import: impl FnOnce() -> AxResult<I>,
    authorize: impl FnOnce(&I) -> AxResult<()>,
    send: impl FnOnce(I) -> AxResult<O>,
) -> AxResult<O> {
    let imported = import()?;
    authorize(&imported)?;
    send(imported)
}

fn admit_sendmsg_iov(
    msg: &msghdr,
    import_name: impl FnOnce(UserConstPtr<sockaddr>, socklen_t) -> AxResult,
) -> AxResult {
    if msg.msg_iovlen <= UIO_MAXIOV as usize {
        return Ok(());
    }
    // __copy_msghdr imports the generic name, when present, before the
    // UIO_MAXIOV check (net/socket.c:2577-2600). Only import it here on the
    // oversized path; admitted messages still use the normal single import.
    if msg.msg_namelen < 0 {
        return Err(AxError::InvalidInput);
    }
    if !msg.msg_name.is_null() && msg.msg_namelen != 0 {
        let len = (msg.msg_namelen as usize).min(size_of::<__kernel_sockaddr_storage>());
        import_name(UserConstPtr::from(msg.msg_name as usize), len as socklen_t)?;
    }
    Err(LinuxError::EMSGSIZE.into())
}

fn sendmsg_with_socket(
    capability: &UserMemoryCapability,
    socket: &PinnedSocketDescription,
    snapshot: &SocketSyscallSnapshot,
    fd: i32,
    msg: UserConstPtr<msghdr>,
    flags: u32,
) -> AxResult<isize> {
    let msg = read_user_copy(capability, msg)?;
    admit_sendmsg_iov(&msg, |name, len| {
        snapshot_address(capability, name, len).map(|_| ())
    })?;
    if socket.backend()? == SocketBackendKind::AfAlg {
        let af_alg = socket.af_alg()?;
        debug!("sys_sendmsg <= fd: {fd}, flags: {flags}, af_alg");
        if flags & !MSG_DONTWAIT != 0 {
            return Err(AxError::OperationNotSupported);
        }
        let policy_socket = socket.security_ref()?;
        return import_send_after_socket_hook(
            || ImportedAfAlgSend::import(capability, &msg, flags),
            |imported| {
                dispatch_socket(&SocketSecurityContext::send_message(
                    snapshot.actor(),
                    &policy_socket,
                    &imported.message,
                    imported.payload_len(),
                ))
            },
            |imported| {
                af_alg
                    .send_prepared(imported.request)
                    .map(|sent| sent as isize)
            },
        );
    }

    let send_iov = IoVectorBuf::new(
        capability.clone(),
        msg.msg_iov.cast::<IoVec>(),
        msg.msg_iovlen,
    )?;
    let (cmsg, credentials, packet_control_length) =
        if socket.backend()? == SocketBackendKind::Packet {
            // Copy the bounded generic control buffer once, but defer semantic
            // cmsg parsing/support to the AF_PACKET mechanism phase after policy.
            let control = snapshot_user_bytes(
                capability,
                msg.msg_control.cast::<u8>(),
                msg.msg_controllen,
                MAX_SENDMSG_CONTROL_LEN,
            )?;
            (Vec::new(), None, control.len())
        } else {
            let is_sctp = socket.backend()? == SocketBackendKind::Network
                && matches!(&socket.network()?.inner, AxSocket::Sctp(_));
            let is_dccp = socket.backend()? == SocketBackendKind::Network
                && matches!(&socket.network()?.inner, AxSocket::Dccp(_));
            let is_unix = socket.backend()? == SocketBackendKind::Network
                && matches!(&socket.network()?.inner, AxSocket::Unix(_));
            let (cmsg, credentials) =
                parse_send_control(capability, &msg, is_sctp, is_dccp, is_unix, snapshot)?;
            (cmsg, credentials, 0)
        };

    send_impl(
        capability,
        socket,
        snapshot,
        fd,
        PageProgressIo::new(send_iov)?,
        flags,
        UserConstPtr::from(msg.msg_name as usize),
        msg.msg_namelen as socklen_t,
        cmsg,
        credentials,
        packet_control_length,
        msg.msg_iovlen,
        msg.msg_controllen,
    )
}

pub fn sys_sendmsg(
    capability: UserMemoryCapability,
    fd: i32,
    msg: UserConstPtr<msghdr>,
    flags: u32,
) -> AxResult<isize> {
    // `__sys_sendmsg(..., forbid_cmsg_compat = true)` rejects the compat bit
    // before it resolves the descriptor; `sendto` never performs this check.
    reject_compat_sendmsg_flags(flags)?;
    let snapshot = SocketSyscallSnapshot::capture();
    let socket = PinnedSocketDescription::from_fd(fd)?;
    let flags = effective_message_flags(flags, socket.nonblocking());
    sendmsg_with_socket(&capability, &socket, &snapshot, fd, msg, flags)
}

enum ReceivedSocketAddress {
    /// No provider wrote a source address, so `msg_namelen` stays as the
    /// receive entry point left it: zero.  `move_addr_to_user()` then reports a
    /// zero length and copies nothing (`net/socket.c:288-303`), which is what a
    /// connected stream reports — "According to UNIX98, msg_name/msg_namelen
    /// are ignored on connected socket." (`net/ipv4/tcp.c:2910-2912`).
    Unspecified,
    Network(SocketAddrEx),
    Netlink {
        pid: u32,
        groups: u32,
    },
    Packet(tk_linux_packet::SockAddrLl),
}

impl ReceivedSocketAddress {
    fn write_to_user(
        self,
        capability: &UserMemoryCapability,
        addr: UserPtr<sockaddr>,
        addrlen: &mut socklen_t,
    ) -> AxResult<()> {
        match self {
            Self::Unspecified => super::addr::fill_addr(capability, addr, addrlen, &[]),
            Self::Network(addr_value) => addr_value.write_to_user(capability, addr, addrlen),
            Self::Netlink { pid, groups } => {
                let addr_value = SockaddrNl {
                    nl_family: AF_NETLINK as _,
                    nl_pad: 0,
                    nl_pid: pid,
                    nl_groups: groups,
                };
                let bytes = addr_value.into_bytes();
                let copy_len = (*addrlen as usize).min(bytes.len());
                if copy_len != 0 {
                    capability
                        .write_bytes(addr.address().as_usize(), &bytes[..copy_len])
                        .map_err(map_usercopy_error)?;
                }
                *addrlen = bytes.len() as _;
                Ok(())
            }
            Self::Packet(address) => write_received_address(capability, address, addr, addrlen),
        }
    }
}

struct ReceiveOutcome {
    returned_len: isize,
    message_truncated: bool,
    message_eor: bool,
    control_truncated: bool,
    address: Option<ReceivedSocketAddress>,
}

fn udp_error_control(error: &axnet::udp::UdpError) -> (u32, u32, [u8; 44], usize) {
    // Linux sock_extended_err followed by the sockaddr of the ICMP sender.
    // Encode initialized bytes explicitly; Rust struct padding is not UAPI.
    let mut bytes = [0; 44];
    bytes[..4].copy_from_slice(&(super::opt::socket_fault_error(error.fault) as u32).to_ne_bytes());
    bytes[5] = error.icmp_type;
    bytes[6] = error.icmp_code;
    bytes[8..12].copy_from_slice(&error.info.to_ne_bytes());
    let (level, kind, length) = match error.offender {
        IpAddr::V4(address) => {
            bytes[4] = 2; // SO_EE_ORIGIN_ICMP
            bytes[16..18].copy_from_slice(&(linux_raw_sys::net::AF_INET as u16).to_ne_bytes());
            bytes[20..24].copy_from_slice(&address.octets());
            (
                linux_raw_sys::net::IPPROTO_IP as u32,
                linux_raw_sys::net::IP_RECVERR,
                32,
            )
        }
        IpAddr::V6(address) => {
            bytes[4] = 3; // SO_EE_ORIGIN_ICMP6
            bytes[16..18].copy_from_slice(&(linux_raw_sys::net::AF_INET6 as u16).to_ne_bytes());
            bytes[24..40].copy_from_slice(&address.octets());
            (
                linux_raw_sys::net::SOL_IPV6,
                linux_raw_sys::net::IPV6_RECVERR,
                44,
            )
        }
    };
    (level, kind, bytes, length)
}

/// Retained io_uring socket-receive result.  It deliberately carries record
/// termination/truncation separately from CQE buffer selection so the ring
/// executor never has to reinterpret a generic file read as a socket event.
pub(crate) struct IoUringSocketReceive {
    pub(crate) bytes: i32,
    pub(crate) eof: bool,
    pub(crate) message_flags: u32,
}

impl IoUringSocketReceive {
    /// io_uring exposes post-receive queue state through the standard
    /// `IORING_CQE_F_SOCK_NONEMPTY` bit. `MSG_TRUNC`, `MSG_EOR`, and
    /// `MSG_CTRUNC` have no invented CQE bit: truncation has shaped `bytes`,
    /// while record/control state remains retained for completion policy.
    pub(crate) const fn cqe_flags(self, socket_nonempty: bool) -> u32 {
        const IORING_CQE_F_SOCK_NONEMPTY: u32 = 1 << 2;
        if socket_nonempty && !self.eof {
            IORING_CQE_F_SOCK_NONEMPTY
        } else {
            0
        }
    }

    pub(crate) const fn record_boundary(self) -> bool {
        self.message_flags & MSG_EOR != 0
    }
    pub(crate) const fn truncated(self) -> bool {
        self.message_flags & (MSG_TRUNC | MSG_CTRUNC) != 0
    }
}

/// Performs one nonblocking receive against the already retained socket OFD.
/// No numeric fd lookup, current task file status, or generic pread path is
/// involved.  io_uring has no recvmsg control/name storage, therefore only
/// payload flags admitted by its SQE parser reach this primitive.
pub(crate) fn io_uring_recv_pinned(
    capability: &UserMemoryCapability,
    socket: &PinnedSocketDescription,
    buffer: *mut u8,
    length: usize,
    flags: u32,
) -> AxResult<IoUringSocketReceive> {
    let strict_copyout = recv_copyout_requires_error(socket)?;
    let mut flags = validate_recvmsg_flags(
        effective_message_flags(flags | MSG_DONTWAIT, socket.nonblocking()),
        socket.backend()? == SocketBackendKind::Packet,
    )?;
    flags.insert_dont_wait();
    let outcome = recv_impl(
        capability,
        socket,
        -1,
        ProgressiveVmBytesMut::new(capability.clone(), buffer, length, strict_copyout),
        flags,
        false,
        None,
        false,
    )?;
    let bytes = i32::try_from(outcome.returned_len).map_err(|_| AxError::OutOfRange)?;
    let mut message_flags = 0;
    if outcome.message_truncated {
        message_flags |= MSG_TRUNC;
    }
    if outcome.message_eor {
        message_flags |= MSG_EOR;
    }
    if outcome.control_truncated {
        message_flags |= MSG_CTRUNC;
    }
    Ok(IoUringSocketReceive {
        bytes,
        eof: bytes == 0,
        message_flags,
    })
}

fn recv_impl(
    _capability: &UserMemoryCapability,
    socket: &PinnedSocketDescription,
    fd: i32,
    mut dst: impl WriteBuf,
    recv_flags: ValidatedRecvFlags,
    want_address: bool,
    cmsg_builder: Option<CMsgBuilder>,
    cloexec_rights: bool,
) -> AxResult<ReceiveOutcome> {
    debug!("sys_recv <= fd: {fd}, flags: {recv_flags:?}");

    // Linux tests the `MSG_OOB` bit inside the protocol, after the descriptor is
    // resolved, and the two bits it can share a call with are ordered by that
    // protocol's own entry point.  `tcp_recvmsg()` diverts to the error queue
    // before it locks the socket — `if (unlikely(flags & MSG_ERRQUEUE)) return
    // inet_recv_error(sk, msg, len);` (`net/ipv4/tcp.c:2930-2936`) — so TCP
    // answers the error queue first; `udp_recvmsg()` is the same
    // (`net/ipv4/udp.c:2041-2042`) but never reads `MSG_OOB` at all.  Every other
    // protocol that refuses `MSG_OOB` has no error queue to divert to and tests
    // the bit first (`net/ipv4/raw.c:758-761`, `net/unix/af_unix.c:2574`,
    // `:2930`, `net/netlink/af_netlink.c:1917`), so its refusal must not be
    // pre-empted by the diversion below.
    let error_queue_precedes_oob = matches!(socket.backend()?, SocketBackendKind::Network)
        && matches!(&socket.network()?.inner, AxSocket::Tcp(_));
    if !error_queue_precedes_oob {
        check_receive_oob(socket, recv_flags.raw)?;
    }

    if recv_flags.raw & MSG_ERRQUEUE != 0 {
        if socket.backend()? != SocketBackendKind::Network {
            return Err(AxError::WouldBlock);
        }
        let socket = socket.network()?;
        let AxSocket::Udp(udp) = &socket.inner else {
            return Err(AxError::WouldBlock);
        };
        // Error queues never block and always consume a record, including
        // MSG_PEEK. Linux returns the copied prefix even with input MSG_TRUNC.
        let mut payload = [0; axnet::udp::MAX_UDP_ERROR_PAYLOAD];
        let capacity = payload.len().min(dst.remaining_mut());
        let (copied, original, error) = udp.recv_error(&mut payload[..capacity])?;
        dst.write_all(&payload[..copied])?;
        let (level, kind, control, length) = udp_error_control(&error);
        let control_truncated = cmsg_builder
            .map(|mut builder| !builder.push_fixed(level, kind, &control[..length]))
            .unwrap_or(true);
        return Ok(ReceiveOutcome {
            returned_len: copied as isize,
            message_truncated: original > copied,
            message_eor: false,
            control_truncated,
            address: want_address.then_some(ReceivedSocketAddress::Network(SocketAddrEx::Ip(
                error.destination,
            ))),
        });
    }

    if error_queue_precedes_oob {
        check_receive_oob(socket, recv_flags.raw)?;
    }

    if socket.backend()? == SocketBackendKind::Netlink {
        let nonblocking = socket.nonblocking();
        let netlink = socket.netlink()?;
        let recv = netlink.recv_with_nonblocking(&mut dst, recv_flags.generic, nonblocking)?;
        debug!("sys_recv => fd: {fd}, netlink recv: {recv:?}");
        let mut control_truncated = false;
        if netlink.passcred()
            && let Some(credentials) = recv.credentials
        {
            control_truncated = match cmsg_builder {
                Some(mut builder) => {
                    !builder.push_credentials(credentials.pid, credentials.uid, credentials.gid)
                }
                None => true,
            };
        }
        return Ok(ReceiveOutcome {
            returned_len: recv.len as isize,
            message_truncated: recv.truncated,
            message_eor: false,
            control_truncated,
            address: want_address.then_some(ReceivedSocketAddress::Netlink {
                pid: recv.source_port_id,
                groups: recv.source_groups,
            }),
        });
    }

    if socket.backend()? == SocketBackendKind::Packet {
        let packet_flags = recv_flags.packet_flags()?;
        let result = socket.packet()?.recv_with_nonblocking(
            &mut dst,
            packet_flags,
            recv_flags.generic.contains(RecvFlags::DONT_WAIT),
        )?;
        return Ok(ReceiveOutcome {
            returned_len: result.returned_len() as isize,
            message_truncated: result.message_truncated(),
            message_eor: false,
            control_truncated: false,
            address: want_address.then_some(ReceivedSocketAddress::Packet(result.address())),
        });
    }

    if socket.backend()? == SocketBackendKind::Xdp {
        return Err(LinuxError::EOPNOTSUPP.into());
    }
    if socket.backend()? == SocketBackendKind::Bluetooth {
        let (packet, info) = socket.bluetooth()?.receive_packet()?;
        let copied = packet.len().min(dst.remaining_mut());
        dst.write_all(&packet[..copied])?;
        let mut control_truncated = info.cmsg_mask != 0 && cmsg_builder.is_none();
        if let Some(mut builder) = cmsg_builder {
            if info.cmsg_mask & HCI_CMSG_DIR as u8 != 0
                && !builder.push_fixed(SOL_HCI, HCI_CMSG_DIR, &1i32.to_ne_bytes())
            {
                control_truncated = true;
            }
            if info.cmsg_mask & HCI_CMSG_TSTAMP as u8 != 0 {
                let timeval = hci_timestamp_timeval(info.timestamp_nanos);
                if !builder.push_fixed(SOL_HCI, HCI_CMSG_TSTAMP, &timeval) {
                    control_truncated = true;
                }
            }
            // HCI packets and management events are kernel-originated. Linux
            // reports the kernel credentials when SO_PASSCRED is enabled.
            if info.pass_credentials && !builder.push_credentials(0, 0, 0) {
                control_truncated = true;
            }
        } else if info.pass_credentials {
            control_truncated = true;
        }
        return Ok(ReceiveOutcome {
            returned_len: copied as isize,
            message_truncated: copied < packet.len(),
            message_eor: false,
            control_truncated,
            address: want_address.then_some(ReceivedSocketAddress::Unspecified),
        });
    }
    if socket.backend()? != SocketBackendKind::Network {
        return Err(AxError::NotASocket);
    }
    let nonblocking = socket.nonblocking();
    let pinned = socket;
    let socket = pinned.network()?;
    let sctp = matches!(&socket.inner, axnet::Socket::Sctp(_));
    // DCCP retains application datagram boundaries even though Linux assigns
    // it its own SOCK_DCCP type rather than SOCK_SEQPACKET.  Expose the
    // record/truncation/EOR rules through recvmsg just as SCTP does.
    let dccp = matches!(&socket.inner, axnet::Socket::Dccp(_));
    let seqpacket =
        matches!(&socket.inner, axnet::Socket::Unix(unix) if unix.is_seqpacket()) || sctp || dccp;
    let record_len = if seqpacket {
        socket.inner.recv_pending_len()?
    } else {
        0
    };
    let record_capacity = dst.remaining_mut();
    let mut cmsg = Vec::new();

    // Linux publishes a peer address only when the transport writes one.
    // `__sys_recvfrom()` starts from a zeroed `struct msghdr` — the only field
    // it sets is `.msg_name`, so `msg_namelen` is 0 before the protocol runs
    // (`net/socket.c:2277-2286`) — and `____sys_recvmsg()` spells that out with
    // `msg_sys->msg_namelen = 0;` (`net/socket.c:2891-2896`).  The protocols
    // that store the sender all key on that pointer rather than on the length:
    // udp_recvmsg(), raw_recvmsg(), sctp_recvmsg(), netlink_recvmsg(),
    // packet_recvmsg() and unix_dgram_recvmsg() (`net/ipv4/udp.c:2094-2101`,
    // `net/ipv4/raw.c:784-790`, `net/sctp/socket.c:2153-2155`,
    // `net/netlink/af_netlink.c:1958-1966`,
    // `net/packet/af_packet.c:3521-3544`, `net/unix/af_unix.c:2552-2560`).
    // `tcp_recvmsg_locked()` documents the opposite — "According to UNIX98,
    // msg_name/msg_namelen are ignored on connected socket."
    // (`net/ipv4/tcp.c:2910-2912`) — and `unix_stream_read_generic()` never
    // stores one either.  So the slot itself carries the answer and no
    // placeholder is ever published in its place.
    let mut remote_addr = None;
    let options = RecvOptions {
        from: if want_address {
            Some(&mut remote_addr)
        } else {
            None
        },
        flags: recv_flags.generic,
        cmsg: Some(&mut cmsg),
        nonblocking_override: Some(nonblocking),
        peek_offset: 0,
    };
    let mut sctp_metadata = None;
    let mut recv = match &socket.inner {
        AxSocket::Sctp(sctp_socket) => {
            sctp_socket.recv_with_metadata(&mut dst, options, &mut sctp_metadata)?
        }
        _ => socket.recv(&mut dst, options)?,
    };

    // `net/ipv4/tcp.c:tcp_recvmsg_locked()` derives the completion target from
    // `sock_rcvlowat(sk, flags & MSG_WAITALL, len)` and keeps copying until
    // that target, a FIN, a signal, the receive-timeout expiry, or a transport
    // error.  Only the first attempt publishes the peer address and ancillary
    // data, because Linux fills the kernel msghdr once and later iterations
    // append payload only.  A short count is returned as-is for every exit that
    // is not a completed target; only an error raised before any octet was
    // copied reaches userspace as an error.
    //
    // The target is a single octet for an ordinary receive, so a plain blocking
    // `recv` on a stream socket returns as soon as anything is available; only
    // `MSG_WAITALL` raises it to the whole request.  `SO_RCVLOWAT` raises it
    // too, but this kernel implements that option for netlink only, so the
    // network transports keep Linux's default of one.
    //
    // A peeking request that waits for the full target resumes after the octets
    // it already copied: Linux keeps the cursor in `peek_seq`
    // (`net/ipv4/tcp.c:2701-2702`) and advances it with every copied octet
    // (`:2874-2877`) even though the receive queue is untouched.  `recv` is
    // exactly that cursor, so the continuation passes it as `peek_offset`.
    let recv_target = receive_wait_target(
        is_byte_stream(&socket.inner),
        recv_flags.generic.contains(RecvFlags::PEEK),
        matches!(&socket.inner, AxSocket::Tcp(_)),
        recv_flags.raw & MSG_WAITALL != 0,
        1,
        record_capacity,
    );
    if waitall_continues(ReceiveStep::Copied(recv), recv, recv_target) {
        loop {
            let more = RecvOptions {
                from: None,
                flags: recv_flags.generic,
                cmsg: None,
                nonblocking_override: Some(nonblocking),
                peek_offset: recv,
            };
            match socket.recv(&mut dst, more) {
                Ok(bytes) => {
                    recv += bytes;
                    if !waitall_continues(ReceiveStep::Copied(bytes), recv, recv_target) {
                        break;
                    }
                }
                Err(error) => {
                    // Linux keeps the octets already copied (`err = copied ?: err`)
                    // and leaves a transport fault queued in `sk_err` for the
                    // next call; a local failure is not a socket error.
                    remember_receive_fault(pinned, error);
                    break;
                }
            }
        }
    }

    let sctp_requested_control = matches!(&socket.inner, AxSocket::Sctp(sctp_socket)
        if sctp_metadata.is_some()
            && (sctp_socket.events()[0] != 0 || sctp_socket.recv_rcvinfo()
                || (sctp_socket.recv_nxtinfo() && sctp_metadata.and_then(|metadata| metadata.next).is_some())));
    let mut control_truncated =
        cmsg_builder.is_none() && (!cmsg.is_empty() || sctp_requested_control);
    if let Some(mut builder) = cmsg_builder {
        if let (AxSocket::Sctp(sctp_socket), Some(metadata)) = (&socket.inner, sctp_metadata) {
            let legacy_data_io = sctp_socket.events()[0] != 0;
            if legacy_data_io || sctp_socket.recv_rcvinfo() {
                if !builder.push_fixed(SOL_SCTP, SCTP_RCVINFO, &sctp_rcvinfo_bytes(metadata)) {
                    control_truncated = true;
                }
            }
            if sctp_socket.recv_nxtinfo() {
                if let Some(next) = metadata.next {
                    if !builder.push_fixed(SOL_SCTP, SCTP_NXTINFO, &sctp_nxtinfo_bytes(next)) {
                        control_truncated = true;
                    }
                }
            }
        }
        for cmsg in cmsg {
            let cmsg = match cmsg.downcast::<CMsg>() {
                Ok(cmsg) => cmsg,
                Err(cmsg) => match cmsg.downcast::<axnet::options::SocketCredentials>() {
                    Ok(credentials) => {
                        if !builder.push_credentials(
                            credentials.pid,
                            credentials.uid,
                            credentials.gid,
                        ) {
                            control_truncated = true;
                        }
                        continue;
                    }
                    Err(_) => {
                        debug!("received unexpected cmsg");
                        control_truncated = true;
                        continue;
                    }
                },
            };

            match &*cmsg {
                CMsg::Rights(rights) => {
                    let truncated = rights.with_custodies(|fds| {
                        let result = builder.push_rights(fds, cloexec_rights);
                        rights_push_was_truncated(fds.len(), result)
                    });
                    control_truncated |= truncated;
                }
                CMsg::Credentials { pid, uid, gid } => {
                    if !builder.push_credentials(*pid, *uid, *gid) {
                        control_truncated = true;
                    }
                }
                CMsg::SctpSend { .. } => {
                    control_truncated = true;
                }
                CMsg::DccpPriority(_) => {
                    control_truncated = true;
                }
            }
        }
    }

    debug!("sys_recv => fd: {fd}, recv: {recv}");
    // A `want_address` receive whose transport never wrote `options.from` still
    // reports an address slot, but one of length zero: the callers above pass
    // `Some(&mut None)` and every transport that has a source address to report
    // assigns it unconditionally, so an untouched slot means "no name"
    // (`net/socket.c:2277-2302`).
    let address = want_address.then(|| {
        remote_addr.map_or(
            ReceivedSocketAddress::Unspecified,
            ReceivedSocketAddress::Network,
        )
    });
    Ok(ReceiveOutcome {
        returned_len: recv as isize,
        message_truncated: seqpacket && record_len > record_capacity,
        message_eor: seqpacket && recv != 0,
        control_truncated,
        address,
    })
}

fn dispatch_receive_message(
    socket: &PinnedSocketDescription,
    snapshot: &SocketSyscallSnapshot,
    message: &PreparedSocketMessage,
    size: usize,
    flags: u32,
) -> AxResult<()> {
    let socket_ref = socket.security_ref()?;
    dispatch_socket(&SocketSecurityContext::receive_message(
        snapshot.actor(),
        &socket_ref,
        message,
        size,
        flags as i32,
    ))
}

fn receive_after_socket_hook<I, O>(
    imported: I,
    authorize: impl FnOnce(&I) -> AxResult<()>,
    receive: impl FnOnce(I) -> AxResult<O>,
) -> AxResult<O> {
    authorize(&imported)?;
    receive(imported)
}

fn receive_socket_output_after_policy<T, O>(
    authorize: impl FnOnce() -> AxResult<()>,
    receive: impl FnOnce() -> AxResult<T>,
    export_output: impl FnOnce(T) -> AxResult<O>,
) -> AxResult<O> {
    authorize()?;
    export_output(receive()?)
}

fn recvfrom_security_message(flags: u32) -> PreparedSocketMessage {
    // Linux builds recvfrom's kernel msghdr with only msg_name initialized.
    // The output capacity is not imported until move_addr_to_user after recv.
    PreparedSocketMessage::new(flags, 1, 0, 0, 0)
}

fn recvmsg_security_message(
    flags: u32,
    iov_count: usize,
    control_length: usize,
) -> PreparedSocketMessage {
    // Linux imports the user msghdr but resets msg_namelen before the receive
    // hook. The original capacity remains syscall copyout state, not policy.
    PreparedSocketMessage::new(flags, iov_count, 0, control_length, 0)
}

pub fn sys_recvfrom(
    capability: UserMemoryCapability,
    fd: i32,
    buf: *mut u8,
    len: usize,
    flags: u32,
    addr: UserPtr<sockaddr>,
    addrlen: UserPtr<socklen_t>,
) -> AxResult<isize> {
    let len = socket_user_buffer_len(buf as usize, len)?;
    let snapshot = SocketSyscallSnapshot::capture();
    let socket = PinnedSocketDescription::from_fd(fd)?;
    // Do not pre-fault destinations. Stream transports return a prefix when a
    // later page faults; datagram transports use the strict adapter below so
    // the consumed datagram still reports EFAULT.
    let strict_copyout = recv_copyout_requires_error(&socket)?;
    let flags = effective_message_flags(flags, socket.nonblocking());
    let recv_flags = validate_recvmsg_flags(flags, socket.backend()? == SocketBackendKind::Packet)?;
    let message = recvfrom_security_message(flags);
    receive_socket_output_after_policy(
        || dispatch_receive_message(&socket, &snapshot, &message, len, flags),
        || {
            recv_impl(
                &capability,
                &socket,
                fd,
                ProgressiveVmBytesMut::new(capability.clone(), buf, len, strict_copyout),
                recv_flags,
                !addr.is_null(),
                None,
                flags & MSG_CMSG_CLOEXEC != 0,
            )
        },
        |outcome| {
            if let Some(remote_addr) = outcome.address {
                let mut user_addrlen = read_user_copy(
                    &capability,
                    UserConstPtr::<socklen_t>::from(addrlen.address().as_usize()),
                )?;
                let result = remote_addr.write_to_user(&capability, addr, &mut user_addrlen);
                // `move_addr_to_user()` is the same tail for the receive
                // source address, and it publishes the provider's length before
                // the payload copy (`net/socket.c:288-303`).
                if (user_addrlen as i32) >= 0 {
                    write_user_copy(&capability, addrlen, user_addrlen)?;
                }
                result?;
            }
            Ok(outcome.returned_len)
        },
    )
}

struct ImportedRecvMessage {
    user: UserPtr<msghdr>,
    header: msghdr,
    iov: IoVectorBuf,
}

impl ImportedRecvMessage {
    fn import(
        capability: &UserMemoryCapability,
        user: UserPtr<msghdr>,
        _defer_payload_fault: bool,
    ) -> AxResult<Self> {
        let msg_hdr = read_user_copy(
            capability,
            UserConstPtr::<msghdr>::from(user.address().as_usize()),
        )?;
        if (msg_hdr.msg_namelen as i32) < 0 || (msg_hdr.msg_controllen as isize) < 0 {
            return Err(AxError::InvalidInput);
        }
        validate_recvmsg_iovlen(msg_hdr.msg_iovlen)?;

        let recv_iov = IoVectorBuf::new(
            capability.clone(),
            msg_hdr.msg_iov.cast::<IoVec>(),
            msg_hdr.msg_iovlen,
        )?;
        Ok(Self {
            user,
            header: msg_hdr,
            iov: recv_iov,
        })
    }

    fn security_message(&self, flags: u32) -> PreparedSocketMessage {
        recvmsg_security_message(
            flags,
            self.iov.iovcnt(),
            if self.header.msg_control.is_null() {
                0
            } else {
                self.header.msg_controllen
            },
        )
    }

    fn payload_capacity(&self) -> usize {
        self.iov.len()
    }
}

fn recvmsg_imported(
    capability: &UserMemoryCapability,
    snapshot: &SocketSyscallSnapshot,
    socket: &PinnedSocketDescription,
    fd: i32,
    imported: ImportedRecvMessage,
    flags: u32,
    recv_flags: ValidatedRecvFlags,
    strict_copyout: bool,
) -> AxResult<isize> {
    let ImportedRecvMessage {
        user: msg,
        header: mut msg_hdr,
        iov: recv_iov,
    } = imported;

    let mut name_len = msg_hdr.msg_namelen as socklen_t;
    msg_hdr.msg_flags = flags & MSG_ERRQUEUE;
    let control = if msg_hdr.msg_control.is_null() {
        msg_hdr.msg_controllen = 0;
        None
    } else {
        Some(CMsgBuilder::new(
            capability.clone(),
            UserPtr::from(msg_hdr.msg_control.cast::<cmsghdr>()),
            &mut msg_hdr.msg_controllen,
            snapshot.pid_namespace().clone(),
            snapshot.actor().user_ns().clone(),
        ))
    };
    let recv_iov = PageProgressIo::new(recv_iov)?;
    let recv = if strict_copyout {
        recv_impl(
            capability,
            socket,
            fd,
            StrictDatagramWrite::new(recv_iov),
            recv_flags,
            !msg_hdr.msg_name.is_null(),
            control,
            flags & MSG_CMSG_CLOEXEC != 0,
        )?
    } else {
        recv_impl(
            capability,
            socket,
            fd,
            recv_iov,
            recv_flags,
            !msg_hdr.msg_name.is_null(),
            control,
            flags & MSG_CMSG_CLOEXEC != 0,
        )?
    };
    // Ancillary fd numbers are a Linux publication point. `recv_impl` handles
    // those first, so an invalid msg_name preserves already exposed fds.
    if let Some(remote_addr) = recv.address {
        remote_addr.write_to_user(
            capability,
            UserPtr::from(msg_hdr.msg_name as usize),
            &mut name_len,
        )?;
    }
    if recv.control_truncated {
        msg_hdr.msg_flags |= MSG_CTRUNC;
    }
    if recv.message_truncated {
        msg_hdr.msg_flags |= MSG_TRUNC;
    }
    if recv.message_eor {
        msg_hdr.msg_flags |= MSG_EOR;
    }
    let msg_addr = msg.address().as_usize();
    // Match Linux's ordered field copyout instead of rewriting the input half
    // of msghdr after the message has already been consumed.
    if !msg_hdr.msg_name.is_null() {
        write_user_field(
            capability,
            msg_addr,
            core::mem::offset_of!(msghdr, msg_namelen),
            name_len as socklen_t,
        )?;
    }
    write_user_field(
        capability,
        msg_addr,
        core::mem::offset_of!(msghdr, msg_flags),
        msg_hdr.msg_flags,
    )?;
    write_user_field(
        capability,
        msg_addr,
        core::mem::offset_of!(msghdr, msg_controllen),
        msg_hdr.msg_controllen,
    )?;
    Ok(recv.returned_len)
}

pub fn sys_recvmsg(
    capability: UserMemoryCapability,
    fd: i32,
    msg: UserPtr<msghdr>,
    flags: u32,
) -> AxResult<isize> {
    reject_compat_sendmsg_flags(flags)?;
    let snapshot = SocketSyscallSnapshot::capture();
    let socket = PinnedSocketDescription::from_fd(fd)?;
    let flags = effective_message_flags(flags, socket.nonblocking());
    let recv_flags = validate_recvmsg_flags(flags, socket.backend()? == SocketBackendKind::Packet)?;
    let strict_copyout = recv_copyout_requires_error(&socket)?;
    let imported = ImportedRecvMessage::import(
        &capability,
        msg,
        socket.backend()? == SocketBackendKind::Packet,
    )?;
    receive_after_socket_hook(
        imported,
        |imported| {
            let message = imported.security_message(flags);
            dispatch_receive_message(
                &socket,
                &snapshot,
                &message,
                imported.payload_capacity(),
                flags,
            )
        },
        |imported| {
            recvmsg_imported(
                &capability,
                &snapshot,
                &socket,
                fd,
                imported,
                flags,
                recv_flags,
                strict_copyout,
            )
        },
    )
}

pub fn sys_sendmmsg(
    capability: UserMemoryCapability,
    fd: i32,
    msgvec: UserPtr<mmsghdr>,
    vlen: u32,
    flags: u32,
) -> AxResult<isize> {
    // Linux validates and pins the socket even when there are no elements; a
    // zero vlen only suppresses access to msgvec itself.  `__sys_sendmmsg`
    // rejects the compat bit before that lookup.
    reject_compat_sendmsg_flags(flags)?;
    let snapshot = SocketSyscallSnapshot::capture();
    let socket = PinnedSocketDescription::from_fd(fd)?;
    let flags = effective_message_flags(flags, socket.nonblocking());
    let Some(vlen) = admitted_sendmmsg_vlen(vlen) else {
        return Ok(0);
    };
    let mut sent = 0usize;
    let base = msgvec.address().as_usize();
    for idx in 0..vlen {
        let ptr = match mmsg_address(base, idx) {
            Ok(ptr) => ptr,
            Err(_err) if sent != 0 => return Ok(sent as isize),
            Err(err) => return Err(err),
        };
        let msg = UserConstPtr::<mmsghdr>::from(ptr).cast::<msghdr>();
        match sendmsg_with_socket(&capability, &socket, &snapshot, fd, msg, flags) {
            Ok(len) => {
                if let Err(err) = write_user_field(
                    &capability,
                    ptr,
                    core::mem::offset_of!(mmsghdr, msg_len),
                    len as u32,
                ) {
                    if sent != 0 {
                        return Ok(sent as isize);
                    }
                    return Err(err);
                }
                sent += 1;
            }
            Err(_err) if sent != 0 => return Ok(sent as isize),
            Err(err) => return Err(err),
        }
    }
    Ok(sent as isize)
}

/// Imports `recvmmsg`'s optional relative timeout, matching
/// `net/socket.c:__sys_recvmmsg` (`get_timespec64`) followed by
/// `fs/select.c:poll_select_set_timeout` (`timespec64_valid`).  Both run before
/// the descriptor is resolved, so a fault here outranks `EBADF`.
fn recvmmsg_timeout(
    capability: &UserMemoryCapability,
    timeout: UserConstPtr<timespec>,
) -> AxResult<Option<Timespec64>> {
    if timeout.is_null() {
        return Ok(None);
    }
    let timeout = read_user_copy(capability, timeout)?;
    let timeout = Timespec64::new(timeout.tv_sec, timeout.tv_nsec);
    if !timeout.is_valid() {
        return Err(AxError::InvalidInput);
    }
    Ok(Some(timeout))
}

/// Finalizes a receive batch after its loop has stopped, including on a
/// partial-result condition. Linux copies the reduced relative timeout after
/// `do_recvmmsg()` returns a positive datagram count, even when a later
/// message header/result copy prevented another iteration.
fn finish_recvmmsg_batch(
    received: usize,
    remaining: Option<Timespec64>,
    write_timeout: impl FnOnce(Timespec64) -> AxResult<()>,
) -> AxResult<isize> {
    if received != 0 {
        if let Some(remaining) = remaining {
            write_timeout(remaining)?;
        }
    }
    Ok(received as isize)
}

fn monotonic_timespec64() -> Timespec64 {
    let nanos = monotonic_time().as_nanos() as u64;
    Timespec64::new(
        (nanos / NANOS_PER_SEC) as i64,
        (nanos % NANOS_PER_SEC) as i64,
    )
}

pub fn sys_recvmmsg(
    capability: UserMemoryCapability,
    fd: i32,
    msgvec: UserPtr<mmsghdr>,
    vlen: u32,
    flags: u32,
    timeout: UserConstPtr<timespec>,
) -> AxResult<isize> {
    let snapshot = SocketSyscallSnapshot::capture();
    // `SYSCALL_DEFINE5(recvmmsg)` rejects the compat bit before the timeout is
    // even imported; `__sys_recvmmsg` imports and validates the timeout before
    // it resolves the descriptor.
    reject_compat_sendmsg_flags(flags)?;
    let requested_timeout = recvmmsg_timeout(&capability, timeout)?;
    let socket = PinnedSocketDescription::from_fd(fd)?;
    let Some(vlen) = admitted_recvmmsg_vlen(vlen) else {
        // A zero-length batch has no receive attempt and therefore no receive
        // security hook. Preserve the existing one-shot socket-error behavior.
        if recvmmsg_consumes_pending_error(flags) {
            take_pending_socket_error(&socket)?;
        }
        return Ok(0);
    };
    // `do_recvmmsg()` turns the relative timeout into an absolute monotonic
    // deadline once, then compares it after every datagram.  It never bounds
    // the individual blocking receive, so no per-call receive timeout is
    // needed and the shared SO_RCVTIMEO mirror stays untouched.
    let deadline = requested_timeout.map(|requested| {
        absolute_deadline(monotonic_timespec64(), requested).unwrap_or(Timespec64::ZERO)
    });
    let mut remaining = None;
    let wait_for_one = flags & MSG_WAITFORONE != 0;
    let mut active_flags = effective_message_flags(flags & !MSG_WAITFORONE, socket.nonblocking());
    let mut recv_flags =
        validate_recvmsg_flags(active_flags, socket.backend()? == SocketBackendKind::Packet)?;
    let strict_copyout = recv_copyout_requires_error(&socket)?;
    let mut received = 0usize;
    let defer_payload_fault = socket.backend()? == SocketBackendKind::Packet;
    let base = msgvec.address().as_usize();
    let first_ptr = mmsg_address(base, 0)?;
    let first_msg = UserPtr::<mmsghdr>::from(first_ptr).cast::<msghdr>();
    let first_imported = ImportedRecvMessage::import(&capability, first_msg, defer_payload_fault)?;
    let message = first_imported.security_message(active_flags);
    dispatch_receive_message(
        &socket,
        &snapshot,
        &message,
        first_imported.payload_capacity(),
        active_flags,
    )?;
    // The security hook observes the first concrete receive attempt before a
    // transport reports and clears its deferred error. A denial therefore
    // leaves that error available to a later admitted call.
    if recvmmsg_consumes_pending_error(flags) {
        take_pending_socket_error(&socket)?;
    }
    let mut first_imported = Some(first_imported);
    for idx in 0..vlen {
        let ptr = match mmsg_address(base, idx) {
            Ok(ptr) => ptr,
            Err(_err) if received != 0 => {
                // Defer the partial result to the common epilogue so the
                // reduced timeout is still copied back after prior receives.
                break;
            }
            Err(err) => return Err(err),
        };
        let imported = if idx == 0 {
            first_imported
                .take()
                .expect("first recvmmsg element was imported before dispatch")
        } else {
            let msg = UserPtr::<mmsghdr>::from(ptr).cast::<msghdr>();
            match ImportedRecvMessage::import(&capability, msg, defer_payload_fault) {
                Ok(imported) => imported,
                Err(_err) if received != 0 => {
                    // Linux returns the completed prefix, then writes the
                    // remaining timeout from its common syscall epilogue.
                    break;
                }
                Err(err) => return Err(err),
            }
        };
        let receive = if idx == 0 {
            recvmsg_imported(
                &capability,
                &snapshot,
                &socket,
                fd,
                imported,
                active_flags,
                recv_flags,
                strict_copyout,
            )
        } else {
            receive_after_socket_hook(
                imported,
                |imported| {
                    let message = imported.security_message(active_flags);
                    dispatch_receive_message(
                        &socket,
                        &snapshot,
                        &message,
                        imported.payload_capacity(),
                        active_flags,
                    )
                },
                |imported| {
                    recvmsg_imported(
                        &capability,
                        &snapshot,
                        &socket,
                        fd,
                        imported,
                        active_flags,
                        recv_flags,
                        strict_copyout,
                    )
                },
            )
        };
        match receive {
            Ok(len) => {
                if let Err(err) = write_user_field(
                    &capability,
                    ptr,
                    core::mem::offset_of!(mmsghdr, msg_len),
                    len as u32,
                ) {
                    if received != 0 {
                        // `do_recvmmsg()` returns its completed prefix here;
                        // its caller still writes the remaining timeout.
                        break;
                    }
                    return Err(err);
                }
                received += 1;
                // `do_recvmmsg()` releases MSG_WAITFORONE before it recomputes
                // the deadline, and it stops the batch on an expired deadline
                // after storing the remaining interval.
                if wait_for_one && received == 1 {
                    active_flags |= MSG_DONTWAIT;
                    recv_flags.insert_dont_wait();
                }
                if let Some(limit) = deadline {
                    match batch_deadline(limit, monotonic_timespec64()) {
                        BatchDeadline::Continue(left) => remaining = Some(left),
                        BatchDeadline::Stop(left) => {
                            remaining = Some(left);
                            break;
                        }
                    }
                }
            }
            Err(err) if received != 0 => {
                remember_receive_fault(&socket, err);
                break;
            }
            Err(err) => return Err(err),
        }
    }
    // `__sys_recvmmsg()` writes the possibly shortened interval back only when
    // the batch produced at least one datagram, and turns a failing copyout
    // into EFAULT even though datagrams were received.
    finish_recvmmsg_batch(received, remaining, |remaining| {
        write_user_copy(
            &capability,
            UserPtr::<timespec>::from(timeout.address().as_usize()),
            timespec {
                tv_sec: remaining.sec,
                tv_nsec: remaining.nsec,
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sendmsg_admits_the_name_before_rejecting_too_many_iovecs() {
        let mut family = linux_raw_sys::net::AF_UNIX as u16;
        let mut msg = msghdr {
            msg_name: (&raw mut family).cast(),
            msg_namelen: size_of::<u16>() as i32,
            msg_iov: core::ptr::null_mut(),
            msg_iovlen: UIO_MAXIOV as usize + 1,
            msg_control: core::ptr::null_mut(),
            msg_controllen: 0,
            msg_flags: 0,
        };
        assert_eq!(
            admit_sendmsg_iov(&msg, |_, len| {
                assert_eq!(len as usize, size_of::<u16>());
                Err(AxError::BadAddress)
            }),
            Err(AxError::BadAddress)
        );
        msg.msg_iovlen = UIO_MAXIOV as usize;
        assert_eq!(
            admit_sendmsg_iov(&msg, |_, _| panic!("normal path imports the name later")),
            Ok(())
        );
        msg.msg_name = core::ptr::null_mut();
        msg.msg_iovlen = UIO_MAXIOV as usize + 1;
        assert_eq!(
            admit_sendmsg_iov(&msg, |_, _| panic!("no destination to import"))
                .map_err(LinuxError::from),
            Err(LinuxError::EMSGSIZE)
        );
    }

    #[test]
    fn socket_user_buffer_caps_extent_before_range_admission() {
        let end = crate::config::TASK_SIZE_MAX;
        assert_eq!(
            socket_user_buffer_len(end - MAX_RW_COUNT, usize::MAX),
            Ok(MAX_RW_COUNT)
        );
        assert_eq!(
            socket_user_buffer_len(end - MAX_RW_COUNT + 1, usize::MAX),
            Err(AxError::BadAddress)
        );
        // Even an unmapped low VA does not fault until a provider copies it.
        assert_eq!(socket_user_buffer_len(1, 1), Ok(1));
        assert_eq!(
            socket_user_buffer_len(usize::MAX, 0),
            Err(AxError::BadAddress)
        );
    }

    #[test]
    fn hci_cmsg_timestamp_uses_microsecond_timeval() {
        let timestamp = hci_timestamp_timeval(1_234_567_890);
        assert_eq!(i64::from_ne_bytes(timestamp[..8].try_into().unwrap()), 1);
        assert_eq!(
            i64::from_ne_bytes(timestamp[8..].try_into().unwrap()),
            234_567
        );
    }

    #[test]
    fn explicit_scm_credentials_validate_and_last_valid_header_wins() {
        let _scheduler = crate::test_support::scheduler_test_context();
        let user_ns = crate::task::UserNamespace::try_new_root().unwrap();
        let actor = crate::task::Cred::try_root(user_ns.clone()).unwrap();
        let pid_namespace = crate::task::PidNamespace::try_new_root(user_ns.clone()).unwrap();
        let _sender = pid_namespace.reserve_process(42).unwrap();
        let visible_pid = pid_namespace.visible_pid_checked(42).unwrap();
        let snapshot = SocketSyscallSnapshot {
            actor,
            landlock_domain: Default::default(),
            net_namespace: crate::task::NetworkNamespace::try_new_loopback_only(user_ns).unwrap(),
            pid: 42,
            pid_namespace,
            umask: 0,
            unix_credentials: SocketCredentials::new(42, 0, 0),
        };
        let own = ucred {
            pid: visible_pid,
            uid: 0,
            gid: 0,
        };
        assert_eq!(
            validate_send_credentials(&snapshot, own).unwrap(),
            SocketCredentials::new(42, 0, 0)
        );
        assert_eq!(
            validate_send_credentials(
                &snapshot,
                ucred {
                    uid: u32::MAX,
                    ..own
                }
            ),
            Err(AxError::InvalidInput)
        );
        assert_eq!(
            validate_send_credentials(&snapshot, ucred { pid: 100, ..own }),
            Err(AxError::from(LinuxError::ESRCH))
        );
        let capability = mapped_io_capability();
        let mut control = [0u8; 64];
        for (index, uid) in [0u32, 123].into_iter().enumerate() {
            let base = index * 32;
            control[base..base + 8].copy_from_slice(&28usize.to_ne_bytes());
            control[base + 8..base + 12].copy_from_slice(&SOL_SOCKET.to_ne_bytes());
            control[base + 12..base + 16].copy_from_slice(&SCM_CREDENTIALS.to_ne_bytes());
            control[base + 16..base + 20].copy_from_slice(&visible_pid.to_ne_bytes());
            control[base + 20..base + 24].copy_from_slice(&uid.to_ne_bytes());
        }
        capability.write_bytes(0x1000, &control).unwrap();
        let mut msg: msghdr = unsafe { core::mem::zeroed() };
        msg.msg_control = 0x1000usize as _;
        msg.msg_controllen = control.len();
        let (cmsg, credentials) =
            parse_send_control(&capability, &msg, false, false, true, &snapshot).unwrap();
        assert!(cmsg.is_empty());
        assert_eq!(credentials, Some(SocketCredentials::new(42, 123, 0)));
        control[32..40].copy_from_slice(&27usize.to_ne_bytes());
        capability.write_bytes(0x1000, &control).unwrap();
        assert!(matches!(
            parse_send_control(&capability, &msg, false, false, true, &snapshot),
            Err(AxError::InvalidInput)
        ));
    }

    fn mapped_io_capability() -> UserMemoryCapability {
        use alloc::sync::Arc;

        use axhal::paging::{MappingFlags, PageSize};
        use axsync::Mutex;
        use memory_addr::{PAGE_SIZE_4K, VirtAddr};

        let mut address_space =
            crate::mm::AddrSpace::new_empty(VirtAddr::from(0x1000), PAGE_SIZE_4K * 4).unwrap();
        for base in [0x1000, 0x3000] {
            address_space
                .map(
                    VirtAddr::from(base),
                    PAGE_SIZE_4K,
                    MappingFlags::USER | MappingFlags::READ | MappingFlags::WRITE,
                    false,
                    crate::mm::Backend::new_alloc(VirtAddr::from(base), PageSize::Size4K),
                )
                .unwrap();
        }
        UserMemoryCapability::new(Arc::new(Mutex::new(address_space)))
    }

    fn map_io_page(capability: &UserMemoryCapability, base: usize) {
        use axhal::paging::{MappingFlags, PageSize};
        use memory_addr::{PAGE_SIZE_4K, VirtAddr};

        capability
            .address_space()
            .lock()
            .map(
                VirtAddr::from(base),
                PAGE_SIZE_4K,
                MappingFlags::USER | MappingFlags::READ | MappingFlags::WRITE,
                false,
                crate::mm::Backend::new_alloc(VirtAddr::from(base), PageSize::Size4K),
            )
            .unwrap();
    }

    struct FaultingPayload<'a> {
        reads: &'a core::cell::Cell<usize>,
        len: usize,
    }

    impl Read for FaultingPayload<'_> {
        fn read(&mut self, _output: &mut [u8]) -> AxResult<usize> {
            self.reads.set(self.reads.get() + 1);
            Err(AxError::BadAddress)
        }
    }

    impl IoBuf for FaultingPayload<'_> {
        fn remaining(&self) -> usize {
            self.len
        }
    }

    #[test]
    fn progressive_send_copy_returns_a_prefix_before_a_later_page_fault() {
        let capability = mapped_io_capability();
        let first_page = [0x5a_u8; 16];
        capability.write_bytes(0x1ff0, &first_page).unwrap();
        let mut source = ProgressiveVmBytes::new(capability.clone(), 0x1ff0 as *const u8, 32);
        let mut output = [0_u8; 32];

        assert_eq!(source.read(&mut output), Ok(16));
        assert_eq!(&output[..16], &first_page);
        assert_eq!(source.remaining(), 16);
        assert_eq!(source.read(&mut output[..16]), Err(AxError::BadAddress));
        assert_eq!(source.remaining(), 16);

        map_io_page(&capability, 0x2000);
        capability.write_bytes(0x2000, &[0x6b; 16]).unwrap();
        assert_eq!(source.read(&mut output[..16]), Ok(16));
        assert_eq!(&output[..16], &[0x6b; 16]);
        assert_eq!(source.remaining(), 0);
    }

    #[test]
    fn progressive_iovec_copy_returns_a_prefix_before_a_middle_page_fault() {
        let capability = mapped_io_capability();
        let descriptor = IoVec {
            iov_base: 0x1ff0,
            iov_len: 32,
        };
        capability
            .write_value(0x1000 as *mut IoVec, descriptor)
            .unwrap();
        let iov = IoVectorBuf::new(capability.clone(), 0x1000 as *const IoVec, 1).unwrap();
        let mut source = PageProgressIo::new(iov).unwrap();
        let mut output = [0_u8; 32];
        capability.write_bytes(0x1ff0, &[0x4d; 16]).unwrap();

        assert_eq!(source.read(&mut output), Ok(16));
        assert_eq!(source.remaining(), 16);
        assert_eq!(source.read(&mut output[..16]), Err(AxError::BadAddress));
        assert_eq!(source.remaining(), 16);

        map_io_page(&capability, 0x2000);
        capability.write_bytes(0x2000, &[0x4e; 16]).unwrap();
        assert_eq!(source.read(&mut output[..16]), Ok(16));
        assert_eq!(&output[..16], &[0x4e; 16]);
        assert_eq!(source.remaining(), 0);
    }

    #[test]
    fn stream_copyout_returns_a_prefix_but_datagram_copyout_keeps_efault() {
        let capability = mapped_io_capability();
        let input = [0x7c_u8; 32];

        let mut stream =
            ProgressiveVmBytesMut::new(capability.clone(), 0x1ff0 as *mut u8, input.len(), false);
        assert_eq!(stream.write(&input), Ok(16));
        assert_eq!(stream.remaining_mut(), 16);

        let mut datagram =
            ProgressiveVmBytesMut::new(capability, 0x1ff0 as *mut u8, input.len(), true);
        assert_eq!(datagram.write(&input), Err(AxError::BadAddress));
        assert_eq!(datagram.remaining_mut(), 16);
    }

    #[test]
    fn packet_invalid_device_precedes_a_faulting_payload_copy() {
        use core::cell::Cell;

        let _context = crate::file::packet_socket::packet_test_context();
        let user_namespace = crate::task::UserNamespace::try_new_root().unwrap();
        let net_namespace =
            crate::task::NetworkNamespace::try_new_loopback_only(user_namespace).unwrap();
        let socket = PacketSocket::try_new(
            tk_linux_packet::PacketSocketType::Datagram,
            tk_linux_packet::ProtocolSelector::Disabled,
            net_namespace,
        )
        .unwrap();
        let invalid = tk_linux_packet::PacketSendAddress::try_from_network_order_fields(
            0x0800_u16.to_be(),
            999,
            6,
            [0; 8],
        )
        .unwrap();
        let reads = Cell::new(0);
        assert_eq!(
            send_packet_after_security(
                &socket,
                FaultingPayload {
                    reads: &reads,
                    len: 20,
                },
                Some(invalid),
                0,
            ),
            Err(LinuxError::ENXIO.into())
        );
        assert_eq!(reads.get(), 0);

        let valid = tk_linux_packet::PacketSendAddress::try_from_network_order_fields(
            0x0800_u16.to_be(),
            1,
            6,
            [0; 8],
        )
        .unwrap();
        assert_eq!(
            send_packet_after_security(
                &socket,
                FaultingPayload {
                    reads: &reads,
                    len: 20,
                },
                Some(valid),
                0,
            ),
            Err(AxError::BadAddress)
        );
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn mmsg_vlen_matches_linux_send_cap_and_unbounded_recv_batch() {
        assert_eq!(admitted_sendmmsg_vlen(0), None);
        assert_eq!(admitted_sendmmsg_vlen(1), Some(1));
        assert_eq!(admitted_sendmmsg_vlen(u32::MAX), Some(MAX_MMSG_VLEN));
        assert_eq!(admitted_recvmmsg_vlen(0), None);
        assert_eq!(admitted_recvmmsg_vlen(1), Some(1));
        assert_eq!(admitted_recvmmsg_vlen(u32::MAX), Some(u32::MAX as usize));
    }

    #[test]
    fn packet_receive_mechanism_flags_are_rejected_only_after_policy_stage() {
        // The socket layer owns no receive allow-list: `MSG_ERRQUEUE`,
        // `MSG_OOB`, `MSG_WAITALL` and the compat bit all reach the protocol,
        // which decides (`net/socket.c:2895-2904`).  `MSG_CMSG_COMPAT` is
        // refused one level above this function, by the `forbid_cmsg_compat`
        // rule the `msghdr`-shaped syscalls run before the descriptor lookup
        // (`reject_compat_sendmsg_flags`, `net/socket.c:2687-2690`).
        for flag in [MSG_ERRQUEUE, MSG_OOB, MSG_WAITALL, 1_u32 << 31] {
            assert!(validate_recvmsg_flags(flag, false).is_ok(), "{flag}");
        }
        // AF_PACKET is the one family that refuses receive flags it does not
        // consume; its allow-list is
        //   err = -EINVAL;
        //   if (flags & ~(MSG_PEEK|MSG_DONTWAIT|MSG_TRUNC|MSG_CMSG_COMPAT|MSG_ERRQUEUE))
        //           goto out;
        // (`net/packet/af_packet.c:3452-3454`).  `MSG_WAITALL` and `MSG_OOB`
        // are therefore `EINVAL` on a packet socket even though every other
        // family ignores them, and `MSG_ERRQUEUE` diverts to the error queue.
        for (flag, expected) in [
            (MSG_WAITALL, LinuxError::EINVAL),
            (MSG_OOB, LinuxError::EINVAL),
            (MSG_ERRQUEUE, LinuxError::EAGAIN),
        ] {
            let deferred = validate_recvmsg_flags(flag, true).unwrap();
            assert_eq!(
                deferred.packet_flags().map_err(LinuxError::from),
                Err(expected),
                "{flag}"
            );
        }
        // The bits AF_PACKET does consume survive the mechanism stage.
        for flag in [MSG_PEEK, MSG_TRUNC, MSG_DONTWAIT, 1_u32 << 31] {
            let deferred = validate_recvmsg_flags(flag, true).unwrap();
            assert!(deferred.packet_flags().is_ok(), "{flag}");
        }
    }

    #[test]
    fn recvmsg_keeps_a_per_message_iovec_cap() {
        assert!(validate_recvmsg_iovlen(MAX_RECVMSG_IOVCNT).is_ok());
        let error = validate_recvmsg_iovlen(MAX_RECVMSG_IOVCNT + 1).unwrap_err();
        assert_eq!(LinuxError::from(error), LinuxError::EMSGSIZE);
    }

    #[test]
    fn nonblocking_ofd_adds_dontwait_to_the_hook_and_backend_view() {
        assert_eq!(
            effective_message_flags(MSG_PEEK, true),
            MSG_PEEK | MSG_DONTWAIT
        );
    }

    #[test]
    fn explicit_dontwait_is_preserved_without_duplication() {
        assert_eq!(
            effective_message_flags(MSG_PEEK | MSG_DONTWAIT, false),
            MSG_PEEK | MSG_DONTWAIT
        );
        assert_eq!(
            effective_message_flags(MSG_PEEK | MSG_DONTWAIT, true),
            MSG_PEEK | MSG_DONTWAIT
        );
    }

    #[test]
    fn bad_af_alg_control_copy_precedes_policy_denial() {
        use core::cell::Cell;

        let hook_calls = Cell::new(0);
        let result = import_send_after_socket_hook(
            || Err::<AfAlgSendRequest, _>(AxError::BadAddress),
            |_: &AfAlgSendRequest| {
                hook_calls.set(hook_calls.get() + 1);
                Err(AxError::PermissionDenied)
            },
            |request| Ok(request.payload_len()),
        );

        assert_eq!(result, Err(AxError::BadAddress));
        assert_eq!(hook_calls.get(), 0);
    }

    #[test]
    fn af_alg_hook_and_commit_share_one_owned_payload() {
        use core::cell::{Cell, RefCell};

        let source = RefCell::new(alloc::vec![1_u8, 2, 3, 4]);
        let hook_size = Cell::new(0);
        let result = import_send_after_socket_hook(
            || AfAlgSendRequest::prepare(source.borrow().clone(), &[], false),
            |request| {
                hook_size.set(request.payload_len());
                source.borrow_mut().fill(9);
                Ok(())
            },
            |request| {
                assert_eq!(request.payload(), &[1, 2, 3, 4]);
                Ok(request.payload_len())
            },
        );

        assert_eq!(hook_size.get(), 4);
        assert_eq!(result, Ok(4));
    }

    #[test]
    fn recvmmsg_errqueue_does_not_consume_the_ordinary_pending_error() {
        assert!(recvmmsg_consumes_pending_error(0));
        assert!(!recvmmsg_consumes_pending_error(MSG_ERRQUEUE));
        assert!(!recvmmsg_consumes_pending_error(
            MSG_ERRQUEUE | MSG_DONTWAIT
        ));
    }

    #[test]
    fn recvmmsg_partial_batch_writes_remaining_timeout() {
        use core::cell::Cell;

        let timeout_written = Cell::new(false);
        let remaining = Timespec64::new(2, 345);
        let result = finish_recvmmsg_batch(1, Some(remaining), |_| {
            timeout_written.set(true);
            Ok(())
        });

        assert_eq!(result, Ok(1));
        assert!(timeout_written.get());
    }

    #[test]
    fn recvmmsg_partial_batch_timeout_copy_fault_overrides_count() {
        let result = finish_recvmmsg_batch(2, Some(Timespec64::new(0, 0)), |_| {
            Err(AxError::BadAddress)
        });

        assert_eq!(result, Err(AxError::BadAddress));
    }

    #[test]
    fn partial_receive_returns_only_defer_transport_socket_faults() {
        assert!(!partial_receive_transport_fault(AxError::WouldBlock));
        assert!(!partial_receive_transport_fault(AxError::BadAddress));
        assert!(!partial_receive_transport_fault(AxError::InvalidInput));
        assert!(!partial_receive_transport_fault(AxError::Io));
        assert!(partial_receive_transport_fault(AxError::ConnectionRefused));
        assert!(partial_receive_transport_fault(AxError::ConnectionReset));
    }

    #[test]
    fn batch_receive_denial_stops_before_the_denied_element_is_consumed() {
        use core::cell::Cell;

        let hook_calls = Cell::new(0);
        let consumed = Cell::new(0);
        for element in 0..3 {
            let result = receive_after_socket_hook(
                element,
                |element| {
                    hook_calls.set(hook_calls.get() + 1);
                    if *element == 1 {
                        Err(AxError::PermissionDenied)
                    } else {
                        Ok(())
                    }
                },
                |_| {
                    consumed.set(consumed.get() + 1);
                    Ok(())
                },
            );
            if result.is_err() {
                break;
            }
        }

        assert_eq!(hook_calls.get(), 2);
        assert_eq!(consumed.get(), 1);
    }

    #[test]
    fn denied_recvfrom_policy_does_not_consume_or_import_a_bad_output_length() {
        use core::cell::Cell;

        let consumed = Cell::new(0);
        let output_imports = Cell::new(0);
        let result = receive_socket_output_after_policy(
            || Err(AxError::PermissionDenied),
            || {
                consumed.set(consumed.get() + 1);
                Ok(())
            },
            |_| {
                output_imports.set(output_imports.get() + 1);
                Err::<(), _>(AxError::BadAddress)
            },
        );

        assert_eq!(result, Err(AxError::PermissionDenied));
        assert_eq!(consumed.get(), 0);
        assert_eq!(output_imports.get(), 0);
    }

    #[test]
    fn admitted_recvfrom_consumes_before_output_import_and_writeback() {
        use core::cell::Cell;

        let stage = Cell::new(0);
        let result = receive_socket_output_after_policy(
            || {
                assert_eq!(stage.replace(1), 0);
                Ok(())
            },
            || {
                assert_eq!(stage.replace(2), 1);
                Ok(17usize)
            },
            |received| {
                assert_eq!(stage.replace(3), 2); // Import output capacity.
                assert_eq!(stage.replace(4), 3); // Write address and true length.
                Ok(received)
            },
        );

        assert_eq!(result, Ok(17));
        assert_eq!(stage.get(), 4);
    }

    #[test]
    fn recvfrom_policy_does_not_observe_the_unimported_output_capacity() {
        let message = recvfrom_security_message(MSG_DONTWAIT);

        assert_eq!(message.flags(), MSG_DONTWAIT);
        assert_eq!(message.iov_count(), 1);
        assert_eq!(message.name_length(), 0);
    }

    #[test]
    fn recvmsg_policy_does_not_observe_the_copyout_name_capacity() {
        let message = recvmsg_security_message(MSG_PEEK, 3, 128);

        assert_eq!(message.flags(), MSG_PEEK);
        assert_eq!(message.iov_count(), 3);
        assert_eq!(message.name_length(), 0);
        assert_eq!(message.control_length(), 128);
    }

    #[test]
    fn installed_rights_without_a_visible_header_still_report_ctrunc() {
        use super::super::cmsg::RightsPushResult;

        assert!(rights_push_was_truncated(
            2,
            RightsPushResult {
                installed: 2,
                published: false,
            }
        ));
        assert!(rights_push_was_truncated(
            2,
            RightsPushResult {
                installed: 1,
                published: true,
            }
        ));
        assert!(!rights_push_was_truncated(
            2,
            RightsPushResult {
                installed: 2,
                published: true,
            }
        ));
    }

    #[test]
    fn datagram_peer_refusal_never_raises_sigpipe() {
        assert!(!should_raise_sigpipe(AxError::ConnectionRefused, 0));
        assert!(should_raise_sigpipe(AxError::BrokenPipe, 0));
        assert!(!should_raise_sigpipe(AxError::BrokenPipe, MSG_NOSIGNAL));
    }

    #[test]
    fn msg_oob_is_a_transport_answer_the_socket_layer_never_owns() {
        use tk_linux_net::{
            MessageDirection, MsgOobTransport, NO_URGENT_DATA_ERRNO, OOB_NOT_SUPPORTED_ERRNO,
        };

        // `____sys_sendmsg()` substitutes the call flags for the per-message
        // word and has no `MSG_OOB` rule (`net/socket.c:2666-2684`), so the bit
        // must survive this stage for every transport; `__sys_sendto()` is the
        // same (`:2248-2252`).  The receive side owns no allow-list either
        // (`:2895-2904`).
        assert!(validate_sendmsg_flags(MSG_OOB).is_ok());
        assert!(validate_recvmsg_flags(MSG_OOB, false).is_ok());

        let urgent = || LinuxError::try_from(NO_URGENT_DATA_ERRNO).unwrap();
        assert_eq!(urgent(), LinuxError::EINVAL);
        let unsupported = || LinuxError::try_from(OOB_NOT_SUPPORTED_ERRNO).unwrap();
        assert_eq!(unsupported(), LinuxError::EOPNOTSUPP);

        // TCP: `tcp_sendmsg_locked()` marks the urgent pointer and sends the
        // octets (`net/ipv4/tcp.c:715-718`); `tcp_recvmsg_locked()` diverts the
        // bit to `recv_urg()` (`:2679-2681`), which answers EINVAL while no
        // urgent byte is pending (`:1480-1483`).
        assert!(check_msg_oob(MsgOobTransport::Tcp, MessageDirection::Send, MSG_OOB).is_ok());
        assert_eq!(
            check_msg_oob(MsgOobTransport::Tcp, MessageDirection::Receive, MSG_OOB)
                .map_err(LinuxError::from),
            Err(urgent())
        );
        // UDP mirrors the BSD refusal on send (`net/ipv4/udp.c:1259-1261`) and
        // never reads the bit on receive.
        assert_eq!(
            check_msg_oob(MsgOobTransport::Udp, MessageDirection::Send, MSG_OOB)
                .map_err(LinuxError::from),
            Err(unsupported())
        );
        assert!(check_msg_oob(MsgOobTransport::Udp, MessageDirection::Receive, MSG_OOB).is_ok());
        // Netlink refuses the bit before it reads the queue
        // (`net/netlink/af_netlink.c:1915-1917`), and a raw socket refuses it
        // on both sides (`net/ipv4/raw.c:517`, `:758`).
        assert_eq!(
            check_msg_oob(MsgOobTransport::Netlink, MessageDirection::Receive, MSG_OOB)
                .map_err(LinuxError::from),
            Err(unsupported())
        );
        assert_eq!(
            check_msg_oob(MsgOobTransport::Raw, MessageDirection::Send, MSG_OOB)
                .map_err(LinuxError::from),
            Err(unsupported())
        );
        // With no `MSG_OOB` bit there is nothing for the transport to answer,
        // whatever its table says.
        assert!(check_msg_oob(MsgOobTransport::Udp, MessageDirection::Send, 0).is_ok());
        assert!(check_msg_oob(MsgOobTransport::Raw, MessageDirection::Receive, MSG_PEEK).is_ok());
    }

    #[test]
    fn an_unnamed_source_address_reports_zero_length_without_copying() {
        let capability = mapped_io_capability();
        // A connected stream has no source address to report: the entry point
        // leaves `msg_namelen` at zero and `move_addr_to_user()` copies nothing
        // for a zero provider length (`net/socket.c:288-303`).  The bogus
        // destination proves the copy is skipped, because a single byte written
        // there would fail.
        let mut requested: socklen_t = 16;
        assert!(
            ReceivedSocketAddress::Unspecified
                .write_to_user(&capability, UserPtr::from(0x1), &mut requested)
                .is_ok()
        );
        assert_eq!(requested, 0);

        // A negative request is the one arm that neither copies nor rewrites
        // the length.  `socklen_t` is unsigned, so the user value `-1` reaches
        // this layer as the maximum of the type.
        let mut negative: socklen_t = socklen_t::MAX;
        assert_eq!(
            ReceivedSocketAddress::Unspecified
                .write_to_user(&capability, UserPtr::from(0x1), &mut negative)
                .map_err(LinuxError::from),
            Err(LinuxError::EINVAL)
        );
        assert_eq!(negative, socklen_t::MAX);
    }
}
