//! Linux 7.2 listns(2) adapter over the live namespace index.

use axerrno::{AxError, AxResult, LinuxError};
use axtask::current;
use bytemuck::AnyBitPattern;
use memory_addr::PAGE_SIZE_4K;
use tk_linux_process::{NamespaceId, NamespaceTypes};
use tk_linux_usercopy::{UserMemory, UserMemoryContext};

use crate::{
    config::{USER_SPACE_BASE, USER_SPACE_SIZE},
    mm::UserMemoryCapability,
    task::{AsThread, NamespaceEnumeration, lookup_active_user_namespace},
};

const MAX_IDS: usize = 1_000_000;
const LISTNS_CURRENT_USER: u64 = u64::MAX;
const REQUEST_V0_SIZE: usize = 32;

#[repr(C)]
#[derive(Clone, Copy, AnyBitPattern)]
struct NsIdRequest {
    size: u32,
    spare: u32,
    previous_id: u64,
    types: u32,
    spare2: u32,
    owner_id: u64,
}

const _: () = assert!(size_of::<NsIdRequest>() == REQUEST_V0_SIZE);

fn validate_output(ids: usize, count: usize, flags: u32) -> AxResult<()> {
    if flags != 0 {
        return Err(AxError::InvalidInput);
    }
    if count > MAX_IDS {
        return Err(LinuxError::EOVERFLOW.into());
    }
    // Linux access_ok checks only the virtual address range here. Do not
    // prefault or require output mappings: seeks may produce no writes, and
    // a later fault must preserve the IDs already copied.
    if ids
        .checked_add(count * size_of::<u64>())
        .is_none_or(|end| end > USER_SPACE_BASE + USER_SPACE_SIZE)
    {
        return Err(AxError::BadAddress);
    }
    Ok(())
}

fn read_request<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    request: usize,
) -> AxResult<(NsIdRequest, NamespaceTypes)> {
    let mut size = [0; size_of::<u32>()];
    memory
        .read_into(request, &mut size)
        .map_err(|_| AxError::BadAddress)?;
    let size = u32::from_ne_bytes(size) as usize;
    if size > PAGE_SIZE_4K {
        return Err(AxError::ArgumentListTooLong);
    }
    if size < REQUEST_V0_SIZE {
        return Err(AxError::InvalidInput);
    }

    // copy_struct_from_user() checks the unknown suffix before copying the
    // known prefix. spare2 is part of the current ABI and is not checked.
    if size > REQUEST_V0_SIZE {
        const WORD: usize = size_of::<usize>();
        let end = request.checked_add(size).ok_or(AxError::BadAddress)?;
        if end > USER_SPACE_BASE + USER_SPACE_SIZE {
            return Err(AxError::BadAddress);
        }
        let start = request + REQUEST_V0_SIZE;
        // Linux checks one aligned word at a time, ignoring bytes outside
        // the extension. A nonzero word wins over a later unreadable page.
        for addr in ((start & !(WORD - 1))..end).step_by(WORD) {
            let mut word = [0; WORD];
            memory
                .read_into(addr, &mut word)
                .map_err(|_| AxError::BadAddress)?;
            let tail = &word[start.saturating_sub(addr)..(end - addr).min(WORD)];
            if tail.iter().any(|byte| *byte != 0) {
                return Err(AxError::ArgumentListTooLong);
            }
        }
    }

    let mut bytes = [0; REQUEST_V0_SIZE];
    memory
        .read_into(request, &mut bytes)
        .map_err(|_| AxError::BadAddress)?;
    let request = bytemuck::pod_read_unaligned::<NsIdRequest>(&bytes);
    if request.spare != 0 {
        return Err(AxError::InvalidInput);
    }
    let types = NamespaceTypes::from_bits(request.types).ok_or(LinuxError::EOPNOTSUPP)?;
    Ok((request, types))
}

