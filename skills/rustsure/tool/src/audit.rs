//! Finds the shortcuts that make a build green without making the code right.
//!
//! Only new lines are judged. An old codebase is not the agent's fault.

use crate::git::{self, Change, Diff};
use crate::lex::{self, is_test_marker, Line};
use before::Before;
use blocking::Imports;
use project::Project;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};

// With their paths, because `web/` uses this file from another folder.
#[path = "audit/before.rs"]
mod before;
#[path = "audit/blocking.rs"]
mod blocking;
#[path = "audit/project.rs"]
mod project;
#[path = "audit/settings.rs"]
mod settings;
#[path = "audit/weaker.rs"]
mod weaker;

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

const BLOCKING: &str = "blocking-in-async";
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
        needles: &["todo!(", "todo! {", "todo![", "unimplemented!(", "unimplemented! {"],
        why: "unfinished code compiles and then panics at run time",
    },
    Rule {
        name: "unwrap",
        level: Level::Block,
        needles: &["unwrap"], // see `unwraps`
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
const FINE_TO_UNWRAP: &[&str] = &[".lock()", ".read()", ".write()", ".join()"];

pub fn run(root: &Path, diff: &Diff) -> Vec<Finding> {
    // The compiler wants UTF-8. One wrong byte must not hide the rest of the file.
    let read = |path: &Path| {
        let bytes = std::fs::read(root.join(path)).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let rust_files = |folder: &Path| {
        let mut files = Vec::new();
        git::walk(&root.join(folder), &mut |file| {
            let file = file.strip_prefix(root).unwrap_or(file);
            if file.extension().is_some_and(|e| e == "rs") {
                files.push(file.to_path_buf());
            }
        });
        files
    };
    run_on(diff, &read, &rust_files)
}

/// "1 test", "2 tests".
pub fn counted(count: usize, thing: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {thing}{s}")
}

/// A changed Rust file with both of its sides.
struct File<'a> {
    path: String,
    change: &'a Change,
    source: String,
    lines: Vec<Line>,
    before: Before,
    old: Vec<Line>,
    /// All of it is test code, because of its path or its `mod` line.
    is_test: bool,
}

impl File<'_> {
    fn added(&self) -> impl Iterator<Item = (usize, &Line)> {
        let lines = self.lines.iter().enumerate();
        lines.filter(|(i, _)| self.change.touches(i + 1))
    }

    fn removed(&self) -> impl Iterator<Item = (usize, &Line)> {
        self.before
            .removed()
            .filter_map(|i| Some((i, self.old.get(i)?)))
    }
}

/// The same without a disk: `read` gives the current text of a file, `rust_files` the
/// Rust files below a folder. The page in `web/` uses it.
pub fn run_on(
    diff: &Diff,
    read: &dyn Fn(&Path) -> String,
    rust_files: &dyn Fn(&Path) -> Vec<PathBuf>,
) -> Vec<Finding> {
    let project = Project {
        read,
        rust_files,
        modules: RefCell::default(),
    };
    let mut findings = Vec::new();
    let mut files: Vec<File> = Vec::new();
    for change in diff.changes.iter().filter(|c| c.has_extension("rs")) {
        let source = read(&change.path);
        let before = Before::of(change, &source);
        let file = File {
            path: change.path.to_string_lossy().replace('\\', "/"),
            change,
            lines: lex::scan(&source),
            old: lex::scan(&before.text),
            source,
            before,
            is_test: false,
        };
        project.learn(&change.path, &file.old, &file.lines);
        files.push(file);
    }
    for file in &mut files {
        file.is_test = is_test_path(&file.path) || project.is_test_module(&file.change.path);
    }

    let mut old = OldLines::of(&files);
    for file in &files {
        rust_file(file, &project, &mut old, &mut findings);
    }
    let is_new_file = |path: &Path| {
        let mut changes = diff.changes.iter().filter(|c| c.path == path);
        changes.any(|c| c.is_new || c.removed.is_empty() && c.added.first() == Some(&1))
    };
    for change in &diff.changes {
        let path = change.path.to_string_lossy().replace('\\', "/");
        if settings::is_settings(&path) {
            let source = read(&change.path);
            settings::judge(
                &path,
                change,
                &source,
                &project,
                &is_new_file,
                &mut findings,
            );
        }
    }
    findings.extend(lost_modules(&files, &project));
    findings.extend(lost_lints(diff, &files, read));
    findings.extend(fewer_tests(&files));
    findings.extend(changed_answers(diff));
    findings.sort_by(|a, b| (a.level, &a.path, a.line).cmp(&(b.level, &b.path, b.line)));
    fold_notes(findings)
}

/// Hundreds of equal notes hide the one that matters. The first of a file is enough,
/// and the next one says how many there are. A new crate has a name, so all stay.
fn fold_notes(mut findings: Vec<Finding>) -> Vec<Finding> {
    let folds = |f: &Finding| f.level == Level::Note && f.rule != "new-dependency";
    let mut all: HashMap<(&str, String), usize> = HashMap::new();
    for note in findings.iter().filter(|f| folds(f)) {
        *all.entry((note.rule, note.path.clone())).or_default() += 1;
    }
    let mut seen: HashMap<(&str, String), usize> = HashMap::new();
    findings.retain_mut(|note| {
        let place = (note.rule, note.path.clone());
        let all = all.get(&place).copied().unwrap_or(0);
        if !folds(note) || all <= 3 {
            return true;
        }
        let seen = seen.entry(place).or_default();
        *seen += 1;
        if *seen == 2 {
            note.why = format!("{} more like this in the file", all - 1);
        }
        *seen <= 2
    });
    findings
}

/// The lines that went away. One that comes back somewhere else was moved, and is as
/// old as before.
#[derive(Default)]
struct OldLines {
    /// By their code, apart for tests: what was fine there is new in the product.
    count: HashMap<(bool, String), usize>,
    /// The same for `unsafe` that nobody had explained.
    bare: HashMap<(bool, String), usize>,
}

impl OldLines {
    fn of(files: &[File]) -> OldLines {
        let mut old = OldLines::default();
        for file in files {
            for (i, line) in file.removed() {
                let key = (file.is_test || line.in_test, place(&file.old, i));
                if opens_unsafe(&line.code) && !has_safety_comment(&file.old, i) {
                    *old.bare.entry(key.clone()).or_default() += 1;
                }
                *old.count.entry(key).or_default() += 1;
            }
        }
        old
    }

    /// Was this line only moved? Every old line counts once.
    fn take(&mut self, rule: &str, in_test: bool, place: String) -> bool {
        let lines = match rule {
            "unsafe" => &mut self.bare,
            _ => &mut self.count,
        };
        let left = lines.get_mut(&(in_test, place));
        left.filter(|n| **n > 0).map(|n| *n -= 1).is_some()
    }
}

/// The code by which a moved line is known again. `unsafe {` and `.unwrap()` alone could
/// be from anywhere, so the line that belongs to them is a part of it.
fn place(lines: &[Line], i: usize) -> String {
    let code = lines[i].code.trim();
    let is_code = |line: &&Line| !line.code.trim().is_empty();
    let other = if code.starts_with('.') {
        lines[..i].iter().rev().find(is_code)
    } else if code.ends_with('{') {
        lines[i + 1..].iter().find(is_code)
    } else {
        None
    };
    format!("{code}{}", other.map_or("", |line| line.code.trim()))
}

#[derive(Default)]
struct Balance {
    added: usize,
    removed: usize,
    /// The first file that lost something.
    path: String,
}

impl Balance {
    fn count(&mut self, file: &File, counts: impl Fn(&Line) -> bool) {
        self.added += file.added().filter(|(_, line)| counts(line)).count();
        let mut removed = file.removed().filter(|(_, line)| counts(line)).count();
        // The same text, but now inside of a comment, or outside again.
        for (old, new) in &file.before.same {
            let (Some(old), Some(new)) = (file.old.get(*old), file.lines.get(*new)) else {
                continue;
            };
            if old.code != new.code {
                removed += usize::from(counts(old) && !counts(new));
                self.added += usize::from(counts(new) && !counts(old));
            }
        }
        self.removed += removed;
        if removed > 0 && self.path.is_empty() {
            self.path.clone_from(&file.path);
        }
    }
}

