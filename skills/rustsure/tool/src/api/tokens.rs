//! Cuts Rust source into tokens. The lexer of the audit works line by line; to read
//! signatures it takes brackets that match, wherever the lines end.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// A name or a keyword.
    Word,
    /// A string, a character, a number or a lifetime.
    Value,
    Open,
    Close,
    Sign,
}

#[derive(Debug, Clone, Copy)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    pub line: usize,
    /// For an opening bracket: the position of the token that closes it.
    pub pair: usize,
}

pub struct Tokens<'a> {
    pub source: &'a str,
    pub list: Vec<Token>,
}

impl<'a> Tokens<'a> {
    pub fn read(source: &'a str) -> Tokens<'a> {
        let bytes = source.as_bytes();
        let mut list: Vec<Token> = Vec::new();
        let mut open = Vec::new();
        let (mut at, mut line) = (0, 1);
        while at < bytes.len() {
            let (kind, end) = next(bytes, at);
            if let Some(kind) = kind {
                match kind {
                    Kind::Open => open.push(list.len()),
                    Kind::Close => {
                        if let Some(first) = open.pop() {
                            let here = list.len();
                            if let Some(token) = list.get_mut(first) {
                                token.pair = here;
                            }
                        }
                    }
                    _ => {}
                }
                list.push(Token {
                    kind,
                    start: at,
                    end,
                    line,
                    // A bracket that is never closed ends with the file.
                    pair: usize::MAX,
                });
            }
            line += bytes[at..end].iter().filter(|b| **b == b'\n').count();
            at = end;
        }
        let last = list.len();
        for token in &mut list {
            token.pair = token.pair.min(last);
        }
        Tokens { source, list }
    }

    pub fn text(&self, at: usize) -> &'a str {
        self.list
            .get(at)
            .map_or("", |t| &self.source[t.start..t.end])
    }

    pub fn is_word(&self, at: usize) -> bool {
        self.list.get(at).is_some_and(|t| t.kind == Kind::Word)
    }

    pub fn is_value(&self, at: usize) -> bool {
        self.list.get(at).is_some_and(|t| t.kind == Kind::Value)
    }

    /// The first position after this token, or after the brackets it opens.
    pub fn after(&self, at: usize) -> usize {
        match self.list.get(at) {
            Some(t) if t.kind == Kind::Open => t.pair + 1,
            _ => at + 1,
        }
    }

    /// The positions between a bracket and its partner. Nothing for any other token.
    pub fn inside(&self, at: usize) -> std::ops::Range<usize> {
        match self.list.get(at) {
            Some(t) if t.kind == Kind::Open => at + 1..t.pair.max(at + 1),
            _ => at..at,
        }
    }

    pub fn line(&self, at: usize) -> usize {
        self.list.get(at).map_or(0, |t| t.line)
    }

