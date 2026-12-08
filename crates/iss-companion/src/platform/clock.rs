//! Injected wall-clock time for screenshot and run-record naming.
//!
//! The pure planners take Unix milliseconds and RFC 3339 text as values. This
//! trait is the app-side source of those values; tests use a fixed closure.
//! It has no timer, polling, or background behavior.

use crate::run_store::{RunClock, RunTimestamp, SystemRunClock};

/// Wall-clock source used by screenshot and run-record plans.
pub trait Clock {
    /// Returns the current UTC time.
    fn now(&self) -> RunTimestamp;
}

impl<F> Clock for F
where
    F: Fn() -> RunTimestamp,
{
    fn now(&self) -> RunTimestamp {
        self()
    }
}

/// System UTC clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> RunTimestamp {
        RunClock::now(&SystemRunClock)
    }
}

impl RunClock for SystemClock {
    fn now(&self) -> RunTimestamp {
        Clock::now(self)
    }
}

impl Clock for SystemRunClock {
    fn now(&self) -> RunTimestamp {
        RunClock::now(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_closure_clock_is_injectable() {
        let fixed = RunTimestamp::new(1_704_067_200_123, "2024-01-01T00:00:00.123Z");
        let clock = || fixed.clone();
        assert_eq!(Clock::now(&clock), fixed);
        let as_run_clock = &clock as &dyn RunClock;
        assert_eq!(as_run_clock.now(), fixed);
    }

    #[test]
    fn system_clock_returns_consistent_unix_and_text_values() {
        let now = Clock::now(&SystemClock);
        assert!(now.unix_ms > 0);
        assert_eq!(now, RunTimestamp::from_unix_ms(now.unix_ms));
    }
}
