use alloc::{string::String, sync::Arc};
use core::{
    fmt::Write as _,
    mem::{align_of, offset_of, size_of},
};

use axerrno::{AxError, AxResult, LinuxError};
use axsync::Mutex;
use axtask::current;
use bytemuck::AnyBitPattern;
use linux_raw_sys::{
    ctypes::{c_ulong, c_ushort},
    general::*,
};
use tk_linux_ipc::{
    IpcId, IpcPermission, ipcid_to_idx,
    sysv_msg::{
        Message, MessageQueue as QueueState, MessageQueues, MessageSelection, MessageType,
        PublishError, ReceiveError, SendError, message_queue_byte_limit,
    },
};
use tk_linux_process_adapter::Pid;
use tk_linux_usercopy::{UserMemory, UserMemoryContext, VmMutPtr, VmPtr, vm_load, vm_write_slice};

use super::{
    IPC_CREAT, IPC_EXCL, IPC_INFO, IPC_PRIVATE, IPC_RMID, IPC_SET, IPC_STAT, IpcAccess,
    IpcAccessContext, IpcPerm, MSG_INFO, MSG_STAT, MSG_STAT_ANY, PreparedIpcPermissionUpdate,
};
use crate::{
    mm::map_usercopy_error,
    task::{AsThread, ProcStateHint, has_pending_syscall_signal, with_proc_state_hint},
    time::wall_time,
};

fn ipc_time_secs() -> __kernel_time_t {
    wall_time().as_secs() as __kernel_time_t
}

/// Data structure describing a message queue.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[allow(non_camel_case_types)]
pub struct msqid_ds {
    /// operation permission struct
    pub msg_perm: IpcPerm,
    /// time of last msgsnd()
    pub msg_stime: __kernel_time_t,
    /// time of last msgrcv()
    pub msg_rtime: __kernel_time_t,
    /// time of last change by msgctl()
    pub msg_ctime: __kernel_time_t,
    /// current number of bytes on queue
    pub msg_cbytes: __kernel_size_t,
    /// number of messages in queue
    pub msg_qnum: __kernel_size_t,
    /// max number of bytes on queue
    pub msg_qbytes: __kernel_size_t,
    /// pid of last msgsnd()
    pub msg_lspid: __kernel_pid_t,
    /// pid of last msgrcv()
    pub msg_lrpid: __kernel_pid_t,
    unused4: c_ulong,
    unused5: c_ulong,
}

// These IPC records carry Linux's ABI padding as explicit fields (including
// `IpcPerm::pad3`, the alignment hole before its two native-word fields), so
// they derive `Pod` and no Rust padding byte can escape to userspace.  Keep
// the x86_64 layout checked.
//
// `msqid64_ds` ends with two native-word placeholders - the comment above it in
// `include/uapi/asm-generic/msgbuf.h` reads "Pad space is left for: - 2
// miscellaneous 32-bit values" - so the record is 120 bytes, not the 104 that
// the used fields alone would occupy.  The kernel copies the whole 120-byte
// object out (`ipc/msg.c:ksys_msgctl()`, `copy_msqid_to_user()`).
const _: () = {
    assert!(align_of::<IpcPerm>() == 8);
    assert!(size_of::<IpcPerm>() == 48);
    assert!(offset_of!(IpcPerm, key) == 0);
    assert!(offset_of!(IpcPerm, mode) == 20);
    assert!(offset_of!(IpcPerm, unused0) == 32);
    assert!(offset_of!(IpcPerm, unused1) == 40);
    assert!(align_of::<msqid_ds>() == 8);
    assert!(size_of::<msqid_ds>() == 120);
    assert!(offset_of!(msqid_ds, msg_perm) == 0);
    assert!(offset_of!(msqid_ds, msg_stime) == 48);
    assert!(offset_of!(msqid_ds, msg_rtime) == 56);
    assert!(offset_of!(msqid_ds, msg_ctime) == 64);
    assert!(offset_of!(msqid_ds, msg_cbytes) == 72);
    assert!(offset_of!(msqid_ds, msg_qnum) == 80);
    assert!(offset_of!(msqid_ds, msg_qbytes) == 88);
    assert!(offset_of!(msqid_ds, msg_lspid) == 96);
    assert!(offset_of!(msqid_ds, msg_lrpid) == 100);
    assert!(offset_of!(msqid_ds, unused4) == 104);
    assert!(offset_of!(msqid_ds, unused5) == 112);
};

fn write_msqid_ds<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    ptr: *mut msqid_ds,
    value: msqid_ds,
) -> AxResult<()> {
    // `msg_lspid`/`msg_lrpid` are stored as kernel-wide task-group identities
    // and rendered with `pid_vnr()` for the *reader's* PID namespace
    // (`ipc/msg.c:574-575`).
    let mut value = value;
    value.msg_lspid = super::render_task_pid(value.msg_lspid as Pid);
    value.msg_lrpid = super::render_task_pid(value.msg_lrpid as Pid);
    VmMutPtr::vm_write(ptr, memory, value).map_err(map_usercopy_error)
}

struct ReceivedMessage {
    message: Message,
    removed_waiters: Option<Arc<axtask::WaitQueue>>,
}

