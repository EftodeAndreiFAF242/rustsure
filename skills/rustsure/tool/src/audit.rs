//! Finds the shortcuts that make a build green without making the code right.
//!
//! Only new lines are judged. An old codebase is not the agent's fault.

use crate::git::{Change, Diff};
use crate::lex::{self, Line};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Fails the check.
    Block,
    /// Worth a look; does not fail the check.
    Note,
}

#[derive(Debug)]
pub struct Finding {
    pub level: Level,
    pub rule: &'static str,
    pub path: String,
    pub line: usize,
    pub why: String,
}

/// `// rustsure: ok <reason>` on the line, or alone on the line above, accepts it.
const ACCEPT: &str = "rustsure: ok";

struct Rule {
    name: &'static str,
    level: Level,
    /// Any of these in the code of a new line triggers the rule.
    needles: &'static [&'static str],
    why: &'static str,
}

const RULES: &[Rule] = &[
    Rule {
        name: "unfinished",
        level: Level::Block,
        needles: &["todo!(", "unimplemented!("],
        why: "unfinished code compiles and then panics at run time",
    },
    Rule {
        name: "unwrap",
        level: Level::Block,
        needles: &[".unwrap()", ".unwrap_unchecked()", ".unwrap_err()"],
        why: "panics on the unhappy path; return an error with `?`, or use `.expect(\"why this cannot fail\")` if it truly cannot",
    },
    Rule {
        name: "escape-hatch",
        level: Level::Block,
        needles: &["static mut ", "transmute(", "transmute::<", "Box::leak(", "mem::forget("],
        why: "often used to get past the borrow checker; change who owns the data, or say why it is needed",
    },
    Rule {
        name: "dropped-error",
        level: Level::Note,
        needles: &["let _ = ", ".ok();"],
        why: "if this is a Result, the error vanishes; handle it or log it",
    },
    Rule {
        name: "panic",
        level: Level::Note,
        needles: &["panic!(", "unreachable!("],
        why: "a caller cannot recover from a panic; is this really a bug and not bad input?",
    },
];

/// Calls that stop the whole worker thread when they run on an async runtime.
const BLOCKING: &[&str] = &[
    "thread::sleep(",
    "std::fs::",
    "reqwest::blocking",
    ".blocking_lock(",
    ".blocking_send(",
    ".blocking_recv(",
    "std::net::TcpStream",
    "std::process::Command",
    "io::stdin(",
];

/// Short names that only block when the file imports the std version.
const BLOCKING_IF_IMPORTED: &[(&str, &str)] = &[
    ("use std::fs;", "fs::"),
    ("use std::fs::File;", "File::"),
    ("use std::process::Command;", "Command::new("),
    ("use std::net::TcpStream;", "TcpStream::"),
];

const TEST_MARKERS: &[&str] = &["#[test]", "::test]", "::test(", "#[rstest", "#[test_case"];

pub fn run(root: &Path, diff: &Diff) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut tests = Balance::default();
    let mut asserts = Balance::default();

    for change in &diff.changes {
        let path = change.path.to_string_lossy().replace('\\', "/");
        let source = std::fs::read_to_string(root.join(&change.path)).unwrap_or_default();
        if change.has_extension("rs") {
            let lines = lex::scan(&source);
            count_tests(change, &lines, &mut tests, &mut asserts);
            rust_file(&path, change, &lines, &source, &mut findings);
        } else if path.ends_with("Cargo.toml") {
            manifest(&path, change, &source, &mut findings);
        }
    }

    for (what, balance) in [("test", &tests), ("assertion", &asserts)] {
        if balance.removed > balance.added {
            findings.push(Finding {
                level: Level::Block,
                rule: "weaker-tests",
                path: balance.path.clone(),
                line: 0,
                why: format!(
                    "{} {what}(s) removed and {} added; if the behaviour changed on purpose, say so and pass --allow-fewer-tests",
                    balance.removed, balance.added
                ),
            });
        }
    }
    findings.sort_by(|a, b| (a.level, &a.path, a.line).cmp(&(b.level, &b.path, b.line)));
    findings
}

