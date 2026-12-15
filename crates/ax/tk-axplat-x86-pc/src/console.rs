//! Uart 16550 serial port.
//!
//! # A legacy UART is not always there, and its absence is not benign
//!
//! This machine's primary console is the 16550 that PC firmware has decoded at
//! 0x3f8 since 1984.  Nothing guarantees that one exists.  The target hardware
//! for this kernel has no physical serial connector. That does not by itself
//! prove that its legacy I/O decoder is absent; presence must be tested.
//!
//! An absent port cannot simply be written to and ignored, because the two
//! ways an undecoded I/O port can answer are both fatal to a driver that
//! assumes a UART:
//!
//! * Reads on an unclaimed port commonly return `0xff`, the floating-bus
//!   value.  `0xff` in the line status register sets *both* "data ready" and
//!   "transmitter empty", so [`getchar`] reports a byte on every call and hands
//!   the line discipline an endless stream of `0xff`.  A console reader never
//!   blocks, and the machine spins consuming its own garbage input.
//! * Reads can instead return `0x00`, which never sets "transmitter empty".
//!   `uart_16550`'s send path retries until that bit is set, so the very first
//!   byte of kernel output hangs the machine before any console exists to say
//!   so -- including the framebuffer console that was supposed to be the
//!   fallback.
//!
//! Neither is fixed by checking the status register, because the status
//! register is the thing that is lying.  The port is therefore *probed* before
//! it is used, using the 16550's scratch register: a real UART preserves a byte
//! written to it. Scratch alone was insufficient on the reported N305 boot:
//! LSR/IIR sanity and two distinct modem-loopback signatures are also required.
//! No probe injects received data or filters NUL. Every access to 0x3f8 in this
//! module is gated on the answer, so a machine without a UART writes to no
//! port, reads from no port, and registers no interrupt for one.
//!
//! The probe is the same test every serial endpoint in this module uses -- the
//! console at 0x3f8 and whichever port carries the log stream -- so it has one
//! implementation and as many callers as the machine has UARTs.

use axplat::console::ConsoleIf;
use kspin::SpinNoIrq;
use uart_16550::SerialPort;

const COM1_BASE: u16 = 0x3f8;
const COM1_IRQ_VECTOR: usize = 0x24;

static COM1: SpinNoIrq<SerialPort> = unsafe { SpinNoIrq::new(SerialPort::new(COM1_BASE)) };

/// Whether [`COM1_BASE`] answered as a 16550 during [`init`].
///
/// Deliberately `false` until the probe says otherwise.  The first console
/// output in the kernel happens after the platform's early initialization
/// calls [`init`] (see `axruntime::rust_main`, which reaches `init_early`
/// before its first log record), so nothing is lost by starting pessimistic --
/// and starting optimistic would mean touching an unprobed port, which is the
/// hang this module exists to avoid.
#[cfg(target_os = "none")]
static COM1_PRESENT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Whether a 16550 was found at the console's I/O base.
pub fn available() -> bool {
    #[cfg(target_os = "none")]
    {
        COM1_PRESENT.load(core::sync::atomic::Ordering::Acquire)
    }
    #[cfg(not(target_os = "none"))]
    {
        false
    }
}

/// Writes a byte to the console, or drops it if the machine has no UART.
pub fn putchar(c: u8) {
    if !available() {
        return;
    }
    COM1.lock().send(c)
}

/// TTY output has already passed through termios. Do not expand LF or erase
/// bytes again (SerialPort::send would expand both LF and backspace).
///
/// One call is one uninterrupted transmission: the port lock is held across
/// the whole slice.  Taking it per byte would let a concurrent writer -- the
/// line discipline echoing typed input, a second terminal endpoint, or another
/// process' `write` -- interleave its bytes inside this one, which no reader
/// of the serial line can undo.
pub fn write_tty_bytes(bytes: &[u8]) {
    if !available() { return; }
    write_locked(&COM1, bytes, |port, byte| port.send_raw(byte));
}

/// Sends one slice while holding `port`'s lock exactly once.
///
/// The lock *scope* is the invariant this function exists to state, and the
/// reason it is a function rather than a loop inside [`write_tty_bytes`]: a
/// host has no I/O ports to write to, so the only way to test that a slice
/// cannot be cut in half by another writer is to hand the same scope a port
/// that records what it was asked to send.
fn write_locked<P>(port: &SpinNoIrq<P>, bytes: &[u8], mut send: impl FnMut(&mut P, u8)) {
    let mut port = port.lock();
    for &byte in bytes {
        send(&mut port, byte);
    }
}

/// Reads a byte from the console.
///
/// Returns [`None`] when no input is available *and* when there is no UART to
/// read from: a machine with no console hardware must not report input it does
/// not have.
pub fn getchar() -> Option<u8> {
    if !available() {
        return None;
    }
    COM1.lock().try_receive().ok()
}