/// Runtime serialization and scheduler wakeups around the owned IPC object.
/// All queue metadata, payload and lifecycle transitions live in linux-ipc.
pub struct MessageQueue {
    state: QueueState,
    waiters: Arc<axtask::WaitQueue>,
}

impl MessageQueue {
    fn new(id: IpcId, key: i32, mode: __kernel_mode_t, uid: u32, gid: u32) -> Self {
        Self {
            state: QueueState::new(
                id,
                key,
                IpcPermission {
                    uid,
                    gid,
                    cuid: uid,
                    cgid: gid,
                    mode: mode as _,
                },
                MSGMNB,
                ipc_time_secs(),
            ),
            waiters: Arc::new(axtask::WaitQueue::new()),
        }
    }

    /// Encode the native record only at the kernel/ABI boundary. No ABI
    /// padding or reader-specific PID namespace is stored in the object.
    fn permission(&self) -> IpcPerm {
        let permission = self.state.permission();
        IpcPerm {
            key: self.state.key(),
            uid: permission.uid,
            gid: permission.gid,
            cuid: permission.cuid,
            cgid: permission.cgid,
            mode: permission.mode,
            seq: self.state.id().sequence() as _,
            pad1: 0,
            pad2: 0,
            pad3: 0,
            unused0: 0,
            unused1: 0,
        }
    }

    fn snapshot(&self) -> msqid_ds {
        let state = self.state.snapshot();
        msqid_ds {
            msg_perm: self.permission(),
            msg_stime: state.send_time,
            msg_rtime: state.receive_time,
            msg_ctime: state.change_time,
            msg_cbytes: state.bytes as _,
            msg_qnum: state.messages as _,
            msg_qbytes: state.limit as _,
            msg_lspid: state.last_sender,
            msg_lrpid: state.last_receiver,
            unused4: 0,
            unused5: 0,
        }
    }
}

/// The namespace owns this registry; its generic parameter is only the
/// runtime handle retained while a sender/receiver drops the namespace lock.
pub type MsgManager = MessageQueues<Arc<Mutex<MessageQueue>>>;
pub use tk_linux_ipc::sysv_msg::{MSGMAX, MSGMNB, MSGMNI};

/// The raw `IPC_SET` record, still in the caller's user-namespace encoding.
#[derive(Clone, Copy)]
struct MsgSetRequest {
    uid: __kernel_uid_t,
    gid: __kernel_gid_t,
    mode: c_ushort,
    /// Linux `ipc/msg.c:msgctl_down()` declares this parameter as a plain C
    /// `int`, so the 64-bit `msg_qbytes` of the user record is truncated at the
    /// call boundary:
    ///
    /// ```c
    /// static int msgctl_down(struct ipc_namespace *ns, int msqid, int cmd,
    /// 		       struct ipc64_perm *perm, int msg_qbytes)
    /// ```
    ///
    /// The ceiling test then compares that `int` against the `unsigned int`
    /// `ns->msg_ctlmnb` (so the sign is dropped) and the store into the
    /// `unsigned long` `q_qbytes` sign-extends it back.
    qbytes: i32,
}

#[derive(Clone, Copy)]
struct PreparedMsgSet {
    permission: PreparedIpcPermissionUpdate,
    qbytes: usize,
    ctime: __kernel_time_t,
}

impl PreparedMsgSet {
    fn prepare(
        context: &IpcAccessContext,
        current: &IpcPerm,
        request: MsgSetRequest,
        ctime: __kernel_time_t,
    ) -> AxResult<Self> {
        // Linux `ipc/msg.c:msgctl_down()` orders the two remaining refusals:
        //
        // ```c
        // 	if (msg_qbytes > ns->msg_ctlmnb &&
        // 	    !capable(CAP_SYS_RESOURCE)) {
        // 		err = -EPERM;
        // 		goto out_unlock1;
        // 	}
        // 	ipc_lock_object(&msq->q_perm);
        // 	err = ipc_update_perm(perm, ipcp);
        // ```
        //
        // `ipc_update_perm()` is where an owner id with no mapping in the
        // caller's user namespace becomes EINVAL, so the queue-bytes ceiling
        // is tested before the ids are translated.  Both sides of the
        // comparison are 32 bits wide, as in Linux (`int` against the
        // `unsigned int` `msg_ctlmnb`).
        let qbytes = message_queue_byte_limit(request.qbytes, context.may_raise_resource_limit())
            .map_err(|_| AxError::OperationNotPermitted)?;
        let permission = context.prepare_permission_update(
            current,
            context.map_permission_update(request.uid, request.gid, request.mode)?,
        )?;
        Ok(Self {
            permission,
            // `msq->q_qbytes = msg_qbytes;` widens the signed `int` back into
            // the `unsigned long` queue field.
            qbytes,
            ctime,
        })
    }

    fn commit(self, queue: &mut MessageQueue) -> AxResult<()> {
        let mut permission = queue.permission();
        self.permission.commit(&mut permission);
        queue
            .state
            .update_attributes(
                permission.uid,
                permission.gid,
                permission.mode,
                self.qbytes,
                self.ctime,
            )
            .map_err(|_| LinuxError::EIDRM.into())
    }
}

