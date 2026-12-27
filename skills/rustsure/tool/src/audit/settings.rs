//! Judges the files that decide what cargo and Clippy look at: `Cargo.toml`,
//! `clippy.toml` and `.cargo/config.toml`. An agent can get a green build there without
//! touching the code.

use super::before::Before;
use super::project::Project;
use super::{gives_acceptance, is_about, is_sentence, Finding, Level};
use crate::git::Change;
use crate::lex;
use std::path::Path;

/// `key = value`, also when the value goes over several lines.
#[derive(Debug, PartialEq)]
struct Entry {
    /// `lints.clippy`, or `test` for each `[[test]]`.
    section: String,
    /// Which table of the file it is in. There can be many `[[test]]`.
    table: usize,
    key: String,
    value: String,
    /// The first line and the last, as positions.
    first: usize,
    last: usize,
    /// The comments on its lines and directly above.
    comment: String,
    above: String,
}

/// A line without its comment, and the comment. A `#` in a text is no comment.
fn split_comment(line: &str) -> (&str, &str) {
    let mut quote = None;
    for (at, c) in line.char_indices() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' => return (&line[..at], &line[at + 1..]),
            None => {}
        }
    }
    (line, "")
}

fn entries(text: &str) -> Vec<Entry> {
    let mut found: Vec<Entry> = Vec::new();
    let (mut section, mut table, mut above) = (String::new(), 0, String::new());
    let mut open = 0usize;
    for (at, raw) in text.lines().enumerate() {
        let (code, comment) = split_comment(raw);
        let code = code.trim();
        let brackets = |text: &str, which: [char; 2]| text.matches(which).count();
        if let Some(entry) = found.last_mut().filter(|_| open > 0) {
            entry.value += code;
            entry.comment = format!("{} {comment}", entry.comment);
            entry.last = at;
            open = (open + brackets(code, ['[', '{'])).saturating_sub(brackets(code, [']', '}']));
            continue;
        }
        if code.is_empty() {
            above = match comment {
                "" => String::new(),
                _ => format!("{above} {}", comment.trim_start_matches('#')),
            };
            continue;
        }
        let explained = std::mem::take(&mut above);
        if code.starts_with('[') {
            section = code.trim_matches(&['[', ']', ' '][..]).to_string();
            table += 1;
        } else if let Some((key, value)) = code.split_once('=') {
            open = brackets(value, ['[', '{']).saturating_sub(brackets(value, [']', '}']));
            found.push(Entry {
                section: section.clone(),
                table,
                key: key.trim().trim_matches(&['"', '\''][..]).to_string(),
                value: value.trim().to_string(),
                first: at,
                last: at,
                comment: comment.to_string(),
                above: explained,
            });
        }
    }
    found
}

/// The change of one such file, both sides taken apart.
struct Edit<'a> {
    path: &'a str,
    change: &'a Change,
    old: Vec<Entry>,
    new: Vec<Entry>,
}

impl Edit<'_> {
    fn touched(&self) -> impl Iterator<Item = &Entry> {
        self.new
            .iter()
            .filter(|e| (e.first..=e.last).any(|at| self.change.touches(at + 1)))
            .filter(|e| !gives_acceptance(&e.comment) && !gives_acceptance(&e.above))
    }

    fn was(&self, entry: &Entry) -> Option<&Entry> {
        let same = |e: &&Entry| e.section == entry.section && e.key == entry.key;
        self.old.iter().find(same)
    }

    fn finding(&self, entry: &Entry, level: Level, rule: &'static str, why: String) -> Finding {
        Finding {
            level,
            rule,
            path: self.path.into(),
            line: entry.first + 1,
            why,
        }
    }
}

pub fn is_settings(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    matches!(name, "Cargo.toml" | "clippy.toml" | ".clippy.toml") || is_cargo_config(path)
}

fn is_cargo_config(path: &str) -> bool {
    path.ends_with(".cargo/config.toml") || path.ends_with(".cargo/config")
}

