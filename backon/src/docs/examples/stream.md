Continue reading a fallible stream after an error.

Use this pattern when the source can keep producing items after an error and
callers can safely skip those errors. Each retry calls `next()` again on the
same stream. The previous error item has already been consumed. If the next
call returns `None`, the wrapper ends without yielding that error. A caller
that needs to distinguish a terminal error from normal EOF should preserve
that error.

`RetryableWithContext` carries the stream between attempts. Calling `transpose()`
turns `Option<Result<T, E>>` into `Result<Option<T>, E>`, so BackON retries an
error and stops on either an item or EOF. If the backoff runs out while reading
errors, the wrapper yields the last error and starts a fresh budget for the
next read.

```rust
use std::time::Duration;

use anyhow::{Result, anyhow};
use backon::{ConstantBuilder, RetryableWithContext};
use futures_util::Stream;
use futures_util::StreamExt;
use futures_util::stream;

/// Read one item, retrying while `next` returns an error.
async fn next_with_retry<S, T, E>(
    stream: S,
    backoff: ConstantBuilder,
) -> (S, Option<Result<T, E>>)
where
    S: Stream<Item = Result<T, E>> + Unpin,
{
    let (stream, result) = (|mut stream: S| async move {
        // `None` becomes `Ok(None)`, so EOF is returned without retrying.
        // `Some(Err(_))` becomes `Err(_)` and is handled by the backoff.
        let result = stream.next().await.transpose();
        (stream, result)
    })
    .retry(backoff)
    .sleep(tokio::time::sleep)
    .context(stream)
    .await;

    // Turn `Result<Option<T>, E>` back into `Option<Result<T, E>>`.
    (stream, result.transpose())
}

/// Turn a fallible stream into a stream that retries each read.
fn retry_stream<S, T, E>(
    stream: S,
    backoff: ConstantBuilder,
) -> impl Stream<Item = Result<T, E>>
where
    S: Stream<Item = Result<T, E>> + Unpin,
{
    stream::unfold((stream, backoff), |(stream, backoff)| async move {
        let (stream, result) = next_with_retry(stream, backoff).await;
        result.map(|result| (result, (stream, backoff)))
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    // Two retries are allowed after the initial attempt.
    let backoff = ConstantBuilder::default()
        .with_delay(Duration::from_millis(1))
        .with_max_times(2);

    // Recoverable errors are retried. EOF ends the stream.
    let source = stream::iter([
        Err(anyhow!("temporary read error")),
        Err(anyhow!("temporary read error")),
        Ok(1),
        Ok(2),
    ]);
    let items: Vec<Result<i32, anyhow::Error>> = retry_stream(source, backoff).collect().await;
    assert_eq!(items.len(), 2);
    assert_eq!(*items[0].as_ref().unwrap(), 1);
    assert_eq!(*items[1].as_ref().unwrap(), 2);

    // Once the backoff is exhausted, the last error is yielded as an item and
    // the stream remains usable for the next read.
    let source = stream::iter([
        Err(anyhow!("failure 1")),
        Err(anyhow!("failure 2")),
        Err(anyhow!("failure 3")),
        Ok(3),
    ]);
    let items: Vec<Result<i32, anyhow::Error>> = retry_stream(source, backoff).collect().await;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].as_ref().unwrap_err().to_string(), "failure 3");
    assert_eq!(*items[1].as_ref().unwrap(), 3);

    Ok(())
}
```