/// Linux `ns->msg_ctlmni`, the per-IPC-namespace message-queue ceiling.
///
/// The sysctl is registered per namespace (`ipc/ipc_sysctl.c:117-124`,
/// `:262-279`), and `ipc_addid(..., ns->msg_ctlmni)` applies it to every
/// allocation (`ipc/util.c:287-291`).  Zero is a legal value and refuses every
/// new queue with ENOSPC; there is no "at least one" floor.
pub(crate) fn msgmni_limit() -> usize {
    current().as_thread().ipc_ns().msgmni()
}

pub(crate) fn set_msgmni_limit(value: usize) -> AxResult<()> {
    current().as_thread().ipc_ns().set_msgmni(value)
}

pub(crate) fn msg_next_id() -> i32 {
    current()
        .as_thread()
        .ipc_ns()
        .msg_manager()
        .lock()
        .requested_id()
}

pub(crate) fn set_msg_next_id(value: i32) -> AxResult<()> {
    // Linux `ipc/ipc_sysctl.c`: the entry is `proc_dointvec_minmax` over
    // `[0, INT_MAX]`, so -1 (the "unset" encoding) is not writable, and the
    // write follows the `ipc_permissions()` rule that `may_set_next_id()`
    // implements.
    if value < 0 {
        return Err(AxError::from(LinuxError::EINVAL));
    }
    let ipc_ns = current().as_thread().ipc_ns();
    if !ipc_ns.may_set_next_id() {
        return Err(AxError::from(LinuxError::EPERM));
    }
    ipc_ns
        .msg_manager()
        .lock()
        .set_requested_id(value)
        .map_err(|_| LinuxError::EINVAL.into())
}

