use backon_macros::backon;

#[backon(context = true)]
async fn retry_async(mut value: String) -> Result<usize, ()> {
    let owned = value;
    value = owned.to_uppercase();
    Ok(value.len())
}

#[backon(context = true)]
fn retry_blocking(mut value: String) -> Result<usize, ()> {
    let owned = value;
    value = owned.to_uppercase();
    Ok(value.len())
}

fn main() {
    let _ = retry_async(String::from("abc"));
    assert_eq!(retry_blocking(String::from("abc")), Ok(3));
}