#[derive(Default)]
struct Balance {
    added: usize,
    removed: usize,
    /// The first file that lost something.
    path: String,
}

impl Balance {
    fn lose(&mut self, path: &Path) {
        self.removed += 1;
        if self.path.is_empty() {
            self.path = path.to_string_lossy().replace('\\', "/");
        }
    }
}

fn count_tests(change: &Change, lines: &[Line], tests: &mut Balance, asserts: &mut Balance) {
    for (i, line) in lines.iter().enumerate() {
        if change.touches(i + 1) {
            tests.added += usize::from(is_test_marker(&line.code));
            asserts.added += usize::from(has_assert(&line.code));
        }
    }
    for old in &change.removed {
        let code = lex::scan(old).remove(0).code;
        if is_test_marker(&code) {
            tests.lose(&change.path);
        }
        if has_assert(&code) {
            asserts.lose(&change.path);
        }
    }
}

fn is_test_marker(code: &str) -> bool {
    code.trim_start().starts_with("#[") && TEST_MARKERS.iter().any(|m| code.contains(m))
}

fn has_assert(code: &str) -> bool {
    code.contains("assert") && code.contains('!') && !code.contains("debug_assert")
}

/// Tests, benches, examples and build scripts may panic freely.
fn is_test_path(path: &str) -> bool {
    path.split('/').any(|p| {
        matches!(
            p,
            "tests" | "benches" | "examples" | "tests.rs" | "build.rs"
        )
    }) || path.ends_with("_test.rs")
        || path.ends_with("_tests.rs")
}

fn rust_file(path: &str, change: &Change, lines: &[Line], source: &str, out: &mut Vec<Finding>) {
    let test_path = is_test_path(path);
    let imported: Vec<&str> = BLOCKING_IF_IMPORTED
        .iter()
        .filter(|(import, _)| source.contains(import))
        .map(|(_, call)| *call)
        .collect();
    let mut clones = 0;
    let mut first_clone = 0;

    for (i, line) in lines.iter().enumerate() {
        let number = i + 1;
        let code = line.code.as_str();
        if !change.touches(number) || code.trim().is_empty() || accepted(lines, i) {
            continue;
        }
        let mut add = |level, rule, why: String| {
            out.push(Finding {
                level,
                rule,
                path: path.into(),
                line: number,
                why,
            });
        };

        // These matter in tests too.
        if code.contains("#[ignore") {
            add(
                Level::Block,
                "ignored-test",
                "a skipped test proves nothing; fix it, or say why it has to be skipped".into(),
            );
        }
        if (code.contains("#[allow(") || code.contains("#![allow(")) && !gives_reason(lines, i) {
            add(
                Level::Block,
                "silenced-lint",
                "fix what the lint points at, or use `#[expect(lint, reason = \"...\")]`".into(),
            );
        }
        if opens_unsafe(code) && !has_safety_comment(lines, i) {
            add(
                Level::Block,
                "unsafe",
                "needs a `// SAFETY:` comment that says why every requirement of the call holds"
                    .into(),
            );
        }
        if test_path || line.in_test {
            continue;
        }

        for rule in RULES {
            if rule.needles.iter().any(|n| contains_call(code, n)) {
                add(rule.level, rule.name, rule.why.into());
            }
        }
        if line.in_async {
            let hit = BLOCKING
                .iter()
                .chain(&imported)
                .find(|n| contains_call(code, n));
            if let Some(call) = hit {
                add(
                    Level::Block,
                    "blocking-in-async",
                    format!("`{}` stops a runtime thread and every task on it; use the async version or `spawn_blocking`", call.trim_matches(&['(', '.', ':'][..])),
                );
            }
        }
        if code.contains(".clone()") {
            clones += code.matches(".clone()").count();
            if first_clone == 0 {
                first_clone = number;
            }
        }
    }

    if clones >= 5 {
        out.push(Finding {
            level: Level::Note,
            rule: "many-clones",
            path: path.into(),
            line: first_clone,
            why: format!("{clones} new `.clone()` calls in this file; are they design, or a way around the borrow checker?"),
        });
    }
}

