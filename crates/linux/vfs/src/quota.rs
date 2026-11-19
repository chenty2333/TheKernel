//! Admission and reconciliation over explicit VFS quota account snapshots.

/// Limits, usage, and deadlines for one owner. Storage units are bytes and
/// inode counts, independent of any on-disk or syscall format.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QuotaRecord {
    /// Hard storage limit in bytes, or zero for unlimited.
    pub bhardlimit: u64,
    /// Soft storage limit in bytes, or zero for unlimited.
    pub bsoftlimit: u64,
    /// Accounted storage in bytes.
    pub curspace: u64,
    /// Hard inode limit, or zero for unlimited.
    pub ihardlimit: u64,
    /// Soft inode limit, or zero for unlimited.
    pub isoftlimit: u64,
    /// Accounted inode count.
    pub curinodes: u64,
    /// Storage grace deadline in wall-clock seconds, or zero when not armed.
    pub btime: u64,
    /// Inode grace deadline in wall-clock seconds, or zero when not armed.
    pub itime: u64,
}

/// Owner records in user, group, project order. An absent slot is disabled;
/// for an enabled owner without a stored record, supply a default record.
pub type QuotaRecords = [Option<QuotaRecord>; 3];

/// Grace periods in seconds for an enabled quota class.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QuotaGrace {
    /// Grace period for exceeding the soft byte limit.
    pub bytes: u64,
    /// Grace period for exceeding the soft inode limit.
    pub inodes: u64,
}

/// Signed usage change, wide enough to represent any difference of two
/// unsigned counters and detect overflow before it reaches a record.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QuotaDelta {
    /// Storage change in bytes.
    pub bytes: i128,
    /// Change in the number of inodes.
    pub inodes: i128,
}

impl QuotaDelta {
    /// Construct a signed accounting change from bytes and inode counts.
    pub const fn new(bytes: i128, inodes: i128) -> Self {
        Self { bytes, inodes }
    }
}

/// Failure to account for a quota change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuotaAccountingError {
    /// A hard limit or expired soft limit would be exceeded (`EDQUOT`).
    LimitExceeded,
    /// Resulting usage would exceed the counter's representable range.
    Overflow,
    /// The change would release more usage than is accounted for.
    Underflow,
}

/// The change already applied to the caller's records by admission.
///
/// The caller serializes each update, using the same owner slots at
/// settlement and rollback, passing current counters rather than the earlier
/// snapshots if other updates intervened. After publishing the backend
/// mutation, the caller keeps the counters (optionally settling the byte count)
/// by discarding this token. On failure the caller explicitly rolls it back.
#[derive(Debug)]
pub struct QuotaReservation {
    delta: QuotaDelta,
    // A provisional refund can clear a deadline that must be restored if
    // backend publication fails and rollback takes the owner over soft again.
    previous_deadlines: [[u64; 2]; 3],
}

impl QuotaReservation {
    /// Apply a tentative charge or refund atomically across enabled owners.
    /// `grace` follows the same order as `records`; `now` is in wall-clock
    /// seconds. Counters and deadlines are unchanged if any owner rejects it.
    pub fn reserve(
        records: &mut QuotaRecords,
        grace: [QuotaGrace; 3],
        delta: QuotaDelta,
        now: u64,
    ) -> Result<Self, QuotaAccountingError> {
        let mut previous_deadlines = [[0; 2]; 3];
        update_records(records, |kind, record| {
            previous_deadlines[kind] = [record.btime, record.itime];
            admit(record, delta, grace[kind], now)
        })?;
        Ok(Self {
            delta,
            previous_deadlines,
        })
    }

    /// Undo the reservation against current counters, without rechecking
    /// admission. No records change if any counter cannot be reversed.
    pub fn rollback(self, records: &mut QuotaRecords) -> Result<(), QuotaAccountingError> {
        update_records(records, |kind, record| {
            record.curspace =
                checked_count(i128::from(record.curspace).checked_sub(self.delta.bytes))?;
            record.curinodes =
                checked_count(i128::from(record.curinodes).checked_sub(self.delta.inodes))?;
            reconcile_deadlines(record, self.previous_deadlines[kind]);
            Ok(())
        })
    }

    /// Apply the difference between the reserved byte change and the signed
    /// byte change actually observed in the backend. An overage needs fresh
    /// admission; returning unused reservation does not. If settlement
    /// fails, the records still contain the original reservation. On
    /// success, the token represents the resulting charge.
    pub fn settle_space(
        &mut self,
        records: &mut QuotaRecords,
        grace: [QuotaGrace; 3],
        actual_bytes: i128,
        now: u64,
    ) -> Result<(), QuotaAccountingError> {
        let adjustment = actual_bytes
            .checked_sub(self.delta.bytes)
            .ok_or(QuotaAccountingError::Overflow)?;
        if adjustment == 0 {
            return Ok(());
        }
        update_records(records, |kind, record| {
            if adjustment > 0 {
                admit(record, QuotaDelta::new(adjustment, 0), grace[kind], now)
            } else {
                record.curspace =
                    checked_count(i128::from(record.curspace).checked_add(adjustment))?;
                record.btime =
                    reconciled_deadline(record.curspace, record.bsoftlimit, record.btime, 0);
                Ok(())
            }
        })?;
        self.delta.bytes = actual_bytes;
        Ok(())
    }
}

