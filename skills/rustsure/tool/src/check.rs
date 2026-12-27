//! Runs the gate: format, lints, shortcut audit, tests. Prints a digest short
//! enough for an agent to read in full.

use crate::audit::{self, counted, Level};
use crate::format::{self, Found};
use crate::git::{self, Change, Diff};
use crate::github::{self, Mark};
use crate::json::Json;
use crate::lex;
pub use crate::runner::kill_tree;
use crate::runner::{self, End, Log};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

pub struct Options {
    pub base: Option<String>,
    pub fast: bool,
    /// Apply the corrections that Clippy is sure of.
    pub fix: bool,
    pub allow_no_tests: bool,
    pub allow_fewer_tests: bool,
    /// Also say it in the way that GitHub Actions shows on the changed lines.
    pub github: bool,
    pub timeout: Duration,
    /// Passed to cargo as they are, for example `--all-features`.
    pub cargo_args: Vec<String>,
}

const MAX_GROUPS: usize = 6;
const MAX_RENDERED_LINES: usize = 24;
const MAX_FAILED_TESTS: usize = 5;
const MAX_WARNINGS: usize = 15;
const MAX_FILES: usize = 8;

/// Lints that catch what agents get wrong and default clippy lets through. They
/// are reported on changed lines only, so old code stays quiet.
const EXTRA_LINTS: &[&str] = &[
    "clippy::await_holding_lock",
    "clippy::await_holding_refcell_ref",
    "clippy::cast_possible_truncation",
    "clippy::cast_possible_wrap",
    "clippy::cast_sign_loss",
    // Errors by default. As warnings they do not stop the build and the tests.
    "clippy::correctness",
    "clippy::dbg_macro",
    "clippy::let_underscore_future",
    "clippy::rc_mutex",
];

/// What to think about first, by compiler error code.
const HINTS: &[(&[&str], &str)] = &[
    (&["E0382", "E0505", "E0507"], "Two places want to own one value. Decide which one keeps it; the other borrows. Clone only if both truly need their own copy."),
    (&["E0499", "E0502", "E0506"], "Two borrows overlap. End the first one earlier (copy out the small value you need), or split the struct so each borrow takes its own field."),
    (&["E0515", "E0597", "E0716"], "A reference outlives its owner. Return the owned value, or let the caller own the data. A lifetime annotation cannot make data live longer."),
    (&["E0106", "E0621", "E0623", "E0700"], "If a struct needs a lifetime only to hold a string or a list, let it own the data (String, Vec)."),
    (&["E0373"], "The closure or task may outlive this function. Use `move`, and clone an Arc before it for shared data."),
    (&["E0277"], "A trait bound is missing. If it says `cannot be sent between threads`, find the Rc, RefCell or lock guard that is alive across an `.await` and end it before the await."),
    (&["E0432", "E0433", "E0425", "E0599", "E0061", "E0407", "E0560"], "Do not guess the name. Run `rustsure api <crate> <name>` to see what this version has. For a missing method, also check that its trait is imported and that the cargo feature is on."),
    (&["E0308"], "Read `expected` and `found`. Fix the side that is wrong; do not add `as`, `.into()` or `.clone()` until it compiles."),
    (&["E0038"], "The trait cannot be used as `dyn`. Use a generic parameter, or an enum if the set of types is closed."),
];

#[derive(Debug)]
struct Diagnostic {
    is_error: bool,
    code: String,
    message: String,
    file: String,
    line: usize,
    end: usize,
    /// Other lines that this is about: the `.await` under a lock.
    also: Vec<usize>,
    /// The first line, as it stands in the file.
    source: String,
    /// The Cargo.toml of its package.
    manifest: String,
    /// The benchmark that this is about, if it is about one.
    bench: Option<String>,
    rendered: String,
    help: Option<String>,
    edits: Vec<Edit>,
}

pub fn run(root: &Path, options: &Options) -> Result<ExitCode, String> {
    if options.fix {
        fix(root, options)?;
    }
    let mut marks = Vec::new();
    let code = verdict(stages(root, options, &mut marks)?);
    if options.github {
        github::print(root, &marks);
    }
    Ok(code)
}

fn stages(root: &Path, options: &Options, marks: &mut Vec<Mark>) -> Result<Verdict, String> {
    let diff = git::diff(root, options.base.as_deref())?;
    println!(
        "rustsure {} | {} | {} compared with {}",
        env!("CARGO_PKG_VERSION"),
        rustc_version(root),
        counted(diff.changes.len(), "changed file"),
        diff.base
    );
    if diff.changes.is_empty() {
        println!("note: nothing changed. To judge committed work, pass --base <branch>.");
    }
    note_outside(root, options);

    let mut failed = false;
    if !options.fast {
        failed |= !format_stage(root, options, &diff)?;
    }
    let compiles = match lint_stage(root, options, &diff, marks)? {
        Lint::Clean => true,
        Lint::Warnings => {
            failed = true;
            true
        }
        Lint::Broken => {
            failed = true;
            false
        }
    };
    failed |= !audit_stage(root, options, &diff, marks);

    if !compiles {
        println!("  skip  test    it does not compile yet");
        return Ok(Verdict::Fail);
    }
    if options.fast {
        println!("  skip  test    --fast");
        return Ok(if failed {
            Verdict::Fail
        } else {
            Verdict::Incomplete
        });
    }
    let tests = test_stage(root, options, &diff, marks)?;
    Ok(match tests {
        _ if failed => Verdict::Fail,
        Tests::Failed => Verdict::Fail,
        Tests::NoneRan if !options.allow_no_tests => Verdict::Unproven,
        _ => Verdict::Pass,
    })
}

/// A change next to the project is not judged. Nobody should have to guess that.
fn note_outside(root: &Path, options: &Options) {
    let files = git::outside(root, options.base.as_deref());
    if let Some(first) = files.first() {
        let count = counted(files.len(), "changed Rust file");
        println!("note: {count} outside of this project not judged, for example {first}. Run it there too (--dir).");
    }
}

enum Verdict {
    Pass,
    Fail,
    Unproven,
    Incomplete,
}

fn verdict(v: Verdict) -> ExitCode {
    let (text, code) = match v {
        Verdict::Pass => ("PASS", 0),
        Verdict::Fail => ("FAIL", 1),
        Verdict::Unproven => (
            "UNPROVEN  it compiles, but no test ran. Write a test for the behaviour you were asked for (--allow-no-tests accepts this).",
            2,
        ),
        Verdict::Incomplete => ("INCOMPLETE  nothing wrong so far; run without --fast before you say it is done", 0),
    };
    println!("verdict: {text}");
    ExitCode::from(code)
}

