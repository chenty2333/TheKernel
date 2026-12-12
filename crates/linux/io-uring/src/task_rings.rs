//! Per-task ring bindings (Linux io_uring/tctx.c), not a ring's fixed files.
//! The adapter serializes access and owns the usercopy boundary.

use crate::{IORING_MAX_RING_FDS, IoUringError};

/// A validated index, including an assigned automatic placement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RingIndex(usize);

impl RingIndex {
    fn new(raw: u32) -> Result<Self, IoUringError> {
        if (raw as usize) < IORING_MAX_RING_FDS {
            Ok(Self(raw as usize))
        } else {
            Err(IoUringError::InvalidRegistration)
        }
    }
}

/// One copied io_uring_rsrc_update. Validate explicit placement *before*
/// resolving the descriptor, then check occupancy *after* resolution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RingFdUpdate {
    requested: Option<RingIndex>,
    data: u64,
}

impl RingFdUpdate {
    /// Decode the reserved word and the sole automatic-placement sentinel.
    pub fn decode(bytes: [u8; 16]) -> Result<Self, IoUringError> {
        if bytes[4..8] != [0; 4] {
            return Err(IoUringError::InvalidRegistration);
        }
        let requested = match u32::from_le_bytes(bytes[..4].try_into().unwrap()) {
            u32::MAX => None,
            index => Some(RingIndex::new(index)?),
        };
        Ok(Self {
            requested,
            data: u64::from_le_bytes(bytes[8..].try_into().unwrap()),
        })
    }

    /// Linux passes data to an int fd parameter, ignoring high bits.
    pub fn fd(self) -> i32 {
        self.data as i32
    }

    /// Removal requires an exact index and zero data.
    pub fn removal(self) -> Result<RingIndex, IoUringError> {
        if self.data != 0 {
            return Err(IoUringError::InvalidRegistration);
        }
        self.requested.ok_or(IoUringError::InvalidRegistration)
    }

    /// Linux copies the entire updated record back, not only its first word.
    pub fn assigned(self, index: RingIndex) -> [u8; 16] {
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&(index.0 as u32).to_le_bytes());
        bytes[8..].copy_from_slice(&self.data.to_le_bytes());
        bytes
    }
}

/// All slots exist as soon as the task acquires its io_uring context.
/// An empty table is distinct from a task which has never acquired one.
pub struct RegisteredRings<H> {
    slots: [Option<H>; IORING_MAX_RING_FDS],
}

impl<H> Default for RegisteredRings<H> {
    fn default() -> Self {
        Self {
            slots: [const { None }; IORING_MAX_RING_FDS],
        }
    }
}

impl<H> RegisteredRings<H> {
    /// A missing context or invalid index is EINVAL. An in-range empty
    /// binding in an existing context is EBADF, even above the last use.
    pub fn lookup(context: Option<&Self>, raw: i32) -> Result<&H, IoUringError> {
        let table = context.ok_or(IoUringError::InvalidRegistration)?;
        let index = RingIndex::new(raw as u32)?;
        table.slots[index.0]
            .as_ref()
            .ok_or(IoUringError::FileSlotEmpty)
    }

    /// Return the rejected owner on EBUSY for release outside the task lock.
    pub fn install(&mut self, update: RingFdUpdate, owner: H) -> Result<RingIndex, H> {
        let index = match update.requested {
            Some(index) if self.slots[index.0].is_none() => index,
            Some(_) => return Err(owner),
            None => match self.slots.iter().position(Option::is_none) {
                Some(index) => RingIndex(index),
                None => return Err(owner),
            },
        };
        self.slots[index.0] = Some(owner);
        Ok(index)
    }

    /// Used for both unregister and rollback of the current copyout.
    pub fn remove(&mut self, index: RingIndex) -> Option<H> {
        self.slots[index.0].take()
    }
}

