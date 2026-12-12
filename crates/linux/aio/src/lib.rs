//! Native Linux AIO decoding and live context ownership.
//!
//! The adapter supplies context locking, usercopy, workers, and provider
//! capabilities. The context owns the capacity charge, reservations, retained
//! requests and the completion queue through teardown.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod context;
pub mod event_budget;

pub use context::{ContextState, RetainedRequest, Retired, Submission, Terminal};

pub const IOCB_BYTES: usize = 64;
pub const IO_EVENT_BYTES: usize = 32;
pub const IOCB_FLAG_RESFD: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AioError {
    InvalidEntries,
    WrongContext,
    NoMemory,
    InvalidOpcode,
    InvalidFlags,
    InvalidPriority,
    InvalidFd,
    Limit,
    Busy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct AioRequestId(u64);
impl AioRequestId {
    pub const fn new(raw: u64) -> Option<Self> {
        if raw == 0 { None } else { Some(Self(raw)) }
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IoEvent {
    pub data: u64,
    pub object: u64,
    pub result: i64,
    pub result2: i64,
}
const _: () = assert!(core::mem::size_of::<IoEvent>() == IO_EVENT_BYTES);
const _: () = assert!(core::mem::align_of::<IoEvent>() == 8);

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Iocb {
    pub data: u64,
    pub key: u32,
    pub rw_flags: u32,
    pub opcode: u16,
    pub reqprio: i16,
    pub fd: u32,
    pub buffer: u64,
    pub nbytes: u64,
    pub offset: i64,
    pub reserved2: u64,
    pub flags: u32,
    pub resfd: u32,
}
const _: () = assert!(core::mem::size_of::<Iocb>() == IOCB_BYTES);
const _: () = assert!(core::mem::align_of::<Iocb>() == 8);

/// The opcodes `io_submit_one()` actually dispatches.
///
/// `include/uapi/linux/aio_abi.h:36-44` also defines `IOCB_CMD_NOOP = 6`, but
/// `io_submit_one()`'s switch has no case for it, so it is rejected by
/// `default: return -EINVAL;` (`fs/aio.c:2055-2072`) exactly like an
/// unassigned opcode.  Only the dispatched set is modelled here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AioOpcode {
    Pread,
    Pwrite,
    Fsync,
    Fdatasync,
    Poll,
    Preadv,
    Pwritev,
}
/// `ECANCELED` (`include/uapi/asm-generic/errno.h`).  A request withdrawn by
/// `io_cancel(2)` normally completes with this value.
pub const ECANCELED: i64 = 125;

/// The `res` a request publishes on the completion ring after `io_cancel(2)`
/// withdrew it.
///
/// `io_cancel()` finds the request on `ctx->active_reqs` and calls its
/// `ki_cancel` hook (`fs/aio.c:2248-2254`); the event itself is published by
/// whichever completion path that hook drives, and the two differ:
///
/// * `aio_poll_cancel()` sets `req->cancelled` and re-schedules
///   `aio_poll_complete_work()` (`fs/aio.c:1823-1837`).  That work skips
///   `vfs_poll()` for a cancelled request --
///
///   Excerpt: Linux v7.2.3 `fs/aio.c:1783-1786` — GPL-2.0-only, (C) The Linux Kernel Authors
///   ```text
///   __poll_t mask = 0;
///   if (!READ_ONCE(req->cancelled))
///           mask = vfs_poll(req->file, &pt) & req->events;
///   ```
///
///   -- leaves `mask` at its initialiser, and publishes
///   `iocb->ki_res.res = mangle_poll(mask)` (`fs/aio.c:1777-1817`).
///   `mangle_poll()` maps each `EPOLL*` bit onto its `POLL*` counterpart and
///   `__MAP(0, from, to)` is zero for every bit, so `mangle_poll(0) == 0`
///   (`include/linux/poll.h:120-127`).
/// * every other request reaches `aio_complete()` with `-ECANCELED`.
///
/// A cancelled poll request therefore reports `res == 0`, not `-ECANCELED`.
pub const fn cancelled_completion(is_poll: bool) -> i64 {
    if is_poll { 0 } else { -ECANCELED }
}

impl TryFrom<u16> for AioOpcode {
    type Error = AioError;
    fn try_from(raw: u16) -> Result<Self, Self::Error> {
        match raw {
            0 => Ok(Self::Pread),
            1 => Ok(Self::Pwrite),
            2 => Ok(Self::Fsync),
            3 => Ok(Self::Fdatasync),
            5 => Ok(Self::Poll),
            7 => Ok(Self::Preadv),
            8 => Ok(Self::Pwritev),
            _ => Err(AioError::InvalidOpcode),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AioRequest {
    pub id: AioRequestId,
    pub data: u64,
    pub opcode: AioOpcode,
    pub fd: u32,
    pub buffer: u64,
    pub nbytes: u64,
    pub offset: i64,
    pub rw_flags: u32,
}
impl AioRequest {
    pub fn decode(id: AioRequestId, raw: Iocb) -> Result<Self, AioError> {
        if raw.key != 0 || raw.reqprio != 0 || raw.reserved2 != 0 {
            return Err(AioError::InvalidPriority);
        }
        if raw.flags != 0 || raw.resfd != 0 {
            return Err(AioError::InvalidFlags);
        }
        let opcode = AioOpcode::try_from(raw.opcode)?;
        if raw.fd == u32::MAX {
            return Err(AioError::InvalidFd);
        }
        Ok(Self {
            id,
            data: raw.data,
            opcode,
            fd: raw.fd,
            buffer: raw.buffer,
            nbytes: raw.nbytes,
            offset: raw.offset,
            rw_flags: raw.rw_flags,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_decode_are_linux_sized() {
        let request = AioRequest::decode(
            AioRequestId::new(2).unwrap(),
            Iocb {
                data: 3,
                key: 0,
                rw_flags: 0,
                opcode: 0,
                reqprio: 0,
                fd: 4,
                buffer: 5,
                nbytes: 6,
                offset: 7,
                reserved2: 0,
                flags: 0,
                resfd: 0,
            },
        )
        .unwrap();
        assert_eq!(request.fd, 4);
        assert!(
            AioRequest::decode(
                AioRequestId::new(2).unwrap(),
                Iocb {
                    flags: IOCB_FLAG_RESFD,
                    ..Iocb {
                        data: 0,
                        key: 0,
                        rw_flags: 0,
                        opcode: 6,
                        reqprio: 0,
                        fd: 0,
                        buffer: 0,
                        nbytes: 0,
                        offset: 0,
                        reserved2: 0,
                        flags: 0,
                        resfd: 0
                    }
                }
            )
            .is_err()
        );
    }
    #[test]
    fn opcode_six_is_rejected_like_any_other_undispatched_opcode() {
        // `io_submit_one()` has no `case IOCB_CMD_NOOP`, so the `IOCB_CMD_NOOP`
        // that `include/uapi/linux/aio_abi.h:43` still defines falls to
        // `default: return -EINVAL;` (`fs/aio.c:2055-2072`).  The fd is not
        // consulted: `__io_submit_one()` rejected a closed descriptor with
        // -EBADF before the switch ever ran.
        for opcode in [4_u16, 6, 9, u16::MAX] {
            assert_eq!(AioOpcode::try_from(opcode), Err(AioError::InvalidOpcode));
        }
        for opcode in [0_u16, 1, 2, 3, 5, 7, 8] {
            assert!(AioOpcode::try_from(opcode).is_ok());
        }
    }

    #[test]
    fn cancelled_poll_publishes_zero_and_other_requests_publish_ecanceled() {
        // `aio_poll_complete_work()` skips `vfs_poll()` for a cancelled request
        // and publishes `mangle_poll(mask)` with `mask` at its initialiser, and
        // `mangle_poll(0)` is 0 (fs/aio.c:1777-1817, include/linux/poll.h:120).
        assert_eq!(cancelled_completion(true), 0);
        // Every other completion path reports -ECANCELED.
        assert_eq!(cancelled_completion(false), -125);
    }
}
