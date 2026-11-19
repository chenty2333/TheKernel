//! Owns retained NFS transport and rpc_pipefs registrations for published
//! and detached mount instances. Namespace clone/detach and the mount FD
//! adapters share this state; none of it depends on syscall entry.
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicU64, Ordering};

use axerrno::{AxError, AxResult, LinuxError};
use axfs::NfsMountOptions;
use axfs_ng_vfs::FsNameBuf;
use axsync::Mutex;

use crate::{nfs_transport::NfsSocketTransport, pseudofs::rpc_pipefs};

// Recovery replaces NfsMount's active transport.  Keep the original typed
// transport alive as the mount-registration lifetime token so an fsopen FD
// closing after recovery cannot prune the rpc_pipefs client through a stale
// Weak reference.
struct NfsMountRegistration {
    mount_id: u64,
    transport: Arc<NfsSocketTransport>,
    options: NfsMountOptions,
    client: FsNameBuf,
}

static NFS_MOUNT_TRANSPORTS: Mutex<Vec<NfsMountRegistration>> = Mutex::new(Vec::new());
/// NFS registrations are namespace-mount-instance state.  Keep a removal
/// reservation while a cross-namespace unmount is prepared so two receipts
/// cannot both retire the same rpc_pipefs client.
static NFS_PENDING_MOUNT_REMOVALS: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static NEXT_NFS_TEARDOWN_RECEIPT: AtomicU64 = AtomicU64::new(1);

/// Allocate the rpc_pipefs client and publish its retained transport together.
pub(crate) fn register_nfs_mount(
    mount_id: u64,
    transport: Option<&Arc<NfsSocketTransport>>,
    options: &NfsMountOptions,
) -> AxResult<()> {
    // Mount checks the availability of the client before reporting a missing
    // transport. Roll back that client on either kind of setup failure.
    let client = rpc_pipefs::register_nfs_client()?;
    let publish = || {
        let transport = transport.ok_or(AxError::Io)?;
        let registration_client = client.clone();
        let mut mounts = NFS_MOUNT_TRANSPORTS.lock();
        mounts.try_reserve(1).map_err(|_| AxError::NoMemory)?;
        mounts.push(NfsMountRegistration {
            mount_id,
            transport: transport.clone(),
            options: options.clone(),
            client: registration_client,
        });
        Ok(())
    };
    let result = publish();
    if result.is_err() {
        rpc_pipefs::unregister_nfs_client(client.as_name());
    }
    result
}

pub(crate) fn nfs_mount_transport(
    mount_id: u64,
) -> Option<(Arc<NfsSocketTransport>, NfsMountOptions)> {
    let mounts = NFS_MOUNT_TRANSPORTS.lock();
    mounts
        .iter()
        .find(|entry| entry.mount_id == mount_id)
        .map(|entry| (entry.transport.clone(), entry.options.clone()))
}
pub(crate) fn clone_nfs_mount_registration(source_id: u64, clone_id: u64) -> AxResult<()> {
    let (transport, options) = nfs_mount_transport(source_id).ok_or(LinuxError::ENODEV)?;
    register_nfs_mount(clone_id, Some(&transport), &options)
}

pub(crate) fn unregister_nfs_mount(mount_id: u64) {
    let mut mounts = NFS_MOUNT_TRANSPORTS.lock();
    // A propagation receipt owns this exact mount registration until its VFS
    // and namespace commits agree.  Do not let an unrelated rollback consume
    // the client in the middle of that receipt.
    if NFS_PENDING_MOUNT_REMOVALS
        .lock()
        .iter()
        .any(|(_, pending_id)| *pending_id == mount_id)
    {
        return;
    }
    if let Some(index) = mounts.iter().position(|entry| entry.mount_id == mount_id) {
        let NfsMountRegistration {
            transport, client, ..
        } = mounts.remove(index);
        rpc_pipefs::unregister_nfs_client(client.as_name());
        if !mounts
            .iter()
            .any(|entry| Arc::ptr_eq(&entry.transport, &transport))
        {
            transport.shutdown();
        }
    }
}

/// Reserves the registrations for a VFS detach and keeps the transports
/// alive until it is committed. An aborted detach only removes the reservation,
/// not the underlying NFS registrations.
pub(crate) struct PreparedNfsMountTeardown {
    receipt_id: u64,
    mount_ids: Vec<u64>,
    clients: Vec<FsNameBuf>,
    // A registration is not a provider lifetime token.  Keep the transport
    // alive across VFS detach and rpc_pipefs retirement.
    _transports: Vec<Arc<NfsSocketTransport>>,
    active: bool,
}

impl PreparedNfsMountTeardown {
    pub(crate) fn commit(mut self) {
        let mut mounts = NFS_MOUNT_TRANSPORTS.lock();
        let mut retired = Vec::new();
        let mut index = 0;
        while index < mounts.len() {
            if self.mount_ids.contains(&mounts[index].mount_id) {
                retired.push(mounts.remove(index).transport);
            } else {
                index += 1;
            }
        }
        let mut pending = NFS_PENDING_MOUNT_REMOVALS.lock();
        pending.retain(|(receipt, _)| *receipt != self.receipt_id);
        drop(pending);
        for client in &self.clients {
            rpc_pipefs::unregister_nfs_client(client.as_name());
        }
        for transport in retired {
            if !mounts
                .iter()
                .any(|entry| Arc::ptr_eq(&entry.transport, &transport))
            {
                transport.shutdown();
            }
        }
        drop(mounts);
        self.active = false;
    }
}

impl Drop for PreparedNfsMountTeardown {
    fn drop(&mut self) {
        if self.active {
            NFS_PENDING_MOUNT_REMOVALS
                .lock()
                .retain(|(receipt, _)| *receipt != self.receipt_id);
        }
    }
}

pub(crate) fn prepare_nfs_mount_teardown(
    mount_ids: Vec<u64>,
) -> AxResult<PreparedNfsMountTeardown> {
    let receipt_id = NEXT_NFS_TEARDOWN_RECEIPT
        .fetch_add(1, Ordering::Relaxed)
        .max(1);
    let mounts = NFS_MOUNT_TRANSPORTS.lock();
    let mut pending = NFS_PENDING_MOUNT_REMOVALS.lock();
    pending
        .try_reserve(mount_ids.len())
        .map_err(|_| AxError::NoMemory)?;
    let mut clients = Vec::new();
    clients
        .try_reserve(mount_ids.len())
        .map_err(|_| AxError::NoMemory)?;
    let mut transports = Vec::new();
    transports
        .try_reserve(mount_ids.len())
        .map_err(|_| AxError::NoMemory)?;
    for mount_id in &mount_ids {
        if pending.iter().any(|(_, pending_id)| pending_id == mount_id) {
            return Err(AxError::ResourceBusy);
        }
        let entry = mounts
            .iter()
            .find(|entry| entry.mount_id == *mount_id)
            .ok_or(AxError::NotFound)?;
        clients.push(entry.client.clone());
        transports.push(entry.transport.clone());
    }
    pending.extend(
        mount_ids
            .iter()
            .copied()
            .map(|mount_id| (receipt_id, mount_id)),
    );
    Ok(PreparedNfsMountTeardown {
        receipt_id,
        mount_ids,
        clients,
        _transports: transports,
        active: true,
    })
}
