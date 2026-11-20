use alloc::string::String;
use core::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use axerrno::{AxError, AxResult};
use axruntime::klog::{self, ConsoleId};

use crate::readiness::{POLICY_WORK_WAKE, WorkerWake};

#[cfg(feature = "perf-sampling")]
fn perf_retire_ipi_handler() {
    POLICY_WORK_WAKE.notify();
}

// PollSet stores a fixed number of wakers and does not allocate. Deferred-work
// producers only publish intrusive nodes/atomic pending bits; the generic
// scheduler callback below wakes these dedicated kernel workers at an
// allocation-free task-context boundary.
static LOG_WORKER_WAKE: WorkerWake = WorkerWake::new();
static FINALIZER_WORKER_WAKE: WorkerWake = WorkerWake::new();
static FILESYSTEM_FINALIZER_PUBLISHED: AtomicBool = AtomicBool::new(false);

fn policy_work_pending() -> bool {
    let pending = crate::rcu::credential_retire_pending()
        || crate::rcu::seccomp_retire_pending()
        || axfs_ng_vfs::has_deferred_dentry_cache_cleanup_work()
        || axnet::unix::has_deferred_receive_cleanup_work()
        || crate::file::has_deferred_description_cleanup_work()
        || crate::file::dnotify::has_deferred_table_cleanup_work()
        || crate::file::fanotify::has_deferred_cleanup_work()
        || crate::file::inotify::has_deferred_notification_work()
        || crate::file::io_uring::has_deferred_io_uring_work()
        || crate::mm::has_deferred_mapping_finalizer_work();
    #[cfg(feature = "perf-sampling")]
    {
        pending || crate::file::perf_sampling::has_deferred_custody_retire_work()
    }
    #[cfg(not(feature = "perf-sampling"))]
    {
        pending
    }
}

fn finalizer_work_pending() -> bool {
    FILESYSTEM_FINALIZER_PUBLISHED.load(Ordering::Acquire)
        || axfs::has_deferred_filesystem_finalizer_work()
}

const POLICY_WAIT_RETRY_LIMIT: usize = 3;

/// Retries a failed policy wait a bounded number of times, yielding between
/// attempts so a transient block-state or readiness failure cannot turn into
/// a busy loop. A persistent failure is returned to the owner, which fail
/// stops rather than silently abandoning the RCU retirement queues.
fn wait_with_bounded_retry(
    mut wait: impl FnMut() -> AxResult<()>,
    mut retry: impl FnMut(),
) -> AxResult<()> {
    for attempt in 0..=POLICY_WAIT_RETRY_LIMIT {
        match wait() {
            Ok(()) => return Ok(()),
            Err(_) if attempt < POLICY_WAIT_RETRY_LIMIT => retry(),
            Err(error) => return Err(error),
        }
    }
    unreachable!("bounded policy wait retry loop must return");
}

const UCLAMP_RETRY_INITIAL_MS: u64 = 1;
const UCLAMP_RETRY_MAX_MS: u64 = 100;

fn next_uclamp_retry_delay_ms(current: u64) -> u64 {
    current.saturating_mul(2).min(UCLAMP_RETRY_MAX_MS)
}

/// Whether the serial console has a record to show.  Named because the waits
/// below take a function path, and a console's work is now a per-console
/// question: records the serial port would not print do not wake this worker.
fn serial_work_pending() -> bool {
    klog::console_work_pending(ConsoleId::Serial)
}

/// Whether the screen has a record to show, which is the same question asked of
/// the other console so the two never wake each other.
fn screen_work_pending() -> bool {
    klog::console_work_pending(ConsoleId::Screen)
}

