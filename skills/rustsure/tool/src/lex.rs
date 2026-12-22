//! Splits Rust source into code and comments, line by line, and marks which
//! lines sit inside test code or inside an async body.
//!
//! This is a lexer, not a parser: it knows strings, comments and braces. That is
//! enough to avoid flagging the word `unwrap` in a doc comment, and it keeps the
//! tool free of dependencies.

#[derive(Debug, Default, Clone)]
pub struct Line {
    /// The line with string contents and comments blanked out.
    pub code: String,
    /// The text of any comment on the line.
    pub comment: String,
    pub in_test: bool,
    pub in_async: bool,
    /// Inside `quote!` or `macro_rules!`: code that is written into other projects.
    pub in_macro: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Code,
    LineComment,
    BlockComment(u32),
    Str,
    RawStr(usize),
}

pub fn scan(source: &str) -> Vec<Line> {
    let mut lines = split(source);
    mark_regions(&mut lines);
    mark_macros(&mut lines);
    lines
}

const WRITES_CODE: &[&str] = &[
    "quote!",
    "quote_spanned!",
    "parse_quote!",
    "parse_quote_spanned!",
    "macro_rules!",
];

/// Marks the lines from the bracket after such a macro to the one that closes it.
fn mark_macros(lines: &mut [Line]) {
    let mut named = false;
    // The two brackets, and how many of them are open.
    let mut open: Option<(char, char, usize)> = None;
    for line in lines {
        line.in_macro = open.is_some();
        for (at, c) in line.code.char_indices() {
            match &mut open {
                Some((left, right, depth)) => {
                    *depth += usize::from(c == *left);
                    *depth -= usize::from(c == *right);
                    if *depth == 0 {
                        open = None;
                    }
                }
                None => {
                    let before = &line.code[..at];
                    let starts_word = !before.ends_with(is_word);
                    let rest = &line.code[at..];
                    named |= starts_word && WRITES_CODE.iter().any(|name| rest.starts_with(name));
                    let pair = match c {
                        '{' => Some(('{', '}', 1)),
                        '(' => Some(('(', ')', 1)),
                        '[' => Some(('[', ']', 1)),
                        _ => None,
                    };
                    if named && pair.is_some() {
                        (open, named) = (pair, false);
                        line.in_macro = true;
                    }
                }
            }
        }
    }
}

fn split(source: &str) -> Vec<Line> {
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let mut lines = vec![Line::default()];
    let mut state = State::Code;
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            if state == State::LineComment {
                state = State::Code;
            }
            lines.push(Line::default());
            i += 1;
            continue;
        }
        let Some(line) = lines.last_mut() else { break };
        match state {
            State::Code => match c {
                '/' if at(i + 1) == '/' => {
                    state = State::LineComment;
                    i += 1;
                }
                '/' if at(i + 1) == '*' => {
                    state = State::BlockComment(1);
                    i += 1;
                }
                '"' => {
                    line.code.push('"');
                    state = State::Str;
                }
                'r' | 'b' | 'c' if !is_word(if i == 0 { ' ' } else { chars[i - 1] }) => {
                    match raw_string_start(&chars, i) {
                        Some((hashes, next)) => {
                            line.code.push('"');
                            state = State::RawStr(hashes);
                            i = next;
                            continue;
                        }
                        None => line.code.push(c),
                    }
                }
                '\'' => {
                    // 'x' and '\n' are characters; 'a without a closing quote is a lifetime.
                    if at(i + 1) == '\\' {
                        i += 3;
                        while i < chars.len() && chars[i] != '\'' && chars[i] != '\n' {
                            i += 1;
                        }
                        line.code.push_str("' '");
                        if at(i) == '\n' {
                            continue;
                        }
                    } else if at(i + 2) == '\'' {
                        line.code.push_str("' '");
                        i += 2;
                    } else {
                        line.code.push(c);
                    }
                }
                _ => line.code.push(c),
            },
            State::LineComment => line.comment.push(c),
            State::BlockComment(depth) => {
                if c == '*' && at(i + 1) == '/' {
                    i += 1;
                    state = if depth == 1 {
                        State::Code
                    } else {
                        State::BlockComment(depth - 1)
                    };
                } else if c == '/' && at(i + 1) == '*' {
                    i += 1;
                    state = State::BlockComment(depth + 1);
                } else {
                    line.comment.push(c);
                }
            }
            State::Str => {
                if c == '\\' && at(i + 1) != '\n' {
                    i += 1;
                } else if c == '"' {
                    line.code.push('"');
                    state = State::Code;
                }
            }
            State::RawStr(hashes) => {
                if c == '"' && (1..=hashes).all(|n| at(i + n) == '#') {
                    line.code.push('"');
                    state = State::Code;
                    i += hashes;
                }
            }
        }
        i += 1;
    }
    lines
}

/// Recognises `r"`, `r#"`, `br"`, `cr#"`; returns the hash count and where the text starts.
fn raw_string_start(chars: &[char], start: usize) -> Option<(usize, usize)> {
    let mut i = start;
    if matches!(chars[i], 'b' | 'c') {
        i += 1;
    }
    if chars.get(i) != Some(&'r') {
        return None;
    }
    i += 1;
    let hashes = chars[i..].iter().take_while(|c| **c == '#').count();
    i += hashes;
    (chars.get(i) == Some(&'"')).then_some((hashes, i + 1))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(Clone, Copy, PartialEq)]
enum Region {
    Test,
    Async,
    Sync,
}

/// What starts a thread or a place where blocking is allowed. A task takes a future,
/// so `spawn` with a closure is always a thread.
const MAY_BLOCK: &[&str] = &[
    "spawn_blocking(",
    "block_in_place(",
    "thread::spawn(",
    "spawn(move |",
    "spawn(|",
];

