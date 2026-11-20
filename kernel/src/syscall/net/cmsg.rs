use alloc::{boxed::Box, sync::Arc, vec::Vec};
use core::mem::size_of;

use axerrno::{AxError, AxResult};
use axnet::CMsgData;
use linux_raw_sys::net::{SCM_CREDENTIALS, SCM_RIGHTS, SOL_SOCKET, cmsghdr, ucred};

use crate::{
    file::{
        ScmDescriptorCustody, get_file_description_for_scm,
        scm_rights::{
            KernelScmRights, admit_scm_rights, bind_scm_rights_to_endpoint, map_scm_rights_error,
        },
        try_reserve_fd,
    },
    mm::{UserMemoryCapability, UserPtr, map_usercopy_error},
};

/// Linux's per-message hard limit from `net/core/scm.c`.
pub const SCM_MAX_FD: usize = 253;

// Conservatively charge more than just the Arc slot. This represents the
// retained OFD reference plus queue/control metadata and prevents empty Unix
// datagrams from turning fd references into an unmetered resource.
const SCM_RIGHTS_FD_QUEUE_CHARGE: usize = 64;

/// Selects typed rights from opaque Unix transport metadata. The fd domain
/// performs the actual queue binding as one graph transaction.
pub(crate) fn set_scm_rights_endpoint_owner(
    cmsgs: &mut [CMsgData],
    endpoint: usize,
) -> AxResult<()> {
    bind_scm_rights_to_endpoint(
        endpoint,
        cmsgs
            .iter_mut()
            .filter_map(|cmsg| match cmsg.downcast_mut::<CMsg>() {
                Some(CMsg::Rights(rights)) => Some(&*rights),
                _ => None,
            }),
    )
}

const fn cmsg_align(len: usize) -> Option<usize> {
    match len.checked_add(size_of::<usize>() - 1) {
        Some(len) => Some(len & !(size_of::<usize>() - 1)),
        None => None,
    }
}

const fn cmsg_header_len() -> usize {
    // `cmsghdr` has native size/alignment on every supported Linux ABI.
    size_of::<cmsghdr>()
}

const fn cmsg_len(body_len: usize) -> Option<usize> {
    match cmsg_align(cmsg_header_len()) {
        Some(header_len) => header_len.checked_add(body_len),
        None => None,
    }
}

const fn cmsg_space(body_len: usize) -> Option<usize> {
    match (cmsg_align(cmsg_header_len()), cmsg_align(body_len)) {
        (Some(header_len), Some(body_len)) => header_len.checked_add(body_len),
        _ => None,
    }
}

fn credentials_cmsg(pid: u32, uid: u32, gid: u32) -> Option<(cmsghdr, ucred)> {
    Some((
        cmsghdr {
            cmsg_len: cmsg_len(size_of::<ucred>())?,
            cmsg_level: SOL_SOCKET as _,
            cmsg_type: SCM_CREDENTIALS as _,
        },
        ucred {
            pid: pid as _,
            uid,
            gid,
        },
    ))
}

fn try_box<T>(value: T) -> AxResult<Box<T>> {
    Box::try_new(value).map_err(|_| AxError::NoMemory)
}

pub(crate) enum CMsg {
    Rights(KernelScmRights),
    /// Kernel-generated `SCM_CREDENTIALS`; this owns no inflight resource.
    Credentials {
        pid: u32,
        uid: u32,
        gid: u32,
    },
    /// Per-message SCTP send metadata.  It deliberately has no resource
    /// ownership, unlike SCM_RIGHTS, and is consumed exactly once by the
    /// sequenced-record transport.
    SctpSend {
        stream: u16,
        flags: u16,
        ppid: u32,
        context: u32,
        pr_policy: u16,
        pr_value: u32,
    },
    /// Linux `SOL_DCCP`/`DCCP_SCM_PRIORITY` metadata.  It is consumed by one
    /// DCCP record and must never be queued as generic ancillary data.
    DccpPriority(u32),
}