fn rustc_version(root: &Path) -> String {
    Command::new("rustc")
        .arg("--version")
        .current_dir(root)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "rustc not found".into())
}

fn format_stage(root: &Path, options: &Options, diff: &Diff) -> Result<bool, String> {
    let ignored = |old: usize| match old {
        0 => String::new(),
        _ => format!(
            " ({} not formatted before, ignored)",
            counted(old, "old file")
        ),
    };
    match format::look(root, options.base.as_deref(), diff)? {
        Found::Fine(old) => println!("  ok    fmt{}", ignored(old)),
        Found::Unknown(why) => println!("  skip  fmt     {why}"),
        Found::Badly { old: 0, .. } => {
            println!("  FAIL  fmt     run `cargo fmt --all`");
            return Ok(false);
        }
        Found::Badly {
            files,
            old,
            edition,
        } => {
            // Formatting everything would bury the change under old code.
            let more = files.len().saturating_sub(MAX_FILES);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            let shown: Vec<&str> = files.iter().take(MAX_FILES).map(String::as_str).collect();
            println!("  FAIL  fmt     {}{more}{}", shown.join(", "), ignored(old));
            println!("        `rustfmt --edition {edition} <file>` formats a file and the modules that it declares. `cargo fmt --all` would also change the old ones.");
            return Ok(false);
        }
    }
    Ok(true)
}

enum Lint {
    Clean,
    Warnings,
    Broken,
}

struct Linted {
    has_clippy: bool,
    found: Vec<Diagnostic>,
    /// It compiles.
    ok: bool,
    /// Benchmarks that only a nightly compiler takes.
    left_out: usize,
    /// What cargo said, and the errors that have no place in the code.
    said: String,
}

/// Runs Clippy, or the compiler if there is no Clippy.
fn lint(root: &Path, options: &Options, diff: &Diff) -> Result<Linted, String> {
    let has_clippy = Command::new("cargo")
        .args(["clippy", "--version"])
        .current_dir(root)
        .output()
        .is_ok_and(|o| o.status.success());
    let mut args = cargo_args(&options.cargo_args, false);
    let run = |args: &[String], more: &[&str]| {
        let mut command = Command::new("cargo");
        command
            .arg(if has_clippy { "clippy" } else { "check" })
            .args(args)
            .arg("--message-format=json")
            .args(more)
            .current_dir(root);
        if has_clippy {
            command.arg("--");
            for lint in EXTRA_LINTS {
                command.args(["-W", lint]);
            }
            // Where warnings are errors, an old one would stop the build, and then
            // nothing behind it is checked.
            command.args(["--cap-lints", "warn"]);
        }
        command
            .output()
            .map_err(|e| format!("could not run cargo: {e}"))
    };
    let mut out = run(&args, &[])?;
    let mut found = diagnostics(&String::from_utf8_lossy(&out.stdout));

    // A small chip has no way to run tests, so only the code itself can be checked.
    if found.iter().any(|d| is_without_tests(&d.rendered)) {
        args.retain(|arg| arg != "--all-targets");
        out = run(&args, &[])?;
        found = diagnostics(&String::from_utf8_lossy(&out.stdout));
    }

    // `cargo test` does not build the benchmarks, so one that needs a nightly compiler
    // is normal in a project that is fine. Cargo stops at it, so ask for the rest.
    let nightly = |d: &Diagnostic| d.code == "E0554" && !is_new(diff, d);
    let benches = found.iter().filter(|d| nightly(d));
    if benches.filter(|d| d.bench.is_some()).count() > 0 {
        let rest = run(&args, &["--keep-going"])?;
        if !rest.stdout.is_empty() {
            out = rest;
            found = diagnostics(&String::from_utf8_lossy(&out.stdout));
        }
    }
    let benches = found.iter().filter(|d| nightly(d));
    let left_out: BTreeSet<String> = benches.filter_map(|d| d.bench.clone()).collect();
    found.retain(|d| !d.bench.as_ref().is_some_and(|b| left_out.contains(b)));

    let stdout = String::from_utf8_lossy(&out.stdout);
    let without_place = without_place(&stdout);
    let explained = !left_out.is_empty() || found.iter().any(|d| d.is_error && d.is_lint());
    Ok(Linted {
        has_clippy,
        ok: !found.iter().any(|d| d.is_error && !d.is_lint())
            && (out.status.success() || explained && without_place.is_empty()),
        left_out: left_out.len(),
        said: String::from_utf8_lossy(&out.stderr).into_owned() + &without_place,
        found,
    })
}

/// Does this say that the target has no `test` crate?
fn is_without_tests(text: &str) -> bool {
    text.contains("error[E0463]: can't find crate for `test`")
}

/// What the user wants from cargo, in the form that the command takes. Clippy knows no
/// names of tests, and nothing about how they run.
fn cargo_args(wanted: &[String], for_tests: bool) -> Vec<String> {
    const TAKE_A_VALUE: &[&str] = &[
        "-p",
        "--package",
        "--exclude",
        "-F",
        "--features",
        "--target",
        "--target-dir",
        "--profile",
        "--bin",
        "--example",
        "--test",
        "--bench",
        "-j",
        "--jobs",
        "--config",
        "-Z",
        "--manifest-path",
        "--color",
    ];
    const ONLY_FOR_TESTS: &[&str] = &["--doc", "--no-run", "--no-fail-fast"];
    // What comes after a second `--` is for the test programs.
    let options = || wanted.iter().take_while(|arg| *arg != "--");
    let has = |names: &[&str]| {
        let is_one = |arg: &String| names.iter().any(|name| arg.split('=').next() == Some(name));
        options().any(is_one)
    };
    let mut args = Vec::new();
    let mut add = |name: &str, unless: &[&str]| {
        if !has(unless) {
            args.push(name.to_string());
        }
    };
    if !options().any(|arg| arg.starts_with("-p")) {
        add("--workspace", &["--workspace", "--all", "--package"]);
    }
    if for_tests {
        add("--no-fail-fast", &["--no-fail-fast"]);
        args.extend_from_slice(wanted);
        return args;
    }
    add("--all-targets", &["--all-targets"]);
    let mut is_value = false;
    for arg in options() {
        let is_name = !arg.starts_with('-') && !is_value;
        is_value = TAKE_A_VALUE.contains(&arg.as_str());
        if !is_name && !ONLY_FOR_TESTS.contains(&arg.as_str()) {
            args.push(arg.clone());
        }
    }
    args
}

