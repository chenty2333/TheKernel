//! Netlink port IDs are unique within a (network namespace, protocol) pair.
//! The caller serializes the table with the same lock for allocation and
//! release. Namespace identity is the allocation, not its contents or PID.

use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::{
    num::NonZeroU32,
    sync::atomic::{AtomicU64, Ordering},
};

// A reservation must remain distinguishable across tables and after stale
// namespace cleanup, even if the adapter reuses a socket inode or port ID.
// Allocate an identity only on successful bind, never on lookup or delivery.
static NEXT_RESERVATION: AtomicU64 = AtomicU64::new(1);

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
    reservation: u64,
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
    reservation: u64,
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
        let reservation = NEXT_RESERVATION
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .map_err(|_| NetlinkPortError::NoMemory)?;
        self.bindings.push(Binding {
            namespace,
            protocol,
            id,
            reservation,
        });
        Ok(NetlinkPort { id, reservation })
    }

    /// Return the token unchanged if it belongs to a different table or
    /// namespace cleanup has already retired its reservation.
    pub fn release(&mut self, port: NetlinkPort) -> Result<(), NetlinkPort> {
        let Some(index) = self
            .bindings
            .iter()
            .position(|entry| entry.reservation == port.reservation)
        else {
            return Err(port);
        };
        self.bindings.swap_remove(index);
        Ok(())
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
        let owner = ports.reserve(&ns, 0, explicit(42)).unwrap();
        let peer = ports.reserve(&other, 0, explicit(42)).unwrap();
        let different_protocol = ports.reserve(&ns, 2, explicit(42)).unwrap();
        assert!(owner.accepts_rebind(explicit(42)));
        assert!(!owner.accepts_rebind(explicit(43)));
        assert!(!owner.accepts_rebind(NetlinkPortRequest::Automatic(42)));
        assert_eq!(
            ports.reserve(&ns.clone(), 0, explicit(42)).unwrap_err(),
            NetlinkPortError::AddressInUse
        );
        ports.release(owner).unwrap();
        let replacement = ports.reserve(&ns, 0, explicit(42)).unwrap();
        for (namespace, protocol) in [(&other, 0), (&ns, 2)] {
            assert_eq!(
                ports
                    .reserve(namespace, protocol, explicit(42))
                    .unwrap_err(),
                NetlinkPortError::AddressInUse
            );
        }
        ports.release(replacement).unwrap();
        ports.release(peer).unwrap();
        ports.release(different_protocol).unwrap();
        assert!(ports.bindings.is_empty());
    }

    #[test]
    fn autobind_prefers_tgid_then_skips_zero_and_collisions_across_wrap() {
        let mut ports = NetlinkPortTable {
            next_id: u32::MAX,
            ..Default::default()
        };
        let ns = Arc::new(());
        let mut bind = |preferred| {
            ports
                .reserve(&ns, 0, NetlinkPortRequest::Automatic(preferred))
                .unwrap()
        };
        let a = bind(1);
        let b = bind(1);
        let c = bind(0);
        assert_eq!([a.id(), b.id(), c.id()], [1, u32::MAX, 2]);
        ports.release(a).unwrap();
        ports.release(b).unwrap();
        ports.release(c).unwrap();
    }

    #[test]
    fn foreign_table_cannot_consume_binding_even_for_the_same_address() {
        let mut owner = NetlinkPortTable::default();
        let mut other = NetlinkPortTable::default();
        let ns = Arc::new(());
        let a = owner.reserve(&ns, 0, explicit(7)).unwrap();
        let b = other.reserve(&ns, 0, explicit(7)).unwrap();
        let a = other.release(a).unwrap_err();
        for table in [&mut owner, &mut other] {
            assert_eq!(
                table.reserve(&ns, 0, explicit(7)).unwrap_err(),
                NetlinkPortError::AddressInUse
            );
        }
        owner.release(a).unwrap();
        other.release(b).unwrap();
    }

    #[test]
    fn table_does_not_pin_dead_namespaces() {
        let mut ports = NetlinkPortTable::default();
        let ns = Arc::new(());
        let weak = Arc::downgrade(&ns);
        let stale = ports.reserve(&ns, 0, explicit(9)).unwrap();
        drop(ns);
        assert!(weak.upgrade().is_none());
        let new_ns = Arc::new(());
        let new = ports.reserve(&new_ns, 0, explicit(9)).unwrap();
        assert_eq!(ports.bindings.len(), 1);
        assert!(ports.release(stale).is_err());
        assert_eq!(
            ports.reserve(&new_ns, 0, explicit(9)).unwrap_err(),
            NetlinkPortError::AddressInUse
        );
        ports.release(new).unwrap();
    }
}
