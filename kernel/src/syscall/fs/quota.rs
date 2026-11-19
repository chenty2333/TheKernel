//! Linux quota-control ABI backed by each VFS mount root.
use core::ffi::c_char;

use axerrno::{AxError, AxResult, LinuxError};
use axfs_ng_vfs::{FsPathBuf, Location, NodeType};
use axtask::current;
use linux_raw_sys::general::{AT_FDCWD, CAP_SYS_ADMIN};
use tk_linux_cred::Kgid;
use tk_linux_usercopy::{
    UserMemory, UserMemoryContext, vm_load, vm_load_until_nul, vm_write_slice,
};

use super::ctl::validate_pathname;
use crate::{
    file::{
        Directory, File, ResolveAtResult, get_file_like,
        permission::VfsSecurityContext,
        quota::{
            self, LockedQuota, QC_INO_COUNT, QC_INO_HARD, QC_INO_SOFT, QC_INO_TIMER, QC_INO_WARNS,
            QC_RT_SPACE, QC_RT_SPC_HARD, QC_RT_SPC_SOFT, QC_RT_SPC_TIMER, QC_RT_SPC_WARNS,
            QC_SPACE, QC_SPC_HARD, QC_SPC_SOFT, QC_SPC_TIMER, QC_SPC_WARNS, QC_WARNS_MASK,
            QuotaFormat, QuotaInfoUpdate, QuotaRecord, QuotaState, ROOT_SQUASH_FLAG, qbtos, stoqb,
        },
        resolve_at_with_security,
    },
    mm::map_usercopy_error,
    task::AsThread,
};

const SUBCMDMASK: u32 = 0xff;
const SUBCMDSHIFT: u32 = 8;
const Q_SYNC: u32 = 0x800001;
const Q_QUOTAON: u32 = 0x800002;
const Q_QUOTAOFF: u32 = 0x800003;
const Q_GETFMT: u32 = 0x800004;
const Q_GETINFO: u32 = 0x800005;
const Q_SETINFO: u32 = 0x800006;
const Q_GETQUOTA: u32 = 0x800007;
const Q_SETQUOTA: u32 = 0x800008;
const Q_GETNEXTQUOTA: u32 = 0x800009;
// The XFS quota family is `XQM_CMD(x)`, i.e. `('X' << 8) + x`
// (include/uapi/linux/dqblk_xfs.h:27-43), so the shifted selector is 0x5801
// through 0x5809 rather than the 0x8000xx range of the Q_* family.
const Q_XQUOTAON: u32 = 0x5801;
const Q_XQUOTAOFF: u32 = 0x5802;
const Q_XGETQUOTA: u32 = 0x5803;
const Q_XSETQLIM: u32 = 0x5804;
const Q_XGETQSTAT: u32 = 0x5805;
const Q_XQUOTARM: u32 = 0x5806;
const Q_XQUOTASYNC: u32 = 0x5807;
const Q_XGETQSTATV: u32 = 0x5808;
const Q_XGETNEXTQUOTA: u32 = 0x5809;
// `fs_disk_quota.d_fieldmask` (include/uapi/linux/dqblk_xfs.h:56-104).
const FS_DQ_ISOFT: u32 = 1 << 0;
const FS_DQ_IHARD: u32 = 1 << 1;
const FS_DQ_BSOFT: u32 = 1 << 2;
const FS_DQ_BHARD: u32 = 1 << 3;
const FS_DQ_RTBSOFT: u32 = 1 << 4;
const FS_DQ_RTBHARD: u32 = 1 << 5;
const FS_DQ_BTIMER: u32 = 1 << 6;
const FS_DQ_ITIMER: u32 = 1 << 7;
const FS_DQ_RTBTIMER: u32 = 1 << 8;
const FS_DQ_BWARNS: u32 = 1 << 9;
const FS_DQ_IWARNS: u32 = 1 << 10;
const FS_DQ_RTBWARNS: u32 = 1 << 11;
const FS_DQ_BCOUNT: u32 = 1 << 12;
const FS_DQ_ICOUNT: u32 = 1 << 13;
const FS_DQ_RTBCOUNT: u32 = 1 << 14;
const FS_DQ_BIGTIME: u32 = 1 << 15;
// `fs_quota_stat.qs_flags` (include/uapi/linux/dqblk_xfs.h:137-145).
const FS_QUOTA_UDQ_ACCT: u16 = 1 << 0;
const FS_QUOTA_UDQ_ENFD: u16 = 1 << 1;
const FS_QUOTA_GDQ_ACCT: u16 = 1 << 2;
const FS_QUOTA_GDQ_ENFD: u16 = 1 << 3;
const FS_QUOTA_PDQ_ACCT: u16 = 1 << 4;
const FS_QUOTA_PDQ_ENFD: u16 = 1 << 5;
// `fs_disk_quota.d_flags` / `d_version` and the two stat versions
// (include/uapi/linux/dqblk_xfs.h:52, :147-157).
const FS_USER_QUOTA: i8 = 1 << 0;
const FS_PROJ_QUOTA: i8 = 1 << 1;
const FS_GROUP_QUOTA: i8 = 1 << 2;
const FS_DQUOT_VERSION: i8 = 1;
const FS_QSTAT_VERSION: i8 = 1;
// `quota_btobb()`/`quota_bbtob()`: fs_disk_quota counts 512-byte basic blocks
// while the VFS quota structures count bytes (fs/quota/quota.c:522-532).
const XFS_BB_SHIFT: u32 = 9;
const QFMT_VFS_V1: u32 = 4;
const QFMT_VFS_OLD: u32 = 1;
const QIF_BLIMITS: u32 = 1;
const QIF_SPACE: u32 = 2;
const QIF_ILIMITS: u32 = 4;
const QIF_INODES: u32 = 8;
const QIF_BTIME: u32 = 16;
const QIF_ITIME: u32 = 32;
const QIF_BGRACE: u32 = 1;
const QIF_IGRACE: u32 = 2;
const QIF_FLAGS: u32 = 4;
/// `FS_DQ_WARNS_MASK` / `FS_DQ_TIMER_MASK`
/// (include/uapi/linux/dqblk_xfs.h:108-113): the two groups
/// `quota_setxquota()` diverts to `->set_info()` for the superuser dquot.
const FS_DQ_TIMER_MASK: u32 = FS_DQ_BTIMER | FS_DQ_ITIMER | FS_DQ_RTBTIMER;
const FS_DQ_WARNS_MASK: u32 = FS_DQ_BWARNS | FS_DQ_IWARNS | FS_DQ_RTBWARNS;
/// `copy_from_xfs_dqblk()`'s selector table, in the order that function tests
/// them (fs/quota/quota.c:571-597).  `FS_DQ_BIGTIME` is deliberately absent:
/// it is a timer-width flag, not a field selector, so it selects nothing.
const XFS_QC_SELECTORS: [(u32, u32); 15] = [
    (FS_DQ_ISOFT, QC_INO_SOFT),
    (FS_DQ_IHARD, QC_INO_HARD),
    (FS_DQ_BSOFT, QC_SPC_SOFT),
    (FS_DQ_BHARD, QC_SPC_HARD),
    (FS_DQ_RTBSOFT, QC_RT_SPC_SOFT),
    (FS_DQ_RTBHARD, QC_RT_SPC_HARD),
    (FS_DQ_BTIMER, QC_SPC_TIMER),
    (FS_DQ_ITIMER, QC_INO_TIMER),
    (FS_DQ_RTBTIMER, QC_RT_SPC_TIMER),
    (FS_DQ_BWARNS, QC_SPC_WARNS),
    (FS_DQ_IWARNS, QC_INO_WARNS),
    (FS_DQ_RTBWARNS, QC_RT_SPC_WARNS),
    (FS_DQ_BCOUNT, QC_SPACE),
    (FS_DQ_ICOUNT, QC_INO_COUNT),
    (FS_DQ_RTBCOUNT, QC_RT_SPACE),
];
const DQBLK_VALID_MASK: u32 =
    QIF_BLIMITS | QIF_SPACE | QIF_ILIMITS | QIF_INODES | QIF_BTIME | QIF_ITIME;
