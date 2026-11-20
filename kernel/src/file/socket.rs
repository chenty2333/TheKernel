use alloc::sync::Arc;
use core::marker::PhantomData;

use axerrno::{AxError, AxResult};
use axnet::{
    SocketAcceptIdentity, SocketAcceptReservation, SocketAddrEx, unix::UnixEndpointIdentity,
};

use super::{
    af_alg::AfAlgSocket,
    af_xdp::XdpSocket,
    bluetooth::HciSocket,
    desc::{FileDescription, FileHandle, OfdIoStatus},
    fd_table::get_file_description,
    fs::File,
    net::Socket,
    netlink::NetlinkSocket,
    packet_socket::PacketSocket,
    types::FileLike,
};
use crate::task::NetworkNamespace;

/// Linux bounds imported socket addresses by `sockaddr_storage` before any
/// protocol-specific validation or security hook dispatch.
pub(crate) const PACKET_SOCKADDR_STORAGE_LEN: usize = 128;

/// One complete, kernel-owned AF_PACKET address snapshot.
///
/// The prefix has been copied from userspace exactly once, but its family,
/// minimum structure size, interface index, protocol, and hardware address
/// remain intentionally undecoded until after the relevant security hook.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PacketSockaddrSnapshot {
    storage: [u8; PACKET_SOCKADDR_STORAGE_LEN],
    length: u8,
}

impl PacketSockaddrSnapshot {
    pub(crate) fn new(storage: [u8; PACKET_SOCKADDR_STORAGE_LEN], length: usize) -> AxResult<Self> {
        if length > PACKET_SOCKADDR_STORAGE_LEN {
            return Err(AxError::InvalidInput);
        }
        Ok(Self {
            storage,
            length: length as u8,
        })
    }

    pub(crate) const fn len(&self) -> usize {
        self.length as usize
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.storage[..self.len()]
    }
}

/// Concrete socket backend retained by one pinned open file description.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SocketBackendKind {
    Network,
    Netlink,
    Packet,
    AfAlg,
    Xdp,
    Bluetooth,
}

/// Validated, kernel-owned socket address passed to policy. The original byte
/// length remains in the external typed context, so no userspace pointer is
/// retained here.
#[derive(Clone, Debug)]
pub(crate) enum PreparedSocketAddress {
    Network(SocketAddrEx),
    Netlink(super::netlink::SockaddrNl),
    Packet(PacketSockaddrSnapshot),
    AfAlg(super::af_alg::SockAddrAlg),
    Unspecified,
}

/// Copied message-layout facts shared by send and receive policy leaves.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PreparedSocketMessage {
    flags: u32,
    iov_count: usize,
    name_length: usize,
    control_length: usize,
    ancillary_items: usize,
    packet_address: Option<PacketSockaddrSnapshot>,
}

impl PreparedSocketMessage {
    pub(crate) const fn new(
        flags: u32,
        iov_count: usize,
        name_length: usize,
        control_length: usize,
        ancillary_items: usize,
    ) -> Self {
        Self {
            flags,
            iov_count,
            name_length,
            control_length,
            ancillary_items,
            packet_address: None,
        }
    }

    pub(crate) fn with_packet_address(mut self, address: PacketSockaddrSnapshot) -> Self {
        self.packet_address = Some(address);
        self
    }

    pub(crate) const fn flags(&self) -> u32 {
        self.flags
    }

    pub(crate) const fn iov_count(&self) -> usize {
        self.iov_count
    }

    pub(crate) const fn name_length(&self) -> usize {
        self.name_length
    }

    pub(crate) const fn control_length(&self) -> usize {
        self.control_length
    }

    pub(crate) const fn ancillary_items(&self) -> usize {
        self.ancillary_items
    }

    pub(crate) const fn packet_address(&self) -> Option<&PacketSockaddrSnapshot> {
        self.packet_address.as_ref()
    }
}

/// Frozen policy projection of one exact retained open file description.
#[derive(Clone, Copy)]
pub(crate) struct SocketSecurityRef<'a> {
    description: &'a Arc<FileDescription>,
    backend: SocketBackendKind,
    net_namespace: Option<&'a Arc<NetworkNamespace>>,
}

impl SocketSecurityRef<'_> {
    pub(crate) fn ofd_identity(&self) -> u64 {
        self.description.id().get()
    }

    pub(crate) const fn backend(&self) -> SocketBackendKind {
        self.backend
    }

    pub(crate) const fn net_namespace(&self) -> Option<&Arc<NetworkNamespace>> {
        self.net_namespace
    }
}

