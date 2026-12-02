Retry an async function in a `no_std` environment with [Embassy] as the async
runtime.

`backon`'s default features pull in `std` and the host/wasm sleepers, so a
`no_std` binary disables them and enables the opt-in `embassy-sleep` feature
instead. `EmbassySleeper` sleeps through [`embassy-time`], which requires a time
driver. A chip HAL provides one; this example uses the RP2040 timer through
`embassy-rp`'s `time-driver` feature.

`embassy-rp` also needs a critical-section implementation. Its
`critical-section-impl` feature selects the RP2040 implementation; without it,
the final link fails on `_critical_section_1_0_acquire` and
`_critical_section_1_0_release`.

[Embassy]: https://embassy.dev
[`embassy-time`]: https://docs.rs/embassy-time

`Cargo.toml`:

```toml
[package]
name = "backon-embassy-rp"
version = "0.1.0"
edition = "2021"

[dependencies]
backon = { version = "1", default-features = false, features = ["embassy-sleep"] }
# `embassy-sleep` uses `embassy-time`, which needs a time driver. The RP2040
# timer driver comes from the `time-driver` feature of `embassy-rp`.
embassy-rp = { version = "0.10", features = ["rp2040", "time-driver", "critical-section-impl"] }
embassy-executor = { version = "0.10", features = ["platform-cortex-m", "executor-thread"] }
cortex-m-rt = "0.7"
panic-halt = "1"
```

Keep `memory.x` next to `Cargo.toml` and run the build from that directory. The
RP2040 layout below is taken from the [`embassy-rp` v0.10 example][memory.x]:

[memory.x]: https://github.com/embassy-rs/embassy/blob/embassy-rp-v0.10.0/examples/rp/memory.x

```text
MEMORY {
    BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
    FLASH : ORIGIN = 0x10000100, LENGTH = 2048K - 0x100
    RAM   : ORIGIN = 0x20000000, LENGTH = 264K
}
```

`.cargo/config.toml` passes the Cortex-M runtime and RP2040 boot linker scripts,
which `cortex-m-rt` and `embassy-rp` provide:

```toml
[target.thumbv6m-none-eabi]
rustflags = [
    "-C", "link-arg=-Tlink.x",
    "-C", "link-arg=-Tlink-rp.x",
]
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
        // `embassy-sleep` is opt-in and is not the default sleeper, so pass
        // `EmbassySleeper` explicitly.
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

Add the target and build the firmware:

```shell
rustup target add thumbv6m-none-eabi
cargo build --release --target thumbv6m-none-eabi
```

This produces `target/thumbv6m-none-eabi/release/backon-embassy-rp`. The build
checks that the firmware links with the RP2040 memory map, the `cortex-m-rt`
reset and vector table, and the `embassy-rp` timer and critical-section
implementation. It does not by itself prove that the firmware runs on a board.

Building for another chip works the same way: replace `embassy-rp` with the HAL
for the target and keep the time driver it provides. On a host, the `std`
feature of `embassy-time` provides a driver, which is useful for tests but is
not available to a `no_std` binary.