pub fn format(root: &Path) -> Result<(), String> {
    let done = Command::new("cargo")
        .args(["fmt", "--all"])
        .current_dir(root)
        .output();
    done.map(|_| ())
        .map_err(|e| format!("could not run cargo fmt: {e}"))
}

pub fn formatted(root: &Path) -> bool {
    Command::new("cargo")
        .args(["fmt", "--all", "--check"])
        .current_dir(root)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Applies the corrections that Clippy marks as safe, only on changed lines.
/// One can lead to the next, for example an import that is no longer used.
pub fn fix(root: &Path, options: &Options) -> Result<(), String> {
    const ROUNDS: usize = 5;
    let tidy = formatted(root);
    let mut count = 0;
    let mut last: Option<(usize, Vec<Before>)> = None;
    let mut only_clippy = false;
    for round in 0..=ROUNDS {
        let diff = git::diff(root, options.base.as_deref())?;
        let linted = lint(root, options, &diff)?;
        if !linted.ok {
            // The code did not compile, or it does not any more: an import can look
            // unused, and the tests need it. Then the last round is taken back.
            let Some((applied, files)) = last.take() else {
                break;
            };
            count -= applied;
            for (path, bytes) in files {
                let failed = |e| format!("could not restore {}: {e}", path.display());
                std::fs::write(&path, bytes).map_err(failed)?;
            }
            if only_clippy {
                break;
            }
            only_clippy = true;
            continue;
        }
        if round == ROUNDS {
            break; // the last corrections are checked now
        }
        let (mut found, _) = split(root, &diff, linted.found);
        found.retain(|d| !only_clippy || d.code.starts_with("clippy::"));
        let edits = found.iter().map(|d| &*d.edits);
        let edits: Vec<&[Edit]> = edits.filter(|e| only_changed_lines(&diff, e)).collect();
        let (applied, files) = apply(root, &edits)?;
        if applied == 0 {
            break;
        }
        count += applied;
        last = Some((applied, files));
    }
    if count > 0 {
        if tidy {
            format(root)?;
        }
        let warnings = counted(count, "warning");
        println!("  fixed lint    {warnings}, the way Clippy suggests");
    }
    Ok(())
}

/// A piece of a file, from byte to byte, and what comes in its place.
#[derive(Clone, PartialEq, Debug)]
struct Edit {
    file: String,
    /// The first and the last line of the piece.
    lines: (usize, usize),
    start: usize,
    end: usize,
    text: String,
}

/// A correction can reach further than the warning: the end of an old block.
fn only_changed_lines(diff: &Diff, edits: &[Edit]) -> bool {
    edits.iter().all(|edit| {
        let change = change_of(diff, &edit.file);
        change.is_some_and(|c| (edit.lines.0..=edit.lines.1).all(|line| c.touches(line)))
    })
}

/// A file as it was.
type Before = (PathBuf, Vec<u8>);

/// Every group is applied as a whole, or not at all if it touches another one.
fn apply(root: &Path, groups: &[&[Edit]]) -> Result<(usize, Vec<Before>), String> {
    let mut chosen: Vec<&Edit> = Vec::new();
    let mut count = 0;
    for group in groups.iter().filter(|group| !group.is_empty()) {
        let touches = |a: &Edit, b: &Edit| a.file == b.file && a.start <= b.end && b.start <= a.end;
        if !group.iter().any(|a| chosen.iter().any(|b| touches(a, b))) {
            chosen.extend(group.iter());
            count += 1;
        }
    }
    // From the end to the start, so that the positions before stay right.
    chosen.sort_by_key(|edit| std::cmp::Reverse(edit.start));
    let files: BTreeSet<&str> = chosen.iter().map(|edit| edit.file.as_str()).collect();
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for name in files {
        let path = root.join(name);
        let mut bytes = std::fs::read(&path).map_err(|e| format!("could not read {name}: {e}"))?;
        before.push((path, bytes.clone()));
        for edit in chosen.iter().filter(|edit| edit.file == name) {
            if edit.start > edit.end || edit.end > bytes.len() {
                return Ok((0, Vec::new())); // the file is not the one that Clippy has seen
            }
            bytes.splice(edit.start..edit.end, edit.text.bytes());
        }
        after.push(bytes);
    }
    for ((path, _), bytes) in before.iter().zip(after) {
        let failed = |e| format!("could not correct {}: {e}", path.display());
        std::fs::write(path, bytes).map_err(failed)?;
    }
    Ok((count, before))
}

/// The correction, if there is exactly one and Clippy is sure of it.
fn edits(message: &Json) -> Vec<Edit> {
    let children = message.get("children").list().iter();
    let mut ways = children.filter(|child| {
        let mut spans = child.get("spans").list().iter();
        spans.any(|span| matches!(span.get("suggested_replacement"), Json::Str(_)))
    });
    let (Some(way), None) = (ways.next(), ways.next()) else {
        return Vec::new();
    };
    let edit = |span: &Json| {
        let sure = span.get("suggestion_applicability").str() == "MachineApplicable";
        let Json::Str(text) = span.get("suggested_replacement") else {
            return None;
        };
        let in_macro = !matches!(span.get("expansion"), Json::Null);
        let (first, last) = (span.get("line_start").line(), span.get("line_end").line());
        // A piece that ends before the first character of a line has nothing of it.
        let ends_before = last > first && span.get("column_end").line() == 1;
        (sure && !in_macro).then(|| Edit {
            file: file_name(span),
            lines: (first, last - usize::from(ends_before)),
            start: span.get("byte_start").line(),
            end: span.get("byte_end").line(),
            text: text.clone(),
        })
    };
    let edits: Option<Vec<Edit>> = way.get("spans").list().iter().map(edit).collect();
    edits.unwrap_or_default()
}

impl Diagnostic {
    /// The compiler numbers its own errors. Lints have names, also when a project turns
    /// them into errors.
    fn is_lint(&self) -> bool {
        let number = self.code.strip_prefix('E').unwrap_or("x");
        !self.code.is_empty() && !number.bytes().all(|b| b.is_ascii_digit())
    }

    fn mark(&self) -> Mark {
        let help = self.help.iter().map(|help| format!("\nhelp: {help}"));
        Mark {
            blocks: true,
            file: self.file.clone(),
            line: self.line,
            title: self.code.clone(),
            text: self.message.clone() + &help.collect::<String>(),
        }
    }
}

fn lint_stage(
    root: &Path,
    options: &Options,
    diff: &Diff,
    marks: &mut Vec<Mark>,
) -> Result<Lint, String> {
    let linted = lint(root, options, diff)?;
    let (errors, warnings): (Vec<_>, Vec<_>) = linted
        .found
        .into_iter()
        .partition(|d| d.is_error && !d.is_lint());

    if !errors.is_empty() {
        println!("  FAIL  lint    {}", counted(errors.len(), "error"));
        print_errors(&errors);
        marks.extend(errors.iter().map(Diagnostic::mark));
        return Ok(Lint::Broken);
    }
    if !linted.ok {
        // Not a code error: a broken manifest, a missing dependency, a failed build script.
        println!("  FAIL  build   cargo stopped before compiling this project");
        print_tail(&without_progress(&linted.said), 20);
        return Ok(Lint::Broken);
    }

    let (new, old) = split(root, diff, warnings);
    let ignored = if old.is_empty() {
        String::new()
    } else {
        format!(" ({} on lines you did not touch, ignored)", old.len())
    };
    let tool = if !linted.has_clippy {
        " (clippy is not installed: rustup component add clippy)".into()
    } else if linted.left_out > 0 {
        let benches = counted(linted.left_out, "benchmark");
        format!(" ({benches} for a nightly compiler left out)")
    } else {
        String::new()
    };
    if new.is_empty() {
        println!("  ok    lint    0 new warnings{ignored}{tool}");
        return Ok(Lint::Clean);
    }
    println!(
        "  FAIL  lint    {}{ignored}{tool}",
        counted(new.len(), "new warning")
    );
    for w in new.iter().take(MAX_WARNINGS) {
        println!("        {}:{}  {}  {}", w.file, w.line, w.code, w.message);
        if let Some(help) = &w.help {
            println!("            help: {help}");
        }
    }
    if new.len() > MAX_WARNINGS {
        println!("        ... {} more", new.len() - MAX_WARNINGS);
    }
    marks.extend(new.iter().map(Diagnostic::mark));
    Ok(Lint::Warnings)
}

/// `as` is the only way from a float to a whole number, and it stops at the limits
/// of the type. A warning that no code can satisfy helps nobody.
fn float_to_int(message: &str) -> bool {
    let types = message.strip_prefix("casting `f64` to `");
    types
        .or_else(|| message.strip_prefix("casting `f32` to `"))
        .is_some_and(|to| to.starts_with(['i', 'u']))
}

fn change_of<'a>(diff: &'a Diff, file: &str) -> Option<&'a Change> {
    let same = |c: &&Change| c.path.to_string_lossy().replace('\\', "/") == file;
    diff.changes.iter().find(same)
}

