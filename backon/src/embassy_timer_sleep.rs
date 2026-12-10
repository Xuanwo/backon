use core::time::Duration;

use crate::BlockingSleeper;
use crate::Sleeper;

/// A no_std async sleeper based on the embassy framework (https://embassy.dev)
#[derive(Clone, Copy, Debug, Default)]
pub struct EmbassySleeper;

impl Sleeper for EmbassySleeper {
    type Sleep = embassy_time::Timer;

    fn sleep(&self, dur: Duration) -> Self::Sleep {
        embassy_time::Timer::at(deadline(embassy_time::Instant::now(), dur))
    }
}

impl BlockingSleeper for EmbassySleeper {
    fn sleep(&self, dur: Duration) {
        let expires_at = deadline(embassy_time::Instant::now(), dur);
        while embassy_time::Instant::now() < expires_at {}
    }
}

/// `Timer::after` and `block_for` panic when `now + dur` is past
/// `Instant::MAX`, so such a delay waits until `LAST_SCHEDULABLE` instead.
fn deadline(now: embassy_time::Instant, dur: Duration) -> embassy_time::Instant {
    let expires_at = now.saturating_add(to_embassy_duration(dur));
    expires_at.min(LAST_SCHEDULABLE)
}

/// Embassy's integrated timer queue takes a timer at `Instant::MAX` for one
/// that never expires and drops it without waking it.
const LAST_SCHEDULABLE: embassy_time::Instant = embassy_time::Instant::from_ticks(u64::MAX - 1);

/// Converts through microseconds, as whole milliseconds turned any delay below
/// 1 ms into no wait at all.
fn to_embassy_duration(dur: Duration) -> embassy_time::Duration {
    embassy_time::Duration::from_ticks(micros_to_ticks(dur.as_micros(), embassy_time::TICK_HZ))
}