const DQINFO_VALID_MASK: u32 = QIF_BGRACE | QIF_IGRACE | QIF_FLAGS;
// `DQF_SETINFO_MASK` is DQF_ROOT_SQUASH: the only quota-info flag a
// Q_SETINFO caller may set.  DQF_SYS_FILE is reported by Q_GETINFO but is
// owned by the kernel.
const DQF_SETINFO_MASK: u32 = ROOT_SQUASH_FLAG;
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct IfDqblk {
    bhardlimit: u64,
    bsoftlimit: u64,
    curspace: u64,
    ihardlimit: u64,
    isoftlimit: u64,
    curinodes: u64,
    btime: u64,
    itime: u64,
    valid: u32,
    _pad: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct IfDqinfo {
    bgrace: u64,
    igrace: u64,
    flags: u32,
    valid: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct IfNextDqblk {
    bhardlimit: u64,
    bsoftlimit: u64,
    curspace: u64,
    ihardlimit: u64,
    isoftlimit: u64,
    curinodes: u64,
    btime: u64,
    itime: u64,
    valid: u32,
    id: u32,
}
/// `struct fs_disk_quota` (include/uapi/linux/dqblk_xfs.h:105-131): 112 bytes
/// of limits, usage and expiry timers in 512-byte basic blocks.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct XfsDiskQuota {
    d_version: i8,
    d_flags: i8,
    d_fieldmask: u16,
    d_id: u32,
    d_blk_hardlimit: u64,
    d_blk_softlimit: u64,
    d_ino_hardlimit: u64,
    d_ino_softlimit: u64,
    d_bcount: u64,
    d_icount: u64,
    d_itimer: i32,
    d_btimer: i32,
    d_iwarns: u16,
    d_bwarns: u16,
    d_itimer_hi: i8,
    d_btimer_hi: i8,
    d_rtbtimer_hi: i8,
    d_padding2: i8,
    d_rtb_hardlimit: u64,
    d_rtb_softlimit: u64,
    d_rtbcount: u64,
    d_rtbtimer: i32,
    d_rtbwarns: u16,
    d_padding3: i16,
    d_padding4: [i8; 8],
}
/// `struct fs_qfilestat` (include/uapi/linux/dqblk_xfs.h:159-163).
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct XfsQfFileStat {
    qfs_ino: u64,
    qfs_nblks: u64,
    qfs_nextents: u32,
    _pad: u32,
}
/// `struct fs_quota_stat` (include/uapi/linux/dqblk_xfs.h:165-177): the
/// Q_XGETQSTAT layout, which has room for user and group quotas only.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct XfsQuotaStat {
    qs_version: i8,
    /// The compiler's padding byte before the 2-byte-aligned `qs_flags`.
    _pad0: u8,
    qs_flags: u16,
    qs_pad: i8,
    /// The three compiler-owned padding bytes between `qs_pad` and the
    /// 8-byte-aligned `qs_uquota`, and the four that align the whole struct to
    /// 8 bytes.  Both are spelled out so the type has no implicit padding and
    /// can be written to user memory by value.
    _padding: [u8; 3],
    qs_uquota: XfsQfFileStat,
    qs_gquota: XfsQfFileStat,
    qs_incoredqs: u32,
    qs_btimelimit: i32,
    qs_itimelimit: i32,
    qs_rtbtimelimit: i32,
    qs_bwarnlimit: u16,
    qs_iwarnlimit: u16,
    _tail: [u8; 4],
}
/// `struct fs_qfilestatv` (include/uapi/linux/dqblk_xfs.h:187-192).
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct XfsQfFileStatV {
    qfs_ino: u64,
    qfs_nblks: u64,
    qfs_nextents: u32,
    qfs_pad: u32,
}
/// `struct fs_quota_statv` (include/uapi/linux/dqblk_xfs.h:183-200): the
/// versioned layout used by Q_XGETQSTATV, with a project entry and
/// self-describing padding.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct XfsQuotaStatV {
    qs_version: i8,
    qs_pad1: u8,
    qs_flags: u16,
    qs_incoredqs: u32,
    qs_uquota: XfsQfFileStatV,
    qs_gquota: XfsQfFileStatV,
    qs_pquota: XfsQfFileStatV,
    qs_btimelimit: i32,
    qs_itimelimit: i32,
    qs_rtbtimelimit: i32,
    qs_bwarnlimit: u16,
    qs_iwarnlimit: u16,
    qs_rtbwarnlimit: u16,
    qs_pad3: u16,
    qs_pad4: u32,
    qs_pad2: [u64; 7],
}
fn quota_type(cmd: u32) -> AxResult<usize> {
    match cmd & SUBCMDMASK {
        0..=2 => Ok((cmd & SUBCMDMASK) as usize),
        _ => Err(AxError::InvalidInput),
    }
}

