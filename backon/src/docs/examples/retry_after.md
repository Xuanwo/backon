Retry an async function with the `Retry-After` headers.

The complete runnable example is in [`Retry::adjust`](crate::Retry::adjust). It
accepts `Retry-After` as a delay in whole seconds. HTTP dates, invalid values,
and missing headers leave the candidate delay unchanged. The example uses an
in-memory `HeaderMap` and records delays without sleeping.

`adjust` receives `Option<Duration>`. `Some(delay)` means a retry was scheduled,
and a server hint may replace that candidate. `None` means the backoff is
exhausted; return `None` so a hint cannot create retries beyond the configured
limit. The example fails twice with `max_times(1)`: the hint replaces the only
candidate with 7 seconds, and the second failure exhausts the budget without
another sleep or attempt.
