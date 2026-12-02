Retry an async closure.

Rust 1.85 stabilized async closures (`async || ...`). `Retryable` is
implemented for `FnMut() -> impl Future`, so an async closure can be retried
when it implements `FnMut`. The closure may borrow its environment, but it
cannot lend a mutable borrow of that environment to the returned future.

The async closure below only needs a shared borrow of `attempts`: it uses
`AtomicUsize` for interior mutability, so it implements `FnMut` and can be
passed to `retry` directly.

```rust
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use backon::ExponentialBuilder;
use backon::Retryable;

async fn fetch() -> anyhow::Result<()> {
    Err(anyhow::anyhow!("retryable"))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let attempts = AtomicUsize::new(0);
    let f = async || {
        attempts.fetch_add(1, Ordering::Relaxed);
        fetch().await
    };

    let result = f
        .retry(
            ExponentialBuilder::default()
                .with_max_times(3)
                .with_min_delay(Duration::from_millis(1)),
        )
        .sleep(tokio::time::sleep)
        .when(|err| err.to_string() == "retryable")
        .await;

    assert!(result.is_err());
    assert_eq!(attempts.load(Ordering::Relaxed), 4);
    Ok(())
}
```

When the future needs mutable access to captured state across `.await`, the
closure cannot implement `FnMut`, and lending `AsyncFnMut` retries are not
supported by the current `Retryable` contract. Move that state through each
attempt with `RetryableWithContext` instead. The closure receives the state,
returns it together with the result, and `context` passes it to the next
attempt.

```rust
use std::time::Duration;

use backon::ExponentialBuilder;
use backon::RetryableWithContext;

async fn fetch() -> anyhow::Result<()> {
    Err(anyhow::anyhow!("retryable"))
}

struct State {
    attempts: usize,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let state = State { attempts: 0 };

    let (state, result) = (|mut state: State| async move {
        state.attempts += 1;
        let result = fetch().await;
        (state, result)
    })
    .retry(
        ExponentialBuilder::default()
            .with_max_times(3)
            .with_min_delay(Duration::from_millis(1)),
    )
    .sleep(tokio::time::sleep)
    .context(state)
    .when(|err| err.to_string() == "retryable")
    .await;

    assert!(result.is_err());
    assert_eq!(state.attempts, 4);
    Ok(())
}
```
