// SPDX-License-Identifier: AGPL-3.0-only
//! The clock type `Term` takes (ADR 0133, wasm build).
//!
//! On every target but wasm32 this is `std::time::Instant`, so each native signature is
//! unchanged. `std::time::Instant::now()` panics on `wasm32-unknown-unknown` and no other
//! constructor exists, so there the type is [`MonoInstant`]: a monotonic millisecond
//! count the host supplies (`MonoInstant::from_millis`). `Term` never reads a clock itself.

use std::ops::{Add, AddAssign, Sub};
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;

#[cfg(target_arch = "wasm32")]
pub use self::MonoInstant as Instant;

/// A point on a host-supplied monotonic clock, as an offset from the host's zero.
/// Mirrors the subset of the `std::time::Instant` API that `Term` uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct MonoInstant(Duration);

impl MonoInstant {
    /// The point `ms` milliseconds after the host's zero.
    pub const fn from_millis(ms: u64) -> MonoInstant {
        MonoInstant(Duration::from_millis(ms))
    }

    /// Time from `earlier` to `self`, zero if `earlier` is later.
    pub fn duration_since(&self, earlier: MonoInstant) -> Duration {
        self.0.saturating_sub(earlier.0)
    }

    /// Time from `earlier` to `self`, `None` if `earlier` is later.
    pub fn checked_duration_since(&self, earlier: MonoInstant) -> Option<Duration> {
        self.0.checked_sub(earlier.0)
    }

    /// Time from `earlier` to `self`, zero if `earlier` is later.
    pub fn saturating_duration_since(&self, earlier: MonoInstant) -> Duration {
        self.0.saturating_sub(earlier.0)
    }

    /// `self + d`, `None` on overflow.
    pub fn checked_add(&self, d: Duration) -> Option<MonoInstant> {
        self.0.checked_add(d).map(MonoInstant)
    }

    /// `self - d`, `None` if that precedes the host's zero.
    pub fn checked_sub(&self, d: Duration) -> Option<MonoInstant> {
        self.0.checked_sub(d).map(MonoInstant)
    }
}

impl Add<Duration> for MonoInstant {
    type Output = MonoInstant;
    fn add(self, d: Duration) -> MonoInstant {
        MonoInstant(self.0.saturating_add(d))
    }
}

impl AddAssign<Duration> for MonoInstant {
    fn add_assign(&mut self, d: Duration) {
        *self = *self + d;
    }
}

impl Sub<Duration> for MonoInstant {
    type Output = MonoInstant;
    fn sub(self, d: Duration) -> MonoInstant {
        MonoInstant(self.0.saturating_sub(d))
    }
}

impl Sub<MonoInstant> for MonoInstant {
    type Output = Duration;
    fn sub(self, o: MonoInstant) -> Duration {
        self.duration_since(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_matches_std_semantics() {
        let a = MonoInstant::from_millis(100);
        let b = a + Duration::from_millis(50);
        assert_eq!(b.duration_since(a), Duration::from_millis(50));
        assert_eq!(a.duration_since(b), Duration::ZERO);
        assert_eq!(a.checked_duration_since(b), None);
        assert_eq!(
            b.checked_sub(Duration::from_millis(150)),
            Some(MonoInstant::default())
        );
        assert_eq!(a.checked_sub(Duration::from_millis(101)), None);
        assert!(a < b);
    }
}
