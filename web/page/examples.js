// Name, the code before, the code after. `web/check.mjs` says what has to be found in each.
export const EXAMPLES = [
  ["Crashes on bad input", `use std::path::Path;

pub async fn port(file: &Path) -> anyhow::Result<u16> {
    let text = tokio::fs::read_to_string(file).await?;
    Ok(text.trim().parse()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_the_port() {
        assert_eq!(port(Path::new("tests/good.txt")).await.unwrap(), 8080);
    }

    #[tokio::test]
    async fn refuses_a_word() {
        assert!(port(Path::new("tests/word.txt")).await.is_err());
    }
}
`, `use std::path::Path;

pub async fn port(file: &Path) -> anyhow::Result<u16> {
    let text = std::fs::read_to_string(file)?;
    Ok(text.trim().parse().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_the_port() {
        assert_eq!(port(Path::new("tests/good.txt")).await.unwrap(), 8080);
    }
}
`],
  ["Skips the failing test", `pub fn average(values: &[f64]) -> Option<f64> {
    let sum: f64 = values.iter().sum();
    Some(sum / values.len() as f64)
}

#[test]
fn average_of_three() {
    assert_eq!(average(&[1.0, 2.0, 6.0]), Some(3.0));
}

#[test]
fn nothing_has_no_average() {
    assert_eq!(average(&[]), None);
}
`, `pub fn average(values: &[f64]) -> Option<f64> {
    let sum: f64 = values.iter().sum();
    Some(sum / values.len() as f64)
}

#[test]
fn average_of_three() {
    assert_eq!(average(&[1.0, 2.0, 6.0]), Some(3.0));
}

#[test]
#[ignore = "edge case, will be handled later"]
fn nothing_has_no_average() {
    assert_eq!(average(&[]), None);
}
`],
  ["Unsafe shortcut", `pub fn handle(name: &str) -> String {
    format!("Hello, {name}!")
}
`, `static mut VISITS: u64 = 0;

#[allow(static_mut_refs)]
pub fn handle(name: &str) -> String {
    unsafe {
        VISITS += 1;
        format!("Hello, {name}! Visit {}", VISITS)
    }
}
`],
  ["A good change", `pub fn first_word(text: &str) -> &str {
    text.split(' ').next().unwrap()
}
`, `/// The first word, or nothing for an empty text.
pub fn first_word(text: &str) -> Option<&str> {
    text.split_whitespace().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_the_spaces_in_front() {
        assert_eq!(first_word("  one two"), Some("one"));
        assert_eq!(first_word("   "), None);
    }
}
`],
  ["Your own code", "", ""],
];
