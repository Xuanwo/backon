use std::cell::Cell;

use backon_macros::backon;

#[backon(context = true)]
async fn retry_value(value: Cell<u32>) -> Result<u32, ()> {
    Ok(value.get())
}

fn require_send(_: impl Send) {}

fn main() {
    require_send(retry_value(Cell::new(42)));
}
