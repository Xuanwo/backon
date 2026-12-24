use std::time::Duration;

use backon_macros::backon;

async fn no_sleep(_: Duration) {}

fn no_sleep_blocking(_: Duration) {}

#[backon(sleep = no_sleep, context = true)]
async fn upload(attempts: &mut u32, path: &str, body: String) -> Result<String, &'static str> {
    *attempts += 1;
    if *attempts < 3 {
        Err("busy")
    } else {
        Ok(format!("{path}: {body}"))
    }
}

#[backon(sleep = no_sleep_blocking, context = true)]
fn upload_blocking(
    attempts: &mut u32,
    path: &str,
    body: String,
) -> Result<String, &'static str> {
    *attempts += 1;
    if *attempts < 3 {
        Err("busy")
    } else {
        Ok(format!("{path}: {body}"))
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let path = String::from("a.txt");

    let mut attempts = 0;
    let result = upload(&mut attempts, &path, "data".to_string()).await;
    assert_eq!(result.as_deref(), Ok("a.txt: data"));
    assert_eq!(attempts, 3);

    let mut attempts = 0;
    let result = upload_blocking(&mut attempts, &path, "data".to_string());
    assert_eq!(result.as_deref(), Ok("a.txt: data"));
    assert_eq!(attempts, 3);
}
