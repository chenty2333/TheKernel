//! Bounded Linux file-descriptor, open-file-description, and readiness state.
//!
//! The crate owns no current task and performs no syscall usercopy. A kernel
//! supplies stable object handles and resource operations. `ManagedFdTable`
//! owns synchronized table lifecycles; the lower-level `FdTable` and readiness
//! cores also support callers that supply their own external synchronization.

#![no_std]
#![cfg_attr(feature = "alloc", feature(allocator_api))]
#![warn(missing_docs)]

#[cfg(feature = "alloc")]
extern crate alloc;
#[cfg(test)]
extern crate std;

mod deferred_close;
mod eventfd;
mod io_access;
mod ofd;
mod pidfd;
mod setfl;
mod table;
mod types;

#[cfg(feature = "alloc")]
mod epoll;
#[cfg(feature = "alloc")]
mod graph;
#[cfg(feature = "alloc")]
mod lifetime;
#[cfg(feature = "alloc")]
mod scm_rights;
#[cfg(feature = "alloc")]
mod subscription;

pub use deferred_close::DeferredCloseAccount;
pub use eventfd::{
    EVENTFD_COUNTER_MAX, EventFdError, EventFdPlan, EventFdSnapshot, LeaseError, LeaseId,
    LeasePlan, LeaseSnapshot, LeaseType,
};
pub use io_access::{FileIoAdmissionError, FileIoCapabilities};
pub use ofd::{ExternalOffset, OfdOffsetError, OpenFileDescriptionState};
pub use pidfd::{
    PIDFD_SELF_THREAD, PIDFD_SELF_THREAD_GROUP, PIDFD_SEND_SIGNAL_FLAGS, PIDFD_SIGNAL_PROCESS_GROUP,
    PIDFD_SIGNAL_THREAD, PIDFD_SIGNAL_THREAD_GROUP, PidfdSignalError, PidfdSignalPlan,
    PidfdTaskTarget, SignalScope, SignalTarget, pidfd_signal_plan, pidfd_task_target,
};
pub use setfl::{
    O_APPEND, O_DIRECT, O_NDELAY, O_NOATIME, O_NONBLOCK, SETFL_MASK, SetFlError, SetFlPlan,
    plan_setfl,
};
pub use table::{
    DescriptorEntry, DescriptorToken, FdTable, FdTableError, PublishError, ReservationToken,
};
pub use types::{
    DescriptorFlags, EpollGraphId, EpollId, FdNumber, FdTableId, InterestMask, InterestMode, OfdId,
    ReadyMask,
};

#[cfg(feature = "alloc")]
pub use epoll::{
    DeliveryCommitError, DeliveryOutcome, DeliveryPreparation, DeliveryToken, EPOLL_CTL_ADD,
    EPOLL_CTL_DEL, EPOLL_CTL_MOD, EPOLLEXCLUSIVE, EPOLLEXCLUSIVE_OK_BITS, EPOLLIN, EPOLLONESHOT,
    EPOLLOUT, EPOLLWAKEUP, EpollControl, EpollCore, EpollError, EpollInterest, EpollKey,
    EpollPublishError, EpollToken, ExclusiveAdmission, NotifyOutcome, ReadyEvent, RescanProgress,
    RescanToken, exclusive_admission, strip_epollwakeup,
};
#[cfg(feature = "alloc")]
pub use graph::{EpollGraph, EpollGraphLimits, GraphEdgeToken, GraphError, GraphNodeToken};
#[cfg(feature = "alloc")]
pub use lifetime::{
    DescriptorCustody, DescriptorLifetime, DescriptorOwner, DescriptorPublication, PublicationError,
};
#[cfg(feature = "alloc")]
pub use scm_rights::{
    ScmCustody, ScmEndpointRegistration, ScmRights, ScmRightsError, ScmRightsGraph,
};
#[cfg(feature = "alloc")]
pub use subscription::{
    AggregateError, ArmError, CancelState, CommitSubscriptionError, PrepareSubscriptionError,
    PreparedSubscription, RetainedRegistration, Subscription, WatchAccount, WatchChargeError,
};
#[cfg(feature = "alloc")]
pub use table::{
    CancelPreparedError, CloseBatch, CommittedCloseOnExec, PreparePublicationError,
    PreparedCloseOnExec, PreparedPublication,
};

#[cfg(feature = "alloc")]
mod managed;
#[cfg(feature = "alloc")]
pub use managed::{
    FdLifecycle, InstallTarget, ManagedCloseBatch, ManagedCloseOnExec, ManagedFdTable,
    ManagedPublication, ManagedReservation,
};