pub(crate) fn sysvipc_msg_snapshot() -> String {
    let mut out =
        String::from(
            "       key      msqid perms      cbytes       qnum lspid lrpid   uid   gid  cuid  \
             cgid      stime      rtime      ctime\n",
        );
    let ipc_ns = current().as_thread().ipc_ns();
    let msg_manager = ipc_ns.msg_manager().lock();
    for (id, queue) in msg_manager.entries() {
        let queue = queue.lock();
        if queue.state.is_removed() {
            continue;
        }
        let ds = queue.snapshot();
        let msqid = id.raw();
        let _ = writeln!(
            out,
            "{:10} {:10} {:5o} {:11} {:10} {:5} {:5} {:5} {:5} {:5} {:5} {:10} {:10} {:10}",
            ds.msg_perm.key,
            msqid,
            ds.msg_perm.mode & 0o777,
            ds.msg_cbytes,
            ds.msg_qnum,
            super::render_task_pid(ds.msg_lspid as Pid),
            super::render_task_pid(ds.msg_lrpid as Pid),
            ds.msg_perm.uid,
            ds.msg_perm.gid,
            ds.msg_perm.cuid,
            ds.msg_perm.cgid,
            ds.msg_stime,
            ds.msg_rtime,
            ds.msg_ctime,
        );
    }
    out
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MsgInfo {
    msgpool: i32,
    msgmap: i32,
    msgmax: i32,
    msgmnb: i32,
    msgmni: i32,
    msgssz: i32,
    msgtql: i32,
    msgseg: u16,
    __padding: u16,
}

const _: () = {
    assert!(align_of::<MsgInfo>() == 4);
    assert!(size_of::<MsgInfo>() == 32);
    assert!(offset_of!(MsgInfo, msgpool) == 0);
    assert!(offset_of!(MsgInfo, msgmap) == 4);
    assert!(offset_of!(MsgInfo, msgmax) == 8);
    assert!(offset_of!(MsgInfo, msgmnb) == 12);
    assert!(offset_of!(MsgInfo, msgmni) == 16);
    assert!(offset_of!(MsgInfo, msgssz) == 20);
    assert!(offset_of!(MsgInfo, msgtql) == 24);
    assert!(offset_of!(MsgInfo, msgseg) == 28);
    assert!(offset_of!(MsgInfo, __padding) == 30);
};

impl MsgInfo {
    fn ipc_info(msgmni: usize) -> Self {
        Self {
            msgpool: MSGMNI.saturating_mul(MSGMNB / 1024) as i32,
            msgmap: MSGMNB as i32,
            msgmax: MSGMAX as i32,
            msgmnb: MSGMNB as i32,
            msgmni: msgmni as i32,
            msgssz: 16,
            msgtql: MSGMNB as i32,
            msgseg: u16::MAX,
            __padding: 0,
        }
    }

    // Mirrors the `MSG_INFO` msgctl command rather than a Rust constructor
    // convention; the name is the Linux operation it answers.
    #[allow(clippy::self_named_constructors)]
    fn msg_info(msg_manager: &MsgManager) -> Self {
        let mut info = Self::ipc_info(msg_manager.limit());
        let stats = msg_manager.statistics(|queue| queue.lock().state.snapshot());
        info.msgpool = stats.queues.min(i32::MAX as usize) as i32;
        info.msgmap = stats.messages.min(i32::MAX as usize) as i32;
        info.msgtql = stats.bytes.min(i32::MAX as usize) as i32;
        info
    }
}

bitflags::bitflags! {
    /// Flags for msgrcv
    #[derive(Debug)]
    pub struct MsgRcvFlags: i32 {
        /// Non-blocking receive (return immediately if no message)
        const IPC_NOWAIT = 0o4000;
        /// Truncate message if too long (instead of failing)
        const MSG_NOERROR = 0o10000;
        /// Copy the message at a zero-based ordinal without removing it
        const MSG_COPY = 0o40000;
        /// Receive any message except of specified type (Linux extension)
        const MSG_EXCEPT = 0o20000;
    }
}

bitflags::bitflags! {
    /// Flags for msgsnd
    #[derive(Debug)]
    pub struct MsgSndFlags: i32 {
        /// Non-blocking send (return immediately if queue full)
        const IPC_NOWAIT = 0o4000;
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct UserMsgbuf {
    pub mtype: i64,     // type of message
    pub mtext: [u8; 0], // actual data, use zero-sized array to simulate flexible array
}

pub fn sys_msgget(key: i32, msgflg: i32) -> AxResult<isize> {
    let current = current();
    let thread = current.as_thread();
    let ipc_ns = thread.ipc_ns();
    let context = IpcAccessContext::for_ipc_namespace(thread.current_cred(), &ipc_ns);
    let current_uid = context.effective_uid_raw();
    let current_gid = context.effective_gid_raw();

    let mut msg_manager = ipc_ns.msg_manager().lock();

    if key != IPC_PRIVATE {
        if let Some(msqid) = msg_manager.id_for_key(key) {
            let queue = msg_manager
                .get_by_id(msqid)
                .ok_or(AxError::from(LinuxError::ENOENT))?
                .lock();
            // ipcget_public: exclusive-create rejection precedes access,
            // and keyed lookup does not check the object's removed bit.
            if msgflg & IPC_EXCL != 0 && msgflg & IPC_CREAT != 0 {
                return Err(LinuxError::EEXIST.into());
            }
            if !context.allows_requested_mode(&queue.permission(), msgflg as _) {
                return Err(LinuxError::EACCES.into());
            }
            return Ok(msqid as isize);
        }
        if msgflg & IPC_CREAT == 0 {
            return Err(LinuxError::ENOENT.into());
        }
    }
    msg_manager
        .try_publish((key != IPC_PRIVATE).then_some(key), |id| {
            Ok::<_, AxError>(Arc::new(Mutex::new(MessageQueue::new(
                id,
                key,
                (msgflg & 0o777) as _,
                current_uid,
                current_gid,
            ))))
        })
        .map(|id| id.raw() as isize)
        .map_err(|error| match error {
            PublishError::KeyExists => LinuxError::EEXIST.into(),
            PublishError::NoSpace => LinuxError::ENOSPC.into(),
            PublishError::Build(error) => error,
        })
}

pub fn sys_msgsnd<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    msqid: i32,
    msgp: *const UserMsgbuf,
    msgsz: usize,
    msgflg: i32,
) -> AxResult<isize> {
    // Linux `ksys_msgsnd()` reads `mtype` first, so a faulting message buffer
    // is reported before any size or identifier validation.  `do_msgsnd()`
    // then checks the size and the identifier, rejects a non-positive type and
    // only afterwards copies the text and resolves the queue.
    // Field addresses are formed with wrapping arithmetic: `msgp` is a user
    // address, not a Rust allocation, so no in-bounds projection is implied.
    let mtype_ptr = msgp
        .wrapping_byte_add(offset_of!(UserMsgbuf, mtype))
        .cast::<i64>();
    let mtype: i64 = VmPtr::vm_read(mtype_ptr, memory).map_err(map_usercopy_error)?;

    // MSGMAX = 8192
    if msgsz > MSGMAX || msqid < 0 {
        return Err(AxError::from(LinuxError::EINVAL)); // EINVAL
    }
    let mtype = MessageType::new(mtype).ok_or(AxError::from(LinuxError::EINVAL))?;
    let current = current();
    let thread = current.as_thread();
    let proc_data = &thread.proc_data;
    let ipc_ns = thread.ipc_ns();
    let context = IpcAccessContext::for_ipc_namespace(thread.current_cred(), &ipc_ns);
    let current_pid = proc_data.proc.pid();
    let flags = MsgSndFlags::from_bits_truncate(msgflg);

    // read data part
    let mtext_ptr = msgp
        .wrapping_byte_add(offset_of!(UserMsgbuf, mtext))
        .cast::<u8>();
    let data_vec = vm_load(memory, mtext_ptr.cast::<u8>(), msgsz).map_err(map_usercopy_error)?;
    let mut message = Message::new(mtype, data_vec);

    let msg_queue = {
        let msg_manager = ipc_ns.msg_manager().lock();
        msg_manager
            .get_by_id(msqid)
            .cloned()
            .ok_or(AxError::from(LinuxError::EINVAL))? // EINVAL - queue does not exist
    };

    loop {
        let waiters = {
            let mut msg_queue = msg_queue.lock();

            if !context.allows(&msg_queue.permission(), IpcAccess::Write) {
                return Err(AxError::from(LinuxError::EACCES)); // EACCES
            }

            if msg_queue.state.is_removed() {
                return Err(AxError::from(LinuxError::EIDRM));
            }

            match msg_queue
                .state
                .try_send(message, current_pid as _, ipc_time_secs())
            {
                Ok(()) => {
                    msg_queue.waiters.notify_all(false);
                    return Ok(0);
                }
                Err(SendError::Full(unsent)) => message = unsent,
                Err(SendError::Removed(_)) => return Err(LinuxError::EIDRM.into()),
                Err(SendError::Allocation) => return Err(AxError::NoMemory),
            }

            if flags.contains(MsgSndFlags::IPC_NOWAIT) {
                return Err(AxError::from(LinuxError::EAGAIN)); // EAGAIN
            }

            msg_queue.waiters.clone()
        };

        if has_pending_syscall_signal(thread) {
            return Err(AxError::Interrupted);
        }
        with_proc_state_hint(ProcStateHint::Interruptible, || {
            waiters.wait_until_interruptible(|| {
                let queue = msg_queue.lock();
                queue.state.send_ready(message.payload().len())
                    || has_pending_syscall_signal(thread)
            })
        })
        .map_err(AxError::from)?;
    }
}

fn prepare_received_message(
    msg_queue: &mut MessageQueue,
    selection: MessageSelection,
    msgsz: usize,
    truncate: bool,
    current_pid: __kernel_pid_t,
) -> AxResult<Option<ReceivedMessage>> {
    // The store removes or snapshots under lock so user copy can run outside
    // it. EFAULT consumes a normal receive; MSG_COPY changes neither storage
    // nor receive metadata.
    let received = msg_queue
        .state
        .try_receive(selection, msgsz, truncate, current_pid, ipc_time_secs())
        .map_err(|error| match error {
            ReceiveError::Removed => AxError::from(LinuxError::EIDRM),
            ReceiveError::TooLarge => AxError::from(LinuxError::E2BIG),
            ReceiveError::CopyBufferTooSmall => AxError::from(LinuxError::EINVAL),
            ReceiveError::Allocation => AxError::NoMemory,
        })?;
    let Some(received) = received else {
        return Ok(None);
    };

    Ok(Some(ReceivedMessage {
        message: received.message,
        removed_waiters: received.removed.then(|| msg_queue.waiters.clone()),
    }))
}

fn copy_received_message<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    msgp: *mut UserMsgbuf,
    received: ReceivedMessage,
) -> AxResult<isize> {
    // Keep mtype-before-payload order so a payload fault has the same
    // partial-copy behavior as the old path.
    let mtype_ptr = msgp
        .wrapping_byte_add(offset_of!(UserMsgbuf, mtype))
        .cast::<i64>();
    VmMutPtr::vm_write(mtype_ptr, memory, received.message.mtype().get())
        .map_err(map_usercopy_error)?;

    let data_ptr = msgp
        .wrapping_byte_add(offset_of!(UserMsgbuf, mtext))
        .cast::<u8>();
    vm_write_slice(memory, data_ptr.cast::<u8>(), received.message.payload())
        .map_err(map_usercopy_error)?;

    Ok(received.message.payload().len() as isize)
}

pub fn sys_msgrcv<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    msqid: i32,
    msgp: *mut UserMsgbuf,
    msgsz: usize,
    msgtyp: i64,
    msgflg: i32,
) -> AxResult<isize> {
    let flags = MsgRcvFlags::from_bits_truncate(msgflg);

    // Linux `ipc/msg.c:do_msgrcv()`:
    //
    // ```c
    // 	if (msqid < 0 || (long) bufsz < 0)
    // 		return -EINVAL;
    // ```
    //
    // The buffer size is read as a *signed* word, so a size whose sign bit is
    // set is a negative buffer and is rejected here, before the MSG_COPY flag
    // combination is examined.  `do_msgsnd()` tests the same way but also
    // bounds the size above with `ns->msg_ctlmax`, so its signed test is
    // subsumed by the bound this implementation already applies.
    if msqid < 0 || (msgsz as isize) < 0 {
        return Err(AxError::from(LinuxError::EINVAL)); // EINVAL
    }
    let selection = if flags.contains(MsgRcvFlags::MSG_COPY) {
        if !flags.contains(MsgRcvFlags::IPC_NOWAIT) {
            return Err(AxError::from(LinuxError::EINVAL)); // EINVAL - MSG_COPY must be used with IPC_NOWAIT
        }
        if flags.contains(MsgRcvFlags::MSG_EXCEPT) {
            return Err(AxError::from(LinuxError::EINVAL)); // EINVAL - MSG_COPY and MSG_EXCEPT are mutually exclusive
        }
        // `do_msgrcv()` builds its MSG_COPY scratch message with
        // `load_msg(buf, min(bufsz, msg_ctlmax))`, which reads the caller's
        // buffer before the queue is looked up.  An unreadable buffer is
        // therefore EFAULT even when the identifier names nothing.
        let probe_len = msgsz.min(MSGMAX);
        vm_load(memory, msgp.cast::<u8>(), probe_len).map_err(map_usercopy_error)?;
        MessageSelection::CopyAt {
            index: msgtyp as usize,
            max_len: probe_len,
        }
    } else {
        MessageSelection::by_type(msgtyp, flags.contains(MsgRcvFlags::MSG_EXCEPT))
    };

    let current = current();
    let thread = current.as_thread();
    let proc_data = &thread.proc_data;
    let ipc_ns = thread.ipc_ns();
    let context = IpcAccessContext::for_ipc_namespace(thread.current_cred(), &ipc_ns);
    let current_pid = proc_data.proc.pid();

    // Get the message queue
    let msg_queue = {
        let msg_manager = ipc_ns.msg_manager().lock();
        msg_manager
            .get_by_id(msqid)
            .cloned()
            .ok_or(AxError::from(LinuxError::EINVAL))? // EINVAL
    };

    loop {
        let (received, waiters) = {
            let mut msg_queue = msg_queue.lock();

            // Permission check
            if !context.allows(&msg_queue.permission(), IpcAccess::Read) {
                return Err(AxError::from(LinuxError::EACCES)); // EACCES
            }

            if msg_queue.state.is_removed() {
                return Err(AxError::from(LinuxError::EIDRM)); // EIDRM
            }

            if let Some(received) = prepare_received_message(
                &mut msg_queue,
                selection,
                msgsz,
                flags.contains(MsgRcvFlags::MSG_NOERROR),
                current_pid as __kernel_pid_t,
            )? {
                (Some(received), None)
            } else if flags.contains(MsgRcvFlags::IPC_NOWAIT) {
                return Err(AxError::from(LinuxError::ENOMSG)); // ENOMSG
            } else {
                (None, Some(msg_queue.waiters.clone()))
            }
        };

        if let Some(received) = received {
            if let Some(waiters) = received.removed_waiters.as_ref() {
                waiters.notify_all(false);
            }
            return copy_received_message(memory, msgp, received);
        }

        if has_pending_syscall_signal(thread) {
            return Err(AxError::Interrupted);
        }
        let waiters = waiters.expect("blocking receive has a wait queue");
        with_proc_state_hint(ProcStateHint::Interruptible, || {
            waiters.wait_until_interruptible(|| {
                let queue = msg_queue.lock();
                queue.state.receive_ready(selection) || has_pending_syscall_signal(thread)
            })
        })
        .map_err(AxError::from)?;
    }
}

