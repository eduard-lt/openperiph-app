//! Time for modules: monotonic "now" and sleep.
//!
//! Natively these are `std::time::Instant` and `std::thread::sleep`. Inside
//! the WASM sandbox std's clocks are not available; the module SDK points
//! these at the host's `now` and `sleep` (see [`set`]). Modules use these
//! instead of std so the same code runs in both places.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Where time comes from, when not std.
#[derive(Clone, Copy)]
pub struct Clock {
    pub now: fn() -> Duration,
    pub sleep: fn(Duration),
}

static CLOCK: OnceLock<Clock> = OnceLock::new();

/// Use `clock` instead of std (the module SDK does this). First call wins.
pub fn set(clock: Clock) {
    let _ = CLOCK.set(clock);
}

/// Time since some fixed point; only differences mean anything.
pub fn now() -> Duration {
    match CLOCK.get() {
        Some(c) => (c.now)(),
        None => {
            static START: OnceLock<Instant> = OnceLock::new();
            START.get_or_init(Instant::now).elapsed()
        }
    }
}

pub fn sleep(d: Duration) {
    if d.is_zero() {
        return;
    }
    match CLOCK.get() {
        Some(c) => (c.sleep)(d),
        None => std::thread::sleep(d),
    }
}
