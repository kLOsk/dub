//! The Mac's own clock, and a thread that is woken by it on time.

use std::sync::OnceLock;

#[repr(C)]
#[derive(Default)]
struct Timebase {
    numer: u32,
    denom: u32,
}

/// `thread_time_constraint_policy_data_t`, in ticks of the clock.
#[repr(C)]
struct TimeConstraint {
    period: u32,
    computation: u32,
    constraint: u32,
    preemptible: i32,
}

const THREAD_TIME_CONSTRAINT_POLICY: u32 = 2;

extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
    fn mach_wait_until(deadline: u64) -> i32;
    fn pthread_self() -> usize;
    fn pthread_mach_thread_np(thread: usize) -> u32;
    fn thread_policy_set(
        thread: u32,
        flavor: u32,
        policy: *const TimeConstraint,
        count: u32,
    ) -> i32;
}

/// Nanoseconds in a tick: 1 on Intel, 125 / 3 on Apple's own chips.
fn ns_per_tick() -> f64 {
    static RATIO: OnceLock<f64> = OnceLock::new();
    *RATIO.get_or_init(|| {
        let mut base = Timebase::default();
        // SAFETY: writes its two numbers to our stack.
        unsafe { mach_timebase_info(&raw mut base) };
        f64::from(base.numer.max(1)) / f64::from(base.denom.max(1))
    })
}

#[allow(clippy::cast_precision_loss)] // whole nanoseconds for 104 days
pub(super) fn ns_from_ticks(ticks: u64) -> f64 {
    ticks as f64 * ns_per_tick()
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn ticks_from_ns(ns: f64) -> u64 {
    (ns / ns_per_tick()).max(0.0) as u64
}

pub(super) fn now_ns() -> f64 {
    // SAFETY: no arguments, no failure.
    ns_from_ticks(unsafe { mach_absolute_time() })
}

/// Sleep until `ns`; not at all if that has passed.
pub(super) fn wait_until(ns: f64) {
    // SAFETY: a plain number. Woken early by a signal at worst, which the
    // next turn makes up for.
    unsafe { mach_wait_until(ticks_from_ns(ns)) };
}

/// Have this thread run before all others, as the Mac's own audio threads
/// do: every `period_ms`, for a third of it, done by four fifths.
pub(super) fn run_first(period_ms: f64) {
    #[allow(clippy::cast_possible_truncation)] // milliseconds
    let ticks = |ms: f64| ticks_from_ns(ms * 1e6) as u32;
    let policy = TimeConstraint {
        period: ticks(period_ms),
        computation: ticks(period_ms * 0.35),
        constraint: ticks(period_ms * 0.8),
        preemptible: 1,
    };
    // SAFETY: this thread, and a policy of the four words its flavour has.
    // Refused, the thread runs as any other.
    unsafe {
        thread_policy_set(
            pthread_mach_thread_np(pthread_self()),
            THREAD_TIME_CONSTRAINT_POLICY,
            &raw const policy,
            4,
        );
    }
}

/// Have the processor take numbers too small to hear for zero, as it does on
/// the Mac's own audio threads. A tail that fades towards nothing costs a
/// hundred times the work otherwise.
pub(super) fn flush_denormals() {
    #[cfg(target_arch = "x86_64")]
    {
        const FLUSH_AND_ZERO: u32 = 0x8040;
        let mut control: u32 = 0;
        // SAFETY: reads this thread's control word and writes it back with
        // the two bits set that only concern such numbers.
        unsafe {
            std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut control, options(nostack));
            control |= FLUSH_AND_ZERO;
            std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const control, options(nostack));
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        const FLUSH: u64 = 1 << 24;
        let mut control: u64;
        // SAFETY: as above, the one bit.
        unsafe {
            std::arch::asm!("mrs {}, fpcr", out(reg) control, options(nostack, nomem));
            control |= FLUSH;
            std::arch::asm!("msr fpcr, {}", in(reg) control, options(nostack, nomem));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_ends_when_it_should() {
        let start = now_ns();
        wait_until(start + 3e6);
        assert!(now_ns() - start >= 2.99e6);
        // And one that is over already does not wait.
        wait_until(start);
    }

    #[test]
    fn ticks_and_nanoseconds_are_the_same_time() {
        let ns = ns_from_ticks(123_456_789_000);
        #[allow(clippy::cast_precision_loss)]
        let back = ticks_from_ns(ns) as f64;
        assert!((back - 123_456_789_000.0).abs() <= 1.0);
    }

    #[test]
    fn a_number_too_small_to_hear_is_zero() {
        std::thread::spawn(|| {
            flush_denormals();
            let tiny = std::hint::black_box(f32::MIN_POSITIVE);
            assert!(std::hint::black_box(tiny * 0.5) == 0.0);
        })
        .join()
        .expect("joined");
    }
}