/// `needle` in `code`, but not as the tail of a longer name (`my_todo!(`).
fn contains_call(code: &str, needle: &str) -> bool {
    code.match_indices(needle).any(|(at, _)| {
        needle.starts_with('.')
            || !code[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    }) && !(needle.contains("fs::") && code.contains("tokio::fs"))
}

fn accepted(lines: &[Line], i: usize) -> bool {
    let ok = |l: &Line| {
        l.comment
            .split_once(ACCEPT)
            .is_some_and(|(_, reason)| reason.trim().len() >= 3)
    };
    ok(&lines[i]) || (i > 0 && lines[i - 1].code.trim().is_empty() && ok(&lines[i - 1]))
}

/// An attribute can span lines, so look for `reason` until it closes.
fn gives_reason(lines: &[Line], i: usize) -> bool {
    for line in lines.iter().skip(i).take(12) {
        if line.code.contains("reason") {
            return true;
        }
        if line.code.contains(")]") {
            return false;
        }
    }
    false
}

/// Matches the places where the author takes over a promise: blocks and impls.
/// An `unsafe fn` only passes the duty on, and its docs are clippy's business.
fn opens_unsafe(code: &str) -> bool {
    code.match_indices("unsafe").any(|(at, word)| {
        let before = code[..at].chars().next_back();
        let after = code[at + word.len()..].trim_start();
        !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
            && (after.starts_with('{') || after.starts_with("impl"))
    })
}

fn has_safety_comment(lines: &[Line], i: usize) -> bool {
    let says = |l: &Line| l.comment.to_ascii_uppercase().contains("SAFETY");
    if says(&lines[i]) {
        return true;
    }
    // Walk up through the comment block, over attributes and the start of a
    // statement that rustfmt broke across lines.
    let mut code_lines = 0;
    for line in lines[..i].iter().rev().take(20) {
        if says(line) {
            return true;
        }
        let code = line.code.trim();
        if code.is_empty() && line.comment.is_empty() {
            return false;
        }
        if !code.is_empty() && !code.starts_with("#[") {
            code_lines += 1;
            if code_lines > 2 || code.ends_with([';', '}']) {
                return false;
            }
        }
    }
    false
}

fn manifest(path: &str, change: &Change, source: &str, out: &mut Vec<Finding>) {
    let mut section = String::new();
    for (i, raw) in source.lines().enumerate() {
        let line = raw.split(" #").next().unwrap_or("").trim();
        if line.starts_with('[') {
            section = line.trim_matches(&['[', ']'][..]).to_string();
        }
        if !change.touches(i + 1) || line.is_empty() || line.starts_with(['#', '[']) {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim().trim_matches('"'), value.trim());
        let mut add = |level, rule, why: String| {
            out.push(Finding {
                level,
                rule,
                path: path.into(),
                line: i + 1,
                why,
            });
        };
        if section.contains("lints") && value.contains("\"allow\"") {
            add(
                Level::Block,
                "silenced-lint",
                format!("`{key}` is switched off for the whole crate"),
            );
        } else if section.ends_with("dependencies") && !value.contains("path") {
            if value.contains("\"*\"") {
                add(
                    Level::Block,
                    "loose-version",
                    format!("`{key} = \"*\"` accepts any future release"),
                );
            } else if !key.ends_with(".workspace") && !value.contains("workspace") && !change.is_new
            {
                add(
                    Level::Note,
                    "new-dependency",
                    format!("`{key}`: check that it is the crate you mean (`cargo info {key}`)"),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audit(path: &str, source: &str) -> Vec<(&'static str, usize, Level)> {
        let change = Change {
            path: path.into(),
            is_new: true,
            ..Change::default()
        };
        let mut out = Vec::new();
        if path.ends_with("Cargo.toml") {
            manifest(path, &change, source, &mut out);
        } else {
            rust_file(path, &change, &lex::scan(source), source, &mut out);
        }
        out.iter().map(|f| (f.rule, f.line, f.level)).collect()
    }

    #[test]
    fn flags_unwrap_only_outside_tests() {
        let src =
            "fn a() {\n    x.unwrap();\n}\n#[cfg(test)]\nmod t {\n    fn b() { y.unwrap(); }\n}\n";
        assert_eq!(audit("src/lib.rs", src), [("unwrap", 2, Level::Block)]);
        assert_eq!(audit("tests/a.rs", src), []);
    }

    #[test]
    fn ignores_words_in_strings_comments_and_longer_names() {
        let src = "// x.unwrap()\nfn a() { log(\"todo!()\"); x.unwrap_or(1); my_todo!(); }\n";
        assert_eq!(audit("src/lib.rs", src), []);
    }

    #[test]
    fn a_reason_accepts_a_line_but_an_empty_one_does_not() {
        let ok = "// rustsure: ok the regex is a constant\nlet a = x.unwrap();\nlet b = y.unwrap(); // rustsure: ok checked above\n";
        assert_eq!(audit("src/lib.rs", ok), []);
        let bad = "let a = x.unwrap(); // rustsure: ok\n";
        assert_eq!(audit("src/lib.rs", bad).len(), 1);
    }

    #[test]
    fn an_accepted_line_does_not_cover_the_next_one() {
        let src = "let a = x.unwrap(); // rustsure: ok checked above\nlet b = y.unwrap();\n";
        assert_eq!(audit("src/lib.rs", src), [("unwrap", 2, Level::Block)]);
    }

    #[test]
    fn unsafe_needs_a_safety_comment() {
        assert_eq!(audit("src/lib.rs", "let a = unsafe { f() };\n").len(), 1);
        assert_eq!(
            audit(
                "src/lib.rs",
                "// SAFETY: len was checked\nlet a = unsafe { f() };\n"
            ),
            []
        );
        assert_eq!(
            audit(
                "src/lib.rs",
                "// SAFETY: len was checked\nlet a =\n    unsafe { f() };\n"
            ),
            []
        );
        assert_eq!(
            audit(
                "src/lib.rs",
                "// SAFETY: one\nunsafe { f() };\nunsafe { g() };\n"
            )
            .len(),
            1
        );
        assert_eq!(
            audit(
                "src/lib.rs",
                "pub unsafe fn f() {}\n#![forbid(unsafe_code)]\n"
            ),
            []
        );
    }

    #[test]
    fn blocking_calls_count_only_in_async_code() {
        let src = "use std::fs;\nfn a() { fs::read(p); }\nasync fn b() {\n    fs::read(p);\n    tokio::fs::read(p).await;\n    std::thread::sleep(d);\n}\n";
        assert_eq!(
            audit("src/lib.rs", src),
            [
                ("blocking-in-async", 4, Level::Block),
                ("blocking-in-async", 6, Level::Block)
            ]
        );
    }

    #[test]
    fn lints_may_be_silenced_only_with_a_reason() {
        let src = "#[allow(dead_code)]\nfn a() {}\n#[allow(\n    clippy::x,\n    reason = \"generated\"\n)]\nfn b() {}\n#[expect(dead_code, reason = \"later\")]\nfn c() {}\n";
        assert_eq!(
            audit("src/lib.rs", src),
            [("silenced-lint", 1, Level::Block)]
        );
    }

    #[test]
    fn manifest_rules() {
        let src = "[dependencies]\nserde = \"*\"\nlocal = { path = \"../l\" }\n[lints.clippy]\nunwrap_used = \"allow\"\n";
        assert_eq!(
            audit("Cargo.toml", src),
            [
                ("loose-version", 2, Level::Block),
                ("silenced-lint", 5, Level::Block)
            ]
        );
    }

    #[test]
    fn notices_when_tests_get_weaker() {
        let diff = Diff {
            base: "HEAD".into(),
            changes: vec![Change {
                path: "tests/gone.rs".into(),
                removed: vec!["#[test]".into(), "    assert_eq!(a, b);".into()],
                ..Change::default()
            }],
        };
        let found = run(Path::new("/nowhere"), &diff);
        assert_eq!(found.len(), 2);
        assert!(found
            .iter()
            .all(|f| f.rule == "weaker-tests" && f.path == "tests/gone.rs"));
    }
}
