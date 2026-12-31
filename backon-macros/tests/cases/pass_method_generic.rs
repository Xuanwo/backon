use backon_macros::backon;

trait Endpoint {
    const PATH: &'static str;
}

struct Users;

impl Endpoint for Users {
    const PATH: &'static str = "/users";
}

struct Client {
    base: String,
}

impl Client {
    #[backon]
    fn url<T: Endpoint, const VERSION: usize>(&self) -> Result<String, &'static str> {
        Ok(format!("{}/v{VERSION}{}", self.base, T::PATH))
    }

    #[backon]
    async fn url_async<T: Endpoint>(&self) -> Result<String, &'static str> {
        Ok(format!("{}{}", self.base, T::PATH))
    }

    #[backon]
    fn url_with<'a, T: Endpoint>(&self, suffix: &'a str) -> Result<String, &'static str> {
        Ok(format!("{}{}{suffix}", self.base, T::PATH))
    }
}

fn main() {
    let client = Client {
        base: "https://example.com".to_string(),
    };
    assert_eq!(
        client.url::<Users, 2>().unwrap(),
        "https://example.com/v2/users"
    );
    assert_eq!(
        client.url_with::<Users>("/1").unwrap(),
        "https://example.com/users/1"
    );
    let _ = client.url_async::<Users>();
}