/// Exact backend object reserved for accept before queue mutation is committed.
#[derive(Clone, Copy)]
pub(crate) struct PendingSocketSecurityRef<'a> {
    identity: SocketAcceptIdentity,
    net_namespace: &'a Arc<NetworkNamespace>,
    _reservation: PhantomData<&'a ()>,
}

/// Typed policy projection of Linux's pre-accept `newsock` before it owns an
/// endpoint or an open-file-description identity.
///
/// Some backends install `sock_no_accept`, but Linux still supplies a bare
/// socket to `security_socket_accept` before reporting that mechanism error.
/// This projection makes that hook input explicit without allocating or
/// subscribing a lower endpoint merely to manufacture an identity.
#[derive(Clone, Copy)]
pub(crate) struct BareAcceptedSocketSecurityRef<'a> {
    backend: SocketBackendKind,
    net_namespace: Option<&'a Arc<NetworkNamespace>>,
}

#[derive(Clone, Copy)]
pub(crate) enum AcceptedSocketSecurityRef<'a> {
    Description(SocketSecurityRef<'a>),
    Pending(PendingSocketSecurityRef<'a>),
    Bare(BareAcceptedSocketSecurityRef<'a>),
}

impl<'a> BareAcceptedSocketSecurityRef<'a> {
    pub(crate) const fn new(
        backend: SocketBackendKind,
        net_namespace: Option<&'a Arc<NetworkNamespace>>,
    ) -> Self {
        Self {
            backend,
            net_namespace,
        }
    }

    pub(crate) const fn backend(self) -> SocketBackendKind {
        self.backend
    }

    pub(crate) const fn net_namespace(self) -> Option<&'a Arc<NetworkNamespace>> {
        self.net_namespace
    }

    /// A bare pre-accept socket has not reached OFD publication and therefore
    /// deliberately exposes no synthetic replacement identity.
    pub(crate) const fn published_ofd_identity(self) -> Option<u64> {
        None
    }
}

impl<'a> PendingSocketSecurityRef<'a> {
    pub(crate) fn new(
        reservation: &'a SocketAcceptReservation<'_>,
        net_namespace: &'a Arc<NetworkNamespace>,
    ) -> Self {
        Self {
            identity: reservation.identity(),
            net_namespace,
            _reservation: PhantomData,
        }
    }

    pub(crate) const fn identity(&self) -> SocketAcceptIdentity {
        self.identity
    }

    pub(crate) const fn net_namespace(&self) -> &Arc<NetworkNamespace> {
        self.net_namespace
    }
}

/// Exact Unix listener, pending server endpoint, or datagram peer retained by
/// a Layer 1 reservation for the duration of one policy call.
#[derive(Clone, Copy)]
pub(crate) struct UnixEndpointSecurityRef<'a> {
    identity: UnixEndpointIdentity,
    net_namespace: &'a Arc<NetworkNamespace>,
    _reservation: PhantomData<&'a ()>,
}

impl<'a> UnixEndpointSecurityRef<'a> {
    pub(crate) fn new<T: ?Sized>(
        identity: UnixEndpointIdentity,
        net_namespace: &'a Arc<NetworkNamespace>,
        _reservation: &'a T,
    ) -> Self {
        Self {
            identity,
            net_namespace,
            _reservation: PhantomData,
        }
    }

    pub(crate) const fn identity(&self) -> UnixEndpointIdentity {
        self.identity
    }

    pub(crate) const fn net_namespace(&self) -> &Arc<NetworkNamespace> {
        self.net_namespace
    }
}

/// One stable open file description for a complete socket operation.
///
/// The numeric descriptor is resolved exactly once. Backend classification and
/// `O_PATH`/`ENOTSOCK` decisions are then derived only from that retained
/// description, so a `CLONE_FILES` sibling cannot redirect a later branch by
/// closing and reusing the descriptor number.
pub(crate) struct PinnedSocketDescription {
    description: Arc<FileDescription>,
    backend: AxResult<SocketBackendKind>,
    io_status: OfdIoStatus,
}

impl PinnedSocketDescription {
    /// Pins and validates a socket description at syscall entry.
    pub(crate) fn from_fd(fd: i32) -> AxResult<Self> {
        Self::from_lookup(|| get_file_description(fd))
    }

