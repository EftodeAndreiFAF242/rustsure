//! Finds the shortcuts that make a build green without making the code right.
//!
//! Only new lines are judged. An old codebase is not the agent's fault.

use crate::git::{Change, Diff};
use crate::lex::{self, Line};
use std::collections::HashMap;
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
        why: "panics when this fails; return an error with `?`, or use `.expect(\"why this cannot fail\")` if it truly cannot",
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

/// `unwrap` right after these is no shortcut. A lock and a thread only pass on a panic
/// that has happened already, and Clippy itself reads a regex that is written in the code.
const FINE_TO_UNWRAP: &[&str] = &[
    ".lock()",
    ".read()",
    ".write()",
    ".join()",
    "Regex::new(\"\")",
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
    run_on(diff, |path| {
        std::fs::read_to_string(root.join(path)).unwrap_or_default()
    })
}

/// "1 test", "2 tests".
pub fn counted(count: usize, thing: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {thing}{s}")
}

/// The same without a disk: `read` gives the current text of a file. The page in `web/`
/// uses it.
pub fn run_on(diff: &Diff, read: impl Fn(&Path) -> String) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut tests = Balance::default();
    let mut asserts = Balance::default();
    let mut old = OldLines::of(diff);

    for change in &diff.changes {
        let path = change.path.to_string_lossy().replace('\\', "/");
        let source = read(&change.path);
        if change.has_extension("rs") {
            let lines = lex::scan(&source);
            count_tests(change, &lines, &mut tests, &mut asserts);
            rust_file(&path, change, &lines, &source, &mut old, &mut findings);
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
                    "{} removed and {} added; if the behaviour changed on purpose, say so and pass --allow-fewer-tests",
                    counted(balance.removed, what),
                    balance.added
                ),
            });
        }
    }
    findings.sort_by(|a, b| (a.level, &a.path, a.line).cmp(&(b.level, &b.path, b.line)));
    findings
}

/// The lines that went away. One that comes back somewhere else was moved, and is as
/// old as before.
#[derive(Default)]
struct OldLines<'a> {
    count: HashMap<&'a str, usize>,
    /// A moved `unsafe` block may have lost the comment that explained it.
    safety: bool,
}

