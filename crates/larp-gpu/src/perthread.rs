//! What every thread touches at each draw, laid out so that the threads do
//! not wait for each other's lines of memory (tic-a833).

use std::sync::atomic::{AtomicU64, Ordering};

/// A value on lines of its own (two: the processor fetches them in pairs).
#[repr(align(128))]
pub(crate) struct Line<T>(pub(crate) T);

impl<T> std::ops::Deref for Line<T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &T {
        &self.0
    }
}

pub(crate) const PLACES: usize = 32;

/// The calling thread's place among [`PLACES`]; threads past them share.
#[inline]
pub(crate) fn place() -> usize {
    static THREADS: AtomicU64 = AtomicU64::new(0);
    thread_local!(static MINE: usize = THREADS.fetch_add(1, Ordering::Relaxed) as usize % PLACES);
    // (A thread at its end has no locals any more.)
    MINE.try_with(|&i| i).unwrap_or(0)
}

/// A count many threads add to and few read.
pub(crate) struct Count([Line<AtomicU64>; PLACES]);

impl Count {
    pub(crate) const fn new() -> Count {
        Count([const { Line(AtomicU64::new(0)) }; PLACES])
    }

    #[inline]
    pub(crate) fn add(&self, n: u64) {
        self.0[place()].fetch_add(n, Ordering::Relaxed);
    }

    pub(crate) fn sum(&self) -> u64 {
        self.0.iter().map(|n| n.load(Ordering::Relaxed)).sum()
    }

    /// The count since the last take.
    pub(crate) fn take(&self) -> u64 {
        self.0.iter().map(|n| n.swap(0, Ordering::Relaxed)).sum()
    }
}
