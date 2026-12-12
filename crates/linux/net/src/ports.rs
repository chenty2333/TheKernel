//! Netlink port IDs are unique within a (network namespace, protocol) pair.
//! The caller serializes the table with the same lock for allocation and
//! release. Namespace identity is the allocation, not its contents or PID.

use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::num::NonZeroU32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetlinkPortRequest {
    Explicit(NonZeroU32),
    /// Prefer the caller's TGID; zero requests a generated ID.
    Automatic(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetlinkPortError {
    AddressInUse,
    NoMemory,
}

/// Retained by the socket, not by each fd referring to it.
#[derive(Debug)]
#[must_use = "keep the binding until final socket release"]
pub struct NetlinkPort {
    id: NonZeroU32,
    socket_inode: u64,
}

impl NetlinkPort {
    pub fn id(&self) -> u32 {
        self.id.get()
    }

    /// Only a bind naming the current ID can update group subscriptions.
    pub fn accepts_rebind(&self, request: NetlinkPortRequest) -> bool {
        request == NetlinkPortRequest::Explicit(self.id)
    }
}

struct Binding<N> {
    namespace: Weak<N>,
    protocol: u32,
    id: NonZeroU32,
    socket_inode: u64,
}

pub struct NetlinkPortTable<N> {
    bindings: Vec<Binding<N>>,
    next_id: u32,
}

impl<N> Default for NetlinkPortTable<N> {
    fn default() -> Self {
        Self {
            bindings: Vec::new(),
            next_id: 1,
        }
    }
}

impl<N> NetlinkPortTable<N> {
    /// Call only for an unbound socket after the group hooks have succeeded.
    /// On success the ID is occupied; no further allocation is needed to
    /// install the returned binding in the socket.
    pub fn reserve(
        &mut self,
        namespace: &Arc<N>,
        protocol: u32,
        socket_inode: u64,
        request: NetlinkPortRequest,
    ) -> Result<NetlinkPort, NetlinkPortError> {
        self.bindings
            .retain(|entry| entry.namespace.strong_count() != 0);
        let namespace = Arc::downgrade(namespace);
        let available = |id: &NonZeroU32| {
            !self.bindings.iter().any(|entry| {
                entry.protocol == protocol && entry.id == *id && entry.namespace.ptr_eq(&namespace)
            })
        };
        let id = match request {
            NetlinkPortRequest::Explicit(id) if available(&id) => id,
            NetlinkPortRequest::Explicit(_) => return Err(NetlinkPortError::AddressInUse),
            NetlinkPortRequest::Automatic(preferred) => {
                if let Some(id) = NonZeroU32::new(preferred).filter(available) {
                    id
                } else {
                    // The table lock also serializes the global fallback cursor.
                    (0..u32::MAX)
                        .find_map(|_| {
                            let candidate = self.next_id;
                            self.next_id = self.next_id.wrapping_add(1);
                            NonZeroU32::new(candidate).filter(available)
                        })
                        .ok_or(NetlinkPortError::AddressInUse)?
                }
            }
        };
        self.bindings
            .try_reserve(1)
            .map_err(|_| NetlinkPortError::NoMemory)?;
        self.bindings.push(Binding {
            namespace,
            protocol,
            id,
            socket_inode,
        });
        Ok(NetlinkPort { id, socket_inode })
    }

    /// Consume the final socket's binding. Other namespaces and protocols
    /// can have the very same numeric ID.
    pub fn release(&mut self, port: NetlinkPort) {
        self.bindings
            .retain(|entry| entry.socket_inode != port.socket_inode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn explicit(id: u32) -> NetlinkPortRequest {
        NetlinkPortRequest::Explicit(NonZeroU32::new(id).unwrap())
    }

    #[test]
    fn collision_and_final_release_are_scoped_to_the_owner() {
        let mut ports = NetlinkPortTable::default();
        let ns = Arc::new(());
        let other = Arc::new(());
        let owner = ports.reserve(&ns, 0, 1, explicit(42)).unwrap();
        let peer = ports.reserve(&other, 0, 2, explicit(42)).unwrap();
        let different_protocol = ports.reserve(&ns, 2, 3, explicit(42)).unwrap();
        assert!(owner.accepts_rebind(explicit(42)));
        assert!(!owner.accepts_rebind(explicit(43)));
        assert!(!owner.accepts_rebind(NetlinkPortRequest::Automatic(42)));
        assert_eq!(
            ports.reserve(&ns.clone(), 0, 4, explicit(42)).unwrap_err(),
            NetlinkPortError::AddressInUse
        );
        ports.release(owner);
        let replacement = ports.reserve(&ns, 0, 4, explicit(42)).unwrap();
        for (namespace, protocol) in [(&other, 0), (&ns, 2)] {
            assert_eq!(
                ports
                    .reserve(namespace, protocol, 5, explicit(42))
                    .unwrap_err(),
                NetlinkPortError::AddressInUse
            );
        }
        ports.release(replacement);
        ports.release(peer);
        ports.release(different_protocol);
        assert!(ports.bindings.is_empty());
    }

    #[test]
    fn autobind_prefers_tgid_then_skips_zero_and_collisions_across_wrap() {
        let mut ports = NetlinkPortTable {
            next_id: u32::MAX,
            ..Default::default()
        };
        let ns = Arc::new(());
        let mut bind = |inode, preferred| {
            ports
                .reserve(&ns, 0, inode, NetlinkPortRequest::Automatic(preferred))
                .unwrap()
        };
        let a = bind(1, 1);
        let b = bind(2, 1);
        let c = bind(3, 0);
        assert_eq!([a.id(), b.id(), c.id()], [1, u32::MAX, 2]);
        ports.release(a);
        ports.release(b);
        ports.release(c);
    }

    #[test]
    fn table_does_not_pin_dead_namespaces() {
        let mut ports = NetlinkPortTable::default();
        let ns = Arc::new(());
        let weak = Arc::downgrade(&ns);
        let stale = ports.reserve(&ns, 0, 1, explicit(9)).unwrap();
        drop(ns);
        assert!(weak.upgrade().is_none());
        let new_ns = Arc::new(());
        let new = ports.reserve(&new_ns, 0, 2, explicit(9)).unwrap();
        assert_eq!(ports.bindings.len(), 1);
        ports.release(stale);
        assert_eq!(
            ports.reserve(&new_ns, 0, 3, explicit(9)).unwrap_err(),
            NetlinkPortError::AddressInUse
        );
        ports.release(new);
    }
}