/// Linux passes `quotactl` commands through `QCMD(command, type)`: the low
/// byte is the quota type and the remaining bits are the command selector.
const fn quota_command(cmd: u32) -> u32 {
    cmd >> SUBCMDSHIFT
}
fn admin() -> AxResult<()> {
    current()
        .as_thread()
        .has_effective_capability(CAP_SYS_ADMIN)
        .then_some(())
        .ok_or_else(|| LinuxError::EPERM.into())
}
fn may_read(ty: usize, id: u32) -> bool {
    // Linux `check_quotactl_permission()` (fs/quota/quota.c:122-135) compares
    // the caller's *effective* IDs, not the fsuid/fsgid.
    let task = current();
    let thread = task.as_thread();
    let cred = thread.current_cred();
    let ids = cred.ids();
    thread.has_effective_capability(CAP_SYS_ADMIN)
        || (ty == 0 && ids.euid.into_raw() == id)
        || (ty == 1
            && (ids.egid.into_raw() == id
                || Kgid::from_raw(id).is_some_and(|gid| cred.groups().contains(gid))))
}
/// `lookup_bdev()` followed by `user_get_super()`: the `special` argument of
/// `quotactl` names a block device, and the filesystem the command operates on
/// is whichever live superblock is backed by that device.
///
///   error = kern_path(pathname, LOOKUP_FOLLOW, &path);      /* ENOENT, ... */
///   if (!S_ISBLK(inode->i_mode)) { error = -ENOTBLK; ... }
///   if (!may_open_dev(&path))    { error = -EACCES;  ... }
///   sb = user_get_super(dev, excl); if (!sb) return ERR_PTR(-ENODEV);
fn root_for_device<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    ptr: *const c_char,
) -> AxResult<Location> {
    let bytes = vm_load_until_nul(memory, ptr.cast()).map_err(map_usercopy_error)?;
    // lookup_bdev(): `if (!pathname || !*pathname) return -EINVAL;`
    if bytes.is_empty() {
        return Err(AxError::InvalidInput);
    }
    let path = FsPathBuf::from_vec(bytes);
    validate_pathname(&path)?;
    let security = VfsSecurityContext::new(current().as_thread().current_cred());
    let loc = match resolve_at_with_security(AT_FDCWD, Some(&path), 0, &security)? {
        ResolveAtResult::File(loc) => loc,
        ResolveAtResult::Other(_) => return Err(AxError::InvalidInput),
    };
    let metadata = loc.metadata()?;
    let is_block_device = metadata.node_type == NodeType::BlockDevice;
    let nodev = crate::mounts::is_nodev(&loc)?;
    let superblock = if is_block_device && !nodev {
        crate::mounts::mounted_root_location(metadata.rdev).ok()
    } else {
        None
    };
    match linux_vfs::admit_quota_device(is_block_device, nodev, superblock.is_some()) {
        Ok(()) => Ok(superblock.expect("admitted device has a superblock")),
        Err(linux_vfs::QuotaDeviceReject::NotBlockDevice) => Err(LinuxError::ENOTBLK.into()),
        Err(linux_vfs::QuotaDeviceReject::Nodev) => Err(AxError::PermissionDenied),
        Err(linux_vfs::QuotaDeviceReject::NoSuperblock) => Err(LinuxError::ENODEV.into()),
    }
}

/// Resolves the `Q_QUOTAON` quota-file path.  Linux resolves it in the syscall
/// before the superblock lookup and reports a failure only from
/// `quota_quotaon()`, after the provider and permission decisions.
fn quota_file_for_on<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    addr: usize,
) -> AxResult<Location> {
    let path = vm_load_until_nul(memory, addr as *const u8).map_err(map_usercopy_error)?;
    if path.is_empty() {
        return Err(LinuxError::ENOENT.into());
    }
    let path = FsPathBuf::from_vec(path);
    validate_pathname(&path)?;
    let security = VfsSecurityContext::new(current().as_thread().current_cred());
    match resolve_at_with_security(AT_FDCWD, Some(&path), 0, &security)? {
        ResolveAtResult::File(file) => Ok(file),
        ResolveAtResult::Other(_) => Err(AxError::InvalidInput),
    }
}