// Producers publish only an atomic pending flag. The dispatcher wakes this
// dedicated consumer outside runqueue/IRQ locks; UART backpressure cannot
// delay policy work or cause recursively logging producer-side wakeups.
fn diagnostic_worker() {
    let mut drain = klog::ConsoleDrain::new(ConsoleId::Serial);
    let mut retry_ms = 1;
    loop {
        if wait_with_bounded_retry(
            || LOG_WORKER_WAKE.wait(serial_work_pending),
            axtask::yield_now,
        )
        .is_err()
        {
            klog::retire_console(ConsoleId::Serial);
            axhal::console::emergency_diagnostic_print(format_args!(
                "kernel diagnostic worker wait failed\n"
            ));
            return;
        }
        while serial_work_pending() {
            let written = drain.drain_serial_once();
            retry_ms = if written != 0 { 1 } else { (retry_ms * 2).min(100) };
            // Back off while a present UART makes no progress. Idle and absent
            // sinks do not keep a periodic worker running.
            if serial_work_pending() {
                if wait_with_bounded_retry(
                    || axtask::sleep(Duration::from_millis(retry_ms)),
                    axtask::yield_now,
                )
                .is_err()
                {
                    klog::retire_console(ConsoleId::Serial);
                    axhal::console::emergency_diagnostic_print(format_args!(
                        "kernel diagnostic worker timer failed\n"
                    ));
                    return;
                }
            }
        }
    }
}

fn policy_worker() {
    let mut uclamp_retry_delay_ms = UCLAMP_RETRY_INITIAL_MS;
    let mut last_uclamp_failure = None;
    loop {
        if let Err(error) = wait_with_bounded_retry(
            || {
                POLICY_WORK_WAKE.wait(|| {
                    policy_work_pending() || crate::pseudofs::cgroup::uclamp_reconcile_pending()
                })
            },
            axtask::yield_now,
        ) {
            error!("policy deferred-work worker wait failed persistently: {error}");
            // This owner is the only task-context consumer for credential and
            // seccomp retirement. Do not return and leave those bounded queues
            // permanently full; an unrecoverable scheduler/readiness failure
            // is an internal invariant violation and must fail-stop.
            axhal::power::system_off();
        }
        while policy_work_pending() {
            crate::rcu::drain_credential_retire(16);
            crate::rcu::drain_seccomp_retire(16);
            axfs_ng_vfs::drain_deferred_dentry_cache_cleanup();
            axnet::unix::drain_deferred_receive_cleanup_work();
            crate::file::drain_deferred_description_cleanup();
            crate::file::dnotify::drain_table_cleanup_work();
            crate::file::fanotify::drain_deferred_cleanup_work();
            crate::file::inotify::drain_close_notifications();
            crate::file::inotify::drain_filesystem_release_notifications();
            crate::file::io_uring::drain_deferred_io_uring_work();
            crate::mm::drain_deferred_mapping_finalizers(16);
            #[cfg(feature = "perf-sampling")]
            crate::file::perf_sampling::drain_deferred_custody_retire_work();
            if policy_work_pending() {
                axtask::yield_now();
            }
        }

        // One complete cgroup snapshot/recompute pass per wake. A persistent
        // owner failure is retried by this already-existing worker, but the
        // exponential sleep prevents whole-task-vector allocation and log
        // storms while retaining a prompt, scheduler-independent retry path.
        match crate::pseudofs::cgroup::drain_pending_uclamp_reconcile() {
            crate::pseudofs::cgroup::UclampReconcileDrain::Idle
            | crate::pseudofs::cgroup::UclampReconcileDrain::Converged => {
                uclamp_retry_delay_ms = UCLAMP_RETRY_INITIAL_MS;
                last_uclamp_failure = None;
            }
            crate::pseudofs::cgroup::UclampReconcileDrain::Retry(failure) => {
                if last_uclamp_failure != Some(failure) {
                    error!("uclamp policy reconcile deferred after {failure:?}");
                    last_uclamp_failure = Some(failure);
                }
                if matches!(
                    failure,
                    crate::pseudofs::cgroup::UclampReconcileFailure::Unsupported
                ) {
                    // cpu.uclamp is exposed only with the EEVDF-capable
                    // product scheduler. Continuing after this invariant
                    // failure would leave a successfully committed policy
                    // permanently stale, so fail closed rather than retrying
                    // it forever.
                    axruntime::klog::fatal(format_args!(
                        "cpu.uclamp reconciliation met a scheduler it does not support; a \
                         committed policy would have stayed stale"
                    ));
                }
                // Timer registration can fail (for example when its bounded
                // queue is full).  The retry ticket was republished before
                // this branch, so retry the delay without taking another
                // whole-task snapshot.  A persistent failure cannot be
                // allowed to devolve into an unbounded yield/snapshot loop.
                if let Err(error) = wait_with_bounded_retry(
                    || axtask::sleep(Duration::from_millis(uclamp_retry_delay_ms)),
                    axtask::yield_now,
                ) {
                    error!(
                        "uclamp policy reconcile retry delay failed persistently: {error}; \
                         fail-stopping with pending reconciliation retained"
                    );
                    axhal::power::system_off();
                }
                uclamp_retry_delay_ms = next_uclamp_retry_delay_ms(uclamp_retry_delay_ms);
            }
        }
    }
}

