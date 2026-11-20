//! Process CPU timer worker ownership and the scheduler-side wake boundary.

use alloc::string::String;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

use super::{
    PROCESS_ITIMER_CPU_COUNT, acquire_process_itimer_fallback_consumer,
    acquire_process_itimer_worker_consumer, drain_process_itimer_batch,
    has_deferred_process_itimer_work_on_cpu, process_itimer_consumer_has_pending,
    process_itimer_consumer_is_quiescent, release_process_itimer_fallback_consumer,
    release_process_itimer_worker_consumer,
};
use crate::readiness::WorkerWake;

// Each permanently online CPU owns one task-context consumer for its queue.
static PROCESS_TIMER_WORKER_WAKE: [WorkerWake<1>; PROCESS_ITIMER_CPU_COUNT] =
    [const { WorkerWake::new() }; PROCESS_ITIMER_CPU_COUNT];
const PROCESS_TIMER_WORKER_NOT_STARTED: u8 = 0;
const PROCESS_TIMER_WORKER_RUNNING: u8 = 1;
const PROCESS_TIMER_WORKER_FAILED: u8 = 2;
// Worker state is explicit so a failed affinity bind or wait does not look
// like successful policy processing. A task-context dispatcher can drain
// a failed CPU's exact cursor without impersonating a live worker.
static PROCESS_TIMER_WORKER_STATE: [AtomicU8; PROCESS_ITIMER_CPU_COUNT] =
    [const { AtomicU8::new(PROCESS_TIMER_WORKER_NOT_STARTED) }; PROCESS_ITIMER_CPU_COUNT];
// A failed worker has no registered PollSet waiter. Every publication/wake
// after failure advances this generation, so the fallback scan cannot be
// suppressed by a transiently empty tail/stub predicate. The seen generation
// is advanced only after the persistent cursor proves quiescent.
static PROCESS_TIMER_FALLBACK_GENERATION: [AtomicUsize; PROCESS_ITIMER_CPU_COUNT] =
    [const { AtomicUsize::new(0) }; PROCESS_ITIMER_CPU_COUNT];
static PROCESS_TIMER_FALLBACK_SEEN: [AtomicUsize; PROCESS_ITIMER_CPU_COUNT] =
    [const { AtomicUsize::new(0) }; PROCESS_ITIMER_CPU_COUNT];

/// Only a queue publication or failed-worker retry should make an idle safe
/// point walk the per-CPU doorbells. Producers publish after the MPSC link;
/// in failure mode a bounded drain republishes unresolved fallback debt.
struct TimerDispatchHint(AtomicBool);

impl TimerDispatchHint {
    const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    fn publish(&self) {
        // Merge concurrent publishers' releases. A scanner acquiring the
        // latest true must observe every earlier CPU queue link coalesced
        // into the same notice, not just the last CPU to write the bit.
        self.0.fetch_or(true, Ordering::AcqRel);
    }

    fn claim(&self) -> bool {
        // Avoid cacheline writes in the usual no-timer-work case. Clear before
        // observing queues, so a producer that races the scan leaves its own
        // notice set; a successful consumer never clears it on the way out.
        self.0.load(Ordering::Acquire) && self.0.swap(false, Ordering::AcqRel)
    }
}

static DISPATCH_HINT: TimerDispatchHint = TimerDispatchHint::new();

pub(super) fn note_timer_queue_publication() {
    DISPATCH_HINT.publish();
}

fn mark_process_timer_worker_failed(cpu: usize) {
    PROCESS_TIMER_WORKER_STATE[cpu].store(PROCESS_TIMER_WORKER_FAILED, Ordering::Release);
    PROCESS_TIMER_FALLBACK_GENERATION[cpu].fetch_add(1, Ordering::AcqRel);
    note_timer_queue_publication();
}

