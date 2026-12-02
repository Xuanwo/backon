use core::time::Duration;

use crate::backoff::BackoffBuilder;
use crate::backoff::saturating_mul;

/// FibonacciBuilder is used to build a [`FibonacciBackoff`] which offers a delay with Fibonacci-based retries.
///
/// # Default
///
/// - jitter: false
/// - min_delay: 1s
/// - max_delay: 60s
/// - max_times: 3
///
/// # Examples
///
/// ```no_run
/// use anyhow::Result;
/// use backon::FibonacciBuilder;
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
///         .retry(FibonacciBuilder::default())
///         .sleep(tokio::time::sleep)
///         .await?;
///     println!("fetch succeeded: {}", content);
///
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, Copy)]
pub struct FibonacciBuilder {
    jitter: bool,
    seed: Option<u64>,
    min_delay: Duration,
    max_delay: Option<Duration>,
    max_times: Option<usize>,
    total_delay: Option<Duration>,
}

impl Default for FibonacciBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl FibonacciBuilder {
    /// Create a new `FibonacciBuilder` with default values.
    pub const fn new() -> Self {
        Self {
            jitter: false,
            seed: None,
            min_delay: Duration::from_secs(1),
            max_delay: Some(Duration::from_secs(60)),
            max_times: Some(3),
            total_delay: None,
        }
    }

    /// Set the jitter for the backoff.
    ///
    /// When jitter is enabled, [`FibonacciBackoff`] will add a random jitter within `(0, current_delay)` of the delay.
    pub const fn with_jitter(mut self) -> Self {
        self.jitter = true;
        self
    }

    /// Set the seed value for the jitter random number generator. If no seed is given, a random seed is used in std and default seed is used in no_std.
    pub fn with_jitter_seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    /// Set the minimum delay for the backoff.
    pub const fn with_min_delay(mut self, min_delay: Duration) -> Self {
        self.min_delay = min_delay;
        self
    }

    /// Set the maximum base delay for the backoff.
    ///
    /// The first base delay is always `min_delay`, even when it exceeds
    /// `max_delay`. Later base delays are capped at `max_delay` before jitter is
    /// added. With jitter enabled, the returned delay may exceed `max_delay`.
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
    /// The backoff stops permanently once the next sleep duration would exceed
    /// the remaining total delay. A duration that fits the remaining budget
    /// exactly is still yielded, and the backoff then stops: after the budget
    /// has been consumed it never yields again, not even `Duration::ZERO`. With
    /// a zero budget and a zero minimum delay, a single zero duration is
    /// yielded before the backoff stops.
    pub const fn with_total_delay(mut self, total_delay: Option<Duration>) -> Self {
        self.total_delay = total_delay;
        self
    }
}

impl BackoffBuilder for FibonacciBuilder {
    type Backoff = FibonacciBackoff;

    fn build(self) -> Self::Backoff {
        FibonacciBackoff {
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
            min_delay: self.min_delay,
            max_delay: self.max_delay,
            max_times: self.max_times,
            remaining_delay: self.total_delay,

            previous_delay: None,
            current_delay: None,
            attempts: 0,
            budget_exhausted: false,
        }
    }
}

impl BackoffBuilder for &FibonacciBuilder {
    type Backoff = FibonacciBackoff;

    fn build(self) -> Self::Backoff {
        (*self).build()
    }
}

/// FibonacciBackoff offers a delay with Fibonacci-based retries.
///
/// This backoff strategy is constructed by [`FibonacciBuilder`].
#[doc(hidden)]
#[derive(Debug)]
pub struct FibonacciBackoff {
    jitter: bool,
    rng: fastrand::Rng,
    min_delay: Duration,
    max_delay: Option<Duration>,
    max_times: Option<usize>,
    remaining_delay: Option<Duration>,

    previous_delay: Option<Duration>,
    current_delay: Option<Duration>,
    attempts: usize,
    budget_exhausted: bool,
}

impl Iterator for FibonacciBackoff {
    type Item = Duration;