fn location_for_fd(fd: i32) -> AxResult<Location> {
    let file = get_file_like(fd)?;
    let loc = if let Some(file) = file.downcast_ref::<File>() {
        file.inner().location().clone()
    } else if let Some(dir) = file.downcast_ref::<Directory>() {
        dir.inner().clone()
    } else {
        // A descriptor with no path - a pipe, socket or anonymous inode - has
        // no mount to name.  Linux reaches do_quotactl() through the
        // descriptor's mount and reports the missing provider as ENOSYS.
        return Err(AxError::Unsupported);
    };
    Ok(loc)
}
fn read_struct<M: UserMemory + ?Sized, T: bytemuck::Pod>(
    memory: &mut UserMemoryContext<'_, M>,
    addr: usize,
) -> AxResult<T> {
    // `copy_from_user()` on a NULL pointer is EFAULT, and every caller reaches
    // this helper only after the command's own validation.
    if addr == 0 {
        return Err(LinuxError::EFAULT.into());
    }
    let bytes = vm_load(memory, addr as *const u8, core::mem::size_of::<T>())
        .map_err(map_usercopy_error)?;
    Ok(bytemuck::pod_read_unaligned(&bytes))
}
fn write_struct<M: UserMemory + ?Sized, T: bytemuck::NoUninit>(
    memory: &mut UserMemoryContext<'_, M>,
    addr: usize,
    value: &T,
) -> AxResult<()> {
    // See `read_struct()`: a NULL destination is EFAULT before any copy.
    if addr == 0 {
        return Err(LinuxError::EFAULT.into());
    }
    vm_write_slice(memory, addr as *mut u8, bytemuck::bytes_of(value)).map_err(map_usercopy_error)
}
/// `quota_btobb()` (fs/quota/quota.c:534-537): bytes to 512-byte basic
/// blocks, rounding up.
const fn xfs_blocks_from_bytes(bytes: u64) -> u64 {
    bytes.saturating_add((1 << XFS_BB_SHIFT) - 1) >> XFS_BB_SHIFT
}
/// `quota_bbtob()` (fs/quota/quota.c:529-532): basic blocks back to bytes.
const fn xfs_bytes_from_blocks(blocks: u64) -> u64 {
    blocks << XFS_BB_SHIFT
}
/// `do_set_dqblk()`'s `if (di->d_fieldmask & ~VFS_QC_MASK) return -EINVAL;`
/// (fs/quota/dquot.c:2740-2754) seen through `copy_from_xfs_dqblk()`
/// (fs/quota/quota.c:546-597), which translates each XFS selector into one
/// `QC_*` bit.  `VFS_QC_MASK` is exactly the block- and inode-limit, accounting
/// and grace selectors, so the realtime groups, every warning count and the
/// realtime block count are rejected instead of silently accepted.
/// `FS_DQ_BIGTIME` is a timer-width flag rather than a selector and maps to no
/// `QC_*` bit, which is why it is allowed through.
fn qc_mask_from_xfs(fieldmask: u16) -> u32 {
    let fieldmask = u32::from(fieldmask);
    let mut qc = 0;
    for (xfs, bit) in XFS_QC_SELECTORS {
        if fieldmask & xfs != 0 {
            qc |= bit;
        }
    }
    qc
}
/// `copy_from_if_dqblk()`'s fieldmask translation
/// (fs/quota/quota.c:213-224).  A set bit which `struct if_dqblk` does not
/// define selects nothing, exactly like Linux.
fn qc_mask_from_if(valid: u32) -> u32 {
    let mut qc = 0;
    if valid & QIF_BLIMITS != 0 {
        qc |= QC_SPC_SOFT | QC_SPC_HARD;
    }
    if valid & QIF_SPACE != 0 {
        qc |= QC_SPACE;
    }
    if valid & QIF_ILIMITS != 0 {
        qc |= QC_INO_SOFT | QC_INO_HARD;
    }
    if valid & QIF_INODES != 0 {
        qc |= QC_INO_COUNT;
    }
    if valid & QIF_BTIME != 0 {
        qc |= QC_SPC_TIMER;
    }
    if valid & QIF_ITIME != 0 {
        qc |= QC_INO_TIMER;
    }
    qc
}
/// `copy_from_xfs_dqblk_ts()` (fs/quota/quota.c:539-545): a 40-bit quota timer
/// is `(u32)timer | (s64)timer_hi << 32` only when `FS_DQ_BIGTIME` is set;
/// otherwise the 32-bit low half is sign extended.
const fn xfs_timer_from_wire(low: i32, high: i8, fieldmask: u16) -> u64 {
    if fieldmask & FS_DQ_BIGTIME as u16 != 0 {
        (low as u32 as u64) | ((high as i64 as u64) << 32)
    } else {
        low as i64 as u64
    }
}
/// `copy_from_xfs_dqblk()` as a whole (fs/quota/quota.c:546-597).
fn if_dqblk_from_xfs(src: &XfsDiskQuota) -> QuotaRecord {
    QuotaRecord {
        bhardlimit: xfs_bytes_from_blocks(src.d_blk_hardlimit),
        bsoftlimit: xfs_bytes_from_blocks(src.d_blk_softlimit),
        curspace: xfs_bytes_from_blocks(src.d_bcount),
        ihardlimit: src.d_ino_hardlimit,
        isoftlimit: src.d_ino_softlimit,
        curinodes: src.d_icount,
        btime: xfs_timer_from_wire(src.d_btimer, src.d_btimer_hi, src.d_fieldmask),
        itime: xfs_timer_from_wire(src.d_itimer, src.d_itimer_hi, src.d_fieldmask),
    }
}
/// `copy_to_if_dqblk()` (fs/quota/quota.c:186-198) publishes the byte-unit
/// block limits as whole 1024-byte quota blocks (`stoqb()`); every other field
/// is already in the unit `struct if_dqblk` declares.
fn if_dqblk_wire(record: &QuotaRecord) -> IfDqblk {
    IfDqblk {
        bhardlimit: stoqb(record.bhardlimit),
        bsoftlimit: stoqb(record.bsoftlimit),
        curspace: record.curspace,
        ihardlimit: record.ihardlimit,
        isoftlimit: record.isoftlimit,
        curinodes: record.curinodes,
        btime: record.btime,
        itime: record.itime,
        valid: DQBLK_VALID_MASK,
        _pad: 0,
    }
}
/// `copy_from_if_dqblk()` (fs/quota/quota.c:200-224) for a `Q_SETQUOTA`
/// request.  `d_fieldmask` is rebuilt from `dqb_valid` only, so a set bit with
/// no meaning in `struct if_dqblk` is dropped rather than rejected, and the
/// block limits arrive in 1024-byte units.
fn if_dqblk_from_wire(wire: IfDqblk) -> QuotaRecord {
    QuotaRecord {
        bhardlimit: qbtos(wire.bhardlimit),
        bsoftlimit: qbtos(wire.bsoftlimit),
        curspace: wire.curspace,
        ihardlimit: wire.ihardlimit,
        isoftlimit: wire.isoftlimit,
        curinodes: wire.curinodes,
        btime: wire.btime,
        itime: wire.itime,
    }
}
/// `quota_getnextquota()`'s output (fs/quota/quota.c:377-399): "struct
/// if_nextdqblk is a superset of struct if_dqblk", so the same conversion
/// applies and only the identifier is added.
fn if_next_dqblk_wire(record: &QuotaRecord, id: u32) -> IfNextDqblk {
    let wire = if_dqblk_wire(record);
    IfNextDqblk {
        bhardlimit: wire.bhardlimit,
        bsoftlimit: wire.bsoftlimit,
        curspace: wire.curspace,
        ihardlimit: wire.ihardlimit,
        isoftlimit: wire.isoftlimit,
        curinodes: wire.curinodes,
        btime: wire.btime,
        itime: wire.itime,
        valid: wire.valid,
        id,
    }
}
/// `copy_to_xfs_dqblk()` (fs/quota/quota.c:672-701).
fn xfs_disk_quota(record: &QuotaRecord, ty: usize, id: u32) -> XfsDiskQuota {
    let bigtime = record.btime > i32::MAX as u64
        || record.btime < i32::MIN as i64 as u64
        || record.itime > i32::MAX as u64
        || record.itime < i32::MIN as i64 as u64;
    let (btimer_hi, itimer_hi) = if bigtime {
        ((record.btime >> 32) as i8, (record.itime >> 32) as i8)
    } else {
        (0, 0)
    };
    XfsDiskQuota {
        d_version: FS_DQUOT_VERSION,
        d_flags: match ty {
            0 => FS_USER_QUOTA,
            2 => FS_PROJ_QUOTA,
            _ => FS_GROUP_QUOTA,
        },
        d_fieldmask: if bigtime { FS_DQ_BIGTIME as u16 } else { 0 },
        d_id: id,
        d_blk_hardlimit: xfs_blocks_from_bytes(record.bhardlimit),
        d_blk_softlimit: xfs_blocks_from_bytes(record.bsoftlimit),
        d_ino_hardlimit: record.ihardlimit,
        d_ino_softlimit: record.isoftlimit,
        d_bcount: xfs_blocks_from_bytes(record.curspace),
        d_icount: record.curinodes,
        d_itimer: record.itime as u32 as i32,
        d_btimer: record.btime as u32 as i32,
        d_itimer_hi: itimer_hi,
        d_btimer_hi: btimer_hi,
        ..Default::default()
    }
}
/// `quota_state_to_flags()` (include/linux/quota.h): one accounting bit and one
/// enforcement bit per active quota type.  Every TheKernel activation is a
/// `dquot_load_quota_inode(..., DQUOT_USAGE_ENABLED | DQUOT_LIMITS_ENABLED)`,
/// so an enabled type reports both.
fn xfs_state_flags(data: &LockedQuota<'_>) -> u16 {
    let mut flags = 0;
    for (ty, bits) in [
        FS_QUOTA_UDQ_ACCT | FS_QUOTA_UDQ_ENFD,
        FS_QUOTA_GDQ_ACCT | FS_QUOTA_GDQ_ENFD,
        FS_QUOTA_PDQ_ACCT | FS_QUOTA_PDQ_ENFD,
    ]
    .into_iter()
    .enumerate()
    {
        if data.is_enabled(ty) {
            flags |= bits;
        }
    }
    flags
}
fn xfs_quota_stat(data: &LockedQuota<'_>, ty: usize) -> XfsQuotaStat {
    let file = |ty: usize| -> XfsQfFileStat {
        match data.file_stat(ty) {
            Some([ino, nblks, nextents]) => XfsQfFileStat {
                qfs_ino: ino,
                qfs_nblks: nblks,
                qfs_nextents: nextents as u32,
                _pad: 0,
            },
            None => XfsQfFileStat::default(),
        }
    };
    // `quota_getstate()` (fs/quota/quota.c:377-425): project-quota storage is
    // reported in the group slot only while group accounting is disabled,
    // because `fs_quota_stat` has no third slot.
    let gquota = if data.is_enabled(1) { file(1) } else { file(2) };
    XfsQuotaStat {
        qs_version: FS_QSTAT_VERSION,
        _pad0: 0,
        qs_flags: xfs_state_flags(data),
        qs_pad: 0,
        _padding: [0; 3],
        _tail: [0; 4],
        qs_uquota: file(0),
        qs_gquota: gquota,
        qs_incoredqs: 0,
        qs_btimelimit: data.info(ty).bgrace as u32 as i32,
        qs_itimelimit: data.info(ty).igrace as u32 as i32,
        qs_rtbtimelimit: 0,
        qs_bwarnlimit: 0,
        qs_iwarnlimit: 0,
    }
}
fn xfs_quota_statv(data: &LockedQuota<'_>, ty: usize) -> XfsQuotaStatV {
    let file = |ty: usize| -> XfsQfFileStatV {
        match data.file_stat(ty) {
            Some([ino, nblks, nextents]) => XfsQfFileStatV {
                qfs_ino: ino,
                qfs_nblks: nblks,
                qfs_nextents: nextents as u32,
                qfs_pad: 0,
            },
            None => XfsQfFileStatV::default(),
        }
    };
    XfsQuotaStatV {
        qs_version: FS_QSTAT_VERSION,
        qs_pad1: 0,
        qs_flags: xfs_state_flags(data),
        qs_incoredqs: 0,
        qs_uquota: file(0),
        qs_gquota: file(1),
        qs_pquota: file(2),
        qs_btimelimit: data.info(ty).bgrace as u32 as i32,
        qs_itimelimit: data.info(ty).igrace as u32 as i32,
        qs_rtbtimelimit: 0,
        qs_bwarnlimit: 0,
        qs_iwarnlimit: 0,
        qs_rtbwarnlimit: 0,
        qs_pad3: 0,
        qs_pad4: 0,
        qs_pad2: [0; 7],
    }
}
/// `do_quotactl()`: provider support, quota-type support, the permission table
/// and then the command itself.
///
///   if (!sb->s_qcop) return -ENOSYS;
///   if (!(sb->s_quota_types & (1 << type))) return -EINVAL;
///   ret = check_quotactl_permission(sb, type, cmd, id);
///   if (ret < 0) return ret;
///   switch (cmd) { ... }
fn quotactl<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    root: Location,
    cmd: u32,
    id: u32,
    addr: usize,
    on_path: AxResult<Location>,
    read_only: bool,
) -> AxResult<isize> {
    let op = quota_command(cmd);
    let ty = quota_type(cmd)?;
    if read_only {
        // `quotactl_fd()` runs `mnt_want_write()` for the commands of
        // `quotactl_cmd_write()` before it ever reads the superblock.
        return Err(AxError::ReadOnlyFilesystem);
    }
    // FAT has no durable project-id representation.  Linux reports a missing
    // quotactl provider here, before it checks permissions.
    if ty == 2 && root.filesystem().name() == "fat" {
        return Err(AxError::OperationNotSupported);
    }
    match linux_vfs::quota_command_privilege(op) {
        linux_vfs::QuotaCommandPrivilege::None => {}
        // Q_GETQUOTA and Q_XGETQUOTA admit the caller's own identifier.
        linux_vfs::QuotaCommandPrivilege::OwnIdentity if may_read(ty, id) => {}
        _ => admin()?,
    }
    let state = QuotaState::for_root(&root)?;
    match op {
        Q_SYNC => {
            // dquot_quota_sync() writes back whatever is active and succeeds
            // when a type is not enabled.
            state.lock().sync()?;
            Ok(0)
        }
        Q_QUOTAON => {
            // quota_quotaon() reports the deferred quota-file lookup error.
            let quota_file = on_path?;
            let format = match id {
                QFMT_VFS_OLD => Some(QuotaFormat::OldV1),
                QFMT_VFS_V1 => Some(QuotaFormat::V2),
                _ => None, // The provider rejects this after checking the quota inode.
            };
            state.enable(&root, ty, quota_file, format)?;
            Ok(0)
        }
        Q_QUOTAOFF => {
            state.lock().disable(ty)?;
            Ok(0)
        }
        Q_GETFMT => {
            let q = state.lock();
            q.require_enabled(ty)?;
            let format = match q.format(ty) {
                QuotaFormat::OldV1 => QFMT_VFS_OLD,
                QuotaFormat::V2 => QFMT_VFS_V1,
            };
            write_struct(memory, addr, &format)?;
            Ok(0)
        }
        Q_GETINFO => {
            let q = state.lock();
            q.require_enabled(ty)?;
            let info = q.info(ty);
            write_struct(
                memory,
                addr,
                &IfDqinfo {
                    bgrace: info.bgrace,
                    igrace: info.igrace,
                    flags: info.flags,
                    valid: DQINFO_VALID_MASK,
                },
            )?;
            Ok(0)
        }
        Q_SETINFO => {
            // quota_setinfo() copies the structure before it validates it.
            let new: IfDqinfo = read_struct(memory, addr)?;
            if new.valid & !DQINFO_VALID_MASK != 0 {
                return Err(AxError::InvalidInput);
            }
            if new.valid & QIF_FLAGS != 0 && new.flags & !DQF_SETINFO_MASK != 0 {
                return Err(AxError::InvalidInput);
            }
            state.lock().set_info(
                ty,
                QuotaInfoUpdate {
                    bgrace: (new.valid & QIF_BGRACE != 0).then_some(new.bgrace),
                    igrace: (new.valid & QIF_IGRACE != 0).then_some(new.igrace),
                    flags: (new.valid & QIF_FLAGS != 0).then_some(new.flags),
                },
            )?;
            Ok(0)
        }
        Q_GETQUOTA => {
            let q = state.lock();
            q.require_enabled(ty)?;
            let record = q.record(ty, id);
            write_struct(memory, addr, &if_dqblk_wire(&record))?;
            Ok(0)
        }
        Q_SETQUOTA => {
            // quota_setquota() copies the structure first; unknown `dqb_valid`
            // bits are ignored rather than rejected.
            let wire: IfDqblk = read_struct(memory, addr)?;
            let record = if_dqblk_from_wire(wire);
            state
                .lock()
                .set_record(ty, id, record, qc_mask_from_if(wire.valid))?;
            Ok(0)
        }
        Q_GETNEXTQUOTA => {
            let q = state.lock();
            q.require_enabled(ty)?;
            // qtree_get_next_id() walks from the requested identifier and
            // reports the smallest entry at or after it; running out of the
            // tree is ENOENT, not ESRCH.
            let (next, record) = q.next_record(ty, id)?;
            write_struct(memory, addr, &if_next_dqblk_wire(&record, next))?;
            Ok(0)
        }
        // The XFS family (`XQM_CMD`) is a distinct wire protocol over the same
        // superblock.  `do_quotactl()` reaches these arms only after the
        // provider, quota-type and permission decisions, and each one mirrors
        // its own copy order (fs/quota/quota.c:624-670, :731-786).
        Q_XQUOTAON | Q_XQUOTAOFF | Q_XQUOTARM => {
            // quota_enable()/quota_disable()/quota_rmxquota() reserve the flag
            // word before they ask for a provider method:
            //   if (copy_from_user(&flags, addr, sizeof(flags))) return -EFAULT;
            //   if (!sb->s_qcop->quota_enable) return -ENOSYS;
            // The dquot provider has neither method unless the filesystem set
            // DQUOT_QUOTA_SYS_FILE (XFS and OCFS2 only), and never has
            // rm_xquota, so a quota-v2 filesystem answers ENOSYS
            // (fs/quota/dquot.c:2602-2613, :2641-2648).
            let _flags: u32 = read_struct(memory, addr)?;
            Err(LinuxError::ENOSYS.into())
        }
        Q_XQUOTASYNC => {
            //   case Q_XQUOTASYNC:
            //           if (sb_rdonly(sb)) return -EROFS;
            //           /* XFS quotas are fully coherent now, making this call a noop */
            //           return 0;
            // `quotactl_cmd_write()` exempts it, so a read-only mount reaches
            // this arm through quotactl_fd() instead of failing with EROFS.
            if crate::mounts::is_readonly(&root)? {
                Err(AxError::ReadOnlyFilesystem)
            } else {
                Ok(0)
            }
        }
        Q_XGETQSTAT | Q_XGETQSTATV => {
            // Both selectors check the provider, then read the state and
            // answer -ENOSYS when no quota type is active; only the V form
            // probes the caller's version word on the way, after the provider
            // check and before the state query (fs/quota/quota.c:497-527 with
            // :466-468, and :434-450 with :369-371):
            //   if (!sb->s_qcop->get_state) return -ENOSYS;
            //   if (copy_from_user(&fqs, addr, 1)) return -EFAULT;   /* V only */
            //   switch (fqs.qs_version) { case FS_QSTATV_VERSION1: break;
            //                             default: return -EINVAL; }  /* V only */
            //   /* quota_state_to_flags() == 0 */ return -ENOSYS;    /* inactive */
            // The dquot provider is always present here, so the version probe is
            // the first thing a caller can observe.
            if op == Q_XGETQSTATV {
                let version: i8 = read_struct(memory, addr)?;
                if version != FS_QSTAT_VERSION {
                    return Err(AxError::InvalidInput);
                }
            }
            let q = state.lock();
            if !q.any_enabled() {
                return Err(LinuxError::ENOSYS.into());
            }
            if op == Q_XGETQSTATV {
                write_struct(memory, addr, &xfs_quota_statv(&q, ty))?;
            } else {
                write_struct(memory, addr, &xfs_quota_stat(&q, ty))?;
            }
            Ok(0)
        }
        Q_XGETQUOTA => {
            let q = state.lock();
            // quota_getxquota(): provider, identifier mapping, then
            // `dquot_get_dqblk()` -> `dqget()` -> ESRCH for an inactive type,
            // and the copy out last (fs/quota/quota.c:705-725).
            q.require_enabled(ty)?;
            write_struct(memory, addr, &xfs_disk_quota(&q.record(ty, id), ty, id))?;
            Ok(0)
        }
        Q_XGETNEXTQUOTA => {
            let q = state.lock();
            // quota_getnextxquota(): `dquot_get_next_id()` reports ESRCH while
            // the type is inactive and ENOENT once the identifier space is
            // exhausted (fs/quota/quota.c:731-753).
            q.require_enabled(ty)?;
            // qtree_get_next_id() -> find_next_id() starts at
            // `__get_index(info, *id, depth)`, which is `*id` itself at the
            // root (fs/quota/quota_tree.c:792-844), so the search is
            // `>= id`; exhaustion is ENOENT rather than ESRCH.
            let (next, record) = q.next_record(ty, id)?;
            write_struct(memory, addr, &xfs_disk_quota(&record, ty, next))?;
            Ok(0)
        }
        Q_XSETQLIM => {
            // quota_setxquota() reserves the whole wire structure before it
            // validates anything, then maps the identifier and reports ESRCH
            // from `dquot_set_dqblk()` for an inactive type
            // (fs/quota/quota.c:632-668).
            let mut new: XfsDiskQuota = read_struct(memory, addr)?;
            let mut q = state.lock();
            if id == 0 && u32::from(new.d_fieldmask) & (FS_DQ_WARNS_MASK | FS_DQ_TIMER_MASK) != 0 {
                // "Are we actually setting timer / warning limits for all
                // users?": the superuser dquot's grace periods and warning
                // counts are the superblock-wide defaults, so they go to
                // `->set_info()` and are then removed from the field mask.
                // Linux returns that call's own errno, which `dquot_set_dqinfo()`
                // decides before it looks at the active state
                // (fs/quota/dquot.c:2893-2899): the warning counts and the
                // realtime timer are EINVAL, and only then is an inactive type
                // ESRCH.
                let qinfo = qc_mask_from_xfs(new.d_fieldmask);
                if qinfo & (QC_WARNS_MASK | QC_RT_SPC_TIMER) != 0 {
                    return Err(AxError::InvalidInput);
                }
                // `struct qc_info` carries 32-bit limits, so the timer is the
                // low half of `d_btimer`/`d_itimer` (fs/quota/quota.c:600-614).
                q.set_info(
                    ty,
                    QuotaInfoUpdate {
                        bgrace: (qinfo & QC_SPC_TIMER != 0)
                            .then_some(u64::from(new.d_btimer as u32)),
                        igrace: (qinfo & QC_INO_TIMER != 0)
                            .then_some(u64::from(new.d_itimer as u32)),
                        ..Default::default()
                    },
                )?;
                new.d_fieldmask &= !((FS_DQ_WARNS_MASK | FS_DQ_TIMER_MASK) as u16);
            }
            // The provider checks that the type is active before validating
            // its remaining record selectors and limits.
            let record = if_dqblk_from_xfs(&new);
            q.set_record(ty, id, record, qc_mask_from_xfs(new.d_fieldmask))?;
            Ok(0)
        }
        _ => Err(AxError::InvalidInput),
    }
}