fn mark_regions(lines: &mut [Line]) {
    let mut depth = 0usize;
    let mut open: Vec<(Region, usize)> = Vec::new();
    let mut pending: Vec<Region> = Vec::new();

    for line in lines.iter_mut() {
        let code = line.code.clone();
        let mut test = open.iter().any(|(r, _)| *r == Region::Test);
        let mut in_async = is_async(&open);

        let bytes = code.as_bytes();
        for i in 0..bytes.len() {
            let Some(rest) = code.get(i..) else { continue };
            let starts_word = i == 0 || !is_word(char::from(bytes[i - 1]));
            if starts_word {
                if rest.starts_with("cfg(test)")
                    || rest.starts_with("cfg(all(test")
                    || (rest.starts_with("test]") || rest.starts_with("test("))
                        && code.trim_start().starts_with("#[")
                {
                    pending.push(Region::Test);
                } else if rest.starts_with("async fn")
                    || rest.starts_with("async move")
                    || rest.starts_with("async {")
                    || rest.starts_with("async |")
                {
                    pending.push(Region::Async);
                } else if MAY_BLOCK.iter().any(|call| rest.starts_with(call))
                    || (rest.starts_with("fn ") && !code[..i].contains("async"))
                {
                    pending.push(Region::Sync);
                }
            }
            match bytes[i] {
                b'{' => {
                    depth += 1;
                    for region in pending.drain(..) {
                        open.push((region, depth));
                    }
                    test |= open.iter().any(|(r, _)| *r == Region::Test);
                    in_async |= is_async(&open);
                }
                b'}' => {
                    open.retain(|(_, d)| *d < depth);
                    depth = depth.saturating_sub(1);
                }
                // `#[cfg(test)] use foo;` or a trait method without a body.
                b';' => pending.clear(),
                _ => {}
            }
        }
        line.in_test = test || pending.contains(&Region::Test);
        line.in_async = in_async && !MAY_BLOCK.iter().any(|call| code.contains(call));
    }
}

fn is_async(open: &[(Region, usize)]) -> bool {
    open.iter()
        .rev()
        .find(|(r, _)| *r != Region::Test)
        .is_some_and(|(r, _)| *r == Region::Async)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blanks_strings_and_comments() {
        let l = scan(
            "let a = \"x.unwrap()\"; // y.unwrap()\nlet b = r#\"\"unsafe\"\"#; /* a /* b */ c */ z",
        );
        assert_eq!(l[0].code, "let a = \"\"; ");
        assert_eq!(l[0].comment.trim(), "/ y.unwrap()".trim_start_matches("/ "));
        assert_eq!(l[1].code, "let b = \"\";  z");
    }

    #[test]
    fn tells_lifetimes_from_characters() {
        let l = scan("fn f<'a>(x: &'a str) { m('\"', '\\'', '{', '\\u{1F}'); }\nlet after = 1;");
        assert!(l[0].code.starts_with("fn f<'a>(x: &'a str) {"));
        assert!(l[0].code.trim_end().ends_with('}'));
        assert_eq!(l[1].code, "let after = 1;");
    }

    #[test]
    fn finds_test_modules_and_functions() {
        let src = "fn a() {\n  x();\n}\n#[cfg(test)]\nmod tests {\n  fn h() {}\n}\nfn b() {\n  y();\n}\n#[tokio::test]\nasync fn t() {\n  z();\n}\n#[cfg(test)]\nuse foo;\nfn c() {}\n";
        let flags: Vec<bool> = scan(src).iter().map(|l| l.in_test).collect();
        assert_eq!(&flags[0..3], [false; 3]);
        assert_eq!(&flags[3..7], [true; 4]);
        assert_eq!(&flags[7..10], [false; 3]);
        assert_eq!(&flags[10..14], [true; 4]);
        assert!(!flags[16]);
    }

    #[test]
    fn async_stops_at_blocking_closures_and_nested_fns() {
        let src = "async fn a() {\n  x();\n  spawn_blocking(move || {\n    y();\n  }).await;\n  z();\n  fn inner() {\n    w();\n  }\n}\nfn b() {\n  v();\n}";
        let flags: Vec<bool> = scan(src).iter().map(|l| l.in_async).collect();
        assert!(flags[1]);
        assert!(!flags[2] && !flags[3]);
        assert!(flags[5]);
        assert!(!flags[7]);
        assert!(!flags[11]);
    }

    #[test]
    fn a_thread_of_its_own_may_block() {
        let src = "async fn a() {\n  builder.name(n)\n    .spawn(move || {\n      y();\n    });\n  z();\n  set.spawn(async move {\n    y();\n  });\n}";
        let flags: Vec<bool> = scan(src).iter().map(|l| l.in_async).collect();
        assert!(!flags[3] && flags[5] && flags[7]);
    }

    #[test]
    fn knows_code_that_a_macro_writes() {
        let marked = |src: &str| -> Vec<bool> { scan(src).iter().map(|l| l.in_macro).collect() };
        let src = "fn a() {\n  quote! {\n    x\n  }\n}\nfn b() { quote!(y) }\nfn c() {}";
        assert_eq!(marked(src), [false, true, true, true, false, true, false]);
        let src = "quote_spanned!(at=>\n  let a = f(x);\n  { b }\n  c\n)\nmy_quote!(\n  d\n)";
        let all = [true, true, true, true, true, false, false, false];
        assert_eq!(marked(src), all);
        let src = "macro_rules! m {\n  () => {\n    x\n  };\n}\nfn a() {}";
        assert_eq!(marked(src), [true, true, true, true, true, false]);
    }
}
