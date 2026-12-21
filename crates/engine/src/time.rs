use std::sync::OnceLock;
use std::time::Instant;

/// A Stopwatch-like timestamp in nanoseconds since an arbitrary process-local epoch.
#[allow(non_camel_case_types)]
pub type tick = i64;

/// Milliseconds as a floating point number (budgets, latencies).
#[allow(non_camel_case_types)]
pub type ms = f64;

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

pub struct Time;

impl Time {
    #[inline]
    pub fn now() -> tick {
        epoch().elapsed().as_nanos() as i64
    }

    #[inline]
    pub fn never() -> tick {
        i64::MAX
    }

    /// Converts milliseconds to ticks (nanoseconds).
    #[inline]
    pub fn ticks(t: ms) -> tick {
        (t * 1_000_000.0) as i64
    }

    /// The deadline `t` milliseconds from now.
    #[inline]
    pub fn after(t: ms) -> tick {
        Self::now() + Self::ticks(t)
    }

    /// Milliseconds since the timestamp `t0`.
    #[inline]
    pub fn since(t0: tick) -> ms {
        ((Self::now() - t0) as f64) / 1_000_000.0
    }
}