    /// Pins the description while deferring backend error reporting.
    ///
    /// Linux `connect(2)` retains the fd before copying the address but reports
    /// `ENOTSOCK` only after that copy. The saved classification still refers to
    /// this exact description and never performs a second fd-table lookup.
    pub(crate) fn pin_fd(fd: i32) -> AxResult<Self> {
        Self::pin_with(|| get_file_description(fd))
    }

    /// Classifies an exact, already retained OFD without another fd lookup.
    pub(crate) fn from_description(description: Arc<FileDescription>) -> AxResult<Self> {
        Self::from_lookup(|| Ok(description))
    }

    /// Classifies a socket from an already retained exact OFD and the status
    /// snapshot captured for the same ordinary-I/O operation.
    ///
    /// This constructor never performs a numeric-fd lookup. Generic read/write
    /// adapters use it to dispatch socket policy without allowing close+reuse
    /// to redirect the operation after `FileHandle` acquisition.
    pub(crate) fn from_file_handle(
        handle: &FileHandle<dyn FileLike>,
        io_status: OfdIoStatus,
    ) -> AxResult<Option<Self>> {
        handle.check_io_status(io_status)?;
        debug_assert!(Arc::ptr_eq(&handle.description.inner, &handle.file));
        let description = handle.description.clone();
        let backend = match Self::classify(&description, io_status) {
            Ok(backend) => backend,
            Err(AxError::NotASocket) => return Ok(None),
            Err(error) => return Err(error),
        };
        Ok(Some(Self {
            description,
            backend: Ok(backend),
            io_status,
        }))
    }

    fn from_lookup(lookup: impl FnOnce() -> AxResult<Arc<FileDescription>>) -> AxResult<Self> {
        let pinned = Self::pin_with(lookup)?;
        pinned.backend()?;
        Ok(pinned)
    }

    fn pin_with(lookup: impl FnOnce() -> AxResult<Arc<FileDescription>>) -> AxResult<Self> {
        let description = lookup()?;
        let io_status = description.io_status_snapshot();
        let backend = Self::classify(&description, io_status);
        Ok(Self {
            description,
            backend,
            io_status,
        })
    }

    fn classify(
        description: &FileDescription,
        io_status: OfdIoStatus,
    ) -> AxResult<SocketBackendKind> {
        if io_status.path_only() {
            return Err(AxError::BadFileDescriptor);
        }
        if description.inner.downcast_ref::<Socket>().is_some() {
            return Ok(SocketBackendKind::Network);
        }
        if description.inner.downcast_ref::<NetlinkSocket>().is_some() {
            return Ok(SocketBackendKind::Netlink);
        }
        if description.inner.downcast_ref::<PacketSocket>().is_some() {
            return Ok(SocketBackendKind::Packet);
        }
        if description.inner.downcast_ref::<AfAlgSocket>().is_some() {
            return Ok(SocketBackendKind::AfAlg);
        }
        if description.inner.downcast_ref::<XdpSocket>().is_some() {
            return Ok(SocketBackendKind::Xdp);
        }
        if description.inner.downcast_ref::<HciSocket>().is_some() {
            return Ok(SocketBackendKind::Bluetooth);
        }
        if description
            .inner
            .downcast_ref::<File>()
            .is_some_and(|file| file.inner().is_path())
        {
            return Err(AxError::BadFileDescriptor);
        }
        Err(AxError::NotASocket)
    }

    pub(crate) const fn backend(&self) -> AxResult<SocketBackendKind> {
        self.backend
    }

    pub(crate) const fn nonblocking(&self) -> bool {
        self.io_status.nonblocking()
    }

    pub(crate) fn network(&self) -> AxResult<&Socket> {
        if self.backend()? != SocketBackendKind::Network {
            return Err(AxError::NotASocket);
        }
        self.description
            .inner
            .downcast_ref::<Socket>()
            .ok_or(AxError::BadState)
    }

    pub(crate) fn netlink(&self) -> AxResult<&NetlinkSocket> {
        if self.backend()? != SocketBackendKind::Netlink {
            return Err(AxError::NotASocket);
        }
        self.description
            .inner
            .downcast_ref::<NetlinkSocket>()
            .ok_or(AxError::BadState)
    }

    pub(crate) fn af_alg(&self) -> AxResult<&AfAlgSocket> {
        if self.backend()? != SocketBackendKind::AfAlg {
            return Err(AxError::NotASocket);
        }
        self.description
            .inner
            .downcast_ref::<AfAlgSocket>()
            .ok_or(AxError::BadState)
    }