fn is_new(diff: &Diff, w: &Diagnostic) -> bool {
    let Some(change) = change_of(diff, &w.file) else {
        return false;
    };
    if w.also.iter().any(|line| change.touches(*line)) {
        return true;
    }
    // What Clippy says about a whole block was mostly true before a line in the middle
    // of it changed.
    if w.code.starts_with("clippy::") {
        return change.touches(w.line) || change.touches(w.end);
    }
    (w.line..=w.end).any(|line| change.touches(line))
}

/// Splits the warnings into those of this change and the old ones.
fn split(
    root: &Path,
    diff: &Diff,
    warnings: Vec<Diagnostic>,
) -> (Vec<Diagnostic>, Vec<Diagnostic>) {
    // A line that went away and is now somewhere else was moved, for example with its
    // whole file. It is as old as before. Every old line counts once.
    let mut gone: HashMap<&str, usize> = HashMap::new();
    let rust = diff.changes.iter().filter(|c| c.has_extension("rs"));
    for line in rust.flat_map(|c| &c.removed) {
        *gone.entry(line.trim()).or_default() += 1;
    }
    let mut moved: HashMap<(String, usize), bool> = HashMap::new();
    let mut allowed: HashMap<String, Vec<String>> = HashMap::new();
    let root = root.join("Cargo.toml").to_string_lossy().into_owned();

    let warnings = warnings.into_iter().filter(|w| !float_to_int(&w.message));
    warnings.partition(|w| {
        if !is_new(diff, w) {
            return false;
        }
        // The lints that are switched on here must not overrule the project.
        let mut allows = |manifest: &String| {
            let read = || std::fs::read_to_string(manifest).unwrap_or_default();
            let lints = allowed.entry(manifest.clone());
            lints
                .or_insert_with(|| allowed_lints(&read()))
                .contains(&w.code)
        };
        if EXTRA_LINTS.contains(&w.code.as_str()) && (allows(&w.manifest) || allows(&root)) {
            return false;
        }
        let place = (w.file.clone(), w.line);
        !*moved.entry(place).or_insert_with(|| {
            let left = gone.get_mut(w.source.trim()).filter(|n| **n > 0);
            left.map(|n| *n -= 1).is_some()
        })
    })
}

/// The lints of Clippy that a Cargo.toml switches off, for the package or the workspace.
fn allowed_lints(manifest: &str) -> Vec<String> {
    let mut section = "";
    let mut lints = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[') {
            section = name.trim_end_matches(']');
            section = section.strip_prefix("workspace.").unwrap_or(section);
        } else if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let name = match section {
                "lints.clippy" => Some(key),
                "lints" => key.strip_prefix("clippy."),
                _ => None,
            };
            let name = name.filter(|_| value.contains("\"allow\""));
            lints.extend(name.map(|name| format!("clippy::{name}")));
        }
    }
    lints
}

/// The first piece of advice that says how to fix it, with the new code if it is short.
fn help(message: &Json) -> Option<String> {
    let mut children = message.get("children").list().iter();
    let child = children.find(|c| {
        let text = c.get("message").str();
        // The way to silence a lint is not a way to fix the code.
        let is_fix = !text.starts_with("for further") && !text.contains("[allow(");
        c.get("level").str() == "help" && is_fix
    })?;
    let mut text = child.get("message").str().lines().next()?.to_string();
    let code = child.get("spans").list().first();
    let code = code.map_or("", |span| span.get("suggested_replacement").str());
    if !code.is_empty() && code.len() < 80 && !code.contains('\n') {
        text += &format!(": `{code}`");
    }
    Some(text)
}