/// Brings up both serial endpoints: the interactive console and the log sink.
pub fn init() {
    let present = probe_uart(COM1_BASE);
    // The probe already left the port at 115200 8-N-1 with its FIFOs
    // cleared, `IER` zero and `MCR`.OUT2 low.  Calling
    // [`uart_16550::SerialPort::init`] on top of that rewrites the divisor
    // to 38400, sets `IER` to "data ready" and raises `MCR`.OUT2, so the
    // line the operator is watching at 115200 turns to garbage *and* the
    // port starts asserting its interrupt line before `init_interrupt` has
    // installed the vector 0x24 handler -- one typed key during early boot
    // is then an interrupt with nobody serving it.  The probe's answer is
    // the configuration, so nothing reprograms the port here; the receive
    // interrupt is turned on later by [`enable_receive_interrupt`].
    #[cfg(target_os = "none")]
    COM1_PRESENT.store(present, core::sync::atomic::Ordering::Release);
    #[cfg(not(target_os = "none"))]
    let _ = present;
    init_diagnostic();
}

/// Lets COM1 raise its receive interrupt.
///
/// The probe leaves `IER` zero and `MCR`.OUT2 low, so without this the UART
/// never interrupts and a console reader waiting on [`ConsoleIf::irq_num`]
/// sleeps forever: typed input is never echoed or delivered.  It runs once
/// the IOAPIC has masked every pin, and pin 4 stays masked until the console
/// registers its handler, so an early keystroke still reaches no vector
/// before one exists.
#[cfg(all(target_os = "none", feature = "irq"))]
pub(crate) fn enable_receive_interrupt() {
    if !available() {
        return;
    }
    // Held so the register writes cannot interleave with a transmit.
    let _port = COM1.lock();
    unsafe {
        x86::io::outb(COM1_BASE + 1, 0x01); // IER: received data available.
        x86::io::outb(COM1_BASE + 4, 0x0b); // MCR: DTR | RTS | OUT2.
    }
}

/// The byte-level port access [`probe_facts`] needs.
///
/// A trait rather than direct `inb`/`outb` calls so the decision the probe
/// makes -- present or absent -- can be tested on a host with no I/O ports at
/// all, and so each way firmware can fail to have a UART has a test naming
/// which way it was rejected.
#[cfg(any(target_os = "none", test))]
trait PortIo {
    /// # Safety
    ///
    /// Performs a real port read on the target; the caller must know the port
    /// belongs to a device it may touch.
    unsafe fn read(&mut self, port: u16) -> u8;
    /// # Safety
    ///
    /// Performs a real port write on the target; see [`PortIo::read`].
    unsafe fn write(&mut self, port: u16, value: u8);
}

#[cfg(target_os = "none")]
struct HardwarePorts;

#[cfg(target_os = "none")]
impl PortIo for HardwarePorts {
    unsafe fn read(&mut self, port: u16) -> u8 {
        unsafe { x86::io::inb(port) }
    }

    unsafe fn write(&mut self, port: u16, value: u8) {
        unsafe { x86::io::outb(port, value) }
    }
}

