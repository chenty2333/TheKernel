//! Per-real-UID accounting for one IPC resource in one namespace.
//!
//! SHM_LOCK and POSIX mqueues use separate ledgers and limits. The kernel
//! serializes each ledger independently and retains it in the charged object,
//! not through a reference to the namespace that owns the object.

use hashbrown::HashMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChargeError {
    Limit,
    Overflow,
    NoMemory,
}

/// An inconsistent refund must not erase another object's reservation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RefundError;

#[derive(Default)]
pub struct UserLedger {
    bytes: HashMap<u32, u64>,
}

impl UserLedger {
    /// Check arithmetic before the limit and reserve storage before publishing
    /// a new UID. Linux's RLIM_INFINITY is u64::MAX on x86_64.
    pub fn try_charge(&mut self, uid: u32, bytes: u64, limit: u64) -> Result<(), ChargeError> {
        let current = self.bytes.get_mut(&uid);
        let next = current
            .as_deref()
            .copied()
            .unwrap_or(0)
            .checked_add(bytes)
            .ok_or(ChargeError::Overflow)?;
        if next > limit {
            return Err(ChargeError::Limit);
        }
        if let Some(balance) = current {
            *balance = next;
        } else if next != 0 {
            self.bytes
                .try_reserve(1)
                .map_err(|_| ChargeError::NoMemory)?;
            self.bytes.insert(uid, next);
        }
        Ok(())
    }

    /// A final refund removes the UID without allocating. Missing accounts
    /// and underflow leave all balances intact.
    pub fn refund(&mut self, uid: u32, bytes: u64) -> Result<(), RefundError> {
        if bytes == 0 {
            return Ok(());
        }
        let balance = self.bytes.get_mut(&uid).ok_or(RefundError)?;
        *balance = balance.checked_sub(bytes).ok_or(RefundError)?;
        if *balance == 0 {
            self.bytes.remove(&uid);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_local_to_the_user_and_resource() {
        let mut locks = UserLedger::default();
        let mut queues = UserLedger::default();
        locks.try_charge(1, 4096, 4096).unwrap();
        queues.try_charge(1, 600, 1000).unwrap();
        queues.try_charge(1, 400, 1000).unwrap();
        queues.try_charge(2, 1000, 1000).unwrap();
        assert_eq!(queues.try_charge(1, 1, 1000), Err(ChargeError::Limit));
        queues.refund(1, 600).unwrap();
        queues.try_charge(1, 600, 1000).unwrap();
        assert_eq!(locks.try_charge(1, 1, 4096), Err(ChargeError::Limit));
        queues.refund(1, 1000).unwrap();
        assert_eq!(queues.bytes.len(), 1);
        queues.refund(2, 1000).unwrap();
        assert!(queues.bytes.is_empty());
    }

    #[test]
    fn invalid_updates_never_lose_a_live_charge() {
        let mut ledger = UserLedger::default();
        assert_eq!(ledger.try_charge(1, 1, 0), Err(ChargeError::Limit));
        ledger.try_charge(1, 0, 0).unwrap();
        ledger.refund(1, 0).unwrap();
        assert!(ledger.bytes.is_empty());
        ledger.try_charge(1, u64::MAX, u64::MAX).unwrap();
        assert_eq!(
            ledger.try_charge(1, 1, u64::MAX),
            Err(ChargeError::Overflow)
        );
        ledger.refund(1, u64::MAX - 1).unwrap();
        assert_eq!(ledger.refund(1, 2), Err(RefundError));
        assert_eq!(ledger.refund(2, 1), Err(RefundError));
        ledger.refund(1, 1).unwrap();
        assert_eq!(ledger.refund(1, 1), Err(RefundError));
        assert!(ledger.bytes.is_empty());
    }
}
