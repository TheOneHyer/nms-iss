// Feature: probe-workbench, Property 8: Session_End detection
//! Property 8: `Session_End` detection.
//!
//! **Validates: Requirements 9.3**
//!
//! Generated inputs cover both close-record states, both `Game_Launch` exit
//! states, and idle durations on and around the inclusive five-second
//! threshold: zero, just below, exactly at, just above, arbitrary values, and
//! `Duration` extremes. `Session_End` must equal the independent reference
//! expression `close_record_read || (game_launch_exited && idle >= 5s)`. In
//! particular, a close record ends the session regardless of process or idle
//! state, and elapsed time alone can never end a session while the
//! `Game_Launch` process is still running.

use std::time::Duration;

use iss_logic::workbench_checker::{SESSION_END_IDLE, SESSION_END_IDLE_MS, session_end};
use proptest::prelude::*;

const CASES: u32 = 256;

/// Idle durations concentrated around the five-second threshold, plus
/// arbitrary and extreme values so the inclusive boundary and the
/// no-time-only-ending rule are both exercised.
fn idle_duration() -> impl Strategy<Value = Duration> {
    prop_oneof![
        2 => Just(Duration::ZERO),
        3 => Just(
            SESSION_END_IDLE
                .checked_sub(Duration::from_nanos(1))
                .expect("five seconds exceeds one nanosecond"),
        ),
        3 => Just(
            SESSION_END_IDLE
                .checked_sub(Duration::from_millis(1))
                .expect("five seconds exceeds one millisecond"),
        ),
        3 => Just(SESSION_END_IDLE),
        3 => Just(SESSION_END_IDLE + Duration::from_millis(1)),
        1 => Just(Duration::from_millis(u64::MAX)),
        1 => Just(Duration::MAX),
        4 => (0_u64..=3_600_000).prop_map(Duration::from_millis),
        2 => any::<u64>().prop_map(Duration::from_nanos),
        1 => any::<u64>().prop_map(Duration::from_micros),
        1 => (0_u64..=u64::MAX / 1_000_000_000).prop_map(Duration::from_secs),
    ]
}

/// Independent reference for Requirement 9.3, computed without the
/// implementation's comparison so the threshold and the process-exit
/// conjunction are checked rather than re-asserted.
fn reference_session_end(
    close_record_read: bool,
    game_launch_exited: bool,
    idle_without_new_bytes: Duration,
) -> bool {
    let idle_at_least_five_seconds = idle_without_new_bytes.as_nanos() >= 5_000_000_000;
    close_record_read || (game_launch_exited && idle_at_least_five_seconds)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 9.3**
    #[test]
    fn session_end_matches_close_record_or_exited_process_with_five_idle_seconds(
        close_record_read in any::<bool>(),
        game_launch_exited in any::<bool>(),
        idle_without_new_bytes in idle_duration(),
        earlier_idle_ms in 0_u64..=600_000,
    ) {
        let actual = session_end(
            close_record_read,
            game_launch_exited,
            idle_without_new_bytes,
        );
        let expected = reference_session_end(
            close_record_read,
            game_launch_exited,
            idle_without_new_bytes,
        );
        prop_assert_eq!(actual, expected);

        // A valid close record ends the session on its own, whatever the
        // process state or idle duration.
        if close_record_read {
            prop_assert!(actual);
        }

        // No time-only ending: while the Game_Launch process still runs, an
        // open log never ends the session no matter how long it has been idle.
        if !game_launch_exited && !close_record_read {
            prop_assert!(!actual);
        }

        // The process-exit path requires the full inclusive threshold.
        if game_launch_exited && !close_record_read {
            prop_assert_eq!(
                actual,
                idle_without_new_bytes >= SESSION_END_IDLE
            );
            prop_assert_eq!(
                idle_without_new_bytes >= SESSION_END_IDLE,
                idle_without_new_bytes.as_millis() >= u128::from(SESSION_END_IDLE_MS)
            );
        }

        // Idle time is monotone: once the threshold is met, any longer idle
        // duration stays ended; ending can never turn back off as time grows.
        let earlier = Duration::from_millis(earlier_idle_ms);
        if earlier <= idle_without_new_bytes
            && session_end(close_record_read, game_launch_exited, earlier)
        {
            prop_assert!(actual);
        }

        prop_assert_eq!(SESSION_END_IDLE, Duration::from_secs(5));
        prop_assert_eq!(SESSION_END_IDLE_MS, 5_000);
    }
}
