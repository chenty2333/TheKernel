//! Mount-root quota accounting, on-disk metadata and mutation admission.

use alloc::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    vec,
    vec::Vec,
};

use axerrno::{AxError, AxResult, LinuxError};
use axfs_ng_vfs::{DeviceId, Location, Metadata, NodeType};
use axsync::{Mutex, MutexGuard};

// The kernel-internal `QC_*` field specifiers both wire protocols translate
// into (include/linux/quota.h:369-389).  These are the bits `do_set_dqblk()`
// and `dquot_set_dqinfo()` actually test.
pub(crate) const QC_INO_SOFT: u32 = 1 << 0;
pub(crate) const QC_INO_HARD: u32 = 1 << 1;
pub(crate) const QC_SPC_SOFT: u32 = 1 << 2;
pub(crate) const QC_SPC_HARD: u32 = 1 << 3;
pub(crate) const QC_RT_SPC_SOFT: u32 = 1 << 4;
pub(crate) const QC_RT_SPC_HARD: u32 = 1 << 5;
pub(crate) const QC_SPC_TIMER: u32 = 1 << 6;
pub(crate) const QC_INO_TIMER: u32 = 1 << 7;
pub(crate) const QC_RT_SPC_TIMER: u32 = 1 << 8;
pub(crate) const QC_SPC_WARNS: u32 = 1 << 9;
pub(crate) const QC_INO_WARNS: u32 = 1 << 10;
pub(crate) const QC_RT_SPC_WARNS: u32 = 1 << 11;
pub(crate) const QC_SPACE: u32 = 1 << 12;
pub(crate) const QC_INO_COUNT: u32 = 1 << 13;
pub(crate) const QC_RT_SPACE: u32 = 1 << 14;
pub(crate) const QC_WARNS_MASK: u32 = QC_SPC_WARNS | QC_INO_WARNS | QC_RT_SPC_WARNS;
/// `VFS_QC_MASK` (fs/quota/dquot.c:2740-2743): every selector the generic
/// dquot provider accepts.
const VFS_QC_MASK: u32 = QC_SPACE
    | QC_SPC_SOFT
    | QC_SPC_HARD
    | QC_INO_COUNT
    | QC_INO_SOFT
    | QC_INO_HARD
    | QC_SPC_TIMER
    | QC_INO_TIMER;

pub(crate) const ROOT_SQUASH_FLAG: u32 = 1;
const QIF_DQBLKSIZE_BITS: u32 = 10;
const QIF_DQBLKSIZE: u64 = 1 << QIF_DQBLKSIZE_BITS;

// Linux's v2 on-disk quota format.  All fields are explicitly little endian:
// quota files are data files, not native-endian kernel snapshots.
const V2_VERSION: u32 = 1;
const QUOTA_BLOCK: usize = 1024;
// A quota file is administrative metadata, not an unbounded userspace data
// stream.  Keep activation memory bounded; the sparse v2 tree itself is also
// limited by this cap.
const MAX_QUOTA_FILE_BYTES: usize = 64 * 1024 * 1024;

/// In-memory quota counters are bytes and inode counts, independent of the
/// units and layouts used by either quotactl ABI.
#[derive(Clone, Copy, Default)]
pub(crate) struct QuotaRecord {
    pub(crate) bhardlimit: u64,
    pub(crate) bsoftlimit: u64,
    pub(crate) curspace: u64,
    pub(crate) ihardlimit: u64,
    pub(crate) isoftlimit: u64,
    pub(crate) curinodes: u64,
    pub(crate) btime: u64,
    pub(crate) itime: u64,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct QuotaInfo {
    pub(crate) bgrace: u64,
    pub(crate) igrace: u64,
    pub(crate) flags: u32,
}

#[derive(Default)]
pub(crate) struct QuotaInfoUpdate {
    pub(crate) bgrace: Option<u64>,
    pub(crate) igrace: Option<u64>,
    pub(crate) flags: Option<u32>,
}

#[derive(Clone, Default)]
struct QuotaData {
    enabled: [bool; 3],
    records: BTreeMap<(u8, u32), QuotaRecord>,
    info: [QuotaInfo; 3],
    // Keep the inode rather than the spelling supplied to Q_QUOTAON.  A quota
    // file may be reached through a bind mount or a hard link, neither of
    // which may consume the quota it controls.
    quota_files: [Option<Location>; 3],
    formats: [QuotaFormat; 3],
    dirty: bool,
}
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) enum QuotaFormat {
    OldV1,
    #[default]
    V2,
}
#[derive(Default)]
pub(crate) struct QuotaState(Mutex<QuotaData>);

/// A provider transaction. Keeping the guard across compound operations also
/// preserves serialization with quota accounting during quotactl copyout.
pub(crate) struct LockedQuota<'a>(MutexGuard<'a, QuotaData>);

impl QuotaState {
    pub(crate) fn for_root(root: &Location) -> AxResult<Arc<Self>> {
        root.user_data().try_get_or_insert_with(Self::default)
    }