pub fn sys_quotactl<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    cmd: u32,
    special: *const c_char,
    id: u32,
    addr: usize,
) -> AxResult<isize> {
    let op = quota_command(cmd);
    // SYSCALL_DEFINE4(quotactl) validates the quota type before anything else.
    let ty = quota_type(cmd)?;
    if special.is_null() {
        // "As a special case Q_SYNC can be called without a specific device."
        // It iterates every superblock with quota enabled and needs no
        // capability, while every other command is ENODEV.
        if op != Q_SYNC {
            return Err(LinuxError::ENODEV.into());
        }
        quota::sync_all(ty)?;
        return Ok(0);
    }
    // Q_QUOTAON resolves its quota file first and defers a failure until the
    // provider and permission decisions have run.
    let on_path = if op == Q_QUOTAON {
        quota_file_for_on(memory, addr)
    } else {
        Err(AxError::InvalidInput)
    };
    let root = root_for_device(memory, special)?;
    // `quotactl_block()` takes no mount write reference: the path form reaches
    // the provider without `mnt_want_write()`.
    //
    // `addr` is the command's own userspace argument and must be forwarded
    // unchanged: `SYSCALL_DEFINE4(quotactl)` hands it to `do_quotactl()`, which
    // copies the command's structure from it -- Q_GETFMT/Q_GETINFO/Q_GETQUOTA/
    // Q_GETNEXTQUOTA write their result there and Q_SETINFO/Q_SETQUOTA read
    // their input from it (fs/quota/quota.c:767-830, :107-115).  Only the
    // Q_QUOTAON arm reinterprets it, as the quota file path, which
    // `quota_file_for_on()` has already consumed above.  Substituting 0 here
    // makes every structure command fail with EFAULT before it can reach the
    // provider.
    quotactl(memory, root, cmd, id, addr, on_path, false)
}