/// Probe facts are scalar and retained for the quiet-visible late boot report.
#[cfg(any(target_os = "none", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProbeFacts {
    reason: u8,
    lsr: u8,
    iir: u8,
    loop_a: u8,
    loop_b: u8,
}
#[cfg(any(target_os = "none", test))]
impl ProbeFacts {
    fn present(self) -> bool {
        self.reason == 1
    }
    fn packed(self) -> u64 {
        u64::from(self.reason)
            | u64::from(self.lsr) << 8
            | u64::from(self.iir) << 16
            | u64::from(self.loop_a) << 24
            | u64::from(self.loop_b) << 32
    }
    fn unpack(value: u64) -> Self {
        Self {
            reason: value as u8,
            lsr: (value >> 8) as u8,
            iir: (value >> 16) as u8,
            loop_a: (value >> 24) as u8,
            loop_b: (value >> 32) as u8,
        }
    }
    fn name(self) -> &'static str {
        match self.reason {
            1 => "present",
            2 => "floating-LSR",
            3 => "scratch",
            4 => "invalid-LSR",
            5 => "invalid-IIR",
            6 => "loopback-mismatch",
            _ => "not-probed",
        }
    }
}
#[cfg(target_os = "none")]
static COM1_PROBE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Original bounded 8250-family autoconfiguration subset. Register/behavior
/// reference: Linux 7.2.3 8250_port.c autoconfig; not translated source.
/// Modem loopback is tested without sending a byte into the receiver.
#[cfg(any(target_os = "none", test))]
fn probe_facts(io: &mut impl PortIo, base: u16) -> ProbeFacts {
    let mut facts = ProbeFacts {
        reason: 0,
        lsr: 0,
        iir: 0,
        loop_a: 0,
        loop_b: 0,
    };
    // SAFETY: caller admits only the standard legacy UART windows; all
    // transactions are finite, with IRQ output disabled before classification.
    unsafe {
        io.write(base + 3, 0x03);
        io.write(base + 1, 0);
        facts.lsr = io.read(base + 5);
        if facts.lsr == 0xff {
            facts.reason = 2;
            return facts;
        }
        let scratch = io.read(base + 7);
        io.write(base + 7, 0x5a);
        let first = io.read(base + 7);
        io.write(base + 7, 0xa5);
        let second = io.read(base + 7);
        io.write(base + 7, scratch);
        if first != 0x5a || second != 0xa5 {
            facts.reason = 3;
            return facts;
        }
        // Clear firmware's FIFO before testing THRE: a genuine UART may still
        // be sending GRUB's last bytes. There is no unbounded ready loop.
        io.write(base + 2, 0xc7);
        facts.lsr = io.read(base + 5);
        // A zero register after clearing the FIFO is not a permanently busy
        // UART. Receive/error bits are not a reason to filter genuine NUL.
        if facts.lsr & 0x20 == 0 {
            facts.reason = 4;
            return facts;
        }
        facts.iir = io.read(base + 2);
        if facts.iir & 0x3f != 1 || !matches!(facts.iir & 0xc0, 0 | 0xc0) {
            facts.reason = 5;
            return facts;
        }
        let modem = io.read(base + 4);
        io.write(base + 4, 0x1a); // loopback, RTS/OUT2 -> CTS/DCD
        facts.loop_a = io.read(base + 6) & 0xf0;
        io.write(base + 4, 0x15); // loopback, DTR/OUT1 -> DSR/RI
        facts.loop_b = io.read(base + 6) & 0xf0;
        // No rejected probe leaves loopback or external IRQ output enabled.
        io.write(base + 4, modem & !0x18);
        if facts.loop_a != 0x90 || facts.loop_b != 0x60 {
            facts.reason = 6;
            return facts;
        }
        io.write(base + 3, 0x80);
        io.write(base, 1);
        io.write(base + 1, 0);
        io.write(base + 3, 0x03);
        io.write(base + 2, 0xc7);
        io.write(base + 4, 0x03);
        io.write(base + 1, 0);
        facts.reason = 1;
        facts
    }
}
#[cfg(test)]
fn probe_uart_with(io: &mut impl PortIo, base: u16) -> bool {
    probe_facts(io, base).present()
}
fn probe_uart(base: u16) -> bool {
    #[cfg(target_os = "none")]
    {
        let facts = probe_facts(&mut HardwarePorts, base);
        if base == COM1_BASE {
            COM1_PROBE.store(facts.packed(), core::sync::atomic::Ordering::Release);
        }
        facts.present()
    }
    #[cfg(not(target_os = "none"))]
    {
        let _ = base;
        false
    }
}
/// Report actual probe evidence before any receive interrupt is enabled.
pub(crate) fn report_uart() {
    #[cfg(target_os = "none")]
    {
        let facts = ProbeFacts::unpack(COM1_PROBE.load(core::sync::atomic::Ordering::Acquire));
        if facts.present() {
            info!(
                "uart-console: port={:#x} probe={} LSR={:#04x} IIR={:#04x} loop={:#04x}/{:#04x}; \
                 VT receive admitted",
                COM1_BASE,
                facts.name(),
                facts.lsr,
                facts.iir,
                facts.loop_a,
                facts.loop_b
            );
        } else {
            warn!(
                "\x013uart-console: port={:#x} probe={} LSR={:#04x} IIR={:#04x} \
                 loop={:#04x}/{:#04x}; UART/IRQ/VT receive disabled, not filtering NUL (N305 \
                 detection not hardware-validated)",
                COM1_BASE,
                facts.name(),
                facts.lsr,
                facts.iir,
                facts.loop_a,
                facts.loop_b
            );
        }
    }
}

struct ConsoleIfImpl;

#[cfg_attr(target_os = "none", impl_plat_interface)]
impl ConsoleIf for ConsoleIfImpl {
    /// Writes given bytes to the console.
    fn write_bytes(bytes: &[u8]) {
        for c in bytes {
            putchar(*c);
        }
    }

    /// Reads bytes from the console into the given mutable slice.
    ///
    /// Returns the number of bytes read.
    fn read_bytes(bytes: &mut [u8]) -> usize {
        let mut read_len = 0;
        while read_len < bytes.len() {
            if let Some(c) = getchar() {
                bytes[read_len] = c;
            } else {
                break;
            }
            read_len += 1;
        }
        read_len
    }

    /// Returns the IRQ number for the console input interrupt.
    ///
    /// Returns `None` if input interrupt is not supported.
    #[cfg(feature = "irq")]
    fn irq_num() -> Option<usize> {
        // Registering an interrupt for a UART that is not there would wake
        // console readers on a spurious line and, worse, invite them to read
        // the floating bus.  No port, no interrupt: callers fall back to
        // on-demand reads, which a machine with no console hardware answers
        // with "no input", forever.
        available().then_some(COM1_IRQ_VECTOR)
    }
}

// The log sink is a *discovered* port, not a constant.  No receive interrupt or
// console interface is installed for it.  When the sink is not COM1 the lock is
// independent of the console; when it is COM1, the console's own port lock is
// taken so the two streams cannot interleave on one wire.
#[cfg(target_os = "none")]
static DIAGNOSTIC: SpinNoIrq<()> = SpinNoIrq::new(());
#[cfg(target_os = "none")]
const DIAGNOSTIC_POLL_BUDGET: usize = 1_000_000;

/// Where the log stream goes, as decided once by [`init_diagnostic`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg(any(target_os = "none", test))]
enum Sink {
    /// Nothing on this machine answered as a 16550.
    Absent,
    /// A UART at this base that no other console path touches.
    Exclusive(u16),
    /// COM1, shared with the interactive console through the console's lock.
    Console,
}

#[cfg(target_os = "none")]
static DIAGNOSTIC_KIND: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
#[cfg(target_os = "none")]
static DIAGNOSTIC_PORT: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(0);