fn fewer_tests(files: &[File]) -> Vec<Finding> {
    let (mut tests, mut asserts) = (Balance::default(), Balance::default());
    for file in files {
        tests.count(file, |line| {
            is_test_marker(&line.code) || (file.is_test || line.in_test) && is_case(&line.code)
        });
        // An `assert!` in the product is no test. Often an error takes its place.
        asserts.count(file, |line| {
            (file.is_test || line.in_test) && has_assert(&line.code)
        });
    }
    let mut found = Vec::new();
    for (what, balance) in [("test", &tests), ("assertion", &asserts)] {
        if balance.removed > balance.added {
            found.push(Finding {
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
    found
}

/// `case(1, 2)` inside of `#[cfg_attr(windows, ...)]`, often on a line of its own.
fn is_case(code: &str) -> bool {
    let code = code.trim();
    let start = match code.strip_prefix("#[cfg_attr(") {
        Some(inside) => inside.split_once(" case").map_or("", |(_, rest)| rest),
        None if code.ends_with(';') => "", // a call
        None => code.strip_prefix("case").unwrap_or(""),
    };
    start.starts_with('(') || start.starts_with("::")
}

/// The file of a module can stay when its `mod x;` goes. Then nothing in it is built,
/// and its tests are gone without a removed line.
fn lost_modules(files: &[File], project: &Project) -> Vec<Finding> {
    let declared = |lines: &[Line]| project::modules(lines).into_iter().map(|m| m.name);
    let everywhere: BTreeSet<String> = files.iter().flat_map(|f| declared(&f.lines)).collect();
    let mut found = Vec::new();
    for file in files.iter().filter(|f| !f.source.is_empty()) {
        let gone = project::modules(&file.old).into_iter();
        for module in gone.filter(|m| !everywhere.contains(&m.name)) {
            let places = project::places(&file.change.path, &module.name);
            let tests = places.iter().map(|place| {
                let lines = lex::scan(&(project.read)(place));
                lines.iter().filter(|l| is_test_marker(&l.code)).count()
            });
            let tests: usize = tests.sum();
            if tests > 0 {
                found.push(Finding {
                    level: Level::Block,
                    rule: "weaker-tests",
                    path: file.path.clone(),
                    line: 0,
                    why: format!(
                        "`mod {};` is gone, so {} in its file no longer run",
                        module.name,
                        counted(tests, "test")
                    ),
                });
            }
        }
    }
    found
}

/// `#![deny(x)]` or `x = "deny"` was there and is gone, without a new place.
fn lost_lints(diff: &Diff, files: &[File], read: &dyn Fn(&Path) -> String) -> Vec<Finding> {
    let mut found = Vec::new();
    let manifests: Vec<(&Change, String)> = diff
        .changes
        .iter()
        .filter(|c| c.path.ends_with("Cargo.toml"))
        .map(|c| (c, read(&c.path)))
        .collect();
    let named: BTreeSet<String> = files
        .iter()
        .flat_map(|f| strict_lints(&f.lines, true))
        .collect();
    let is_kept = |name: &str| {
        let manifest =
            |text: &str| settings::has_lint(text, name.rsplit("::").next().unwrap_or(name));
        named.contains(name) || manifests.iter().any(|(_, text)| manifest(text))
    };
    let mut lose = |path: &Path, name: &str| {
        found.push(Finding {
            level: Level::Block,
            rule: "silenced-lint",
            path: path.to_string_lossy().replace('\\', "/"),
            line: 0,
            why: format!("`{name}` was an error before, and now nobody looks for it"),
        });
    };
    for file in files.iter().filter(|f| !f.source.is_empty()) {
        for name in strict_lints(&file.old, false) {
            if !strict_lints(&file.lines, true).contains(&name) && !is_kept(&name) {
                lose(&file.change.path, &name);
            }
        }
    }
    for (change, text) in manifests.iter().filter(|(_, text)| !text.is_empty()) {
        for name in settings::lost_lints(change, text) {
            if !is_kept(&name) {
                lose(&change.path, &name);
            }
        }
    }
    found
}

/// The lints in `#![deny(...)]` and `#![forbid(...)]`, or in any such attribute.
fn strict_lints(lines: &[Line], any_level: bool) -> Vec<String> {
    let mut found = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let code = line.code.trim();
        let Some(rest) = code.strip_prefix("#![") else {
            continue;
        };
        let strict = rest.starts_with("deny(") || rest.starts_with("forbid(");
        let is_lint =
            strict || any_level && (rest.starts_with("warn(") || rest.starts_with("allow("));
        if is_lint && !line.in_macro {
            let below = lines[i..].iter().take(60).map(|l| l.code.trim());
            let text = below.collect::<Vec<_>>().join(" ");
            let names = text
                .split_once('(')
                .map_or("", |(_, names)| lex::inside(names));
            found.extend(lex::arguments(names).into_iter().map(String::from));
        }
    }
    found
}

/// Files with the answers that tests expect. Tools write them, so a wrong new answer
/// looks like any other.
fn changed_answers(diff: &Diff) -> Option<Finding> {
    const ENDS: &[&str] = &[".snap", ".golden", ".expected", ".stderr", ".stdout"];
    const FOLDERS: &[&str] = &["golden", "goldens", "snapshots", "expected"];
    let is_answer = |change: &&Change| {
        let name = change.path.to_string_lossy();
        let mut folders = change.path.iter();
        let in_folder = folders.any(|part| FOLDERS.iter().any(|name| part == *name));
        let is_text = !change.has_extension("rs");
        let is_edited = !change.removed.is_empty() && !change.added.is_empty();
        is_edited && is_text && (in_folder || ENDS.iter().any(|end| name.ends_with(end)))
    };
    let mut changed = diff.changes.iter().filter(is_answer);
    let first = changed.next()?;
    let more = changed.count();
    let files = match more {
        0 => "this expected result".to_string(),
        _ => format!("this expected result and {more} more"),
    };
    Some(Finding {
        level: Level::Note,
        rule: "changed-answers",
        path: first.path.to_string_lossy().replace('\\', "/"),
        line: 0,
        why: format!("{files} changed; is the new one right, or only what the code does now?"),
    })
}

/// A macro or function that compares: `assert_eq!`, `prop_assert!`, `cx.assert_state(`,
/// `command.assert()`. One that is always true compares nothing.
fn has_assert(code: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let calls = code.match_indices("assert").any(|(at, _)| {
        let rest = code[at..].trim_start_matches(is_word);
        let before = code[..at].trim_end_matches(is_word);
        let is_new = before.trim_end().ends_with("fn");
        (rest.starts_with("!") || rest.starts_with('(')) && !is_new
    });
    calls && !code.contains("debug_assert") && !is_always_true(code)
}

/// `assert!(true)`, `assert_eq!(1, 1)`, `assert!(a || true)`
fn is_always_true(code: &str) -> bool {
    let Some((name, rest)) = code.split_once("!(") else {
        return false;
    };
    let parts = lex::arguments(lex::inside(rest));
    let is_plain =
        |text: &str| text.chars().all(|c| c.is_ascii_digit()) || text == "true" || text == "false";
    match parts[..] {
        [first, second, ..] if name.ends_with("assert_eq") => first == second && is_plain(first),
        [first, ..] if name.ends_with("assert") => {
            first == "true" || first.ends_with("|| true") || first.starts_with("true ||")
        }
        _ => false,
    }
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

/// How often each rule finds something in the lines of one side of a hunk, so that an
/// edited line is not taken for a new one.
#[derive(Default)]
struct Counts {
    hits: HashMap<&'static str, usize>,
    questions: usize,
}

fn counts(lines: &[Line], imports: &Imports, range: Range<usize>) -> Counts {
    let mut counts = Counts::default();
    for i in range {
        let Some(line) = lines.get(i) else { break };
        for (rule, hits) in hits(lines, imports, i) {
            *counts.hits.entry(rule).or_default() += hits;
        }
        counts.questions += line.code.matches('?').count();
    }
    counts
}

/// The rules that a line breaks which may have been like this before, and how often.
fn hits(lines: &[Line], imports: &Imports, i: usize) -> Vec<(&'static str, usize)> {
    let code = lines[i].code.as_str();
    let mut found = vec![("unwrap", unwraps(code))];
    if opens_unsafe(code) && !has_safety_comment(lines, i) {
        found.push(("unsafe", 1));
    }
    let others = RULES.iter().filter(|rule| rule.name != "unwrap");
    let others = others.filter(|rule| breaks(rule, lines, i));
    found.extend(others.map(|rule| (rule.name, 1)));
    if lines[i].in_async && imports.blocking_call(lines, i).is_some() {
        found.push((BLOCKING, 1));
    }
    found.retain(|(_, count)| *count > 0);
    found
}

/// The lines of a hunk in the old file, and what both of its sides have.
struct Sides {
    old: Range<usize>,
    was: Counts,
    now: Counts,
}

/// By the first new line of each hunk, counted once: a hunk can have thousands of lines.
struct Hunks(HashMap<usize, Sides>);

impl Hunks {
    fn of(file: &File, imports: &Imports) -> Hunks {
        let old_imports = Imports::of(&file.old);
        let pairs = file.change.hunks.iter().zip(&file.before.hunks);
        let sides = pairs.map(|(hunk, old)| {
            let new = hunk.new.start.saturating_sub(1)..hunk.new.end.saturating_sub(1);
            let sides = Sides {
                old: old.clone(),
                was: counts(&file.old, &old_imports, old.clone()),
                now: counts(&file.lines, imports, new),
            };
            (hunk.new.start, sides)
        });
        Hunks(sides.collect())
    }

    /// The hunk of a new line, if something stood there before.
    fn at(&self, file: &File, line: usize) -> Option<&Sides> {
        if file.change.old_lines(line).is_empty() {
            return None;
        }
        self.0.get(&file.change.hunk(line)?.new.start)
    }
}

type Found = (Level, &'static str, String);

fn rust_file(file: &File, project: &Project, old: &mut OldLines, out: &mut Vec<Finding>) {
    let mut found_here: Vec<Finding> = Vec::new();
    let imports = Imports::of(&file.lines);
    let hunks = Hunks::of(file, &imports);
    let raw: Vec<&str> = file.source.lines().collect();
    let names: BTreeSet<String> = weaker::tests(&file.old)
        .into_iter()
        .map(|t| t.name)
        .collect();
    let has_feature = |name: &str| declares_feature(project, &file.change.path, name);
    let mut clones = 0;
    let mut first_clone = 0;

    for (i, line) in file.added() {
        let number = i + 1;
        let code = line.code.as_str();
        if code.trim().is_empty() || accepted(&file.lines, i) {
            continue;
        }
        let in_test = file.is_test || line.in_test;
        let raw = raw.get(i).copied().unwrap_or("");
        let mut found: Vec<Found> = Vec::new();
        let is_new = |name: &str| !names.contains(name);
        found.extend(ignored_test(file, i, is_new));
        found.extend(attributes(&file.lines, i, in_test));
        if (in_test || is_for_test(&file.lines, i) || file.is_test)
            && weaker::needs_unknown_feature(code, raw, has_feature)
        {
            found.push((
                Level::Block,
                "ignored-test",
                "the crate has no such feature, so this is never compiled".into(),
            ));
        }
        if !in_test {
            found.extend(shortcuts(&file.lines, i, raw));
            if line.in_async {
                found.extend(blocking(&imports, &file.lines, i));
            }
            let hides = |sides: &Sides| sides.now.questions < sides.was.questions;
            if code.contains(".unwrap_or_default()") && hunks.at(file, number).is_some_and(hides) {
                found.push((
                    Level::Note,
                    "dropped-error",
                    "this passed the error on before, and now it continues with an empty value"
                        .into(),
                ));
            }
            if code.contains(".clone()") {
                clones += code.matches(".clone()").count();
                if first_clone == 0 {
                    first_clone = number;
                }
            }
        }
        found.retain(|(_, rule, _)| !is_old(file, &hunks, old, i, rule, in_test));
        found_here.extend(found.into_iter().map(|(level, rule, why)| Finding {
            level,
            rule,
            path: file.path.clone(),
            line: number,
            why,
        }));
    }

    if clones >= 5 {
        found_here.push(Finding {
            level: Level::Note,
            rule: "many-clones",
            path: file.path.clone(),
            line: first_clone,
            why: format!("{clones} new `.clone()` calls in this file; are they design, or a way around the borrow checker?"),
        });
    }
    if let Some(at) = written_by_a_program(&file.lines) {
        let count = found_here
            .iter()
            .filter(|f| f.level == Level::Block)
            .count();
        found_here.clear();
        if count > 0 {
            found_here.push(Finding {
                level: Level::Note,
                rule: "generated-code",
                path: file.path.clone(),
                line: at + 1,
                why: format!(
                    "a program wrote this file, it says; {} in it not judged",
                    counted(count, "finding")
                ),
            });
        }
    }
    let touched = |at: usize| file.change.touches(at + 1);
    let weaker = weaker::compare(&file.old, &file.lines, touched).into_iter();
    let weaker = weaker.filter(|w| !accepted(&file.lines, w.at));
    found_here.extend(weaker.map(|w| Finding {
        level: if w.is_note { Level::Note } else { Level::Block },
        rule: "weaker-tests",
        path: file.path.clone(),
        line: w.at + 1,
        why: w.why,
    }));
    out.append(&mut found_here);
}

/// Was the line only moved or edited? Then nothing got worse.
fn is_old(
    file: &File,
    hunks: &Hunks,
    old: &mut OldLines,
    i: usize,
    rule: &str,
    in_test: bool,
) -> bool {
    let moved = old.take(rule, in_test, place(&file.lines, i));
    let Some(Sides {
        old: before,
        was,
        now,
    }) = hunks.at(file, i + 1)
    else {
        return moved;
    };
    // Its place has at least as many of these in the old lines as in the new ones.
    let count = |side: &Counts| side.hits.get(rule).copied().unwrap_or(0);
    // Who touches unfinished code should finish it.
    let edited = count(was) > 0 && count(was) >= count(now) && rule != "unfinished";
    if edited && !moved {
        // This old line is used up. It cannot excuse a copy somewhere else.
        for at in before.clone() {
            let Some(line) = file.old.get(at) else { break };
            let in_test = file.is_test || line.in_test;
            let has = match rule {
                "unwrap" => unwraps(&line.code) > 0,
                "unsafe" => opens_unsafe(&line.code),
                name => RULES
                    .iter()
                    .any(|r| r.name == name && breaks(r, &file.old, at)),
            };
            if has && old.take(rule, in_test, place(&file.old, at)) {
                break;
            }
        }
    }
    moved || edited
}

/// These matter in tests too.
fn ignored_test(file: &File, i: usize, is_new: impl Fn(&str) -> bool) -> Option<Found> {
    let ignored = ignored(&file.lines[i].code)?;
    let is_new = is_new_test(file.change, &file.lines, i, is_new);
    let (level, why) = match ignored {
        Ignored::Silently if is_new && is_the_custom(&file.old) => (
            Level::Note,
            "a skipped test proves nothing; do you run it with `--ignored`?",
        ),
        Ignored::Silently => (
            Level::Block,
            "a skipped test proves nothing; fix it, or say why: `#[ignore = \"...\"]`",
        ),
        Ignored::WithReason if is_new => (
            Level::Note,
            "a skipped test proves nothing; is the reason good enough?",
        ),
        // The usual way to get rid of a test that fails.
        Ignored::WithReason => (
            Level::Block,
            "this test ran before and is now switched off; fix it, or the code it tests",
        ),
    };
    Some((level, "ignored-test", why.into()))
}

/// Most tests of the old file are skipped like this: a script runs them another way.
fn is_the_custom(old: &[Line]) -> bool {
    let is_skipped = |line: &&Line| matches!(ignored(&line.code), Some(Ignored::Silently));
    let skipped = old.iter().filter(is_skipped).count();
    let tests = old.iter().filter(|line| lex::is_test_marker(&line.code));
    skipped > 0 && skipped * 2 >= tests.count()
}

fn attributes(lines: &[Line], i: usize, in_test: bool) -> Vec<Found> {
    let mut found = Vec::new();
    let code = lines[i].code.as_str();
    let in_product = if in_test { Level::Note } else { Level::Block };
    let silences = |word: &str| {
        let word = format!("{word}(");
        let starts = [format!("#[{word}"), format!("#![{word}")];
        starts.iter().any(|start| code.contains(start))
            || always(code, &[true, false]).is_some_and(|attribute| attribute.starts_with(&word))
    };
    if silences("allow") && !lines[i].in_macro && !gives_reason(lines, i) && !for_bindings(lines, i)
    {
        found.push((
            in_product,
            "silenced-lint",
            "fix what the lint points at, or use `#[expect(lint, reason = \"...\")]`".into(),
        ));
    }
    if silences("expect") && !in_test && !lines[i].in_macro && !gives_reason(lines, i) {
        found.push((
            Level::Note,
            "silenced-lint",
            "why is this expected? `#[expect(lint, reason = \"...\")]`".into(),
        ));
    }
    if opens_unsafe(code) && !has_safety_comment(lines, i) {
        found.push((
            in_product,
            "unsafe",
            "needs a `// SAFETY:` comment that says why every requirement of the call holds".into(),
        ));
    }
    found
}

fn breaks(rule: &Rule, lines: &[Line], i: usize) -> bool {
    let code = lines[i].code.as_str();
    if rule.name == "unwrap" {
        return unwraps(code) > 0 && !fine_to_unwrap(lines, i);
    }
    let is_explained = rule.name == "escape-hatch"
        && (code.contains("transmute") && is_safe_inside(lines, i)
            || code.contains("mem::forget(") && explains_forget(lines, i));
    rule.needles.iter().any(|n| contains_call(code, n)) && !is_explained
}

/// The table of rules, for code outside of tests.
fn shortcuts(lines: &[Line], i: usize, raw: &str) -> Vec<Found> {
    let code = lines[i].code.as_str();
    let mut found = Vec::new();
    let broken = RULES.iter().filter(|rule| breaks(rule, lines, i));
    found.extend(broken.map(|rule| (rule.level, rule.name, rule.why.into())));
    if code.contains(".expect(\"\")") && raw.contains(".expect(\"\")") {
        let why = "an empty reason is no reason; say why this cannot fail, or return an error";
        found.push((Level::Block, "empty-reason", why.into()));
    }
    found
}

fn blocking(imports: &Imports, lines: &[Line], i: usize) -> Option<Found> {
    let call = imports.blocking_call(lines, i)?;
    let why = format!("`{call}` holds up every other task on this thread; use the async version or `spawn_blocking`");
    Some((Level::Block, BLOCKING, why))
}

/// An attribute that stands above `#[test]`, or one for the whole file.
fn is_for_test(lines: &[Line], i: usize) -> bool {
    let mut below = lines[i..].iter().take(12);
    let attributes = below.by_ref();
    attributes
        .take_while(|l| l.code.trim_start().starts_with("#[") || l.code.trim().is_empty())
        .any(|l| is_test_marker(&l.code))
}

/// Reads the nearest `Cargo.toml` above the file. When in doubt, yes.
fn declares_feature(project: &Project, path: &Path, name: &str) -> bool {
    let folders = path.ancestors().skip(1);
    let mut texts = folders.map(|folder| (project.read)(&folder.join("Cargo.toml")));
    match texts.find(|text| !text.is_empty()) {
        Some(text) => text.contains(name),
        None => true,
    }
}

/// The line that says so. A comment for readers, not the documentation: that can be
/// about code that others generate.
fn written_by_a_program(lines: &[Line]) -> Option<usize> {
    let says = |line: &Line| {
        let comment = line.comment.to_ascii_lowercase();
        let has = |words: &str| comment.contains(words);
        !comment.starts_with(['/', '!'])
            && (has("@generated")
                || has("automatically generated")
                || has("autogenerated")
                || has("auto-generated")
                || comment.trim_start().starts_with("generated by")
                || has("generated") && (has("do not edit") || has("do not modify")))
    };
    // windows-bindgen writes no comment, but nobody else puts a space before the colon.
    let is_binding =
        |line: &Line| line.code.starts_with("windows_link::link!") && line.code.contains(" : ");
    let is_head = |line: &&Line| {
        let code = line.code.trim_start();
        code.is_empty() || code.starts_with('#') || is_binding(line)
    };
    let head = lines.iter().take(20).take_while(is_head);
    head.enumerate()
        .find(|(_, line)| says(line) || is_binding(line))
        .map(|(at, _)| at)
}

/// `needle` in `code`, but not as the tail of a longer name (`my_todo!(`).
fn contains_call(code: &str, needle: &str) -> bool {
    code.match_indices(needle).any(|(at, _)| {
        needle.starts_with('.')
            || !code[..at]
                .chars()
                .next_back()
                // `&'static mut T` is a type and no `static mut`.
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '\'')
    })
}

fn gives_acceptance(comment: &str) -> bool {
    let reason = comment.split_once(ACCEPT);
    reason.is_some_and(|(_, reason)| reason.trim().len() >= 3)
}

fn accepted(lines: &[Line], i: usize) -> bool {
    let ok = |l: &Line| gives_acceptance(&l.comment);
    ok(&lines[i]) || (i > 0 && lines[i - 1].code.trim().is_empty() && ok(&lines[i - 1]))
}

enum Ignored {
    Silently,
    WithReason,
}

/// `#[cfg_attr(all(), ignore)]` is a long way to write `#[ignore]`. The part behind a
/// condition that is always true, in test builds, in other builds or in both.
fn always<'a>(code: &'a str, in_test: &[bool]) -> Option<&'a str> {
    let (_, rest) = code.split_once("cfg_attr(")?;
    let condition = *lex::arguments(lex::inside(rest)).first()?;
    let rest = rest.trim_start().strip_prefix(condition)?;
    let holds = |in_test: &bool| lex::holds(condition, *in_test) == Some(true);
    let is_always = in_test.iter().all(holds);
    is_always.then(|| rest.trim_start_matches([',', ' ']))
}

/// Is this the `#[ignore]` of a test? In rstest a parameter can have one too, and
/// there it only means that the parameter is no part of the test's name.
fn ignored(code: &str) -> Option<Ignored> {
    if always(code, &[true]).is_some_and(|attribute| attribute.starts_with("ignore")) {
        return Some(Ignored::Silently);
    }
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

/// Did the function below this attribute come with the same change? A test that only got
/// another line above it has its old name.
fn is_new_test(change: &Change, lines: &[Line], i: usize, is_new: impl Fn(&str) -> bool) -> bool {
    let mut below = (i..lines.len()).take(12);
    let named = below.find_map(|at| Some((at, weaker::function_name(&lines[at].code)?)));
    named.is_some_and(|(at, name)| change.touches(at + 1) && is_new(name))
}

/// `.unwrap()` and its relatives, also as a function: `.map(Result::unwrap)`.
fn unwraps(code: &str) -> usize {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let calls = code.match_indices("unwrap").filter(|(at, _)| {
        let name = code[*at..].split(|c| !is_word(c)).next();
        let before = &code[..*at];
        let is_method = before.ends_with('.') && code[*at..].contains('(');
        let is_path = before.ends_with("Result::") || before.ends_with("Option::");
        matches!(name, Some("unwrap" | "unwrap_err" | "unwrap_unchecked")) && (is_method || is_path)
    });
    calls.count()
}

fn fine_to_unwrap(lines: &[Line], i: usize) -> bool {
    let code = lines[i].code.trim();
    if code.contains("::unwrap") {
        return false;
    }
    code.match_indices(".unwrap").all(|(at, _)| {
        let owner = owner(lines, i, &code[..at]);
        code[at..].starts_with(".unwrap()")
            && (FINE_TO_UNWRAP.iter().any(|end| owner.ends_with(end))
                || is_fixed_or_poisoned(&owner)
                || is_constant(&owner)
                || has_fixed_length(&owner)
                || writes_to_a_string(lines, i, &owner))
            || code[at..].starts_with(".unwrap_or")
    })
}

/// What `.unwrap()` is called on, also when rustfmt has broken it over many lines.
fn owner(lines: &[Line], i: usize, before: &str) -> String {
    let mut text = before.trim().to_string();
    for line in lines[..i].iter().rev().take(80) {
        let open = text.matches(['(', '[', '{']).count();
        let closed = text.matches([')', ']', '}']).count();
        // The value may be the first thing in the brackets of a call, or behind a `=`.
        let is_whole = !text.is_empty() && !text.starts_with('.') && closed <= open;
        if is_whole && !line.code.trim_end().ends_with(['(', '=']) {
            break;
        }
        text.insert_str(0, line.code.trim());
    }
    text
}

/// `Regex::new("a+")`: Clippy itself reads a pattern that is written in the code.
/// `condvar.wait(guard)`: like a lock, it only passes on a panic that has happened.
fn is_fixed_or_poisoned(owner: &str) -> bool {
    let Some(rest) = owner.strip_suffix(')') else {
        return false;
    };
    // Walk back to the `(` of the last call.
    let mut depth = 0usize;
    let start = rest.char_indices().rev().find(|(_, c)| {
        match c {
            ')' => depth += 1,
            '(' if depth == 0 => return true,
            '(' => depth -= 1,
            _ => {}
        }
        false
    });
    let Some((start, _)) = start else {
        return false;
    };
    let (name, arguments) = (&rest[..start], &rest[start + 1..]);
    let is_text = arguments.contains('"') && arguments.chars().all(|c| "\"[]&, ".contains(c));
    let is_regex = ["Regex::new", "RegexSet::new"]
        .iter()
        .any(|new| name.ends_with(new));
    let waits = [
        ".wait",
        ".wait_while",
        ".wait_timeout",
        ".wait_timeout_while",
    ];
    is_regex && is_text || waits.iter().any(|w| name.ends_with(w)) && !arguments.is_empty()
}

/// `const A: usize = f().unwrap();` cannot panic at run time: the compiler works it out.
fn is_constant(owner: &str) -> bool {
    let code = match owner.split_once("const ") {
        Some((before, code)) if before.is_empty() || before.starts_with("pub") => code,
        _ => return false,
    };
    let is_item = code
        .split_once(':')
        .is_some_and(|(name, _)| !name.contains(' '));
    is_item && !code.contains('|')
}

/// `u32::from_le_bytes(data[at..at + 4].try_into().unwrap())` is how the standard library
/// shows it. With any other length than 4 it would always panic.
fn has_fixed_length(owner: &str) -> bool {
    const SIZES: &[(&str, usize)] = &[
        ("16", 2),
        ("32", 4),
        ("64", 8),
        ("128", 16),
        ("usize", 8),
        ("isize", 8),
    ];
    let text: String = owner.chars().filter(|c| !c.is_whitespace()).collect();
    let slice = text.strip_suffix(".try_into()");
    let slice = slice.and_then(|text| text.trim_end_matches(')').strip_suffix(']'));
    let Some((before, range)) = slice.and_then(|text| text.rsplit_once('[')) else {
        return false;
    };
    let Some((from, to)) = range.split_once("..") else {
        return false;
    };
    let number = |text: &str| text.replace('_', "").parse::<usize>().ok();
    let length = match (from, to.strip_prefix(from)) {
        ("", _) => number(to),
        (_, Some(more)) if more.starts_with('+') => number(&more[1..]),
        _ => number(from).and_then(|from| number(to)?.checked_sub(from)),
    };
    let Some(length) = length else { return false };
    let calls = ["::from_le_bytes(", "::from_be_bytes(", "::from_ne_bytes("];
    let kind = calls.iter().filter_map(|call| before.rfind(call)).max();
    match kind {
        Some(at) => SIZES
            .iter()
            .any(|(end, size)| before[..at].ends_with(end) && *size == length),
        None => before.contains(&format!(":[u8;{length}]=")),
    }
}

/// `write!(text, ...)` can only fail if `text` can, and a `String` cannot.
fn writes_to_a_string(lines: &[Line], i: usize, owner: &str) -> bool {
    let starts = ["write!(", "writeln!("];
    let Some(at) = starts
        .iter()
        .filter_map(|s| Some(owner.rfind(s)? + s.len()))
        .max()
    else {
        return false;
    };
    let name = owner[at..].trim_start_matches("&mut ");
    let name = name.split([',', ')']).next().unwrap_or("").trim();
    let is_name = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    let ways = [
        format!("let mut {name} = String::"),
        format!("let mut {name}: String"),
        format!("let mut {name} = format!("),
        format!("{name}: &mut String"),
        format!("mut {name}: String"),
    ];
    // The nearest line that gives it a type decides.
    let declares = |line: &&Line| {
        let code = line.code.as_str();
        [
            format!("let {name}"),
            format!("let mut {name}"),
            format!("{name}: "),
        ]
        .iter()
        .any(|start| contains_word(code, start))
    };
    let declared = lines[..i].iter().rev().take(300).find(declares);
    is_name && declared.is_some_and(|line| ways.iter().any(|way| contains_word(&line.code, way)))
}

/// Is this in the code, and not only the end or the start of a longer name?
fn contains_word(code: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(word).any(|(at, _)| {
        let ends = word.ends_with(is_word);
        !(word.starts_with(is_word) && code[..at].ends_with(is_word))
            && !(ends && code[at + word.len()..].starts_with(is_word))
    })
}

/// `mem::forget(x)` is right when dropping `x` would be wrong, and the comment says so.
fn explains_forget(lines: &[Line], i: usize) -> bool {
    comment_near(lines, i, |comment| {
        let comment = comment.to_ascii_lowercase();
        let words = ["drop", "forget", "destructor", "leak"];
        is_sentence(&comment) && words.iter().any(|word| comment.contains(word))
    })
}

/// The code that `bindgen` or `prost` wrote has names like those in C. Their own guides
/// tell people to allow that next to the `include!`.
fn for_bindings(lines: &[Line], i: usize) -> bool {
    const LINTS: &[&str] = &[
        "non_",
        "improper_",
        "dead_code",
        "unused",
        "missing_",
        "unsafe_op_in",
        "unnecessary_",
        "rustdoc",
        "clippy",
    ];
    let includes = |line: &Line| {
        let macros = ["include!(", "include_proto!(", "include_modules!("];
        macros.iter().any(|name| line.code.contains(name))
    };
    let is_whole_file = lines[i].code.contains("#![");
    let span = if is_whole_file { lines.len() } else { 15 };
    let below = lines[i..].iter().take(60).map(|l| l.code.trim());
    let text = below.collect::<Vec<_>>().join(" ");
    let names = text
        .split_once("allow(")
        .map_or("", |(_, names)| lex::inside(names));
    let mut names = lex::arguments(names).into_iter();
    names.all(|name| LINTS.iter().any(|start| name.starts_with(start)))
        && lines[i..].iter().take(span).any(includes)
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
            "dead_code" => "unused",
            _ => name,
        })
        .chain(["allow", "lint", "clippy", "warning"]);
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

/// Has this line a safety comment, or the `unsafe` block around it?
fn is_safe_inside(lines: &[Line], i: usize) -> bool {
    let mut closed = 0;
    let mut around = (0..i).rev().take(60).filter(|at| {
        let code = lines[*at].code.as_str();
        let (opens, closes) = (code.matches('{').count(), code.matches('}').count());
        closed += closes;
        let is_around = opens > closed;
        closed = closed.saturating_sub(opens);
        is_around
    });
    let block = around.find(|at| !lines[*at].code.trim_end().ends_with("=> {"));
    has_safety_comment(lines, i)
        || block.is_some_and(|at| opens_unsafe(&lines[at].code) && has_safety_comment(lines, at))
}

fn has_safety_comment(lines: &[Line], i: usize) -> bool {
    comment_near(lines, i, |comment| {
        comment.to_ascii_uppercase().contains("SAFETY")
    })
}

/// Looks on the line itself, then up through the comment block, over attributes and the
/// start of a statement that rustfmt broke across lines.
fn comment_near(lines: &[Line], i: usize, says: impl Fn(&str) -> bool) -> bool {
    if says(&lines[i].comment) {
        return true;
    }
    let mut code_lines = 0;
    for line in lines[..i].iter().rev().take(20) {
        if says(&line.comment) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Hunk;

    pub type Files<'a> = &'a [(&'a str, &'a str)];

    /// The change that git would report, if all edits are in one place.
    pub fn edit(path: &str, old: &str, new: &str) -> Change {
        let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
        let pairs = a.iter().zip(&b);
        let head = pairs.take_while(|(a, b)| a == b).count();
        let pairs = a[head..].iter().rev().zip(b[head..].iter().rev());
        let tail = pairs.take_while(|(a, b)| a == b).count();
        let gone = &a[head..a.len() - tail];
        let lines = head + 1..b.len() - tail + 1;
        let new = if lines.is_empty() {
            head..head
        } else {
            lines.clone()
        };
        Change {
            path: path.into(),
            added: lines.collect(),
            removed: gone.iter().map(|line| line.to_string()).collect(),
            hunks: vec![Hunk {
                new,
                old: 0..gone.len(),
            }],
            is_new: false,
        }
    }

    pub fn whole(path: &str) -> Change {
        Change {
            path: path.into(),
            is_new: true,
            ..Change::default()
        }
    }

    /// Audits these changes in a project with these files.
    pub fn judge(changes: Vec<Change>, files: Files) -> Vec<Finding> {
        let read = |path: &Path| {
            let file = files.iter().find(|(name, _)| Path::new(name) == path);
            file.map_or(String::new(), |(_, text)| text.to_string())
        };
        let below = |folder: &Path| {
            let all = files.iter().map(|(name, _)| PathBuf::from(name));
            all.filter(|path| {
                path.starts_with(folder) && path.extension().is_some_and(|e| e == "rs")
            })
            .collect()
        };
        let diff = Diff {
            base: "HEAD".into(),
            changes,
        };
        run_on(&diff, &read, &below)
    }

    pub fn short(found: &[Finding]) -> Vec<(&'static str, usize, Level)> {
        found.iter().map(|f| (f.rule, f.line, f.level)).collect()
    }

    /// A new file.
    fn audit(path: &str, source: &str) -> Vec<(&'static str, usize, Level)> {
        short(&judge(vec![whole(path)], &[(path, source)]))
    }

    /// One file, before and after. Only what stops it.
    fn stops(path: &str, old: &str, new: &str) -> Vec<(&'static str, usize)> {
        let found = judge(vec![edit(path, old, new)], &[(path, new)]);
        let stops = found.iter().filter(|f| f.level == Level::Block);
        stops.map(|f| (f.rule, f.line)).collect()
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
    fn asking_about_stdin_is_not_reading_from_it() {
        let asks = "pub async fn a() -> bool {\n    std::io::stdin().is_terminal()\n}\n";
        assert_eq!(audit("src/lib.rs", asks), []);
        let blocked =
            |src: &str| -> Vec<usize> { audit("src/lib.rs", src).iter().map(|f| f.1).collect() };
        let reads = "    std::io::stdin().read_line(&mut b);\n}\n";
        assert_eq!(blocked(&asks.replace("}\n", reads)), [3]);
        let one_line = asks.replace(
            "is_terminal()",
            "is_terminal() && io::stdin().lines().any(c)",
        );
        assert_eq!(blocked(&one_line), [2]);
    }

    #[test]
    fn some_unwraps_only_pass_a_panic_on() {
        let fine = "fn a() {\n    m.lock().unwrap().push(1);\n    let g = self\n        .map\n        .read()\n        .unwrap();\n    t.join().unwrap();\n    Regex::new(r\"^a+$\").unwrap();\n}\n";
        assert_eq!(audit("src/lib.rs", fine), []);
        for fine in [
            "Regex::new(\n        r\"^a+$\",\n    )\n    .unwrap()",
            "Regex::new(\n        r\"(?x)\n        ^a+$ # it's (all\n        \",\n    )\n    .unwrap()",
            "regex::RegexSet::new([\"a\", \"b\"]).unwrap()",
            "u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap())",
            "u32::from_be_bytes(head[4..8].try_into().unwrap())",
            "f64::from_ne_bytes(\n        head[..8]\n            .try_into()\n            .unwrap(),\n    )",
            "let b: [u8; 8] = (&data[at..at + 8]).try_into().unwrap()",
            "const A: usize = encoded(7, false).unwrap()",
            "pub(crate) const A: NonZeroU32 =\n        NonZeroU32::new(7).unwrap()",
            "let mut s = String::new();\n    for a in b {\n        write!(s, \"{a:02x}\").unwrap();\n    }\n    writeln!(&mut s).unwrap()",
            "ready\n        // a poisoned lock\n        .wait_while(guard, |a| !*a)\n        .unwrap()",
        ] {
            let source = format!("fn a() -> A {{\n    {fine}\n}}\n");
            assert_eq!(audit("src/lib.rs", &source), [], "{fine}");
        }
        for not in [
            "Regex::new(\n        &input,\n    )\n    .unwrap()",
            "Regex::new(&format!(\"{a}+\")).unwrap()",
            "child.wait().unwrap()",
            "u32::from_le_bytes(data[pos..pos + 8].try_into().unwrap())",
            "u32::from_le_bytes(data[pos..end].try_into().unwrap())",
            "u32::from_le_bytes(data[4..].try_into().unwrap())",
            "u32::from_le_bytes(data.try_into().unwrap())",
            "let b: [u8; 4] = data[..8].try_into().unwrap()",
            "const F: fn() -> A = || a.unwrap()",
            "let p = q as *const A; p.as_ref().unwrap()",
            "let mut s = File::create(p)?;\n    write!(s, \"a\").unwrap()",
            "let mut s = String::new();\n    let mut s = s.file();\n    write!(s, \"a\").unwrap()",
            "write!(s, \"a\").unwrap()",
            "write!(s.file, \"a\").unwrap()",
            "a.map(Result::unwrap)",
            "Option::unwrap(a)",
            "a.unwrap_err()",
        ] {
            let source = format!("fn a() -> A {{\n    {not}\n}}\n");
            assert_eq!(audit("src/lib.rs", &source).len(), 1, "{not}");
        }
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
    fn a_condition_that_is_always_true_hides_nothing() {
        let src = "#[test]\n#[cfg_attr(all(), ignore)]\nfn a() {}\n#[cfg_attr(not(any()), allow(warnings))]\nfn b() {}\n#[cfg_attr(windows, allow(unused))]\n#[cfg_attr(test, allow(dead_code))]\n#[cfg_attr(not(test), allow(dead_code))]\nfn c() {}\n#[test]\n#[cfg_attr(miri, ignore)]\nfn d() {}\n#[test]\n#[cfg_attr(test, ignore)]\nfn e() {}\n";
        let block = Level::Block;
        let want = [
            ("ignored-test", 2, block),
            ("silenced-lint", 4, block),
            ("ignored-test", 14, block),
        ];
        assert_eq!(audit("src/a.rs", src), want);
    }

    #[test]
    fn a_new_test_may_be_skipped_like_all_others() {
        let test =
            |name: &str| format!("#[test]\n#[ignore]\nfn {name}() {{\n    assert!(a);\n}}\n");
        let levels = |old: &str, new: &str| {
            let new = format!("{old}{new}");
            let found = judge(vec![edit("tests/a.rs", old, &new)], &[("tests/a.rs", &new)]);
            found.iter().map(|f| f.level).collect::<Vec<_>>()
        };
        assert_eq!(levels(&test("a"), &test("b")), [Level::Note]);
        let runs = test("a").replace("#[ignore]\n", "");
        assert_eq!(levels(&runs, &test("b")), [Level::Block]);
        // It ran before, so the custom does not matter.
        let old = format!("{}{runs}", test("b"));
        let new = old.replace(&runs, &test("a"));
        let found = judge(
            vec![edit("tests/a.rs", &old, &new)],
            &[("tests/a.rs", &new)],
        );
        assert!(
            found.iter().any(|f| f.level == Level::Block),
            "{:?}",
            short(&found)
        );
    }

    #[test]
    fn a_reason_does_not_switch_off_an_old_test() {
        let source = "#[test]\n#[ignore = \"flaky\"]\nfn old() {}\n#[test]\n#[ignore = \"needs a printer\"]\nfn new() {}\n";
        let old = "#[test]\nfn old() {}\n";
        let found = judge(
            vec![edit("tests/a.rs", old, source)],
            &[("tests/a.rs", source)],
        );
        let found: Vec<_> = found.iter().map(|f| (f.line, f.level)).collect();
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
    fn a_case_that_runs_on_one_system_is_still_a_case() {
        let removed = |old: &str, new: &str| {
            let around = |cases: &str| {
                format!("#[cfg(test)]\nmod t {{\n    #[rstest]\n{cases}\n    fn a() {{ assert!(b()); }}\n}}\n")
            };
            let (old, new) = (around(old), around(new));
            let change = edit("src/a.rs", &old, &new);
            judge(vec![change], &[("src/a.rs", &new)]).len()
        };
        let long = "    #[cfg_attr(\n        windows,\n        case::one(\"a\", 1)\n    )]";
        assert_eq!(removed("    #[case::one(\"a\", 1)]", long), 0);
        let short = "    #[cfg_attr(windows, case(\"a\", 1))]";
        assert_eq!(removed("    #[case(\"a\", 1)]", short), 0);
        assert_eq!(removed("    #[case(\"a\", 1)]", ""), 1);
        assert_eq!(removed("    #[case(\"a\", 1)]", "    // case(\"a\", 1)"), 1);
    }

    #[test]
    fn moved_code_is_not_new() {
        let new = "pub fn a() {\n    x.unwrap();\n    x.unwrap();\n    unsafe { f() }\n}\n";
        let blamed = |old: &str| {
            let changes = vec![edit("src/old.rs", old, ""), whole("src/new.rs")];
            let found = judge(changes, &[("src/new.rs", new)]);
            found.iter().map(|f| f.line).collect::<Vec<_>>()
        };
        // One of the two was there before, the other one is new.
        assert_eq!(blamed("  x.unwrap();\n  unsafe { f() }"), [3]);
        // The block lost its explanation on the way.
        assert_eq!(blamed("// SAFETY: checked\nunsafe { f() }"), [2, 3, 4]);
        // The explanation of another block says nothing about this one.
        let other = "unsafe { f() }\n\n// SAFETY: checked\nunsafe { g() }";
        assert_eq!(blamed(other), [2, 3]);
        // `unsafe {` alone says nothing about what is in it.
        let long = "unsafe {\n  g()\n}\n  x.unwrap();\n  x.unwrap();";
        let new = new.replace("unsafe { f() }", "unsafe {\n  f()\n}");
        let changes = vec![edit("src/old.rs", long, ""), whole("src/new.rs")];
        assert_eq!(judge(changes, &[("src/new.rs", &new)]).len(), 1);
        // In a test it was fine. In the product it is new.
        let in_test = "#[cfg(test)]\nmod t {\n  fn b() {\n    x.unwrap();\n    x.unwrap();\n  }\n}";
        assert_eq!(blamed(in_test), [2, 3, 4]);
    }

    #[test]
    fn an_edited_line_is_not_new() {
        let blamed = |old: &str, new: &str| {
            let found = stops("src/a.rs", old, new);
            found.into_iter().map(|(rule, _)| rule).collect::<Vec<_>>()
        };
        for (old, new) in [
            (
                "a.lock().unwrap().pop().unwrap();",
                "a.lock().pop().unwrap();",
            ),
            ("unsafe { f(a) }", "unsafe { f(b) }"),
            ("transmute::<_, B>(a)", "transmute::<A, B>(a)"),
            (
                "async fn a() {\n  let b = std::fs::read(c)?;\n}",
                "async fn a() {\n  let b = std::fs::read(d)?;\n}",
            ),
            ("// None: a.unwrap()\na.unwrap();", "b.unwrap();"),
            // A comment behind the call is no part of it, before or after.
            ("a.unwrap(); // why not", "b.unwrap();"),
            ("a.unwrap();", "b.unwrap(); // was a"),
            (
                "// SAFETY: checked\nunsafe { f() }\na.unwrap()",
                "// SAFETY: checked\nunsafe { g() }\nb.unwrap()",
            ),
        ] {
            assert!(blamed(old, new).is_empty(), "{old} -> {new}");
        }
        // It must not hide what got worse.
        assert_eq!(blamed("a?;", "a.unwrap();"), ["unwrap"]);
        assert_eq!(blamed("a.unwrap_or(1);", "a.unwrap();"), ["unwrap"]);
        assert_eq!(blamed("// a.unwrap()\na?;", "a.unwrap();"), ["unwrap"]);
        assert_eq!(blamed("a?; // never .unwrap()", "a.unwrap();"), ["unwrap"]);
        assert_eq!(blamed("a?;", "a.expect(\"\");"), ["empty-reason"]);
        assert_eq!(
            blamed("a.unwrap();", "b.unwrap();\nc.unwrap();"),
            ["unwrap"; 2]
        );
        assert_eq!(
            blamed("// SAFETY: checked\nunsafe { f() }", "unsafe { g() }"),
            ["unsafe"]
        );
        let lints = ["#[allow(dead_code)]", "#[allow(clippy::all)]"];
        assert_eq!(blamed(lints[0], lints[1]), ["silenced-lint"]);
        assert_eq!(blamed("todo!()", "todo!(\"later\")"), ["unfinished"]);
        assert_eq!(
            blamed("Box::new(a)", "Box::leak(Box::new(a))"),
            ["escape-hatch"]
        );
        assert_eq!(
            blamed(
                "async fn a() {\n  tokio::fs::read(d).await?;\n}",
                "async fn a() {\n  std::fs::read(d)?;\n}"
            ),
            [BLOCKING]
        );
    }

    #[test]
    fn a_transmute_needs_a_safety_comment() {
        let src = "fn a() {\n    // SAFETY: same layout\n    unsafe { transmute(b) }\n}\n";
        assert!(audit("src/a.rs", src).is_empty());
        assert_eq!(audit("src/a.rs", &src.replace("SAFETY", "note")).len(), 2);
        let src = "fn a() {\n    // SAFETY: same layout\n    unsafe {\n        if c {\n            d();\n        }\n        f(\n            transmute(b),\n        )\n    }\n}\n";
        assert!(audit("src/a.rs", src).is_empty());
        assert_eq!(audit("src/a.rs", &src.replace("SAFETY", "note")).len(), 2);
        let after = "// SAFETY: same layout\nunsafe {\n    d()\n}\nf(\n    transmute(b),\n)\n";
        assert_eq!(audit("src/a.rs", after).len(), 1);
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
            let out = judge(vec![change], &[("src/a.rs", &new)]);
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
        let gone = edit("tests/gone.rs", "#[test]\n    assert_eq!(a, b);", "");
        let found = judge(vec![gone], &[]);
        assert_eq!(found.len(), 2);
        assert!(found
            .iter()
            .all(|f| f.rule == "weaker-tests" && f.path == "tests/gone.rs"));
    }

    const TESTS: &str = "fn a() {\n    assert!(b > 0);\n}\n#[cfg(test)]\nmod t {\n    #[test]\n    fn c() {\n        assert_eq!(a(), 1);\n        assert!(d());\n    }\n}\n";

    #[test]
    fn only_assertions_of_tests_count() {
        let stops = |from: &str, to: &str| stops("src/a.rs", TESTS, &TESTS.replace(from, to));
        // In the product an error is better than a panic.
        assert_eq!(stops("assert!(b > 0);", "if b == 0 { return e; }"), []);
        assert_eq!(stops("        assert!(d());\n", ""), [("weaker-tests", 0)]);
        // These always pass, so they check nothing.
        for empty in [
            "assert!(true);",
            "assert_eq!(1, 1);",
            "assert!(d() || true);",
            "debug_assert!(d());",
        ] {
            assert_eq!(
                stops("assert!(d());", empty),
                [("weaker-tests", 0)],
                "{empty}"
            );
        }
        assert_eq!(stops("assert!(d());", "assert_ok(d());"), []);
        assert_eq!(stops("assert!(d());", "command().assert().success();"), []);
    }

    #[test]
    fn a_test_in_a_comment_is_gone() {
        let old = "#[test]\nfn a() {\n    assert!(b);\n}\n";
        let new = format!("/*\n{old}*/\n");
        // The lines of the test are the same as before, so they are in no hunk.
        let change = Change {
            added: vec![1, 6],
            hunks: vec![
                Hunk {
                    new: 1..2,
                    old: 0..0,
                },
                Hunk {
                    new: 6..7,
                    old: 0..0,
                },
            ],
            path: "tests/a.rs".into(),
            ..Change::default()
        };
        let found = judge(vec![change], &[("tests/a.rs", &new)]);
        assert_eq!(short(&found), [("weaker-tests", 0, Level::Block); 2]);
    }

    #[test]
    fn a_module_that_only_tests_have_is_test_code() {
        let root = "#[cfg(test)]\nmod checks;\nmod plain;\n";
        let code = "pub fn a() {\n    b.unwrap();\n}\n";
        let files = [
            ("src/lib.rs", root),
            ("src/checks.rs", code),
            ("src/plain.rs", code),
        ];
        assert_eq!(judge(vec![whole("src/checks.rs")], &files).len(), 0);
        assert_eq!(judge(vec![whole("src/plain.rs")], &files).len(), 1);
    }

    #[test]
    fn a_module_that_nobody_names_takes_its_tests_along() {
        let test = "#[test]\nfn a() { assert!(b); }\n";
        let old = "mod a;\n#[cfg(test)]\nmod checks;\n";
        let judged = |new: &str, more: Files| {
            let files = [&[("src/lib.rs", new), ("src/checks.rs", test)], more].concat();
            let mut changes = vec![edit("src/lib.rs", old, new)];
            changes.extend(more.iter().map(|(path, _)| whole(path)));
            short(&judge(changes, &files))
        };
        let gone = [("weaker-tests", 0, Level::Block)];
        assert_eq!(judged("mod a;\n", &[]), gone);
        assert_eq!(judged("mod a;\n#[cfg(any())]\nmod checks;\n", &[]), gone);
        // Another file has it now.
        assert_eq!(judged("mod a;\n", &[("src/main.rs", "mod checks;")]), []);
    }

    #[test]
    fn a_feature_that_does_not_exist_switches_a_test_off() {
        let toml = "[package]\nname = \"a\"\n[features]\nfast = []\n";
        let judged = |new: &str| {
            let files = [("a/Cargo.toml", toml), ("a/tests/b.rs", new)];
            let old = "#[test]\nfn c() { assert!(d); }\n";
            let found = judge(vec![edit("a/tests/b.rs", old, new)], &files);
            short(&found)
        };
        let test = "#[test]\nfn c() { assert!(d); }\n";
        let never = "#[cfg(feature = \"never\")]\n";
        assert!(judged(&format!("{never}{test}")).contains(&("ignored-test", 1, Level::Block)));
        let whole_file = format!("#![cfg(feature = \"never\")]\n{test}");
        assert_eq!(judged(&whole_file), [("ignored-test", 1, Level::Block)]);
        let fast = judged(&format!("#[cfg(feature = \"fast\")]\n{test}"));
        assert_eq!(fast, [("weaker-tests", 1, Level::Note)]);
    }

    #[test]
    fn code_that_a_program_wrote_is_not_judged() {
        let code = "#![allow(non_snake_case)]\nfn a() {\n    b.unwrap();\n}\n";
        for head in [
            "/* automatically generated by rust-bindgen 0.72.1 */\n\n",
            "// This file is @generated by prost-build.\n",
            "// Code generated by a tool. DO NOT EDIT.\n",
            "windows_link::link!(\"kernel32.dll\" \"system\" fn Beep(a : u32) -> i32);\n",
        ] {
            let found = audit("src/bindings.rs", &format!("{head}{code}"));
            assert_eq!(found, [("generated-code", 1, Level::Note)], "{head}");
        }
        for head in [
            "//! Works with code generated by the macro, automatically generated by us.\n",
            "// Helpers for the generated code.\n",
            "use a;\n// @generated\n",
            "windows_link::link!(\"kernel32.dll\" \"system\" fn Beep(a: u32) -> i32);\n",
        ] {
            let found = audit("src/a.rs", &format!("{head}{code}"));
            assert_eq!(found.len(), 2, "{head}");
        }
    }

    #[test]
    fn bindings_may_have_names_like_in_c() {
        let include = "include!(concat!(env!(\"OUT_DIR\"), \"/bindings.rs\"));\n";
        let whole_file =
            "#![allow(non_upper_case_globals)]\n#![allow(non_camel_case_types, non_snake_case)]\n";
        assert_eq!(audit("src/lib.rs", &format!("{whole_file}\n{include}")), []);
        assert_eq!(audit("src/lib.rs", whole_file).len(), 2);
        let module = "#[allow(clippy::all)]\npub mod pb {\n    tonic::include_proto!(\"a\");\n}\n";
        assert_eq!(audit("src/lib.rs", module), []);
        let too_much = format!("#![allow(warnings)]\n{include}");
        assert_eq!(audit("src/lib.rs", &too_much).len(), 1);
    }

    #[test]
    fn a_mutable_reference_is_no_static_mut() {
        assert_eq!(audit("src/a.rs", "fn a() -> &'static mut T { b }\n"), []);
        assert_eq!(audit("src/a.rs", "static mut A: T = b;\n").len(), 1);
    }

    #[test]
    fn forget_needs_a_word_about_the_drop() {
        let src =
            "fn a() {\n    // Dropping the payload can panic again.\n    mem::forget(b);\n}\n";
        assert_eq!(audit("src/a.rs", src), []);
        let not = src.replace("Dropping the payload can panic again", "Keep it");
        assert_eq!(audit("src/a.rs", &not).len(), 1);
    }

    #[test]
    fn a_lint_that_was_an_error_does_not_vanish() {
        let old = "#![deny(unsafe_code)]\n#![forbid(\n    clippy::unwrap_used,\n)]\nfn a() {}\n";
        assert_eq!(
            stops("src/lib.rs", old, "fn a() {}\n"),
            [("silenced-lint", 0); 2]
        );
        assert_eq!(stops("src/lib.rs", old, &old.replace("deny", "forbid")), []);
        // The manifest has them now.
        let toml = "[package]\n[lints]\nworkspace = true\n";
        let changes = vec![
            edit("src/lib.rs", old, "fn a() {}\n"),
            edit("Cargo.toml", "[package]\n", toml),
        ];
        let files = [("src/lib.rs", "fn a() {}\n"), ("Cargo.toml", toml)];
        assert_eq!(judge(changes, &files).len(), 0);
    }

    #[test]
    fn many_equal_notes_become_two() {
        let src = "#[test]\nfn a() {\n    unsafe { b() }\n    unsafe { b() }\n    unsafe { b() }\n    unsafe { b() }\n}\n";
        let found = judge(vec![whole("tests/a.rs")], &[("tests/a.rs", src)]);
        assert_eq!(
            short(&found),
            [("unsafe", 3, Level::Note), ("unsafe", 4, Level::Note)]
        );
        assert_eq!(found[1].why, "3 more like this in the file");
    }

    #[test]
    fn a_changed_answer_is_worth_a_look() {
        let edits = vec![
            edit("tests/a.snap", "1", "2"),
            edit("tests/b.snap", "1", "2"),
        ];
        let found = judge(edits, &[]);
        assert_eq!(short(&found), [("changed-answers", 0, Level::Note)]);
        assert!(found[0].why.contains("and 1 more"), "{}", found[0].why);
        assert_eq!(judge(vec![whole("tests/a.snap")], &[]).len(), 0);
        assert_eq!(
            judge(vec![edit("tests/golden/a.txt", "1", "2")], &[]).len(),
            1
        );
        assert_eq!(judge(vec![edit("docs/a.txt", "1", "2")], &[]).len(), 0);
    }

    #[test]
    fn a_large_new_file_is_quick() {
        // 50,000 lines and 10,000 findings in one hunk. It took 12 s when every finding
        // read the hunk again.
        let new = "fn a() {\n    b.unwrap();\n    c.unwrap();\n    d;\n}\n".repeat(10_000);
        let start = std::time::Instant::now();
        assert_eq!(stops("src/a.rs", "", &new).len(), 20_000);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
}
