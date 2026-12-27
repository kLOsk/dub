//! Memory macOS may not move out to disk.
//!
//! A song is decoded whole, minutes before most of it is played, and
//! memory nobody touches is what the system compresses and writes out when
//! others need room. The audio thread then waits for it, once in every
//! block: on 2026-12-27, with the Mac 12 GB into its swap, Dub missed 1.3
//! of 1.7 seconds that way and the interface never found back into step.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Songs in memory may hold this share of the Mac's. A two-hour mix on
/// each deck of a small one would otherwise leave nothing for the rest,
/// and a system without memory stalls the sound just the same.
const LARGEST_SHARE: usize = 4;

/// How many bytes may be held in memory, and how many are.
pub(crate) struct Budget {
    most: usize,
    held: AtomicUsize,
}

impl Budget {
    pub(crate) const fn new(most: usize) -> Self {
        Self {
            most,
            held: AtomicUsize::new(0),
        }
    }

    /// The process's own.
    pub(crate) fn of_this_mac() -> &'static Self {
        static BUDGET: OnceLock<Budget> = OnceLock::new();
        BUDGET.get_or_init(|| Self::new(physical_memory() / LARGEST_SHARE))
    }

    fn take(&self, bytes: usize) -> bool {
        self.held
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |held| {
                held.checked_add(bytes).filter(|sum| *sum <= self.most)
            })
            .is_ok()
    }
}

/// Holds one buffer in memory for as long as it lives. The buffer must
/// outlive it, or it lets go of somebody else's.
pub(crate) struct Resident {
    at: usize,
    bytes: usize,
    budget: &'static Budget,
}

impl Resident {
    /// `None` where the budget is used up or the system refuses; the buffer
    /// is then as it was. Brings back what has gone already, so this can
    /// take a moment: not for the audio thread.
    pub(crate) fn hold<T>(buffer: &[T], budget: &'static Budget) -> Option<Self> {
        let bytes = std::mem::size_of_val(buffer);
        if bytes == 0 || !budget.take(bytes) {
            return None;
        }
        let at = buffer.as_ptr() as usize;
        if system::hold(at, bytes) {
            return Some(Self { at, bytes, budget });
        }
        budget.held.fetch_sub(bytes, Ordering::AcqRel);
        None
    }
}

impl Drop for Resident {
    fn drop(&mut self) {
        system::let_go(self.at, self.bytes);
        self.budget.held.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

fn physical_memory() -> usize {
    system::physical_memory().unwrap_or(0)
}

#[cfg(unix)]
#[allow(unsafe_code)]
mod system {
    use std::ffi::c_void;

    pub(super) fn hold(at: usize, bytes: usize) -> bool {
        // SAFETY: `mlock` neither reads nor writes what it is pointed at,
        // and answers with an error for a range that is not mapped.
        unsafe { libc::mlock(at as *const c_void, bytes) == 0 }
    }

    pub(super) fn let_go(at: usize, bytes: usize) {
        // SAFETY: as for `hold`.
        unsafe { libc::munlock(at as *const c_void, bytes) };
    }

    pub(super) fn physical_memory() -> Option<usize> {
        // SAFETY: `sysconf` takes no pointers.
        let (pages, size) = unsafe {
            (
                libc::sysconf(libc::_SC_PHYS_PAGES),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        usize::try_from(pages)
            .ok()?
            .checked_mul(usize::try_from(size).ok()?)
    }
}

#[cfg(not(unix))]
mod system {
    pub(super) fn hold(_at: usize, _bytes: usize) -> bool {
        false
    }

    pub(super) fn let_go(_at: usize, _bytes: usize) {}

    pub(super) fn physical_memory() -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_buffer_is_given_back_when_it_goes() {
        static BUDGET: Budget = Budget::new(1 << 20);
        let song = vec![0.5_f32; 50_000];
        let held = Resident::hold(&song, &BUDGET).expect("the system lets a process hold 200 kB");
        assert_eq!(BUDGET.held.load(Ordering::Acquire), 200_000);
        drop(held);
        assert_eq!(BUDGET.held.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_song_past_the_budget_is_left_alone() {
        static BUDGET: Budget = Budget::new(300_000);
        let song = vec![0.5_f32; 50_000];
        let first = Resident::hold(&song, &BUDGET);
        assert!(first.is_some());
        assert!(Resident::hold(&song, &BUDGET).is_none(), "over budget");
        drop(first);
        assert!(Resident::hold(&song, &BUDGET).is_some(), "room again");
    }

    #[test]
    fn nothing_is_nothing_to_hold() {
        static BUDGET: Budget = Budget::new(100);
        assert!(Resident::hold::<f32>(&[], &BUDGET).is_none());
    }

    #[test]
    fn two_songs_fit_this_macs_budget() {
        // Two ten-minute songs, which is what a set is made of.
        assert!(Budget::of_this_mac().most > 2 * 600 * 48_000 * 8);
    }
}