#[cfg(target_os = "none")]
fn sink() -> Sink {
    use core::sync::atomic::Ordering::Relaxed;
    match DIAGNOSTIC_KIND.load(Relaxed) {
        1 => Sink::Exclusive(DIAGNOSTIC_PORT.load(Relaxed)),
        2 => Sink::Console,
        _ => Sink::Absent,
    }
}

#[cfg(target_os = "none")]
fn store_sink(selected: Sink) {
    let (kind, base) = match selected {
        Sink::Absent => (0, 0),
        Sink::Exclusive(base) => (1, base),
        Sink::Console => (2, COM1_BASE),
    };
    DIAGNOSTIC_PORT.store(base, core::sync::atomic::Ordering::Relaxed);
    DIAGNOSTIC_KIND.store(kind, core::sync::atomic::Ordering::Release);
}

/// The UART bases tried for the log stream, in order.
///
/// COM2 first because it is the port this kernel has always used for
/// diagnostics, so an operator with both ports wired keeps the separation
/// between a login shell and the log stream.  COM3 and COM4 follow because they
/// are the only other bases ISA decodes, and a board that populated a UART
/// there rather than at COM1 or COM2 is a board whose log would otherwise be
/// lost for the address of a register block.
///
/// COM1 is deliberately *not* in this list: it is claimed last, in
/// [`select_sink`], and only as the shared [`Sink::Console`], because a console
/// the log stream fights with for the same wire is worse than no log stream.
#[cfg(any(target_os = "none", test))]
const DIAGNOSTIC_CANDIDATES: [u16; 3] = [0x2f8, 0x3e8, 0x2e8];

/// Decides the log sink from what the machine answered.
///
/// `probe` is injected because which port wins when several exist is a policy
/// decision rather than a hardware fact, and a host with no I/O ports is the
/// only place that decision can be tested.
#[cfg(any(target_os = "none", test))]
fn select_sink(com1_present: bool, mut probe: impl FnMut(u16) -> bool) -> Sink {
    for &base in &DIAGNOSTIC_CANDIDATES {
        if probe(base) {
            return Sink::Exclusive(base);
        }
    }
    // A machine with one UART means its operator reads the log there.  This is
    // the common case: COM2 has not been on a mainstream PC motherboard for
    // two decades, so a kernel that only ever drains its log ring to 0x2f8
    // keeps the boot story to itself on almost every machine it runs on.
    if com1_present {
        return Sink::Console;
    }
    Sink::Absent
}

fn init_diagnostic() {
    #[cfg(target_os = "none")]
    {
        if let Some(_guard) = DIAGNOSTIC.try_lock() {
            // COM1's presence is not re-probed: `init` above already answered
            // for it, and a second scratch-register write to the console port
            // would be a second chance to disturb whatever the firmware left
            // there.
            store_sink(select_sink(available(), |base| {
                probe_facts(&mut HardwarePorts, base).present()
            }));
        }
    }
}

