use std::cell::Cell;

use backon_macros::backon;

// A `?` that opens a macro argument, as in `tracing::debug!(?value)`, is a
// sigil, not an early exit, so these bodies compile as they do on `main`.

macro_rules! debug_value {
    (? $value:expr) => {
        let _ = format!("{:?}", $value);
    };
}

#[backon(context = true)]
async fn sigil_send(value: Cell<u32>) -> Result<u32, ()> {
    debug_value!(?value);
    Ok(value.get())
}

#[backon(context = true)]
fn sigil_reassign(mut value: String) -> Result<usize, ()> {
    let owned = value;
    value = owned.to_uppercase();
    debug_value!(?value);
    Ok(value.len())
}

fn require_send(_: impl Send) {}

fn main() {
    require_send(sigil_send(Cell::new(42)));
    assert_eq!(sigil_reassign(String::from("abc")), Ok(3));
}