    pub(crate) fn packet(&self) -> AxResult<&PacketSocket> {
        if self.backend()? != SocketBackendKind::Packet {
            return Err(AxError::NotASocket);
        }
        self.description
            .inner
            .downcast_ref::<PacketSocket>()
            .ok_or(AxError::BadState)
    }

    pub(crate) fn xdp(&self) -> AxResult<&XdpSocket> {
        if self.backend()? != SocketBackendKind::Xdp {
            return Err(AxError::NotASocket);
        }
        self.description
            .inner
            .downcast_ref::<XdpSocket>()
            .ok_or(AxError::BadState)
    }

    pub(crate) fn bluetooth(&self) -> AxResult<&HciSocket> {
        if self.backend()? != SocketBackendKind::Bluetooth {
            return Err(AxError::NotASocket);
        }
        self.description
            .inner
            .downcast_ref::<HciSocket>()
            .ok_or(AxError::BadState)
    }

    pub(crate) fn security_ref(&self) -> AxResult<SocketSecurityRef<'_>> {
        let backend = self.backend()?;
        let net_namespace = match backend {
            SocketBackendKind::Network => Some(self.network()?.net_namespace()),
            SocketBackendKind::Netlink => Some(self.netlink()?.net_namespace()),
            SocketBackendKind::Packet => Some(self.packet()?.net_namespace()),
            SocketBackendKind::AfAlg => None,
            SocketBackendKind::Xdp => Some(self.xdp()?.net_namespace()),
            SocketBackendKind::Bluetooth => None,
        };
        Ok(SocketSecurityRef {
            description: &self.description,
            backend,
            net_namespace,
        })
    }

    pub(crate) fn into_description(self) -> Arc<FileDescription> {
        self.description
    }

    pub(crate) fn description(&self) -> &Arc<FileDescription> {
        &self.description
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use alloc::{borrow::Cow, sync::Arc};
    use core::{cell::Cell, task::Context};
    use std::cell::RefCell;

    use axnet::{
        Socket as SocketInner,
        unix::{DgramTransport, UnixSocket},
    };
    use axpoll::{IoEvents, Pollable};
    use linux_raw_sys::general::O_PATH;

    use super::*;
    use crate::{
        file::{FileLike, Kstat, packet_socket::packet_test_context},
        task::{NetworkNamespace, UserNamespace},
    };

    struct NonSocket;

    impl Pollable for NonSocket {
        fn poll(&self) -> IoEvents {
            IoEvents::empty()
        }

        fn register<'a>(
            &'a self,
            _context: &mut Context<'_>,
            _events: IoEvents,
        ) -> Result<axpoll::PollRegistration<'a>, axpoll::PollRegistrationError> {
            axpoll::PollRegistration::empty()
        }
    }

    impl FileLike for NonSocket {
        fn stat(&self) -> AxResult<Kstat> {
            Err(AxError::InvalidInput)
        }

        fn path(&self) -> AxResult<Cow<'_, axfs_ng_vfs::FsPath>> {
            Ok(Cow::Borrowed(axfs_ng_vfs::FsPath::new(b"non-socket")))
        }

        fn set_nonblocking(&self, _nonblocking: bool) -> AxResult<()> {
            Ok(())
        }
    }

    fn description(inner: Arc<dyn FileLike>, flags: u32) -> Arc<FileDescription> {
        FileDescription::new_with_flags(inner, flags).unwrap()
    }

    fn socket_descriptions() -> [Arc<FileDescription>; 4] {
        let user_ns = UserNamespace::try_new_root().unwrap();
        let net_ns = NetworkNamespace::try_new_loopback_only(user_ns).unwrap();
        let unix = UnixSocket::new(
            DgramTransport::new().unwrap(),
            net_ns.stack().unix_namespace(),
        );
        let network = Socket::new(SocketInner::Unix(unix), net_ns.clone());
        let netlink =
            NetlinkSocket::try_new(0, linux_raw_sys::net::SOCK_RAW, net_ns.clone()).unwrap();
        let packet = PacketSocket::try_new(
            tk_linux_packet::PacketSocketType::Raw,
            tk_linux_packet::ProtocolSelector::Disabled,
            net_ns,
        )
        .unwrap();
        let af_alg = AfAlgSocket::new_listener();
        [
            description(Arc::new(network), 0),
            description(netlink, 0),
            description(packet, 0),
            description(Arc::new(af_alg), 0),
        ]
    }

    #[test]
    fn classifies_every_supported_backend_from_one_description() {
        let _context = packet_test_context();
        let descriptions = socket_descriptions();
        for (description, expected) in descriptions.into_iter().zip([
            SocketBackendKind::Network,
            SocketBackendKind::Netlink,
            SocketBackendKind::Packet,
            SocketBackendKind::AfAlg,
        ]) {
            let lookups = Cell::new(0);
            let pinned = PinnedSocketDescription::from_lookup(|| {
                lookups.set(lookups.get() + 1);
                Ok(description)
            })
            .unwrap();
            assert_eq!(lookups.get(), 1);
            assert_eq!(pinned.backend(), Ok(expected));
        }
    }

    #[test]
    fn exact_file_handle_constructor_reuses_one_ofd_and_captured_status() {
        let _context = packet_test_context();
        let [_network, _netlink, packet, _af_alg] = socket_descriptions();
        let handle = packet.file_handle();
        let status = handle.io_status_snapshot();
        let pinned = PinnedSocketDescription::from_file_handle(&handle, status)
            .unwrap()
            .unwrap();

        assert_eq!(pinned.backend(), Ok(SocketBackendKind::Packet));
        assert_eq!(pinned.nonblocking(), status.nonblocking());
        assert_eq!(
            pinned.security_ref().unwrap().ofd_identity(),
            handle.open_file_description_key()
        );
        assert!(Arc::ptr_eq(&pinned.description, &handle.description));

        assert!(matches!(
            PinnedSocketDescription::from_file_handle(&handle, OfdIoStatus::new(O_PATH)),
            Err(AxError::BadFileDescriptor)
        ));

        let non_socket = description(Arc::new(NonSocket), 0);
        let non_socket = non_socket.file_handle();
        assert!(
            PinnedSocketDescription::from_file_handle(
                &non_socket,
                non_socket.io_status_snapshot(),
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn lookup_and_backend_errors_keep_their_linux_errno_priority() {
        let lookups = Cell::new(0);
        let missing = PinnedSocketDescription::from_lookup(|| {
            lookups.set(lookups.get() + 1);
            Err(AxError::BadFileDescriptor)
        });
        assert!(matches!(missing, Err(AxError::BadFileDescriptor)));
        assert_eq!(lookups.get(), 1);

        let non_socket = description(Arc::new(NonSocket), 0);
        let lookups = Cell::new(0);
        let error = PinnedSocketDescription::from_lookup(|| {
            lookups.set(lookups.get() + 1);
            Ok(non_socket)
        });
        assert!(matches!(error, Err(AxError::NotASocket)));
        assert_eq!(lookups.get(), 1);

        let path_only = description(Arc::new(NonSocket), O_PATH);
        let lookups = Cell::new(0);
        let error = PinnedSocketDescription::from_lookup(|| {
            lookups.set(lookups.get() + 1);
            Ok(path_only)
        });
        assert!(matches!(error, Err(AxError::BadFileDescriptor)));
        assert_eq!(lookups.get(), 1);
    }

    #[test]
    fn close_and_reuse_after_lookup_cannot_redirect_backend_classification() {
        let _context = packet_test_context();
        let [original, _netlink, _packet, replacement] = socket_descriptions();
        let slot = RefCell::new(original.clone());
        let lookups = Cell::new(0);

        let pinned = PinnedSocketDescription::from_lookup(|| {
            lookups.set(lookups.get() + 1);
            let selected = slot.borrow().clone();
            slot.replace(replacement);
            Ok(selected)
        })
        .unwrap();

        assert_eq!(lookups.get(), 1);
        assert_eq!(pinned.backend(), Ok(SocketBackendKind::Network));
        assert!(Arc::ptr_eq(&pinned.description, &original));
        assert!(!Arc::ptr_eq(&pinned.description, &slot.borrow()));
    }

    #[test]
    fn deferred_connect_classification_uses_the_same_pinned_description() {
        let non_socket = description(Arc::new(NonSocket), 0);
        let lookups = Cell::new(0);
        let pinned = PinnedSocketDescription::pin_with(|| {
            lookups.set(lookups.get() + 1);
            Ok(non_socket)
        })
        .unwrap();

        assert_eq!(lookups.get(), 1);
        assert_eq!(pinned.backend(), Err(AxError::NotASocket));
        assert!(matches!(pinned.network(), Err(AxError::NotASocket)));
        assert_eq!(lookups.get(), 1);
    }
}