pub fn sys_msgctl<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    msqid: i32,
    cmd: i32,
    buf: usize,
) -> AxResult<isize> {
    let current = current();
    let ipc_ns = current.as_thread().ipc_ns();
    let context = IpcAccessContext::for_ipc_namespace(current.as_thread().current_cred(), &ipc_ns);

    // Linux `ksys_msgctl()` rejects a negative identifier before it looks at
    // the command, including for the table-wide IPC_INFO/MSG_INFO commands.
    if msqid < 0 {
        return Err(AxError::from(LinuxError::EINVAL)); // EINVAL
    }

    // Validate command code
    if cmd != IPC_STAT
        && cmd != IPC_SET
        && cmd != IPC_RMID
        && cmd != IPC_INFO
        && cmd != MSG_INFO
        && cmd != MSG_STAT
        && cmd != MSG_STAT_ANY
    {
        // Simplified: do not support some Linux extensions
        return Err(AxError::from(LinuxError::EINVAL)); // EINVAL
    }

    if cmd == IPC_INFO || cmd == MSG_INFO {
        let (info, index) = {
            let manager = ipc_ns.msg_manager().lock();
            let info = if cmd == IPC_INFO {
                MsgInfo::ipc_info(manager.limit())
            } else {
                MsgInfo::msg_info(&manager)
            };
            (info, manager.max_index().max(0) as isize)
        };
        VmMutPtr::vm_write(buf as *mut MsgInfo, memory, info).map_err(map_usercopy_error)?;
        return Ok(index);
    }
    if cmd == MSG_STAT || cmd == MSG_STAT_ANY {
        // Linux `msgctl_stat()`: these two commands take an *index*, and
        // `msq_obtain_object()` resolves it without consulting the sequence
        // number.  They answer with the object's full identifier so a caller
        // iterating by index learns the sequence it must use next.
        let index = ipcid_to_idx(msqid);
        let queue = ipc_ns
            .msg_manager()
            .lock()
            .get_by_index(index)
            .cloned()
            .ok_or(AxError::from(LinuxError::EINVAL))?;
        let (snapshot, published) = {
            let guard = queue.lock();
            // `MSG_STAT_ANY` is the unprivileged probe and skips the mode
            // check; `MSG_STAT` requires read permission.
            if cmd == MSG_STAT && !context.allows(&guard.permission(), IpcAccess::Read) {
                return Err(AxError::from(LinuxError::EACCES));
            }
            // Linux checks `ipc_valid_object()` after the permission test, so
            // EIDRM comes after any EACCES from the test above.
            if guard.state.is_removed() {
                return Err(AxError::from(LinuxError::EIDRM));
            }
            (guard.snapshot(), guard.state.id().raw())
        };
        write_msqid_ds(memory, buf as *mut msqid_ds, snapshot)?;
        return Ok(published as isize);
    }

    // Linux `ipc/msg.c:ksys_msgctl()` copies the `IPC_SET` record out of
    // userspace *before* `msgctl_down()` resolves the identifier:
    //
    // ```c
    // 	case IPC_SET:
    // 		if (copy_msqid_from_user(&msqid64, buf, version))
    // 			return -EFAULT;
    // 		return msgctl_down(ns, msqid, cmd, &msqid64.msg_perm,
    // 				   msqid64.msg_qbytes);
    // ```
    //
    // so a faulting buffer is EFAULT even when the identifier names nothing.
    // The record stays uninterpreted until the queue's own lock is held, so no
    // queue field is changed before every check has succeeded.
    let set_record = if cmd == IPC_SET {
        Some(VmPtr::vm_read(buf as *const msqid_ds, memory).map_err(map_usercopy_error)?)
    } else {
        None
    };

    // Find message queue by msqid
    let msg_queue = {
        let msg_manager = ipc_ns.msg_manager().lock();
        msg_manager
            .get_by_id(msqid)
            .cloned()
            .ok_or(AxError::from(LinuxError::EINVAL))? // EINVAL - Queue does not exist
    };

    // Lock the internal structure of the queue
    let mut msg_queue = msg_queue.lock();
    if cmd == IPC_STAT {
        // Linux `msgctl_stat()` tests `ipcperms(ns, &msq->q_perm, S_IRUGO)`
        // *before* it takes the object lock and runs `ipc_valid_object()`
        // (`ipc/msg.c:544-560`), so a queue already marked for removal is
        // still EACCES for a caller that may not read it.
        if !context.allows(&msg_queue.permission(), IpcAccess::Read) {
            return Err(AxError::from(LinuxError::EACCES)); // EACCES
        }
        if msg_queue.state.is_removed() {
            return Err(AxError::from(LinuxError::EIDRM)); // EIDRM
        }

        // Copy queue status to user space
        let ptr = buf as *mut msqid_ds;
        let snapshot = msg_queue.snapshot();
        drop(msg_queue);
        write_msqid_ds(memory, ptr, snapshot)?;

        return Ok(0);
    }

    if msg_queue.state.is_removed() {
        return Err(AxError::from(LinuxError::EIDRM)); // EIDRM - Queue has been removed
    }
    if !context.may_control(&msg_queue.permission()) {
        return Err(AxError::from(LinuxError::EPERM)); // EPERM
    }

    if cmd == IPC_SET {
        let user_buf = set_record.expect("IPC_SET copied its record before the lookup");
        let request = MsgSetRequest {
            uid: user_buf.msg_perm.uid,
            gid: user_buf.msg_perm.gid,
            mode: user_buf.msg_perm.mode,
            qbytes: user_buf.msg_qbytes as i32,
        };
        let prepared =
            PreparedMsgSet::prepare(&context, &msg_queue.permission(), request, ipc_time_secs())?;
        prepared.commit(&mut msg_queue)?;
        msg_queue.waiters.notify_all(false);

        return Ok(0);
    }
    if cmd == IPC_RMID {
        // Mark the queue as removed
        msg_queue.state.mark_removed(ipc_time_secs());
        msg_queue.waiters.notify_all(false);

        drop(msg_queue); // Release the lock to avoid deadlock

        ipc_ns.msg_manager().lock().remove(msqid);

        return Ok(0);
    }
    // Currently unsupported operations
    // some Linux-specific extensions
    // These Linux-specific extensions are not implemented for now because the basic
    // operations are sufficient and these are not POSIX standard They can be
    // implemented later to support tools like ipcs
    Err(AxError::from(LinuxError::EINVAL)) // EINVAL
}

