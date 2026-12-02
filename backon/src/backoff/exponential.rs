use core::time::Duration;

use crate::backoff::BackoffBuilder;
use crate::backoff::saturating_mul;

/// ExponentialBuilder is used to construct an [`ExponentialBackoff`] that offers delays with exponential retries.
///
/// # Default
///
/// - jitter: false
/// - factor: 2
/// - min_delay: 1s
/// - max_delay: 60s
/// - max_times: 3
///
/// # Examples
///
/// ```no_run
/// use anyhow::Result;
/// use backon::ExponentialBuilder;
/// use backon::Retryable;
///
/// async fn fetch() -> Result<String> {
///     Ok(reqwest::get("https://www.rust-lang.org")
///         .await?
///         .text()
///         .await?)
/// }
///
/// #[tokio::main(flavor = "current_thread")]
/// async fn main() -> Result<()> {
///     let content = fetch
///         .retry(ExponentialBuilder::default())
///         .sleep(tokio::time::sleep)
///         .await?;
///     println!("fetch succeeded: {}", content);
///
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, Copy)]
pub struct ExponentialBuilder {
    jitter: bool,
    factor: f32,
    min_delay: Duration,
    max_delay: Option<Duration>,
    max_times: Option<usize>,
    total_delay: Option<Duration>,
    seed: Option<u64>,
}

impl Default for ExponentialBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ExponentialBuilder {
    /// Create a new `ExponentialBuilder` with default values.
    pub const fn new() -> Self {
        Self {
            jitter: false,
            factor: 2.0,
            min_delay: Duration::from_secs(1),
            max_delay: Some(Duration::from_secs(60)),
            max_times: Some(3),
            total_delay: None,
            seed: None,
        }
    }

    /// Enable jitter for the backoff.
    ///
    /// When jitter is enabled, [`ExponentialBackoff`] will add a random jitter within `(0, current_delay)`
    /// to the current delay.
    pub const fn with_jitter(mut self) -> Self {
        self.jitter = true;
        self
    }

    /// Set the seed value for the jitter random number generator. If no seed is given, a random seed is used in std and default seed is used in no_std.
    pub fn with_jitter_seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    /// Set the factor for the backoff.
    ///
    /// Note: Having a factor less than `1.0` does not make any sense as it would create a
    /// smaller negative backoff.
    pub const fn with_factor(mut self, factor: f32) -> Self {
        self.factor = factor;
        self
    }

    /// Set the minimum delay for the backoff.
    pub const fn with_min_delay(mut self, min_delay: Duration) -> Self {
        self.min_delay = min_delay;
        self
    }

    /// Set the maximum base delay for the backoff.
    ///
    /// The base delay is capped before jitter is added. With jitter enabled,
    /// the returned delay may exceed this value.
    pub const fn with_max_delay(mut self, max_delay: Duration) -> Self {
        self.max_delay = Some(max_delay);
        self
    }

    /// Set no maximum delay for the backoff.
    ///
    /// The delay will keep increasing.
    ///
    /// _The delay will saturate at `Duration::MAX` which is an **unrealistic** delay._
    pub const fn without_max_delay(mut self) -> Self {
        self.max_delay = None;
        self
    }

    /// Set the maximum number of attempts for the current backoff.
    ///
    /// The backoff will stop if the maximum number of attempts is reached.
    pub const fn with_max_times(mut self, max_times: usize) -> Self {
        self.max_times = Some(max_times);
        self
    }

    /// Set no maximum number of attempts for the current backoff.
    ///
    /// The backoff will not stop by itself.
    ///
    /// _The backoff could stop reaching `usize::MAX` attempts but this is **unrealistic**._
    pub const fn without_max_times(mut self) -> Self {
        self.max_times = None;
        self
    }

    /// Set the total delay for the backoff.
    ///
    /// The backoff will stop yielding sleep durations once the cumulative sleep time
    /// plus the next sleep duration would exceed `total_delay`. A duration that fits
    /// the remaining budget exactly is still yielded; a rejected duration exhausts
    /// the budget permanently.
    pub const fn with_total_delay(mut self, total_delay: Option<Duration>) -> Self {
        self.total_delay = total_delay;
        self
    }
}

impl BackoffBuilder for ExponentialBuilder {
    type Backoff = ExponentialBackoff;

    fn build(self) -> Self::Backoff {
        ExponentialBackoff {
            jitter: self.jitter,
            rng: if let Some(seed) = self.seed {
                fastrand::Rng::with_seed(seed)
            } else {
                #[cfg(feature = "std")]
                let rng = fastrand::Rng::new();

                #[cfg(not(feature = "std"))]
                let rng = fastrand::Rng::with_seed(super::RANDOM_SEED);

                rng
            },
            factor: self.factor,
            min_delay: self.min_delay,
            max_delay: self.max_delay,
            max_times: self.max_times,

            current_delay: None,
            attempts: 0,
            remaining_delay: self.total_delay,
            budget_exhausted: false,
        }
    }
}

