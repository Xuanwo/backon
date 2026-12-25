# backon-macros &emsp; [![Build Status]][actions] [![Latest Version]][crates.io]

[Build Status]: https://img.shields.io/github/actions/workflow/status/Xuanwo/backon/ci.yml?branch=main
[actions]: https://github.com/Xuanwo/backon/actions?query=branch%3Amain
[Latest Version]: https://img.shields.io/crates/v/backon-macros.svg
[crates.io]: https://crates.io/crates/backon-macros

Attribute macros that make [`backon`](https://crates.io/crates/backon) retry APIs feel like native syntax.

- **Fluent ergonomics**: Mark a function with `#[backon]` and reuse the builder-style retry API without writing closures.
- **Async & sync aware**: The macro inspects your signature to choose between `Retryable` and `BlockingRetryable`.
- **Configurable**: Opt into custom backoff strategies, sleepers, filters, notifications, or context capture with simple arguments.

---

## Installation

Add both `backon` and `backon-macros` to your `Cargo.toml`:

```toml
[dependencies]
backon = "1"
backon-macros = "1"
```

## Usage

Annotate any free function or inherent method (taking `&self`) with `#[backon]`. The macro rewrites the body so it runs inside a retry loop using the `backon` primitives.

```rust
use std::time::Duration;

use anyhow::Result;
use backon::TokioSleeper;
use backon_macros::backon;

fn is_temporary(err: &anyhow::Error) -> bool {
    err.to_string() == "temporary"
}

fn log_retry(err: &anyhow::Error, dur: Duration) {
    println!("retrying {err:?} after {dur:?}");
}

#[backon(
    backoff = backon::ExponentialBuilder::default,
    sleep = TokioSleeper,
    when = is_temporary,
    notify = log_retry
)]
async fn fetch_data() -> Result<String> {
    Ok("value".to_string())
}
```

### Parameters

| Argument | Description |
| --- | --- |
| `backoff = path` | Builder function that returns the backoff strategy. Defaults to `backon::ExponentialBuilder::default`. |
| `sleep = path` | Sleeper implementation for async or blocking retries. |
| `when = path` | Predicate used to decide if an error should trigger another attempt. |
| `notify = path` | Callback invoked before sleeping. |
| `adjust = path` | Async-only hook that can modify the next delay. |
| `context = true` | Capture arguments into a context tuple for `RetryableWithContext`. Use when the closure would otherwise borrow values that cannot cross await points. |

### Context mode

`context = true` is available for free functions and methods without receivers. It cannot be combined with `self`, `&self` or `&mut self` methods; those cases must still use manual `RetryableWithContext` until dedicated support is added.

## Examples

Try the ready-to-run programs under [`examples/`](./examples) with `cargo run --example ...` for async, blocking, and method-based workflows. For more exhaustive coverage, check the [trybuild tests](./tests/cases).

## Limitations

- Methods that take `&mut self` or own `self` are currently rejected with a compile-time error; write manual retry loops for now.
- The macro does not support arbitrary patterns in parameter position—each argument must bind to an identifier.
- The generated code depends on the `backon` crate at runtime; ensure both crates are included in your workspace.
- The body of a `#[backon(context = true)]` function can't use `?` or `return` directly, because each attempt has to hand the context back after the body runs. Scope early exits with `async { ... }.await`, or with `(|| { ... })()` in a blocking function:

  ```rust
  use std::num::ParseIntError;

  use backon_macros::backon;

  #[backon(context = true)]
  async fn parse(value: String) -> Result<u32, ParseIntError> {
      async {
          let parsed = value.parse::<u32>()?;
          Ok(parsed)
      }
      .await
  }

  #[backon(context = true)]
  fn parse_blocking(value: String) -> Result<u32, ParseIntError> {
      (|| {
          if value.is_empty() {
              return Ok(0);
          }
          value.parse()
      })()
  }
  ```

  Both can borrow the context, so the future may no longer be `Send`, and moving an argument and then assigning it again may not compile. For more complex cases, use `RetryableWithContext` by hand.

## License

Licensed under <a href="../LICENSE">Apache License, Version 2.0</a>.
