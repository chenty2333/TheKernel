//! x86_64 Linux `FS_IOC_FIEMAP` wire layout and request policy.

use core::mem::size_of;

use bytemuck::{Pod, Zeroable};

/// The sole FIEMAP request flag supported by this kernel.
pub const FIEMAP_SUPPORTED_FLAGS: u32 = 0x0000_0001;
/// The maximum flexible-array capacity that fits in a `u32`-sized ioctl.
pub const FIEMAP_MAX_EXTENTS: u32 = u32::MAX / size_of::<FiemapExtent>() as u32;
/// Maximum number of extents retained by one kernel-to-userspace copy batch.
pub const FIEMAP_STREAM_BATCH_EXTENTS: usize = 256;

/// The fixed header of the x86_64 Linux FIEMAP ioctl.
#[repr(C)]
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Fiemap {
    pub fm_start: u64,
    pub fm_length: u64,
    pub fm_flags: u32,
    pub fm_mapped_extents: u32,
    pub fm_extent_count: u32,
    pub fm_reserved: u32,
}

/// One x86_64 Linux FIEMAP flexible-array member.
#[repr(C)]
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct FiemapExtent {
    pub fe_logical: u64,
    pub fe_physical: u64,
    pub fe_length: u64,
    pub fe_reserved64: [u64; 2],
    pub fe_flags: u32,
    pub fe_reserved: [u32; 3],
}

/// The filesystem-neutral allocation state projected onto Linux extent flags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(missing_docs)]
pub enum FiemapExtentState {
    Written,
    Unwritten,
}

impl FiemapExtent {
    /// Builds the Linux wire extent from a neutral allocated extent.
    pub const fn from_mapping(
        logical: u64,
        physical: u64,
        length: u64,
        state: FiemapExtentState,
        last: bool,
    ) -> Self {
        let mut flags = match state {
            FiemapExtentState::Written => 0,
            FiemapExtentState::Unwritten => 0x0000_0800,
        };
        if last {
            flags |= 0x0000_0001;
        }
        Self {
            fe_logical: logical,
            fe_physical: physical,
            fe_length: length,
            fe_reserved64: [0; 2],
            fe_flags: flags,
            fe_reserved: [0; 3],
        }
    }
}

/// Failure while validating a Linux FIEMAP request before filesystem access.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(missing_docs)]
pub enum FiemapRequestError {
    ExtentCapacityTooLarge,
    ZeroLength,
    StartPastMaximum,
    UnsupportedFlags,
}

impl Fiemap {
    /// Rejects a flexible-array capacity that cannot be addressed safely.
    pub const fn validate_extent_count(&self) -> Result<(), FiemapRequestError> {
        if self.fm_extent_count > FIEMAP_MAX_EXTENTS {
            Err(FiemapRequestError::ExtentCapacityTooLarge)
        } else {
            Ok(())
        }
    }

    /// Performs the filesystem-dependent Linux FIEMAP preparation.
    ///
    /// This mirrors `fiemap_prep`: zero length precedes the filesystem bound;
    /// an invalid flag is returned to userspace in `fm_flags`.
    pub const fn prepare(&mut self, max_bytes: u64) -> Result<u64, FiemapRequestError> {
        if self.fm_length == 0 {
            return Err(FiemapRequestError::ZeroLength);
        }
        if self.fm_start >= max_bytes {
            return Err(FiemapRequestError::StartPastMaximum);
        }
        let incompatible = self.unsupported_flags();
        if incompatible != 0 {
            self.fm_flags = incompatible;
            return Err(FiemapRequestError::UnsupportedFlags);
        }
        let remaining = max_bytes - self.fm_start;
        Ok(if self.fm_length < remaining {
            self.fm_length
        } else {
            remaining
        })
    }

    /// Returns request flag bits unsupported by the Linux FIEMAP contract.
    pub const fn unsupported_flags(&self) -> u32 {
        self.fm_flags & !FIEMAP_SUPPORTED_FLAGS
    }

    /// Whether the request requires synchronous filesystem state.
    pub const fn is_sync(&self) -> bool {
        self.fm_flags & FIEMAP_SUPPORTED_FLAGS != 0
    }
}

/// One query from a prepared Linux FIEMAP request to a provider.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FiemapQuery {
    /// Starting logical byte offset.
    pub start: u64,
    /// Number of logical bytes still in range.
    pub length: u64,
    /// Maximum retained extent count; zero requests a complete count-only scan.
    pub capacity: usize,
    /// Whether the provider must synchronize before this query.
    pub sync: bool,
}

/// Owned provider data returned after filesystem locks have been released.
pub struct FiemapBatch<B> {
    /// Allocated extents in logical order, bounded by the query capacity.
    /// Empty for a count-only query; incomplete regular batches must make
    /// progress and carry a continuation extent.
    pub extents: B,
    /// Exact extent count for a count-only query.
    pub mapped_extents: u32,
    /// The provider scanned the whole requested logical range.
    pub complete: bool,
    /// The scan reached the end of the file, not just the requested boundary.
    pub reaches_eof: bool,
}

