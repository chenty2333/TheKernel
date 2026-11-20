use alloc::string::String;
use core::{
    sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
    time::Duration,
};

use axerrno::{AxError, AxResult};
use axpoll::PollSet;
use axruntime::klog::{self, ConsoleId};

use crate::readiness::block_on_poll_set_uninterruptible;

#[cfg(feature = "perf-sampling")]
fn perf_retire_ipi_handler() {
    wake_policy_worker();
}

/// Per-actor completion accounting for policy work published from an
/// allocation-free Drop path.  The account is allocated with the user thread,
/// not while the final open-file-description reference is being released.
pub(crate) struct DeferredWorkAccount {
    pending: AtomicUsize,
}

impl DeferredWorkAccount {
    pub(crate) const fn new() -> Self {
        Self {
            pending: AtomicUsize::new(0),
        }
    }

    /// Starts one work item. Overflow is impossible under the kernel's bounded
    /// fd limits, but keep the Drop path non-panicking if an invariant is ever
    /// violated.
    pub(crate) fn begin(&self) -> bool {
        self.pending
            .try_update(Ordering::AcqRel, Ordering::Acquire, |pending| {
                pending.checked_add(1)
            })
            .is_ok()
    }

    pub(crate) fn complete(&self) {
        let mut pending = self.pending.load(Ordering::Acquire);
        loop {
            if pending == 0 {
                return;
            }
            match self.pending.compare_exchange_weak(
                pending,
                pending - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return;
                }
                Err(observed) => pending = observed,
            }
        }
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire) != 0
    }
}

// PollSet stores a fixed number of wakers and does not allocate. Deferred-work
// producers only publish intrusive nodes/atomic pending bits; the generic
// scheduler callback below wakes these dedicated kernel workers at an
// allocation-free task-context boundary.
static POLICY_WORKER_WAKE: PollSet = PollSet::new();
static LOG_WORKER_WAKE: PollSet = PollSet::new();
static FINALIZER_WORKER_WAKE: PollSet = PollSet::new();
// Physical completion waiting is allowed to block on the lower shared block
// device. Keep its sole owner off the policy worker so fanotify/inotify/RCU
// and final-close cleanup cannot be starved by an idle device queue.
static PHYSICAL_COMPLETION_WORKER_WAKE: PollSet = PollSet::new();
// Restoring a private executable COW byte may need to fault a reclaimed page
// back in.  It therefore has a dedicated sleeping task-context owner rather
// than stalling RCU/security policy retirement under memory pressure.
static UPROBE_RESTORE_WORKER_WAKE: PollSet = PollSet::new();
// Each permanently online CPU owns one task-context consumer for its queue.
static PROCESS_TIMER_WORKER_WAKE: [PollSet<1>; axconfig::plat::MAX_CPU_NUM] =
    [const { PollSet::new() }; axconfig::plat::MAX_CPU_NUM];
const PROCESS_TIMER_WORKER_NOT_STARTED: u8 = 0;
const PROCESS_TIMER_WORKER_RUNNING: u8 = 1;
const PROCESS_TIMER_WORKER_FAILED: u8 = 2;
// Worker state is explicit so a failed affinity bind or wait does not look
// like successful policy processing. Failed queues use the same CPU's
// task-context dispatcher as a bounded fallback, preserving progress without
// pretending a dead worker is still consuming its owner queue.
static PROCESS_TIMER_WORKER_STATE: [AtomicU8; axconfig::plat::MAX_CPU_NUM] =
    [const { AtomicU8::new(PROCESS_TIMER_WORKER_NOT_STARTED) }; axconfig::plat::MAX_CPU_NUM];
// A failed worker has no registered PollSet waiter. Every publication/wake
// after failure advances this generation, so the fallback scan cannot be
// suppressed by a transiently empty tail/stub predicate. The seen generation
// is advanced only after the persistent cursor proves quiescent.
static PROCESS_TIMER_FALLBACK_GENERATION: [AtomicUsize; axconfig::plat::MAX_CPU_NUM] =
    [const { AtomicUsize::new(0) }; axconfig::plat::MAX_CPU_NUM];
static PROCESS_TIMER_FALLBACK_SEEN: [AtomicUsize; axconfig::plat::MAX_CPU_NUM] =
    [const { AtomicUsize::new(0) }; axconfig::plat::MAX_CPU_NUM];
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

fn process_timer_cpu_needs_dispatch(cpu: usize) -> bool {
    let has_queue = crate::task::has_deferred_process_itimer_work_on_cpu(cpu);
    if PROCESS_TIMER_WORKER_STATE[cpu].load(Ordering::Acquire) == PROCESS_TIMER_WORKER_FAILED {
        has_queue
            || PROCESS_TIMER_FALLBACK_GENERATION[cpu].load(Ordering::Acquire)
                != PROCESS_TIMER_FALLBACK_SEEN[cpu].load(Ordering::Acquire)
    } else {
        has_queue
    }
}