#[cfg(any(target_os = "none", test))]
fn wait_bounded(budget: &mut usize, mut ready: impl FnMut() -> bool) -> bool {
    while *budget != 0 {
        *budget -= 1;
        if ready() {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

#[cfg(any(target_os = "none", test))]
fn write_bounded(
    bytes: &[u8],
    budget: &mut usize,
    mut ready: impl FnMut() -> bool,
    mut send: impl FnMut(u8),
) -> usize {
    let mut written = 0;
    for &byte in bytes {
        if !wait_bounded(budget, &mut ready) {
            break;
        }
        send(byte);
        written += 1;
    }
    written
}

/// Gives accepted diagnostic bytes a bounded chance to leave the UART before
/// power-off. TEMT includes the shift register; THRE alone is insufficient.
pub(crate) fn flush_diagnostic() {
    #[cfg(target_os = "none")]
    with_sink(|base| {
        let mut budget = DIAGNOSTIC_POLL_BUDGET;
        let _ = wait_bounded(&mut budget, || {
            let status = unsafe { x86::io::inb(base + 5) };
            status != 0xff && status & 0x40 != 0
        });
    });
}

/// Polls `base`'s transmitter-holding-empty flag and emits one byte.
#[cfg(target_os = "none")]
fn write_diagnostic(base: u16, bytes: &[u8], budget: &mut usize) -> usize {
    write_bounded(
        bytes,
        budget,
        || {
            let status = unsafe { x86::io::inb(base + 5) };
            status != 0xff && status & 0x20 != 0
        },
        |byte| unsafe { x86::io::outb(base, byte) },
    )
}

/// Runs `body` with the log sink's port held for the duration, if it can be
/// taken without waiting, and reports whether it ran.
///
/// The lock chosen depends on which sink [`init_diagnostic`] settled on: the
/// diagnostics-only one for an exclusive port, and COM1's own port lock when the
/// log shares the console.  Nothing here ever blocks -- a sink that is busy is
/// skipped, because the log ring keeps the record for the next attempt, and a
/// panic that arrived while some other path already owned the port must not
/// spin on it forever.
#[cfg(target_os = "none")]
fn with_sink<T>(body: impl FnOnce(u16) -> T) -> Option<T> {
    match sink() {
        Sink::Absent => None,
        Sink::Exclusive(base) => DIAGNOSTIC.try_lock().map(|_guard| body(base)),
        // The guard is dropped rather than used: raw register access keeps the
        // polling bounded below, which `uart_16550`'s send path does not.
        Sink::Console => COM1.try_lock().map(|_guard| body(COM1_BASE)),
    }
}

/// Whether early initialization found a UART for the log stream. This
/// read-only snapshot never touches hardware or waits for the transmit lock.
pub fn diagnostic_available() -> bool {
    #[cfg(target_os = "none")]
    {
        !matches!(sink(), Sink::Absent)
    }
    #[cfg(not(target_os = "none"))]
    {
        false
    }
}

/// Attempts raw diagnostic output without waiting for a lock or UART capacity.
/// Returns the consumed prefix length; callers retain the remaining bytes.
pub fn try_write_diagnostic_bytes(bytes: &[u8]) -> usize {
    #[cfg(target_os = "none")]
    if let Some(written) = with_sink(|base| {
        let mut written = 0;
        for byte in bytes {
            if write_diagnostic(base, core::slice::from_ref(byte), &mut 1) == 0 {
                break;
            }
            written += 1;
        }
        written
    }) {
        return written;
    }
    let _ = bytes;
    0
}

/// Allocation-free early/panic diagnostics. Drops output if the port lock is
/// busy and stops after a finite polling budget, even when hardware disappears.
/// Host builds deliberately do not access I/O ports or format arguments.
pub fn emergency_diagnostic_print(args: core::fmt::Arguments<'_>) {
    #[cfg(target_os = "none")]
    let _ = try_print(args);
    let _ = args;
}

/// APs report concurrently. Unlike panic output, a boot record can wait
/// briefly for the port. Never repeat a partial transmission.
pub(crate) fn boot_diagnostic_print(args: core::fmt::Arguments<'_>) {
    #[cfg(target_os = "none")]
    if diagnostic_available() {
        let mut budget = DIAGNOSTIC_POLL_BUDGET;
        wait_bounded(&mut budget, || try_print(args));
    }
    let _ = args;
}

#[cfg(target_os = "none")]
fn try_print(args: core::fmt::Arguments<'_>) -> bool {
    struct Writer<'a> {
        base: u16,
        budget: &'a mut usize,
    }
    impl core::fmt::Write for Writer<'_> {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            if write_diagnostic(self.base, text.as_bytes(), self.budget) == text.len() {
                Ok(())
            } else {
                Err(core::fmt::Error)
            }
        }
    }
    use core::fmt::Write;
    with_sink(|base| {
        let mut budget = DIAGNOSTIC_POLL_BUDGET;
        let _ = Writer { base, budget: &mut budget }.write_fmt(args);
    })
    .is_some()
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;

    /// A machine that answers on COM2 keeps the log off the console wire.
    #[test]
    fn an_exclusive_diagnostic_uart_wins_over_the_console() {
        let sink = select_sink(true, |base| base == 0x2f8);
        assert_eq!(sink, Sink::Exclusive(0x2f8));
    }

    /// Every candidate gets its turn, so a board whose only spare UART sits at
    /// the COM3 or COM4 address still has a log sink.
    #[test]
    fn the_other_decoded_uart_bases_are_tried() {
        for base in DIAGNOSTIC_CANDIDATES {
            assert_eq!(
                select_sink(true, |candidate| candidate == base),
                Sink::Exclusive(base)
            );
        }
    }

    /// A single-UART machine is the ordinary modern PC, and it is the case that
    /// used to lose the whole log stream: the ring drained to a port number no
    /// one had wired.
    #[test]
    fn a_machine_with_only_a_console_uart_still_has_a_log() {
        assert_eq!(select_sink(true, |_| false), Sink::Console);
    }

    #[test]
    fn no_uart_anywhere_leaves_the_sink_absent() {
        assert_eq!(select_sink(false, |_| false), Sink::Absent);
    }

    /// COM1 is never selected as an *exclusive* port, whatever the candidate
    /// list says, because that would let the log stream drive the console port
    /// while holding a lock the console writes do not take.
    #[test]
    fn the_console_port_is_never_claimed_exclusively() {
        assert_eq!(
            select_sink(false, |base| base == COM1_BASE),
            Sink::Absent
        );
        assert_eq!(
            select_sink(true, |base| base == COM1_BASE),
            Sink::Console
        );
    }

    #[test]
    fn terminal_flush_stops_when_transmitter_becomes_empty() {
        let mut budget = 7;
        let mut checks = 0;
        assert!(wait_bounded(&mut budget, || {
            checks += 1;
            checks == 3
        }));
        assert_eq!(checks, 3);
        assert_eq!(budget, 4);
    }

    #[test]
    fn stalled_terminal_flush_exhausts_shared_budget() {
        let mut budget = 7;
        let mut checks = 0;
        assert!(!wait_bounded(&mut budget, || {
            checks += 1;
            false
        }));
        assert_eq!(checks, 7);
        assert_eq!(budget, 0);
    }

    #[test]
    fn stalled_uart_exhausts_shared_budget() {
        let mut budget = 7;
        let mut checks = 0;
        assert_eq!(
            write_bounded(
                b"abc",
                &mut budget,
                || {
                    checks += 1;
                    false
                },
                |_| panic!("busy UART")
            ),
            0
        );
        assert_eq!(checks, 7);
        assert_eq!(budget, 0);
    }

    #[test]
    fn partial_write_reports_exact_prefix() {
        let mut budget = 3;
        let mut sent = std::vec::Vec::new();
        assert_eq!(
            write_bounded(b"abcd", &mut budget, || true, |b| sent.push(b)),
            3
        );
        assert_eq!(sent, b"abc");
    }

    #[test]
    fn host_diagnostics_do_not_access_ports() {
        assert!(!diagnostic_available());
        assert_eq!(try_write_diagnostic_bytes(b"host"), 0);
        emergency_diagnostic_print(format_args!("host {}", 42));
        flush_diagnostic();
    }

    #[test]
    fn the_host_console_never_reports_hardware_it_does_not_have() {
        // The host has no 0x3f8 to read and no privilege to read one with, so
        // these must be the answers that touch nothing.
        assert!(!available());
        assert_eq!(getchar(), None);
        putchar(b'x');
    }

    /// The two flags the raced writers use to find each other.
    #[derive(Clone)]
    struct Rendezvous {
        entered: std::sync::Arc<std::sync::atomic::AtomicBool>,
        joined: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Rendezvous {
        fn new() -> Self {
            Self {
                entered: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                joined: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            }
        }

        /// Announces that this writer is inside its slice, then waits a
        /// bounded time for the other writer to join it there.  Whether the
        /// other writer can get in is decided by the lock scope the slice
        /// holds *at this moment* -- which is what these tests observe.
        fn announce(&self) {
            use std::sync::atomic::Ordering;

            self.entered.store(true, Ordering::SeqCst);
            let deadline = std::time::Instant::now() + JOIN_BUDGET;
            while !self.joined.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                std::thread::yield_now();
            }
        }

        fn join(&self) {
            self.joined
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// How long the announcing writer waits for the joining one.  Long enough
    /// that a slice holding the lock keeps the other writer out for the whole
    /// wait, short enough not to slow the suite down.
    const JOIN_BUDGET: core::time::Duration = core::time::Duration::from_millis(50);

    /// Bytes each raced writer sends.  Long enough that a slice which takes
    /// the lock per byte cannot win every lock it needs back before the other
    /// writer wins one, so the detector does not depend on one lucky schedule.
    const SLICE: usize = 4096;

    /// A port that records what it was asked to send.
    struct RacingPort {
        log: std::sync::Mutex<std::vec::Vec<u8>>,
    }

    impl RacingPort {
        fn new() -> Self {
            Self {
                log: std::sync::Mutex::new(std::vec::Vec::new()),
            }
        }

        fn send(&mut self, byte: u8) {
            self.log.lock().unwrap().push(byte);
        }
    }

    /// Runs one two-writer race through `send_slice` and returns the bytes the
    /// port recorded, in the order it recorded them.
    ///
    /// The second writer starts only once the first one is inside its slice,
    /// so what is raced is the two slices and not the two thread spawns.  Both
    /// writers spin on the port lock while they are kept out, so a slice that
    /// releases the lock between bytes hands it to the other writer.
    fn race(
        send_slice: impl Fn(&SpinNoIrq<RacingPort>, &Rendezvous, &[u8], bool) + Sync,
    ) -> std::vec::Vec<u8> {
        let rendezvous = Rendezvous::new();
        let port = SpinNoIrq::new(RacingPort::new());
        let second = [b'b'; SLICE];
        std::thread::scope(|scope| {
            let port = &port;
            let sender = &send_slice;
            let entering = rendezvous.clone();
            let first = [b'a'; SLICE];
            let first_writer = scope.spawn(move || sender(port, &entering, &first, true));
            while !rendezvous.entered.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::yield_now();
            }
            sender(port, &rendezvous, &second, false);
            first_writer.join().unwrap();
        });
        port.lock().log.lock().unwrap().clone()
    }

    /// Whether the recorded bytes are one writer's whole slice followed by the
    /// other's, which is what a reader of the serial line needs to see.
    fn is_one_slice_then_the_other(recorded: &[u8]) -> bool {
        recorded.len() == 2 * SLICE
            && (recorded[..SLICE].iter().all(|&byte| byte == b'a')
                || recorded[..SLICE].iter().all(|&byte| byte == b'b'))
    }

    /// The console's port lock is only a lock with `kspin/smp`: without that
    /// feature `kspin` compiles to no lock at all, so there is nothing for
    /// these two tests to observe and they would be reporting on the test
    /// harness instead of on the console.
    #[cfg(feature = "smp")]
    #[test]
    fn one_console_write_is_never_cut_in_half_by_another_writer() {
        // The announcing writer waits from inside the slice, so a slice whose
        // lock covers the whole slice keeps the other writer out for the whole
        // wait and cannot be cut in half.
        let recorded = race(|port, rendezvous, bytes, announcing| {
            let mut announced = false;
            write_locked(port, bytes, |port, byte| {
                if announcing {
                    if !announced {
                        announced = true;
                        rendezvous.announce();
                    }
                    // Slow the announcing writer down between bytes.  Holding
                    // the lock throughout costs nothing here; a slice that
                    // released it per byte would hand it to the other writer,
                    // which is spinning on it.
                    std::thread::yield_now();
                }
                port.send(byte);
            });
        });
        assert!(
            is_one_slice_then_the_other(&recorded),
            "concurrent console writes interleaved: {recorded:02x?}"
        );
    }

    #[cfg(feature = "smp")]
    #[test]
    fn the_race_detects_a_lock_that_does_not_cover_the_slice() {
        // The shape this console had before the lock moved outside the loop:
        // one lock per byte, released in between.  The announcing writer waits
        // in one of those gaps, which is where the other writer gets in.
        // Proving the harness catches that is what makes the test above mean
        // something -- a harness that could not see interleaving would pass
        // either way.
        let recorded = race(|port, rendezvous, bytes, announcing| {
            for (index, &byte) in bytes.iter().enumerate() {
                port.lock().send(byte);
                if index != 0 {
                    continue;
                }
                if announcing {
                    rendezvous.announce();
                } else {
                    rendezvous.join();
                }
            }
            rendezvous.join();
        });
        assert!(
            !is_one_slice_then_the_other(&recorded),
            "a lock released between bytes did not interleave: {recorded:02x?}"
        );
    }
}