    /// The tokens as one line of text, without comments and without the line breaks
    /// and trailing commas that rustfmt puts into long signatures.
    pub fn join(&self, range: std::ops::Range<usize>) -> String {
        let mut out = String::new();
        let mut last: Option<usize> = None;
        for at in range {
            let Some(token) = self.list.get(at) else {
                break;
            };
            let text = self.text(at);
            let gap = last.is_some_and(|l| self.list[l].end < token.start);
            let before = last.map_or("", |l| self.text(l));
            let lone = out.ends_with("(,") || out.ends_with("[,");
            if matches!(text, ")" | "]") && before == "," && !lone {
                out.pop();
            } else if gap && !matches!(before, "(" | "[") && !matches!(text, ")" | "]") {
                out.push(' ');
            }
            out.push_str(text);
            last = Some(at);
        }
        // `where T: Clone,` in front of a body
        out.truncate(out.trim_end_matches(',').len());
        out
    }
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// What starts at this byte, and where it ends. No kind for spaces and comments.
fn next(s: &[u8], at: usize) -> (Option<Kind>, usize) {
    let peek = |i: usize| s.get(i).copied().unwrap_or(0);
    match s[at] {
        b if b.is_ascii_whitespace() => (None, at + 1),
        b'/' if peek(at + 1) == b'/' => (None, find(s, at, |b| b == b'\n')),
        b'/' if peek(at + 1) == b'*' => (None, block_comment(s, at + 2)),
        b'"' => (Some(Kind::Value), string(s, at + 1)),
        b'\'' => (Some(Kind::Value), quote(s, at + 1)),
        b'(' | b'[' | b'{' => (Some(Kind::Open), at + 1),
        b')' | b']' | b'}' => (Some(Kind::Close), at + 1),
        b if b.is_ascii_digit() => {
            let mut end = find(s, at, |b| !is_word_byte(b));
            if peek(end) == b'.' && peek(end + 1).is_ascii_digit() {
                end = find(s, end + 1, |b| !is_word_byte(b));
            }
            (Some(Kind::Value), end)
        }
        b if is_word_byte(b) => {
            let end = find(s, at, |b| !is_word_byte(b));
            let prefix = &s[at..end];
            let raw = matches!(prefix, b"r" | b"br" | b"cr");
            if raw && matches!(peek(end), b'"' | b'#') {
                let hashes = s[end..].iter().take_while(|b| **b == b'#').count();
                if peek(end + hashes) == b'"' {
                    return (Some(Kind::Value), raw_string(s, end + hashes + 1, hashes));
                }
                // `r#type` is a name.
                return (Some(Kind::Word), find(s, end + 1, |b| !is_word_byte(b)));
            }
            if matches!(prefix, b"b" | b"c") && peek(end) == b'"' {
                return (Some(Kind::Value), string(s, end + 1));
            }
            if prefix == b"b" && peek(end) == b'\'' {
                return (Some(Kind::Value), quote(s, end + 1));
            }
            (Some(Kind::Word), end)
        }
        _ => (Some(Kind::Sign), at + 1),
    }
}

/// The first position from `at` on where the test holds, or the end.
fn find(s: &[u8], at: usize, test: impl Fn(u8) -> bool) -> usize {
    let rest = s[at..].iter().position(|b| test(*b));
    rest.map_or(s.len(), |n| at + n)
}

fn block_comment(s: &[u8], mut at: usize) -> usize {
    let mut depth = 1;
    while at < s.len() && depth > 0 {
        match (s[at], s.get(at + 1)) {
            (b'*', Some(b'/')) => (depth, at) = (depth - 1, at + 2),
            (b'/', Some(b'*')) => (depth, at) = (depth + 1, at + 2),
            _ => at += 1,
        }
    }
    at.min(s.len())
}

fn string(s: &[u8], mut at: usize) -> usize {
    while at < s.len() {
        match s[at] {
            b'\\' => at += 2,
            b'"' => return at + 1,
            _ => at += 1,
        }
    }
    s.len()
}

fn raw_string(s: &[u8], mut at: usize, hashes: usize) -> usize {
    while at < s.len() {
        let end = at + 1 + hashes;
        if s[at] == b'"' && end <= s.len() && s[at + 1..end].iter().all(|b| *b == b'#') {
            return end;
        }
        at += 1;
    }
    s.len()
}

/// After a `'`: a character such as `'x'` or `'\n'`, or else a lifetime.
fn quote(s: &[u8], at: usize) -> usize {
    if s.get(at) == Some(&b'\\') {
        return (find(s, (at + 2).min(s.len()), |b| b == b'\'') + 1).min(s.len());
    }
    let next = find(s, (at + 1).min(s.len()), |b| b & 0xC0 != 0x80);
    if s.get(next) == Some(&b'\'') {
        return next + 1;
    }
    find(s, at.min(s.len()), |b| !is_word_byte(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(source: &str) -> Vec<&str> {
        let tokens = Tokens::read(source);
        (0..tokens.list.len()).map(|at| tokens.text(at)).collect()
    }

    #[test]
    fn strings_comments_and_lifetimes_are_one_token() {
        assert_eq!(
            words("f<'a>('{', \"}\\\"\", r#\"{\"#, b'(') // {\n/* } /* */ */ 1.5 r#type é"),
            [
                "f",
                "<",
                "'a",
                ">",
                "(",
                "'{'",
                ",",
                "\"}\\\"\"",
                ",",
                "r#\"{\"#",
                ",",
                "b'('",
                ")",
                "1.5",
                "r#type",
                "é"
            ]
        );
    }

    #[test]
    fn an_unfinished_file_does_not_panic() {
        for text in [
            "'", "'\\", "\"\\", "r#\"x", "/* /*", "(", ")", "b'", "'é", "0.",
        ] {
            let tokens = Tokens::read(text);
            assert!(tokens.inside(0).end <= tokens.list.len().max(1), "{text}");
        }
    }

    #[test]
    fn a_long_signature_becomes_one_line() {
        let source = "fn a<T>(\n    self, // why\n    b: [u8; 2],\n) -> Self\nwhere\n    T: X,";
        let tokens = Tokens::read(source);
        assert_eq!(
            tokens.join(0..tokens.list.len()),
            "fn a<T>(self, b: [u8; 2]) -> Self where T: X"
        );
    }
}
