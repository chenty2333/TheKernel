use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::AtomicU16;

use axerrno::{AxError, AxResult, LinuxError};
use axhal::uspace::UserContext;
use axtask::{
    AxTaskExt, SchedClass, UtilizationBounds, current, prepare_task_with_sched_from,
    publish_prepared_task, reclaim_exited_tasks, reserve_prepared_task,
    set_prepared_task_reset_on_spawn, set_prepared_task_uclamp_request,
    set_prepared_task_utilization_bounds, task_scheduling_snapshot, yield_now,
};
use bitflags::bitflags;
use linux_raw_sys::general::*;
use tk_linux_process::{ClonePlan as LinuxClonePlan, ProcessAbiError, clone_flag_admission};
use tk_linux_process_adapter::{Pid, ProcessError};
use tk_linux_sched as linux_sched;
use tk_linux_signal::{
    SignalInfo, Signo,
    api::{SharedSignalActions, SignalActions},
};

use crate::{
    file::{FdTable, FileDescription, PidFd, current_fd_table, reserve_fd, try_new_process_scope},
    keyring::{self, KeyTaskOwner},
    mm::{UserMemoryCapability, copy_from_kernel, map_usercopy_error},
    pseudofs::cgroup,
    readiness::block_on_poll_set_interruptible_if,
    syscall::task::thread::{cet_default_shadow_stack_size, map_cet_default_shadow_stack},
    task::{
        AsThread, Cred, CredentialSlot, Dumpability, FsContextSlot, InitialProcessThreadAdmission,
        NamespaceProxy, NetworkNamespace, PendingCredentialPublication, PendingThreadPublication,
        ProcessAccessState, ProcessData, ProcessIdentity, ProcessInitialAdmission,
        ProcessThreadAdmission, PtraceRelationshipOrigin, SchedulerSeed, SemUndoState,
        TaskParentChoice, Thread, fs_context_publication, get_process_data, get_task,
        linux_pid_from_task_id, lock_task_parent_publication, notify_ptrace_attach_stop,
        prepare_task_table_admission, process_domain, real_parent_node_for_choice,
        send_signal_thread_inner, set_task_user_address_space, try_new_user_task, try_tasks,
    },
};

const PTRACE_O_TRACEFORK: u32 = 1 << 1;
const PTRACE_O_TRACEVFORK: u32 = 1 << 2;
const PTRACE_O_TRACECLONE: u32 = 1 << 3;
const PTRACE_EVENT_FORK: u8 = 1;
const PTRACE_EVENT_VFORK: u8 = 2;
const PTRACE_EVENT_CLONE: u8 = 3;

/// The exact-parent choice both the retained `real_parent` identity and the
/// published relation are derived from, so the two can never disagree.
fn clone_task_parent_choice(flags: CloneFlags, caller: &Thread) -> TaskParentChoice {
    if flags.intersects(CloneFlags::PARENT | CloneFlags::THREAD) {
        TaskParentChoice::Inherit(caller.task_parent_node().clone())
    } else {
        TaskParentChoice::Caller(caller.task_parent_node().clone())
    }
}

fn clone_ptrace_event(flags: CloneFlags, exit_signal: Option<Signo>, options: u32) -> Option<u8> {
    if flags.contains(CloneFlags::UNTRACED) { return None; }
    let (event, option) = if flags.contains(CloneFlags::VFORK) {
        (PTRACE_EVENT_VFORK, PTRACE_O_TRACEVFORK)
    } else if exit_signal != Some(Signo::SIGCHLD) {
        (PTRACE_EVENT_CLONE, PTRACE_O_TRACECLONE)
    } else {
        (PTRACE_EVENT_FORK, PTRACE_O_TRACEFORK)
    };
    (options & option != 0).then_some(event)
}

fn interrupt_ptrace_stop_siblings(proc_data: &ProcessData) {
    for tid in proc_data.proc.thread_ids() {
        if let Ok(task) = get_task(tid) {
            task.interrupt();
        }
    }
}

fn should_yield_after_clone(flags: CloneFlags) -> bool {
    // VFORK enters the readiness-armed parent wait immediately after publication;
    // yielding first adds a scheduler window without advancing its handshake.
    !flags.contains(CloneFlags::VFORK)
        && flags.intersects(
            CloneFlags::THREAD
                | CloneFlags::VM
                | CloneFlags::PARENT_SETTID
                | CloneFlags::CHILD_SETTID
                | CloneFlags::CHILD_CLEARTID,
        )
}

const fn clone_signal_altstack(flags: CloneFlags) -> crate::task::ForkSignalAltStack {
    if flags.contains(CloneFlags::VM) && !flags.contains(CloneFlags::VFORK) {
        crate::task::ForkSignalAltStack::Clear
    } else {
        crate::task::ForkSignalAltStack::Inherit
    }
}

/// CET stack handling is intentionally distinct from ordinary address-space
/// clone handling. A vfork child borrows the parent's active stack lease in
/// the shared address space required by `CLONE_VFORK | CLONE_VM`.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CetShadowStackCloneMode {
    ForkCow,
    BorrowVfork,
    NewSharedMmThread,
}

#[cfg(target_arch = "x86_64")]
const fn clone_inherits_cet_handler_state(flags: CloneFlags) -> bool {
    !flags.contains(CloneFlags::VM) || flags.contains(CloneFlags::VFORK)
}

#[cfg(target_arch = "x86_64")]
const fn cet_shadow_stack_clone_mode(flags: CloneFlags) -> CetShadowStackCloneMode {
    if flags.contains(CloneFlags::VFORK) {
        CetShadowStackCloneMode::BorrowVfork
    } else if flags.contains(CloneFlags::VM) {
        CetShadowStackCloneMode::NewSharedMmThread
    } else {
        CetShadowStackCloneMode::ForkCow
    }
}

/// Size a private automatic shadow stack for a new shared-mm child.
///
/// The legacy `clone(2)` ABI has no stack-size field, so it retains the
/// RLIMIT_STACK-derived default.  In contrast, `clone3(CLONE_VM)` must carry
/// an explicit non-zero `stack_size`: the ordinary stack pointer is not a
/// size, and borrowing the parent's default would make peer teardown unsafe.
/// Keep this check next to CET's clone-mode decision so failed validation
/// leaves the shared address space untouched.
#[cfg(target_arch = "x86_64")]
fn cet_shared_mm_shadow_stack_size(
    api: CloneApi,
    stack_size: usize,
    rlimit_stack: u64,
) -> AxResult<usize> {
    if api == CloneApi::Clone3 && stack_size == 0 {
        return Err(AxError::InvalidInput);
    }
    cet_default_shadow_stack_size(stack_size, rlimit_stack)
}

fn clone_namespace_owner(
    flags: CloneFlags,
    parent_cred: &Cred,
    child_cred: &Cred,
) -> AxResult<Arc<crate::task::UserNamespace>> {
    let owner = child_cred.user_ns().clone();
    if flags.intersects(
        CloneFlags::NEWCGROUP
            | CloneFlags::NEWNS
            | CloneFlags::NEWUTS
            | CloneFlags::NEWIPC
            | CloneFlags::NEWPID
            | CloneFlags::NEWNET
            | CloneFlags::NEWTIME,
    ) && !crate::task::security::prepared_credential_namespace_capable(
        parent_cred,
        child_cred,
        &owner,
        CAP_SYS_ADMIN,
    ) {
        return Err(AxError::OperationNotPermitted);
    }
    Ok(owner)
}

fn clone_process_access_state(
    flags: CloneFlags,
    parent_dumpability: Dumpability,
    parent: Arc<ProcessAccessState>,
) -> AxResult<Arc<ProcessAccessState>> {
    if flags.contains(CloneFlags::VM) {
        Ok(parent)
    } else {
        ProcessAccessState::try_new(parent_dumpability, parent.owner_user_ns().clone())
    }
}

enum CloneThreadPublication {
    Live(ProcessThreadAdmission),
    Initial(InitialProcessThreadAdmission),
}

impl CloneThreadPublication {
    const fn is_initial(&self) -> bool {
        matches!(self, Self::Initial(_))
    }

    fn commit(self) -> PendingThreadPublication {
        match self {
            Self::Live(admission) => admission.commit(),
            Self::Initial(admission) => {
                let (process, completion) = admission.commit();
                drop(process);
                completion
            }
        }
    }
}

/// Keeps a private child's CET VMA transactional until all fallible clone
/// admissions have completed.  This also matters for CLONE_VM: a failed child
/// must not leave a stack record in the parent's mm.
#[cfg(target_arch = "x86_64")]
#[derive(Default)]
struct CetStackLease {
    committed: bool,
}

#[cfg(target_arch = "x86_64")]
impl CetStackLease {
    fn commit(&mut self) {
        self.committed = true;
    }

    const fn needs_cleanup(&self) -> bool {
        !self.committed
    }
}

#[cfg(target_arch = "x86_64")]
struct PendingCetDefaultShadowStack {
    aspace: Arc<axsync::Mutex<crate::mm::AddrSpace>>,
    tid: u32,
    lease: CetStackLease,
}

#[cfg(target_arch = "x86_64")]
impl PendingCetDefaultShadowStack {
    fn commit(&mut self) {
        self.lease.commit();
    }
}

#[cfg(target_arch = "x86_64")]
impl Drop for PendingCetDefaultShadowStack {
    fn drop(&mut self) {
        if self.lease.needs_cleanup() {
            let wake = {
                crate::syscall::task::thread::unmap_cet_default_shadow_stack(
                    &mut self.aspace.lock(),
                    self.tid,
                )
            };
            wake.finish();
        }
    }
}

