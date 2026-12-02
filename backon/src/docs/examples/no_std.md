Retry an async function in a `no_std` environment with [Embassy] as the async
runtime.

`backon`'s default features pull in `std` and the sleepers built on `std` or
`tokio`, so a `no_std` binary disables them and enables `embassy-sleep` instead.
`EmbassySleeper` sleeps through [`embassy-time`], which requires a time driver.
A chip HAL provides one; this example uses the RP2040 timer through
`embassy-rp`'s `time-driver` feature.

[Embassy]: https://embassy.dev
[`embassy-time`]: https://docs.rs/embassy-time

`Cargo.toml`:

```toml
[dependencies]
backon = { version = "1", default-features = false, features = ["embassy-sleep"] }
# `embassy-sleep` uses `embassy-time`, which needs a time driver. The RP2040
# timer driver comes from the `time-driver` feature of `embassy-rp`.
embassy-rp = { version = "0.10", features = ["rp2040", "time-driver"] }
embassy-executor = { version = "0.10", features = ["platform-cortex-m", "executor-thread"] }
cortex-m-rt = "0.7"
panic-halt = "1"
```

`src/main.rs`:

```rust,ignore
#![no_std]
#![no_main]

use backon::EmbassySleeper;
use backon::ExponentialBuilder;
use backon::Retryable;
use embassy_executor::Spawner;
use panic_halt as _;

#[derive(Debug)]
struct FetchError;

async fn fetch() -> Result<u32, FetchError> {
    // Replace this with the operation that should be retried.
    Ok(42)
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    // This initializes the `embassy-time` driver provided by `embassy-rp`.
    let _peripherals = embassy_rp::init(Default::default());

    let result = fetch
        .retry(ExponentialBuilder::default())
        // Without `tokio-sleep` there is no default sleeper, so `EmbassySleeper`
        // must be passed explicitly.
        .sleep(EmbassySleeper)
        .await;

    match result {
        Ok(value) => {
            // Use the value.
            let _ = value;
        }
        Err(_) => {
            // The retries were exhausted.
        }
    }
}
```

Building for another chip works the same way: replace `embassy-rp` with the HAL
for the target and keep the time driver it provides. On a host, the `std`
feature of `embassy-time` provides a driver, which is useful for tests but is
not available to a `no_std` binary.