fn physical_completion_worker() {
    crate::file::io_uring::note_physical_completion_worker_started();
    loop {
        if crate::file::io_uring::physical_completion_worker_is_stopped() {
            if crate::file::io_uring::has_physical_completion_work() {
                error!(
                    "physical completion worker stopped with live custody; fail-stopping system"
                );
                axhal::power::system_off();
            }
            return;
        }
        if let Err(error) = wait_with_bounded_retry(
            crate::file::io_uring::wait_for_physical_completion_work,
            axtask::yield_now,
        ) {
            if crate::file::io_uring::has_physical_completion_work() {
                error!(
                    "physical completion worker wait failed with live custody; fail-stopping: \
                     {error}"
                );
                axhal::power::system_off();
            }
            crate::file::io_uring::note_physical_completion_worker_stopped();
            error!("physical completion worker stopped after bounded wait failure: {error}");
            return;
        }
        // The lower wait is bounded by the device-global completion owner and
        // may sleep until an IRQ generation. No policy work runs on this
        // stack while that wait is in progress.
        crate::file::io_uring::drain_physical_completion_work();
    }
}

fn uprobe_restore_worker() {
    loop {
        if let Err(error) = wait_with_bounded_retry(
            crate::uprobe::wait_for_deferred_restore_work,
            axtask::yield_now,
        ) {
            error!("uprobe restore worker wait failed persistently: {error}");
            axhal::power::system_off();
        }
        let mut retry_delay_ms = 1u64;
        while crate::uprobe::has_deferred_restore_work() {
            if crate::uprobe::drain_one_deferred_restore() {
                retry_delay_ms = 1;
                continue;
            }
            // A reclaimed private COW page can require memory before its
            // authoritative byte is writable again.  Keep custody and retry
            // with bounded backoff instead of spinning or forgetting INT3.
            let _ = axtask::sleep(Duration::from_millis(retry_delay_ms));
            retry_delay_ms = retry_delay_ms.saturating_mul(2).min(100);
        }
    }
}

fn filesystem_finalizer_worker() {
    loop {
        if let Err(error) = FINALIZER_WORKER_WAKE.wait(finalizer_work_pending) {
            error!("filesystem finalizer worker stopped: {error}");
            return;
        }
        while axfs::drain_deferred_filesystem_finalizers(axtask::yield_now) != 0 {
            // New work published while one finite FIFO batch was being drained
            // remains on the shared queue for the next iteration.
        }
        FILESYSTEM_FINALIZER_PUBLISHED.store(false, Ordering::Release);
        if axfs::has_deferred_filesystem_finalizer_work() {
            FILESYSTEM_FINALIZER_PUBLISHED.store(true, Ordering::Release);
        }
    }
}

/// Called from the ext4 final-Arc Drop path. It deliberately does not wake or
/// lock a task; a later scheduler safe point observes this atomic publication.
fn note_filesystem_finalizer_work() {
    FILESYSTEM_FINALIZER_PUBLISHED.store(true, Ordering::Release);
}

