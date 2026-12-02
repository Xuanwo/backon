Retry against a retry budget shared between independent calls.

The budget belongs to the caller and is shared across retry chains. `adjust`
charges one unit for every retry the backoff actually schedules (`Some(delay)`),
and returns `None` once the budget is exhausted, so retrying stops even though
the backoff would still allow more attempts. When the backoff itself runs out
(`None`), no retry is scheduled and nothing is charged.
```rust
use core::time::Duration;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use backon::ConstantBuilder;
use backon::Retryable;

/// A retry budget shared by independent retry chains, charged once per retry.
struct RetryBudget {
    remaining: Mutex<usize>,
}

impl RetryBudget {
    /// Create a budget that allows `total` retries in total.
    fn new(total: usize) -> Self {
        Self {
            remaining: Mutex::new(total),
        }
    }

    /// Charge one retry from the budget, returning `false` once it is exhausted.
    fn try_charge(&self) -> bool {
        let mut remaining = self.remaining.lock().unwrap();
        if *remaining == 0 {
            return false;
        }

        *remaining -= 1;
        true
    }

    /// The number of retries still available.
    fn remaining(&self) -> usize {
        *self.remaining.lock().unwrap()
    }
}

/// A flaky remote call that fails `failures` times before succeeding.
async fn flaky_call(name: &str, attempts: &AtomicUsize, failures: usize) -> Result<()> {
    let attempt = attempts.fetch_add(1, Ordering::Relaxed) + 1;
    if attempt <= failures {
        println!("{name}: attempt {attempt} failed");
        return Err(anyhow::anyhow!("{name} is temporarily unavailable"));
    }

    println!("{name}: attempt {attempt} succeeded");
    Ok(())
}

/// Retry one call against the shared budget.
async fn retry_with_budget(budget: Arc<RetryBudget>, name: &str) -> Result<()> {
    let attempts = AtomicUsize::new(0);

    (|| flaky_call(name, &attempts, 2))
        .retry(
            ConstantBuilder::default()
                .with_delay(Duration::from_millis(1))
                .with_max_times(5),
        )
        .sleep(tokio::time::sleep)
        .adjust(|_err, dur| match dur {
            // The backoff scheduled a retry: charge the budget and retry.
            Some(delay) => {
                if budget.try_charge() {
                    println!(
                        "{name}: retry scheduled, {} retries left",
                        budget.remaining()
                    );
                    Some(delay)
                } else {
                    // The budget is exhausted: stop retrying.
                    println!("{name}: retry budget exhausted");
                    None
                }
            }
            // The backoff itself ran out of attempts: stop without charging.
            None => None,
        })
        .await
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    // The caller owns the budget; independent calls share it.
    let budget = Arc::new(RetryBudget::new(3));

    let user = retry_with_budget(budget.clone(), "fetch_user").await;
    let order = retry_with_budget(budget.clone(), "fetch_order").await;

    println!("fetch_user: {:?}", user);
    println!("fetch_order: {:?}", order);
    println!("retries left: {}", budget.remaining());

    Ok(())
}
```