impl CMsg {
    pub fn sctp_send(
        stream: u16,
        flags: u16,
        ppid: u32,
        context: u32,
        pr_policy: u16,
        pr_value: u32,
    ) -> AxResult<CMsgData> {
        CMsgData::new_peekable(
            try_box(Self::SctpSend {
                stream,
                flags,
                ppid,
                context,
                pr_policy,
                pr_value,
            })?,
            size_of::<Self>(),
            Self::clone_for_peek,
        )
    }
    pub fn dccp_priority(priority: u32) -> AxResult<CMsgData> {
        CMsgData::new_peekable(
            try_box(Self::DccpPriority(priority))?,
            size_of::<Self>(),
            Self::clone_for_peek,
        )
    }
    /// Appends one SCM_RIGHTS header to a pre-reserved aggregate list.
    /// Multiple user headers are coalesced into one queued object, matching
    /// Linux's single `scm_fp_list` and keeping metadata bounded by
    /// `SCM_MAX_FD` rather than by arbitrary header fragmentation.
    pub fn append_rights(
        capability: &UserMemoryCapability,
        hdr_addr: usize,
        hdr: &cmsghdr,
        fds: &mut Vec<ScmDescriptorCustody>,
    ) -> AxResult<()> {
        let header_len = cmsg_header_len();
        if hdr.cmsg_len < header_len {
            return Err(AxError::InvalidInput);
        }
        if (hdr.cmsg_level as u32, hdr.cmsg_type as u32) != (SOL_SOCKET, SCM_RIGHTS) {
            return Err(AxError::InvalidInput);
        }

        let data_len = hdr.cmsg_len - header_len;
        // Linux's scm_fp_copy consumes the complete fd integers and ignores a
        // final 1-3 data bytes.
        let fd_count = data_len / size_of::<i32>();
        if fds
            .len()
            .checked_add(fd_count)
            .is_none_or(|count| count > SCM_MAX_FD)
        {
            return Err(AxError::InvalidInput);
        }

        let data_addr = hdr_addr
            .checked_add(header_len)
            .ok_or(AxError::InvalidInput)?;
        let data_bytes = fd_count
            .checked_mul(size_of::<i32>())
            .ok_or(AxError::InvalidInput)?;
        let mut raw_fds = Vec::new();
        raw_fds
            .try_reserve_exact(fd_count)
            .map_err(|_| AxError::NoMemory)?;
        raw_fds.resize(fd_count, 0_i32);
        if data_bytes != 0 {
            // Never expose userspace as a Rust slice. A sibling sharing this
            // address space may mutate or unmap the control buffer while the
            // syscall runs; take one bounded owned snapshot, then parse only
            // kernel memory.
            capability
                .read_into(
                    data_addr as *const u8,
                    &mut bytemuck::cast_slice_mut::<i32, u8>(&mut raw_fds)[..data_bytes],
                )
                .map_err(map_usercopy_error)?;
        }
        for fd in raw_fds {
            if fd < 0 {
                return Err(AxError::BadFileDescriptor);
            }
            let description = get_file_description_for_scm(fd)?;

            fds.push(description);
        }
        Ok(())
    }

    pub fn from_rights(fds: Vec<ScmDescriptorCustody>) -> AxResult<Option<CMsgData>> {
        if fds.is_empty() {
            return Ok(None);
        }
        let charge = size_of::<Self>()
            .checked_add(
                fds.len()
                    .checked_mul(SCM_RIGHTS_FD_QUEUE_CHARGE)
                    .ok_or(AxError::NoMemory)?,
            )
            .and_then(|charge| {
                fds.capacity()
                    .checked_mul(size_of::<ScmDescriptorCustody>())
                    .and_then(|storage| charge.checked_add(storage))
            })
            .ok_or(AxError::NoMemory)?;
        let rights = admit_scm_rights(fds)?;
        Ok(Some(CMsgData::new_peekable(
            try_box(Self::Rights(rights))?,
            charge,
            Self::clone_for_peek,
        )?))
    }

    fn clone_for_peek(value: &Self) -> AxResult<Self> {
        match value {
            Self::Rights(rights) => Ok(Self::Rights(
                rights.try_peek().map_err(map_scm_rights_error)?,
            )),
            Self::Credentials { pid, uid, gid } => Ok(Self::Credentials {
                pid: *pid,
                uid: *uid,
                gid: *gid,
            }),
            Self::SctpSend {
                stream,
                flags,
                ppid,
                context,
                pr_policy,
                pr_value,
            } => Ok(Self::SctpSend {
                stream: *stream,
                flags: *flags,
                ppid: *ppid,
                context: *context,
                pr_policy: *pr_policy,
                pr_value: *pr_value,
            }),
            Self::DccpPriority(priority) => Ok(Self::DccpPriority(*priority)),
        }
    }

