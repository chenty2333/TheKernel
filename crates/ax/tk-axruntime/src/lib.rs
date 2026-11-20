// Copyright 2025 The Axvisor Team
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Runtime library of [ArceOS](https://github.com/arceos-org/arceos).
//!
//! Any application uses ArceOS should link this library. It does some
//! initialization work before entering the application's `main` function.
//!
//! # Cargo Features
//!
//! - `alloc`: Enable global memory allocator.
//! - `paging`: Enable page table manipulation support.
//! - `irq`: Enable interrupt handling support.
//! - `multitask`: Enable multi-threading support.
//! - `smp`: Enable SMP (symmetric multiprocessing) support.
//! - `fs`: Enable filesystem support.
//! - `net`: Enable networking support.
//! - `display`: Enable graphics support.
//!
//! All the features are optional and disabled by default.

#![cfg_attr(not(test), no_std)]
#![allow(missing_abi)]

#[macro_use]
extern crate axlog;
extern crate alloc;

use core::sync::atomic::{AtomicUsize, Ordering};

/// Allocation-free late-panic handoff installed by the monolithic kernel.
///
/// The runtime cannot depend on the kernel crate, so crash-kexec registers a
/// plain function pointer after its image state has been initialized.  A
/// zero pointer means that normal platform shutdown remains the panic path.
static PANIC_CRASH_HOOK: AtomicUsize = AtomicUsize::new(0);

/// Installs the terminal crash hook used by the panic handler.
///
/// Registration is replaceable so a later kernel layer can atomically retire
/// an earlier handler without retaining compatibility shims in the runtime.
pub fn register_panic_crash_hook(hook: fn()) {
    PANIC_CRASH_HOOK.store(hook as usize, Ordering::Release);
}

pub(crate) fn invoke_panic_crash_hook() {
    let hook = PANIC_CRASH_HOOK.load(Ordering::Acquire);
    if hook != 0 {
        // SAFETY: the only writer accepts a Rust `fn()` and publishes it with
        // release ordering.  Kernel text remains resident for the runtime's
        // entire lifetime.
        let hook: fn() = unsafe { core::mem::transmute(hook) };
        hook();
    }
}

/// The screen the kernel paints when no console exists yet.
///
/// This is the runtime's second panic hook, and it is deliberately *not* the
/// crash-kexec slot above: that one must run before any logging, while this one
/// is itself a consumer of the log tail and runs after it.  It is also not a
/// runtime-registered function pointer, because the steps it exists to report
/// and the panics it exists to make legible all happen before kernel code gets
/// control: a registration slot could only be filled from `main()`, which is
/// the last of the milestones.  The monolithic kernel supplies the painter as a
/// linked interface implementation instead, the same way `axfs` obtains its
/// task I/O accounting.
///
/// The runtime makes no promise that any method can paint; each returns without
/// effect when it cannot, and the panic path continues to the diagnostic UART
/// and to power-off unchanged.
#[crate_interface::def_interface]
pub trait EarlyScreen {
    /// Claim the firmware framebuffer through the boot page table's linear map.
    ///
    /// Called once, before anything which can fail.  A machine with no serial
    /// port has no other channel, so this is the earliest point at which a
    /// bring-up failure can be reported at all.
    fn claim_boot_linear_map();

    /// Stop painting: the mapping the claim used is about to be replaced.
    fn boot_freeze();

    /// Map the aperture in the kernel page table and start painting again.
    fn rebind_after_paging();

    /// Repaint, naming the initialization step which is about to run.
    ///
    /// The name is the step *in progress*, not the one which finished, so a
    /// screen left showing a name is a screen which says where the machine is
    /// stuck.
    fn milestone(name: &str);

    /// Repaint from the panic handler.
    ///
    /// The backtrace arrives as format arguments rather than as rendered text,
    /// so that rendering into a fixed stack buffer stays the implementor's
    /// business and the panic path keeps its single, pre-existing capture.
    fn panic(info: &core::panic::PanicInfo<'_>, backtrace: &core::fmt::Arguments<'_>);
}

/// Paint the panic on the early screen when the kernel supplied one.
pub(crate) fn invoke_panic_screen_hook(
    info: &core::panic::PanicInfo<'_>,
    backtrace: &core::fmt::Arguments<'_>,
) {
    #[cfg(all(target_os = "none", not(test)))]
    crate_interface::call_interface!(EarlyScreen::panic, info, backtrace);
    #[cfg(not(all(target_os = "none", not(test))))]
    let _ = (info, backtrace);
}

/// Report that `name` is the initialization step now starting.
///
/// Called on each initialization milestone of [`rust_main`], on boot trace
/// markers and timer heartbeats in trace mode, but never per normal log record.
/// On a host build the kernel crate is not linked and there is no screen to
/// paint, so the call compiles away rather than failing to link.
pub fn early_screen_milestone(name: &str) {
    use boot_progress::Stage;
    boot_progress::mark(match name {
        "runtime entry"=>Stage::Runtime,"heap allocator"=>Stage::Heap,"memory management"=>Stage::Paging,
        "platform devices"=>Stage::Platform,"scheduler"=>Stage::Scheduler,"driver init"=>Stage::Drivers,
        "filesystems"=>Stage::Filesystems,"secondary CPU bring-up"=>Stage::SecondaryCpus,
        "interrupt init"=>Stage::Interrupts,"kernel main"=>Stage::KernelMain,_=>Stage::Unknown,
    });
    #[cfg(all(target_os = "none", not(test)))]
    crate_interface::call_interface!(EarlyScreen::milestone, name);
    #[cfg(not(all(target_os = "none", not(test))))]
    let _ = name;
}

/// Claim the firmware aperture for the early screen.
fn early_screen_claim() {
    #[cfg(all(target_os = "none", not(test)))]
    crate_interface::call_interface!(EarlyScreen::claim_boot_linear_map);
}

/// Stop painting before the boot page table is replaced.
#[cfg(feature = "paging")]
fn early_screen_freeze() {
    #[cfg(all(target_os = "none", not(test)))]
    crate_interface::call_interface!(EarlyScreen::boot_freeze);
}

/// Re-map the aperture in the kernel page table and paint again.
#[cfg(feature = "paging")]
fn early_screen_rebind() {
    #[cfg(all(target_os = "none", not(test)))]
    crate_interface::call_interface!(EarlyScreen::rebind_after_paging);
}

pub mod klog;
/// Opt-in, lock-free boot and console progress observations.
pub mod boot_progress;

#[cfg(any(test, all(feature = "irq", feature = "multitask", feature = "ipi")))]
mod call_function;

static PANIC_HALT: AtomicUsize = AtomicUsize::new(0);

fn panic_halt_requested(value: Option<&str>) -> bool {
    value == Some("halt")
}

/// Keep a screen-only hardware failure visible when explicitly requested.
/// The cached policy is safe to read even when panic interrupted a boot lock.
pub(crate) fn terminate_on_fatal() -> ! {
    if PANIC_HALT.load(Ordering::Relaxed) != 0 {
        axhal::power::system_halt()
    }
    axhal::power::system_off()
}

#[cfg(all(target_os = "none", not(test)))]
mod lang_items;

#[cfg(feature = "smp")]
mod mp;

#[cfg(feature = "paging")]
mod klib;

#[cfg(feature = "smp")]
pub use self::mp::rust_main_secondary;

const LOGO: &str = r#"
       d8888                            .d88888b.   .d8888b.
      d88888                           d88P" "Y88b d88P  Y88b
     d88P888                           888     888 Y88b.
    d88P 888 888d888  .d8888b  .d88b.  888     888  "Y888b.
   d88P  888 888P"   d88P"    d8P  Y8b 888     888     "Y88b.
  d88P   888 888     888      88888888 888     888       "888
 d8888888888 888     Y88b.    Y8b.     Y88b. .d88P Y88b  d88P
d88P     888 888      "Y8888P  "Y8888   "Y88888P"   "Y8888P"
"#;

unsafe extern "C" {
    /// Application's entry point.
    fn main();
}

struct LogIfImpl;

#[cfg(feature = "irq-exit")]
struct IrqExitIfImpl;

#[cfg(feature = "irq-exit")]
#[crate_interface::impl_interface]
impl axtask::IrqExitIf for IrqExitIfImpl {
    fn register_irq_exit_hook(hook: fn()) -> bool {
        axhal::irq::register_irq_exit_hook(hook)
    }

    fn in_irq_context() -> bool {
        axhal::irq::in_irq_context()
    }
}

#[crate_interface::impl_interface]
impl axlog::LogIf for LogIfImpl {
    fn console_write_str(s: &str) {
        klog::record(s.as_bytes());
    }

    fn current_time() -> core::time::Duration {
        axhal::time::monotonic_time()
    }

    fn current_cpu_id() -> Option<usize> {
        #[cfg(feature = "smp")]
        if is_init_ok() {
            Some(axhal::percpu::this_cpu_id())
        } else {
            None
        }
        #[cfg(not(feature = "smp"))]
        Some(0)
    }

    fn current_task_id() -> Option<u64> {
        if is_init_ok() {
            #[cfg(feature = "multitask")]
            {
                axtask::current_may_uninit().map(|curr| curr.id().as_u64())
            }
            #[cfg(not(feature = "multitask"))]
            None
        } else {
            None
        }
    }
}

#[cfg(all(feature = "input", feature = "multitask", feature = "irq"))]
use core::sync::atomic::AtomicBool;

/// Number of CPUs that have completed initialization.
static INITED_CPUS: AtomicUsize = AtomicUsize::new(0);

/// The input hotplug service is deliberately a single, low-frequency worker.
/// PCI config-space scans and input removal callbacks may sleep, so neither
/// belongs in a PCI/interrupt notification handler.
#[cfg(all(feature = "input", feature = "multitask", feature = "irq"))]
static INPUT_RECONCILE_WORKER_STARTED: AtomicBool = AtomicBool::new(false);

#[cfg(all(feature = "input", feature = "multitask", feature = "irq"))]
const INPUT_RECONCILE_INTERVAL: core::time::Duration = core::time::Duration::from_secs(1);

#[cfg(all(feature = "irq", feature = "multitask", feature = "ipi"))]
static CALL_FUNCTION_WORK: call_function::CallFunctionWork<{ axconfig::plat::MAX_CPU_NUM }> =
    call_function::CallFunctionWork::new();

fn is_init_ok() -> bool {
    INITED_CPUS.load(Ordering::Acquire) == axhal::cpu_num()
}

fn build_flag_enabled(value: Option<&'static str>) -> bool {
    matches!(
        value,
        Some("1" | "y" | "Y" | "yes" | "YES" | "true" | "TRUE")
    )
}

#[cfg(feature = "irq")]
const PERIODIC_INTERVAL_NANOS: u64 = axhal::time::NANOS_PER_SEC / axconfig::TICKS_PER_SEC as u64;

#[cfg(feature = "irq")]
#[percpu::def_percpu]
static NEXT_PERIODIC_DEADLINE: u64 = 0;

#[cfg(feature = "irq")]
#[percpu::def_percpu]
static EARLY_DEADLINE: u64 = u64::MAX;

/// The CPU-local hard preemption deadline shares the existing hardware
/// one-shot with periodic ticks and the ordinary alarm deadline. Keeping
/// separate ownership prevents one alarm rearm from extending a preemption.
#[cfg(feature = "preempt-deadline")]
#[derive(Clone, Copy)]
struct PreemptDeadline {
    at: u64,
    owner: u64,
}

#[cfg(feature = "preempt-deadline")]
impl PreemptDeadline {
    const EMPTY: Self = Self { at: u64::MAX, owner: 0 };

    fn consume_due(&mut self, now: u64, task: u64) -> bool {
        if self.owner == 0 || now < self.at {
            return false;
        }
        let matches = self.owner == task;
        *self = Self::EMPTY;
        matches
    }
}

#[cfg(feature = "preempt-deadline")]
#[percpu::def_percpu]
static PREEMPT_DEADLINE: PreemptDeadline = PreemptDeadline::EMPTY;

/// The timer context observer records the origin CPL before the generic IRQ
/// path constructs its no-preempt guard. `0` means ring 0 and `1` ring 3;
/// the ordinary timer callback consumes this CPU-local value for that same
/// non-nested timer delivery.
#[cfg(feature = "irq")]
#[percpu::def_percpu]
static TIMER_INTERRUPTED_USER: u8 = 0;

#[cfg(feature = "irq")]
fn periodic_deadline(now_ns: u64) -> u64 {
    // Safety: callers either run in the timer IRQ path or hold the IRQ-save guard.
    let deadline = unsafe { NEXT_PERIODIC_DEADLINE.read_current_raw() };
    if deadline == 0 || deadline <= now_ns {
        let next = now_ns.saturating_add(PERIODIC_INTERVAL_NANOS);
        // Task-context rearming can observe a stale periodic deadline after a delayed
        // IRQ delivery. Never reprogram the hardware with an already-expired deadline.
        unsafe { NEXT_PERIODIC_DEADLINE.write_current_raw(next) };
        next
    } else {
        deadline
    }
}

#[cfg(feature = "irq")]
fn advance_periodic_deadline(now_ns: u64) -> bool {
    // Safety: callers either run in the timer IRQ path or hold the IRQ-save guard.
    let deadline = unsafe { NEXT_PERIODIC_DEADLINE.read_current_raw() };
    if deadline == 0 {
        unsafe {
            NEXT_PERIODIC_DEADLINE.write_current_raw(now_ns.saturating_add(PERIODIC_INTERVAL_NANOS))
        };
        return true;
    }
    if now_ns < deadline {
        return false;
    }

    let mut next = deadline.saturating_add(PERIODIC_INTERVAL_NANOS);
    if now_ns >= next {
        next = now_ns + PERIODIC_INTERVAL_NANOS;
    }
    // Safety: callers either run in the timer IRQ path or hold the IRQ-save guard.
    unsafe { NEXT_PERIODIC_DEADLINE.write_current_raw(next) };
    true
}

#[cfg(feature = "irq")]
fn consume_early_deadline(now_ns: u64) -> bool {
    // Safety: callers either run in the timer IRQ path or hold the IRQ-save guard.
    let deadline = unsafe { EARLY_DEADLINE.read_current_raw() };
    if now_ns < deadline {
        return false;
    }
    unsafe { EARLY_DEADLINE.write_current_raw(u64::MAX) };
    true
}

#[cfg(feature = "irq")]
fn rearm_timer(now_ns: u64) {
    let periodic = periodic_deadline(now_ns);
    // Safety: callers either run in the timer IRQ path or hold the IRQ-save guard.
    let early = unsafe { EARLY_DEADLINE.read_current_raw() };
    let deadline = core::cmp::min(periodic, early);
    #[cfg(feature = "preempt-deadline")]
    let deadline = deadline.min(unsafe { PREEMPT_DEADLINE.current_ref_raw() }.at);
    axhal::time::set_oneshot_timer(deadline);
}

/// Requests a reschedule of the currently running task at an absolute,
/// CPU-local monotonic deadline. The owner must cancel on switch-out and
/// check expiry before returning to userspace.
#[cfg(feature = "preempt-deadline")]
pub fn arm_current_preempt_deadline(at: u64) {
    let _guard = kernel_guard::IrqSave::new();
    let owner = axtask::current().id().as_u64();
    // SAFETY: IRQs are masked; this CPU exclusively owns its timer slot.
    unsafe { *PREEMPT_DEADLINE.current_ref_mut_raw() = PreemptDeadline { at, owner } };
    rearm_timer(axhal::time::monotonic_time_nanos());
}

/// Cancels the caller's CPU-local deadline, without perturbing a different
/// task's deadline. A stale hardware firing simply re-evaluates the ordinary
/// deadlines; cancellation never needs to reprogram hardware under a runqueue
/// lock.
#[cfg(feature = "preempt-deadline")]
pub fn cancel_current_preempt_deadline() {
    let _guard = kernel_guard::IrqSave::new();
    let owner = axtask::current().id().as_u64();
    // SAFETY: IRQs are masked and only this CPU accesses its timer slot.
    unsafe {
        let deadline = PREEMPT_DEADLINE.current_ref_mut_raw();
        if deadline.owner == owner {
            *deadline = PreemptDeadline::EMPTY;
        }
    }
}

#[cfg(all(feature = "irq", feature = "multitask"))]
pub fn set_early_timer_deadline(deadline: Option<axhal::time::TimeValue>) {
    let _guard = kernel_guard::IrqSave::new();
    let deadline_ns = deadline.map_or(u64::MAX, |deadline| {
        deadline.as_nanos().min(u128::from(u64::MAX)) as u64
    });
    // Safety: `IrqSave` pins us to the current CPU while updating its local timer state.
    unsafe { EARLY_DEADLINE.write_current_raw(deadline_ns) };
    rearm_timer(axhal::time::monotonic_time_nanos());
}

#[cfg(all(feature = "irq", feature = "multitask"))]
fn retrigger_local_timer_events() {
    axtask::on_timer_event();
    rearm_timer(axhal::time::monotonic_time_nanos());
}

#[cfg(all(feature = "irq", feature = "multitask", feature = "ipi"))]
fn call_function_ipi_handler() {
    let cpu = axhal::percpu::this_cpu_id();
    CALL_FUNCTION_WORK.dispatch(cpu, retrigger_local_timer_events)
        .unwrap_or_else(|unknown| panic!("unknown bounded call-function work: {unknown:#x}"));
}

/// Register the single static driver extension without replacing timer work.
/// The handler runs only when its own coalescible work bit is published.
#[cfg(all(feature = "irq", feature = "multitask", feature = "ipi"))]
pub fn register_call_function_extension(handler: fn()) -> bool {
    CALL_FUNCTION_WORK.register_extension(handler)
}

/// Publish the registered extension on all remote CPUs. The caller must pin
/// its current CPU and keep callback state alive until those CPUs acknowledge.
#[cfg(all(feature = "irq", feature = "multitask", feature = "ipi"))]
pub fn call_function_extension_other_cpus() -> Result<(), axhal::irq::IpiReasonError> {
    let cpu_id = axhal::percpu::this_cpu_id();
    let cpu_num = axhal::cpu_num();
    for cpu in 0..cpu_num {
        if cpu != cpu_id {
            assert!(CALL_FUNCTION_WORK.publish_extension(cpu), "call-function extension not installed");
        }
    }
    axhal::irq::send_ipi_reason(
        axhal::irq::IpiReason::CallFunction,
        axhal::irq::IpiTarget::AllExceptCurrent { cpu_id, cpu_num },
    )
}

/// Retriggers the ordinary timer-event callback chain on every online CPU.
///
/// Remote requests use one coalescible, allocation-free work bit. Each target
/// CPU re-evaluates its own timer callbacks and reprograms its local hardware
/// deadline; no caller writes another CPU's per-CPU timer state directly.
#[cfg(all(feature = "irq", feature = "multitask"))]
pub fn retrigger_timer_events_all() {
    let _guard = kernel_guard::NoPreemptIrqSave::new();

    #[cfg(feature = "ipi")]
    let (current_cpu, cpu_num) = {
        let current_cpu = axhal::percpu::this_cpu_id();
        let cpu_num = axhal::cpu_num();
        for cpu in 0..cpu_num {
            if cpu != current_cpu {
                CALL_FUNCTION_WORK.publish_timer(cpu);
            }
        }
        (current_cpu, cpu_num)
    };

    retrigger_local_timer_events();

    #[cfg(feature = "ipi")]
    if cpu_num > 1 {
        axhal::irq::send_ipi_reason(
            axhal::irq::IpiReason::CallFunction,
            axhal::irq::IpiTarget::AllExceptCurrent {
                cpu_id: current_cpu,
                cpu_num,
            },
        )
        .unwrap_or_else(|error| panic!("failed to retrigger remote timer events: {error:?}"));
    }
}

/// The main entry point of the ArceOS runtime.
///
/// It is called from the bootstrapping code in the specific platform crate (see
/// [`axplat::main`]).
///
/// `cpu_id` is the logic ID of the current CPU, and `arg` is passed from the
/// bootloader (typically the device tree blob address).
///
/// In multi-core environment, this function is called on the primary core, and
/// secondary cores call [`rust_main_secondary`].
#[cfg_attr(not(test), axplat::main)]
pub fn rust_main(cpu_id: usize, arg: usize) -> ! {
    unsafe { axhal::mem::clear_bss() };
    axhal::percpu::init_primary(cpu_id);
    axhal::init_early(cpu_id, arg);
    PANIC_HALT.store(usize::from(panic_halt_requested(axhal::boot::command_line_value("panic"))), Ordering::Relaxed);
    boot_progress::init();
    boot_progress::cpu_phase(cpu_id,1);
    // The bootloader's `loglevel=` wins over the compile-time default.  On a
    // netbooted, serial-less machine the alternative to a boot parameter is
    // rebuilding and re-transferring the whole kernel image to change one
    // filter, and the setting most often needed is the one that makes the
    // console readable enough to diagnose the boot in the first place.
    //
    // `loglevel=` carries two grammars, told apart by type.  An integer is the
    // console level Linux's parameter of that name sets, and `klog::init`
    // applies it; anything else is this kernel's capture filter, which is what
    // `AX_LOG` also spells.  A filter's default level is never a number, so no
    // reading is ambiguous.
    let log_level = axhal::boot::command_line_value("loglevel")
        .filter(|value| value.parse::<u8>().is_err())
        .or(option_env!("AX_LOG"))
        .unwrap_or("info");
    let show_banner = build_flag_enabled(option_env!("AX_START_BANNER"));
    let enable_backtrace = build_flag_enabled(option_env!("AX_BACKTRACE"));

    klog::init(log_level);

    // The screen goes up before anything which can fail.  The boot page table
    // `multiboot.S` installed is still live here, and it is the only mapping
    // available until `axmm::init_memory_management` builds the kernel page
    // table, so this is the earliest point at which a machine whose only output
    // is the display can report a bring-up failure at all.
    early_screen_claim();
    early_screen_milestone("runtime entry");

    if show_banner {
        klog::diagnostic(format_args!("{}", LOGO));
        klog::diagnostic(format_args!(
            indoc::indoc! {"
                arch = {}
                platform = {}
                target = {}
                build_mode = {}
                capture_level = {}
                console_loglevel = {}
                backtrace = {}
                smp = {}
            "},
            axconfig::ARCH,
            axconfig::PLATFORM,
            option_env!("AX_TARGET").unwrap_or(""),
            option_env!("AX_MODE").unwrap_or(""),
            log_level,
            // Both axes, because both can be set from the command line and a
            // reader diagnosing a silent boot needs to know which one they are
            // looking at.
            klog::console_loglevel(),
            enable_backtrace,
            axhal::cpu_num()
        ));
    }

    #[cfg(feature = "rtc")]
    if show_banner {
        klog::diagnostic(format_args!(
            "Boot at {}\n",
            chrono::DateTime::from_timestamp_nanos(axhal::time::wall_time_nanos() as _),
        ));
    }

    info!("Logging is enabled.");
    info!("Primary CPU {cpu_id} started, arg = {arg:#x}.");

    info!("Found physcial memory regions:");
    for r in axhal::mem::memory_regions() {
        info!(
            "  [{:x?}, {:x?}) {} ({:?})",
            r.paddr,
            r.paddr + r.size,
            r.name,
            r.flags
        );
    }

    // The firmware framebuffer verdict belongs in the kernel log, not only in
    // the platform's diagnostic UART output.  On a machine with no serial port
    // the screen is the only channel left, and the screen is exactly what is
    // missing when this verdict is a rejection; a log record is what a
    // framebuffer console mirrors to it.  Emitted here, on the boot path,
    // because nothing on the console write path may itself log.
    match (
        axhal::boot::framebuffer(),
        axhal::boot::framebuffer_rejection(),
    ) {
        (Some(framebuffer), _) => info!(
            "boot framebuffer: accepted addr={:#x} {}x{} bpp={} pitch={}",
            framebuffer.address,
            framebuffer.width,
            framebuffer.height,
            framebuffer.bpp,
            framebuffer.pitch,
        ),
        (None, Some(reason)) => warn!("boot framebuffer: declined: {reason}"),
        (None, None) if axhal::boot::framebuffer_offered() => {
            warn!("boot framebuffer: declined for an unrecorded reason")
        }
        (None, None) => debug!("boot framebuffer: none offered by the bootloader"),
    }

    #[cfg(feature = "alloc")]
    early_screen_milestone("heap allocator");
    #[cfg(feature = "alloc")]
    init_allocator();

    if enable_backtrace {
        use core::ops::Range;

        unsafe extern "C" {
            safe static _stext: [u8; 0];
            safe static _etext: [u8; 0];
            safe static _edata: [u8; 0];
        }

        axbacktrace::init(
            Range {
                start: _stext.as_ptr() as usize,
                end: _etext.as_ptr() as usize,
            },
            Range {
                start: _edata.as_ptr() as usize,
                end: usize::MAX,
            },
        );
    }

    let (kernel_space_start, kernel_space_size) = axhal::mem::kernel_aspace();

    debug!(
        "kernel aspace: [{:#x?}, {:#x?})",
        kernel_space_start,
        kernel_space_start + kernel_space_size,
    );

    #[cfg(feature = "paging")]
    {
        early_screen_milestone("memory management");
        // The boot page table's linear map is about to be replaced by the
        // kernel page table, which does not cover the aperture until `iomap`
        // adds it.  Freezing first is what keeps a panic in between from
        // writing through a mapping the CPU no longer has.
        early_screen_freeze();
        axmm::init_memory_management();
        early_screen_rebind();
    }

    early_screen_milestone("platform devices");
    info!("Initialize platform devices...");
    axhal::init_later(cpu_id, arg);

    #[cfg(feature = "multitask")]
    early_screen_milestone("scheduler");
    #[cfg(feature = "multitask")]
    if let Err(error) = axtask::init_scheduler() {
        klog::fatal(format_args!("Primary task scheduler initialization failed: {error:?}"));
    }

    // Establish the BSP's blocking runtime before firmware and PCI probing.
    // AP schedulers retain their established post-device startup boundary.
    #[cfg(feature = "irq")]
    init_interrupt();
    ctor_bare::call_ctors();
    #[cfg(feature = "irq")]
    axhal::asm::enable_irqs();
    #[cfg(feature = "platform-services")]
    crate_interface::call_interface!(PlatformServices::before_pci_probe);
    #[cfg(feature = "axdriver")]
    init_device_subsystems();

    #[cfg(feature = "smp")]
    early_screen_milestone("secondary CPU bring-up");
    #[cfg(feature = "smp")]
    self::mp::start_secondary_cpus(cpu_id);

    #[cfg(all(feature = "tls", not(feature = "multitask")))]
    {
        debug!("Initialize thread local storage...");
        init_tls();
    }

    boot_progress::cpu_phase(cpu_id,6);
    info!("Primary CPU {cpu_id} init OK.");
    INITED_CPUS.fetch_add(1, Ordering::Release);

    boot_progress::trace_enter("axruntime:ap_barrier");
    if boot_progress::boot_trace_enabled() {
        let deadline = axhal::time::monotonic_time() + core::time::Duration::from_secs(2);
        while !is_init_ok() {
            if axhal::time::monotonic_time() >= deadline {
                let cpu = axhal::percpu::this_cpu_id();
                let total = axhal::cpu_num();
                let ack = INITED_CPUS.load(Ordering::Acquire);
                let expected_mask = if total >= usize::BITS as usize {
                    !0usize
                } else {
                    (1usize << total) - 1
                };
                panic!(
                    "cross-CPU AP barrier timed out on CPU {cpu}: expected mask {expected_mask:#x} ({total} CPUs), acknowledged {ack}"
                );
            }
            core::hint::spin_loop();
        }
    } else {
        while !is_init_ok() {
            core::hint::spin_loop();
        }
    }
    boot_progress::trace_exit("axruntime:ap_barrier");

    // Spawning allocates task state and may trigger cross-CPU TLB work.  All
    // secondary CPUs must pass their initialization barrier before the input
    // reconciliation worker can submit that work.
    #[cfg(all(feature = "input", feature = "multitask", feature = "irq"))]
    {
        boot_progress::trace_enter("axruntime:start_input_reconcile");
        start_input_reconcile_worker();
        boot_progress::trace_exit("axruntime:start_input_reconcile");
    }

    // Everything before `main` is now done, including every step which could
    // have stopped the machine without a console to say so.  From here the
    // kernel's own device filesystem, and with it the framebuffer console,
    // takes the screen over.
    boot_progress::cpu_phase(cpu_id,7);
    early_screen_milestone("kernel main");
    unsafe { main() };

    #[cfg(feature = "multitask")]
    axtask::exit(0);
    #[cfg(not(feature = "multitask"))]
    {
        debug!("main task exited: exit_code={}", 0);
        axhal::power::system_off();
    }
}

/// Reconcile input transports that have an explicit safe hotplug lifecycle.
#[cfg(feature = "input")]
pub fn reconcile_input_hotplug() {
    axinput::reconcile_devices();
}

/// Starts the existing bounded input hotplug fallback service. A future bus
/// notifier may call [`reconcile_input_hotplug`] immediately; this worker
/// remains the loss-recovery path for missed notifications.
#[cfg(all(feature = "input", feature = "multitask", feature = "irq"))]
fn start_input_reconcile_worker() {
    if INPUT_RECONCILE_WORKER_STARTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    if let Err(error) = axtask::spawn(|| {
        loop {
            reconcile_input_hotplug();
            if axtask::sleep(INPUT_RECONCILE_INTERVAL).is_err() {
                // The worker must remain live if a timer admission is temporarily
                // exhausted. Yielding avoids a tight scan loop and lets the
                // scheduler/timer owners make progress before retrying.
                axtask::yield_now();
            }
        }
    }) {
        INPUT_RECONCILE_WORKER_STARTED.store(false, Ordering::Release);
        warn!("failed to start PCI input reconcile worker: {error:?}");
    }
}

#[cfg(feature = "alloc")]
fn init_allocator() {
    use axhal::mem::{MemRegionFlags, memory_regions, phys_to_virt};

    debug!("Initialize global memory allocator...");
    info!("  use {} allocator.", axalloc::global_allocator().name());

    let mut max_region_size = 0;
    let mut max_region_paddr = 0.into();
    let mut use_next_free = false;

    for r in memory_regions() {
        if r.name == ".bss" {
            use_next_free = true;
        } else if r.flags.contains(MemRegionFlags::FREE) {
            if use_next_free {
                max_region_paddr = r.paddr;
                break;
            } else if r.size > max_region_size {
                max_region_size = r.size;
                max_region_paddr = r.paddr;
            }
        }
    }

    #[cfg(feature = "hv")]
    {
        struct AddrTranslatorImpl;
        impl axalloc::AddrTranslator for AddrTranslatorImpl {
            fn virt_to_phys(&self, va: usize) -> Option<usize> {
                Some(axhal::mem::virt_to_phys(va.into()).as_usize())
            }
        }

        static TRANSLATOR: AddrTranslatorImpl = AddrTranslatorImpl;

        for r in memory_regions() {
            if r.flags.contains(MemRegionFlags::FREE) && r.paddr == max_region_paddr {
                axalloc::global_init(phys_to_virt(r.paddr).as_usize(), r.size, &TRANSLATOR);
                break;
            }
        }
    }

    #[cfg(not(feature = "hv"))]
    {
        for r in memory_regions() {
            if r.flags.contains(MemRegionFlags::FREE) && r.paddr == max_region_paddr {
                axalloc::global_init(phys_to_virt(r.paddr).as_usize(), r.size);
                break;
            }
        }
    }

    for r in memory_regions() {
        if r.flags.contains(MemRegionFlags::FREE) && r.paddr != max_region_paddr {
            // A free region the heap cannot cover is RAM the kernel does not
            // get to use -- not a reason to refuse to boot.  The page
            // allocator's bitmap spans a fixed window anchored at the first
            // free region, so on a machine whose RAM reaches above that window
            // this returns `NoMemory` for the high regions.  That is the
            // expected shape on a box with more RAM than the window covers, and
            // the earlier `.expect()` turned it into a panic during heap setup,
            // before anything existed that could report why: the screen simply
            // stayed dark.
            //
            // Losing the tail of RAM is survivable and greppable; refusing to
            // boot is neither.  The window's size is selected by the
            // `page-alloc-*` feature on the kernel (see `kernel/Cargo.toml`).
            if let Err(error) =
                axalloc::global_add_memory(phys_to_virt(r.paddr).as_usize(), r.size)
            {
                warn!(
                    "heap: free region [PA:{:#x}, PA:{:#x}) of {} MiB is outside the page \
                     allocator's window: {:?}",
                    r.paddr,
                    r.paddr + r.size,
                    r.size / (1024 * 1024),
                    error
                );
            }
        }
    }
}

#[cfg(feature = "irq")]
fn init_interrupt() {
    #[cfg(feature = "ipi")]
    axhal::irq::init_ipi_broker(axhal::cpu_num())
        .unwrap_or_else(|error| panic!("failed to initialize the raw IPI broker: {error:?}"));

    #[cfg(all(feature = "ipi", feature = "multitask"))]
    assert!(
        axhal::irq::register_ipi_reason(
            axhal::irq::IpiReason::CallFunction,
            call_function_ipi_handler,
        ),
        "failed to register the bounded call-function IPI consumer"
    );

    assert!(
        axhal::irq::register_with_context(
            axhal::time::irq_num(),
            timer_irq_context,
            timer_irq_handler,
        ),
        "failed to register the timer IRQ handler"
    );

    // Kick the per-CPU timer chain explicitly instead of depending on platform
    // reset state to generate the first interrupt.
    rearm_timer(axhal::time::monotonic_time_nanos());

    // CPU-local timer registration is complete; enable only after constructors.
}

/// Raw context observer for the timer vector. It intentionally only writes a
/// CPU-local byte: trap observers run before the generic IRQ handler has
/// established its no-preempt guard and must never call scheduler code.
#[cfg(feature = "irq")]
fn timer_irq_context(_vector: usize, frame: &axhal::context::TrapFrame) {
    let from_user = frame.cs & 3 == 3;
    // SAFETY: this timer's trap-entry observer and ordinary handler execute
    // serially on the same CPU with interrupts masked by the architecture.
    unsafe { TIMER_INTERRUPTED_USER.write_current_raw(from_user as u8) };
    boot_progress::sample_stalled_frame(frame.rip, frame.rbp, from_user);
}

/// Ordinary platform timer callback. It retains the established IRQ guard,
/// dispatch and EOI ordering while consuming the precise origin CPL recorded
/// by `timer_irq_context`.
#[cfg(feature = "irq")]
fn timer_irq_handler() {
    let now_ns = axhal::time::monotonic_time_nanos();
    if boot_progress::enabled() { boot_progress::timer(axhal::percpu::this_cpu_id(),now_ns); }
    if boot_progress::boot_trace_enabled() {
        boot_progress::report_stalled_frame();
        boot_progress::heartbeat(now_ns);
    }
    let periodic_due = advance_periodic_deadline(now_ns);
    let early_due = consume_early_deadline(now_ns);

    #[cfg(feature = "preempt-deadline")]
    {
        // SAFETY: the timer callback is non-nested with IRQs masked. Consume
        // the slot before requesting preemption to prevent a second firing.
        let deadline = unsafe { PREEMPT_DEADLINE.current_ref_mut_raw() };
        if deadline.owner != 0
            && deadline.consume_due(now_ns, axtask::current().id().as_u64())
        {
            axtask::request_resched_current();
        }
    }

    #[cfg(not(feature = "multitask"))]
    let _ = (periodic_due, early_due);

    #[cfg(feature = "multitask")]
    if periodic_due {
        // x86 RPL was captured from this IRQ's trap frame before dispatch.
        let interrupted_user = unsafe { TIMER_INTERRUPTED_USER.read_current_raw() } != 0;
        axtask::on_timer_tick(interrupted_user);
    } else if early_due {
        axtask::on_timer_event();
    }

    rearm_timer(axhal::time::monotonic_time_nanos());
}

#[cfg(all(test, feature = "preempt-deadline"))]
mod hard_preempt_deadline_tests {
    #[test]
    fn deadline_is_absolute_owner_specific_and_single_shot() {
        let mut timer = super::PreemptDeadline { at: 5_000, owner: 7 };
        assert!(!timer.consume_due(4_999, 7));
        assert!(timer.consume_due(5_000, 7));
        assert!(!timer.consume_due(8_000, 7));

        let mut timer = super::PreemptDeadline { at: 5_000, owner: 7 };
        assert!(!timer.consume_due(5_000, 8));
        assert!(!timer.consume_due(5_000, 7));
    }
}

#[cfg(all(feature = "tls", not(feature = "multitask")))]
fn init_tls() {
    let main_tls = axhal::tls::TlsArea::alloc();
    unsafe { axhal::asm::write_thread_pointer(main_tls.tls_ptr() as usize) };
    core::mem::forget(main_tls);
}

/// Rootfs-only runtime firmware loader. Small fixed cap; no arbitrary DMA image.
#[cfg(all(feature = "fs-ng", feature = "net-ng"))]
fn read_network_firmware(path: &str) -> Option<alloc::vec::Vec<u8>> {
    read_rootfs_firmware(path, 64 * 1024)
}

/// Shared driver firmware reader installed into `axdriver::prelude::firmware`.
#[cfg(all(feature = "fs-ng", feature = "axdriver"))]
fn read_rootfs_firmware(path: &str, max_len: usize) -> Option<alloc::vec::Vec<u8>> {
    let context = axfs_ng::ROOT_FS_CONTEXT.get()?;
    let file = axfs_ng::OpenOptions::new().read(true).open(context, axfs_ng::FsPath::new(path.as_bytes())).ok()?.into_file().ok()?;
    let mut bytes = alloc::vec::Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let length = file.read_slice(&mut chunk).ok()?;
        if length == 0 { return Some(bytes); }
        if bytes.len().checked_add(length)? > max_len { return None; }
        bytes.try_reserve(length).ok()?;
        bytes.extend_from_slice(&chunk[..length]);
    }
}

/// Firmware/IRQ routing services which must precede the initial PCI probe.
/// Called once after heap, mappings, BSP scheduler and IRQ services; before AP startup.
#[cfg(feature = "platform-services")]
#[crate_interface::def_interface]
pub trait PlatformServices {
    fn before_pci_probe();
}


/// Refresh the screen only for an explicitly requested detailed boot trace.
#[cfg(feature = "axdriver")]
fn device_boot_progress(name: &str) {
    if axhal::boot::command_line_value("boot.progress") != Some("1") {
        return;
    }
    info!("boot-step: {name}");
    #[cfg(all(target_os = "none", not(test)))]
    crate_interface::call_interface!(EarlyScreen::milestone, name);
}

// Keep the large device ownership transfer out of the long-lived boot frame.
#[cfg(feature = "axdriver")]
#[inline(never)]
fn init_device_subsystems() {
        early_screen_milestone("driver init");
        #[allow(unused_variables)]
        let all_devices = axdriver::init_drivers();
        #[allow(unused_mut)]
        let mut all_devices = all_devices;

        #[cfg(feature = "fs-ng")]
        early_screen_milestone("filesystems");
        #[cfg(feature = "fs-ng")]
        axfs_ng::init_filesystems(all_devices.block, device_boot_progress);
        #[cfg(feature = "fs-ng")]
        {
            axdriver::prelude::firmware::set_reader(read_rootfs_firmware);
            device_boot_progress("rootfs: firmware callbacks");
            axdriver::prelude::firmware::run_rootfs_ready(|slot, address| {
                if axhal::boot::command_line_value("boot.progress") == Some("1") {
                    info!("rootfs firmware callback slot={slot} address={address:#x}");
                }
                device_boot_progress("rootfs: firmware callback");
            });
            device_boot_progress("rootfs: firmware callbacks done");
        }
        #[cfg(all(feature = "fs-ng", feature = "net-ng"))]
        for device in all_devices.net.iter_mut() {
            #[allow(unused_imports)]
            use axdriver::prelude::NetDriverOps;
            if let Some(path) = device.firmware_path() {
                device_boot_progress("rootfs: NIC firmware");
                match read_network_firmware(path) {
                    Some(bytes) => match device.load_firmware(&bytes) {
                        Ok(()) => info!("NIC firmware {path}: applied; hardware-unverified"),
                        Err(error) => warn!("\x013NIC firmware {path}: failed {error:?}; MAC may be stopped"),
                    },
                    None => warn!("\x013NIC firmware {path}: unavailable; degraded warm-PXE PHY only"),
                }
            }
        }


        #[cfg(feature = "net-ng")]
        {
            use axdriver::prelude::NetDriverOps;

            let mut network_devices = axdriver::AxDeviceContainer::default();
            let mut wireless_devices = alloc::vec::Vec::new();
            while let Some(device) = all_devices.net.take_one() {
                if device.is_wireless() {
                    wireless_devices.push(device);
                } else {
                    network_devices.push(device);
                }
            }
            device_boot_progress("network: initialize wired devices");
            if let Err(error) = axnet_ng::init_network(network_devices) {
                klog::fatal(format_args!(
                    "Network subsystem initialization failed: {error:?}"
                ));
            }
            for device in wireless_devices {
                device_boot_progress("network: publish wireless device");
                if let Err(error) = axnet_ng::register_wireless_device(device) {
                    warn!("wireless interface publication failed: {error:?}");
                }
            }

            #[cfg(feature = "vsock")]
            axnet_ng::init_vsock(all_devices.vsock);
        }

        #[cfg(feature = "display")]
        {
            device_boot_progress("display: initialize");
            axdisplay::init_display(all_devices.display);
        }

        #[cfg(feature = "input")]
        {
            device_boot_progress("input: initialize");
            axinput::init_input(all_devices.input);
        }

}
