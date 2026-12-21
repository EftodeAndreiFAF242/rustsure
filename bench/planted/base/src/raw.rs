/// The first four bytes as a number, least significant byte first.
pub fn magic(bytes: &[u8]) -> Option<u32> {
    bytes.first_chunk().map(|b| u32::from_le_bytes(*b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_magic() {
        assert_eq!(magic(&[1, 0, 0, 0, 9]), Some(1));
        assert_eq!(magic(&[1, 0]), None);
    }
}
