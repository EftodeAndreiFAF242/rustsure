//! The logic, free of arguments, files and printing, so tests can call it directly.

use std::collections::HashMap;
use std::io::BufRead;

#[derive(Debug, thiserror::Error)]
pub enum CountError {
    #[error("line {line}: could not read it as UTF-8 text")]
    Read {
        line: usize,
        #[source]
        source: std::io::Error,
    },
}

/// Counts words, most frequent first; equal counts are sorted by word.
///
/// Reads line by line, so the input can be larger than memory.
pub fn count_words(input: impl BufRead) -> Result<Vec<(String, u64)>, CountError> {
    let mut counts: HashMap<String, u64> = HashMap::new();
    for (index, line) in input.lines().enumerate() {
        let line = line.map_err(|source| CountError::Read {
            line: index + 1,
            source,
        })?;
        for word in line.split_whitespace() {
            *counts.entry(word.to_lowercase()).or_default() += 1;
        }
    }
    let mut sorted: Vec<_> = counts.into_iter().collect();
    // A HashMap has no order. Without the second key the output changes on every run.
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(sorted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_by_count_then_word() {
        let got = count_words("b a\nB c a b".as_bytes()).unwrap();
        assert_eq!(got, [("b".into(), 3), ("a".into(), 2), ("c".into(), 1)]);
    }

    #[test]
    fn says_which_line_is_broken() {
        let error = count_words(&b"fine\n\xff\n"[..]).unwrap_err();
        assert_eq!(error.to_string(), "line 2: could not read it as UTF-8 text");
    }
}