    pub(crate) fn lock(&self) -> LockedQuota<'_> {
        LockedQuota(self.0.lock())
    }

    pub(crate) fn enable(
        &self,
        root: &Location,
        ty: usize,
        quota_file: Location,
        format: Option<QuotaFormat>,
    ) -> AxResult<()> {
        // Validate the quota inode before locking or rejecting its format.
        if !quota_file.same_mount(root) {
            return Err(LinuxError::EXDEV.into());
        }
        let metadata = quota_file.metadata()?;
        if metadata.node_type != NodeType::RegularFile {
            return Err(AxError::PermissionDenied);
        }
        if crate::mounts::is_readonly(&quota_file)? {
            return Err(AxError::ReadOnlyFilesystem);
        }
        let mut q = self.0.lock();
        if q.enabled[ty] {
            return Err(AxError::ResourceBusy);
        }
        let format = format.ok_or(LinuxError::ESRCH)?;
        // Keep the published state intact until both file parsing and
        // filesystem enumeration have succeeded.
        let mut next = q.clone();
        let len = usize::try_from(metadata.size).map_err(|_| AxError::InvalidInput)?;
        if len > MAX_QUOTA_FILE_BYTES {
            return Err(AxError::InvalidInput);
        }
        if len != 0 {
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(len)
                .map_err(|_| AxError::NoMemory)?;
            bytes.resize(len, 0);
            let read = quota_file.entry().as_file()?.read_at(&mut bytes, 0)?;
            bytes.truncate(read);
            if bytes.len() >= 8 && get32(&bytes, 0).ok() == Some(V2_MAGICS[ty]) {
                decode_state(&bytes, &mut next, ty)?;
            } else {
                decode_v1(&bytes, &mut next, ty)?;
            }
            // Preserve the activation rule for a nonempty quota file: only
            // the type published below remains enabled.
            next.enabled = [false; 3];
        }
        next.formats[ty] = format;
        next.quota_files[ty] = Some(quota_file);
        seed_usage(root, &mut next, ty)?;
        next.enabled[ty] = true;
        next.dirty = true;
        *q = next;
        Ok(())
    }
}

impl LockedQuota<'_> {
    pub(crate) fn sync(&mut self) -> AxResult<()> {
        flush_locked(&mut self.0)
    }

    pub(crate) fn disable(&mut self, ty: usize) -> AxResult<()> {
        // Disabling an inactive type is a successful no-op.
        if self.is_enabled(ty) {
            self.sync()?;
            self.0.enabled[ty] = false;
            self.0.quota_files[ty] = None;
        }
        Ok(())
    }

    pub(crate) fn is_enabled(&self, ty: usize) -> bool {
        self.0.enabled[ty]
    }

    pub(crate) fn any_enabled(&self) -> bool {
        self.0.enabled.iter().any(|&enabled| enabled)
    }

    pub(crate) fn require_enabled(&self, ty: usize) -> AxResult<()> {
        self.is_enabled(ty)
            .then_some(())
            .ok_or_else(|| LinuxError::ESRCH.into())
    }

    pub(crate) fn format(&self, ty: usize) -> QuotaFormat {
        self.0.formats[ty]
    }

    pub(crate) fn info(&self, ty: usize) -> QuotaInfo {
        self.0.info[ty]
    }

    pub(crate) fn set_info(&mut self, ty: usize, new: QuotaInfoUpdate) -> AxResult<()> {
        self.require_enabled(ty)?;
        if new.flags.is_some_and(|flags| flags & ROOT_SQUASH_FLAG != 0)
            && self.format(ty) != QuotaFormat::OldV1
        {
            // Root squash is only representable in the old format.
            return Err(AxError::InvalidInput);
        }
        let info = &mut self.0.info[ty];
        if let Some(value) = new.bgrace {
            info.bgrace = value;
        }
        if let Some(value) = new.igrace {
            info.igrace = value;
        }
        if let Some(value) = new.flags {
            info.flags = value;
        }
        self.0.dirty = true;
        Ok(())
    }

    pub(crate) fn record(&self, ty: usize, id: u32) -> QuotaRecord {
        self.0
            .records
            .get(&(ty as u8, id))
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn next_record(&self, ty: usize, id: u32) -> AxResult<(u32, QuotaRecord)> {
        next_quota_record(&self.0, ty, id)
    }

    pub(crate) fn set_record(
        &mut self,
        ty: usize,
        id: u32,
        record: QuotaRecord,
        fields: u32,
    ) -> AxResult<()> {
        self.require_enabled(ty)?;
        check_set_dqblk(fields, &record, self.format(ty))?;
        merge_record(
            self.0.records.entry((ty as u8, id)).or_default(),
            record,
            fields,
        );
        self.0.dirty = true;
        Ok(())
    }

    /// Quota-file accounting from the live quota inode (as in
    /// `dquot_get_state()`); extent count is unknown and reported as 1.
    pub(crate) fn file_stat(&self, ty: usize) -> Option<[u64; 3]> {
        let metadata = self.0.quota_files[ty].as_ref()?.metadata().ok()?;
        Some([metadata.inode, metadata.blocks, 1])
    }
}

pub(crate) fn sync_all(ty: usize) -> AxResult<()> {
    let mut devices = BTreeSet::new();
    for mount in crate::mounts::snapshot()? {
        if !devices.insert(mount.dev) {
            continue;
        }
        let Ok(root) = crate::mounts::mounted_root_location(DeviceId(mount.dev)) else {
            continue;
        };
        let state = QuotaState::for_root(&root)?;
        let mut quota = state.lock();
        if quota.is_enabled(ty) {
            quota.sync()?;
        }
    }
    Ok(())
}

fn merge_record(old: &mut QuotaRecord, new: QuotaRecord, fields: u32) {
    // Both quotactl wire protocols have used paired updates for block and
    // inode limits: either selector in the pair writes both values.
    if fields & (QC_SPC_SOFT | QC_SPC_HARD) != 0 {
        old.bhardlimit = new.bhardlimit;
        old.bsoftlimit = new.bsoftlimit;
    }
    if fields & QC_SPACE != 0 {
        old.curspace = new.curspace;
    }
    if fields & (QC_INO_SOFT | QC_INO_HARD) != 0 {
        old.ihardlimit = new.ihardlimit;
        old.isoftlimit = new.isoftlimit;
    }
    if fields & QC_INO_COUNT != 0 {
        old.curinodes = new.curinodes;
    }
    if fields & QC_SPC_TIMER != 0 {
        old.btime = new.btime;
    }
    if fields & QC_INO_TIMER != 0 {
        old.itime = new.itime;
    }
}

