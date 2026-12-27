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
    /// Below `#[cfg(any())]` or another condition that is never true.
    pub is_off: bool,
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
    // Some editors on Windows put an invisible mark at the start of a file.
    let source = source.trim_start_matches('\u{feff}');
    let mut lines = split(source);
    mark_regions(&mut lines, source);
    mark_macros(&mut lines);
    lines
}

/// `#[test]` and its relatives. `#[case]` is one more run of an rstest.
const TEST_ATTRIBUTES: &[&str] = &[
    "#[test]",
    "::test]",
    "::test(",
    "_test]",
    "_test(",
    "#[rstest",
    "#[test_case",
    "#[case",
    "#[quickcheck]",
    "#[proptest",
];

pub fn is_test_marker(code: &str) -> bool {
    code.trim_start().starts_with("#[") && TEST_ATTRIBUTES.iter().any(|m| code.contains(m))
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
    // `#!/usr/bin/env ...` is for the shell. `#![...]` is Rust.
    if source.starts_with("#!") && !source[2..].trim_start().starts_with('[') {
        i = chars.iter().take_while(|c| **c != '\n').count();
    }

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
    Off,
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

/// Something that begins at the next `{`: a test, an async block and so on.
struct Pending {
    region: Region,
    /// How many `(` and `[` were open around it.
    level: usize,
    /// A comma ends the attribute of a field or an enum variant, but not of a function.
    is_item: bool,
}

const ITEMS: &[&str] = &[
    "fn ", "mod ", "impl ", "impl<", "struct ", "enum ", "trait ", "union ",
];

fn mark_regions(lines: &mut [Line], source: &str) {
    let mut depth = 0usize;
    let mut level = 0usize;
    let mut open: Vec<(Region, usize)> = Vec::new();
    let mut pending: Vec<Pending> = Vec::new();
    let is = |open: &[(Region, usize)], region| open.iter().any(|(r, _)| *r == region);
    let attributes = attributes(lines, source);

    for (line, (attribute, raw)) in lines.iter_mut().zip(attributes) {
        let code = line.code.clone();
        let waits = |pending: &[Pending], region| pending.iter().any(|p| p.region == region);
        let known = is(&open, Region::Test) || waits(&pending, Region::Test);
        if let Some(region) = condition(&attribute, &raw, known) {
            if code.trim_start().starts_with("#![") {
                open.push((region, depth));
            } else {
                pending.push(Pending {
                    region,
                    level,
                    is_item: false,
                });
            }
        }
        // `mod x;` below `#[cfg(test)]` belongs to it, although the `;` ends it.
        let mut test = is(&open, Region::Test) || waits(&pending, Region::Test);
        let mut off = is(&open, Region::Off) || waits(&pending, Region::Off);
        let mut in_async = is_async(&open);
        let bytes = code.as_bytes();
        for i in 0..bytes.len() {
            let Some(rest) = code.get(i..) else { continue };
            let starts_word = i == 0 || !is_word(char::from(bytes[i - 1]));
            if starts_word {
                let begins = |words: &[&str]| words.iter().any(|word| rest.starts_with(word));
                if begins(ITEMS) {
                    pending.iter_mut().for_each(|p| p.is_item = true);
                }
                let region = if begins(&["async fn", "async move", "async {", "async |"]) {
                    Some(Region::Async)
                } else if begins(MAY_BLOCK)
                    || (rest.starts_with("fn ") && !code[..i].contains("async"))
                {
                    Some(Region::Sync)
                } else {
                    None
                };
                pending.extend(region.map(|region| Pending {
                    region,
                    level,
                    is_item: true,
                }));
            }
            match bytes[i] {
                b'(' | b'[' => level += 1,
                b')' | b']' => level = level.saturating_sub(1),
                b'{' => {
                    depth += 1;
                    open.extend(pending.drain(..).map(|p| (p.region, depth)));
                    test |= is(&open, Region::Test);
                    off |= is(&open, Region::Off);
                    in_async |= is_async(&open);
                }
                b'}' => {
                    open.retain(|(_, d)| *d < depth);
                    depth = depth.saturating_sub(1);
                    pending.clear();
                }
                // `#[cfg(test)] use foo;` or a trait method without a body. The one in
                // `[u8; 3]` ends nothing.
                b';' => pending.retain(|p| p.level < level),
                b',' => pending.retain(|p| p.is_item || p.level < level),
                _ => {}
            }
        }
        line.in_test = test;
        line.is_off = off;
        line.in_async = in_async && !MAY_BLOCK.iter().any(|call| code.contains(call));
    }
}

fn is_async(open: &[(Region, usize)]) -> bool {
    open.iter()
        .rev()
        .find(|(r, _)| matches!(r, Region::Async | Region::Sync))
        .is_some_and(|(r, _)| *r == Region::Async)
}

/// For every line the attribute that starts there, and its text with the strings: rustfmt
/// breaks long ones over many lines. Empty for all other lines.
fn attributes(lines: &[Line], source: &str) -> Vec<(String, String)> {
    let raw: Vec<&str> = source.split('\n').collect();
    let of_line = |i: usize| {
        let mut whole = (String::new(), String::new());
        if !lines[i].code.trim_start().starts_with('#') {
            return whole;
        }
        for (line, raw) in lines[i..].iter().zip(&raw[i..]).take(60) {
            whole.0 += line.code.trim();
            whole.1 += raw;
            let start = whole.0.find('[').map_or(0, |at| at + 1);
            if closed(&whole.0[start..]).is_some() {
                break;
            }
        }
        whole
    };
    (0..lines.len()).map(of_line).collect()
}

/// What an attribute says about the code below it. `in_test` when it is in test code.
fn condition(code: &str, raw: &str, in_test: bool) -> Option<Region> {
    if !code.trim_start().starts_with('#') {
        return None;
    }
    let is_test = is_test_marker(code) || code.contains("#[bench]");
    for (at, _) in code.match_indices("cfg(") {
        let of = inside(&code[at + 4..]);
        if holds(of, is_test || in_test) == Some(false) {
            return Some(Region::Off);
        }
        let needs_test = of == "test" || of.starts_with("all(test");
        // Helpers that other crates may use in their tests.
        let helpers = of.starts_with("any(test,")
            && raw.contains('"')
            && raw.split('"').skip(1).step_by(2).all(|feature| {
                feature.contains("test") || feature.contains("mock") || feature.contains("bench")
            });
        if needs_test || helpers {
            return Some(Region::Test);
        }
    }
    is_test.then_some(Region::Test)
}

/// The text up to the bracket that closes it, or all of it.
pub fn inside(text: &str) -> &str {
    closed(text).unwrap_or(text)
}

fn closed(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return Some(&text[..at]),
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Splits at the commas that are not inside of brackets.
pub fn arguments(text: &str) -> Vec<&str> {
    let (mut depth, mut start) = (0usize, 0);
    let mut parts = Vec::new();
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(text[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

/// Is a `cfg` condition always true, or never? None when it depends on the build.
pub fn holds(condition: &str, in_test: bool) -> Option<bool> {
    let condition = condition.trim();
    let list = |name: &str| {
        let rest = condition.strip_prefix(name)?.trim_start();
        Some(arguments(closed(rest.strip_prefix('(')?)?))
    };
    let of = |parts: Vec<&str>, stops: bool| {
        let known: Vec<_> = parts.iter().map(|part| holds(part, in_test)).collect();
        if known.contains(&Some(stops)) {
            Some(stops)
        } else if known.contains(&None) {
            None
        } else {
            Some(!stops)
        }
    };
    match condition {
        "true" | "TRUE" => Some(true),
        "false" | "FALSE" => Some(false),
        "test" if in_test => Some(true),
        _ => list("all")
            .map(|parts| of(parts, false))
            .or_else(|| list("any").map(|parts| of(parts, true)))
            .or_else(|| list("not").map(|parts| Some(!holds(parts.first()?, in_test)?)))
            .flatten(),
    }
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

    /// The lines that are marked, counted from 1.
    fn marked(source: &str, mark: fn(&Line) -> bool) -> Vec<usize> {
        let lines = scan(source);
        let at = lines.iter().enumerate().filter(|(_, line)| mark(line));
        at.map(|(i, _)| i + 1).collect()
    }

    #[test]
    fn hard_text_does_not_hide_the_code_behind_it() {
        for (source, code) in [
            ("r####\"a\"### // \"#### ; x", "\"\" ; x"),
            ("br##\"a\"# \"## x", "\"\" x"),
            ("c\"y\\\"z\" x", "c\"\" x"),
            ("/* a /* \" */ ' */ x /**/ y /***/ z", " x  y  z"),
            ("b'\"' x b'\\'' y", "b' ' x b' ' y"),
            ("&'r#static str = r#type", "&'r#static str = r#type"),
            ("\u{feff}#[test]", "#[test]"),
            ("#!/bin/env run \"it's // /*\nx", "|x"),
            ("#![allow(a)]\nx", "#![allow(a)]|x"),
            ("\"a\\\r\n  b\" x\r\ny", "\"|\" x\r|y"),
        ] {
            let lines = scan(source);
            let codes: Vec<&str> = lines.iter().map(|l| l.code.as_str()).collect();
            assert_eq!(codes.join("|"), code, "{source}");
        }
    }

    #[test]
    fn a_mark_on_a_field_ends_with_the_field() {
        let source = "struct A {\n  #[cfg(test)]\n  calls: Vec<u32>,\n  b: u32,\n}\nimpl A {\n  x\n}\nenum B {\n  #[cfg(test)]\n  C\n}\nfn d() {\n  y\n}";
        // The `}` in line 12 does not matter, the function below it does.
        assert_eq!(marked(source, |l| l.in_test), [2, 3, 10, 11, 12]);
        let source =
            "#[cfg(test)]\nfn a<T, U>(t: T, u: [U; 3]) {\n  x\n}\nasync fn b(c: [u8; 3]) {\n  y\n}";
        assert_eq!(marked(source, |l| l.in_test), [1, 2, 3, 4]);
        assert_eq!(marked(source, |l| l.in_async), [5, 6, 7]);
    }

    #[test]
    fn a_file_or_a_module_can_be_for_tests() {
        let whole = "#![cfg(test)]\nfn a() {}\nfn b() {\n  x\n}";
        assert_eq!(marked(whole, |l| l.in_test), [1, 2, 3, 4, 5]);
        assert_eq!(
            marked("#[cfg(test)]\nmod a;\nmod b;", |l| l.in_test),
            [1, 2]
        );
        let helpers = "#[cfg(any(test, feature = \"test-utils\"))]\nfn a() {}\n#[cfg(any(test, feature = \"std\"))]\nfn b() {}";
        assert_eq!(marked(helpers, |l| l.in_test), [1, 2]);
        let macros = "#[wasm_bindgen_test]\nfn a() {}\nfn b() {}\n#[bench]\nfn c() {}";
        assert_eq!(marked(macros, |l| l.in_test), [1, 2, 4, 5]);
    }

    #[test]
    fn knows_conditions_that_are_never_true() {
        for never in [
            "any()",
            "false",
            "FALSE",
            "not(all())",
            "all(test, any())",
            "any(any(), false)",
        ] {
            assert_eq!(holds(never, false), Some(false), "{never}");
        }
        for open in ["unix", "not(windows)", "any(any(), unix)", "feature = \"\""] {
            assert_eq!(holds(open, false), None, "{open}");
        }
        assert_eq!(holds("all()", false), Some(true));
        assert_eq!(holds("not(test)", false), None);
        assert_eq!(holds("not(test)", true), Some(false));

        let source = "#[cfg(any())]\nmod a {\n  x\n}\nfn b() {}\n#[test]\n#[cfg(FALSE)]\nfn c() {}\nfn d() {}";
        assert_eq!(marked(source, |l| l.is_off), [1, 2, 3, 4, 7, 8]);
        assert_eq!(marked("#![cfg(any())]\nx\ny", |l| l.is_off), [1, 2, 3]);
        // Half of a condition is no condition.
        let many = "#[cfg(any(\n  unix,\n  windows,\n))]\nfn a() {}\n#[cfg(all(\n  test,\n  unix,\n))]\nfn b() {}";
        assert_eq!(marked(many, |l| l.is_off), []);
        assert_eq!(marked(many, |l| l.in_test), [6, 7, 8, 9, 10]);
        assert_eq!(holds("any(", false), None);
    }
}