/// The Rust files that came with the same change are `new_files`.
pub fn judge(
    path: &str,
    change: &Change,
    source: &str,
    project: &Project,
    is_new_file: &dyn Fn(&Path) -> bool,
    out: &mut Vec<Finding>,
) {
    let edit = Edit {
        path,
        change,
        old: entries(&Before::of(change, source).text),
        new: entries(source),
    };
    if is_cargo_config(path) {
        compiler_flags(&edit, out);
    } else if path.ends_with("clippy.toml") {
        limits(&edit, out);
    } else {
        lints(&edit, out);
        dependencies(&edit, out);
        // A new crate may be set up in any way. Its tests were never on.
        if !change.is_new && !edit.old.is_empty() {
            switched_off(&edit, project, is_new_file, out);
        }
    }
}

/// How strict a lint is, from `"deny"` or `{ level = "deny", priority = -1 }`.
fn strictness(value: &str) -> Option<usize> {
    let level = match value.split_once("level") {
        Some((_, level)) => level.trim_start_matches([' ', '=']),
        None => value,
    };
    let level = level.trim_start_matches(['"', '\'']);
    let levels = ["allow", "warn", "deny", "forbid"];
    levels.iter().position(|name| level.starts_with(name))
}

fn is_lints(entry: &Entry) -> bool {
    entry.section.contains("lints")
}

fn lints(edit: &Edit, out: &mut Vec<Finding>) {
    for entry in edit.touched().filter(|e| is_lints(e)) {
        if is_sentence(&entry.comment) || is_about(&entry.above, &entry.key) {
            continue;
        }
        let now = strictness(&entry.value);
        let before = edit.was(entry).and_then(|e| strictness(&e.value));
        if now == Some(0) && before != Some(0) {
            let why = format!("`{}` is switched off for the whole crate", entry.key);
            out.push(edit.finding(entry, Level::Block, "silenced-lint", why));
        } else if now < before && now.is_some() {
            let why = format!("`{}` was stricter before", entry.key);
            out.push(edit.finding(entry, Level::Note, "silenced-lint", why));
        }
    }
}

/// The lints that were errors here before and are gone now.
pub fn lost_lints(change: &Change, source: &str) -> Vec<String> {
    let strict = |text: &str| -> Vec<String> {
        let lints = entries(text).into_iter().filter(is_lints);
        let strict = lints.filter(|e| strictness(&e.value) >= Some(2));
        strict.map(|e| e.key).collect()
    };
    let new = entries(source);
    let mut lost = strict(&Before::of(change, source).text);
    lost.retain(|name| !new.iter().any(|e| is_lints(e) && e.key == *name));
    lost
}

/// Every lint that a manifest names, and whether it takes the lints of the workspace.
pub fn has_lint(source: &str, name: &str) -> bool {
    let of_workspace =
        |e: &Entry| e.key == "lints.workspace" || e.section == "lints" && e.key == "workspace";
    let mut entries = entries(source).into_iter();
    entries.any(|e| of_workspace(&e) || is_lints(&e) && e.key == name)
}

fn dependencies(edit: &Edit, out: &mut Vec<Finding>) {
    for entry in edit.touched() {
        if !entry.section.ends_with("dependencies") || entry.value.contains("path") {
            continue;
        }
        let key = &entry.key;
        let quoted = |text: &str| {
            entry.value.contains(&format!("\"{text}\""))
                || entry.value.contains(&format!("'{text}'"))
        };
        if quoted("*") {
            let why = format!("`{key} = \"*\"` accepts any future release");
            out.push(edit.finding(entry, Level::Block, "loose-version", why));
        } else if !key.ends_with(".workspace")
            && !entry.value.contains("workspace")
            && !edit.change.is_new
            && edit.was(entry).is_none()
        {
            let why = format!("`{key}`: check that it is the crate you mean (`cargo info {key}`)");
            out.push(edit.finding(entry, Level::Note, "new-dependency", why));
        }
    }
}