/// The ways a machine can fail to have a UART, and the one way it can have
/// one, modelled as a port space.
///
/// These tests exist because the failure modes are not interchangeable: a
/// floating bus looks like permanent input, a zeroed port looks like a
/// transmitter that is never ready, and a decoded port with no UART behind it
/// looks like both a working status register and a working scratch register.
/// A probe that rejects only one of them is a probe that hangs or floods on
/// the machines that do the others.
#[cfg(test)]
mod probe_tests {
    use std::vec::Vec;

    use super::{PortIo, ProbeFacts, probe_facts, probe_uart_with};

    const BASE: u16 = 0x3f8;

    /// A 16550 that behaves, plus the three ways one can be missing.
    enum Machine {
        /// A real 16550: it holds its scratch register and reports a sane
        /// line status.
        Uart { scratch: u8, status: u8 },
        /// An undecoded port on the usual floating bus: every read is `0xff`.
        Floating,
        /// An undecoded port on a chipset that drives reads to zero.
        Zeroed,
        /// A decoded port with no UART behind it: the line status reads like a
        /// ready transmitter, but nothing is retained.
        Hollow,
    }

    struct FakePorts {
        machine: Machine,
        reads: Vec<u16>,
        writes: Vec<(u16, u8)>,
        mcr: u8,
        iir: u8,
        loopback: bool,
        fifo_clears_thre: bool,
    }