/// A failed FIEMAP walk after request preparation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FiemapStreamError<E> {
    /// The request or a continuation extent overflows its logical range.
    RangeOverflow,
    /// The provider did not honor a complete count-only query.
    InvalidCountBatch,
    /// The provider query or the extent sink failed.
    External(E),
}

/// Streams one prepared request in bounded batches, or performs a single
/// count-only query without issuing extent copies. Only the first provider
/// query may carry `SYNC`.
///
/// `query_length` must be the length returned by [`Fiemap::prepare`]. The
/// provider must release its locks before `fetch` returns an owned batch,
/// since `copy` may fault. `encode` converts one neutral extent with the
/// supplied Linux `LAST` indication. The fixed header is copied elsewhere;
/// `fm_mapped_extents` tracks the successfully copied prefix even on error.
pub fn stream_fiemap<T, B: AsRef<[T]>, E>(
    header: &mut Fiemap,
    query_length: u64,
    mut fetch: impl FnMut(FiemapQuery) -> Result<FiemapBatch<B>, E>,
    encode: impl Fn(&T, bool) -> FiemapExtent,
    mut copy: impl FnMut(u32, FiemapExtent) -> Result<(), E>,
) -> Result<(), FiemapStreamError<E>> {
    header.fm_mapped_extents = 0;
    let end = header
        .fm_start
        .checked_add(query_length)
        .ok_or(FiemapStreamError::RangeOverflow)?;
    let mut start = header.fm_start;
    let mut sync = header.is_sync();

    if header.fm_extent_count == 0 {
        let batch = fetch(FiemapQuery {
            start,
            length: query_length,
            capacity: 0,
            sync,
        })
        .map_err(FiemapStreamError::External)?;
        if !batch.complete || !batch.extents.as_ref().is_empty() {
            return Err(FiemapStreamError::InvalidCountBatch);
        }
        header.fm_mapped_extents = batch.mapped_extents;
        return Ok(());
    }

    while header.fm_mapped_extents < header.fm_extent_count {
        let capacity = FIEMAP_STREAM_BATCH_EXTENTS
            .min((header.fm_extent_count - header.fm_mapped_extents) as usize);
        let batch = fetch(FiemapQuery {
            start,
            length: end - start,
            capacity,
            sync,
        })
        .map_err(FiemapStreamError::External)?;
        sync = false;
        let extents = batch.extents.as_ref();
        let copy_count = extents.len().min(capacity);
        for (index, extent) in extents[..copy_count].iter().enumerate() {
            let last = batch.complete && batch.reaches_eof && index + 1 == extents.len();
            copy(header.fm_mapped_extents, encode(extent, last))
                .map_err(FiemapStreamError::External)?;
            header.fm_mapped_extents += 1;
        }
        if batch.complete || copy_count == 0 || header.fm_mapped_extents == header.fm_extent_count {
            break;
        }
        let tail = encode(&extents[copy_count - 1], false);
        let next = tail
            .fe_logical
            .checked_add(tail.fe_length)
            .ok_or(FiemapStreamError::RangeOverflow)?;
        if next <= start || next >= end {
            break;
        }
        start = next;
    }
    Ok(())
}