fn diagnostics(stdout: &str) -> Vec<Diagnostic> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for message in stdout.lines().filter_map(Json::parse) {
        if message.get("reason").str() != "compiler-message" {
            continue;
        }
        let m = message.get("message");
        let level = m.get("level").str();
        if level != "warning" && !level.starts_with("error") {
            continue;
        }
        let span = m
            .get("spans")
            .list()
            .iter()
            .find(|s| s.get("is_primary").is_true());
        // "aborting due to 2 previous errors" and "3 warnings emitted" have no place.
        let Some(span) = span else { continue };
        let code = m.get("code").get("code").str();
        let target = message.get("target");
        let is_bench = target.get("kind").list().iter().any(|k| k.str() == "bench");
        let package = message.get("package_id").str();
        let source = span.get("text").list().first().unwrap_or(&Json::Null);
        let d = Diagnostic {
            is_error: level != "warning",
            code: code.to_string(),
            message: m.get("message").str().lines().next().unwrap_or("").into(),
            file: file_name(span),
            line: span.get("line_start").line(),
            end: span.get("line_end").line(),
            also: if code.starts_with("clippy::await_holding") {
                let notes = m.get("children").list().iter();
                let places = notes.flat_map(|note| note.get("spans").list());
                places.map(|span| span.get("line_start").line()).collect()
            } else {
                Vec::new()
            },
            source: source.get("text").str().into(),
            manifest: message.get("manifest_path").str().into(),
            bench: is_bench.then(|| format!("{package} {}", target.get("name").str())),
            rendered: m.get("rendered").str().into(),
            help: help(m),
            edits: edits(m),
        };
        // The library is compiled twice, once as itself and once for its tests.
        if seen.insert((d.file.clone(), d.line, d.code.clone(), d.message.clone())) {
            found.push(d);
        }
    }
    found
}

/// The errors that are not about a line of code: a linker that fails, a target that is
/// not installed.
fn without_place(stdout: &str) -> String {
    let mut text = String::new();
    for message in stdout.lines().filter_map(Json::parse) {
        let m = message.get("message");
        let rendered = m.get("rendered").str();
        // "aborting due to 2 previous errors" says nothing new.
        let is_summary = m.get("message").str().starts_with("aborting due to");
        let is_error = m.get("level").str().starts_with("error");
        if is_error && m.get("spans").list().is_empty() && !is_summary && !text.contains(rendered) {
            text += rendered;
        }
    }
    text
}