pub fn sys_quotactl_fd<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    fd: i32,
    cmd: u32,
    id: u32,
    addr: usize,
) -> AxResult<isize> {
    // SYSCALL_DEFINE4(quotactl_fd): `fd_empty(f) -> EBADF`, then the quota
    // type, and the quota file is never resolved - `do_quotactl()` receives
    // `ERR_PTR(-EINVAL)`, so Q_QUOTAON through a descriptor is EINVAL.
    let loc = location_for_fd(fd)?;
    let root = quota::root_for_location(&loc);
    let op = quota_command(cmd);
    quota_type(cmd)?;
    let read_only = linux_vfs::quota_command_is_write(op) && crate::mounts::is_readonly(&root)?;
    quotactl(
        memory,
        root,
        cmd,
        id,
        addr,
        Err(AxError::InvalidInput),
        read_only,
    )
}

#[cfg(test)]
mod tests {
    use core::mem::{offset_of, size_of};

    use super::*;

    #[test]
    fn next_dqblk_matches_linux_layout() {
        assert_eq!(size_of::<IfNextDqblk>(), 72);
        assert_eq!(offset_of!(IfNextDqblk, id), 68);
    }

    #[test]
    fn one_basic_block_limit_survives_both_wire_round_trips() {
        // `Q_XSETQLIM` speaks 512-byte basic blocks and `Q_XGETQUOTA` reports
        // the same unit, so the smallest non-zero limit must not collapse into
        // the zero which means "unlimited".
        let set = XfsDiskQuota {
            d_fieldmask: (FS_DQ_BHARD | FS_DQ_BSOFT) as u16,
            d_blk_hardlimit: 1,
            d_blk_softlimit: 1,
            ..Default::default()
        };
        let record = if_dqblk_from_xfs(&set);
        assert_eq!((record.bhardlimit, record.bsoftlimit), (512, 512));
        let out = xfs_disk_quota(&record, 0, 1000);
        assert_eq!((out.d_blk_hardlimit, out.d_blk_softlimit), (1, 1));
        // The same limit on the `struct if_dqblk` wire is one 1024-byte quota
        // block, which is also how `quota tools` spell it.
        let wire = if_dqblk_wire(&record);
        assert_eq!((wire.bhardlimit, wire.bsoftlimit), (1, 1));
        assert_eq!(if_dqblk_from_wire(wire).bhardlimit, 1024);
    }

