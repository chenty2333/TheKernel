//! Explicit population with lock-external file-cache reclaim.

use alloc::sync::Arc;

use axerrno::{AxError, AxResult};
use axhal::paging::MappingFlags;
use axsync::Mutex;
use memory_addr::VirtAddr;

use super::AddrSpace;

/// One explicit population can cross several file VMAs.  Each retry rechecks
/// the complete operation after a lock-external eviction transaction; bound
/// the loop so pinned/full caches retain ordinary ENOMEM behavior rather than
/// spinning a syscall forever.
const EXPLICIT_POPULATE_RETRY_LIMIT: usize = 64;

/// Revalidate the range on each attempt and keep the final operation under
/// the same mapping snapshot as population. A range callback returning `None`
/// skips population but still runs the operation under the mm lock.
/// Cache eviction must run outside that lock: eviction listeners take it.
pub(super) fn with_populated_range<T>(
    handle: &Arc<Mutex<AddrSpace>>,
    access_flags: MappingFlags,
    range: impl Fn(&AddrSpace) -> AxResult<Option<(VirtAddr, usize)>>,
    mut operation: impl FnMut(&mut AddrSpace) -> AxResult<T>,
) -> AxResult<T> {
    for _ in 0..EXPLICIT_POPULATE_RETRY_LIMIT {
        let caches = {
            let mut aspace = handle.lock();
            let Some((start, size)) = range(&aspace)? else {
                return operation(&mut aspace);
            };
            match aspace.populate_area(start, size, access_flags) {
                Ok(()) => return operation(&mut aspace),
                Err(error) if error.canonicalize() == AxError::ResourceBusy => {
                    aspace.file_caches_for_population_retry(start, size)?
                }
                Err(error) => return Err(error),
            }
        };
        let mut reclaimed = false;
        let mut contended = false;
        for cache in caches {
            match cache.reclaim_one() {
                Ok(progress) => reclaimed |= progress,
                Err(error) if error.canonicalize() == AxError::ResourceBusy => contended = true,
                Err(error) => return Err(error),
            }
        }
        if contended {
            axtask::yield_now();
            continue;
        }
        if !reclaimed {
            return Err(AxError::NoMemory);
        }
    }
    Err(AxError::NoMemory)
}

/// Populates an already-installed VMA range without allowing a file-cache
/// replacement transaction to run under the address-space mutex.
///
/// `revalidate` owns the operation-specific VMA/permission checks and runs on
/// every attempt, including after a successful reclaim.  This is shared by
/// MAP_POPULATE, MADV_POPULATE and remap_file_pages' post-commit best-effort
/// fill so `ResourceBusy` stays an internal cache-pressure token.
pub(crate) fn populate_explicit_with_reclaim(
    aspace_handle: &Arc<Mutex<AddrSpace>>,
    start: VirtAddr,
    size: usize,
    access_flags: MappingFlags,
    revalidate: impl Fn(&AddrSpace) -> AxResult<()>,
) -> AxResult<()> {
    with_populated_range(
        aspace_handle,
        access_flags,
        |aspace| {
            revalidate(aspace)?;
            Ok(Some((start, size)))
        },
        |_| Ok(()),
    )
}
