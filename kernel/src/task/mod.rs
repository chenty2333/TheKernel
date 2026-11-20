//! User task management.

mod access;
mod accounting;
pub(crate) mod coredump;
pub(crate) mod cpu_stats;
mod creds;
mod exec_cred;
mod futex;
pub(crate) mod hardware_debug;
mod jobctl;
mod loadavg;
pub(crate) use loadavg::proc_runnable_tasks;
mod ops;
mod process;
pub(crate) mod ptrace_runtime;
pub(crate) mod registers;
mod resources;
mod restart;
mod rseq;
#[cfg(feature = "rseq-slice-extension")]
pub(crate) use rseq::rseq_slice_enabled;
mod scheduler_observer;
pub(crate) mod scheduling;
mod seccomp;
pub(crate) mod security;
mod signal;
mod stat;
mod thread;
mod thread_cred;
mod timer;
mod user;
mod usermode_helper;
pub(crate) mod uts;
mod world;

// Re-exports from split sub-modules — keep the old `crate::task::*` paths unchanged.
#[cfg(test)]
pub(crate) use creds::CapabilityState;
pub(crate) use tk_linux_cred::{
    CredError, FileCapabilities, ID_MAP_MAX_EXTENTS, IdMap, IdMapInputExtent, Kgid, Kuid,
    SECURITY_CAPABILITY_XATTR_NAME, SignalDeliveryScope, SignalNumber, SignalSecurityOperation,
    SignalSecuritySource, UserGid, UserUid, XATTR_NAME_MAX, validate_id_map_input,
};
pub(crate) use world::WorldId;

pub(crate) use self::{
    access::{
        PtraceAccessMode, check_current_pinned_process_identity_signal_access,
        check_current_pinned_process_signal_access, check_current_pinned_thread_signal_access,
        check_current_process_prlimit_access, check_current_process_ptrace_access,
        check_current_ptrace_image_snapshot, check_current_thread_ptrace_image_access,
        check_current_zombie_signal_access, check_thread_ptrace_image_access_with_actor,
        may_begin_gid_map_write, may_begin_uid_map_write, may_update_setgroups_policy,
        may_write_gid_map, may_write_uid_map, ns_capable, ns_capable_for_setid,
    },
    creds::{Cred, CredentialSlot, Credentials, DacCredentialView},
    exec_cred::{
        CommittingExecCredential, ExecAuxIdentity, ExecCommitRuntime, ExecCredentialInput,
        ExecCredentialSecurityContext, ExecExecutableRole, ExecFileIdentity, ExecFileOwner,
        ExecFileSecurityObject, ExecImageIdentity, ExecImageReadability, ExecMountPrivilege,
        ExecTraceState, map_exec_dumpability, parse_file_capabilities,
    },
    jobctl::{
        ContinueResult, PtraceRelationshipOrigin, PtraceRelationshipSnapshot, PtraceSession,
        StopFilter, StopReport,
    },
    loadavg::{load_average_sample_now, load_average_sysinfo, proc_loadavg},
    process::{
        CgroupNamespace, CommittedProcessExit, Dumpability, ExecImageCommit,
        InitialProcessThreadAdmission, MempolicySnapshot, MountNamespace, NamespaceEnumeration,
        NamespaceObject, NamespaceProxy, NamespaceState,
        NetworkNamespace, PendingThreadPublication, PidNamespace, Process, ProcessAccessState,
        ProcessGroup, ProcessIdentity, ProcessImageAccessSnapshot, ProcessInitialAdmission,
        ProcessMmLayout, ProcessReparentBatch, ProcessThreadAdmission, PtraceReverseLink,
        PtraceTaskExit, PtraceTaskExitReport, SemUndoState, Session, ThreadExitTransition,
        TimeNamespace, UTS_FIELD_LEN, UserNamespace, UserNamespaceId, UtsNamespace,
        ZombieSchedulerSnapshot, ZombieSnapshot, claim_ptrace_exit, init_process_domain,
        is_exact_child_of_thread, lookup_active_user_namespace, prepare_session_sid_binding,
        process_domain, process_error, publish_namespace,
        process_identity_pid_ns, ptrace_exit_report_matches, reap_process,
        release_dead_session_sid_binding, retained_ptrace_exit_session,
        retained_ptrace_exit_session_for_kernel_tid, set_zombie_ioprio,
        set_zombie_nice, zombie_ioprio, zombie_pid_ns, zombie_rlimit, zombie_scheduler_state,
    },
    restart::*,
    rseq::{AT_RSEQ_ALIGN, AT_RSEQ_FEATURE_SIZE},
    seccomp::{
        SeccompPublicationError, SeccompTsyncFailure, SeccompTsyncTarget,
        init_seccomp_filter_budget, seccomp_filter_budget,
    },
    security::{LandlockDomain, PendingCredentialPublication, SignalTargetKind},
    thread::{
        ForkSignalAltStack, NamespaceCredentialFsSnapshot, ProcStateHint,
        parent::{
            TaskParentChoice, TaskParentCredentialPin, TaskParentNode, TaskParentPublicationGuard,
            lock_task_parent_publication, real_parent_node_for_choice,
        },
    },
};

/// Maps policy-neutral credential errors at the kernel adapter boundary.
pub(crate) fn cred_error(error: CredError) -> axerrno::AxError {
    match error {
        CredError::InvalidInput => axerrno::AxError::InvalidInput,
        CredError::NotPermitted => axerrno::AxError::OperationNotPermitted,
        CredError::NoMemory => axerrno::AxError::NoMemory,
        CredError::Capacity => axerrno::LinuxError::ENOSPC.into(),
        _ => axerrno::AxError::OperationNotPermitted,
    }
}
pub use self::{
    accounting::*,
    futex::*,
    ops::*,
    process::{Mempolicy, ProcessData},
    resources::*,
    signal::*,
    stat::*,
    thread::{AsThread, FdTableSlot, FsContextSlot, Thread},
    timer::*,
    user::*,
};
pub(crate) use self::{thread::SchedulerSeed, usermode_helper::*};

/// Linearizes creation/replacement of a task's `fs_struct` with namespace-root
/// replacement. The required lock order is this gate, then an individual
/// `FsContext` mutex; pivot_root takes the gate before snapshotting tasks.
/// Clone also nests task-parent publication inside this gate. Exit must release
/// task-parent publication before acquiring this gate to retire its fs slot.
pub(crate) static FS_CONTEXT_PUBLICATION: axsync::Mutex<()> = axsync::Mutex::new(());

#[inline]
pub(crate) fn fs_context_publication() -> axsync::MutexGuard<'static, ()> {
    FS_CONTEXT_PUBLICATION.lock()
}

/// Snapshot the calling task's Linux `fs_struct`.
#[inline]
pub(crate) fn current_fs_context() -> alloc::sync::Arc<axsync::Mutex<axfs::FsContext>> {
    axtask::current().as_thread().fs_context()
}
