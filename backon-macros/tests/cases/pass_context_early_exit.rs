use backon_macros::backon;

fn parse(value: &str) -> Result<u32, &'static str> {
    value.parse().map_err(|_| "not a number")
}

#[backon(context = true)]
async fn attempt_async(value: String) -> Result<u32, &'static str> {
    if value.is_empty() {
        return Err("empty");
    }
    let parsed = parse(&value)?;
    Ok(parsed)
}

#[backon(context = true)]
fn attempt_blocking(value: String) -> Result<u32, &'static str> {
    if value.is_empty() {
        return Err("empty");
    }
    let parsed = parse(&value)?;
    Ok(parsed)
}

#[backon(context = true)]
fn only_return(value: String) -> Result<u32, &'static str> {
    if value.is_empty() {
        return Err("empty");
    }
    Ok(1)
}

#[backon(context = true)]
fn only_question_mark(value: String) -> Result<u32, &'static str> {
    let parsed = parse(&value)?;
    Ok(parsed)
}

#[backon(context = true)]
fn question_mark_in_macro(value: String) -> Result<u32, &'static str> {
    let parsed = vec![parse(&value)?];
    Ok(parsed[0])
}

fn main() {
    let _ = attempt_async("1".to_string());
    assert_eq!(attempt_blocking("1".to_string()), Ok(1));
    assert_eq!(only_return("1".to_string()), Ok(1));
    assert_eq!(only_question_mark("1".to_string()), Ok(1));
    assert_eq!(question_mark_in_macro("1".to_string()), Ok(1));
}
