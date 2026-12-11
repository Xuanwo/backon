use backon_macros::backon;

fn adjuster(_: &&str, _: Option<core::time::Duration>) -> Option<core::time::Duration> {
    None
}

#[backon(context = true, adjust = adjuster)]
async fn invalid_context(value: String) -> Result<String, &'static str> {
    Ok(value)
}

fn main() {}