fn update_records(
    records: &mut QuotaRecords,
    mut update: impl FnMut(usize, &mut QuotaRecord) -> Result<(), QuotaAccountingError>,
) -> Result<(), QuotaAccountingError> {
    let mut next = *records;
    for (kind, record) in next.iter_mut().enumerate() {
        if let Some(record) = record {
            update(kind, record)?;
        }
    }
    *records = next;
    Ok(())
}

fn checked_count(next: Option<i128>) -> Result<u64, QuotaAccountingError> {
    let next = next.ok_or(QuotaAccountingError::Overflow)?;
    if next < 0 {
        return Err(QuotaAccountingError::Underflow);
    }
    u64::try_from(next).map_err(|_| QuotaAccountingError::Overflow)
}

fn admit(
    record: &mut QuotaRecord,
    delta: QuotaDelta,
    grace: QuotaGrace,
    now: u64,
) -> Result<(), QuotaAccountingError> {
    let space = checked_count(i128::from(record.curspace).checked_add(delta.bytes))?;
    let inodes = checked_count(i128::from(record.curinodes).checked_add(delta.inodes))?;
    record.btime = check_limit(
        space,
        record.bhardlimit,
        record.bsoftlimit,
        record.btime,
        grace.bytes,
        now,
    )?;
    record.itime = check_limit(
        inodes,
        record.ihardlimit,
        record.isoftlimit,
        record.itime,
        grace.inodes,
        now,
    )?;
    record.curspace = space;
    record.curinodes = inodes;
    Ok(())
}

fn check_limit(
    usage: u64,
    hard: u64,
    soft: u64,
    deadline: u64,
    grace: u64,
    now: u64,
) -> Result<u64, QuotaAccountingError> {
    if hard != 0 && usage > hard {
        return Err(QuotaAccountingError::LimitExceeded);
    }
    if soft == 0 || usage <= soft {
        return Ok(0);
    }
    if deadline == 0 {
        return Ok(now.saturating_add(grace));
    }
    if now >= deadline {
        return Err(QuotaAccountingError::LimitExceeded);
    }
    Ok(deadline)
}

fn reconciled_deadline(usage: u64, soft: u64, deadline: u64, cleared: u64) -> u64 {
    if soft == 0 || usage <= soft {
        0
    } else if deadline != 0 {
        deadline
    } else {
        cleared
    }
}