    fn next(&mut self) -> Option<Self::Item> {
        // Once a delay is rejected for exceeding the total delay budget, the
        // backoff stays exhausted permanently, even if the caller adjusts the
        // candidate delay before sleeping.
        if self.budget_exhausted {
            return None;
        }
        if self.attempts >= self.max_times.unwrap_or(usize::MAX) {
            return None;
        }
        self.attempts += 1;

        let next = match self.current_delay {
            None => {
                // If current_delay is None, it's must be the first time to retry.
                let mut next = self.min_delay;
                self.current_delay = Some(next);

                // If jitter is enabled, add random jitter based on the base delay.
                if self.jitter {
                    next = next.saturating_add(saturating_mul(next, self.rng.f32()));
                }

                next
            }
            Some(cur) => {
                let mut next = cur;

                // If current delay larger than max delay, we should stop increment anymore.
                if next < self.max_delay.unwrap_or(Duration::MAX) {
                    if let Some(prev) = self.previous_delay {
                        next = next.saturating_add(prev);
                    }
                    self.previous_delay = Some(cur);
                }

                // Clamp to max_delay so a Fibonacci step can never overshoot.
                if let Some(max_delay) = self.max_delay {
                    if next > max_delay {
                        next = max_delay;
                    }
                }
                self.current_delay = Some(next);

                // If jitter is enabled, add random jitter based on the base delay.
                if self.jitter {
                    next = next.saturating_add(saturating_mul(next, self.rng.f32()));
                }

                next
            }
        };

        // Reject the delay if it would exceed the remaining budget. Working with
        // the remaining budget instead of a cumulative sum keeps the check free
        // of overflow: the subtraction below is safe because `next <= remaining`.
        if let Some(remaining) = self.remaining_delay {
            if next > remaining {
                self.budget_exhausted = true;
                return None;
            }
            self.remaining_delay = Some(remaining - next);
            // An exact fit consumes the budget completely: the backoff stops
            // permanently even if a later candidate would be `Duration::ZERO`.
            if self.remaining_delay == Some(Duration::ZERO) {
                self.budget_exhausted = true;
            }
        }

        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    #[cfg(target_family = "wasm")]
    use wasm_bindgen_test::wasm_bindgen_test as test;

    use super::*;
    use crate::ConstantBuilder;

    extern crate alloc;
    use alloc::vec::Vec;

    const TEST_BUILDER: FibonacciBuilder = FibonacciBuilder::new()
        .with_jitter()
        .with_min_delay(Duration::from_secs(2))
        .with_max_delay(Duration::from_secs(30))
        .with_max_times(5);

    #[test]
    fn test_fibonacci_default() {
        let mut fib = FibonacciBuilder::default().build();

        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(2)), fib.next());
        assert_eq!(None, fib.next());
    }

    fn jittered_constant_delays(delay: Duration, seed: u64, max_times: usize) -> Vec<Duration> {
        ConstantBuilder::new()
            .with_delay(delay)
            .with_max_times(max_times)
            .with_jitter()
            .with_jitter_seed(seed)
            .build()
            .collect()
    }

    #[test]
    fn test_fibonacci_jitter_scales_with_current_delay() {
        let min_delay = Duration::from_millis(100);
        let seed = 7;
        let mut fib = FibonacciBuilder::new()
            .with_min_delay(min_delay)
            .with_max_delay(Duration::from_secs(60))
            .with_max_times(4)
            .with_jitter()
            .with_jitter_seed(seed)
            .build();

        let first = fib.next().expect("first retry");
        assert!(
            first >= min_delay && first < min_delay * 2,
            "current: {first:?}"
        );

        let second = fib.next().expect("second retry");
        assert!(
            second >= min_delay && second < min_delay * 2,
            "current: {second:?}"
        );

        // A constant backoff with the same seed draws the same jitter fractions.
        // Its base delay matches the Fibonacci candidate's base, so the delays
        // must match; min_delay-based jitter would produce a smaller value.
        let third_base = Duration::from_millis(200);
        let reference = jittered_constant_delays(third_base, seed, 3);
        assert!(
            reference[2] > third_base + Duration::from_millis(1),
            "seed must witness later jitter: {reference:?}"
        );
        let third = fib.next().expect("third retry");
        assert_eq!(third, reference[2], "jitter must scale with {third_base:?}");

        let fourth_base = Duration::from_millis(300);
        let reference = jittered_constant_delays(fourth_base, seed, 4);
        let fourth = fib.next().expect("fourth retry");
        assert_eq!(
            fourth, reference[3],
            "jitter must scale with {fourth_base:?}"
        );
    }

    #[test]
    fn test_fibonacci_jitter_uses_capped_base() {
        let min_delay = Duration::from_secs(1);
        let max_delay = Duration::from_secs(2);
        let seed = 3;
        let mut fib = FibonacciBuilder::new()
            .with_min_delay(min_delay)
            .with_max_delay(max_delay)
            .with_max_times(7)
            .with_jitter()
            .with_jitter_seed(seed)
            .build();

        let first = fib.next().expect("first retry");
        assert!(
            first >= min_delay && first < max_delay,
            "current: {first:?}"
        );

        let second = fib.next().expect("second retry");
        assert!(
            second >= min_delay && second < max_delay,
            "current: {second:?}"
        );

        let reference = jittered_constant_delays(max_delay, seed, 7);
        assert!(
            reference[3] > max_delay + min_delay,
            "seed must witness jitter above min_delay on the cap: {reference:?}"
        );
        let capped: Vec<_> = fib.collect();
        assert_eq!(capped.len(), 5);
        for (retry, (delay, expected)) in capped.iter().zip(&reference[2..]).enumerate() {
            assert_eq!(
                delay,
                expected,
                "retry {} must use the capped base",
                retry + 3
            );
        }
    }

    #[test]
    fn test_fibonacci_jitter_saturates_extreme_base() {
        let min_delay = Duration::MAX / 2 + Duration::from_nanos(1);
        let mut fib = FibonacciBuilder::new()
            .with_min_delay(min_delay)
            .without_max_delay()
            .with_max_times(3)
            .with_jitter()
            .with_jitter_seed(0)
            .build();

        let first = fib.next().expect("first retry");
        let second = fib.next().expect("second retry");
        assert!(
            first >= min_delay && first < Duration::MAX,
            "current: {first:?}"
        );
        assert!(
            second >= min_delay && second < Duration::MAX,
            "current: {second:?}"
        );
        assert_eq!(fib.next(), Some(Duration::MAX));
        assert_eq!(fib.next(), None);
    }

    #[test]
    fn test_fibonacci_max_delay_below_min_delay() {
        let mut fib = FibonacciBuilder::new()
            .with_min_delay(Duration::from_secs(5))
            .with_max_delay(Duration::from_secs(2))
            .with_max_times(4)
            .build();

        assert_eq!(Some(Duration::from_secs(5)), fib.next());
        assert_eq!(Some(Duration::from_secs(2)), fib.next());
        assert_eq!(Some(Duration::from_secs(2)), fib.next());
        assert_eq!(Some(Duration::from_secs(2)), fib.next());
        assert_eq!(None, fib.next());
    }

    #[test]
    fn test_fibonacci_min_delay() {
        let mut fib = FibonacciBuilder::default()
            .with_min_delay(Duration::from_millis(500))
            .build();

        assert_eq!(Some(Duration::from_millis(500)), fib.next());
        assert_eq!(Some(Duration::from_millis(500)), fib.next());
        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(None, fib.next());
    }

    #[test]
    fn test_fibonacci_max_delay() {
        let mut fib = FibonacciBuilder::default()
            .with_max_times(4)
            .with_max_delay(Duration::from_secs(2))
            .build();

        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(2)), fib.next());
        assert_eq!(Some(Duration::from_secs(2)), fib.next());
        assert_eq!(None, fib.next());
    }

    #[test]
    fn test_fibonacci_max_delay_clamp() {
        let mut fib = FibonacciBuilder::default()
            .with_max_times(7)
            .with_max_delay(Duration::from_secs(4))
            .build();

        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(2)), fib.next());
        assert_eq!(Some(Duration::from_secs(3)), fib.next());
        assert_eq!(Some(Duration::from_secs(4)), fib.next());
        assert_eq!(Some(Duration::from_secs(4)), fib.next());
        assert_eq!(Some(Duration::from_secs(4)), fib.next());
        assert_eq!(None, fib.next());
    }

    #[test]
    fn test_fibonacci_no_max_delay() {
        let mut fib = FibonacciBuilder::default()
            .with_max_times(4)
            .with_min_delay(Duration::from_secs(10_000_000_000_000_000_000))
            .without_max_delay()
            .build();

        assert_eq!(
            Some(Duration::from_secs(10_000_000_000_000_000_000)),
            fib.next()
        );
        assert_eq!(
            Some(Duration::from_secs(10_000_000_000_000_000_000)),
            fib.next()
        );
        assert_eq!(Some(Duration::MAX), fib.next());
        assert_eq!(Some(Duration::MAX), fib.next());
        assert_eq!(None, fib.next());
    }

    #[test]
    fn test_fibonacci_total_delay() {
        let mut fib = FibonacciBuilder::default()
            .with_min_delay(Duration::from_secs(1))
            .with_total_delay(Some(Duration::from_secs(3)))
            .with_max_times(5)
            .build();

        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(None, fib.next());
    }

    #[test]
    fn test_fibonacci_total_delay_accounts_for_later_jitter() {
        let min_delay = Duration::from_millis(100);
        let seed = 7;
        let builder = FibonacciBuilder::new()
            .with_min_delay(min_delay)
            .with_max_delay(Duration::from_secs(60))
            .without_max_times()
            .with_jitter()
            .with_jitter_seed(seed);

        let mut unlimited = builder.build();
        let first = unlimited.next().expect("first retry");
        let second = unlimited.next().expect("second retry");

        // The reference draws the same third jitter fraction as the Fibonacci
        // backoff, so this is the delay that must be compared against the budget.
        let third_base = Duration::from_millis(200);
        let reference = jittered_constant_delays(third_base, seed, 3);
        let third = reference[2];
        assert!(
            third > third_base + Duration::from_millis(10),
            "seed must witness later jitter: {reference:?}"
        );

        // Leave one millisecond less than the full third delay. The old
        // min_delay-scaled jitter would still fit; the current-base jitter must not.
        let total_delay = first + second + third - Duration::from_millis(1);
        let mut capped = builder.with_total_delay(Some(total_delay)).build();
        assert_eq!(capped.next(), Some(first));
        assert_eq!(capped.next(), Some(second));
        assert_eq!(capped.next(), None);
        assert_eq!(capped.next(), None, "budget exhaustion must be terminal");
    }

    #[test]
    fn test_fibonacci_total_delay_exhaustion_is_terminal() {
        let builder = FibonacciBuilder::new().with_jitter().with_jitter_seed(0);
        let mut unlimited = builder.build();
        let first = unlimited.next().unwrap();
        let second = unlimited.next().unwrap();
        assert!(first > second, "select a seed with a smaller second delay");

        let mut capped = builder.with_total_delay(Some(second)).build();
        assert_eq!(capped.next(), None);
        assert_eq!(capped.next(), None, "budget exhaustion must be terminal");
    }

    #[test]
    fn test_fibonacci_total_delay_accepts_exact_fit() {
        let fib = FibonacciBuilder::new()
            .without_max_times()
            .with_total_delay(Some(Duration::from_secs(4)))
            .build();

        assert_eq!(
            fib.collect::<Vec<_>>(),
            [
                Duration::from_secs(1),
                Duration::from_secs(1),
                Duration::from_secs(2)
            ]
        );
    }

    #[test]
    fn test_fibonacci_total_delay_rejects_overflowing_sum() {
        let delay = Duration::MAX / 2 + Duration::from_nanos(1);
        let mut backoff = FibonacciBuilder::new()
            .with_min_delay(delay)
            .without_max_delay()
            .with_total_delay(Some(Duration::MAX))
            .build();

        assert_eq!(backoff.next(), Some(delay));
        assert_eq!(backoff.next(), None);
    }

    #[test]
    fn test_fibonacci_total_delay_max_exact_fit() {
        let mut backoff = FibonacciBuilder::new()
            .with_min_delay(Duration::MAX)
            .without_max_delay()
            .with_total_delay(Some(Duration::MAX))
            .build();

        assert_eq!(backoff.next(), Some(Duration::MAX));
        assert_eq!(backoff.next(), None);
        assert_eq!(backoff.next(), None);
    }

    #[test]
    fn test_fibonacci_total_delay_max_exact_fit_with_jitter() {
        let mut backoff = FibonacciBuilder::new()
            .with_min_delay(Duration::MAX)
            .without_max_delay()
            .with_jitter()
            .with_jitter_seed(0)
            .with_total_delay(Some(Duration::MAX))
            .build();

        assert_eq!(backoff.next(), Some(Duration::MAX));
        assert_eq!(backoff.next(), None);
        assert_eq!(backoff.next(), None);
    }

    #[test]
    fn test_fibonacci_total_delay_jitter_saturates_before_rejection() {
        let mut backoff = FibonacciBuilder::new()
            .with_min_delay(Duration::MAX)
            .without_max_delay()
            .with_jitter()
            .with_jitter_seed(0)
            .with_total_delay(Some(Duration::from_secs(1)))
            .build();

        assert_eq!(backoff.next(), None);
        assert_eq!(backoff.next(), None);
    }

    #[test]
    fn test_fibonacci_total_delay_zero_budget_rejects_positive_candidate() {
        let mut backoff = FibonacciBuilder::new()
            .with_total_delay(Some(Duration::ZERO))
            .without_max_times()
            .build();

        assert_eq!(backoff.next(), None);
        assert_eq!(backoff.next(), None);
    }

    #[test]
    fn test_fibonacci_total_delay_zero_candidate_exact_fit_stops() {
        let mut backoff = FibonacciBuilder::new()
            .with_min_delay(Duration::ZERO)
            .with_total_delay(Some(Duration::ZERO))
            .without_max_times()
            .build();

        assert_eq!(backoff.next(), Some(Duration::ZERO));
        assert_eq!(
            backoff.next(),
            None,
            "the docs promise a permanent stop after an exact fit"
        );
    }

    #[test]
    fn test_fibonacci_total_delay_positive_exact_fit_stops_on_zero_candidate() {
        let one_second = Duration::from_secs(1);
        let mut backoff = FibonacciBuilder::new()
            .with_min_delay(one_second)
            .with_max_delay(Duration::ZERO)
            .with_total_delay(Some(one_second))
            .without_max_times()
            .build();

        assert_eq!(backoff.next(), Some(one_second));
        assert_eq!(
            backoff.next(),
            None,
            "the docs promise a permanent stop after an exact fit"
        );
    }

    #[cfg(not(target_family = "wasm"))]
    #[tokio::test]
    async fn test_fibonacci_total_delay_adjust_does_not_reactivate() {
        use crate::Retryable;

        let builder = FibonacciBuilder::new()
            .with_jitter()
            .with_jitter_seed(0)
            .with_total_delay(Some(Duration::from_millis(1100)));
        let mut candidates = Vec::new();
        let result = (|| async { Err::<(), _>("retry") })
            .retry(builder)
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

    #[test]
    fn test_fibonacci_max_times() {
        let mut fib = FibonacciBuilder::default().with_max_times(6).build();

        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(1)), fib.next());
        assert_eq!(Some(Duration::from_secs(2)), fib.next());
        assert_eq!(Some(Duration::from_secs(3)), fib.next());
        assert_eq!(Some(Duration::from_secs(5)), fib.next());
        assert_eq!(Some(Duration::from_secs(8)), fib.next());
        assert_eq!(None, fib.next());
    }

    #[test]
    fn test_fibonacci_no_max_times() {
        let mut fib = FibonacciBuilder::default()
            .with_min_delay(Duration::from_secs(0))
            .without_max_times()
            .build();

        // to fully test we would need to call this `usize::MAX`
        // which seems unreasonable for a test as it would take too long...
        for _ in 0..10_000 {
            assert_eq!(Some(Duration::from_secs(0)), fib.next());
        }
    }

    // allow assertions on constants because they are not optimized out by unit tests
    #[allow(clippy::assertions_on_constants)]
    #[test]
    fn test_fibonacci_const_builder() {
        assert!(TEST_BUILDER.jitter);
        assert_eq!(TEST_BUILDER.min_delay, Duration::from_secs(2));
        assert_eq!(TEST_BUILDER.max_delay, Some(Duration::from_secs(30)));
        assert_eq!(TEST_BUILDER.max_times, Some(5));
    }
}