const _: () = assert!(size_of::<Fiemap>() == 32);
const _: () = assert!(size_of::<FiemapExtent>() == 56);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_x86_64_linux_uapi() {
        assert_eq!(size_of::<Fiemap>(), 32);
        assert_eq!(size_of::<FiemapExtent>(), 56);
        assert_eq!(core::mem::offset_of!(Fiemap, fm_extent_count), 24);
        assert_eq!(core::mem::offset_of!(FiemapExtent, fe_flags), 40);
    }

    #[test]
    fn request_policy_clips_a_valid_range() {
        let mut zero = Fiemap::default();
        assert_eq!(zero.prepare(8), Err(FiemapRequestError::ZeroLength));
        let mut clipped = Fiemap {
            fm_start: 7,
            fm_length: u64::MAX,
            ..Fiemap::default()
        };
        assert_eq!(clipped.prepare(8), Ok(1));
    }

    #[test]
    fn preparation_preserves_linux_validation_order() {
        let mut request = Fiemap {
            fm_start: 8,
            fm_flags: 2,
            ..Fiemap::default()
        };
        assert_eq!(request.prepare(8), Err(FiemapRequestError::ZeroLength));
        assert_eq!(request.fm_flags, 2);
        request.fm_length = 1;
        assert_eq!(
            request.prepare(8),
            Err(FiemapRequestError::StartPastMaximum)
        );
        assert_eq!(request.fm_flags, 2);
        request.fm_start = 0;
        assert_eq!(
            request.prepare(8),
            Err(FiemapRequestError::UnsupportedFlags)
        );
        assert_eq!(request.fm_flags, 2);
    }

    #[test]
    fn mapping_applies_linux_only_flags() {
        let extent = FiemapExtent::from_mapping(1, 2, 3, FiemapExtentState::Unwritten, true);
        assert_eq!(extent.fe_flags, 0x801);
    }

    #[test]
    fn flags_admit_only_sync() {
        let request = Fiemap {
            fm_flags: FIEMAP_SUPPORTED_FLAGS,
            ..Fiemap::default()
        };
        assert!(request.is_sync());
        assert_eq!(request.unsupported_flags(), 0);
        let request = Fiemap {
            fm_flags: 2,
            ..Fiemap::default()
        };
        assert_eq!(request.unsupported_flags(), 2);
    }

    #[test]
    fn stream_count_only_uses_provider_count_without_copying_extents() {
        let mut request = Fiemap {
            fm_start: 7,
            fm_length: 1000,
            fm_flags: FIEMAP_SUPPORTED_FLAGS,
            fm_mapped_extents: 99,
            ..Fiemap::default()
        };
        let mut calls = 0;
        assert_eq!(
            stream_fiemap(
                &mut request,
                500,
                |query| {
                    calls += 1;
                    assert_eq!(
                        (query.start, query.length, query.capacity, query.sync),
                        (7, 500, 0, true)
                    );
                    Ok(FiemapBatch {
                        extents: [],
                        mapped_extents: 375,
                        complete: true,
                        reaches_eof: false,
                    })
                },
                encode_extent,
                |_, _| -> Result<(), ()> { panic!("count-only must not copy extents") },
            ),
            Ok(())
        );
        assert_eq!(calls, 1);
        assert_eq!(request.fm_mapped_extents, 375);
    }

    #[test]
    fn stream_caps_batches_advances_cursor_and_marks_only_the_actual_last_extent() {
        let mut request = Fiemap {
            fm_start: 100,
            fm_length: 2000,
            fm_flags: FIEMAP_SUPPORTED_FLAGS,
            fm_extent_count: 258,
            ..Fiemap::default()
        };
        let mut calls = 0;
        let mut copies = 0;
        let mut last = 0;
        assert_eq!(
            stream_fiemap(
                &mut request,
                2000,
                |query| {
                    let mut extents = [(0, 0); 256];
                    let (count, complete) = if calls == 0 {
                        assert_eq!(
                            (query.start, query.length, query.capacity, query.sync),
                            (100, 2000, 256, true)
                        );
                        (256, false)
                    } else {
                        assert_eq!(
                            (query.start, query.length, query.capacity, query.sync),
                            (611, 1489, 2, false)
                        );
                        (2, true)
                    };
                    for (index, extent) in extents.iter_mut().take(count).enumerate() {
                        *extent = (if calls == 0 { 100 } else { 612 } + 2 * index as u64, 1);
                    }
                    calls += 1;
                    Ok(FiemapBatch {
                        extents: TestExtents { extents, count },
                        mapped_extents: count as u32,
                        complete,
                        reaches_eof: complete,
                    })
                },
                encode_extent,
                |index, extent| {
                    assert_eq!(index, copies);
                    assert_eq!(extent.fe_logical, 100 + 2 * u64::from(index));
                    if extent.fe_flags & 1 != 0 {
                        assert_eq!(index, 257);
                        last += 1;
                    }
                    copies += 1;
                    Ok::<_, ()>(())
                },
            ),
            Ok(())
        );
        assert_eq!(
            (calls, copies, last, request.fm_mapped_extents),
            (2, 258, 1, 258)
        );
    }

    #[test]
    fn stream_keeps_only_the_successful_prefix_when_extent_copy_faults() {
        let mut request = Fiemap {
            fm_length: 100,
            fm_extent_count: 3,
            fm_mapped_extents: 42,
            ..Fiemap::default()
        };
        let mut attempts = 0;
        assert_eq!(
            stream_fiemap(
                &mut request,
                100,
                |_| Ok(FiemapBatch {
                    extents: [(0, 16), (24, 16), (88, 8)],
                    mapped_extents: 3,
                    complete: true,
                    reaches_eof: true,
                }),
                encode_extent,
                |index, extent| {
                    assert_eq!(extent.fe_flags, 0);
                    assert_eq!(index, attempts);
                    attempts += 1;
                    if index == 1 { Err("fault") } else { Ok(()) }
                },
            ),
            Err(FiemapStreamError::External("fault"))
        );
        assert_eq!(attempts, 2);
        assert_eq!(request.fm_mapped_extents, 1);
    }

    struct TestExtents {
        extents: [(u64, u64); 256],
        count: usize,
    }

    impl AsRef<[(u64, u64)]> for TestExtents {
        fn as_ref(&self) -> &[(u64, u64)] {
            &self.extents[..self.count]
        }
    }

    fn encode_extent(&(logical, length): &(u64, u64), last: bool) -> FiemapExtent {
        FiemapExtent::from_mapping(
            logical,
            logical + 4096,
            length,
            FiemapExtentState::Written,
            last,
        )
    }
}