/// `test = false` and its relatives, when there are tests that they switch off.
fn switched_off(
    edit: &Edit,
    project: &Project,
    is_new_file: &dyn Fn(&Path) -> bool,
    out: &mut Vec<Finding>,
) {
    let folder = Path::new(edit.path).parent().unwrap_or(Path::new(""));
    let has_tests = |file: &Path| {
        let lines = lex::scan(&(project.read)(file));
        !is_new_file(file) && lines.iter().any(|l| lex::is_test_marker(&l.code))
    };
    let of_table = |table: usize, key: &str| {
        let mut entries = edit.new.iter();
        let entry = entries.find(|e| e.table == table && e.key == key)?;
        Some(entry.value.trim_matches(&['"', '\''][..]).to_string())
    };
    // The name of every `[[test]]`, and where its file can be.
    let named = |table: usize| {
        let name = of_table(table, "name").unwrap_or_default();
        match of_table(table, "path") {
            Some(path) => vec![folder.join(path)],
            None => vec![
                folder.join(format!("tests/{name}.rs")),
                folder.join(format!("tests/{name}/main.rs")),
            ],
        }
    };
    let folder_has_tests = |name: &str, is_missed: &dyn Fn(&Path) -> bool| {
        let files = (project.rust_files)(&folder.join(name)).into_iter();
        let mut files = files.filter(|file| is_missed(file));
        files.any(|file| has_tests(&file))
    };
    // How often the same line is there: it may only have moved.
    let times = |entries: &[Entry], entry: &Entry| {
        let same = |e: &&Entry| e.section == entry.section && e.key == entry.key;
        let same = entries.iter().filter(same);
        same.filter(|e| e.value == entry.value).count()
    };
    for entry in edit.touched() {
        if times(&edit.new, entry) <= times(&edit.old, entry) {
            continue;
        }
        let is_test_file = || named(entry.table).iter().any(|file| has_tests(file));
        let is_off = match (entry.section.as_str(), entry.key.as_str()) {
            ("test", "required-features") if is_test_file() => {
                let why = "these tests always ran before, and now only with a feature";
                out.push(edit.finding(entry, Level::Note, "ignored-test", why.into()));
                false
            }
            _ if entry.value != "false" => false,
            ("lib", "test") => folder_has_tests("src", &|_| true),
            ("test", "test" | "harness") => is_test_file(),
            ("package", "autotests") => {
                let tables = edit.new.iter().filter(|e| e.section == "test");
                let listed: Vec<_> = tables.flat_map(|e| named(e.table)).collect();
                // Only files directly in `tests` are found without an entry.
                let tests = folder.join("tests");
                folder_has_tests("tests", &|file| {
                    file.parent() == Some(&tests) && !listed.iter().any(|l| l == file)
                })
            }
            _ => false,
        };
        if is_off {
            let why = format!("`{} = false` switches off tests that ran before", entry.key);
            out.push(edit.finding(entry, Level::Block, "ignored-test", why));
        }
    }
}

/// `-A...` and `--cap-lints` for the compiler. They silence every crate at once.
fn compiler_flags(edit: &Edit, out: &mut Vec<Finding>) {
    let flags = |value: &str| -> Vec<String> {
        let texts = value.split(['"', '\'']).skip(1).step_by(2);
        let words = texts.flat_map(|text| text.split([' ', '\u{1f}']).map(String::from));
        let silences = |flag: &String| {
            let lint = flag.strip_prefix("-A");
            lint.is_some_and(|lint| !lint.starts_with(|c: char| !c.is_ascii_lowercase()))
                || flag.starts_with("--allow")
                || flag.starts_with("--cap-lints")
        };
        words.filter(silences).collect()
    };
    let had: Vec<String> = edit.old.iter().flat_map(|e| flags(&e.value)).collect();
    for entry in edit.touched() {
        // `runner` and `linker` have options of their own.
        let is_for_rustc = entry.key.to_ascii_lowercase().contains("flags")
            || matches!(entry.section.as_str(), "alias" | "env");
        let new = flags(&entry.value)
            .into_iter()
            .find(|flag| !had.contains(flag));
        let Some(flag) = new.filter(|_| is_for_rustc) else {
            continue;
        };
        let lint = flag.trim_start_matches("-A");
        if !is_sentence(&entry.comment) && !is_about(&entry.above, lint) {
            let why =
                format!("`{flag}` hides warnings in the whole project; fix what they point at");
            out.push(edit.finding(entry, Level::Block, "silenced-lint", why));
        }
    }
}

