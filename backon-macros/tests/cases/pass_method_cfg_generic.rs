use backon_macros::backon;

struct Client;

impl Client {
    // The parameter is removed, so the helper takes no generic arguments.
    #[backon]
    fn ping<#[cfg(any())] T>(&self) -> Result<(), ()> {
        Ok(())
    }

    #[backon]
    fn send<#[cfg(all())] T: AsRef<str>, #[cfg_attr(all(), cfg(any()))] const N: usize>(
        &self,
        text: &T,
    ) -> Result<usize, ()> {
        Ok(text.as_ref().len())
    }
}

fn main() {
    Client.ping().unwrap();
    assert_eq!(Client.send(&"abc"), Ok(3));
}