#[cfg(test)]
mod credential_caller_tests {
    use super::*;
    use crate::task::{Cred, UserNamespace};

    /// Regression: the queue table used to be keyed by the published
    /// identifier with nothing validating the sequence, so a retired msqid
    /// resolved to whichever queue reused its index.
    #[test]
    fn queue_lookup_validates_the_sequence_and_stat_uses_the_index() {
        let _context = crate::test_support::scheduler_test_context();
        let mut manager = MsgManager::new();
        let index = 5;
        let sequence = 7;
        let published = tk_linux_ipc::ipcid_compose(index, sequence);
        manager.set_requested_id(published).unwrap();
        let id = manager
            .try_publish(Some(1), |id| {
                Ok::<_, ()>(Arc::new(Mutex::new(MessageQueue::new(id, 1, 0o600, 0, 0))))
            })
            .unwrap();
        assert_eq!(id, IpcId::from_parts(index, sequence));
        assert!(manager.get_by_id(published).is_some());
        assert!(manager.get_by_id(index).is_none());
        assert!(
            manager
                .get_by_id(tk_linux_ipc::ipcid_compose(index, sequence + 1))
                .is_none()
        );
        assert!(manager.get_by_index(index).is_some());
        assert!(manager.get_by_index(index + 1).is_none());
        assert_eq!(manager.max_index(), index);
        manager.remove(published);
        assert!(manager.get_by_index(index).is_none());
        assert_eq!(manager.len(), 0);
        assert_eq!(manager.max_index(), -1);
    }

