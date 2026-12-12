//! Published Linux task scheduling state and RR interval reporting.

use axtask::{AxTaskRef, TaskSchedulingSnapshot};
pub(crate) use axtask::{
    rr_timeslice_ms as sched_rr_timeslice_ms, set_rr_timeslice_ms as set_sched_rr_timeslice_ms,
};

use super::AsThread;

/// Publishes the scheduler result into the durable Linux task/process views.
///
/// Scheduler callers and cgroup live-recompute use this same completion edge:
/// the runqueue transaction has already updated its aggregate, and this makes
/// the task cache and zombie-visible process snapshot agree with that commit.
pub(crate) fn publish_sched_commit(task: &AxTaskRef, commit: TaskSchedulingSnapshot) {
    #[cfg(feature = "hwp-uclamp")]
    if let Some(thread) = task.try_as_thread() {
        // Do this before the durable leader snapshot.  The Thread cache is
        // the CPU-local HWP consumer and rejects a delayed, older commit by
        // serial number, while ProcessData retains the existing zombie view.
        thread.publish_scheduler_clamp(
            commit.utilization_bounds.minimum,
            commit.utilization_bounds.maximum,
            commit.version,
        );
    }
    if let Some(thread) = task.try_as_thread()
        && let Some(token) = thread
            .proc_data
            .scheduler_publication_token(thread.kernel_tid())
    {
        let tid = thread.kernel_tid();
        let thread = task.as_thread();
        thread
            .proc_data
            .publish_scheduler_state(tid, token, task, commit);
    }
}