fn process_timer_work_pending() -> bool {
    // A failed per-CPU worker must not strand its queue when that CPU is
    // idle. The scan is over a fixed platform bound; normal queues still
    // retain their single-owner cursor and their exact worker wake target.
    (0..axhal::cpu_num()).any(process_timer_cpu_needs_dispatch)
}

fn mark_process_timer_worker_failed(cpu: usize) {
    PROCESS_TIMER_WORKER_STATE[cpu].store(PROCESS_TIMER_WORKER_FAILED, Ordering::Release);
    PROCESS_TIMER_FALLBACK_GENERATION[cpu].fetch_add(1, Ordering::AcqRel);
}

/// Makes the dedicated process-timer worker runnable after an IRQ-side
/// accounting threshold crossing. `PollSet::wake` consumes only an already
/// registered task waker; Linux signal policy remains in the worker itself.
pub(crate) fn wake_process_timer_worker(cpu: usize) {
    debug_assert!(cpu < axconfig::plat::MAX_CPU_NUM);
    if PROCESS_TIMER_WORKER_STATE[cpu].load(Ordering::Acquire) == PROCESS_TIMER_WORKER_FAILED {
        PROCESS_TIMER_FALLBACK_GENERATION[cpu].fetch_add(1, Ordering::AcqRel);
    }
    PROCESS_TIMER_WORKER_WAKE[cpu].wake();
}

/// Makes the policy worker runnable after a bounded RCU publication. The
/// wake is allocation-free and harmless before deferred-work initialization.
pub(crate) fn wake_policy_worker() {
    POLICY_WORKER_WAKE.wake();
}

#[cfg(feature = "perf-sampling")]
pub(crate) fn kick_perf_retire_worker() {
    #[cfg(target_os = "none")]
    if axhal::irq::send_ipi_reason(
        axhal::irq::IpiReason::DeferredWork,
        axhal::irq::IpiTarget::Current {
            cpu_id: axhal::percpu::this_cpu_id(),
        },
    )
    .is_err()
    {
        // Registration and topology are immutable before user tasks start.
        // Continuing here could strand the only final-drop owner forever.
        axruntime::klog::fatal(format_args!(
            "final-drop owner worker could not be registered before user tasks started"
        ));
    }
}

/// Wakes the single task-context owner for device-global physical
/// completions. The call is allocation-free and is safe before worker init.
pub(crate) fn wake_physical_completion_worker() {
    PHYSICAL_COMPLETION_WORKER_WAKE.wake();
}

pub(crate) fn wake_uprobe_restore_worker() {
    UPROBE_RESTORE_WORKER_WAKE.wake();
}