/// Clippy asks when a function gets too long or too complex. A higher limit is a way
/// not to be asked.
fn limits(edit: &Edit, out: &mut Vec<Finding>) {
    let number = |e: &Entry| e.value.replace('_', "").parse::<u64>().ok();
    for entry in edit.touched() {
        let (key, now) = (&entry.key, number(entry));
        let is_limit = key.ends_with("-threshold") || key.starts_with("max-");
        let was = edit.was(entry).and_then(number);
        if is_limit && was.is_some() && now > was && !is_sentence(&entry.comment) {
            let (was, now) = (was.unwrap_or(0), now.unwrap_or(0));
            let why =
                format!("the limit `{key}` went up from {was} to {now}; is the code worth it?");
            out.push(edit.finding(entry, Level::Block, "silenced-lint", why));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{edit, judge, short, whole};
    use super::*;

    /// What stops this edit in a crate with a few tests, and the notes.
    fn judged(path: &str, old: &str, new: &str) -> Vec<(&'static str, usize, Level)> {
        let test = "#[test]\nfn a() {}\n";
        let files = [
            (path, new),
            ("a/src/lib.rs", "mod b;"),
            ("a/src/b.rs", test),
            ("a/tests/cart.rs", test),
            ("a/tests/common.rs", "fn help() {}"),
            ("plain/src/lib.rs", "fn a() {}"),
        ];
        short(&judge(vec![edit(path, old, new)], &files))
    }

    #[test]
    fn tests_that_ran_before_stay_on() {
        let package = "[package]\nname = \"a\"\n";
        let off = |line| [("ignored-test", line, Level::Block)];
        let with = |more: &str| format!("{package}{more}");
        for (more, line) in [
            ("[lib]\ntest = false\n", 4),
            ("autotests = false\n", 3),
            ("[[test]]\nname = \"cart\"\ntest = false\n", 5),
            (
                "[[test]]\nname = \"x\"\nharness = false # quick\npath = 'tests/cart.rs'\n",
                5,
            ),
        ] {
            assert_eq!(
                judged("a/Cargo.toml", package, &with(more)),
                off(line),
                "{more}"
            );
            // A new crate may be set up in any way.
            let new = with(more);
            let files = [
                ("a/Cargo.toml", new.as_str()),
                ("a/src/lib.rs", "#[test]\nfn a() {}"),
            ];
            assert_eq!(
                judge(vec![whole("a/Cargo.toml")], &files).len(),
                0,
                "{more}"
            );
        }
        for fine in [
            // Every file in `tests` has an entry, so all of them still run.
            "autotests = false\n[[test]]\nname = \"cart\"\n",
            "[[bench]]\nname = \"cart\"\nharness = false\n",
            "[[bin]]\nname = \"fuzz\"\ntest = false\n",
            "[lib]\ntest = false # rustsure: ok they need the device\n",
            "[lib]\ndoctest = false\n",
            "[[test]]\nname = \"other\"\ntest = false\n",
        ] {
            assert_eq!(judged("a/Cargo.toml", package, &with(fine)), [], "{fine}");
        }
        // There is nothing to switch off.
        assert_eq!(
            judged("plain/Cargo.toml", package, &with("[lib]\ntest = false\n")),
            []
        );
        // The same line in another place.
        let (old, new) = (
            "[lib]\ntest = false\nname = \"a\"\n",
            "[lib]\nname = \"a\"\ntest = false\n",
        );
        assert_eq!(judged("a/Cargo.toml", &with(old), &with(new)), []);
        let feature = "[[test]]\nname = \"cart\"\nrequired-features = [\"x\"]\n";
        let note = [("ignored-test", 5, Level::Note)];
        assert_eq!(judged("a/Cargo.toml", package, &with(feature)), note);
    }

    #[test]
    fn a_test_file_of_the_same_change_ran_nowhere_before() {
        let old = "[package]\nname = \"a\"\n";
        let new = "[package]\nname = \"a\"\n[[test]]\nname = \"ui\"\nharness = false\n";
        let files = [("Cargo.toml", new), ("tests/ui.rs", "#[test]\nfn a() {}\n")];
        let changes = vec![edit("Cargo.toml", old, new), whole("tests/ui.rs")];
        assert_eq!(judge(changes, &files).len(), 0);
    }

    #[test]
    fn lints_of_a_crate() {
        let lints = |line: &str| format!("[lints.clippy]\nunwrap_used = {line}\n");
        let deny = lints("\"deny\"");
        let found = |new: &str| judged("a/Cargo.toml", &deny, new);
        for off in [
            "\"allow\"",
            "'allow'",
            "{ level = \"allow\", priority = 1 }",
        ] {
            let want = [("silenced-lint", 2, Level::Block)];
            assert_eq!(found(&lints(off)), want, "{off}");
        }
        assert_eq!(
            found(&lints("\"warn\"")),
            [("silenced-lint", 2, Level::Note)]
        );
        assert_eq!(found(&lints("\"forbid\"")), []);
        assert_eq!(found(&lints("\"allow\" # the parser needs it")), []);
        assert_eq!(
            found("[lints.clippy]\n"),
            [("silenced-lint", 0, Level::Block)]
        );
        assert_eq!(found("[lints]\nworkspace = true\n"), []);
        assert_eq!(
            judged("a/Cargo.toml", &lints("\"warn\""), "[package]\n"),
            []
        );
    }

    #[test]
    fn dependencies_are_new_only_once() {
        let old = "[dependencies]\nserde = \"1\"\n";
        let found = |new: &str| judged("a/Cargo.toml", old, new);
        assert_eq!(found("[dependencies]\nserde = \"1.2\"\n"), []);
        let note = [("new-dependency", 3, Level::Note)];
        assert_eq!(found(&format!("{old}rand = \"1\"\n")), note);
        let any = [("loose-version", 2, Level::Block)];
        assert_eq!(found("[dependencies]\nserde = '*'\n"), any);
        assert_eq!(
            found("[dependencies]\nserde = \"*\" # rustsure: ok our own mirror\n"),
            []
        );
    }

    #[test]
    fn flags_that_silence_the_compiler() {
        let old = "[build]\nrustflags = [\"-Dwarnings\"]\n";
        let found = |new: &str| {
            let found = judged(".cargo/config.toml", old, new);
            found.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>()
        };
        for (new, line) in [
            ("[build]\nrustflags = [\"-Awarnings\"]\n", 2),
            ("[build]\nrustflags = \"-C debuginfo=0 -A dead_code\"\n", 2),
            (
                "[target.'cfg(all())']\nrustflags = [\n    \"--cap-lints\",\n    \"allow\",\n]\n",
                2,
            ),
            (
                "[target.x86_64-pc-windows-msvc]\nrustflags = [\"-Aclippy::all\"]\n",
                2,
            ),
            ("[env]\nRUSTFLAGS = { value = \"--allow=warnings\" }\n", 2),
            ("[alias]\nlint = \"clippy -- -A warnings\"\n", 2),
        ] {
            assert_eq!(found(new), [("silenced-lint", line)], "{new}");
        }
        for fine in [
            "[build]\nrustflags = [\"-Dwarnings\", \"-Ctarget-cpu=native\"]\n",
            "[build]\nrustflags = [\"-Alinker_messages\"] # lld is noisy on Windows\n",
            "[target.thumbv7em-none-eabi]\nrunner = \"probe -A x\"\n",
            "[target.a]\nrustflags = [\"-C\", \"link-arg=-Aallow\"]\n",
        ] {
            assert_eq!(found(fine), [], "{fine}");
        }
        // It was there before.
        let new = "[build]\nrustflags = [\"-Awarnings\", \"-Cdebuginfo=0\"]\n";
        let was = "[build]\nrustflags = [\"-Awarnings\"]\n";
        assert_eq!(judged(".cargo/config.toml", was, new), []);
    }

    #[test]
    fn limits_of_clippy_do_not_go_up() {
        let found = |new: &str| judged("clippy.toml", "too-many-lines-threshold = 100\n", new);
        let up = [("silenced-lint", 1, Level::Block)];
        assert_eq!(found("too-many-lines-threshold = 1_000\n"), up);
        for fine in [
            "too-many-lines-threshold = 50\n",
            "too-many-lines-threshold = 120 # the big match\n",
            "allow-unwrap-in-tests = true\ntoo-many-lines-threshold = 100\n",
        ] {
            assert_eq!(found(fine), [], "{fine}");
        }
    }

    #[test]
    fn reads_values_over_many_lines() {
        let text = "[a.b] # c\n# why\n# not\nx = [\n  \"1 # 2\", # one\n  \"3\",\n]\n\"y\" = 'z'\n";
        let found = entries(text);
        assert_eq!(found.len(), 2);
        let x = &found[0];
        assert_eq!((x.section.as_str(), x.first, x.last), ("a.b", 3, 6));
        assert_eq!(x.value, "[\"1 # 2\",\"3\",]");
        assert!(
            x.comment.contains("one") && x.above.contains("why  not"),
            "{x:?}"
        );
        assert_eq!(
            (found[1].key.as_str(), found[1].value.as_str()),
            ("y", "'z'")
        );
    }
}