/// The file as git names it. A module with a path of its own comes as `src/../shared/a.rs`.
fn file_name(span: &Json) -> String {
    let name = span.get("file_name").str().replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in name.split('/') {
        match part {
            "." => {}
            ".." if parts.last().is_some_and(|last| !matches!(*last, ".." | "")) => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// One full example per error code, the rest as places. Thirty copies of one
/// mistake teach nothing and push the useful part out of view.
fn print_errors(errors: &[Diagnostic]) {
    let mut codes: Vec<&str> = Vec::new();
    for e in errors {
        if !codes.contains(&e.code.as_str()) {
            codes.push(&e.code);
        }
    }
    for code in codes.iter().take(MAX_GROUPS) {
        let group: Vec<&Diagnostic> = errors.iter().filter(|e| e.code == *code).collect();
        println!();
        let rendered: Vec<&str> = group[0].rendered.trim_end().lines().collect();
        for line in rendered.iter().take(MAX_RENDERED_LINES) {
            println!("    {line}");
        }
        if rendered.len() > MAX_RENDERED_LINES {
            println!("    ... (cut)");
        }
        if group.len() > 1 {
            let places: Vec<String> = group[1..]
                .iter()
                .take(8)
                .map(|e| format!("{}:{}", e.file, e.line))
                .collect();
            println!("    also {} more: {}", group.len() - 1, places.join(", "));
        }
        if let Some((_, hint)) = HINTS.iter().find(|(codes, _)| codes.contains(code)) {
            println!("    think: {hint}");
        }
    }
    if codes.len() > MAX_GROUPS {
        println!(
            "\n    ... {} other kinds of error; fix these first",
            codes.len() - MAX_GROUPS
        );
    }
    println!();
}

/// The audit alone, for `rustsure audit`.
pub fn only_audit(root: &Path, options: &Options) -> Result<ExitCode, String> {
    let diff = git::diff(root, options.base.as_deref())?;
    println!(
        "{} compared with {}",
        counted(diff.changes.len(), "changed file"),
        diff.base
    );
    note_outside(root, options);
    let mut marks = Vec::new();
    let ok = audit_stage(root, options, &diff, &mut marks);
    if options.github {
        github::print(root, &marks);
    }
    Ok(ExitCode::from(u8::from(!ok)))
}

fn audit_stage(root: &Path, options: &Options, diff: &Diff, marks: &mut Vec<Mark>) -> bool {
    let mut findings = audit::run(root, diff);
    if options.allow_fewer_tests {
        // A count of what was removed has no line. A finding with a line is about a test
        // that is still there and was switched off, and nobody accepted that.
        findings.retain(|f| f.rule != "weaker-tests" || f.line > 0);
    }
    marks.extend(findings.iter().map(|f| Mark {
        blocks: f.level == Level::Block,
        file: f.path.clone(),
        line: f.line,
        title: f.rule.into(),
        text: f.why.clone(),
    }));
    print_audit(&findings)
}

/// Prints the findings; true when none of them blocks.
fn print_audit(findings: &[audit::Finding]) -> bool {
    let blocking = findings.iter().filter(|f| f.level == Level::Block).count();
    let notes = findings.len() - blocking;
    let status = if blocking == 0 { "ok  " } else { "FAIL" };
    println!(
        "  {status}  audit   {}, {}",
        counted(blocking, "shortcut"),
        counted(notes, "note")
    );
    let mut explained = BTreeSet::new();
    for f in findings {
        let place = if f.line == 0 {
            f.path.clone()
        } else {
            format!("{}:{}", f.path, f.line)
        };
        let mark = if f.level == Level::Block {
            ""
        } else {
            "note: "
        };
        // The reason is worth reading once.
        if explained.insert((f.rule, f.why.clone())) {
            println!("        {place}  {mark}{}  {}", f.rule, f.why);
        } else {
            println!("        {place}  {mark}{}", f.rule);
        }
    }
    if let Some(comment) = comment_to_keep(findings) {
        println!("        To keep one on purpose, write {comment} on that line.");
    }
    blocking == 0
}

/// How to accept a finding. A TOML file has other comments, and a finding without a line
/// has no place for one.
fn comment_to_keep(findings: &[audit::Finding]) -> Option<&'static str> {
    let blocks = findings.iter().filter(|f| f.level == Level::Block);
    let (rust, toml): (Vec<_>, Vec<_>) = blocks
        .filter(|f| f.line > 0)
        .partition(|f| f.path.ends_with(".rs"));
    match (rust.is_empty(), toml.is_empty()) {
        (true, true) => None,
        (false, true) => Some("`// rustsure: ok <reason>`"),
        (true, false) => Some("`# rustsure: ok <reason>`"),
        (false, false) => Some("`// rustsure: ok <reason>` (in TOML `# rustsure: ok <reason>`)"),
    }
}

enum Tests {
    Passed,
    Failed,
    NoneRan,
}

fn test_stage(
    root: &Path,
    options: &Options,
    diff: &Diff,
    marks: &mut Vec<Mark>,
) -> Result<Tests, String> {
    let mut command = Command::new("cargo");
    command
        .arg("test")
        .args(cargo_args(&options.cargo_args, true))
        .current_dir(root);
    let (end, log) = runner::run(command, options.timeout)?;
    if end == End::Silent {
        print_hung(&log, options.timeout);
        return Ok(Tests::Failed);
    }

    let (passed, failed, ignored) = log.counts();
    let skipped = if ignored > 0 {
        format!(", {ignored} ignored")
    } else {
        String::new()
    };
    let unfinished = log.unfinished();
    if end == End::Exited(true) && unfinished.is_empty() {
        let own = log.without_count();
        if passed > 0 {
            println!("  ok    test    {passed} passed{skipped}");
        } else if own > 0 {
            let programs = counted(own, "program");
            println!("  ok    test    {programs} without a count of tests ended well{skipped}");
        } else {
            println!("  none  test    0 tests ran{skipped}");
            return Ok(Tests::NoneRan);
        }
        // With options the user may have chosen some of the tests.
        if options.cargo_args.is_empty() {
            note_missed(root, diff, &log, marks);
        }
        return Ok(Tests::Passed);
    }
    if end == End::Exited(true) {
        // Cargo is content, but the tests that were still to come never ran.
        let names = unfinished.join(", ");
        println!("  FAIL  test    {passed} passed, but {names} ended before all of its tests did");
        println!("        Something there calls `std::process::exit`. A test has to return, or the others in its file are lost.");
        return Ok(Tests::Failed);
    }
    let elsewhere = log.stderr.contains("(never executed)") || is_without_tests(&log.stderr);
    if passed + failed == 0 && elsewhere {
        println!("  none  test    the tests are built for another system, so they cannot run here");
        println!(
            "        To run them on this computer: rustsure check -- --target {}",
            host(root)
        );
        return Ok(Tests::NoneRan);
    }

    let details = failure_details(&log.stdout);
    if failed > 0 {
        println!("  FAIL  test    {passed} passed, {failed} failed{skipped}");
    } else if log.has_programs() {
        let programs = programs_to_rerun(&log.stderr);
        println!("  FAIL  test    {passed} passed, but not everything ran well: {programs}");
    } else {
        println!("  FAIL  test    the tests do not build");
    }
    marks.extend(details.iter().filter_map(|block| failed_test(block)));
    if details.is_empty() || !unfinished.is_empty() {
        // A crash (stack overflow, abort, segfault) leaves no summary behind.
        print_tail(&without_progress(&log.stderr), 20);
    }
    if let Some(program) = still_running(&log.stderr) {
        println!("        `{program}` is still running, and Windows does not replace a running program. Stop it and check again.");
    }
    for block in details.iter().take(MAX_FAILED_TESTS) {
        println!();
        for line in block {
            println!("    {}", cut(line));
        }
    }
    if details.len() > MAX_FAILED_TESTS {
        println!(
            "\n    ... {} more failed tests",
            details.len() - MAX_FAILED_TESTS
        );
    }
    println!();
    Ok(Tests::Failed)
}

/// A new test in a file that no `mod` names, or behind a `cfg`, is never compiled. It
/// proves nothing, and nobody notices.
fn note_missed(root: &Path, diff: &Diff, log: &Log, marks: &mut Vec<Mark>) {
    let mut missed = Vec::new();
    for change in diff.changes.iter().filter(|c| c.has_extension("rs")) {
        let source = std::fs::read_to_string(root.join(&change.path)).unwrap_or_default();
        for (line, name) in new_tests(change, &source) {
            if !log.names_test(&name) {
                let file = change.path.to_string_lossy().replace('\\', "/");
                missed.push((file, line, name));
            }
        }
    }
    let Some((file, line, name)) = missed.first() else {
        return;
    };
    let count = counted(missed.len(), "new test");
    println!("        note: {count} did not run, for example `{name}` ({file}:{line}). Its file may belong to no `mod` and no target, or a `cfg` leaves it out.");
    marks.extend(missed.into_iter().map(|(file, line, name)| Mark {
        blocks: false,
        file,
        line,
        title: "test did not run".into(),
        text: format!("`{name}` is new, and cargo did not run it"),
    }));
}

/// The line and the name of each `#[test]` that came with this change.
fn new_tests(change: &Change, source: &str) -> Vec<(usize, String)> {
    let lines = lex::scan(source);
    let is_test = |code: &str| code.trim() == "#[test]" || code.trim().ends_with("::test]");
    let mut found = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.in_macro || !change.touches(i + 1) || !is_test(&line.code) {
            continue;
        }
        let below = lines.iter().enumerate().skip(i + 1).take(8);
        let mut names = below.filter_map(|(at, line)| {
            let (_, name) = line.code.split_once("fn ")?;
            let name: String = name
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            Some((at + 1, name))
        });
        found.extend(names.next().filter(|(_, name)| !name.is_empty()));
    }
    found
}

fn print_hung(log: &Log, limit: Duration) {
    let stuck = log.stuck();
    let place = if !stuck.is_empty() {
        format!("Still running: {}", stuck.join(", "))
    } else if let Some(name) = log.last_program() {
        format!("It happened in {name}. Run its tests one by one to find the one that hangs.")
    } else {
        "Run the tests one by one to find the one that hangs.".into()
    };
    println!(
        "  FAIL  test    no output for {} s, so it was stopped. {place}",
        limit.as_secs()
    );
    println!("        Usual causes: a `select!` or `recv` loop that never ends because a branch or a sender is still alive, a lock taken twice, a loop without an exit. If the test is only slow, raise --timeout.");
}

/// The name of the system that this computer runs, for `--target`.
fn host(root: &Path) -> String {
    let out = Command::new("rustc").arg("-vV").current_dir(root).output();
    let text = out.map_or_else(
        |_| String::new(),
        |o| String::from_utf8_lossy(&o.stdout).into(),
    );
    let mut lines = text.lines();
    let host = lines.find_map(|line| line.strip_prefix("host: "));
    host.unwrap_or("<host>").into()
}

/// Cargo says it for each of them: ``error: test failed, to rerun pass `--test own` ``.
fn programs_to_rerun(stderr: &str) -> String {
    let lines = stderr
        .lines()
        .filter_map(|line| line.split_once(", to rerun pass `"));
    let names = lines.map(|(_, name)| format!("`cargo test {}`", name.trim_end_matches('`')));
    names.collect::<Vec<_>>().join(", ")
}

/// What cargo prints while everything is fine.
fn without_progress(stderr: &str) -> String {
    let words = [
        "Compiling",
        "Finished",
        "Running",
        "Doc-tests",
        "Checking",
        "Downloaded",
    ];
    let is_progress = |line: &&str| {
        let word = line.split_whitespace().next().unwrap_or("");
        line.starts_with("   ") && words.contains(&word)
    };
    let lines = stderr.lines().filter(|line| !is_progress(line));
    lines.map(|line| format!("{line}\n")).collect()
}

/// A failed comparison of two long lists is one line with all of their content.
fn cut(line: &str) -> String {
    const MOST: usize = 400;
    let mut text: String = line.chars().take(MOST).collect();
    if text.len() < line.len() {
        text += " ... (cut)";
    }
    text
}

/// The `---- name stdout ----` blocks, without backtraces.
fn failure_details(text: &str) -> Vec<Vec<String>> {
    let mut blocks: Vec<Vec<String>> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with("---- ") && line.ends_with(" ----") {
            inside = true;
            blocks.push(vec![line.to_string()]);
        } else if line == "failures:"
            || line.starts_with("test result:")
            || line.starts_with("stack backtrace:")
        {
            inside = false;
        } else if inside && !line.trim().is_empty() && !line.starts_with("note: run with") {
            if let Some(block) = blocks.last_mut() {
                block.push(line.to_string());
            }
        }
    }
    blocks.into_iter().map(shorten).collect()
}