    #[test]
    fn credential_caller_msg_set_resource_failure_rolls_back_every_field() {
        let root_ns = UserNamespace::try_new_root().unwrap();
        let actor = Cred::try_root(root_ns.clone()).unwrap();
        let mut context = IpcAccessContext::new(actor, root_ns);
        context.authority.resource_override = false;

        let mut queue = MessageQueue::new(IpcId::from_parts(0, 0), 1, 0o600, 0, 0);
        queue
            .state
            .update_attributes(0, 0, 0o600, MSGMNB, 41)
            .unwrap();
        let before = (
            queue.permission().uid,
            queue.permission().gid,
            queue.permission().mode,
            queue.state.limit(),
            queue.state.snapshot().change_time,
        );
        let request = MsgSetRequest {
            uid: context.effective_uid_raw(),
            gid: context.effective_gid_raw(),
            mode: 0o666,
            qbytes: MSGMNB as i32 + 1,
        };

        let result = PreparedMsgSet::prepare(&context, &queue.permission(), request, 99)
            .and_then(|prepared| prepared.commit(&mut queue));
        assert_eq!(result, Err(AxError::OperationNotPermitted));
        assert_eq!(
            (
                queue.permission().uid,
                queue.permission().gid,
                queue.permission().mode,
                queue.state.limit(),
                queue.state.snapshot().change_time,
            ),
            before
        );
    }

