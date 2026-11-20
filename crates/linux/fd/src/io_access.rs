//! Linux data-I/O admission independent of descriptor status-flag display.

/// Immutable data modes and installed operations of one open file description.
///
/// Anonymous files do not necessarily derive their modes from a consumer's
/// default status word. Providers must supply their actual construction facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileIoCapabilities {
    /// The description has FMODE_READ.
    pub read: bool,
    /// The description has FMODE_WRITE.
    pub write: bool,
    /// A read or read_iter operation is installed (FMODE_CAN_READ).
    pub can_read: bool,
    /// A write or write_iter operation is installed (FMODE_CAN_WRITE).
    pub can_write: bool,
    /// Positioned reads are supported (FMODE_PREAD).
    pub pread: bool,
    /// Positioned writes are supported (FMODE_PWRITE).
    pub pwrite: bool,
}

/// A failure before user-buffer admission or provider I/O.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileIoAdmissionError {
    /// The requested immutable access mode is absent (EBADF).
    AccessMode,
    /// The requested operation is absent (EINVAL).
    Operation,
    /// The requested positioned-I/O mode is absent (ESPIPE).
    Positioned,
}

impl FileIoCapabilities {
    /// Projects the native O_ACCMODE bits and independently supplied operations.
    /// Reserved mode 3 grants neither data direction, unlike O_RDWR.
    pub const fn from_open_flags(
        flags: u32,
        can_read: bool,
        can_write: bool,
        pread: bool,
        pwrite: bool,
    ) -> Self {
        Self {
            read: matches!(flags & 3, 0 | 2),
            write: matches!(flags & 3, 1 | 2),
            can_read,
            can_write,
            pread,
            pwrite,
        }
    }

    /// Checks Linux's positioned-mode, access-mode, then operation order.
    /// Descriptor lookup and O_PATH rejection must already have succeeded.
    pub const fn admit(self, write: bool, positioned: bool) -> Result<(), FileIoAdmissionError> {
        if positioned && !(if write { self.pwrite } else { self.pread }) {
            return Err(FileIoAdmissionError::Positioned);
        }
        if !(if write { self.write } else { self.read }) {
            return Err(FileIoAdmissionError::AccessMode);
        }
        if !(if write { self.can_write } else { self.can_read }) {
            return Err(FileIoAdmissionError::Operation);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positioned_mode_precedes_direction_and_operation() {
        let pipe_writer = FileIoCapabilities::from_open_flags(1, true, true, false, false);
        assert_eq!(
            pipe_writer.admit(false, true),
            Err(FileIoAdmissionError::Positioned)
        );
        assert_eq!(
            pipe_writer.admit(false, false),
            Err(FileIoAdmissionError::AccessMode)
        );
    }

    #[test]
    fn access_mode_precedes_missing_operation() {
        let read_only_control = FileIoCapabilities::from_open_flags(0, true, false, false, false);
        assert_eq!(
            read_only_control.admit(true, false),
            Err(FileIoAdmissionError::AccessMode)
        );
        let read_write_control = FileIoCapabilities::from_open_flags(2, true, false, false, false);
        assert_eq!(
            read_write_control.admit(true, false),
            Err(FileIoAdmissionError::Operation)
        );
    }

    #[test]
    fn reserved_mode_three_does_not_become_read_write() {
        let neither = FileIoCapabilities::from_open_flags(3, true, true, true, true);
        assert_eq!(
            neither.admit(false, false),
            Err(FileIoAdmissionError::AccessMode)
        );
        assert_eq!(
            neither.admit(true, false),
            Err(FileIoAdmissionError::AccessMode)
        );
    }
}