/// What the test has printed itself comes first, and the reason why it failed last.
fn shorten(mut block: Vec<String>) -> Vec<String> {
    const MOST: usize = 14;
    if block.len() > MOST {
        let panic = block.iter().position(|line| line.contains("panicked at "));
        // Keep a little of what came before it.
        let from = panic.map_or(1, |at| at.saturating_sub(3).max(1));
        if from > 1 {
            block.splice(1..from, [format!("... ({} lines cut)", from - 1)]);
        }
        block.truncate(MOST);
    }
    block
}

/// `---- a::b stdout ----`, then `thread 'a::b' (12) panicked at src/a.rs:3:5:` and the reason.
fn failed_test(block: &[String]) -> Option<Mark> {
    let name = block.first()?.strip_prefix("---- ")?;
    let name = name.trim_end_matches(" ----").trim_end_matches(" stdout");
    if let Some((file, line)) = doc_test(name) {
        return Some(Mark {
            blocks: true,
            file,
            line,
            title: "example in the documentation failed".into(),
            text: block[1..]
                .iter()
                .map(|line| cut(line))
                .collect::<Vec<_>>()
                .join("\n"),
        });
    }
    let at = block
        .iter()
        .position(|line| line.contains("panicked at "))?;
    let place = block[at]
        .split_once("panicked at ")?
        .1
        .trim_end_matches(':');
    let mut parts = place.rsplitn(3, ':').skip(1); // the column
    let line = parts.next()?.parse().ok()?;
    Some(Mark {
        blocks: true,
        file: parts.next()?.replace('\\', "/"),
        line,
        title: format!("test {name} failed"),
        text: block[at + 1..]
            .iter()
            .map(|line| cut(line))
            .collect::<Vec<_>>()
            .join("\n"),
    })
}

/// `src/lib.rs - half (line 7)`. The place in the panic is one in a temporary file.
fn doc_test(name: &str) -> Option<(String, usize)> {
    let (file, rest) = name.split_once(" - ")?;
    let line = rest.rsplit_once("(line ")?.1.strip_suffix(')')?;
    Some((file.replace('\\', "/"), line.parse().ok()?))
}

/// The program that cargo could not replace. Only the number of the error is the same
/// in every language of Windows.
fn still_running(stderr: &str) -> Option<&str> {
    let (_, rest) = stderr.split_once("failed to remove file `")?;
    let (file, rest) = rest.split_once('`')?;
    let is_locked = rest.contains("(os error 5)") || rest.contains("(os error 32)");
    let name = file.rsplit(['/', '\\']).next()?;
    (is_locked && name.ends_with(".exe")).then_some(name)
}