/// A default-stack owner is cleanup metadata only.  In particular, a valid
/// explicit `map_shadow_stack(2)` pivot remains the child's live SSP even
/// after a CLONE_VM peer removed the parent's automatic-stack record.
#[cfg(target_arch = "x86_64")]
const fn child_cet_state_after_clone(
    mut parent: axhal::asm::UserCetState,
    fresh_ssp: Option<u64>,
) -> axhal::asm::UserCetState {
    if let Some(ssp) = fresh_ssp {
        parent.pl3_ssp = ssp;
    }
    parent
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CloneCredentialPublicationKind {
    Fork,
    UserNamespace,
}

const fn clone_credential_publication_kind(
    flags: CloneFlags,
) -> Option<CloneCredentialPublicationKind> {
    if flags.contains(CloneFlags::THREAD) {
        None
    } else if flags.contains(CloneFlags::NEWUSER) {
        Some(CloneCredentialPublicationKind::UserNamespace)
    } else {
        Some(CloneCredentialPublicationKind::Fork)
    }
}

const IOPRIO_CLASS_SHIFT: u32 = 13;

fn inherited_ioprio(raw: u16) -> Option<u16> {
    let class = (raw as u32) >> IOPRIO_CLASS_SHIFT;
    (1..=3).contains(&class).then_some(raw)
}

/// Select the child's Linux I/O-priority context before any child becomes
/// visible. `CLONE_IO` shares the parent's context; ordinary fork/clone
/// copies only an explicitly selected class and otherwise starts in
/// `IOPRIO_CLASS_NONE`, matching Linux's `copy_io()` path.
fn clone_io_context_snapshot(
    flags: CloneFlags,
    parent_context: Option<Arc<AtomicU16>>,
) -> AxResult<Option<Arc<AtomicU16>>> {
    if flags.contains(CloneFlags::IO) {
        return Ok(parent_context);
    }

    let Some(parent_context) = parent_context else {
        // Linux's copy_io() leaves a task with no io_context unallocated.
        return Ok(None);
    };
    let raw = parent_context.load(core::sync::atomic::Ordering::Acquire);
    let Some(raw) = inherited_ioprio(raw) else {
        // A CLASS_NONE context carries no effective I/O priority. Linux's
        // ordinary fork path copies only a valid class and keeps the child
        // context unmaterialized, so a later CLONE_IO cannot accidentally
        // share this empty snapshot.
        return Ok(None);
    };
    Arc::try_new(AtomicU16::new(raw))
        .map(Some)
        .map_err(|_| AxError::NoMemory)
}

fn clone_io_context(
    flags: CloneFlags,
    parent: &crate::task::Thread,
) -> AxResult<Option<Arc<AtomicU16>>> {
    clone_io_context_snapshot(flags, parent.io_context())
}

/// Preserves the existing process-lifecycle protection through secondary
/// publication, group-exit handoff, and TID stores, then releases it before an
/// infallible security callback and runqueue publication.
fn release_clone_lifecycle_then<P>(process_lifecycle_lock: P, notify: impl FnOnce()) {
    drop(process_lifecycle_lock);
    notify();
}

fn map_process_error(error: ProcessError) -> AxError {
    match error {
        ProcessError::NoMemory | ProcessError::Capacity => AxError::NoMemory,
        ProcessError::AlreadyExists => AxError::AlreadyExists,
        ProcessError::NotPublished | ProcessError::NotLive | ProcessError::NotInitialized => {
            AxError::NoSuchProcess
        }
        ProcessError::WrongDomain => AxError::BadState,
        _ => AxError::BadState,
    }
}

bitflags! {
    /// Options for use with [`sys_clone`] and [`sys_clone3`].
    #[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
    pub struct CloneFlags: u64 {
        /// The calling process and the child process run in the same memory space.
        const VM = CLONE_VM as u64;
        /// The caller and the child process share the same filesystem information.
        const FS = CLONE_FS as u64;
        /// The calling process and the child process share the same file descriptor table.
        const FILES = CLONE_FILES as u64;
        /// The calling process and the child process share the same table of signal handlers.
        const SIGHAND = CLONE_SIGHAND as u64;
        /// Sets pidfd to the child process's PID file descriptor.
        const PIDFD = CLONE_PIDFD as u64;
        /// If the calling process is being traced, then trace the child also.
        const PTRACE = CLONE_PTRACE as u64;
        /// The execution of the calling process is suspended until the child releases
        /// its virtual memory resources via a call to execve(2) or _exit(2) (as with vfork(2)).
        const VFORK = CLONE_VFORK as u64;
        /// The parent of the new child (as returned by getppid(2)) will be the same
        /// as that of the calling process.
        const PARENT = CLONE_PARENT as u64;
        /// The child is placed in the same thread group as the calling process.
        const THREAD = CLONE_THREAD as u64;
        /// The cloned child is started in a new mount namespace.
        const NEWNS = CLONE_NEWNS as u64;
        /// The child and the calling process share a single list of System V
        /// semaphore adjustment values.
        const SYSVSEM = CLONE_SYSVSEM as u64;
        /// The TLS (Thread Local Storage) descriptor is set to tls.
        const SETTLS = CLONE_SETTLS as u64;
        /// Store the child thread ID in the parent's memory.
        const PARENT_SETTID = CLONE_PARENT_SETTID as u64;
        /// Clear (zero) the child thread ID in child memory when the child exits,
        /// and do a wakeup on the futex at that address.
        const CHILD_CLEARTID = CLONE_CHILD_CLEARTID as u64;
        /// A tracing process cannot force `CLONE_PTRACE` on this child process.
        const UNTRACED = CLONE_UNTRACED as u64;
        /// Store the child thread ID in the child's memory.
        const CHILD_SETTID = CLONE_CHILD_SETTID as u64;
        /// Create the process in a new cgroup namespace.
        const NEWCGROUP = CLONE_NEWCGROUP as u64;
        /// Create the process in a new UTS namespace.
        const NEWUTS = CLONE_NEWUTS as u64;
        /// Create the process in a new IPC namespace.
        const NEWIPC = CLONE_NEWIPC as u64;
        /// Create the process in a new user namespace.
        const NEWUSER = CLONE_NEWUSER as u64;
        /// Create the process in a new PID namespace.
        const NEWPID = CLONE_NEWPID as u64;
        /// Create the process in a new network namespace.
        const NEWNET = CLONE_NEWNET as u64;
        /// Create the child in a new time namespace.
        ///
        /// The child receives this namespace as both its active time
        /// namespace and its `time_for_children` attachment, just as Linux's
        /// copy_time_ns() does for CLONE_NEWTIME.
        const NEWTIME = CLONE_NEWTIME as u64;
        /// The new process shares an I/O context with the calling process.
        const IO = CLONE_IO as u64;
        /// Clear signal handlers on clone (since Linux 5.5).
        const CLEAR_SIGHAND = 0x100000000u64;
        /// Clone into specific cgroup (since Linux 5.7).
        const INTO_CGROUP = 0x200000000u64;
        /// (Deprecated) Causes the parent not to receive a signal when the child terminated.
        const DETACHED = CLONE_DETACHED as u64;
        /// The child is reaped as it exits, so it never becomes a zombie and
        /// never signals its parent.
        const AUTOREAP = 1 << 34;
        /// The child starts with `no_new_privs` set.
        const NNP = 1 << 35;
        /// The child dies with the pidfd created for it.
        const PIDFD_AUTOKILL = 1 << 36;
        /// The child receives a mount namespace with no mounts at all.
        const EMPTY_MNTNS = 1 << 37;
    }
}

fn clone_pidfd_status(flags: CloneFlags) -> u32 {
    O_RDWR
        | if flags.contains(CloneFlags::THREAD) { O_EXCL } else { 0 }
        | if flags.contains(CloneFlags::PIDFD_AUTOKILL) { O_TRUNC } else { 0 }
}

fn check_rlimit_nproc(thread: &Thread) -> AxResult<()> {
    let proc_data = &thread.proc_data;
    let uid = thread.real_uid();
    let cred = thread.current_cred();
    let user_ns = cred.user_ns().clone();
    if cred.is_initial_root_ruid()
        || cred.has_effective_capability(CAP_SYS_RESOURCE)
        || cred.has_effective_capability(CAP_SYS_ADMIN)
    {
        return Ok(());
    }

    let limit = proc_data.rlim.read()[RLIMIT_NPROC].current;
    if limit == RLIM_INFINITY as i64 as u64 {
        return Ok(());
    }

    let count = try_tasks()?
        .into_iter()
        .filter(|task| {
            let thread = task.as_thread();
            // RLIMIT_NPROC is charged to the real UID in its owning user
            // namespace. A raw kuid alone is insufficient: distinct nested
            // user namespaces can map the same numeric UID and must not
            // consume one another's process budget.
            !thread.pending_exit()
                && thread.real_uid() == uid
                && Arc::ptr_eq(thread.current_cred().user_ns(), &user_ns)
        })
        .count() as u64;

    if count >= limit {
        return Err(AxError::from(LinuxError::EAGAIN));
    }

    Ok(())
}

/// Unified arguments for clone/clone3/fork/vfork.
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub struct CloneArgs {
    pub flags: CloneFlags,
    pub exit_signal: u64,
    pub stack: usize,
    /// The explicit `clone3.stack_size` paired with `stack`.  `clone(2)` has
    /// no size field and therefore supplies zero, selecting the RLIMIT_STACK
    /// based CET default when a shared-mm child needs its own shadow stack.
    pub stack_size: usize,
    pub tls: usize,
    pub parent_tid: usize,
    pub child_tid: usize,
    pub pidfd: usize,
    pub cgroup_fd: Option<i32>,
    /// clone3 namespace-local PIDs, ordered innermost-to-outermost.
    /// The task runtime identity remains opaque; these values are installed
    /// only in the Linux PID namespace tables during publication.
    pub set_tid: [Pid; tk_linux_process::SetTidPlan::MAX_ENTRIES],
    pub set_tid_size: usize,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(super) enum CloneApi {
    Clone,
    Clone3,
}

/// Ambient facts `copy_process()` reads from the calling task instead of from
/// the request itself.
///
/// They are arguments rather than lookups so admission stays a pure function
/// of its inputs: the host unit tests drive it without a task context, and a
/// caller cannot accidentally judge one task's request against another task's
/// state.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct CloneCallerState {
    /// `current->signal->autoreap`, set by the caller's own `CLONE_AUTOREAP`.
    pub(super) autoreap: bool,
    /// `capable(CAP_SYS_ADMIN)` for the calling task.
    pub(super) cap_sys_admin: bool,
}

impl CloneArgs {
    fn wait_for_vfork(proc_data: &ProcessData) -> AxResult<()> {
        block_on_poll_set_interruptible_if(
            &proc_data.vfork_event,
            || {
                if !proc_data.vfork_in_progress() {
                    Ok(())
                } else {
                    Err(AxError::WouldBlock)
                }
            },
            || {
                let current = current();
                let thread = current.as_thread();
                thread.pending_exit()
                    || crate::task::has_pending_sigkill(thread)
                    || thread.proc_data.should_exit_for_exec(thread.kernel_tid())
            },
        )
    }

    pub(super) fn validate_for(&self, api: CloneApi, caller: CloneCallerState) -> AxResult<()> {
        let Self {
            flags,
            set_tid_size,
            set_tid,
            ..
        } = self;

        // This is normally guaranteed by clone3's bounded usercopy plan, but
        // keep the common clone admission total: no internal caller may turn
        // a malformed count into an out-of-bounds slice before the namespace
        // reservation transaction is created.
        if *set_tid_size > set_tid.len() {
            return Err(AxError::InvalidInput);
        }

        // copy_process() rules for the flags clone3 added past the legacy
        // mask, evaluated before the older shape checks below because Linux
        // reaches them first. The caller's own autoreap bit is what matters
        // here, not the child's: CLONE_PARENT would hand the child to a
        // grandparent that never asked to reap it.
        let exit_signal = u8::try_from(self.exit_signal).map_err(|_| AxError::InvalidInput)?;
        clone_flag_admission(
            flags.bits(),
            exit_signal,
            caller.autoreap,
            caller.cap_sys_admin,
        )
        .map_err(|error| match error {
            ProcessAbiError::PermissionDenied => AxError::OperationNotPermitted,
            _ => AxError::InvalidInput,
        })?;

        if flags.contains(CloneFlags::THREAD)
            && !flags.contains(CloneFlags::VM | CloneFlags::SIGHAND)
        {
            return Err(AxError::InvalidInput);
        }
        if flags.contains(CloneFlags::SIGHAND) && !flags.contains(CloneFlags::VM) {
            return Err(AxError::InvalidInput);
        }
        // Linux's CLONE_CLEAR_SIGHAND is an alternative to inheriting the
        // caller's sighand table.  Asking for both modes at once is invalid;
        // do not let the construction path choose one based on branch order.
        if flags.contains(CloneFlags::SIGHAND | CloneFlags::CLEAR_SIGHAND) {
            return Err(AxError::InvalidInput);
        }
        // Linux forbids creating a user namespace inside an existing thread
        // group or while sharing fs_struct with the parent. Either shape would
        // make one thread group's credentials span user namespaces or let the
        // new namespace retain a parent-owned root/cwd security context.
        if flags.contains(CloneFlags::NEWUSER)
            && flags.intersects(CloneFlags::THREAD | CloneFlags::PARENT | CloneFlags::FS)
        {
            return Err(AxError::InvalidInput);
        }
        if flags.contains(CloneFlags::VFORK | CloneFlags::THREAD) {
            return Err(AxError::InvalidInput);
        }
        if flags.contains(CloneFlags::VFORK) && !flags.contains(CloneFlags::VM) {
            return Err(AxError::InvalidInput);
        }
        if flags.contains(CloneFlags::NEWIPC | CloneFlags::SYSVSEM) {
            return Err(AxError::InvalidInput);
        }
        // A new mount namespace cannot share the caller's fs_struct. Linux
        // rejects the contradictory root/cwd ownership request as EINVAL; it
        // is not an indication that mount namespaces are unsupported.
        if flags.contains(CloneFlags::NEWNS | CloneFlags::FS) {
            return Err(AxError::InvalidInput);
        }
        if flags.contains(CloneFlags::DETACHED) {
            match api {
                CloneApi::Clone if !flags.contains(CloneFlags::PIDFD) => {}
                CloneApi::Clone | CloneApi::Clone3 => return Err(AxError::InvalidInput),
            }
        }
        if flags.contains(CloneFlags::THREAD)
            && flags.intersects(
                CloneFlags::NEWCGROUP
                    | CloneFlags::NEWNS
                    | CloneFlags::NEWUTS
                    | CloneFlags::NEWIPC
                    | CloneFlags::NEWPID
                    | CloneFlags::NEWNET
                    | CloneFlags::NEWTIME,
            )
        {
            return Err(AxError::InvalidInput);
        }

        if flags.contains(CloneFlags::INTO_CGROUP)
            && (api != CloneApi::Clone3 || flags.contains(CloneFlags::THREAD))
        {
            return Err(AxError::InvalidInput);
        }

        Ok(())
    }

    pub(super) fn do_clone(
        self,
        uctx: &mut UserContext,
        api: CloneApi,
        caller_memory: &UserMemoryCapability,
    ) -> AxResult<isize> {
        let caller = {
            let curr = current();
            let thread = curr.as_thread();
            CloneCallerState {
                autoreap: thread.proc_data.autoreap(),
                cap_sys_admin: thread.has_effective_capability(CAP_SYS_ADMIN),
            }
        };
        self.validate_for(api, caller)?;

        let Self {
            flags,
            exit_signal,
            stack,
            stack_size,
            tls,
            parent_tid,
            child_tid,
            pidfd,
            cgroup_fd,
            set_tid,
            set_tid_size,
        } = self;

        debug!(
            "do_clone <= flags: {flags:?}, exit_signal: {exit_signal}, stack: {stack:#x}, tls: \
             {tls:#x}"
        );
        const CSIGNAL: u64 = 0x7f;
        if exit_signal & !CSIGNAL != 0 {
            return Err(AxError::InvalidInput);
        }
        let exit_signal = if exit_signal > 0 {
            Some(Signo::from_repr(exit_signal as u8).ok_or(AxError::InvalidInput)?)
        } else {
            None
        };

        let mut new_uctx = *uctx;
        if stack != 0 {
            new_uctx.set_sp(stack);
        }
        if flags.contains(CloneFlags::SETTLS) {
            new_uctx.set_tls(tls);
        }
        new_uctx.set_retval(0);

        let curr = current();
        let calling_thread = curr.as_thread();
        // Snapshot only thread execution state. The fresh child manager must
        // never inherit pending records or an in-flight delivery reservation.
        let signal_execution_state = calling_thread.fork_signal_execution_state();
        let signal_altstack = clone_signal_altstack(flags);
        let old_proc_data = &calling_thread.proc_data;
        // Linux refuses to give either global init or a PID-namespace init a
        // sibling through CLONE_PARENT.  Such a child would otherwise share
        // an unreapable parent relation.  `Process::is_init()` is scoped to
        // the reaper domain, so it covers both cases without a global-PID
        // special case.
        if flags.contains(CloneFlags::PARENT) && old_proc_data.proc.is_init() {
            return Err(AxError::InvalidInput);
        }
        // unshare(CLONE_NEWPID) changes only pid_ns_for_children.  A thread
        // clone must stay in the caller's active PID namespace even when a
        // different namespace is queued for a future process child.
        let active_pid_ns = calling_thread.pid_ns();
        let children_pid_ns = calling_thread.pid_ns_for_children();
        if flags.contains(CloneFlags::THREAD) && !Arc::ptr_eq(&active_pid_ns, &children_pid_ns) {
            return Err(AxError::InvalidInput);
        }
        // copy_process() does not consume the supplied exit signal for a
        // CLONE_PARENT process: its group leader inherits the caller's group
        // leader signal.  Thread clones have no process-level signal slot at
        // all, so this value is used only by the new-process branch below.
        let child_exit_signal = if flags.contains(CloneFlags::PARENT) {
            old_proc_data.proc.exit_signal().and_then(Signo::from_repr)
        } else {
            exit_signal
        };
        // Reserve the Linux rseq child snapshot only after every clone shape
        // depending on the caller's live namespace/process identity has been
        // rejected. The guard cancels automatically on every later failure
        // path and commits only with final child publication.
        let rseq_fork = calling_thread.prepare_rseq_fork(flags.contains(CloneFlags::VM))?;
        let inherited_seccomp = calling_thread.seccomp_snapshot();
        let calling_tid = linux_pid_from_task_id(curr.id().as_u64())?;
        // CLONE_UNTRACED wins over inherited tracing and suppresses the
        // parent event. Every inherited child, including CLONE_THREAD, owns
        // its own task relationship and initial stop.
        let parent_ptrace = (!flags.contains(CloneFlags::UNTRACED))
            .then(|| calling_thread.ptrace_clone_snapshot(calling_thread.kernel_tid()))
            .flatten();
        let credential_publication_kind = clone_credential_publication_kind(flags);
        // Every branch derives from one immutable calling-task snapshot.
        // Threads share its exact composite identity; a new process gets a
        // separately prepared module-state clone in its own outer credential.
        let (parent_cred, parent_dumpability, parent_aspace, parent_access_state) =
            old_proc_data.fork_image_credential_snapshot(calling_thread);
        // A child created with CLONE_NNP starts with `no_new_privs` set, before
        // anything can publish its credential image.
        let child_cred = if flags.contains(CloneFlags::NEWUSER) {
            // Match Linux current_chrooted(): creating a user namespace from
            // a restricted filesystem root must not create authority which
            // can be used to escape that root in later namespace slices.
            {
                let _topology = crate::mounts::namespace_operation();
                let snapshot = calling_thread.namespace_credential_fs_snapshot();
                if !crate::mounts::root_matches_visible_namespace(
                    snapshot.fs_snapshot.root_dir(), snapshot.mount_topology.as_ref(),
                )? {
                    return Err(AxError::OperationNotPermitted);
                }
            }
            let ids = parent_cred.ids();
            let user_ns = parent_cred.user_ns().try_fork(
                ids.euid,
                ids.egid,
                parent_cred.has_effective_capability_in_own_user_ns(CAP_SETFCAP),
            )?;
            Cred::try_prepare_clone_child(&parent_cred, Some(user_ns), flags.contains(CloneFlags::NNP))?
        } else if flags.contains(CloneFlags::THREAD) {
            parent_cred.clone()
        } else {
            Cred::try_prepare_clone_child(&parent_cred, None, flags.contains(CloneFlags::NNP))?
        };
        let namespace_owner = clone_namespace_owner(flags, &parent_cred, &child_cred)?;
        if old_proc_data.exec_in_progress() {
            return Err(AxError::Interrupted);
        }
        let child_io_context = clone_io_context(flags, calling_thread)?;
        let child_ioport = calling_thread.ioport_snapshot();
        // Protection-key allocation is mm state.  Threads share it through
        // `ProcessData`; an ordinary fork gets an exact bitmap copy while
        // retaining the copied PTE key fields in its cloned address space.
        let child_pkeys =
            (!flags.contains(CloneFlags::THREAD)).then(|| old_proc_data.pkey_snapshot());

        // Long fork/exit workloads can leave already-reaped tasks queued on
        // this CPU. Nudge its pinned recycler before allocating another child
        // so fork bursts provide an explicit progress edge for retained
        // task-stack and address-space pressure. This is request-only: it is
        // neither a local drain nor a destructor-completion barrier.
        reclaim_exited_tasks();
        check_rlimit_nproc(calling_thread)?;

        let parent_sched = task_scheduling_snapshot(&curr).map_err(|_| AxError::NoSuchProcess)?;
        let mut child_sched_state = parent_sched.state;
        let mut child_uclamp = parent_sched.uclamp;
        let parent_reset_on_fork = parent_sched.reset_on_spawn;
        // sched_fork applies RESET_ON_FORK before either a process or a
        // thread child becomes runnable. The child never inherits the flag.
        let child_reset_on_fork = false;
        if parent_reset_on_fork {
            match child_sched_state.class {
                SchedClass::Fifo | SchedClass::RoundRobin | SchedClass::Deadline => {
                    child_sched_state.class = SchedClass::Normal;
                    child_sched_state.nice = 0;
                    child_sched_state.rt_priority = 0;
                }
                SchedClass::Normal | SchedClass::Batch | SchedClass::Idle => {
                    if child_sched_state.nice < 0 {
                        child_sched_state.nice = 0;
                    }
                    child_sched_state.rt_priority = 0;
                }
            }
        }
        if parent_reset_on_fork {
            child_uclamp = axtask::UclampRequest::unrestricted();
        }
        let (mut child_util_min, mut child_util_max) = {
            let policy = match child_sched_state.class {
                SchedClass::Fifo => linux_sched::SCHED_FIFO,
                SchedClass::RoundRobin => linux_sched::SCHED_RR,
                SchedClass::Normal
                | SchedClass::Batch
                | SchedClass::Idle
                | SchedClass::Deadline => linux_sched::SCHED_NORMAL,
            };
            let defaults = linux_sched::UclampRequest::class_default(policy);
            let minimum = if child_uclamp.minimum_user_defined {
                child_uclamp.minimum as u32
            } else {
                defaults.min
            };
            let maximum = if child_uclamp.maximum_user_defined {
                child_uclamp.maximum as u32
            } else {
                defaults.max
            };
            (minimum.min(maximum), maximum)
        };

        // The child inherits `comm` byte for byte (`copy_process()` copies
        // the parent's `task_struct::comm`), so a name that is not valid
        // UTF-8 must survive the clone unchanged.
        let task_name = alloc::string::String::from_utf8_lossy(curr.comm().as_bytes()).into_owned();
        let mut new_task = try_new_user_task(task_name, new_uctx)?;
        new_task.set_comm(curr.comm());
        // PKRU is a per-thread architectural register.  It is inherited by
        // both CLONE_THREAD and fork children, independently of the mm-wide
        // allocation bitmap captured below.
        new_task.inherit_current_xsave();

        let tid = linux_pid_from_task_id(new_task.id().as_u64())?;
        let child_credential = CredentialSlot::try_new(child_cred.clone())?;

        let fork_parent_data = if flags.contains(CloneFlags::THREAD) {
            None
        } else if flags.contains(CloneFlags::PARENT) {
            let parent = old_proc_data.proc.parent().ok_or(AxError::InvalidInput)?;
            Some(get_process_data(parent.pid())?)
        } else {
            Some(old_proc_data.clone())
        };
        let child_ids = child_cred.ids();
        let pending_key_fork = keyring::prepare_fork(
            KeyTaskOwner::new(calling_thread.kernel_tid(), old_proc_data.proc.pid()),
            KeyTaskOwner::new(
                tid,
                if flags.contains(CloneFlags::THREAD) {
                    old_proc_data.proc.pid()
                } else {
                    tid
                },
            ),
            flags.contains(CloneFlags::THREAD),
            child_ids.ruid,
            child_ids.rgid,
        )?;
        // CLONE_THREAD has no new process parent, but its reserved core
        // membership must still exclude the current process's final exit until
        // exact-parent, core, and TASK_TABLE publication complete. This keeps
        // the common path out of the core's defensive Busy result for an
        // unpublished membership.
        let fork_lifecycle = if flags.contains(CloneFlags::THREAD) {
            Some(old_proc_data.lock_process_lifecycle())
        } else {
            fork_parent_data
                .as_ref()
                .map(|parent| parent.lock_process_lifecycle())
        };

        // CLONE_NEWNS prepares its private topology and its matching root/cwd
        // snapshot before taking fs_context_publication().  `pivot_root()`
        // owns the inverse global transition in the order
        // namespace_operation -> fs_context_publication, so nesting these in
        // the clone path would deadlock.  The topology guard serializes the
        // source generation; after it is released, the prepared objects stay
        // private until the later fs/task publication gate.
        let (mut prepared_clone_mount_ns, prepared_clone_mount_fs_context) =
            if flags.contains(CloneFlags::NEWNS) {
                let topology_snapshot = crate::mounts::namespace_operation();
                // `kernel_clone()` turned CLONE_EMPTY_MNTNS into CLONE_NEWNS
                // before this point (`kernel/fork.c`:2703-2711); the bit itself
                // decides whether the clone keeps the parent's mount tree or
                // only a clone of the namespace root (`fs/namespace.c`:
                // 4258-4271).
                let empty = flags.contains(CloneFlags::EMPTY_MNTNS);
                let mount_ns = calling_thread
                    .mount_ns()
                    .try_fork(namespace_owner.clone(), empty)?;
                let prepared = mount_ns.root_location().and_then(|root| {
                    if empty {
                        // An empty namespace holds only that clone, so the
                        // caller's root and pwd paths cannot be looked up in
                        // it; `copy_mnt_ns()` re-points both at the cloned
                        // root mount instead (`fs/namespace.c`:4279-4291),
                        // which is the same re-pointing setns performs.
                        calling_thread.prepare_fs_context_for_mount_namespace(root)
                    } else {
                        calling_thread.prepare_fs_context_for_cloned_mount_namespace(root)
                    }
                });
                // Never drop a newly cloned topology or fs_struct under the
                // non-reentrant topology guard.  This also ends the source
                // snapshot before later clone allocations can fail.
                drop(topology_snapshot);
                match prepared {
                    Ok(fs_context) => (Some(mount_ns), Some(fs_context)),
                    Err(error) => return Err(error),
                }
            } else {
                (None, None)
            };

        // Hold this through task publication: pivot_root snapshots task
        // fs_structs under the same gate, so a private child cannot publish
        // an old-root clone after that snapshot.
        let _fs_context_publication = fs_context_publication();
        let child_fs_context = if let Some(fs_context) = prepared_clone_mount_fs_context {
            fs_context
        } else if flags.contains(CloneFlags::FS) {
            calling_thread.fs_context_for_child()
        } else {
            let cloned = calling_thread.fs_context().lock().clone();
            FsContextSlot::new(
                Arc::try_new(axsync::Mutex::new(cloned)).map_err(|_| AxError::NoMemory)?,
            )
        };
        let child_fd_table = if flags.contains(CloneFlags::FILES) {
            calling_thread.fd_table_for_child()
        } else {
            crate::task::FdTableSlot::new(
                Arc::try_new(current_fd_table().fork_copy()?).map_err(|_| AxError::NoMemory)?,
            )
        };
        // A non-CLONE_VM fork registers its pending address space from inside
        // the MM clone.  Exclude global uprobe publication from before that
        // clone through child MmProbeState publication, so a registrar cannot
        // install into the child and then have its metadata overwritten.
        let _uprobe_fork_topology =
            (!flags.contains(CloneFlags::VM)).then(crate::uprobe::registration_topology_gate);
        let (new_proc_data, thread_publication, pid_reservation) = if flags
            .contains(CloneFlags::THREAD)
        {
            set_task_user_address_space(
                new_task.ctx_mut(),
                parent_aspace.lock().address_space_token(),
            );
            let proc_data = old_proc_data.clone();
            // Threads have distinct Linux TIDs even though they share the
            // process PID. Reserve their namespace identity before core/task
            // admission so `gettid` never observes a global task ID.
            let tid_reservation = proc_data.pid_ns().reserve_process_with_ids(
                tid,
                &set_tid[..set_tid_size],
                &parent_cred,
            )?;
            let thread_admission = proc_data.prepare_thread(tid)?;
            (
                proc_data,
                CloneThreadPublication::Live(thread_admission),
                Some(tid_reservation),
            )
        } else {
            let parent = fork_parent_data.as_ref().ok_or(AxError::BadState)?;
            let prepared_zombie_snapshot = ProcessData::try_prepare_zombie_snapshot()?;
            let aspace = if flags.contains(CloneFlags::VM) {
                parent_aspace
            } else {
                let aspace = loop {
                    let cloned = {
                        let mut parent_guard = parent_aspace.lock();
                        // Fork copies file alias metadata/PTEs into a new mm.
                        // An eviction fence is transient: drop the parent mm
                        // lock, wait for its cache completion, then rebuild
                        // the complete child image plan.
                        if let Some(retry) = parent_guard
                            .file_eviction_retry_for_range(parent_guard.base(), parent_guard.size())
                        {
                            drop(parent_guard);
                            retry.wait()?;
                            continue;
                        }
                        #[cfg(target_arch = "x86_64")]
                        {
                            parent_guard.try_clone_with_shared_shadow_stack(None)
                        }
                        #[cfg(not(target_arch = "x86_64"))]
                        {
                            parent_guard.try_clone()
                        }
                    };
                    match cloned {
                        Err(AxError::WouldBlock) => core::hint::spin_loop(),
                        result => break result?,
                    }
                };
                copy_from_kernel(&mut aspace.lock())?;
                aspace
            };
            let access_state =
                clone_process_access_state(flags, parent_dumpability, parent_access_state)?;
            set_task_user_address_space(new_task.ctx_mut(), aspace.lock().address_space_token());

            let signal_actions = if flags.contains(CloneFlags::SIGHAND) {
                old_proc_data.signal.shared_actions().clone()
            } else if flags.contains(CloneFlags::CLEAR_SIGHAND) {
                SharedSignalActions::try_new(SignalActions::default())
                    .map_err(|_| AxError::NoMemory)?
            } else {
                old_proc_data
                    .signal
                    .shared_actions()
                    .try_snapshot()
                    .map_err(|_| AxError::NoMemory)?
            };

            let net_ns = if flags.contains(CloneFlags::NEWNET) {
                NetworkNamespace::try_new_network_namespace(namespace_owner.clone())?
            } else {
                calling_thread.net_ns()
            };
            let cgroup_ns = if flags.contains(CloneFlags::NEWCGROUP) {
                // Linux roots a new cgroup namespace at the caller's live
                // cgroup membership.  The parent namespace's old root is
                // intentionally irrelevant after a membership migration.
                let roots = cgroup::cgroup_namespace_roots_for_pid(old_proc_data.proc.pid())?;
                crate::task::CgroupNamespace::try_fork(
                    &calling_thread.cgroup_ns(),
                    namespace_owner.clone(),
                    roots,
                )?
            } else {
                calling_thread.cgroup_ns()
            };
            let mount_ns = if flags.contains(CloneFlags::NEWNS) {
                prepared_clone_mount_ns.take().ok_or(AxError::BadState)?
            } else {
                calling_thread.mount_ns()
            };
            let ipc_ns = if flags.contains(CloneFlags::NEWIPC) {
                crate::syscall::ipc::IpcNamespace::try_new(namespace_owner.clone())?
            } else {
                calling_thread.ipc_ns()
            };
            let (pid_ns, child_reaper_scope) = if flags.contains(CloneFlags::NEWPID) {
                // A CLONE_NEWPID child is installed as the new namespace's
                // PID 1 before its remaining ancestor bindings are reserved.
                if set_tid_size != 0 && set_tid[0] != 1 {
                    return Err(AxError::InvalidInput);
                }
                let reaper_scope = process_domain()?
                    .try_new_reaper_scope()
                    .map_err(map_process_error)?;
                (
                    calling_thread
                        .pid_ns_for_children()
                        .try_fork_with_reaper_scope(
                            tid,
                            namespace_owner.clone(),
                            reaper_scope.clone(),
                        )?,
                    Some(reaper_scope),
                )
            } else {
                (calling_thread.pid_ns_for_children(), None)
            };
            // unshare(CLONE_NEWPID) installs an empty namespace only for
            // children. Its first clone is its PID 1 and must initialize the
            // already reserved reaper scope just like CLONE_NEWPID itself.
            // Linux installs `p->real_parent = current` for an ordinary fork
            // and `p->real_parent = current->real_parent` for
            // CLONE_PARENT/CLONE_THREAD (`kernel/fork.c:2441`, `:2504`, also
            // `:2507` for the leader-only `children` link). Retaining that same
            // exact task identity on the published process keeps
            // `wait4(2)`'s `__WNOTHREAD` ownership answer available after this
            // process's runtime data is retired, the way `p->real_parent`
            // survives on the `task_struct` until `release_task()`.
            let real_parent =
                real_parent_node_for_choice(&clone_task_parent_choice(flags, calling_thread));
            let pid_namespace_init = flags.contains(CloneFlags::NEWPID) || pid_ns.has_no_init();
            if pid_namespace_init && set_tid_size != 0 && set_tid[0] != 1 {
                return Err(AxError::InvalidInput);
            }
            // Reserve this process's locally rendered PID before core process
            // publication. The reservation rolls back on every remaining
            // fallible construction path and is committed with the initial
            // thread/process identity below.
            let pid_reservation =
                pid_ns.reserve_process_with_ids(tid, &set_tid[..set_tid_size], &parent_cred)?;
            let domain = process_domain()?;
            let process_admission = if pid_namespace_init {
                let reaper_scope = child_reaper_scope
                    .or_else(|| pid_ns.reaper_scope())
                    .ok_or(AxError::BadState)?;
                ProcessInitialAdmission::ScopeInit(
                    domain
                        .prepare_fork_as_reaper_scope_init_with_identity(
                            &parent.proc,
                            &reaper_scope,
                            tid,
                            child_exit_signal.map(|signo| signo as u8),
                            ProcessIdentity::try_new(pid_ns.clone(), real_parent.clone())?,
                        )
                        .map_err(map_process_error)?
                        .prepare_initial_thread(tid)
                        .map_err(map_process_error)?,
                )
            } else {
                let reaper_scope = pid_ns.reaper_scope().ok_or(AxError::BadState)?;
                ProcessInitialAdmission::Ordinary(
                    domain
                        .prepare_fork_in_reaper_scope_with_identity(
                            &parent.proc,
                            &reaper_scope,
                            tid,
                            child_exit_signal.map(|signo| signo as u8),
                            ProcessIdentity::try_new(pid_ns.clone(), real_parent.clone())?,
                        )
                        .map_err(map_process_error)?
                        .prepare_initial_thread(tid)
                        .map_err(map_process_error)?,
                )
            };
            let proc = process_admission.process().clone();
            let uts_ns = if flags.contains(CloneFlags::NEWUTS) {
                calling_thread.uts_ns().try_fork(namespace_owner.clone())?
            } else {
                calling_thread.uts_ns()
            };
            // Unlike unshare(CLONE_NEWTIME), which changes only the
            // caller's deferred `time_for_children` attachment, clone creates
            // a namespace for the child itself.  NamespaceProxy::try_new
            // deliberately initializes both halves from this one value, so
            // the child's first descendants inherit the same time domain.
            let time_ns = if flags.contains(CloneFlags::NEWTIME) {
                calling_thread
                    .time_ns_for_children()
                    .try_fork(namespace_owner.clone())?
            } else {
                calling_thread.time_ns_for_children()
            };
            let namespaces = NamespaceProxy::try_new(
                child_cred.user_ns().clone(),
                pid_ns,
                mount_ns,
                ipc_ns,
                net_ns,
                cgroup_ns,
                uts_ns,
                time_ns,
            )?;

            let (child_exe_path, child_cmdline) = (
                old_proc_data.try_exe_path()?,
                old_proc_data.cmdline.read().clone(),
            );

            // Construct the resources that replace scope-local defaults before
            // taking the child scope lock. The lock section below performs
            // only pointer swaps; displaced defaults are dropped afterwards.
            let scope = try_new_process_scope()?;
            let exit_fd_table = Arc::try_new(FdTable::new()?).map_err(|_| AxError::NoMemory)?;

            let proc_data = ProcessData::try_new(
                old_proc_data.world,
                proc,
                prepared_zombie_snapshot,
                child_credential.clone(),
                child_exe_path,
                old_proc_data.executable_location().ok_or(AxError::BadState)?,
                old_proc_data.retain_executable()?,
                child_cmdline,
                aspace,
                access_state,
                scope,
                exit_fd_table,
                signal_actions,
                child_exit_signal,
                namespaces,
            )?;
            proc_data.install_pkey_snapshot(
                child_pkeys.expect("new process must carry a pkey bitmap snapshot"),
            );
            let inherited_rlimits = old_proc_data.rlim.read().clone();
            let inherited_cpu_limit_active = inherited_rlimits[linux_raw_sys::general::RLIMIT_CPU]
                .current
                != linux_raw_sys::general::RLIM_INFINITY as i64 as u64;
            *proc_data.rlim.write() = inherited_rlimits;
            proc_data.process_rlimit_cpu_active.store(
                inherited_cpu_limit_active,
                core::sync::atomic::Ordering::Release,
            );
            proc_data.replace_mm_layout(old_proc_data.mm_layout());
            proc_data.try_inherit_mempolicy_from(old_proc_data)?;
            proc_data.inherit_timerslack_from(old_proc_data);
            if flags.contains(CloneFlags::AUTOREAP) {
                // `copy_process()` turns the child's own `signal_struct` into
                // an auto-reaping one; the parent's disposition is irrelevant,
                // which is why this cannot be expressed as a wait() policy.
                proc_data.set_autoreap();
            }
            let thread_admission = proc_data.prepare_initial_thread_admission(process_admission)?;
            (
                proc_data,
                CloneThreadPublication::Initial(thread_admission),
                Some(pid_reservation),
            )
        };
        let (thr, signal_registration) = Thread::try_new_with_io_context(
            tid,
            new_proc_data.clone(),
            child_credential,
            inherited_seccomp,
            child_io_context,
            calling_thread.io_flusher(),
            child_fs_context,
            child_fd_table,
            calling_thread.personality(),
            calling_thread.landlock_domain(),
            SchedulerSeed {
                state: child_sched_state,
                reset_on_fork: child_reset_on_fork,
                uclamp: child_uclamp,
                utilization_bounds: UtilizationBounds::new(child_util_min, child_util_max)
                    .expect("parent scheduler bounds are valid"),
                // The child owns a fresh scheduler commit stream. Its first
                // prepared scheduler state is version zero.
                version: 0,
            },
        )?;
        // PR_MCE_KILL is a task attribute and forks from the calling thread,
        // including CLONE_THREAD children which may have diverged already.
        thr.set_mce_kill_policy(calling_thread.mce_kill_policy());
        // A CLONE_THREAD child inherits the exact calling task attachment;
        // ProcessData only carries the initial/group-leader construction
        // snapshot and may differ after a sibling has entered another ns.
        if flags.contains(CloneFlags::THREAD) {
            thr.inherit_namespace_proxy_from(calling_thread);
        }
        let child_sem_undo = if !flags.contains(CloneFlags::NEWIPC) {
            Some(if flags.contains(CloneFlags::SYSVSEM) {
                calling_thread
                    .sem_undo()
                    .expect("forking task owns its SEM_UNDO list")
            } else {
                // fork/clone starts with no SEM_UNDO adjustments.  Only
                // CLONE_SYSVSEM shares an existing adjustment list; unshare
                // applies the caller's list and detaches from it, so the
                // unsharing caller also starts empty (`exit_sem()`).
                SemUndoState::try_new(calling_thread.ipc_ns())?
            })
        } else {
            None
        };
        // Apply this while the child endpoint is still unpublished, so failed
        // clone admissions cannot expose partially initialized signal state.
        thr.apply_fork_signal_execution_state(signal_execution_state, signal_altstack);
        // perf inheritance is a child-private scheduler construction step;
        // it must complete before publication so a failed allocation cannot
        // expose a partially inherited PMU context.
        calling_thread.inherit_perf_groups_to(
            &thr,
            tid as u64,
            flags.contains(CloneFlags::THREAD),
        )?;
        calling_thread.perf_emit_fork(new_proc_data.proc.pid() as u32, tid as u32);
        crate::uprobe::on_fork(calling_thread.kernel_tid() as u64, tid as u64);
        crate::uprobe::on_fork_mm_gated(
            &old_proc_data.aspace(),
            &new_proc_data.aspace(),
            tid as u64,
        );
        #[cfg(target_arch = "x86_64")]
        if clone_inherits_cet_handler_state(flags) {
            thr.copy_signal_handler_restart_state_from(calling_thread);
        }
        // Linux inherits ioperm/iopl state for every fork/clone child. The
        // state stays private after this point: the bitmap Arc is copied on
        // either task's first ioperm mutation.
        thr.install_ioport_snapshot(child_ioport);
        thr.inherit_oom_score_adj(calling_thread);
        if thread_publication.is_initial() {
            new_proc_data.bind_initial_group_leader_signal(
                tid,
                thr.signal.clone(),
                thr.landlock_domain(),
            )?;
        }
        if flags.contains(CloneFlags::CHILD_SETTID) {
            thr.set_child_tid_address(child_tid);
        }
        if flags.contains(CloneFlags::CHILD_CLEARTID) {
            thr.set_clear_child_tid(child_tid);
        }
        let mut pending_pidfd = if flags.contains(CloneFlags::PIDFD) {
            let reservation = reserve_fd(true)?;
            let pidfd_obj = if flags.contains(CloneFlags::THREAD) {
                PidFd::new_thread_unbound(&thr)
            } else {
                PidFd::new_process(&new_proc_data)
            };
            let pidfd_obj = Arc::try_new(pidfd_obj).map_err(|_| AxError::NoMemory)?;
            let pidfd_file: Arc<dyn crate::file::FileLike> = pidfd_obj.clone();
            let description = FileDescription::new_with_flags(pidfd_file, clone_pidfd_status(flags))?;
            Some((reservation.prepare_publication(description)?, pidfd_obj))
        } else {
            None
        };
        let cgroup_admission = if !flags.contains(CloneFlags::THREAD) {
            Some(if let Some(fd) = cgroup_fd {
                cgroup::prepare_fork_charge_into(
                    old_proc_data.proc.pid(),
                    fd,
                    tid,
                    &new_proc_data.proc,
                )?
            } else {
                cgroup::prepare_fork_charge(old_proc_data.proc.pid(), tid, &new_proc_data.proc)?
            })
        } else {
            None
        };

        // The child is still private, but a non-thread clone now has its
        // exact inherited/CLONE_INTO_CGROUP target reserved.  Recompute from
        // the current system and that target before reserving a runnable task;
        // the public PID map deliberately cannot answer this for an invisible
        // fork admission. CLONE_THREAD shares the already-published process
        // membership and uses its normal lookup.
        let child_constraints = cgroup_admission
            .as_ref()
            .map(cgroup::uclamp_constraints_for_fork_admission)
            .unwrap_or_else(|| cgroup::uclamp_constraints_for_pid(new_proc_data.proc.pid()));
        let child_bounds = child_constraints.effective(child_uclamp, child_sched_state.class);
        child_util_min = child_bounds.minimum;
        child_util_max = child_bounds.maximum;
        if !flags.contains(CloneFlags::THREAD) {
            // ProcessData seeded its durable leader view during Thread
            // allocation, before the hidden cgroup admission existed. Update
            // that still-private seed together with the runqueue seed.
            new_proc_data.seed_scheduler_state(
                child_sched_state,
                child_reset_on_fork,
                child_uclamp,
                child_bounds,
                0,
            );
        }
        #[cfg(feature = "hwp-uclamp")]
        // `Thread` was allocated from the inherited seed above, before the
        // admission existed.  Replace that private cache now; the task is not
        // runnable and the prepared scheduler state below receives the same
        // bounds, so no observer can see a mixed first commit.
        thr.publish_scheduler_clamp(child_util_min, child_util_max, 0);

        // A distinct mm receives distinct SysV attachment ownership. CLONE_VM
        // (including vfork) shares the parent's VMA leases and must not rebind
        // them to a second process. Conversely CLONE_NEWIPC still inherits
        // mappings backed by every older IPC namespace the parent touched, so
        // current `ipc_ns()` alone is not an authoritative attachment set.
        let shm_namespaces = if flags.contains(CloneFlags::VM) {
            Vec::new()
        } else {
            old_proc_data.touched_ipc_namespaces_snapshot()?
        };
        // Snapshot the exact child MM image before taking any IPC
        // transaction. Deferred teardown can leave visible IPC records after
        // the VMA disappeared, and the parent may change after cloning.
        let live_shm_finalizers = if flags.contains(CloneFlags::VM) {
            Vec::new()
        } else {
            new_proc_data
                .aspace()
                .lock()
                .mapping_finalizer_identities()?
        };
        let mut shm_admissions = Vec::new();
        shm_admissions
            .try_reserve_exact(shm_namespaces.len())
            .map_err(|_| AxError::NoMemory)?;
        for namespace in &shm_namespaces {
            new_proc_data.register_touched_ipc_namespace(namespace.clone())?;
            let admission = crate::syscall::ipc::prepare_proc_shm_in_namespace(
                namespace,
                old_proc_data.proc.pid(),
                new_proc_data.proc.pid(),
                &live_shm_finalizers,
            )?;
            for rebind in admission.finalizer_rebinds() {
                if rebind.parent.finalizer_identity == 0 {
                    return Err(AxError::BadState);
                }
                let finalizer = crate::syscall::ipc::try_new_sysv_attachment_finalizer(
                    namespace.clone(),
                    new_proc_data.proc.pid(),
                    rebind.child,
                )?;
                let finalizer_identity = finalizer.identity();
                crate::syscall::ipc::bind_shm_attachment_finalizer_identity_in_namespace(
                    namespace,
                    new_proc_data.proc.pid(),
                    rebind.child,
                    finalizer_identity,
                )?;
                match new_proc_data
                    .aspace()
                    .lock()
                    .rebind_mapping_finalizer(rebind.parent.finalizer_identity, finalizer)
                {
                    Ok(_) => {}
                    // The child-mm snapshot admitted this identity, so a
                    // missing rebind means the clone image changed under us.
                    // Fail the transaction; dropping its admission removes
                    // the hidden child record rather than publishing an
                    // attachment with no VMA owner.
                    Err(AxError::NotFound) => return Err(AxError::BadState),
                    Err(error) => return Err(error),
                }
            }
            shm_admissions.push(admission);
        }

        #[cfg(target_arch = "x86_64")]
        let mut pending_cet_stack = if crate::task::current_user_live_cet_state().u_cet & 1 != 0 {
            let parent_cet = crate::task::current_user_live_cet_state();
            let parent_owner = old_proc_data
                .aspace()
                .lock()
                .cet_default_shadow_stack(calling_thread.kernel_tid());
            let child_mm = new_proc_data.aspace();
            let cet = match cet_shadow_stack_clone_mode(flags) {
                CetShadowStackCloneMode::BorrowVfork => {
                    // This must precede the !CLONE_VM fork-COW case: a vfork
                    // child borrows the parent's live stack/SSP and its alias
                    // must never unmap the parent's VMA on exit or exec.
                    if let Some(owner) = parent_owner {
                        if !owner.extents.is_empty()
                            && owner.extents.iter().all(|extent| {
                                extent
                                    .start
                                    .as_usize()
                                    .checked_add(extent.size)
                                    .is_some_and(|end| end > extent.start.as_usize())
                            })
                        {
                            child_mm
                                .lock()
                                .register_borrowed_cet_default_shadow_stack_extents(
                                    tid,
                                    owner.extents.clone(),
                                )?;
                        }
                    }
                    child_cet_state_after_clone(parent_cet, None)
                }
                CetShadowStackCloneMode::ForkCow => {
                    // fork COW-copies the parent's VMA and inherits its live SSP.
                    if let Some(owner) = parent_owner {
                        if !owner.extents.is_empty()
                            && owner.extents.iter().all(|extent| {
                                extent
                                    .start
                                    .as_usize()
                                    .checked_add(extent.size)
                                    .is_some_and(|end| end > extent.start.as_usize())
                            })
                        {
                            child_mm.lock().register_cet_default_shadow_stack_extents(
                                tid,
                                owner.extents.clone(),
                            )?;
                        }
                    }
                    child_cet_state_after_clone(parent_cet, None)
                }
                CetShadowStackCloneMode::NewSharedMmThread => {
                    // Linux gives every non-vfork CLONE_VM child a distinct
                    // automatic shadow stack.  Preserve clone3's explicit
                    // stack_size instead of accidentally using the ordinary
                    // stack top.  The legacy clone ABI alone selects
                    // min(RLIMIT_STACK, 4GiB) when it has no size field.
                    let size = cet_shared_mm_shadow_stack_size(
                        api,
                        stack_size,
                        old_proc_data.rlim.read()[linux_raw_sys::general::RLIMIT_STACK].current,
                    )?;
                    let fresh = map_cet_default_shadow_stack(
                        old_proc_data,
                        &mut child_mm.lock(),
                        tid,
                        size,
                    )?;
                    child_cet_state_after_clone(parent_cet, Some(fresh.pl3_ssp))
                }
            };
            // The child has not been published: do not write the live MSRs.
            new_task.ctx_mut().set_saved_user_cet_state(cet);
            new_task.publish_user_cet_status(cet);
            Some(PendingCetDefaultShadowStack {
                aspace: child_mm,
                tid,
                lease: CetStackLease::default(),
            })
        } else {
            None
        };

        // The task extension must exist before any process identity becomes
        // visible. Every admission token below rolls itself back on failure.
        *new_task.task_ext_mut() = Some(AxTaskExt::from_impl(thr));

        // Fallibly allocate/configure the scheduler object and reserve every
        // task/process/group/session lookup bucket before copying the pidfd
        // number or publishing it into a possibly shared files_struct.
        let task = prepare_task_with_sched_from(new_task, child_sched_state, &curr)?;
        set_prepared_task_reset_on_spawn(&task, child_reset_on_fork);
        // The prepared task stays private until every admission succeeds, so
        // seed the scheduler and Thread cache from the same parent snapshot.
        set_prepared_task_utilization_bounds(
            &task,
            UtilizationBounds::new(child_util_min, child_util_max)
                .expect("parent scheduler bounds are valid"),
        );
        set_prepared_task_uclamp_request(&task, child_uclamp);
        if flags.contains(CloneFlags::THREAD)
            && let Some((_, pidfd)) = pending_pidfd.as_ref()
        {
            pidfd.bind_thread_task(&task)?;
        }
        let task_publication =
            reserve_prepared_task(task.clone()).map_err(|error| error.into_ax_error())?;
        let task_table_admission = prepare_task_table_admission(&task)?;
        // Reserve the reverse link while every clone rollback token is still
        // live.  Later publication is allocation-free, and failure to reserve
        // a trace relation aborts the otherwise-private clone rather than
        // exposing a child whose parent claims CLONE_PTRACE but cannot be
        // detached by its tracer.
        let clone_ptrace_tracer_task = if parent_ptrace.is_some() {
            parent_ptrace
                .as_ref()
                .and_then(|(relationship, ..)| {
                    get_task(relationship.session().tracer_kernel_tid).ok()
                })
                .filter(|task| {
                    let tracer = task.as_thread();
                    parent_ptrace.as_ref().is_some_and(|(relationship, ..)| {
                        tracer.proc_data.proc.pid() == relationship.session().tracer
                            && tracer.kernel_tid() == relationship.session().tracer_kernel_tid
                    })
                })
        } else {
            None
        };
        let clone_ptrace_tracer_data = clone_ptrace_tracer_task
            .as_ref()
            .map(|task| task.as_thread().proc_data.clone());
        let inherit_ptrace = parent_ptrace.as_ref().is_some_and(|(_, options, _)| {
            flags.contains(CloneFlags::PTRACE) || clone_ptrace_event(flags, exit_signal, *options).is_some()
        });
        let mut clone_ptrace_reverse_link =
            if inherit_ptrace && let Some(tracer) = clone_ptrace_tracer_data.as_deref() {
                Some(
                    tracer.try_prepare_ptrace_reverse_link(
                        tid,
                        parent_ptrace
                            .as_ref()
                            .expect("inherited relationship")
                            .0
                            .session()
                            .tracer_kernel_tid,
                    )?,
                )
            } else {
                None
            };
        let credential_publication = match credential_publication_kind {
            None => None,
            Some(CloneCredentialPublicationKind::Fork) => Some(
                PendingCredentialPublication::try_fork(&parent_cred, &child_cred, task.clone())?,
            ),
            Some(CloneCredentialPublicationKind::UserNamespace) => {
                Some(PendingCredentialPublication::try_user_namespace(
                    &parent_cred,
                    &child_cred,
                    task.clone(),
                )?)
            }
        };

        if let Some((publication, _)) = pending_pidfd.as_ref() {
            let fd = publication.fd();
            caller_memory
                .write_value(pidfd as *mut i32, fd)
                .map_err(map_usercopy_error)?;
        }

        if flags.contains(CloneFlags::VFORK) {
            new_proc_data.begin_vfork(calling_tid);
        }

        // Only after the last fallible clone admission can the child own its
        // SEM_UNDO attachment and registered CET state. The calling task
        // still owns the shared list, if any.
        let retired_child_sem_undo =
            child_sem_undo.map(|state| task.as_thread().replace_sem_undo_deferred(state));
        #[cfg(target_arch = "x86_64")]
        if let Some(stack) = pending_cet_stack.as_mut() {
            stack.commit();
        }

        if let Some(publication) = credential_publication.as_ref() {
            publication.activate();
        }

        // Exact real-parent publication linearizes against parent-task exit.
        // The node, hard-limit charge, and intrusive links were all reserved
        // while the child was private, so this step is allocation-free and
        // infallible even for a root/no-parent inheritance relation. This is
        // deliberately after the last fallible admission and before the first
        // global identity publication.
        let child_rseq = rseq_fork.commit();
        task.as_thread().install_rseq_state(child_rseq);
        let mut task_parent_publication = lock_task_parent_publication();
        task.as_thread().publish_task_parent(
            &mut task_parent_publication,
            clone_task_parent_choice(flags, calling_thread),
        );

        // From this point onward every operation is an allocation-free,
        // infallible publication step. Publish the exact signal endpoint and
        // core process/thread identity with TASK_TABLE before any fd or
        // secondary global index.
        signal_registration
            .commit()
            .expect("private child signal registration was cancelled before publication");
        let thread_completion = task_table_admission.commit_with_publication(|| {
            task.as_thread().publish_namespace_activity();
            let completion = thread_publication.commit();
            pending_key_fork.commit();
            completion
        });
        // The child fs_struct is now visible through TASK_TABLE, so a pivot
        // can include it. Do not hold the publication gate across later user
        // copies, scheduler handoff, or vfork waiting.
        drop(_fs_context_publication);
        if let Some(owner) = retired_child_sem_undo {
            owner.retire(new_proc_data.proc.pid());
        }
        if let Some(pid_reservation) = pid_reservation {
            pid_reservation.commit();
        }
        drop(task_parent_publication);

        // TASK_TABLE is the primary runtime lookup. Cgroup and SysV SHM hidden
        // entries become visible only after it, so their readers can never
        // observe an unpublished child PID. PIDFD follows the same ordering:
        // once visible through a shared files_struct, signal/core/task lookup is
        // already complete. The prepared task remains off-runqueue throughout.
        if let Some(admission) = cgroup_admission {
            admission.commit();
        }
        for admission in shm_admissions {
            admission.commit();
        }
        if let Some((publication, pidfd)) = pending_pidfd.take() {
            if flags.contains(CloneFlags::PIDFD_AUTOKILL) {
                pidfd.arm_autokill();
            }
            publication.commit();
        }

        // Exact handoff with group_exit: if its first scan ran before this TID
        // entered TASK_TABLE, the permanent gate is sampled after TASK_TABLE
        // publication and SIGKILL is queued directly to this prepared Thread
        // before the task can enter the runqueue. If group_exit linearizes after
        // this sample, its scan can already resolve this exact task-table entry.
        if thread_completion.must_terminate_for_group_exit() {
            send_signal_thread_inner(
                &task,
                task.as_thread(),
                SignalInfo::new_kernel(Signo::SIGKILL),
            );
        }

        // Read only after the reservation has committed with process/thread
        // publication. This is the caller namespace's view, including the
        // outer binding of a CLONE_NEWPID init child.
        let caller_visible_tid = old_proc_data.pid_ns().visible_pid(tid);

        // Linux performs PARENT_SETTID only after child construction succeeds,
        // and a copy fault does not cancel an otherwise successful clone. The
        // CHILD_SETTID address was attached to the private Thread above; the
        // child consumes it before first entering user mode, after publication.
        if flags.contains(CloneFlags::PARENT_SETTID) {
            let _ = caller_memory
                .write_value(parent_tid as *mut Pid, caller_visible_tid)
                .map_err(map_usercopy_error);
        }
        release_clone_lifecycle_then(fork_lifecycle, || {
            if let Some(publication) = credential_publication {
                publication.notify();
            }
        });
        // Shared-mm thread clones used this same lifecycle gate above.
        // Release construction ownership before taking the sorted tracee/
        // tracer publication gates; the child is still off the runqueue and
        // PendingThreadPublication keeps exec exclusion until finish below.
        // CLONE_PTRACE is a real inherited relationship, not merely a fork
        // event.  Publish it only after the new process has an exact core and
        // task identity, but before it can reach the runqueue.  A tracer that
        // exited or detached in this window simply loses the inheritance, as
        // Linux does; the child itself remains a successful clone.
        if let (
            Some((relationship, inherited_options, inherited_seized)),
            Some(tracer_task),
            Some(tracer_data),
            Some(reverse_link),
        ) = (
            parent_ptrace.as_ref(),
            clone_ptrace_tracer_task.as_ref(),
            clone_ptrace_tracer_data.as_ref(),
            clone_ptrace_reverse_link.take(),
        ) && calling_thread.ptrace_session_if_traced_by(
            relationship.session().tracer,
            relationship.session().tracer_kernel_tid,
        ) == Some(relationship.session())
        {
            let tracer = tracer_task.as_thread();
            let tracer_credential = tracer.lock_credential_snapshot();
            if let Ok(authorized) = new_proc_data.thread_image_access_snapshot(task.as_thread())
                && let Ok(publication) = task
                    .as_thread()
                    .lock_ptrace_traceme_publication(tracer_data)
            {
                let inherited_session = task.as_thread().publish_ptrace_relationship(
                    &publication,
                    task.as_thread(),
                    tracer,
                    &tracer_credential,
                    PtraceRelationshipOrigin::Inherited,
                    relationship.ptracer_cred(),
                    *inherited_seized,
                    *inherited_options,
                    &authorized,
                    reverse_link,
                );
                if let Ok(session) = inherited_session {
                    let stopped = if *inherited_seized {
                        task.as_thread().ptrace_event_stop(session, 128, 0)
                    } else {
                        task.as_thread().ptrace_stop_provenance.store(
                            crate::task::ptrace_runtime::INHERITED_SIGNAL_STOP,
                            core::sync::atomic::Ordering::Release,
                        );
                        task.as_thread().ptrace_stop(session, Signo::SIGSTOP as u8)
                    };
                    if stopped {
                        notify_ptrace_attach_stop(task.as_thread());
                    }
                }
            }
        }

        // A ptrace fork event belongs to the traced parent, whereas the above
        // relationship belongs to the child.  Do this after PID namespace
        // publication so GETEVENTMSG observes the PID rendered in the
        // tracer's namespace. CLONE_UNTRACED suppressed the snapshot itself.
        let parent_event_stopped = if let Some((relationship, options, _)) = parent_ptrace.as_ref()
            && let Some(event) = clone_ptrace_event(flags, exit_signal, *options)
            && calling_thread.ptrace_session_if_traced_by(
                relationship.session().tracer,
                relationship.session().tracer_kernel_tid,
            ) == Some(relationship.session())
            && calling_thread.ptrace_event_stop(
                relationship.session(),
                event,
                clone_ptrace_tracer_task
                    .as_ref()
                    .map(|tracer| tracer.as_thread().pid_ns().visible_pid(tid) as usize)
                    .unwrap_or(0),
            ) {
            notify_ptrace_attach_stop(calling_thread);
            true
        } else {
            false
        };

        let published_task = publish_prepared_task(task_publication);
        debug_assert!(Arc::ptr_eq(&published_task, &task));
        drop(published_task);
        // Diagnostic: pair this child's birth with the parent that will wait
        // for it, so a `wait4` that later reports ECHILD can be checked against
        // the child that was actually published.
        crate::task::exit_status_trace_clone(
            old_proc_data.proc.pid(),
            caller_visible_tid,
            child_exit_signal.map_or(0, |signo| signo as u32),
        );
        thread_completion.finish();
        if parent_event_stopped {
            // Child publication is complete before parking. In particular a
            // vfork parent must publish its GPR image before waiting for the
            // child to exec/exit; it cannot park inside the vfork poll first.
            uctx.rax = -LinuxError::ENOSYS.code() as i64 as u64;
            crate::task::wait_if_stopped(calling_thread, uctx);
        }
        // Thread/vfork-style clones often rely on immediate child progress for
        // futex or parent/child tid handshakes. Plain fork children are seeded
        // behind the parent in EEVDF, so the parent can finish post-fork setup
        // before a newly-created child runs unbounded user code.
        if should_yield_after_clone(flags) {
            yield_now();
        }

        if flags.contains(CloneFlags::VFORK) {
            Self::wait_for_vfork(&new_proc_data)?;
        }

        Ok(caller_visible_tid as _)
    }
}

pub fn sys_clone(
    caller_memory: UserMemoryCapability,
    uctx: &mut UserContext,
    flags: u32,
    stack: usize,
    parent_tid: usize,
    child_tid: usize,
    tls: usize,
) -> AxResult<isize> {
    let plan = LinuxClonePlan::from_clone(
        flags as u64,
        stack as u64,
        tls as u64,
        parent_tid as u64,
        child_tid as u64,
    )
    .map_err(map_clone_abi_error)?;
    let clone_flags = CloneFlags::from_bits(plan.flags).ok_or(AxError::InvalidInput)?;

    let args = CloneArgs {
        flags: clone_flags,
        exit_signal: plan.exit_signal as u64,
        stack: plan.stack_top as usize,
        stack_size: 0,
        tls: plan.tls as usize,
        parent_tid: plan.parent_tid as usize,
        child_tid: plan.child_tid as usize,
        // In sys_clone, parent_tid is reused for pidfd when CLONE_PIDFD is set
        pidfd: if clone_flags.contains(CloneFlags::PIDFD) {
            parent_tid
        } else {
            0
        },
        cgroup_fd: None,
        set_tid: [0; tk_linux_process::SetTidPlan::MAX_ENTRIES],
        set_tid_size: 0,
    };

    args.do_clone(uctx, CloneApi::Clone, &caller_memory)
}

fn map_clone_abi_error(error: ProcessAbiError) -> AxError {
    match error {
        ProcessAbiError::InvalidFlags | ProcessAbiError::InvalidExitSignal => AxError::InvalidInput,
        _ => AxError::InvalidInput,
    }
}

#[cfg(target_arch = "x86_64")]
pub fn sys_fork(caller_memory: UserMemoryCapability, uctx: &mut UserContext) -> AxResult<isize> {
    sys_clone(caller_memory, uctx, SIGCHLD, 0, 0, 0, 0)
}

/// Implements the x86_64 `vfork(2)` ABI through the common clone publication
/// path. Linux's vfork flags share only the address space while the child is
/// alive, and the parent remains blocked until the child's exec or final exit
/// releases the `CLONE_VFORK` publication gate.
#[cfg(target_arch = "x86_64")]
pub fn sys_vfork(caller_memory: UserMemoryCapability, uctx: &mut UserContext) -> AxResult<isize> {
    sys_clone(
        caller_memory,
        uctx,
        CLONE_VM | CLONE_VFORK | SIGCHLD,
        0,
        0,
        0,
        0,
    )
}

#[cfg(test)]
mod tests {
    use alloc::sync::Arc;
    use core::{
        cell::Cell,
        sync::atomic::{AtomicU16, Ordering},
    };

    use axerrno::AxError;
    use linux_raw_sys::general::{CLONE_DETACHED, CLONE_PIDFD, O_RDWR, O_EXCL, O_TRUNC};

    #[cfg(target_arch = "x86_64")]
    use super::{
        CetShadowStackCloneMode, CetStackLease, cet_shadow_stack_clone_mode,
        cet_shared_mm_shadow_stack_size, child_cet_state_after_clone,
        clone_inherits_cet_handler_state,
    };
    use super::{
        CloneApi, CloneArgs, CloneCallerState, CloneCredentialPublicationKind, CloneFlags,
        IOPRIO_CLASS_SHIFT, clone_credential_publication_kind, clone_io_context_snapshot, clone_pidfd_status,
        clone_namespace_owner, clone_process_access_state, clone_signal_altstack, inherited_ioprio,
        release_clone_lifecycle_then, should_yield_after_clone,
    };
    use crate::task::{Cred, Dumpability, Kgid, Kuid, ProcessAccessState, UserNamespace};

    struct DropProbe<'a> {
        state: &'a Cell<u8>,
        bit: u8,
    }

    impl Drop for DropProbe<'_> {
        fn drop(&mut self) {
            self.state.set(self.state.get() | self.bit);
        }
    }

    #[test]
    fn ptrace_clone_event_uses_exit_signal_and_does_not_fall_back_from_vfork() {
        use tk_linux_signal::Signo;

        use super::{
            PTRACE_O_TRACECLONE, PTRACE_O_TRACEFORK, PTRACE_O_TRACEVFORK, clone_ptrace_event,
        };
        let all = PTRACE_O_TRACEFORK | PTRACE_O_TRACEVFORK | PTRACE_O_TRACECLONE;
        assert_eq!(clone_ptrace_event(CloneFlags::empty(), Some(Signo::SIGCHLD), all), Some(1));
        assert_eq!(clone_ptrace_event(CloneFlags::empty(), None, all), Some(3));
        assert_eq!(clone_ptrace_event(CloneFlags::empty(), Some(Signo::SIGUSR1), all), Some(3));
        assert_eq!(clone_ptrace_event(CloneFlags::VFORK, Some(Signo::SIGCHLD), all), Some(2));
        assert_eq!(clone_ptrace_event(CloneFlags::VFORK, Some(Signo::SIGCHLD), PTRACE_O_TRACEFORK), None);
        assert_eq!(clone_ptrace_event(CloneFlags::UNTRACED, Some(Signo::SIGCHLD), all), None);
    }

    #[test]
    fn credential_publication_kind_excludes_shared_thread_clones() {
        assert_eq!(
            clone_credential_publication_kind(CloneFlags::empty()),
            Some(CloneCredentialPublicationKind::Fork)
        );
        assert_eq!(
            clone_credential_publication_kind(CloneFlags::NEWUSER),
            Some(CloneCredentialPublicationKind::UserNamespace)
        );
        assert_eq!(clone_credential_publication_kind(CloneFlags::THREAD), None);
    }

    #[test]
    fn credential_notification_runs_after_lifecycle_release() {
        let state = Cell::new(0_u8);
        release_clone_lifecycle_then(
            DropProbe {
                state: &state,
                bit: 1,
            },
            || {
                assert_eq!(state.get(), 1);
                state.set(1 << 1);
            },
        );
        // The caller performs runqueue publication only after this boundary.
        assert_eq!(state.get(), 1 << 1);
    }

    #[test]
    fn vfork_wait_owns_the_parent_child_handoff() {
        assert!(!should_yield_after_clone(CloneFlags::VFORK));
        assert!(!should_yield_after_clone(
            CloneFlags::VFORK | CloneFlags::VM
        ));
        assert!(should_yield_after_clone(CloneFlags::VM));
    }

    #[test]
    fn clone_signal_altstack_follows_fork_vm_and_vfork_rules() {
        use crate::task::ForkSignalAltStack::{Clear, Inherit};

        // This includes a fork executed by an SA_ONSTACK handler: the visible
        // stack is inherited and the saved ucontext restores AUTODISARM state.
        assert_eq!(clone_signal_altstack(CloneFlags::empty()), Inherit);
        assert_eq!(clone_signal_altstack(CloneFlags::VFORK), Inherit);
        assert_eq!(clone_signal_altstack(CloneFlags::VM), Clear);
        assert_eq!(
            clone_signal_altstack(CloneFlags::VM | CloneFlags::VFORK),
            Inherit
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn vfork_prioritizes_borrowed_cet_stack_and_handler_state() {
        use CetShadowStackCloneMode::{BorrowVfork, ForkCow, NewSharedMmThread};

        assert_eq!(cet_shadow_stack_clone_mode(CloneFlags::empty()), ForkCow);
        assert_eq!(
            cet_shadow_stack_clone_mode(CloneFlags::VM),
            NewSharedMmThread
        );
        assert_eq!(
            cet_shadow_stack_clone_mode(CloneFlags::VM | CloneFlags::VFORK),
            BorrowVfork
        );
        assert!(clone_inherits_cet_handler_state(CloneFlags::empty()));
        assert!(!clone_inherits_cet_handler_state(CloneFlags::VM));
        assert!(clone_inherits_cet_handler_state(
            CloneFlags::VM | CloneFlags::VFORK
        ));
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn cet_clone3_shared_mm_requires_and_uses_explicit_stack_size() {
        let page = 4096;
        // clone3(CLONE_VM) cannot silently substitute RLIMIT_STACK when its
        // ABI argument is empty.
        assert_eq!(
            cet_shared_mm_shadow_stack_size(CloneApi::Clone3, 0, 8 * page as u64),
            Err(AxError::InvalidInput)
        );
        // Its size is independently page-aligned and is not capped by the
        // process default limit.
        assert_eq!(
            cet_shared_mm_shadow_stack_size(CloneApi::Clone3, page + 1, 1),
            Ok(page * 2)
        );
        // Legacy clone has no stack_size field and continues to use the
        // documented RLIMIT_STACK default.
        assert_eq!(
            cet_shared_mm_shadow_stack_size(CloneApi::Clone, 0, page as u64 + 1),
            Ok(page * 2)
        );
        assert_eq!(
            cet_shared_mm_shadow_stack_size(CloneApi::Clone3, usize::MAX, 1),
            Err(AxError::NoMemory)
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn cet_unpublished_stack_allocation_failure_still_requires_exactly_one_cleanup() {
        let mut lease = CetStackLease::default();
        // Any later clone admission failure drops the pending object while
        // this bit is false, so it retires the newly allocated owner/VMA.
        assert!(lease.needs_cleanup());
        lease.commit();
        assert!(!lease.needs_cleanup());
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn fork_keeps_explicit_cet_pivot_after_default_owner_peer_unmap() {
        let parent = axhal::asm::UserCetState {
            u_cet: 1,
            // Model an SSP in an explicit map_shadow_stack VMA.  There is no
            // default-owner record left after a CLONE_VM peer's munmap.
            pl3_ssp: 0x7fff_0000_1000,
            locked: 1,
        };
        let child = child_cet_state_after_clone(parent, None);
        assert_eq!(child, parent);
    }

    #[test]
    fn process_access_clone_vm_shares_and_fork_copies_image_owner() {
        let owner = UserNamespace::try_new_root().unwrap();
        let parent = ProcessAccessState::try_new(Dumpability::UserDumpable, owner.clone()).unwrap();
        let shared = clone_process_access_state(
            CloneFlags::VM | CloneFlags::NEWUSER,
            parent.dumpability(),
            parent.clone(),
        )
        .unwrap();
        let forked =
            clone_process_access_state(CloneFlags::empty(), parent.dumpability(), parent.clone())
                .unwrap();

        assert!(Arc::ptr_eq(&parent, &shared));
        assert!(!Arc::ptr_eq(&parent, &forked));
        assert!(Arc::ptr_eq(parent.owner_user_ns(), &owner));
        assert!(Arc::ptr_eq(shared.owner_user_ns(), &owner));
        assert!(Arc::ptr_eq(forked.owner_user_ns(), &owner));

        parent.set_dumpability_for_test(Dumpability::NotDumpable);
        assert_eq!(shared.dumpability(), Dumpability::NotDumpable);
        assert_eq!(forked.dumpability(), Dumpability::UserDumpable);
    }

    #[test]
    fn clone_validate_allows_detached_without_pidfd() {
        let args = CloneArgs {
            flags: CloneFlags::from_bits_retain(CLONE_DETACHED as u64),
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Ok(())
        );
    }

    #[test]
    fn clone_validate_rejects_detached_with_pidfd() {
        let args = CloneArgs {
            flags: CloneFlags::from_bits_retain((CLONE_DETACHED | CLONE_PIDFD) as u64),
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn clone_pidfd_status_retains_linux_access_thread_and_autokill_bits() {
        assert_eq!(clone_pidfd_status(CloneFlags::PIDFD), O_RDWR);
        assert_eq!(clone_pidfd_status(CloneFlags::PIDFD | CloneFlags::THREAD), O_RDWR | O_EXCL);
        assert_eq!(clone_pidfd_status(CloneFlags::PIDFD | CloneFlags::PIDFD_AUTOKILL), O_RDWR | O_TRUNC);
    }

    #[test]
    fn clone_autokill_admits_only_pidfd_autoreap_and_authorized_lifetime() {
        let base = CloneFlags::PIDFD | CloneFlags::AUTOREAP | CloneFlags::PIDFD_AUTOKILL;
        for nnp in [false, true] {
            for admin in [false, true] {
                let args = CloneArgs {
                    flags: base | if nnp { CloneFlags::NNP } else { CloneFlags::empty() },
                    ..Default::default()
                };
                assert_eq!(
                    args.validate_for(CloneApi::Clone3, CloneCallerState { cap_sys_admin: admin, ..Default::default() }),
                    if nnp || admin { Ok(()) } else { Err(AxError::OperationNotPermitted) },
                );
            }
        }
        for missing in [CloneFlags::PIDFD, CloneFlags::AUTOREAP] {
            let args = CloneArgs { flags: (base | CloneFlags::NNP) & !missing, ..Default::default() };
            assert_eq!(args.validate_for(CloneApi::Clone3, CloneCallerState::default()), Err(AxError::InvalidInput));
        }
    }

    #[test]
    fn clone_validate_rejects_vfork_without_shared_mm() {
        let args = CloneArgs {
            flags: CloneFlags::VFORK,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn clone_validate_allows_thread_with_private_fs_context() {
        let args = CloneArgs {
            flags: CloneFlags::THREAD | CloneFlags::VM | CloneFlags::SIGHAND,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Ok(())
        );
    }

    #[test]
    fn clone_validate_accepts_representable_thread_resources() {
        let args = CloneArgs {
            flags: CloneFlags::THREAD
                | CloneFlags::VM
                | CloneFlags::SIGHAND
                | CloneFlags::FILES
                | CloneFlags::FS
                | CloneFlags::SYSVSEM,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Ok(())
        );
    }

    #[test]
    fn clone_validate_accepts_clone_io() {
        let args = CloneArgs {
            flags: CloneFlags::IO,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Ok(())
        );
    }

    #[test]
    fn ordinary_fork_inherits_only_explicit_ioprio_classes() {
        assert_eq!(inherited_ioprio(0), None);
        assert_eq!(
            inherited_ioprio((2 << IOPRIO_CLASS_SHIFT | 3) as u16),
            Some(2 << 13 | 3)
        );
        assert_eq!(inherited_ioprio((4 << IOPRIO_CLASS_SHIFT) as u16), None);
        assert!(
            clone_io_context_snapshot(CloneFlags::empty(), Some(Arc::new(AtomicU16::new(0x100))))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn clone_io_does_not_materialize_an_empty_parent_context() {
        assert!(
            clone_io_context_snapshot(CloneFlags::IO, None)
                .unwrap()
                .is_none()
        );
        assert!(
            clone_io_context_snapshot(CloneFlags::empty(), None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn clone_io_shares_existing_context_but_fork_copies_it() {
        let parent = Arc::new(AtomicU16::new((2 << IOPRIO_CLASS_SHIFT) | 4));
        let shared = clone_io_context_snapshot(CloneFlags::IO, Some(parent.clone()))
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&parent, &shared));

        let copied = clone_io_context_snapshot(CloneFlags::empty(), Some(parent.clone()))
            .unwrap()
            .unwrap();
        assert!(!Arc::ptr_eq(&parent, &copied));
        assert_eq!(
            copied.load(Ordering::Acquire),
            parent.load(Ordering::Acquire)
        );
    }

    #[test]
    fn clone_validate_allows_process_sysvsem_with_shared_undo_state() {
        let args = CloneArgs {
            flags: CloneFlags::SYSVSEM,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Ok(())
        );
    }

    #[test]
    fn clone_validate_rejects_shared_and_clear_sighand_together() {
        let args = CloneArgs {
            flags: CloneFlags::VM | CloneFlags::SIGHAND | CloneFlags::CLEAR_SIGHAND,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone3, CloneCallerState::default()),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn clone_validate_rejects_newuser_inside_thread_group() {
        let args = CloneArgs {
            flags: CloneFlags::NEWUSER
                | CloneFlags::THREAD
                | CloneFlags::VM
                | CloneFlags::SIGHAND
                | CloneFlags::FILES
                | CloneFlags::FS,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn clone_validate_rejects_newuser_with_shared_fs() {
        let args = CloneArgs {
            flags: CloneFlags::NEWUSER | CloneFlags::FS,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn clone_validate_rejects_newuser_with_clone_parent() {
        let args = CloneArgs {
            flags: CloneFlags::NEWUSER | CloneFlags::PARENT,
            ..Default::default()
        };
        assert_eq!(
            args.validate_for(CloneApi::Clone, CloneCallerState::default()),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn namespace_owner_clone_rejects_thread_with_process_namespace_flags() {
        let thread_flags = CloneFlags::THREAD
            | CloneFlags::VM
            | CloneFlags::SIGHAND
            | CloneFlags::FILES
            | CloneFlags::FS;
        for namespace_flag in [
            CloneFlags::NEWCGROUP,
            CloneFlags::NEWUTS,
            CloneFlags::NEWPID,
            CloneFlags::NEWNET,
        ] {
            let args = CloneArgs {
                flags: thread_flags | namespace_flag,
                ..Default::default()
            };
            assert_eq!(
                args.validate_for(CloneApi::Clone, CloneCallerState::default()),
                Err(AxError::InvalidInput)
            );
        }
    }

    #[test]
    fn namespace_owner_clone_uses_post_newuser_credential_snapshot() {
        let root = UserNamespace::try_new_root().unwrap();
        let parent_cred = Cred::try_root(root.clone()).unwrap();
        let child = root
            .try_fork(Kuid::INITIAL_ROOT, Kgid::INITIAL_ROOT, false)
            .unwrap();
        let child_cred = Cred::try_with_user_namespace(&parent_cred, child.clone()).unwrap();
        let flags = CloneFlags::NEWUSER
            | CloneFlags::NEWCGROUP
            | CloneFlags::NEWUTS
            | CloneFlags::NEWPID
            | CloneFlags::NEWNET;

        let owner = clone_namespace_owner(flags, &parent_cred, &child_cred).unwrap();
        assert!(Arc::ptr_eq(&owner, &child));
        assert!(!Arc::ptr_eq(&owner, &root));

        let inherited_owner =
            clone_namespace_owner(CloneFlags::NEWUTS, &parent_cred, &child_cred).unwrap();
        assert!(Arc::ptr_eq(&inherited_owner, &child));
    }
}