impl BackoffBuilder for &ExponentialBuilder {
    type Backoff = ExponentialBackoff;

    fn build(self) -> Self::Backoff {
        (*self).build()
    }
}

/// ExponentialBackoff provides a delay with exponential retries.
///
/// This backoff strategy is constructed by [`ExponentialBuilder`].
#[doc(hidden)]
#[derive(Debug)]
pub struct ExponentialBackoff {
    jitter: bool,
    rng: fastrand::Rng,
    factor: f32,
    min_delay: Duration,
    max_delay: Option<Duration>,
    max_times: Option<usize>,
    remaining_delay: Option<Duration>,

    current_delay: Option<Duration>,
    attempts: usize,
    budget_exhausted: bool,
}

impl Iterator for ExponentialBackoff {
    type Item = Duration;

    fn next(&mut self) -> Option<Self::Item> {
        // A rejected candidate exhausts the budget permanently. Later jittered
        // candidates may be smaller, but they must not revive the backoff.
        if self.budget_exhausted {
            return None;
        }
        if self.attempts >= self.max_times.unwrap_or(usize::MAX) {
            return None;
        }
        self.attempts += 1;

        let mut tmp_cur = match self.current_delay {
            None => {
                // The first retry is also subject to the base delay cap.
                self.max_delay
                    .map_or(self.min_delay, |max_delay| self.min_delay.min(max_delay))
            }
            Some(mut cur) => {
                // If current delay larger than max delay, we should stop increment anymore.
                if let Some(max_delay) = self.max_delay {
                    if cur < max_delay {
                        cur = saturating_mul(cur, self.factor);
                    }
                    if cur > max_delay {
                        cur = max_delay;
                    }
                } else {
                    cur = saturating_mul(cur, self.factor);
                }
                cur
            }
        };

        let current_delay = tmp_cur;
        // If jitter is enabled, add random jitter based on min delay.
        if self.jitter {
            tmp_cur = tmp_cur.saturating_add(saturating_mul(tmp_cur, self.rng.f32()));
        }

        // Reject the delay if it would exceed the remaining budget. Working with
        // the remaining budget instead of a cumulative sum keeps this check free
        // of overflow: the subtraction below is safe because `tmp_cur <= remaining`.
        if let Some(remaining) = self.remaining_delay {
            if tmp_cur > remaining {
                self.budget_exhausted = true;
                return None;
            }
            self.remaining_delay = Some(remaining - tmp_cur);
        }

        self.current_delay = Some(current_delay);

        Some(tmp_cur)
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use core::time::Duration;

    #[cfg(target_arch = "wasm32")]
    use wasm_bindgen_test::wasm_bindgen_test as test;

    use crate::BackoffBuilder;
    use crate::ExponentialBuilder;

    const TEST_BUILDER: ExponentialBuilder = ExponentialBuilder::new()
        .with_jitter()
        .with_factor(1.5)
        .with_min_delay(Duration::from_secs(2))
        .with_max_delay(Duration::from_secs(30))
        .with_max_times(5);

    #[test]
    fn test_exponential_default() {
        let mut exp = ExponentialBuilder::default().build();

        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(Some(Duration::from_secs(2)), exp.next());
        assert_eq!(Some(Duration::from_secs(4)), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_factor() {
        let mut exp = ExponentialBuilder::default().with_factor(1.5).build();

        assert_eq!(Some(Duration::from_secs_f32(1.0)), exp.next());
        assert_eq!(Some(Duration::from_secs_f32(1.5)), exp.next());
        assert_eq!(Some(Duration::from_secs_f32(2.25)), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_jitter() {
        let mut exp = ExponentialBuilder::default().with_jitter().build();

        let v = exp.next().expect("value must valid");
        assert!(v >= Duration::from_secs(1), "current: {v:?}");
        assert!(v < Duration::from_secs(2), "current: {v:?}");

        let v = exp.next().expect("value must valid");
        assert!(v >= Duration::from_secs(2), "current: {v:?}");
        assert!(v < Duration::from_secs(4), "current: {v:?}");

        let v = exp.next().expect("value must valid");
        assert!(v >= Duration::from_secs(4), "current: {v:?}");
        assert!(v < Duration::from_secs(8), "current: {v:?}");

        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_min_delay() {
        let mut exp = ExponentialBuilder::default()
            .with_min_delay(Duration::from_millis(500))
            .build();

        assert_eq!(Some(Duration::from_millis(500)), exp.next());
        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(Some(Duration::from_secs(2)), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_total_delay() {
        let mut exp = ExponentialBuilder::default()
            .with_min_delay(Duration::from_secs(1))
            .with_factor(1.0)
            .with_total_delay(Some(Duration::from_secs(3)))
            .with_max_times(5)
            .build();

        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_total_delay_exhaustion_is_terminal() {
        let builder = ExponentialBuilder::new()
            .with_min_delay(Duration::from_secs(1))
            .with_max_delay(Duration::from_secs(1))
            .with_jitter()
            .with_jitter_seed(0);

        // The base delay stays at 1s here, so these are the first two jittered
        // candidates a capped backoff would compute.
        let mut unlimited = builder.with_max_times(2).build();
        let first = unlimited.next().expect("first candidate");
        let second = unlimited.next().expect("second candidate");
        assert!(first > second, "seed must draw a smaller second candidate");

        // The first candidate exceeds the budget; the second would fit exactly.
        // A rejected budget must stay exhausted instead of yielding that candidate.
        let mut capped = builder.with_total_delay(Some(second)).build();
        assert_eq!(capped.next(), None);
        assert_eq!(capped.next(), None, "budget exhaustion must be terminal");
    }

    #[test]
    fn test_exponential_total_delay_rejects_overflowing_sum() {
        let delay = Duration::MAX / 2 + Duration::from_nanos(1);
        let mut exp = ExponentialBuilder::new()
            .with_min_delay(delay)
            .without_max_delay()
            .with_total_delay(Some(Duration::MAX))
            .with_max_times(3)
            .build();

        assert_eq!(exp.next(), Some(delay));
        assert_eq!(exp.next(), None);
        assert_eq!(exp.next(), None, "rejected budget must stay exhausted");
    }

    #[test]
    fn test_exponential_total_delay_accepts_exact_fit_at_duration_max() {
        let mut exp = ExponentialBuilder::new()
            .with_min_delay(Duration::MAX)
            .without_max_delay()
            .with_total_delay(Some(Duration::MAX))
            .with_max_times(2)
            .build();

        assert_eq!(exp.next(), Some(Duration::MAX));
        assert_eq!(exp.next(), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn test_exponential_total_delay_adjust_does_not_reactivate() {
        use alloc::vec::Vec;

        use crate::Retryable;

        let builder = ExponentialBuilder::new()
            .with_min_delay(Duration::from_secs(1))
            .with_max_delay(Duration::from_secs(1))
            .with_jitter()
            .with_jitter_seed(0);

        let mut unlimited = builder.with_max_times(2).build();
        let first = unlimited.next().expect("first candidate");
        let second = unlimited.next().expect("second candidate");
        assert!(first > second, "seed must draw a smaller second candidate");

        let mut candidates = Vec::new();
        let result = (|| async { Err::<(), _>("retry") })
            .retry(builder.with_total_delay(Some(second)))
            .sleep(|_| core::future::ready(()))
            .adjust(|_, candidate| {
                candidates.push(candidate);
                if candidates.len() == 1 {
                    Some(Duration::ZERO)
                } else {
                    candidate
                }
            })
            .await;

        assert_eq!(result, Err("retry"));
        assert_eq!(candidates, [None, None]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn test_exponential_total_delay_overflow_stops_in_retry() {
        use crate::Retryable;

        let delay = Duration::MAX / 2 + Duration::from_nanos(1);
        let result = (|| async { Err::<(), _>("retry") })
            .retry(
                ExponentialBuilder::new()
                    .with_min_delay(delay)
                    .without_max_delay()
                    .with_total_delay(Some(Duration::MAX)),
            )
            .sleep(|_| core::future::ready(()))
            .await;

        assert_eq!(result, Err("retry"));
    }

    #[test]
    fn test_exponential_no_max_times_with_default() {
        let mut exp = ExponentialBuilder::default()
            .with_min_delay(Duration::from_secs(1))
            .with_factor(1_f32)
            .without_max_times()
            .build();

        // to fully test we would need to call this `usize::MAX`
        // which seems unreasonable for a test as it would take too long...
        for _ in 0..10_000 {
            assert_eq!(Some(Duration::from_secs(1)), exp.next());
        }
    }

    #[test]
    fn test_exponential_max_delay_with_default() {
        let mut exp = ExponentialBuilder::default()
            .with_max_delay(Duration::from_secs(2))
            .build();

        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(Some(Duration::from_secs(2)), exp.next());
        assert_eq!(Some(Duration::from_secs(2)), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_no_max_delay_with_default() {
        let mut exp = ExponentialBuilder::default()
            .with_min_delay(Duration::from_secs(1))
            .with_factor(10_000_000_000_f32)
            .without_max_delay()
            .with_max_times(4)
            .build();

        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(Some(Duration::from_secs(10_000_000_000)), exp.next());
        assert_eq!(Some(Duration::MAX), exp.next());
        assert_eq!(Some(Duration::MAX), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_max_delay_without_default_1() {
        let mut exp = ExponentialBuilder {
            jitter: false,
            seed: Some(0x2fdb0020ffc7722b),
            factor: 10_000_000_000_f32,
            min_delay: Duration::from_secs(1),
            max_delay: None,
            max_times: None,
            total_delay: None,
        }
        .build();

        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(Some(Duration::from_secs(10_000_000_000)), exp.next());
        assert_eq!(Some(Duration::MAX), exp.next());
        assert_eq!(Some(Duration::MAX), exp.next());
    }

    #[test]
    fn test_exponential_max_delay_without_default_2() {
        let mut exp = ExponentialBuilder {
            jitter: true,
            seed: Some(0x2fdb0020ffc7722b),
            factor: 10_000_000_000_f32,
            min_delay: Duration::from_secs(10_000_000_000),
            max_delay: None,
            max_times: Some(2),
            total_delay: None,
        }
        .build();
        let v = exp.next().expect("value must valid");
        assert!(v >= Duration::from_secs(10_000_000_000), "current: {v:?}");
        assert!(v < Duration::from_secs(20_000_000_000), "current: {v:?}");
        assert_eq!(Some(Duration::MAX), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_max_delay_without_default_3() {
        let mut exp = ExponentialBuilder {
            jitter: false,
            seed: Some(0x2fdb0020ffc7722b),
            factor: 10_000_000_000_f32,
            min_delay: Duration::from_secs(10_000_000_000),
            max_delay: Some(Duration::from_secs(60_000_000_000)),
            max_times: Some(3),
            total_delay: None,
        }
        .build();
        assert_eq!(Some(Duration::from_secs(10_000_000_000)), exp.next());
        assert_eq!(Some(Duration::from_secs(60_000_000_000)), exp.next());
        assert_eq!(Some(Duration::from_secs(60_000_000_000)), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_max_times() {
        let mut exp = ExponentialBuilder::default().with_max_times(1).build();

        assert_eq!(Some(Duration::from_secs(1)), exp.next());
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_jitter_at_max_delay() {
        let max_delay = Duration::from_secs(1);
        let mut exp = ExponentialBuilder::new()
            .with_min_delay(max_delay)
            .with_max_delay(max_delay)
            .with_max_times(2)
            .with_jitter()
            .with_jitter_seed(7)
            .build();

        let first = exp.next().unwrap();
        let second = exp.next().unwrap();
        for delay in [first, second] {
            assert!(delay > max_delay);
            assert!(delay < Duration::from_secs(2));
        }
        assert_ne!(first, second);
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_jitter_saturates_at_duration_max() {
        let mut exp = ExponentialBuilder::new()
            .with_min_delay(Duration::MAX)
            .without_max_delay()
            .with_max_times(3)
            .with_jitter()
            .with_jitter_seed(7)
            .build();

        for _ in 0..3 {
            assert_eq!(Some(Duration::MAX), exp.next());
        }
    }

    #[test]
    fn test_exponential_exceeds_max_delay() {
        const MAX_DELAY: Duration = Duration::from_millis(600);

        let mut exp = ExponentialBuilder::new()
            .with_max_times(2)
            .with_max_delay(MAX_DELAY)
            .build();

        assert_eq!(
            Some(MAX_DELAY),
            exp.next(),
            "Max delay should be greater than or equal to the next wait time",
        );
        assert_eq!(
            Some(MAX_DELAY),
            exp.next(),
            "Max delay should be greater than or equal to the next wait time"
        );
        assert_eq!(None, exp.next());
    }

    #[test]
    fn test_exponential_min_delay_larger_than_max() {
        const MAX_DELAY: Duration = Duration::from_millis(500);
        const MIN_DELAY: Duration = Duration::from_secs(5);

        let mut exp = ExponentialBuilder::new()
            .with_max_times(2)
            .with_max_delay(MAX_DELAY)
            .with_min_delay(MIN_DELAY)
            .build();

        assert_eq!(
            Some(MAX_DELAY),
            exp.next(),
            "Max delay should be greater than or equal to the next wait time"
        );
        assert_eq!(Some(MAX_DELAY), exp.next());
        assert_eq!(None, exp.next());
    }

    // allow assertions on constants because they are not optimized out by unit tests
    #[allow(clippy::assertions_on_constants)]
    #[test]
    fn test_exponential_const_builder() {
        assert!(TEST_BUILDER.jitter);
        assert_eq!(TEST_BUILDER.factor, 1.5);
        assert_eq!(TEST_BUILDER.min_delay, Duration::from_secs(2));
        assert_eq!(TEST_BUILDER.max_delay, Some(Duration::from_secs(30)));
        assert_eq!(TEST_BUILDER.max_times, Some(5));
    }
}
