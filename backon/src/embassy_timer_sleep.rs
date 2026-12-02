use core::time::Duration;

use crate::BlockingSleeper;
use crate::Sleeper;

/// A no_std async sleeper based on the embassy framework (https://embassy.dev)
#[derive(Clone, Copy, Debug, Default)]
pub struct EmbassySleeper;

impl Sleeper for EmbassySleeper {
    type Sleep = embassy_time::Timer;

    fn sleep(&self, dur: Duration) -> Self::Sleep {
        embassy_time::Timer::after_millis(dur.as_millis() as u64)
    }
}

impl BlockingSleeper for EmbassySleeper {
    fn sleep(&self, dur: Duration) {
        embassy_time::block_for(embassy_time::Duration::from_millis(dur.as_millis() as u64));
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    extern crate std;

    use core::time::Duration;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use crate::BlockingRetryable;
    use crate::ConstantBuilder;
    use crate::Retryable;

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
}