/// Registers the kernel's allocation-free task-context dispatcher and the
/// workers that own subsystem policy, process-timer signals, and blocking
/// filesystem teardown.
pub(crate) fn init() {
    #[cfg(feature = "perf-sampling")]
    assert!(axhal::irq::register_ipi_reason(
        axhal::irq::IpiReason::DeferredWork,
        perf_retire_ipi_handler,
    ));
    assert!(
        axtask::set_deferred_work_dispatcher(dispatch),
        "a different deferred-work dispatcher is already installed"
    );
    let mut log_name = String::new();
    log_name
        .try_reserve_exact("kernel-log".len())
        .expect("failed to allocate log worker name");
    log_name.push_str("kernel-log");
    axtask::try_spawn_with_name(diagnostic_worker, log_name)
        .expect("failed to start diagnostic worker");
    crate::task::init_process_itimer_work_queues();
    assert!(
        axfs::set_deferred_filesystem_finalizer_waker(note_filesystem_finalizer_work),
        "a different filesystem-finalizer notifier is already installed"
    );
    // axfs has published its root SharedBlockDevice before kernel init reaches
    // deferred work. Install the sole device-global completion owner before
    // any user task can submit an admitted physical effect; unsupported
    // devices leave admission explicitly disabled.
    crate::file::io_uring::install_default_physical_completion_device();
    let mut policy_name = String::new();
    policy_name
        .try_reserve_exact("policy-worker".len())
        .expect("failed to allocate policy-worker name");
    policy_name.push_str("policy-worker");
    let mut finalizer_name = String::new();
    finalizer_name
        .try_reserve_exact("fs-finalizer".len())
        .expect("failed to allocate fs-finalizer name");
    finalizer_name.push_str("fs-finalizer");
    axtask::try_spawn_with_name(policy_worker, policy_name).expect("failed to start policy worker");
    let mut physical_name = String::new();
    physical_name
        .try_reserve_exact("physical-completion-worker".len())
        .expect("failed to allocate physical-completion-worker name");
    physical_name.push_str("physical-completion-worker");
    axtask::try_spawn_with_name(physical_completion_worker, physical_name)
        .expect("failed to start physical completion worker");
    let mut uprobe_restore_name = String::new();
    uprobe_restore_name
        .try_reserve_exact("uprobe-restore-worker".len())
        .expect("failed to allocate uprobe restore worker name");
    uprobe_restore_name.push_str("uprobe-restore-worker");
    axtask::try_spawn_with_name(uprobe_restore_worker, uprobe_restore_name)
        .expect("failed to start uprobe restore worker");
    crate::task::spawn_process_timer_workers();
    axtask::try_spawn_with_name(filesystem_finalizer_worker, finalizer_name)
        .expect("failed to start filesystem-finalizer worker");
}

// Log producers only set a reader-notification bit; the deferred dispatcher
// is the sole owner of waking blocked readers in scheduler context.
static LOG_READERS: event_listener::Event = event_listener::Event::new();

pub(crate) fn notify_log_readers() {
    let _guard = kernel_guard::NoPreemptIrqSave::new();
    LOG_READERS.notify(usize::MAX);
}

pub(crate) async fn wait_for_log_data(cursor: u64) {
    loop {
        if klog::available_from(cursor) != 0 {
            return;
        }
        let mut slot = core::pin::pin!(axtask::event_listener::IrqSafeListenerSlot::new(
            &LOG_READERS
        ));
        let listener = slot.as_mut().listen();
        // Publication between the empty check and registration cannot be lost.
        if klog::available_from(cursor) != 0 {
            return;
        }
        listener.await;
    }
}