fn print_tail(text: &str, count: usize) {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    for line in &lines[lines.len().saturating_sub(count)..] {
        println!("    {}", cut(line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrections_do_not_get_in_each_others_way() {
        let root = std::env::temp_dir().join(format!("rustsure-fix-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.rs"), "let mut é = 1; let mut b = 2;").unwrap();
        let edit = |start, end, text: &str| Edit {
            file: "a.rs".into(),
            lines: (1, 1),
            start,
            end,
            text: text.into(),
        };
        let (first, second) = ([edit(4, 8, "")], [edit(20, 24, "")]);
        let crossing = [edit(6, 10, "x"), edit(0, 1, "y")];
        let (count, before) = apply(&root, &[&first, &crossing, &[], &second]).unwrap();
        assert_eq!(count, 2);
        assert_eq!(before[0].1, "let mut é = 1; let mut b = 2;".as_bytes());
        let text = std::fs::read_to_string(root.join("a.rs")).unwrap();
        assert_eq!(text, "let é = 1; let b = 2;");
        assert_eq!(apply(&root, &[&[edit(5, 500, "")]]).unwrap().0, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn each_command_gets_the_options_it_knows() {
        let args = |text: &str, for_tests| {
            let wanted: Vec<String> = text.split_whitespace().map(String::from).collect();
            cargo_args(&wanted, for_tests).join(" ")
        };
        assert_eq!(args("", false), "--workspace --all-targets");
        assert_eq!(args("", true), "--workspace --no-fail-fast");
        let filter = "--features a,b halves --no-fail-fast -- --test-threads=1";
        assert_eq!(
            args(filter, false),
            "--workspace --all-targets --features a,b"
        );
        assert_eq!(args(filter, true), format!("--workspace {filter}"));
        assert_eq!(args("-p x", false), "--all-targets -p x");
        assert_eq!(args("--package=x", true), "--no-fail-fast --package=x");
        assert_eq!(
            args("--workspace --all-targets", false),
            "--workspace --all-targets"
        );
        assert_eq!(
            args("--test t -- -p", false),
            "--workspace --all-targets --test t"
        );
    }

    #[test]
    fn finds_the_names_of_new_tests() {
        let source = "#[test]\nfn old() {}\n#[test]\n#[ignore = \"x\"]\nfn a_1() {}\n#[tokio::test]\nasync fn b() {}\nconst X: &str = \"\n#[test]\nfn text() {}\n\";\n";
        let change = Change {
            added: (3..12).collect(),
            ..Change::default()
        };
        let names = [(5, "a_1".to_string()), (7, "b".to_string())];
        assert_eq!(new_tests(&change, source), names);
    }

    #[test]
    fn names_the_program_that_has_to_stop() {
        let said = |file: &str, code: u8| {
            format!("error: failed to remove file `{file}`\n\nCaused by:\n  Acces refuzat. (os error {code})\n")
        };
        assert_eq!(still_running(&said("C:\\x\\a-b.exe", 5)), Some("a-b.exe"));
        assert_eq!(still_running(&said("C:\\x\\a-b.exe", 2)), None);
        assert_eq!(still_running(&said("/x/libdemo.rlib", 5)), None);
    }

    #[test]
    fn knows_a_target_without_tests() {
        let on_a_chip = "error[E0463]: can't find crate for `test`\n\nerror: x\n";
        assert!(is_without_tests(on_a_chip));
        assert!(!is_without_tests(
            "error[E0463]: can't find crate for `tester`"
        ));
    }

    #[test]
    fn knows_a_lint_from_an_error() {
        let is_lint = |code: &str| {
            let json = format!(
                r#"{{"reason":"compiler-message","message":{{"level":"error","code":{{"code":"{code}"}},"message":"m","rendered":"","spans":[{{"is_primary":true,"file_name":"src/../b/a.rs","line_start":4,"line_end":4}}]}}}}"#
            );
            let found = diagnostics(&json).remove(0);
            assert_eq!(found.file, "b/a.rs");
            found.is_lint()
        };
        assert!(is_lint("unused_variables") && is_lint("clippy::eq_op") && is_lint("Ex"));
        assert!(!is_lint("E0382") && !is_lint(""));
    }

    #[test]
    fn finds_the_lints_that_a_project_does_not_want() {
        let manifest = "[lints.clippy]\npedantic = \"warn\"\ncast_sign_loss = { level = \"allow\", priority = 1 }\n[workspace.lints]\nclippy.dbg_macro = \"allow\"\nrust.unused = \"allow\"\n[features]\nx = [\"allow\"]\n";
        assert_eq!(
            allowed_lints(manifest),
            ["clippy::cast_sign_loss", "clippy::dbg_macro"]
        );
    }

    #[test]
    fn only_casts_that_have_a_better_way_are_reported() {
        assert!(float_to_int(
            "casting `f64` to `i64` may truncate the value"
        ));
        assert!(!float_to_int(
            "casting `f64` to `f32` may truncate the value"
        ));
        assert!(!float_to_int(
            "casting `u64` to `u32` may truncate the value"
        ));
    }

    #[test]
    fn keeps_the_panic_and_drops_the_noise() {
        let text = "failures:\n\n---- t::a stdout ----\n\nthread 't::a' panicked at src/lib.rs:3:5:\nassertion failed\nnote: run with `RUST_BACKTRACE=1`\n\n\nfailures:\n    t::a\n\ntest result: FAILED. 0 passed; 1 failed;\n";
        let d = failure_details(text);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].len(), 3);
        assert_eq!(d[0][2], "assertion failed");
        let mark = failed_test(&d[0]).unwrap();
        assert_eq!((mark.file.as_str(), mark.line), ("src/lib.rs", 3));
        assert_eq!(mark.title, "test t::a failed");
        assert_eq!(mark.text, "assertion failed");
    }

    #[test]
    fn reads_compiler_messages_once() {
        let one = r#"{"reason":"compiler-message","message":{"level":"error","code":{"code":"E0382"},"message":"borrow of moved value","rendered":"error[E0382]","spans":[{"is_primary":true,"file_name":"src/a.rs","line_start":4,"line_end":4}]}}"#;
        let noise = r#"{"reason":"compiler-message","message":{"level":"error","code":null,"message":"aborting","rendered":"","spans":[]}}"#;
        let found = diagnostics(&format!("{one}\n{one}\n{noise}\nnot json\n"));
        assert_eq!(found.len(), 1);
        assert!(found[0].is_error);
        assert_eq!((found[0].code.as_str(), found[0].line), ("E0382", 4));
    }

    #[test]
    fn the_reason_of_a_failure_is_not_cut_off() {
        let steps: String = (0..40).map(|n| format!("step {n}\n")).collect();
        let text = format!("---- a stdout ----\n{steps}thread 'a' panicked at src/lib.rs:3:5:\nthe reason\n\nfailures:\n");
        let block = &failure_details(&text)[0];
        assert_eq!(block[1], "... (37 lines cut)");
        assert_eq!(block.last().unwrap(), "the reason");
        assert_eq!(failed_test(block).unwrap().line, 3);
        let docs = ["---- src\\a.rs - b::half (line 7) stdout ----", "no"].map(String::from);
        let mark = failed_test(&docs).unwrap();
        assert_eq!((mark.file.as_str(), mark.line), ("src/a.rs", 7));
        assert!(cut(&"é".repeat(5000)).chars().count() < 420);
    }
}