    impl FakePorts {
        fn new(machine: Machine) -> Self {
            Self {
                machine,
                reads: Vec::new(),
                writes: Vec::new(),
                mcr: 0,
                iir: 0xc1,
                loopback: true,
                fifo_clears_thre: true,
            }
        }

        fn wrote(&self, port: u16, value: u8) -> bool {
            self.writes.contains(&(port, value))
        }
    }

    impl PortIo for FakePorts {
        unsafe fn read(&mut self, port: u16) -> u8 {
            self.reads.push(port);
            let offset = port - BASE;
            match &mut self.machine {
                Machine::Uart { scratch, status } => match offset {
                    2 => self.iir,
                    4 => self.mcr,
                    6 => {
                        if self.loopback && self.mcr & 0x10 != 0 {
                            ((self.mcr & 1) << 5)
                                | ((self.mcr & 2) << 3)
                                | ((self.mcr & 4) << 4)
                                | ((self.mcr & 8) << 4)
                        } else {
                            0
                        }
                    }
                    5 => *status,
                    7 => *scratch,
                    _ => 0,
                },
                Machine::Floating => 0xff,
                Machine::Zeroed => 0,
                // A ready transmitter and an empty scratch register: the
                // combination that makes a naive driver hang on the first byte
                // it ever writes.
                Machine::Hollow => match offset {
                    5 => 0x60,
                    _ => 0,
                },
            }
        }

        unsafe fn write(&mut self, port: u16, value: u8) {
            self.writes.push((port, value));
            if port == BASE + 4 {
                self.mcr = value;
            }
            if port == BASE + 2
                && value & 4 != 0
                && self.fifo_clears_thre
                && let Machine::Uart { status, .. } = &mut self.machine
            {
                *status |= 0x20;
            }

            if let Machine::Uart { scratch, .. } = &mut self.machine
                && port == BASE + 7
            {
                *scratch = value;
            }
        }
    }

