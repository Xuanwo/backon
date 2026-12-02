Reuse one retry helper for several operations.

`Retryable` is implemented for any `FnMut() -> impl Future<Output = Result<T, E>>`,
so a project can keep its backoff builder, retry predicate, notification and
sleeper in one generic helper instead of repeating them at every call site. The
helper keeps the same result contract as a direct `.retry(...)` chain: it returns
the operation's value on success, and returns the operation's error when `when`
rejects it or the backoff is exhausted. `notify` runs only for an error that will
actually be retried, after a delay has been scheduled.

This is a local wrapper around the existing `Retryable` API, not a new
retry-policy type or a replacement for `.retry(builder)`.

```rust
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use backon::ExponentialBuilder;
use backon::Retryable;

/// An operation error with the service's retry classification.
#[derive(Debug)]
struct ApiError {
    message: String,
    retryable: bool,
}

impl ApiError {
    fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

/// Retry one operation with the shared policy.
async fn retry_call<T, F, Fut>(operation: F) -> Result<T, ApiError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, ApiError>>,
{
    operation
        .retry(
            ExponentialBuilder::default()
                .with_min_delay(Duration::from_millis(1))
                .with_max_delay(Duration::from_millis(10))
                .with_max_times(3),
        )
        // Only errors the service marks as retryable are retried.
        .when(|err: &ApiError| err.retryable)
        // Called once for each retry, after a delay has been scheduled.
        .notify(|err: &ApiError, delay: Duration| {
            println!("retrying after {delay:?}: {err}");
        })
        .sleep(tokio::time::sleep)
        .await
}

/// Fails twice, then succeeds.
async fn fetch_user(attempts: &AtomicUsize) -> Result<String, ApiError> {
    let attempt = attempts.fetch_add(1, Ordering::Relaxed) + 1;
    if attempt <= 2 {
        return Err(ApiError::retryable("user service is unavailable"));
    }

    Ok("alice".to_string())
}

/// Always fails with a retryable error, so the helper exhausts its backoff.
async fn fetch_order(attempts: &AtomicUsize) -> Result<String, ApiError> {
    let attempt = attempts.fetch_add(1, Ordering::Relaxed) + 1;
    Err(ApiError::retryable(format!(
        "order service is unavailable (attempt {attempt})"
    )))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), ApiError> {
    // The first operation succeeds after two retries.
    let user_attempts = AtomicUsize::new(0);
    let user = retry_call(|| fetch_user(&user_attempts)).await?;
    assert_eq!(user, "alice");
    assert_eq!(user_attempts.load(Ordering::Relaxed), 3);

    // The second operation keeps failing. Once the backoff is exhausted, the
    // helper returns the last error from the operation.
    let order_attempts = AtomicUsize::new(0);
    let error = retry_call(|| fetch_order(&order_attempts))
        .await
        .unwrap_err();
    assert_eq!(order_attempts.load(Ordering::Relaxed), 4);
    assert_eq!(
        error.to_string(),
        "order service is unavailable (attempt 4)"
    );

    Ok(())
}
```