    /// Builds an automatic `SCM_CREDENTIALS` control message for SO_PASSCRED.
    pub fn credentials(pid: u32, uid: u32, gid: u32) -> AxResult<CMsgData> {
        CMsgData::new_peekable(
            try_box(Self::Credentials { pid, uid, gid })?,
            size_of::<Self>(),
            Self::clone_for_peek,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RightsPushResult {
    pub installed: usize,
    pub published: bool,
}

pub struct CMsgBuilder<'a> {
    capability: UserMemoryCapability,
    hdr: UserPtr<cmsghdr>,
    len: &'a mut usize,
    capacity: usize,
    pid_namespace: Arc<crate::task::PidNamespace>,
    user_namespace: Arc<crate::task::UserNamespace>,
}

impl<'a> CMsgBuilder<'a> {
    pub fn new(
        capability: UserMemoryCapability,
        msg: UserPtr<cmsghdr>,
        len: &'a mut usize,
        pid_namespace: Arc<crate::task::PidNamespace>,
        user_namespace: Arc<crate::task::UserNamespace>,
    ) -> Self {
        let capacity = *len;
        *len = 0;
        Self {
            capability,
            hdr: msg,
            len,
            capacity,
            pid_namespace,
            user_namespace,
        }
    }

    /// Publishes the longest SCM_RIGHTS prefix that fits both the control
    /// buffer and the receiver's fd-number limit.
    ///
    /// Once the socket payload has been consumed, Linux treats user-control
    /// faults, fd exhaustion, and ancillary allocation failure as control
    /// truncation. Accordingly this method never propagates those failures;
    /// it either publishes a fully described non-empty cmsg or publishes
    /// nothing. The returned count tells the caller when to set MSG_CTRUNC.
    pub fn push_rights(&mut self, fds: &[ScmDescriptorCustody], cloexec: bool) -> RightsPushResult {
        let Some(remaining) = self.capacity.checked_sub(*self.len) else {
            return RightsPushResult::default();
        };
        let Some(header_len) = cmsg_align(cmsg_header_len()) else {
            return RightsPushResult::default();
        };
        let Some(body_capacity) = remaining.checked_sub(header_len) else {
            return RightsPushResult::default();
        };
        let count = fds.len().min(body_capacity / size_of::<i32>());
        if count == 0 {
            return RightsPushResult::default();
        }

        let base = self.hdr.address().as_usize();
        let Some(data_addr) = base.checked_add(header_len) else {
            return RightsPushResult::default();
        };

        // Linux copies each number before fd_install. Publish one alias at a
        // time so a fault in a later integer preserves the visible prefix,
        // while CLONE_FILES siblings cannot guess any not-yet-copied slot.
        let mut installed = 0usize;
        for (index, description) in fds[..count].iter().enumerate() {
            let Ok(Some(reservation)) = try_reserve_fd(cloexec) else {
                break;
            };
            let fd = reservation.fd();
            let Some(offset) = index.checked_mul(size_of::<i32>()) else {
                break;
            };
            let Some(dst) = data_addr.checked_add(offset) else {
                break;
            };
            if self.capability.write_value(dst as *mut i32, fd).is_err()
                || reservation
                    .publish(description.description().clone())
                    .is_err()
            {
                break;
            }
            installed += 1;
        }
        if installed == 0 {
            return RightsPushResult::default();
        }

        let body_len = installed * size_of::<i32>();
        let Some(message_len) = cmsg_len(body_len) else {
            return RightsPushResult {
                installed,
                published: false,
            };
        };
        let Some(message_space) = cmsg_space(body_len) else {
            return RightsPushResult {
                installed,
                published: false,
            };
        };
        // Linux may publish a final cmsg in CMSG_LEN bytes when the caller did
        // not provide the trailing CMSG_SPACE padding.
        let used = message_space.min(remaining);
        let Some(next) = base.checked_add(used) else {
            return RightsPushResult {
                installed,
                published: false,
            };
        };

        let hdr = cmsghdr {
            cmsg_len: message_len,
            cmsg_level: SOL_SOCKET as _,
            cmsg_type: SCM_RIGHTS as _,
        };
        // `cmsghdr` has no Rust padding on the supported ABI; the source is
        // fully initialized above, so use the audited byte-copy entry point.
        if self
            .capability
            .write_abi_value(base as *mut cmsghdr, hdr)
            .is_err()
        {
            // Linux has already installed the fd prefix at this point. Keep it
            // even though the control header itself could not be published;
            // msg_controllen remains zero.
            return RightsPushResult {
                installed,
                published: false,
            };
        }

        self.hdr = UserPtr::from(next);
        *self.len += used;
        RightsPushResult {
            installed,
            published: true,
        }
    }

    /// Publishes one fixed-size SCM_CREDENTIALS message when it fits.  Unlike
    /// SCM_RIGHTS, credentials allocate neither descriptors nor queued state:
    /// a short or unreadable control buffer is simply reported as MSG_CTRUNC
    /// by the caller after the payload has been consumed.
    pub fn push_credentials(&mut self, pid: u32, uid: u32, gid: u32) -> bool {
        let Some(remaining) = self.capacity.checked_sub(*self.len) else {
            return false;
        };
        let Some(message_len) = cmsg_len(size_of::<ucred>()) else {
            return false;
        };
        let Some(message_space) = cmsg_space(size_of::<ucred>()) else {
            return false;
        };
        if remaining < message_len {
            return false;
        }
        let base = self.hdr.address().as_usize();
        let Some(header_len) = cmsg_align(cmsg_header_len()) else {
            return false;
        };
        let Some(data_addr) = base.checked_add(header_len) else {
            return false;
        };
        // Transport identities are kernel-wide; only the receiving ABI
        // boundary projects them into the caller's PID namespace.
        let pid = super::socket_credential_pid(&self.pid_namespace, pid);
        let uid = tk_linux_cred::Kuid::from_raw(uid)
            .map(|uid| self.user_namespace.from_kuid_munged(uid))
            .unwrap_or(tk_linux_cred::USER_NAMESPACE_OVERFLOW_ID);
        let gid = tk_linux_cred::Kgid::from_raw(gid)
            .map(|gid| self.user_namespace.from_kgid_munged(gid))
            .unwrap_or(tk_linux_cred::USER_NAMESPACE_OVERFLOW_ID);
        let Some((header, credentials)) = credentials_cmsg(pid, uid, gid) else {
            return false;
        };
        debug_assert_eq!(header.cmsg_len, message_len);
        // Copy the payload before the header.  A fault leaves msg_controllen
        // at its previous value and therefore cannot advertise an incomplete
        // ancillary message.
        if self
            .capability
            .write_abi_value(data_addr as *mut ucred, credentials)
            .is_err()
            || self
                .capability
                .write_abi_value(base as *mut cmsghdr, header)
                .is_err()
        {
            return false;
        }
        let used = message_space.min(remaining);
        let Some(next) = base.checked_add(used) else {
            return false;
        };
        self.hdr = UserPtr::from(next);
        *self.len += used;
        true
    }

    /// Publish fixed ancillary data, including a fitting prefix on truncation.
    /// A false result tells the caller to set MSG_CTRUNC.
    pub fn push_fixed(&mut self, level: u32, kind: u32, payload: &[u8]) -> bool {
        let Some(remaining) = self.capacity.checked_sub(*self.len) else {
            return false;
        };
        let Some(message_len) = cmsg_len(payload.len()) else {
            return false;
        };
        let Some(message_space) = cmsg_space(payload.len()) else {
            return false;
        };
        let base = self.hdr.address().as_usize();
        let Some(header_len) = cmsg_align(cmsg_header_len()) else {
            return false;
        };
        if remaining < header_len {
            return false;
        }
        let complete = remaining >= message_len;
        let message_len = message_len.min(remaining);
        let payload = &payload[..message_len - header_len];
        let Some(data_addr) = base.checked_add(header_len) else {
            return false;
        };
        if self.capability.write_bytes(data_addr, payload).is_err()
            || self
                .capability
                .write_abi_value(
                    base as *mut cmsghdr,
                    cmsghdr {
                        cmsg_len: message_len,
                        cmsg_level: level as _,
                        cmsg_type: kind as _,
                    },
                )
                .is_err()
        {
            return false;
        }
        let used = message_space.min(remaining);
        let Some(next) = base.checked_add(used) else {
            return false;
        };
        self.hdr = UserPtr::from(next);
        *self.len += used;
        complete
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmsg_lengths_match_linux_native_alignment() {
        assert_eq!(cmsg_len(0), Some(size_of::<cmsghdr>()));
        assert_eq!(cmsg_len(size_of::<i32>()), Some(size_of::<cmsghdr>() + 4));
        assert_eq!(
            cmsg_space(size_of::<i32>()),
            cmsg_align(size_of::<cmsghdr>()).and_then(|header| header.checked_add(8))
        );
    }

    #[test]
    fn rights_limit_is_linux_scm_max_fd() {
        assert_eq!(SCM_MAX_FD, 253);
    }

    #[test]
    fn credentials_cmsg_has_linux_header_and_preserves_kernel_identity() {
        let (header, credentials) = credentials_cmsg(0, 0, 0).unwrap();
        assert_eq!(header.cmsg_len, cmsg_len(size_of::<ucred>()).unwrap());
        assert_eq!(header.cmsg_level as u32, SOL_SOCKET);
        assert_eq!(header.cmsg_type as u32, SCM_CREDENTIALS);
        assert_eq!(credentials.pid, 0);
        assert_eq!(credentials.uid, 0);
        assert_eq!(credentials.gid, 0);
    }
}
