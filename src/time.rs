//! `Instant` that also exists on `wasm32-unknown-unknown`, where `std::time::Instant::now()` panics
//! because the target has no clock. It only feeds the `TIMED:` log lines, so there it reports zero.
//! The time of day, which goes into the files, comes from the browser there.

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub use std::time::Instant;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
#[derive(Debug, Clone, Copy)]
pub struct Instant;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
impl Instant {
    pub fn now() -> Instant {
        Instant
    }

    pub fn elapsed(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::SystemTime;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use instant::SystemTime;

/// The seconds since 1970-01-01 by the clock.
pub fn unix_seconds() -> Option<u64> {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).ok().map(|time| time.as_secs())
}