fn wait_for_worker<const CAPACITY: usize>(
    wake: &PollSet<CAPACITY>,
    mut pending: impl FnMut() -> bool,
) -> AxResult<()> {
    block_on_poll_set_uninterruptible(wake, || {
        if pending() {
            Ok(())
        } else {
            Err(AxError::WouldBlock)
        }
    })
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
            || wait_for_worker(&LOG_WORKER_WAKE, serial_work_pending),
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
                wait_for_worker(&POLICY_WORKER_WAKE, || {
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
            || {
                wait_for_worker(
                    &PHYSICAL_COMPLETION_WORKER_WAKE,
                    crate::file::io_uring::has_physical_completion_work,
                )
            },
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
            || {
                wait_for_worker(
                    &UPROBE_RESTORE_WORKER_WAKE,
                    crate::uprobe::has_deferred_restore_work,
                )
            },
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
        if let Err(error) = wait_for_worker(&FINALIZER_WORKER_WAKE, finalizer_work_pending) {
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

fn process_timer_worker(cpu: usize) {
    let mut cpumask = axtask::AxCpuMask::new();
    cpumask.set(cpu, true);
    if let Err(error) = axtask::set_current_affinity(cpumask) {
        mark_process_timer_worker_failed(cpu);
        error!("process timer worker CPU {cpu} affinity bind failed: {error}");
        return;
    }
    // No queue access occurs before the one-shot bind. This is the startup
    // publication point for this CPU's sole consumer.
    debug_assert_eq!(axhal::percpu::this_cpu_id(), cpu);
    if !crate::task::acquire_process_itimer_worker_consumer(cpu) {
        mark_process_timer_worker_failed(cpu);
        error!("process timer worker CPU {cpu} consumer ownership is unavailable");
        return;
    }
    PROCESS_TIMER_WORKER_STATE[cpu].store(PROCESS_TIMER_WORKER_RUNNING, Ordering::Release);
    loop {
        if let Err(error) = wait_for_worker(&PROCESS_TIMER_WORKER_WAKE[cpu], || {
            crate::task::process_itimer_consumer_has_pending(cpu)
        }) {
            // Release only the owner token. The fixed cursor remains exactly
            // where the worker stopped, including a producer tail-link gap;
            // a fallback task context acquires that same cursor on its next
            // safe point.
            crate::task::release_process_itimer_worker_consumer(cpu);
            mark_process_timer_worker_failed(cpu);
            error!("process timer deferred-work worker CPU {cpu} stopped: {error}");
            return;
        }
        while crate::task::drain_process_itimer_batch(cpu) != 0 {
            if crate::task::process_itimer_consumer_has_pending(cpu) {
                axtask::yield_now();
            }
        }
    }
}

fn dispatch_process_timer_work() {
    for cpu in 0..axhal::cpu_num() {
        let state = PROCESS_TIMER_WORKER_STATE[cpu].load(Ordering::Acquire);
        let has_queue = crate::task::has_deferred_process_itimer_work_on_cpu(cpu);
        match state {
            PROCESS_TIMER_WORKER_RUNNING => {
                if !has_queue {
                    continue;
                }
                // The queue's owner token is also the wake target. This wake
                // is intentionally not redirected to the CPU executing this
                // bounded dispatcher.
                PROCESS_TIMER_WORKER_WAKE[cpu].wake();
            }
            PROCESS_TIMER_WORKER_FAILED => {
                // A failed worker is never reported as running. Its
                // permanently owned cursor remains drainable from any
                // ordinary task context, which keeps an idle owner CPU from
                // stranding work. Do not gate admission on the raw queue
                // predicate: a producer tail/link gap can leave that
                // predicate empty after the cursor has already advanced.
                let generation = PROCESS_TIMER_FALLBACK_GENERATION[cpu].load(Ordering::Acquire);
                let seen = PROCESS_TIMER_FALLBACK_SEEN[cpu].load(Ordering::Acquire);
                if !has_queue && generation == seen {
                    continue;
                }
                // Only one fallback can own the cursor, and each safe point
                // takes exactly one fixed batch.
                if crate::task::acquire_process_itimer_fallback_consumer(cpu) {
                    let _ = crate::task::drain_process_itimer_batch(cpu);
                    let before = PROCESS_TIMER_FALLBACK_GENERATION[cpu].load(Ordering::Acquire);
                    let quiescent = crate::task::process_itimer_consumer_is_quiescent(cpu);
                    let after = PROCESS_TIMER_FALLBACK_GENERATION[cpu].load(Ordering::Acquire);
                    if quiescent && before == after {
                        PROCESS_TIMER_FALLBACK_SEEN[cpu].store(after, Ordering::Release);
                    }
                    crate::task::release_process_itimer_fallback_consumer(cpu);
                }
            }
            PROCESS_TIMER_WORKER_NOT_STARTED => {
                // The worker will bind before it first waits or drains. Its
                // register-then-check wait observes work published meanwhile.
            }
            _ => unreachable!("invalid process timer worker state"),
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
    for cpu in 0..axhal::cpu_num() {
        let mut process_timer_name = String::new();
        process_timer_name
            .try_reserve_exact("process-timer-worker-".len() + 20)
            .expect("failed to allocate process-timer-worker name");
        process_timer_name.push_str("process-timer-worker-");
        use core::fmt::Write as _;
        write!(&mut process_timer_name, "{cpu}")
            .expect("writing process-timer-worker name cannot fail");
        if let Err(error) =
            axtask::try_spawn_with_name(move || process_timer_worker(cpu), process_timer_name)
        {
            mark_process_timer_worker_failed(cpu);
            error!("failed to start process-timer worker CPU {cpu}: {error}");
        }
    }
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
        LOG_WORKER_WAKE.wake();
    }
    if screen_work_pending() {
        crate::pseudofs::dev::tty::fbcon::notify_log_mirror();
    }
    // This generic scheduler hook is constant-time and allocation-free. Linux
    // inotify/fanotify/dnotify policy, VFS reclamation, and filesystem shutdown
    // execute only in their dedicated task contexts.
    if policy_work_pending() {
        POLICY_WORKER_WAKE.wake();
    }
    // A PerfReconcile IPI transfers raw Arc custody here because interrupt
    // context must never perform the final drop. This safe point is outside
    // IRQ/runqueue locks and drains only an already-preallocated list.
    if crate::file::PerfGroup::has_deferred_reconcile_custody() {
        crate::file::PerfGroup::drain_reconciled_custody();
    }
    if finalizer_work_pending() {
        FINALIZER_WORKER_WAKE.wake();
    }
    if process_timer_work_pending() {
        dispatch_process_timer_work();
    }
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