pub(crate) fn sys_listns(
    memory: UserMemoryCapability,
    req: *const u8,
    ids: *mut u64,
    count: usize,
    flags: u32,
) -> AxResult<isize> {
    let ids = ids as usize;
    validate_output(ids, count, flags)?;
    let (request, types) = memory.with_memory(|memory| read_request(memory, req as usize))?;

    let task = current();
    let thread = task.as_thread();
    let actor = thread.current_cred();
    let current_user = actor.user_ns();
    let namespaces = thread.namespace_proxy();
    let owner = match request.owner_id {
        0 => None,
        LISTNS_CURRENT_USER => Some(current_user.clone()),
        raw => Some(
            NamespaceId::from_raw(raw)
                .and_then(lookup_active_user_namespace)
                .ok_or(AxError::InvalidInput)?,
        ),
    };
    let mut enumeration =
        NamespaceEnumeration::begin(owner.as_deref(), types, request.previous_id)?;
    let may_see_all = namespaces.listns_may_see_all(&actor);
    let current_ids = namespaces.listns_current_ids(current_user);
    for written in 0..count {
        let next = loop {
            let Some(object) = enumeration.next_active() else {
                return Ok(written as isize);
            };
            if may_see_all || current_ids.contains(&object.id()) {
                break object;
            }
        };
        let addr = ids + written * size_of::<u64>();
        memory
            .write_value(addr as *mut u64, next.id().get())
            .map_err(|_| AxError::BadAddress)?;
    }
    Ok(count as isize)
}

#[cfg(test)]
mod tests {
    use core::mem::MaybeUninit;

    use tk_linux_usercopy::{UserCopyError, VmResult};

    use super::*;

    struct RequestBytes {
        bytes: [u8; 64],
        fault: Option<usize>,
    }

    // SAFETY: only owned byte storage is read, and success initializes the
    // complete output. Writes are not supported by this read-only fixture.
    unsafe impl UserMemory for RequestBytes {
        fn read(&mut self, start: usize, dst: &mut [MaybeUninit<u8>]) -> VmResult {
            let end = start
                .checked_add(dst.len())
                .ok_or(UserCopyError::BadAddress)?;
            if self
                .fault
                .is_some_and(|fault| (start..end).contains(&fault))
            {
                return Err(UserCopyError::BadAddress);
            }
            let bytes = self
                .bytes
                .get(start..end)
                .ok_or(UserCopyError::BadAddress)?;
            for (dst, byte) in dst.iter_mut().zip(bytes) {
                dst.write(*byte);
            }
            Ok(())
        }

        fn write(&mut self, _: usize, _: &[u8]) -> VmResult {
            Err(UserCopyError::AccessDenied)
        }
    }

    fn request_bytes(size: u32) -> RequestBytes {
        let mut bytes = [0; 64];
        bytes[..4].copy_from_slice(&size.to_ne_bytes());
        RequestBytes { bytes, fault: None }
    }

    #[test]
    fn listns_checks_extension_before_common_prefix_and_ignores_spare2() {
        let mut wire = request_bytes(33);
        wire.fault = Some(8);
        wire.bytes[32] = 1;
        let mut memory = UserMemoryContext::new(&mut wire);
        assert!(matches!(
            read_request(&mut memory, 0),
            Err(AxError::ArgumentListTooLong)
        ));

        wire.bytes[32] = 0;
        let mut memory = UserMemoryContext::new(&mut wire);
        assert!(matches!(
            read_request(&mut memory, 0),
            Err(AxError::BadAddress)
        ));

        wire.fault = None;
        wire.bytes[20] = 1;
        let mut memory = UserMemoryContext::new(&mut wire);
        assert!(read_request(&mut memory, 0).is_ok());
    }

    #[test]
    fn listns_checks_flags_then_count_then_output_address_range() {
        assert_eq!(
            validate_output(usize::MAX, MAX_IDS + 1, 1),
            Err(AxError::InvalidInput)
        );
        assert_eq!(
            validate_output(usize::MAX, MAX_IDS + 1, 0),
            Err(LinuxError::EOVERFLOW.into())
        );
        assert_eq!(validate_output(usize::MAX, 0, 0), Err(AxError::BadAddress));
        assert_eq!(validate_output(0, 2, 0), Ok(()));
    }
}