    #[test]
    fn scratch_readback_alone_does_not_admit_a_phantom_receiver() {
        let mut ports = FakePorts::new(Machine::Uart {
            scratch: 0x33,
            status: 0x61,
        });
        ports.loopback = false;
        ports.mcr = 0x0b;
        let facts = probe_facts(&mut ports, BASE);
        assert_eq!(facts.name(), "loopback-mismatch");
        assert!(!facts.present());
        assert_eq!(facts.loop_a, 0);
        assert_eq!(facts.loop_b, 0);
        assert_eq!(ports.mcr & 0x18, 0);
        assert!(!ports.reads.contains(&BASE));
        assert!(ports.wrote(BASE + 1, 0));
    }
    #[test]
    fn disabled_interrupt_register_must_have_a_legal_iir_signature() {
        for iir in [0, 0xff, 0x41, 0x81, 0xc3, 0xc5] {
            let mut p = FakePorts::new(Machine::Uart {
                scratch: 0,
                status: 0x60,
            });
            p.iir = iir;
            let f = probe_facts(&mut p, BASE);
            assert_eq!(f.name(), "invalid-IIR");
            assert!(
                !p.writes
                    .iter()
                    .any(|&(port, value)| port == BASE + 4 && value & 0x10 != 0)
            );
        }
    }
    #[test]
    fn real_uart_signatures_with_data_ready_or_no_fifo_remain_admitted() {
        for status in [0, 0x20, 0x60, 0x61, 0x7f] {
            for iir in [1, 0xc1] {
                let mut p = FakePorts::new(Machine::Uart {
                    scratch: 0xa7,
                    status,
                });
                p.iir = iir;
                let f = probe_facts(&mut p, BASE);
                assert!(f.present());
                assert_eq!((f.loop_a, f.loop_b), (0x90, 0x60));
                assert_eq!(ProbeFacts::unpack(f.packed()), f);
                assert_eq!(p.mcr, 3);
                assert!(!p.reads.contains(&BASE));
            }
        }
    }
    #[test]
    fn fifo_reset_does_not_turn_a_zero_status_decoder_into_a_uart() {
        let mut p=FakePorts::new(Machine::Uart{scratch:0,status:0});p.fifo_clears_thre=false;
        let f=probe_facts(&mut p,BASE);assert_eq!(f.name(),"invalid-LSR");
        assert!(!p.reads.contains(&BASE));
        assert!(p.reads.len()<16);assert!(p.writes.len()<16);
    }
    #[test]
    fn retained_not_probed_and_floating_facts_are_distinguishable() {
        assert_eq!(ProbeFacts::unpack(0).name(), "not-probed");
        let f = probe_facts(&mut FakePorts::new(Machine::Floating), BASE);
        assert_eq!(f.name(), "floating-LSR");
        assert_eq!(f.lsr, 0xff);
    }
    #[test]
    fn a_floating_bus_is_not_mistaken_for_a_uart() {
        let mut ports = FakePorts::new(Machine::Floating);
        assert!(!probe_uart_with(&mut ports, BASE));
        // The rejection must come from the status register, before anything
        // reads the data port: on this machine a data read is what would look
        // like endless input.
        assert!(!ports.reads.contains(&BASE));
    }

    #[test]
    fn a_port_that_reads_as_zero_is_not_mistaken_for_a_uart() {
        let mut ports = FakePorts::new(Machine::Zeroed);
        assert!(!probe_uart_with(&mut ports, BASE));
    }

    #[test]
    fn a_decoded_port_with_no_uart_behind_it_is_not_mistaken_for_one() {
        // This is the dangerous machine: its status register says the
        // transmitter is ready, so only the scratch register reveals that
        // anything written to it goes nowhere.
        let mut ports = FakePorts::new(Machine::Hollow);
        assert!(!probe_uart_with(&mut ports, BASE));
        assert!(ports.wrote(BASE + 7, 0x5a));
        assert!(ports.wrote(BASE + 7, 0xa5));
    }

    #[test]
    fn a_real_uart_is_found_and_left_configured() {
        let mut ports = FakePorts::new(Machine::Uart {
            scratch: 0x00,
            status: 0x60,
        });
        assert!(probe_uart_with(&mut ports, BASE));
        // 8-N-1 with DLAB cleared, FIFO enabled and cleared, DTR/RTS asserted,
        // receive interrupts left off.
        assert!(ports.wrote(BASE + 3, 0x03));
        assert!(ports.wrote(BASE + 2, 0xc7));
        assert!(ports.wrote(BASE + 4, 0x03));
        assert!(ports.wrote(BASE + 1, 0));
    }

    #[test]
    fn the_scratch_register_is_restored_whatever_it_held() {
        // A UART already in use by firmware must come back with its scratch
        // byte unchanged; clobbering it is a side effect the probe has no
        // right to.
        for original in [0x00u8, 0x5a, 0xa5, 0xff] {
            let mut ports = FakePorts::new(Machine::Uart {
                scratch: original,
                status: 0x60,
            });
            assert!(probe_uart_with(&mut ports, BASE));
            let restored = ports
                .writes
                .iter()
                .filter(|(port, _)| *port == BASE + 7)
                .map(|(_, value)| *value)
                .next_back();
            assert_eq!(restored, Some(original), "scratch not restored");
        }
    }

    #[test]
    fn the_probe_does_not_poll_a_status_register_it_cannot_trust() {
        // Every read the probe performs must be a single, unconditional read:
        // a loop on a lying status register is the hang this design exists to
        // prevent.  Counting reads bounds that: the probe reads the status
        // at most twice (before and after FIFO clear), never in a retry loop.
        for machine in [
            Machine::Floating,
            Machine::Zeroed,
            Machine::Hollow,
            Machine::Uart {
                scratch: 0,
                status: 0,
            },
        ] {
            let mut ports = FakePorts::new(machine);
            probe_uart_with(&mut ports, BASE);
            let status_reads = ports.reads.iter().filter(|port| **port == BASE + 5).count();
            assert!(
                status_reads <= 2,
                "status register polled {status_reads} times"
            );
        }
    }
}