/// Apply a count already admitted by RegistrationRequest, stopping on the
/// first fault or rejected record. A completed prefix outranks that error.
pub fn update_ring_fds<E>(
    count: u32,
    mut update: impl FnMut(usize) -> Result<(), E>,
) -> Result<usize, E> {
    for item in 0..count as usize {
        if let Err(error) = update(item) {
            return if item == 0 { Err(error) } else { Ok(item) };
        }
    }
    Ok(count as usize)
}

#[cfg(test)]
mod tests {
    use alloc::sync::Arc;

    use super::*;

    fn update(offset: u32, data: u64) -> [u8; 16] {
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&offset.to_le_bytes());
        bytes[8..].copy_from_slice(&data.to_le_bytes());
        bytes
    }

    #[test]
    fn missing_context_empty_slot_and_invalid_indices_are_distinct() {
        let table = RegisteredRings::<u8>::default();
        assert_eq!(
            RegisteredRings::<u8>::lookup(None, 0),
            Err(IoUringError::InvalidRegistration)
        );
        for index in [-1, 16] {
            assert_eq!(
                RegisteredRings::lookup(Some(&table), index),
                Err(IoUringError::InvalidRegistration)
            );
        }
        for index in [0, 15] {
            assert_eq!(
                RegisteredRings::lookup(Some(&table), index),
                Err(IoUringError::FileSlotEmpty)
            );
        }
    }

    #[test]
    fn sparse_then_automatic_placement_retains_exact_owners() {
        let mut table = RegisteredRings::default();
        let original = Arc::new(7);
        let sparse = RingFdUpdate::decode(update(15, 7)).unwrap();
        let last = table.install(sparse, original.clone()).unwrap();
        let replacement = Arc::new(7);
        let rejected = table.install(sparse, replacement.clone()).unwrap_err();
        assert!(Arc::ptr_eq(&replacement, &rejected));
        let auto = RingFdUpdate::decode(update(u32::MAX, 0x1234_5678_0000_0007)).unwrap();
        assert_eq!(auto.fd(), 7);
        for index in 0..15 {
            let slot = table.install(auto, replacement.clone()).unwrap();
            assert_eq!(auto.assigned(slot), update(index, 0x1234_5678_0000_0007));
        }
        assert!(table.install(auto, replacement.clone()).is_err());
        let retained = RegisteredRings::lookup(Some(&table), 15).unwrap().clone();
        assert!(Arc::ptr_eq(&retained, &original));
        drop(table.remove(last));
        assert!(table.remove(last).is_none());
        assert_eq!(table.install(auto, replacement.clone()).unwrap(), last);
        drop(table);
        assert_eq!(Arc::strong_count(&original), 2);
        assert_eq!(Arc::strong_count(&replacement), 2);
    }

    #[test]
    fn malformed_updates_never_address_a_slot() {
        let mut reserved = update(0, 0);
        reserved[7] = 1;
        assert!(RingFdUpdate::decode(reserved).is_err());
        assert!(RingFdUpdate::decode(update(16, 0)).is_err());
        for bytes in [update(u32::MAX, 0), update(0, 1 << 32)] {
            assert!(RingFdUpdate::decode(bytes).unwrap().removal().is_err());
        }
        assert_eq!(
            RingFdUpdate::decode(update(15, 0)).unwrap().removal(),
            Ok(RingIndex(15))
        );
    }

    #[test]
    fn failed_copyout_retracts_only_its_own_slot_and_reports_prefix() {
        for fault in 0..3 {
            let mut table = RegisteredRings::default();
            let auto = RingFdUpdate::decode(update(u32::MAX, 4)).unwrap();
            let result = update_ring_fds(3, |index| {
                let assigned = table.install(auto, index).unwrap();
                if index == fault {
                    assert_eq!(table.remove(assigned), Some(index));
                    return Err("fault");
                }
                Ok(())
            });
            assert_eq!(result, if fault == 0 { Err("fault") } else { Ok(fault) });
            assert_eq!(table.install(auto, 9), Ok(RingIndex(fault)));
            for index in 0..fault {
                assert_eq!(
                    RegisteredRings::lookup(Some(&table), index as i32),
                    Ok(&index)
                );
            }
        }
    }
}