fn reconcile_deadlines(record: &mut QuotaRecord, [bytes, inodes]: [u64; 2]) {
    record.btime = reconciled_deadline(record.curspace, record.bsoftlimit, record.btime, bytes);
    record.itime = reconciled_deadline(record.curinodes, record.isoftlimit, record.itime, inodes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_owner_rejection_does_not_charge_an_earlier_owner_or_arm_grace() {
        let original = [
            Some(QuotaRecord {
                bsoftlimit: 50,
                curspace: 40,
                ..Default::default()
            }),
            None,
            Some(QuotaRecord {
                ihardlimit: 2,
                curinodes: 2,
                ..Default::default()
            }),
        ];
        let mut records = original;

        assert!(matches!(
            QuotaReservation::reserve(
                &mut records,
                [QuotaGrace {
                    bytes: 20,
                    inodes: 0
                }; 3],
                QuotaDelta::new(20, 1),
                100,
            ),
            Err(QuotaAccountingError::LimitExceeded)
        ));
        assert_eq!(records, original);
    }

    #[test]
    fn counter_overflow_or_underflow_leaves_the_records_unchanged() {
        let original = [
            Some(QuotaRecord::default()),
            Some(QuotaRecord {
                curspace: u64::MAX,
                curinodes: u64::MAX,
                ..Default::default()
            }),
            None,
        ];
        let mut records = original;

        for delta in [QuotaDelta::new(1, 0), QuotaDelta::new(0, 1)] {
            assert!(matches!(
                QuotaReservation::reserve(&mut records, [QuotaGrace::default(); 3], delta, 0),
                Err(QuotaAccountingError::Overflow)
            ));
            assert_eq!(records, original);
        }
        assert!(matches!(
            QuotaReservation::reserve(
                &mut records,
                [QuotaGrace::default(); 3],
                QuotaDelta::new(-1, 0),
                0,
            ),
            Err(QuotaAccountingError::Underflow)
        ));
        assert_eq!(records, original);
    }

    #[test]
    fn soft_limits_arm_once_and_reject_at_the_grace_deadline() {
        let mut records = [
            None,
            Some(QuotaRecord {
                bsoftlimit: 100,
                isoftlimit: 1,
                ..Default::default()
            }),
            None,
        ];
        let grace = [QuotaGrace {
            bytes: 10,
            inodes: 20,
        }; 3];
        let delta = QuotaDelta::new(128, 2);

        let _committed = QuotaReservation::reserve(&mut records, grace, delta, 10).unwrap();
        let record = records[1].unwrap();
        assert_eq!((record.curspace, record.curinodes), (128, 2));
        assert_eq!((record.btime, record.itime), (20, 30));
        assert!(matches!(
            QuotaReservation::reserve(&mut records, grace, delta, 20),
            Err(QuotaAccountingError::LimitExceeded)
        ));
        assert_eq!(records[1], Some(record));
    }

    #[test]
    fn rollback_subtracts_the_reservation_without_losing_intervening_usage() {
        let mut records = [
            Some(QuotaRecord {
                bsoftlimit: 50,
                curspace: 40,
                ..Default::default()
            }),
            None,
            None,
        ];
        let grace = [QuotaGrace {
            bytes: 20,
            inodes: 0,
        }; 3];
        let reservation =
            QuotaReservation::reserve(&mut records, grace, QuotaDelta::new(70, 1), 100).unwrap();
        let _committed =
            QuotaReservation::reserve(&mut records, grace, QuotaDelta::new(10, 2), 110).unwrap();

        reservation.rollback(&mut records).unwrap();
        let record = records[0].unwrap();
        assert_eq!(
            (record.curspace, record.curinodes, record.btime),
            (50, 2, 0)
        );
    }

    #[test]
    fn rollback_of_a_refund_restores_the_original_expired_deadline() {
        let original = [
            Some(QuotaRecord {
                bsoftlimit: 50,
                curspace: 70,
                btime: 10,
                ..Default::default()
            }),
            None,
            None,
        ];
        let mut records = original;
        let reservation = QuotaReservation::reserve(
            &mut records,
            [QuotaGrace::default(); 3],
            QuotaDelta::new(-30, 0),
            20,
        )
        .unwrap();
        assert_eq!(records[0].unwrap().btime, 0);

        reservation.rollback(&mut records).unwrap();
        assert_eq!(records, original);
    }

    #[test]
    fn settling_a_sparse_write_refunds_to_actual_allocation_after_grace_expires() {
        let mut records = [
            Some(QuotaRecord {
                bsoftlimit: 1024,
                curspace: 512,
                ..Default::default()
            }),
            None,
            Some(QuotaRecord {
                curspace: 512,
                ..Default::default()
            }),
        ];
        let grace = [QuotaGrace {
            bytes: 15,
            inodes: 0,
        }; 3];
        let mut reservation =
            QuotaReservation::reserve(&mut records, grace, QuotaDelta::new(2048, 0), 20).unwrap();
        assert_eq!(records[0].unwrap().curspace, 2560);

        reservation
            .settle_space(&mut records, grace, 1024, 40)
            .unwrap();
        assert_eq!(records[0].unwrap().curspace, 1536);
        assert_eq!(records[0].unwrap().btime, 35);
        assert_eq!(records[2].unwrap().curspace, 1536);
        assert_eq!(records[1], None);
    }

    #[test]
    fn rollback_after_settlement_reverses_only_the_reconciled_delta() {
        let original = [
            Some(QuotaRecord {
                bsoftlimit: 1024,
                curspace: 1536,
                btime: 40,
                ..Default::default()
            }),
            None,
            None,
        ];
        let mut records = original;
        let grace = [QuotaGrace::default(); 3];
        let mut reservation =
            QuotaReservation::reserve(&mut records, grace, QuotaDelta::new(1024, 0), 20).unwrap();

        reservation
            .settle_space(&mut records, grace, -1024, 21)
            .unwrap();
        assert_eq!(records[0].unwrap().curspace, 512);
        assert_eq!(records[0].unwrap().btime, 0);
        reservation.rollback(&mut records).unwrap();
        assert_eq!(records, original);
    }

    #[test]
    fn settlement_overage_cannot_update_only_some_owners() {
        let mut records = [
            Some(QuotaRecord::default()),
            Some(QuotaRecord {
                bhardlimit: 1024,
                ..Default::default()
            }),
            None,
        ];
        let grace = [QuotaGrace::default(); 3];
        let mut reservation =
            QuotaReservation::reserve(&mut records, grace, QuotaDelta::new(1024, 0), 20).unwrap();
        let reserved = records;

        assert_eq!(
            reservation.settle_space(&mut records, grace, 1536, 21),
            Err(QuotaAccountingError::LimitExceeded)
        );
        assert_eq!(records, reserved);
    }

    #[test]
    fn settlement_overage_detects_overflow() {
        let mut records = [
            Some(QuotaRecord::default()),
            Some(QuotaRecord {
                curspace: u64::MAX - 1024,
                ..Default::default()
            }),
            None,
        ];
        let grace = [QuotaGrace::default(); 3];
        let mut reservation =
            QuotaReservation::reserve(&mut records, grace, QuotaDelta::new(1024, 0), 20).unwrap();
        let reserved = records;

        assert_eq!(
            reservation.settle_space(&mut records, grace, 1536, 21),
            Err(QuotaAccountingError::Overflow)
        );
        assert_eq!(records, reserved);
    }
}
