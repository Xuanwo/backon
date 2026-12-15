use std::cell::Cell;

use backon_macros::backon;

// `?` and `return` inside a nested closure or async block leave only that
// closure or block, so these bodies compile as they do on `main`.

#[backon(context = true)]
async fn nested_send(value: Cell<u32>) -> Result<u32, ()> {
    let double = |x: u32| -> u32 {
        return x * 2;
    };
    let _later = async { Some(1u32.checked_add(1)?) };
    Ok(double(value.get()))
}

#[backon(context = true)]
fn nested_reassign(mut value: String) -> Result<usize, ()> {
    let owned = value;
    value = owned.to_uppercase();
    let digits = |s: &str| -> Option<usize> { Some(s.parse::<usize>().ok()?) };
    Ok(value.len() + digits("1").unwrap_or(0))
}

fn require_send(_: impl Send) {}

fn main() {
    require_send(nested_send(Cell::new(42)));
    assert_eq!(nested_reassign(String::from("abc")), Ok(4));
}