/// Rounds up, as `embassy_time::Duration::from_micros` does, but multiplies in
/// `u128`: at high tick rates microseconds times the rate can overflow `u64`
/// while the tick count still fits.
fn micros_to_ticks(micros: u128, tick_hz: u64) -> u64 {
    let ticks = micros
        .saturating_mul(u128::from(tick_hz))
        .div_ceil(1_000_000);
    u64::try_from(ticks).unwrap_or(u64::MAX)
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    extern crate std;

    use core::time::Duration;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use crate::BlockingRetryable;
    use crate::BlockingSleeper;
    use crate::ConstantBuilder;
    use crate::Retryable;
    use crate::Sleeper;

    use super::EmbassySleeper;

    const DELAY: Duration = Duration::from_millis(20);
    const MAX_TIMES: usize = 2;

    #[tokio::test]
    async fn test_async_retry_sleeps_between_attempts() {
        let attempts = AtomicUsize::new(0);
        let started = Instant::now();

        let result = (|| async {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err::<(), anyhow::Error>(anyhow::anyhow!("retryable"))
        })
        .retry(
            ConstantBuilder::default()
                .with_delay(DELAY)
                .with_max_times(MAX_TIMES),
        )
        .sleep(EmbassySleeper)
        .await;

        assert!(result.is_err());
        assert_eq!(attempts.load(Ordering::SeqCst), MAX_TIMES + 1);
        assert!(
            started.elapsed() >= DELAY * MAX_TIMES as u32,
            "EmbassySleeper returned before the retry delays elapsed"
        );
    }

    #[test]
    fn test_blocking_retry_sleeps_between_attempts() {
        let attempts = AtomicUsize::new(0);
        let started = Instant::now();

        let result = (|| {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err::<(), anyhow::Error>(anyhow::anyhow!("retryable"))
        })
        .retry(
            ConstantBuilder::default()
                .with_delay(DELAY)
                .with_max_times(MAX_TIMES),
        )
        .sleep(EmbassySleeper)
        .call();

        assert!(result.is_err());
        assert_eq!(attempts.load(Ordering::SeqCst), MAX_TIMES + 1);
        assert!(
            started.elapsed() >= DELAY * MAX_TIMES as u32,
            "EmbassySleeper returned before the retry delays elapsed"
        );
    }

    // Embassy counts time in ticks (1 µs with the `std` driver used here), so a
    // delay shorter than a millisecond is still a delay. That driver reads the
    // clock in whole ticks, so each wait may end up to one tick early.
    const SUB_MILLI_DELAY: Duration = Duration::from_micros(900);
    const TICK: Duration = Duration::from_micros(1);

    #[tokio::test]
    async fn test_async_sleep_waits_below_a_millisecond() {
        let started = Instant::now();

        for _ in 0..MAX_TIMES {
            Sleeper::sleep(&EmbassySleeper, SUB_MILLI_DELAY).await;
        }

        assert!(
            started.elapsed() >= (SUB_MILLI_DELAY - TICK) * MAX_TIMES as u32,
            "EmbassySleeper returned before a sub-millisecond delay elapsed"
        );
    }

    #[test]
    fn test_blocking_sleep_waits_below_a_millisecond() {
        let started = Instant::now();

        for _ in 0..MAX_TIMES {
            BlockingSleeper::sleep(&EmbassySleeper, SUB_MILLI_DELAY);
        }

        assert!(
            started.elapsed() >= (SUB_MILLI_DELAY - TICK) * MAX_TIMES as u32,
            "EmbassySleeper returned before a sub-millisecond delay elapsed"
        );
    }

    #[test]
    fn test_conversion_matches_embassy_at_the_test_tick_rate() {
        for micros in [900, 1_900, 1 << 46] {
            assert_eq!(
                super::to_embassy_duration(Duration::from_micros(micros)).as_ticks(),
                embassy_time::Duration::from_micros(micros).as_ticks()
            );
        }
    }

    #[test]
    fn test_conversion_keeps_long_delays_at_high_tick_rates() {
        // `embassy_time::Duration::from_micros(1 << 46)` overflows its `u64`
        // product at this rate although the tick count fits. The tick rate is
        // fixed per build, and the `std` driver used here pins 1 MHz.
        assert_eq!(
            super::micros_to_ticks(1 << 46, 16_777_216),
            1_180_591_620_717_412
        );
    }

    #[test]
    fn test_async_sleep_accepts_the_longest_delay() {
        // Wait for a non-zero tick, so that `now + Duration::MAX` would overflow.
        while embassy_time::Instant::now() == embassy_time::Instant::MIN {}

        // Builds the timer without awaiting it.
        let _timer = Sleeper::sleep(&EmbassySleeper, Duration::MAX);
    }

    #[test]
    fn test_deadline_stops_at_the_last_schedulable_instant() {
        use embassy_time::Instant;

        // One tick per microsecond in these tests.
        let near_end = Instant::from_ticks(u64::MAX - 10_500);
        let last_schedulable = Instant::from_ticks(u64::MAX - 1);
        assert_eq!(
            super::deadline(near_end, Duration::from_micros(10_498)),
            Instant::from_ticks(u64::MAX - 2)
        );
        assert_eq!(
            super::deadline(near_end, Duration::from_micros(10_499)),
            last_schedulable
        );
        assert_eq!(
            super::deadline(near_end, Duration::from_micros(10_500)),
            last_schedulable
        );
        // Whole milliseconds (10_000 ticks) fit here; the microseconds do not.
        assert_eq!(
            super::deadline(near_end, Duration::from_micros(10_999)),
            last_schedulable
        );
        assert_eq!(
            super::deadline(Instant::from_ticks(1), Duration::MAX),
            last_schedulable
        );
    }

    #[test]
    fn test_longest_wait_wakes_at_its_deadline() {
        use std::sync::Arc;
        use std::task::{Wake, Waker};

        use embassy_time::Instant;
        use embassy_time_queue_utils::queue_generic::ConstGenericQueue;

        struct CountingWaker(AtomicUsize);

        impl Wake for CountingWaker {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        // From tick 200 at 1 MHz, this delay ends past `Instant::MAX`.
        let delay = Duration::from_micros(u64::MAX - 100);
        let deadline = super::deadline(Instant::from_ticks(200), delay);
        let at = deadline.as_ticks();
        // Embassy's integrated timer queue drops a timer at `u64::MAX` as one
        // that never expires, so its waker would never fire.
        assert!(at < u64::MAX, "the deadline cannot be scheduled");

        let wakes = Arc::new(CountingWaker(AtomicUsize::new(0)));
        let waker = Waker::from(wakes.clone());
        let mut queue = ConstGenericQueue::<1>::new();
        queue.schedule_wake(at, &waker);

        assert_eq!(queue.next_expiration(at - 1), at);
        assert_eq!(wakes.0.load(Ordering::SeqCst), 0);
        queue.next_expiration(at);
        assert_eq!(wakes.0.load(Ordering::SeqCst), 1);
    }
}