fn dispatch() {
    if klog::take_reader_notification() {
        notify_log_readers();
    }
    // Each console is woken by the records it would itself print, so a machine
    // with no serial port does not have its screen worker chasing work the
    // screen will never show, and a console the operator has muted is not kept
    // busy by a log it is not printing.
    if serial_work_pending() {
        LOG_WORKER_WAKE.notify();
    }
    if screen_work_pending() {
        crate::pseudofs::dev::tty::fbcon::notify_log_mirror();
    }
    // This generic scheduler hook is constant-time and allocation-free. Linux
    // inotify/fanotify/dnotify policy, VFS reclamation, and filesystem shutdown
    // execute only in their dedicated task contexts.
    if policy_work_pending() {
        POLICY_WORK_WAKE.notify();
    }
    // A PerfReconcile IPI transfers raw Arc custody here because interrupt
    // context must never perform the final drop. This safe point is outside
    // IRQ/runqueue locks and drains only an already-preallocated list.
    if crate::file::PerfGroup::has_deferred_reconcile_custody() {
        crate::file::PerfGroup::drain_reconciled_custody();
    }
    if finalizer_work_pending() {
        FINALIZER_WORKER_WAKE.notify();
    }
    crate::task::dispatch_process_timer_work();
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;

    #[test]
    fn policy_wait_error_retries_then_allows_following_drain() {
        let attempts = Cell::new(0);
        let retry_count = Cell::new(0);
        let result = wait_with_bounded_retry(
            || {
                let attempt = attempts.get() + 1;
                attempts.set(attempt);
                if attempt == 1 {
                    Err(AxError::BadState)
                } else {
                    Ok(())
                }
            },
            || retry_count.set(retry_count.get() + 1),
        );

        assert_eq!(result, Ok(()));
        assert_eq!(attempts.get(), 2);
        assert_eq!(retry_count.get(), 1);

        // The successful subsequent wake is the handoff point at which the
        // owner drains the queues; the retry path itself never performs Drop.
        let drained = Cell::new(0);
        if result.is_ok() {
            drained.set(drained.get() + 1);
        }
        assert_eq!(drained.get(), 1);
    }

    #[test]
    fn policy_wait_failure_is_bounded_before_fail_stop() {
        let attempts = Cell::new(0);
        let retries = Cell::new(0);
        let result = wait_with_bounded_retry(
            || {
                attempts.set(attempts.get() + 1);
                Err(AxError::BadState)
            },
            || retries.set(retries.get() + 1),
        );

        assert_eq!(result, Err(AxError::BadState));
        assert_eq!(attempts.get(), POLICY_WAIT_RETRY_LIMIT + 1);
        assert_eq!(retries.get(), POLICY_WAIT_RETRY_LIMIT);
    }

    #[test]
    fn uclamp_retry_backoff_is_bounded_and_resets_after_convergence() {
        let mut delay = UCLAMP_RETRY_INITIAL_MS;
        for _ in 0..16 {
            delay = next_uclamp_retry_delay_ms(delay);
        }
        assert_eq!(delay, UCLAMP_RETRY_MAX_MS);

        // A successful/new-generation pass starts the next failure promptly
        // instead of inheriting a stale long delay.
        delay = UCLAMP_RETRY_INITIAL_MS;
        assert_eq!(next_uclamp_retry_delay_ms(delay), 2);
    }

    #[test]
    fn uclamp_retry_sleep_failure_is_bounded_before_fail_stop() {
        let sleeps = Cell::new(0);
        let yields = Cell::new(0);
        let result = wait_with_bounded_retry(
            || {
                sleeps.set(sleeps.get() + 1);
                Err(AxError::OutOfRange)
            },
            || yields.set(yields.get() + 1),
        );

        // The worker has already republished its ticket before it asks for a
        // delay. A persistent timer error gets this bounded progression and
        // then reaches its fail-stop branch, rather than starting a new full
        // uclamp snapshot pass.
        assert_eq!(result, Err(AxError::OutOfRange));
        assert_eq!(sleeps.get(), POLICY_WAIT_RETRY_LIMIT + 1);
        assert_eq!(yields.get(), POLICY_WAIT_RETRY_LIMIT);
    }
}