impl<'a> OldLines<'a> {
    fn of(diff: &'a Diff) -> OldLines<'a> {
        let mut old = OldLines::default();
        let rust = diff.changes.iter().filter(|c| c.has_extension("rs"));
        for line in rust.flat_map(|c| &c.removed) {
            old.safety |= line.to_ascii_uppercase().contains("SAFETY");
            *old.count.entry(line.trim()).or_default() += 1;
        }
        old
    }

    /// Was this line only moved? Every old line counts once.
    fn take(&mut self, line: &str) -> bool {
        let left = self.count.get_mut(line.trim()).filter(|n| **n > 0);
        left.map(|n| *n -= 1).is_some()
    }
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

/// Tests, benches, examples and build scripts may panic freely. Also whole crates such
/// as `test-utils` and `parser-tests`, and code that a program wrote.
fn is_test_path(path: &str) -> bool {
    let is_test = |part: &str| {
        let name = part.trim_end_matches(".rs").replace('-', "_");
        let helper = ["test_util", "test_helper", "test_support"];
        matches!(
            name.as_str(),
            "test" | "tests" | "benches" | "examples" | "fuzz" | "fixtures" | "e2e" | "generated"
        ) || name.starts_with("doctest")
            || name.ends_with("_e2e")
            || name.ends_with("_testing")
            || name.ends_with("_test")
            || name.ends_with("_tests")
            || helper.iter().any(|start| name.starts_with(start))
            || part == "build.rs"
    };
    path.split('/').any(is_test)
}

fn rust_file(
    path: &str,
    change: &Change,
    lines: &[Line],
    source: &str,
    old: &mut OldLines,
    out: &mut Vec<Finding>,
) {
    let test_path = is_test_path(path);
    let imported: Vec<&str> = BLOCKING_IF_IMPORTED
        .iter()
        .filter(|(import, _)| source.contains(import))
        .map(|(_, call)| *call)
        .collect();
    let mut clones = 0;
    let mut first_clone = 0;
    let text: Vec<&str> = source.lines().collect();

    for (i, line) in lines.iter().enumerate() {
        let number = i + 1;
        let code = line.code.as_str();
        if !change.touches(number) || code.trim().is_empty() || accepted(lines, i) {
            continue;
        }
        let mut found: Vec<(Level, &'static str, String)> = Vec::new();
        let mut add = |level, rule, why: String| found.push((level, rule, why));
        let in_test = test_path || line.in_test;
        let in_product = if in_test { Level::Note } else { Level::Block };

        // These matter in tests too.
        match ignored(code) {
            Some(Ignored::Silently) => add(
                Level::Block,
                "ignored-test",
                "a skipped test proves nothing; fix it, or say why: `#[ignore = \"...\"]`".into(),
            ),
            Some(Ignored::WithReason) if is_new_test(change, lines, i) => add(
                Level::Note,
                "ignored-test",
                "a skipped test proves nothing; is the reason good enough?".into(),
            ),
            // The usual way to get rid of a test that fails.
            Some(Ignored::WithReason) => add(
                Level::Block,
                "ignored-test",
                "this test ran before and is now switched off; fix it, or the code it tests".into(),
            ),
            None => {}
        }
        if (code.contains("#[allow(") || code.contains("#![allow("))
            && !line.in_macro
            && !gives_reason(lines, i)
        {
            add(
                in_product,
                "silenced-lint",
                "fix what the lint points at, or use `#[expect(lint, reason = \"...\")]`".into(),
            );
        }
        if opens_unsafe(code) && !has_safety_comment(lines, i) {
            add(
                in_product,
                "unsafe",
                "needs a `// SAFETY:` comment that says why every requirement of the call holds"
                    .into(),
            );
        }
        for rule in RULES.iter().filter(|_| !in_test) {
            let hit = rule.needles.iter().any(|n| contains_call(code, n));
            let fine = match rule.name {
                "unwrap" => fine_to_unwrap(lines, i),
                "escape-hatch" => code.contains("transmute") && has_safety_comment(lines, i),
                _ => false,
            };
            if hit && !fine {
                add(rule.level, rule.name, rule.why.into());
            }
        }
        if line.in_async && !in_test {
            let hit = BLOCKING
                .iter()
                .chain(&imported)
                .find(|n| contains_call(code, n));
            if let Some(call) = hit {
                add(
                    Level::Block,
                    "blocking-in-async",
                    format!("`{}` holds up every other task on this thread; use the async version or `spawn_blocking`", call.trim_matches(&['(', '.', ':'][..])),
                );
            }
        }
        if !found.is_empty() {
            let moved = old.take(text.get(i).unwrap_or(&""));
            found.retain(|(_, rule, _)| {
                let count = match *rule {
                    "unwrap" => unwraps,
                    "unsafe" => unsafe_blocks,
                    _ => return !moved,
                };
                let edited = was_there(change, lines, number, count);
                if edited && !moved {
                    // This old line is used up. It cannot excuse a copy somewhere else.
                    let mut before = change.old_lines(number).iter();
                    before.any(|line| count(line) > 0 && old.take(line));
                }
                !edited && (!moved || (*rule == "unsafe" && old.safety))
            });
        }
        out.extend(found.into_iter().map(|(level, rule, why)| Finding {
            level,
            rule,
            path: path.into(),
            line: number,
            why,
        }));
        if code.contains(".clone()") && !in_test {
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

enum Ignored {
    Silently,
    WithReason,
}

/// Is this the `#[ignore]` of a test? In rstest a parameter can have one too, and
/// there it only means that the parameter is no part of the test's name.
fn ignored(code: &str) -> Option<Ignored> {
    let (before, after) = code.split_once("#[ignore")?;
    let (inside, after) = after.split_once(']').unwrap_or((after, ""));
    let after = after.trim_start();
    let starts_item = ["#[", "fn ", "async ", "pub ", "unsafe "];
    let on_test = (before.trim().is_empty() || before.trim_end().ends_with(']'))
        && (after.is_empty() || starts_item.iter().any(|start| after.starts_with(start)));
    let reason = inside.contains('=');
    on_test.then_some(if reason {
        Ignored::WithReason
    } else {
        Ignored::Silently
    })
}

/// Did the function below this attribute come with the same change?
fn is_new_test(change: &Change, lines: &[Line], i: usize) -> bool {
    let mut below = (i..lines.len()).take(12);
    below
        .find(|at| lines[*at].code.contains("fn "))
        .is_some_and(|at| change.touches(at + 1))
}

/// `.lock().unwrap()`, also when rustfmt has put `.unwrap()` on a line of its own.
fn unwraps(code: &str) -> usize {
    code.matches(".unwrap").count() - code.matches(".unwrap_or").count()
}

fn unsafe_blocks(code: &str) -> usize {
    usize::from(opens_unsafe(code))
}

/// Was the line only edited? Then its place has at least as many of these in the old
/// lines as in the new ones, and nothing got worse.
fn was_there(change: &Change, lines: &[Line], number: usize, count: fn(&str) -> usize) -> bool {
    let Some(hunk) = change.hunk(number) else {
        return false;
    };
    let old = lex::scan(&change.old_lines(number).join("\n"));
    // An `unsafe` block that loses its explanation did get worse.
    if old
        .iter()
        .any(|l| l.comment.to_ascii_uppercase().contains("SAFETY"))
    {
        return false;
    }
    let new = lines.iter().skip(hunk.new.start - 1).take(hunk.new.len());
    let sum = |lines: &mut dyn Iterator<Item = &Line>| lines.map(|l| count(&l.code)).sum::<usize>();
    sum(&mut old.iter()) >= sum(&mut new.into_iter())
}

fn fine_to_unwrap(lines: &[Line], i: usize) -> bool {
    let code = lines[i].code.trim();
    let before = if i > 0 { lines[i - 1].code.trim() } else { "" };
    code.match_indices(".unwrap").all(|(at, _)| {
        let owner = if at == 0 { before } else { &code[..at] };
        code[at..].starts_with(".unwrap()") && FINE_TO_UNWRAP.iter().any(|end| owner.ends_with(end))
            || code[at..].starts_with(".unwrap_or")
    })
}

/// `reason = "..."`, or a comment. An attribute can span lines, so look until it closes.
fn gives_reason(lines: &[Line], i: usize) -> bool {
    let mut names = String::new();
    for line in lines.iter().skip(i).take(12) {
        if line.code.contains("reason") || is_sentence(&line.comment) {
            return true;
        }
        // The text in `.expect("...")` is the reason that Clippy cannot see.
        if line.code.contains("allow(clippy::expect_used)") {
            return true;
        }
        names += &line.code;
        if line.code.contains(")]") {
            break;
        }
    }
    let above = lines[..i].iter().rev();
    // Other attributes and the documentation may stand between the two.
    let above = above.take_while(|l| {
        let code = l.code.trim();
        code.starts_with("#[") || code.is_empty() && !l.comment.is_empty()
    });
    let names = names.split_once("allow(").map_or("", |(_, names)| names);
    let comments = above.filter(|l| !l.comment.starts_with(['/', '!']));
    let comments: Vec<&str> = comments.map(|l| l.comment.as_str()).collect();
    comments.iter().any(|text| is_about(text, names))
}

fn is_sentence(comment: &str) -> bool {
    comment.split_whitespace().count() >= 2
}

/// Agents comment on everything, so a comment above counts only if it is about the lint,
/// or gives a reason.
fn is_about(comment: &str, lints: &str) -> bool {
    let comment = comment.to_ascii_lowercase();
    let mut words = comment.split(|c: char| !c.is_alphanumeric());
    if words.any(|word| matches!(word, "because" | "since" | "so" | "therefore" | "avoid")) {
        return true;
    }
    let comment = comment.replace(' ', "_");
    let lints = lints.split(|c: char| !c.is_alphanumeric() && c != '_');
    let mut words = lints
        .filter(|name| !name.is_empty() && *name != "clippy")
        .map(|name| match name {
            "deprecated" => "deprecate", // people write "deprecates the old name"
            _ => name,
        })
        .chain(["allow", "lint", "clippy"]);
    comment.trim_matches('_').contains('_') && words.any(|word| comment.contains(word))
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
    let mut above = String::new();
    for (i, raw) in source.lines().enumerate() {
        let (line, comment) = raw.split_once(" #").unwrap_or((raw, ""));
        let line = line.trim();
        // The comment that stands directly above the present line.
        let explained = std::mem::take(&mut above);
        if line.starts_with('#') {
            above = format!("{explained} {}", raw.trim_start_matches(['#', ' ']));
        }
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
            if is_sentence(comment) || is_about(&explained, key) {
                continue;
            }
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
    use crate::git::Hunk;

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
            let mut old = OldLines::default();
            rust_file(
                path,
                &change,
                &lex::scan(source),
                source,
                &mut old,
                &mut out,
            );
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
    fn a_comment_can_be_the_reason_for_a_silenced_lint() {
        let fine = [
            "#[allow(dead_code)] // only the Windows build calls it\nfn a() {}\n",
            "#[allow(\n    clippy::x, // the names come from the C header\n)]\nfn a() {}\n",
            "// We allow the old name for one more release.\n#[allow(deprecated)]\nfn a() {}\n",
            "// Newer versions deprecate the old name.\n#[allow(deprecated)]\nfn a() {}\n",
            "// Two calls to avoid a copy.\n#[allow(clippy::x)]\nfn a() {}\n",
            "#[allow(clippy::expect_used)]\nlet a = b.expect(\"checked above\");\n",
            "// `at` is from char_indices, so it is a boundary.\n#[allow(clippy::string_slice)]\nfn a() {}\n",
            "// too many arguments, but each is used once\n#[inline]\n#[allow(clippy::too_many_arguments)]\nfn a() {}\n",
        ];
        for src in fine {
            assert_eq!(audit("src/lib.rs", src), [], "{src}");
        }
        let not = [
            "#[allow(dead_code)] // later\nfn a() {}\n",
            "// Adds two numbers.\n#[allow(dead_code)]\nfn a() {}\n",
            "/// Not dead code, honestly.\n#[allow(dead_code)]\nfn a() {}\n",
            "// allow it\nfn b() {}\n#[allow(dead_code)]\nfn a() {}\n",
        ];
        for src in not {
            assert_eq!(audit("src/lib.rs", src).len(), 1, "{src}");
        }
        let made =
            "fn a() -> T {\n    quote! {\n        #[allow(deprecated)]\n        x\n    }\n}\n";
        assert_eq!(audit("src/lib.rs", made), []);
        let toml = "[lints.clippy]\na_b = \"allow\" # the parser needs it\n# a_b: see above\na_b = \"allow\"\n# Lints\nc_d = \"allow\"\n";
        assert_eq!(
            audit("Cargo.toml", toml),
            [("silenced-lint", 6, Level::Block)]
        );
    }

    #[test]
    fn some_unwraps_only_pass_a_panic_on() {
        let fine = "fn a() {\n    m.lock().unwrap().push(1);\n    let g = self\n        .map\n        .read()\n        .unwrap();\n    t.join().unwrap();\n    Regex::new(r\"^a+$\").unwrap();\n}\n";
        assert_eq!(audit("src/lib.rs", fine), []);
        let not = "fn a() {\n    m.lock().unwrap().pop().unwrap();\n    Regex::new(&input).unwrap();\n    file.read(&mut buffer).unwrap();\n    path.parent()\n        .unwrap();\n}\n";
        let lines: Vec<usize> = audit("src/lib.rs", not).iter().map(|f| f.1).collect();
        assert_eq!(lines, [2, 3, 4, 6]);
    }

    #[test]
    fn tells_a_skipped_test_from_a_parameter() {
        let src = "#[test]\n#[ignore]\nfn a() {}\n#[test] #[ignore = \"needs a network\"] fn b() {}\nfn c(#[ignore] p: P) {}\n#[rstest]\nfn d(\n    #[ignore] p: P,\n) {}\n";
        assert_eq!(
            audit("tests/a.rs", src),
            [
                ("ignored-test", 2, Level::Block),
                ("ignored-test", 4, Level::Note)
            ]
        );
    }

    #[test]
    fn a_reason_does_not_switch_off_an_old_test() {
        let source = "#[test]\n#[ignore = \"flaky\"]\nfn old() {}\n#[test]\n#[ignore = \"needs a printer\"]\nfn new() {}\n";
        let change = Change {
            path: "tests/a.rs".into(),
            added: vec![2, 4, 5, 6],
            ..Change::default()
        };
        let (mut old, mut out) = (OldLines::default(), Vec::new());
        let lines = lex::scan(source);
        rust_file("tests/a.rs", &change, &lines, source, &mut old, &mut out);
        let found: Vec<_> = out.iter().map(|f| (f.line, f.level)).collect();
        assert_eq!(found, [(2, Level::Block), (5, Level::Note)]);
    }

    #[test]
    fn knows_where_tests_live() {
        for path in [
            "src/server/test.rs",
            "crates/test-utils/src/lib.rs",
            "parser-tests/src/run.rs",
            "src/test_helpers.rs",
            "src/json_test.rs",
            "build.rs",
            "http/fuzz/fuzz_targets/request.rs",
            "src/doctest_setup.rs",
            "src/client/xds_e2e.rs",
            "git2-testing/src/lib.rs",
            "api/generated/user.pb.rs",
        ] {
            assert!(is_test_path(path), "{path}");
        }
        for path in ["src/latest.rs", "src/contest/a.rs", "src/testimony.rs"] {
            assert!(!is_test_path(path), "{path}");
        }
        // Lints and `unsafe` in tests are worth a look, and no more.
        let src = "#[allow(dead_code)]\nfn a() { unsafe { f() } }\n";
        let found = audit("tests/a.rs", src);
        assert!(found.len() == 2 && found.iter().all(|f| f.2 == Level::Note));
    }

    #[test]
    fn moved_code_is_not_new() {
        let folder = std::env::temp_dir().join(format!("rustsure-moved-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let new = "pub fn a() {\n    x.unwrap();\n    x.unwrap();\n    unsafe { f() }\n}\n";
        std::fs::write(folder.join("new.rs"), new).unwrap();
        let blamed = |removed: &[&str]| {
            let gone = Change {
                path: "old.rs".into(),
                removed: removed.iter().map(|line| line.to_string()).collect(),
                ..Change::default()
            };
            let come = Change {
                path: "new.rs".into(),
                is_new: true,
                ..Change::default()
            };
            let diff = Diff {
                base: "HEAD".into(),
                changes: vec![gone, come],
            };
            let found = run(&folder, &diff);
            found.iter().map(|f| f.line).collect::<Vec<_>>()
        };
        // One of the two was there before, the other one is new.
        assert_eq!(blamed(&["  x.unwrap();", "  unsafe { f() }"]), [3]);
        // The block lost its explanation on the way.
        let lost = ["// SAFETY: checked", "unsafe { f() }"];
        assert_eq!(blamed(&lost), [2, 3, 4]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn an_edited_line_is_not_new() {
        // The old lines and the new ones, both at line 1.
        let blamed = |old: &str, new: &str| {
            let count = new.lines().count();
            let change = Change {
                path: "src/a.rs".into(),
                added: (1..=count).collect(),
                removed: old.lines().map(String::from).collect(),
                hunks: vec![Hunk {
                    new: 1..1 + count,
                    old: 0..old.lines().count(),
                }],
                is_new: false,
            };
            let (lines, mut out) = (lex::scan(new), Vec::new());
            rust_file(
                "src/a.rs",
                &change,
                &lines,
                new,
                &mut OldLines::default(),
                &mut out,
            );
            out.iter().map(|f| f.rule).collect::<Vec<_>>()
        };
        assert!(blamed(
            "a.lock().unwrap().pop().unwrap();",
            "a.lock().pop().unwrap();"
        )
        .is_empty());
        assert!(blamed("unsafe { f(a) }", "unsafe { f(b) }").is_empty());
        assert!(blamed("// None: a.unwrap()\na.unwrap();", "b.unwrap();").is_empty());
        // It must not hide what got worse.
        assert_eq!(blamed("a?;", "a.unwrap();"), ["unwrap"]);
        assert_eq!(blamed("a.unwrap_or(1);", "a.unwrap();"), ["unwrap"]);
        assert_eq!(blamed("// a.unwrap()\na?;", "a.unwrap();"), ["unwrap"]);
        assert_eq!(
            blamed("a.unwrap();", "a.unwrap();\nb.unwrap();"),
            ["unwrap"; 2]
        );
        assert_eq!(
            blamed("// SAFETY: checked\nunsafe { f() }", "unsafe { f() }"),
            ["unsafe"]
        );
        let lints = ["#[allow(dead_code)]", "#[allow(clippy::all)]"];
        assert_eq!(blamed(lints[0], lints[1]), ["silenced-lint"]);
        assert_eq!(blamed("todo!()", "todo!(\"later\")"), ["unfinished"]);
    }

    #[test]
    fn a_transmute_needs_a_safety_comment() {
        let src = "fn a() {\n    // SAFETY: same layout\n    unsafe { transmute(b) }\n}\n";
        assert!(audit("src/a.rs", src).is_empty());
        assert_eq!(audit("src/a.rs", &src.replace("SAFETY", "note")).len(), 2);
    }

    #[test]
    fn an_old_line_excuses_only_one_new_line() {
        // `a.unwrap()` stays inside of a new block, or is edited. The copy is new.
        for first in ["{\n    a.unwrap();\n}", "b.unwrap();\n\n"] {
            let new = format!("{first}\nfn copy() {{\n    a.unwrap();\n}}\n");
            let change = Change {
                path: "src/a.rs".into(),
                added: (1..=6).collect(),
                removed: vec!["a.unwrap();".into()],
                hunks: vec![
                    Hunk {
                        new: 1..4,
                        old: 0..1,
                    },
                    Hunk {
                        new: 4..7,
                        old: 1..1,
                    },
                ],
                is_new: false,
            };
            let diff = Diff {
                base: "HEAD".into(),
                changes: vec![change],
            };
            let (lines, mut out) = (lex::scan(&new), Vec::new());
            let mut old = OldLines::of(&diff);
            rust_file(
                "src/a.rs",
                &diff.changes[0],
                &lines,
                &new,
                &mut old,
                &mut out,
            );
            assert_eq!(
                out.iter().map(|f| f.line).collect::<Vec<_>>(),
                [5],
                "{first}"
            );
        }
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