/// Makes the dedicated process-timer worker runnable after an IRQ-side
/// accounting threshold crossing. `PollSet::wake` consumes only an already
/// registered task waker; Linux signal policy remains in the worker itself.
pub(super) fn wake_process_timer_worker(cpu: usize) {
    debug_assert!(cpu < PROCESS_ITIMER_CPU_COUNT);
    if PROCESS_TIMER_WORKER_STATE[cpu].load(Ordering::Acquire) == PROCESS_TIMER_WORKER_FAILED {
        PROCESS_TIMER_FALLBACK_GENERATION[cpu].fetch_add(1, Ordering::AcqRel);
        note_timer_queue_publication();
    }
    PROCESS_TIMER_WORKER_WAKE[cpu].notify();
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
    if !acquire_process_itimer_worker_consumer(cpu) {
        mark_process_timer_worker_failed(cpu);
        error!("process timer worker CPU {cpu} consumer ownership is unavailable");
        return;
    }
    PROCESS_TIMER_WORKER_STATE[cpu].store(PROCESS_TIMER_WORKER_RUNNING, Ordering::Release);
    loop {
        if let Err(error) =
            PROCESS_TIMER_WORKER_WAKE[cpu].wait(|| process_itimer_consumer_has_pending(cpu))
        {
            // Release only the owner token. The fixed cursor remains exactly
            // where the worker stopped, including a producer tail-link gap;
            // a fallback task context acquires that same cursor on its next
            // safe point.
            release_process_itimer_worker_consumer(cpu);
            mark_process_timer_worker_failed(cpu);
            error!("process timer deferred-work worker CPU {cpu} stopped: {error}");
            return;
        }
        while drain_process_itimer_batch(cpu) != 0 {
            if process_itimer_consumer_has_pending(cpu) {
                axtask::yield_now();
            }
        }
    }
}

pub(crate) fn spawn_process_timer_workers() {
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
}

fn fallback_pending(cpu: usize) -> bool {
    has_deferred_process_itimer_work_on_cpu(cpu)
        || PROCESS_TIMER_FALLBACK_GENERATION[cpu].load(Ordering::Acquire)
            != PROCESS_TIMER_FALLBACK_SEEN[cpu].load(Ordering::Acquire)
}

pub(crate) fn dispatch_process_timer_work() {
    if !DISPATCH_HINT.claim() {
        return;
    }
    for cpu in 0..axhal::cpu_num() {
        match PROCESS_TIMER_WORKER_STATE[cpu].load(Ordering::Acquire) {
            PROCESS_TIMER_WORKER_RUNNING => {
                if has_deferred_process_itimer_work_on_cpu(cpu) {
                    PROCESS_TIMER_WORKER_WAKE[cpu].notify();
                }
            }
            PROCESS_TIMER_WORKER_FAILED => {
                if !fallback_pending(cpu) {
                    continue;
                }
                // A failed worker's exact cursor can be drained from any
                // ordinary task context. The generation is a second source
                // of debt: a producer link gap can look briefly empty.
                if acquire_process_itimer_fallback_consumer(cpu) {
                    let _ = drain_process_itimer_batch(cpu);
                    let before = PROCESS_TIMER_FALLBACK_GENERATION[cpu].load(Ordering::Acquire);
                    let quiescent = process_itimer_consumer_is_quiescent(cpu);
                    let after = PROCESS_TIMER_FALLBACK_GENERATION[cpu].load(Ordering::Acquire);
                    if quiescent && before == after {
                        PROCESS_TIMER_FALLBACK_SEEN[cpu].store(after, Ordering::Release);
                    }
                    release_process_itimer_fallback_consumer(cpu);
                }
                // Preserve an unfinished fixed batch, including an owned
                // cursor we could not take. This only sets the hint, never
                // clears a racing producer's publication.
                if fallback_pending(cpu) {
                    note_timer_queue_publication();
                }
            }
            PROCESS_TIMER_WORKER_NOT_STARTED => {
                // Its first check-arm-check wait observes the live cursor,
                // including publications made before worker registration.
            }
            _ => unreachable!("invalid process timer worker state"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TimerDispatchHint;

    #[test]
    fn timer_debt_published_after_claim_survives_the_current_scan() {
        let hint = TimerDispatchHint::new();
        assert!(!hint.claim());
        hint.publish();
        assert!(hint.claim());
        // Represents another timer linking a node while this owner scans.
        hint.publish();
        assert!(hint.claim());
        assert!(!hint.claim());
    }
}