/// `qtree_get_next_id()` (fs/quota/quota_tree.c:792-844) for a live snapshot:
/// the smallest identifier the type has a record for at or after `id`, with
/// that record.  `find_next_id()` starts at `__get_index(info, *id, depth)`,
/// which is `*id` itself, so the search is inclusive -- the uapi comment on
/// both `Q_GETNEXTQUOTA` and `Q_XGETNEXTQUOTA` reads "get disk limits and
/// usage >= ID" (include/uapi/linux/quota.h:70-74,
/// include/uapi/linux/dqblk_xfs.h:41-44).  Running out of the tree is ENOENT.
fn next_quota_record(data: &QuotaData, ty: usize, id: u32) -> AxResult<(u32, QuotaRecord)> {
    data.records
        .range((ty as u8, id)..)
        .find(|((kind, _), _)| *kind == ty as u8)
        .map(|(&(_, next), record)| (next, *record))
        .ok_or_else(|| LinuxError::ENOENT.into())
}
const V2_MAGICS: [u32; 3] = [0xd9c0_1f11, 0xd9c0_1927, 0xd9c0_3f14];
const V2_INFO_OFF: usize = 8;
const V2_LEAF_HEAD: usize = 16;
const V2R1_ENTRY: usize = 72;

fn put32(buf: &mut [u8], at: usize, value: u32) {
    buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn put64(buf: &mut [u8], at: usize, value: u64) {
    buf[at..at + 8].copy_from_slice(&value.to_le_bytes());
}
fn get32(buf: &[u8], at: usize) -> AxResult<u32> {
    buf.get(at..at + 4)
        .and_then(|v| v.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(AxError::InvalidInput)
}
fn get64(buf: &[u8], at: usize) -> AxResult<u64> {
    buf.get(at..at + 8)
        .and_then(|v| v.try_into().ok())
        .map(u64::from_le_bytes)
        .ok_or(AxError::InvalidInput)
}

fn encode_state(data: &QuotaData, ty: usize) -> AxResult<Vec<u8>> {
    let records: Vec<_> = data
        .records
        .iter()
        .filter(|((kind, _), _)| *kind as usize == ty)
        .collect();
    let mut bytes = vec![0; QUOTA_BLOCK * 2]; // header + root pointer block
    put32(&mut bytes, 0, V2_MAGICS[ty]);
    put32(&mut bytes, 4, V2_VERSION);
    put32(&mut bytes, V2_INFO_OFF, data.info[ty].bgrace as u32);
    put32(&mut bytes, V2_INFO_OFF + 4, data.info[ty].igrace as u32);
    put32(&mut bytes, V2_INFO_OFF + 8, data.info[ty].flags);
    // dqi_blocks/free_blk/free_entry are patched after every tree allocation.
    let mut nodes = BTreeMap::<(u8, u32), u32>::new();
    let allocate = |bytes: &mut Vec<u8>| -> AxResult<u32> {
        let block = (bytes.len() / QUOTA_BLOCK) as u32;
        bytes
            .try_reserve(QUOTA_BLOCK)
            .map_err(|_| AxError::NoMemory)?;
        bytes.resize(bytes.len() + QUOTA_BLOCK, 0);
        Ok(block)
    };
    for (&(_, id), record) in records {
        let mut parent = 1u32;
        for (level, shift) in [(0u8, 24u32), (1, 16), (2, 8)] {
            let prefix = id >> shift;
            let child = match nodes.get(&(level, prefix)) {
                Some(&v) => v,
                None => {
                    let v = allocate(&mut bytes)?;
                    nodes.insert((level, prefix), v);
                    v
                }
            };
            put32(
                &mut bytes,
                parent as usize * QUOTA_BLOCK + (((id >> shift) & 0xff) as usize * 4),
                child,
            );
            parent = child;
        }
        let leaf = allocate(&mut bytes)?;
        put32(
            &mut bytes,
            parent as usize * QUOTA_BLOCK + ((id & 0xff) as usize * 4),
            leaf,
        );
        let off = leaf as usize * QUOTA_BLOCK;
        bytes[off + 8..off + 10].copy_from_slice(&1u16.to_le_bytes());
        put32(&mut bytes, off + V2_LEAF_HEAD, id);
        put64(&mut bytes, off + V2_LEAF_HEAD + 8, record.ihardlimit);
        put64(&mut bytes, off + V2_LEAF_HEAD + 16, record.isoftlimit);
        put64(&mut bytes, off + V2_LEAF_HEAD + 24, record.curinodes);
        // `v2r1_mem2diskdqb()` stores the byte limits as whole QUOTABLOCK
        // (1024-byte) counts and everything else verbatim
        // (fs/quota/quota_v2.c:302-321); `v2_stoqb()` is `stoqb()`.
        put64(
            &mut bytes,
            off + V2_LEAF_HEAD + 32,
            stoqb(record.bhardlimit),
        );
        put64(
            &mut bytes,
            off + V2_LEAF_HEAD + 40,
            stoqb(record.bsoftlimit),
        );
        put64(&mut bytes, off + V2_LEAF_HEAD + 48, record.curspace);
        put64(&mut bytes, off + V2_LEAF_HEAD + 56, record.btime);
        put64(&mut bytes, off + V2_LEAF_HEAD + 64, record.itime);
    }
    let block_count = (bytes.len() / QUOTA_BLOCK) as u32;
    put32(&mut bytes, V2_INFO_OFF + 12, block_count);
    Ok(bytes)
}

// The legacy VFS quota format is an id-indexed array of eight native-endian
// u32 fields. Linux defines it as host-endian; on TheKernel's x86_64-only ABI
// that is little endian. Record zero carries the grace periods.
fn encode_v1(data: &QuotaData, ty: usize) -> AxResult<Vec<u8>> {
    let max = data
        .records
        .range((ty as u8, 0)..=(ty as u8, u32::MAX))
        .map(|((_, id), _)| *id)
        .max()
        .unwrap_or(0);
    let bytes_len = (max as usize + 1)
        .checked_mul(32)
        .ok_or(AxError::NoMemory)?;
    let mut bytes = vec![0; bytes_len];
    put32(
        &mut bytes,
        24,
        data.info[ty].igrace.min(u32::MAX as u64) as u32,
    );
    put32(
        &mut bytes,
        28,
        data.info[ty].bgrace.min(u32::MAX as u64) as u32,
    );
    for (&(_, id), r) in data.records.range((ty as u8, 0)..=(ty as u8, u32::MAX)) {
        let o = id as usize * 32;
        // `v1_mem2diskdqblk()` stores the byte limits as whole QUOTABLOCK
        // counts and the usage as a QUOTABLOCK count of `dqb_curspace`
        // (fs/quota/quota_v1.c:44-57).
        put32(
            &mut bytes,
            o,
            stoqb(r.bhardlimit).min(u32::MAX as u64) as u32,
        );
        put32(
            &mut bytes,
            o + 4,
            stoqb(r.bsoftlimit).min(u32::MAX as u64) as u32,
        );
        put32(
            &mut bytes,
            o + 8,
            (r.curspace.div_ceil(1024)).min(u32::MAX as u64) as u32,
        );
        put32(&mut bytes, o + 12, r.ihardlimit.min(u32::MAX as u64) as u32);
        put32(&mut bytes, o + 16, r.isoftlimit.min(u32::MAX as u64) as u32);
        put32(&mut bytes, o + 20, r.curinodes.min(u32::MAX as u64) as u32);
        put32(&mut bytes, o + 24, r.itime.min(u32::MAX as u64) as u32);
        put32(&mut bytes, o + 28, r.btime.min(u32::MAX as u64) as u32);
    }
    Ok(bytes)
}

fn flush_locked(data: &mut QuotaData) -> AxResult<()> {
    if !data.dirty {
        return Ok(());
    }
    for (ty, file) in data.quota_files.iter().enumerate() {
        let Some(file) = file else {
            continue;
        };
        let encoded = if data.formats[ty] == QuotaFormat::OldV1 {
            encode_v1(data, ty)?
        } else {
            encode_state(data, ty)?
        };
        // Never store quota state in an implementation xattr: quota tools
        // hand us a quota file and expect that file to be authoritative.
        let written = file.entry().as_file()?.write_at(&encoded, 0)?;
        if written != encoded.len() {
            return Err(AxError::Io);
        }
        file.sync(false)?;
    }
    data.dirty = false;
    Ok(())
}

fn decode_state(bytes: &[u8], data: &mut QuotaData, ty: usize) -> AxResult<()> {
    if bytes.len() < QUOTA_BLOCK * 2
        || !bytes.len().is_multiple_of(QUOTA_BLOCK)
        || get32(bytes, 0)? != V2_MAGICS[ty]
        || get32(bytes, 4)? != V2_VERSION
    {
        return Err(AxError::InvalidInput);
    }
    let blocks = get32(bytes, V2_INFO_OFF + 12)? as usize;
    if blocks < 2 || blocks > bytes.len() / QUOTA_BLOCK {
        return Err(AxError::InvalidInput);
    }
    // Files cannot be atomically shortened by every supported backend.  The
    // validated dqi_blocks boundary is authoritative; stale tail blocks are
    // deliberately ignored rather than parsed as a second tree.
    let bytes = &bytes[..blocks * QUOTA_BLOCK];
    data.info[ty].bgrace = get32(bytes, V2_INFO_OFF)? as u64;
    data.info[ty].igrace = get32(bytes, V2_INFO_OFF + 4)? as u64;
    data.info[ty].flags = get32(bytes, V2_INFO_OFF + 8)?;
    data.records.retain(|(kind, _), _| *kind as usize != ty);
    let mut seen = BTreeSet::new();
    let mut stack = Vec::new();
    stack.push((1u32, 0u8, 0u32));
    while let Some((block, depth, prefix)) = stack.pop() {
        if block == 0 || block as usize >= blocks || !seen.insert(block) {
            return Err(AxError::InvalidInput);
        }
        let off = block as usize * QUOTA_BLOCK;
        if depth < 3 {
            for i in 0..256 {
                let next = get32(bytes, off + i * 4)?;
                if next != 0 {
                    stack.push((
                        next,
                        depth + 1,
                        prefix | ((i as u32) << (24 - depth as u32 * 8)),
                    ));
                }
            }
        } else {
            for i in 0..256 {
                let leaf = get32(bytes, off + i * 4)?;
                if leaf == 0 {
                    continue;
                }
                if leaf as usize >= blocks || !seen.insert(leaf) {
                    return Err(AxError::InvalidInput);
                }
                let lo = leaf as usize * QUOTA_BLOCK;
                let entries =
                    u16::from_le_bytes(bytes[lo + 8..lo + 10].try_into().unwrap()) as usize;
                if entries == 0 || entries > (QUOTA_BLOCK - V2_LEAF_HEAD) / V2R1_ENTRY {
                    return Err(AxError::InvalidInput);
                }
                for n in 0..entries {
                    let e = lo + V2_LEAF_HEAD + n * V2R1_ENTRY;
                    let id = get32(bytes, e)?;
                    if id != (prefix | i as u32) {
                        return Err(AxError::InvalidInput);
                    }
                    if !data
                        .records
                        .insert(
                            (ty as u8, id),
                            QuotaRecord {
                                ihardlimit: get64(bytes, e + 8)?,
                                isoftlimit: get64(bytes, e + 16)?,
                                curinodes: get64(bytes, e + 24)?,
                                // `v2r1_disk2memdqb()` expands the QUOTABLOCK
                                // counts back into bytes
                                // (fs/quota/quota_v2.c:281-300).
                                bhardlimit: qbtos(get64(bytes, e + 32)?),
                                bsoftlimit: qbtos(get64(bytes, e + 40)?),
                                curspace: get64(bytes, e + 48)?,
                                btime: get64(bytes, e + 56)?,
                                itime: get64(bytes, e + 64)?,
                            },
                        )
                        .is_none()
                    {
                        return Err(AxError::InvalidInput);
                    }
                }
            }
        }
    }
    Ok(())
}

fn decode_v1(bytes: &[u8], data: &mut QuotaData, ty: usize) -> AxResult<()> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(32) {
        return Err(AxError::InvalidInput);
    }
    data.records.retain(|(kind, _), _| *kind as usize != ty);
    data.info[ty].igrace = get32(bytes, 24)? as u64;
    data.info[ty].bgrace = get32(bytes, 28)? as u64;
    data.info[ty].flags = 0;
    for id in 0..bytes.len() / 32 {
        let o = id * 32;
        let r = QuotaRecord {
            // `v1_disk2memdqblk()`: `dqb_bhardlimit = v1_qbtos(...)`
            // (fs/quota/quota_v1.c:34-43).
            bhardlimit: qbtos(get32(bytes, o)? as u64),
            bsoftlimit: qbtos(get32(bytes, o + 4)? as u64),
            curspace: (get32(bytes, o + 8)? as u64) * 1024,
            ihardlimit: get32(bytes, o + 12)? as u64,
            isoftlimit: get32(bytes, o + 16)? as u64,
            curinodes: get32(bytes, o + 20)? as u64,
            itime: get32(bytes, o + 24)? as u64,
            btime: get32(bytes, o + 28)? as u64,
        };
        if r.bhardlimit != 0
            || r.bsoftlimit != 0
            || r.curspace != 0
            || r.ihardlimit != 0
            || r.isoftlimit != 0
            || r.curinodes != 0
        {
            data.records.insert((ty as u8, id as u32), r);
        }
    }
    Ok(())
}

/// `stoqb()` (fs/quota/quota.c:182-185): bytes as whole 1024-byte quota
/// blocks, rounding up.  Linux's `space + QIF_DQBLKSIZE - 1` can only wrap for
/// a limit which `do_set_dqblk()`'s ERANGE check already rejected, so the
/// round-up form is exact everywhere it is reachable.
pub(crate) const fn stoqb(bytes: u64) -> u64 {
    (bytes + QIF_DQBLKSIZE - 1) >> QIF_DQBLKSIZE_BITS
}
/// `qbtos()` (fs/quota/quota.c:177-180): whole quota blocks back to bytes.
/// The shift truncates exactly like Linux's, including for a request whose
/// high bits fall off the end.
pub(crate) const fn qbtos(blocks: u64) -> u64 {
    blocks << QIF_DQBLKSIZE_BITS
}
/// `dqi_max_spc_limit` and `dqi_max_ino_limit`, as each format's
/// `read_file_info()` installs them.  The legacy format stores unsigned
/// 32-bit quota-block counts, so its space ceiling is `0xffffffff` blocks, not
/// `0xffffffff` bytes (fs/quota/quota_v1.c:177-178, and the same pair for the
/// version-0 v2 format in fs/quota/quota_v2.c:134-145); the current format
/// stores 64-bit byte counts and ceilings both at `2^63-1`
/// (fs/quota/quota_v2.c:141-142).
const fn max_limits(format: QuotaFormat) -> (u64, u64) {
    match format {
        QuotaFormat::OldV1 => (0xffff_ffffu64 << QIF_DQBLKSIZE_BITS, 0xffff_ffff),
        QuotaFormat::V2 => (0x7fff_ffff_ffff_ffff, 0x7fff_ffff_ffff_ffff),
    }
}
/// `do_set_dqblk()`'s validation half (fs/quota/dquot.c:2753-2762): a selector
/// with no meaning in the VFS domain is EINVAL, and a limit the request
/// actually selected above the format's maximum is ERANGE rather than a silent
/// truncation.  Both decisions are taken before anything is stored.
fn check_set_dqblk(qc: u32, record: &QuotaRecord, format: QuotaFormat) -> AxResult<()> {
    if qc & !VFS_QC_MASK != 0 {
        return Err(AxError::InvalidInput);
    }
    let (max_spc, max_ino) = max_limits(format);
    if qc & QC_SPC_SOFT != 0 && record.bsoftlimit > max_spc {
        return Err(LinuxError::ERANGE.into());
    }
    if qc & QC_SPC_HARD != 0 && record.bhardlimit > max_spc {
        return Err(LinuxError::ERANGE.into());
    }
    if qc & QC_INO_SOFT != 0 && record.isoftlimit > max_ino {
        return Err(LinuxError::ERANGE.into());
    }
    if qc & QC_INO_HARD != 0 && record.ihardlimit > max_ino {
        return Err(LinuxError::ERANGE.into());
    }
    Ok(())
}
fn mark_dirty(root: &Location) {
    if let Ok(state) = QuotaState::for_root(root) {
        state.0.lock().dirty = true;
    }
}

pub(crate) fn root_for_location(loc: &Location) -> Location {
    loc.mountpoint().root_location()
}

fn owners(metadata: &Metadata) -> [u32; 3] {
    [metadata.uid, metadata.gid, metadata.project_id]
}

/// Mount-wide inode enumeration used by Q_QUOTAON.
///
/// A directory walk is not an accounting oracle: it misses an unlinked inode
/// still held open and it describes hard links more than once. Ask the mounted
/// filesystem for its live-inode registry instead. Backends which cannot make
/// that complete promise fail with EOPNOTSUPP through the VFS contract.
fn seed_usage(root: &Location, data: &mut QuotaData, ty: usize) -> AxResult<()> {
    for ((kind, _), record) in data.records.iter_mut() {
        if *kind as usize == ty {
            record.curinodes = 0;
            record.curspace = 0;
        }
    }
    let quota_inodes: Vec<_> = data
        .quota_files
        .iter()
        .flatten()
        .filter(|&file| file.same_mount(root))
        .map(|file| file.inode())
        .collect();
    root.filesystem().enumerate_inodes(&mut |metadata| {
        // unlink refunds quota at namespace removal, not at final close.
        // Backends may keep a zero-link inode physically allocated while an
        // open descriptor pins it; it must not be recharged on activation.
        if metadata.nlink == 0 {
            return Ok(());
        }
        if quota_inodes.contains(&metadata.inode) {
            return Ok(());
        }
        let owner = owners(&metadata)[ty];
        let record = data.records.entry((ty as u8, owner)).or_default();
        record.curinodes = record.curinodes.checked_add(1).ok_or(LinuxError::ENOSPC)?;
        record.curspace = record
            .curspace
            .checked_add(metadata.blocks.saturating_mul(512))
            .ok_or(LinuxError::ENOSPC)?;
        Ok(())
    })?;
    Ok(())
}

fn limit_reached(
    record: &mut QuotaRecord,
    info: QuotaInfo,
    space: i128,
    inodes: i128,
) -> AxResult<()> {
    let now = crate::time::wall_time().as_secs();
    let next_space = (record.curspace as i128)
        .checked_add(space)
        .ok_or(LinuxError::ENOSPC)?;
    let next_inodes = (record.curinodes as i128)
        .checked_add(inodes)
        .ok_or(LinuxError::ENOSPC)?;
    if next_space < 0 || next_inodes < 0 {
        return Err(AxError::BadState);
    }
    let check = |next: u64, hard: u64, soft: u64, time: &mut u64, grace: u64| -> AxResult<()> {
        // `mem_dqblk` counts bytes (`qsize_t`), so a limit and the usage it
        // bounds are directly comparable.
        if hard != 0 && next > hard {
            return Err(LinuxError::EDQUOT.into());
        }
        if soft != 0 && next > soft {
            if *time == 0 {
                *time = now.saturating_add(grace);
            } else if now >= *time {
                return Err(LinuxError::EDQUOT.into());
            }
        } else {
            *time = 0;
        }
        Ok(())
    };
    check(
        next_space as u64,
        record.bhardlimit,
        record.bsoftlimit,
        &mut record.btime,
        info.bgrace,
    )?;
    // inode limits are counts, not KiB blocks.
    if record.ihardlimit != 0 && next_inodes as u64 > record.ihardlimit {
        return Err(LinuxError::EDQUOT.into());
    }
    if record.isoftlimit != 0 && next_inodes as u64 > record.isoftlimit {
        if record.itime == 0 {
            record.itime = now.saturating_add(info.igrace);
        } else if now >= record.itime {
            return Err(LinuxError::EDQUOT.into());
        }
    } else {
        record.itime = 0;
    }
    record.curspace = next_space as u64;
    record.curinodes = next_inodes as u64;
    Ok(())
}

/// A charged VFS mutation.  Charges are made before the backend mutation and
/// are undone unless the caller commits after that mutation succeeds.
pub(crate) struct QuotaCharge {
    root: Location,
    owners: [u32; 3],
    enabled: [bool; 3],
    space: i128,
    baseline_space: Option<i128>,
    inodes: i128,
    committed: bool,
}
impl QuotaCharge {
    pub(crate) fn commit(mut self) {
        mark_dirty(&self.root);
        self.committed = true;
    }
    /// Settles a conservative write reservation to the filesystem's actual
    /// 512-byte allocation count after publication.
    pub(crate) fn commit_actual_blocks(mut self, location: &Location) -> AxResult<()> {
        if let Some(before) = self.baseline_space {
            let actual = location.metadata()?.blocks as i128 * 512 - before;
            let adjustment = actual - self.space;
            if adjustment != 0 {
                let state = QuotaState::for_root(&self.root)?;
                let mut data = state.0.lock();
                for (kind, id) in self.owners.iter().copied().enumerate() {
                    if !self.enabled[kind] {
                        continue;
                    }
                    let info = data.info[kind];
                    limit_reached(
                        data.records.entry((kind as u8, id)).or_default(),
                        info,
                        adjustment,
                        0,
                    )?;
                }
            }
        }
        self.committed = true;
        mark_dirty(&self.root);
        Ok(())
    }
}
impl Drop for QuotaCharge {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        if let Ok(state) = QuotaState::for_root(&self.root) {
            let mut data = state.0.lock();
            for (kind, id) in self.owners.iter().copied().enumerate() {
                if !self.enabled[kind] {
                    continue;
                }
                let info = data.info[kind];
                let record = data.records.entry((kind as u8, id)).or_default();
                // Reversal cannot cross a limit; an internal inconsistency is
                // deliberately contained rather than escaping Drop.
                let _ = limit_reached(record, info, -self.space, -self.inodes);
            }
        }
    }
}