    #[test]
    fn credential_caller_cap_sys_resource_only_lifts_qbytes_ceiling() {
        let root_ns = UserNamespace::try_new_root().unwrap();
        let actor = Cred::try_root(root_ns.clone()).unwrap();
        let mut context = IpcAccessContext::new(actor, root_ns);
        context.authority = super::super::IpcAuthority {
            resource_override: true,
            ..super::super::IpcAuthority::NONE
        };
        let request = MsgSetRequest {
            uid: context.effective_uid_raw(),
            gid: context.effective_gid_raw(),
            mode: 0o600,
            qbytes: MSGMNB as i32 + 1,
        };

        let owned = MessageQueue::new(IpcId::from_parts(0, 0), 1, 0o600, 0, 0);
        assert!(PreparedMsgSet::prepare(&context, &owned.permission(), request, 99).is_ok());

        let foreign = MessageQueue::new(IpcId::from_parts(0, 0), 1, 0o600, 2000, 200);
        assert!(matches!(
            PreparedMsgSet::prepare(&context, &foreign.permission(), request, 99),
            Err(AxError::OperationNotPermitted)
        ));
    }
}

#[cfg(test)]
mod receive_copyout_tests {
    use core::mem::MaybeUninit;

    use tk_linux_usercopy::{UserCopyError, VmResult};

    use super::*;

    struct FaultMemory;

    // SAFETY: this provider deliberately faults every user access.
    unsafe impl UserMemory for FaultMemory {
        fn read(&mut self, _start: usize, _dst: &mut [MaybeUninit<u8>]) -> VmResult {
            Err(UserCopyError::BadAddress)
        }

        fn write(&mut self, _start: usize, _src: &[u8]) -> VmResult {
            Err(UserCopyError::BadAddress)
        }
    }

    fn queue_with_one_message() -> MessageQueue {
        let mut queue = MessageQueue::new(IpcId::from_parts(0, 0), 1, 0o600, 0, 0);
        queue
            .state
            .try_send(
                Message::new(MessageType::new(7).unwrap(), b"payload".to_vec()),
                0,
                0,
            )
            .unwrap();
        queue
    }

    #[test]
    fn receive_fault_consumes_normal_message_before_copyout() {
        let mut queue = queue_with_one_message();
        let received = prepare_received_message(&mut queue, MessageSelection::First, 64, false, 77)
            .unwrap()
            .unwrap();
        let status = queue.snapshot();
        assert_eq!(
            (status.msg_qnum, status.msg_cbytes, status.msg_lrpid),
            (0, 0, 77)
        );
        assert!(received.removed_waiters.is_some());

        let mut provider = FaultMemory;
        let mut memory = UserMemoryContext::new(&mut provider);
        assert_eq!(
            copy_received_message(
                &mut memory,
                core::ptr::dangling_mut::<UserMsgbuf>(),
                received
            ),
            Err(AxError::BadAddress)
        );
        let status = queue.snapshot();
        assert_eq!((status.msg_qnum, status.msg_cbytes), (0, 0));
    }

    #[test]
    fn msg_copy_fault_leaves_message_queued() {
        let mut queue = queue_with_one_message();
        let selection = MessageSelection::CopyAt {
            index: 0,
            max_len: 64,
        };
        let received = prepare_received_message(&mut queue, selection, 64, false, 77)
            .unwrap()
            .unwrap();
        let status = queue.snapshot();
        assert_eq!(
            (status.msg_qnum, status.msg_cbytes, status.msg_lrpid),
            (1, 7, 0)
        );
        assert!(received.removed_waiters.is_none());

        let mut provider = FaultMemory;
        let mut memory = UserMemoryContext::new(&mut provider);
        assert_eq!(
            copy_received_message(
                &mut memory,
                core::ptr::dangling_mut::<UserMsgbuf>(),
                received
            ),
            Err(AxError::BadAddress)
        );
        let status = queue.snapshot();
        assert_eq!((status.msg_qnum, status.msg_cbytes), (1, 7));
    }
}
