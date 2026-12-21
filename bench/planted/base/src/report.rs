use std::io::{self, Write};

/// Writes one line per item.
pub fn write(mut out: impl Write, items: &[(&str, u32)]) -> io::Result<()> {
    for (name, cents) in items {
        writeln!(out, "{name}: {}.{:02}", cents / 100, cents % 100)?;
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_lines() {
        let mut out = Vec::new();
        write(&mut out, &[("tea", 305)]).unwrap();
        assert_eq!(out, b"tea: 3.05\n");
    }
}