fn charge(loc: &Location, metadata: &Metadata, space: i128, inodes: i128) -> AxResult<QuotaCharge> {
    let root = root_for_location(loc);
    let state = QuotaState::for_root(&root)?;
    let owners = owners(metadata);
    let mut data = state.0.lock();
    if data
        .quota_files
        .iter()
        .flatten()
        .any(|file| file.same_node(loc))
    {
        return Ok(QuotaCharge {
            root,
            owners,
            enabled: [false; 3],
            space: 0,
            baseline_space: None,
            inodes: 0,
            committed: true,
        });
    }
    // All enabled dimensions are admitted as one transaction.  Roll back the
    // dimensions already charged when a later one rejects the operation.
    let mut charged = 0;
    for (kind, id) in owners.iter().copied().enumerate() {
        if !data.enabled[kind] {
            continue;
        }
        let info = data.info[kind];
        let record = data.records.entry((kind as u8, id)).or_default();
        // Grace deadlines are part of the transaction too: never leave a
        // failed later dimension with a freshly armed deadline.
        let mut updated = *record;
        if let Err(error) = limit_reached(&mut updated, info, space, inodes) {
            for (rollback_kind, rollback_owner) in owners.iter().copied().take(charged).enumerate()
            {
                if !data.enabled[rollback_kind] {
                    continue;
                }
                let rollback_info = data.info[rollback_kind];
                let rollback = data
                    .records
                    .entry((rollback_kind as u8, rollback_owner))
                    .or_default();
                let _ = limit_reached(rollback, rollback_info, -space, -inodes);
            }
            return Err(error);
        }
        *record = updated;
        charged = kind + 1;
    }
    Ok(QuotaCharge {
        root,
        owners,
        enabled: data.enabled,
        space,
        baseline_space: None,
        inodes,
        committed: false,
    })
}

