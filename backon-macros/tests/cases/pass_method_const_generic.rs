use backon_macros::backon;

// Has the same name as the const parameter below.
type N = u16;

struct Client;

impl Client {
    #[backon]
    fn size<const N: usize>(&self, bytes: &[u8; N]) -> Result<usize, ()> {
        Ok(bytes.len())
    }
}

fn main() {
    let expected: N = 3;
    assert_eq!(Client.size(&[0; 3]), Ok(expected as usize));
}
