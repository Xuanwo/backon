mod client {
    use backon_macros::backon;

    pub struct Client;

    impl Client {
        #[backon]
        pub fn fetch(&self) -> Result<(), ()> {
            Ok(())
        }
    }
}

fn main() {
    let client = client::Client;
    let _ = client.fetch();
    let _ = client.__backon_fetch_inner();
}