    #[test]
    fn xfs_record_selectors_map_without_bigtime() {
        assert_eq!(
            qc_mask_from_xfs((FS_DQ_BHARD | FS_DQ_ISOFT | FS_DQ_BCOUNT | FS_DQ_BIGTIME) as u16),
            QC_SPC_HARD | QC_INO_SOFT | QC_SPACE
        );
        assert_eq!(qc_mask_from_xfs(FS_DQ_BIGTIME as u16), 0);
        let unsupported = FS_DQ_RTBSOFT
            | FS_DQ_RTBHARD
            | FS_DQ_RTBTIMER
            | FS_DQ_RTBCOUNT
            | FS_DQ_RTBWARNS
            | FS_DQ_IWARNS
            | FS_DQ_BWARNS;
        assert_eq!(
            qc_mask_from_xfs(unsupported as u16),
            QC_RT_SPC_SOFT | QC_RT_SPC_HARD | QC_RT_SPC_TIMER | QC_RT_SPACE | QC_WARNS_MASK
        );
    }

    #[test]
    fn quotactl_decodes_linux_qcmd_layout() {
        let command = (Q_GETQUOTA << SUBCMDSHIFT) | 2;
        assert_eq!(quota_command(command), Q_GETQUOTA);
        assert_eq!(quota_type(command), Ok(2));

        let invalid_type = (Q_GETQUOTA << SUBCMDSHIFT) | 3;
        assert_eq!(quota_command(invalid_type), Q_GETQUOTA);
        assert_eq!(quota_type(invalid_type), Err(AxError::InvalidInput));
    }
}