pub(crate) fn admit_inode_create(parent: &Location, metadata: &Metadata) -> AxResult<QuotaCharge> {
    charge(parent, metadata, 0, 1)
}
pub(crate) fn admit_resize(loc: &Location, _old_len: u64, new_len: u64) -> AxResult<QuotaCharge> {
    let metadata = loc.metadata()?;
    let before = metadata.blocks as i128 * 512;
    // This is a bound, not an assertion about allocation: sparse backends may
    // allocate less and are settled from Metadata.blocks after success.
    let predicted = (new_len.div_ceil(512) as i128 * 512).max(before);
    let mut charge = charge(loc, &metadata, predicted - before, 0)?;
    charge.baseline_space = Some(before);
    Ok(charge)
}
pub(crate) fn admit_unlink(loc: &Location, metadata: &Metadata) -> AxResult<QuotaCharge> {
    charge(loc, metadata, -(metadata.blocks as i128 * 512), -1)
}
pub(crate) fn admit_chown(
    loc: &Location,
    old: &Metadata,
    new: &Metadata,
) -> AxResult<(QuotaCharge, QuotaCharge)> {
    // Transfer is reserved against the new owner first; both guards make the
    // operation rollback-safe if metadata publication fails.
    let space = old.blocks as i128 * 512;
    Ok((charge(loc, new, space, 1)?, charge(loc, old, -space, -1)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_limits_are_byte_counts() {
        // `mem_dqblk` stores `qsize_t` bytes, so a 1 KiB limit admits exactly
        // one KiB and refuses the next byte.
        let mut record = QuotaRecord {
            bhardlimit: stoqb(1024) * 1024,
            ..Default::default()
        };
        assert_eq!(record.bhardlimit, 1024);
        assert!(limit_reached(&mut record, QuotaInfo::default(), 1024, 0).is_ok());
        assert_eq!(
            limit_reached(&mut record, QuotaInfo::default(), 1, 0),
            Err(LinuxError::EDQUOT.into())
        );
    }

    #[test]
    fn quota_file_limits_use_quota_blocks() {
        // `v2r1_mem2diskdqb()` and `v1_mem2diskdqblk()` both store the byte
        // limits as whole QUOTABLOCK counts, so a sub-KiB limit is preserved
        // only up to that format's granularity.
        let mut data = QuotaData::default();
        data.records.insert(
            (0, 5),
            QuotaRecord {
                bhardlimit: 512,
                ..Default::default()
            },
        );
        let mut v2 = QuotaData::default();
        decode_state(&encode_state(&data, 0).unwrap(), &mut v2, 0).unwrap();
        assert_eq!(v2.records[&(0, 5)].bhardlimit, 1024);
        let mut v1 = QuotaData::default();
        decode_v1(&encode_v1(&data, 0).unwrap(), &mut v1, 0).unwrap();
        assert_eq!(v1.records[&(0, 5)].bhardlimit, 1024);
    }

    #[test]
    fn inode_hard_limit_is_a_count() {
        let mut record = QuotaRecord {
            ihardlimit: 1,
            ..Default::default()
        };
        assert!(limit_reached(&mut record, QuotaInfo::default(), 0, 1).is_ok());
        assert_eq!(
            limit_reached(&mut record, QuotaInfo::default(), 0, 1),
            Err(LinuxError::EDQUOT.into())
        );
    }

    #[test]
    fn next_quota_search_starts_at_the_requested_id() {
        // `qtree_get_next_id()` is inclusive on both wire protocols: the
        // requested identifier is a candidate answer, not a lower bound to
        // search past, and exhaustion is ENOENT.
        let mut data = QuotaData::default();
        data.records.insert((0, 1000), QuotaRecord::default());
        assert_eq!(
            next_quota_record(&data, 0, 1000).map(|(id, _)| id),
            Ok(1000)
        );
        assert_eq!(next_quota_record(&data, 0, 999).map(|(id, _)| id), Ok(1000));
        assert_eq!(
            next_quota_record(&data, 0, 1001).map(|(id, _)| id),
            Err(LinuxError::ENOENT.into())
        );
        // A record of another type is not an answer.
        assert_eq!(
            next_quota_record(&data, 1, 0).map(|(id, _)| id),
            Err(LinuxError::ENOENT.into())
        );
    }

    #[test]
    fn quota_file_header_round_trips_little_endian_records() {
        let mut data = QuotaData::default();
        data.enabled[0] = true;
        data.info[0].flags = 0x55aa;
        data.records.insert(
            (0, 42),
            QuotaRecord {
                bhardlimit: 7,
                curspace: 4096,
                ..Default::default()
            },
        );
        let bytes = encode_state(&data, 0).unwrap();
        assert_eq!(
            u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            V2_MAGICS[0]
        );
        assert!(bytes.len().is_multiple_of(QUOTA_BLOCK));
        let mut restored = QuotaData::default();
        decode_state(&bytes, &mut restored, 0).unwrap();
        // Linux quota files persist accounting data, not the mount's live
        // quota-enable state. Q_QUOTAON publishes that state after decoding.
        assert!(!restored.enabled[0]);
        assert_eq!(restored.records[&(0, 42)].curspace, 4096);
        assert_eq!(restored.info[0].flags, 0x55aa);
    }

    #[test]
    fn quota_file_rejects_wrong_endian_or_truncated_tree() {
        let mut data = QuotaData::default();
        let mut bytes = encode_state(&data, 0).unwrap();
        bytes[..4].reverse();
        assert_eq!(
            decode_state(&bytes, &mut data, 0),
            Err(AxError::InvalidInput)
        );
        let mut bytes = encode_state(&QuotaData::default(), 0).unwrap();
        bytes.truncate(QUOTA_BLOCK - 1);
        assert_eq!(
            decode_state(&bytes, &mut data, 0),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn quota_file_rejects_wrong_tree_path_or_version() {
        let mut data = QuotaData::default();
        data.records
            .insert((0, 0x0102_0304), QuotaRecord::default());
        let mut bytes = encode_state(&data, 0).unwrap();
        // The first non-root child is the top byte of this ID. Pointing it at
        // a valid lower subtree makes the tree malformed, not a second name
        // for the same record.
        let child = get32(&bytes, QUOTA_BLOCK + 4).unwrap();
        put32(&mut bytes, QUOTA_BLOCK + 2 * 4, child);
        assert_eq!(
            decode_state(&bytes, &mut QuotaData::default(), 0),
            Err(AxError::InvalidInput)
        );

        let mut bytes = encode_state(&data, 0).unwrap();
        put32(&mut bytes, 4, 0);
        assert_eq!(
            decode_state(&bytes, &mut QuotaData::default(), 0),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn old_v1_dqblk_array_round_trips_and_rejects_partial_record() {
        let mut data = QuotaData::default();
        data.info[0].bgrace = 60;
        data.records.insert(
            (0, 3),
            QuotaRecord {
                // Limits are held in bytes, so nine QUOTABLOCKs is 9 * 1024.
                bhardlimit: 9 * 1024,
                curspace: 1025,
                ..Default::default()
            },
        );
        let bytes = encode_v1(&data, 0).unwrap();
        let mut restored = QuotaData::default();
        decode_v1(&bytes, &mut restored, 0).unwrap();
        assert_eq!(restored.info[0].bgrace, 60);
        assert_eq!(restored.records[&(0, 3)].curspace, 2048);
        // The legacy file stores the limit as a QUOTABLOCK count.
        assert_eq!(restored.records[&(0, 3)].bhardlimit, 9 * 1024);
        assert_eq!(
            decode_v1(&bytes[..bytes.len() - 1], &mut restored, 0),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn set_dqblk_rejects_unhandled_selectors_and_over_maximum_limits() {
        let empty = QuotaRecord::default();
        // The realtime groups and every warning count reach `do_set_dqblk()`
        // as `QC_*` bits outside `VFS_QC_MASK`.
        for selector in [
            QC_RT_SPC_SOFT,
            QC_RT_SPC_HARD,
            QC_RT_SPC_TIMER,
            QC_RT_SPC_WARNS,
            QC_RT_SPACE,
            QC_SPC_WARNS,
            QC_INO_WARNS,
        ] {
            assert_eq!(
                check_set_dqblk(selector, &empty, QuotaFormat::V2),
                Err(AxError::InvalidInput),
                "selector {selector:#x}"
            );
        }
        assert!(check_set_dqblk(0, &empty, QuotaFormat::V2).is_ok());
        // 2^63 is one past the current format's inode maximum...
        let over = QuotaRecord {
            ihardlimit: 0x8000_0000_0000_0000,
            ..Default::default()
        };
        assert_eq!(
            check_set_dqblk(QC_INO_SOFT | QC_INO_HARD, &over, QuotaFormat::V2),
            Err(LinuxError::ERANGE.into())
        );
        // ... while the legacy format caps space at 0xffffffff quota blocks.
        let legacy = QuotaRecord {
            bhardlimit: 0xffff_ffffu64 * 1024 + 1,
            ..Default::default()
        };
        assert_eq!(
            check_set_dqblk(QC_SPC_SOFT | QC_SPC_HARD, &legacy, QuotaFormat::OldV1),
            Err(LinuxError::ERANGE.into())
        );
        assert!(check_set_dqblk(QC_SPC_SOFT | QC_SPC_HARD, &legacy, QuotaFormat::V2).is_ok());
        // An unselected field is never range checked: only the selector the
        // request asked for bounds the value.
        let unselected = QuotaRecord {
            bhardlimit: 0xffff_ffffu64 * 1024 + 1,
            isoftlimit: 5,
            ..Default::default()
        };
        assert!(
            check_set_dqblk(QC_INO_SOFT | QC_INO_HARD, &unselected, QuotaFormat::OldV1).is_ok()
        );
    }

    #[test]
    fn record_update_keeps_paired_limit_updates_separate_from_usage() {
        let mut record = QuotaRecord {
            bhardlimit: 2048,
            bsoftlimit: 1024,
            curspace: 512,
            ..Default::default()
        };
        merge_record(
            &mut record,
            QuotaRecord {
                bhardlimit: 4096,
                ..Default::default()
            },
            QC_SPC_HARD,
        );
        assert_eq!((record.bhardlimit, record.bsoftlimit), (4096, 0));
        assert_eq!(record.curspace, 512);
    }
}
