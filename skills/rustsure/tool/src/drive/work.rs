//! Looks at what the agent has built, for what the check cannot see: a file that is
//! never compiled, a project next to the project, and new code that no test reaches.

use crate::git::{self, Change, Diff};
use crate::json::Json;
use crate::lex::{self, Line};
use crate::{api, best};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::Path;

/// Longer than this does not fit well into the context of a small model.
const MOST_BYTES: usize = 12_000;

/// Folders with Rust files that are often left out of the build on purpose, for example
/// code that must not compile. Cargo finds the real tests in `tests/` by itself.
const NOT_BUILT: [&str; 7] = [
    "tests",
    "fixtures",
    "testdata",
    "ui",
    "templates",
    "fuzz",
    "examples",
];

struct File {
    /// From the project folder, with `/`.
    path: String,
    text: String,
    lines: Vec<Line>,
    functions: Vec<Function>,
    is_test: bool,
}

struct Function {
    name: String,
    /// Positions of its lines, with the attributes above it.
    lines: Range<usize>,
    is_test: bool,
    /// In `impl Display for X`: other code calls it, under no name that can be found.
    of_trait: bool,
}

pub struct Work {
    files: Vec<File>,
    /// The changed functions outside of tests: the file and the function.
    changed: Vec<(usize, usize)>,
    /// These of them that no test reaches.
    untested: Vec<(usize, usize)>,
    programs: Vec<String>,
}

/// Every function as it was before the agent came, so that it has to answer only for its own.
pub fn functions_of(files: &best::Files) -> HashSet<String> {
    let mut known = HashSet::new();
    for (path, content) in files {
        if let (true, best::Content::Kept(text)) = (is_rust(path), content) {
            let file = File::new(path, String::from_utf8_lossy(text).into_owned());
            known.extend(file.functions.iter().map(|f| file.code(&f.lines)));
        }
    }
    known
}

fn is_rust(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "rs")
}

fn with_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
}

impl File {
    fn new(path: &Path, text: String) -> File {
        let path = with_slashes(path);
        let is_test = path.split('/').any(|part| {
            let name = part.trim_end_matches(".rs");
            matches!(name, "test" | "tests" | "benches" | "examples" | "build")
                || name.ends_with("_test")
                || name.ends_with("_tests")
        });
        let lines = lex::scan(&text);
        File {
            functions: functions(&lines, is_test),
            path,
            text,
            lines,
            is_test,
        }
    }

    fn code(&self, lines: &Range<usize>) -> String {
        let text = self.text.lines().skip(lines.start).take(lines.len());
        text.map(|line| format!("{line}\n")).collect()
    }

    /// All of it, without the tests.
    fn code_without_tests(&self) -> String {
        let lines = self.text.lines().zip(&self.lines);
        lines
            .filter(|(_, line)| !line.in_test)
            .map(|(text, _)| format!("{text}\n"))
            .collect()
    }
}

/// Finds the functions by their braces. What stands before a `{` says what it opens.
fn functions(lines: &[Line], in_test_file: bool) -> Vec<Function> {
    let mut found: Vec<Function> = Vec::new();
    // What the open braces belong to: a function, the block of a trait, or something else.
    let mut open: Vec<(Option<usize>, bool)> = Vec::new();
    let (mut head, mut start, mut brackets) = (String::new(), 0, 0usize);
    for (i, line) in lines.iter().enumerate() {
        for c in line.code.chars() {
            match c {
                '{' => {
                    let name = function_name(&head);
                    let of_trait = open.last().is_some_and(|(_, of_trait)| *of_trait);
                    let mut parts = head.split_whitespace();
                    let is_trait = name.is_none()
                        && words(&head).any(|word| word == "impl")
                        && parts.any(|word| word == "for");
                    open.push((name.as_ref().map(|_| found.len()), is_trait));
                    if let Some(name) = name {
                        found.push(Function {
                            name,
                            lines: start..i + 1,
                            is_test: in_test_file || line.in_test,
                            of_trait,
                        });
                    }
                }
                '}' => {
                    if let Some((Some(function), _)) = open.pop() {
                        found[function].lines.end = i + 1;
                    }
                }
                '(' | '[' => brackets += 1,
                ')' | ']' => brackets = brackets.saturating_sub(1),
                _ => {}
            }
            // The `;` in `[u8; 4]` ends nothing.
            if matches!(c, '{' | '}') || c == ';' && brackets == 0 {
                (head, brackets) = (String::new(), 0);
            } else if !head.is_empty() || !c.is_whitespace() {
                if head.is_empty() {
                    start = i;
                }
                head.push(c);
            }
        }
        if !head.is_empty() {
            head.push(' ');
        }
    }
    found
}

/// The name after `fn`. A type such as `fn(u8) -> u8` has none.
fn function_name(head: &str) -> Option<String> {
    let mut parts = head.split_whitespace().skip_while(|word| *word != "fn");
    let name = parts.nth(1)?;
    let end = name.find(|c: char| !c.is_alphanumeric() && c != '_');
    let name = &name[..end.unwrap_or(name.len())];
    (!name.is_empty()).then(|| name.to_string())
}

fn touches(change: &Change, lines: &Range<usize>) -> bool {
    let numbers = lines.start + 1..=lines.end;
    let removed = |hunk: &git::Hunk| hunk.new.is_empty() && numbers.contains(&hunk.new.start);
    numbers.clone().any(|n| change.touches(n)) || change.hunks.iter().any(removed)
}

impl Work {
    /// `known`: the functions that were there before, see `functions_of`.
    pub fn read(root: &Path, diff: &Diff, known: &HashSet<String>) -> Result<Work, String> {
        let mut files = Vec::new();
        git::walk(root, &mut |path| {
            if is_rust(path) {
                let text = std::fs::read(path).unwrap_or_default();
                let text = String::from_utf8_lossy(&text).into_owned();
                files.push(File::new(path.strip_prefix(root).unwrap_or(path), text));
            }
        });
        let mut changed = Vec::new();
        for change in &diff.changes {
            let path = with_slashes(&change.path);
            let Some(at) = files.iter().position(|file| file.path == path) else {
                continue;
            };
            for (i, function) in files[at].functions.iter().enumerate() {
                let new = touches(change, &function.lines)
                    && !known.contains(&files[at].code(&function.lines));
                if new && !function.is_test {
                    changed.push((at, i));
                }
            }
        }
        let meta = api::metadata(root, &["--no-deps"])?;
        let programs = targets(&meta, "bin").map(|(name, _)| name).collect();
        Ok(Work::judge(files, changed, programs))
    }

    fn judge(files: Vec<File>, changed: Vec<(usize, usize)>, programs: Vec<String>) -> Work {
        let mut work = Work {
            files,
            changed,
            untested: Vec::new(),
            programs,
        };
        let tested = work.tested();
        let untested = work.changed.iter().filter(|(file, i)| {
            let function = &work.files[*file].functions[*i];
            !function.of_trait && !tested.contains(function.name.as_str())
        });
        work.untested = untested.copied().collect();
        // Few tests start a program as a whole. That is fine if its parts are tested.
        if !work.nothing_is_tested() {
            let files = &work.files;
            let is_main = |(file, i): &(usize, usize)| files[*file].functions[*i].name == "main";
            work.untested.retain(|place| !is_main(place));
        }
        work
    }

    /// The names that tests use, the names that these functions use, and so on. Two
    /// functions of the same name count as one, so this finds too many rather than too few.
    fn tested(&self) -> HashSet<&str> {
        let mut by_name: HashMap<&str, Vec<(&File, &Function)>> = HashMap::new();
        let mut open: Vec<&str> = Vec::new();
        for file in &self.files {
            for function in &file.functions {
                let all = by_name.entry(&function.name).or_default();
                all.push((file, function));
                if function.of_trait {
                    open.push(&function.name);
                }
            }
            let mut example = false;
            for (line, text) in file.lines.iter().zip(file.text.lines()) {
                let comment = line.comment.trim_start_matches(['/', '!']).trim_start();
                let fence = comment.starts_with("```");
                example ^= fence;
                let is_test = file.is_test || line.in_test;
                // `#[serde(default = "port")]` also calls a function.
                if is_test || text.trim_start().starts_with("#[") {
                    open.extend(words(text));
                } else if example && !fence {
                    open.extend(words(&line.comment));
                }
                let starts_program = ["CARGO_BIN_EXE", "cargo_bin", "trycmd"];
                if is_test && starts_program.iter().any(|sign| text.contains(sign)) {
                    open.push("main");
                }
            }
        }
        let mut tested = HashSet::new();
        while let Some(name) = open.pop() {
            if !tested.insert(name) {
                continue;
            }
            for (file, function) in by_name.get(name).into_iter().flatten() {
                for line in &file.lines[function.lines.clone()] {
                    open.extend(words(&line.code));
                }
            }
        }
        tested
    }

    /// Is there new code, and all of it without a test?
    pub fn nothing_is_tested(&self) -> bool {
        !self.untested.is_empty() && self.untested.len() == self.changed.len()
    }

    /// "- `double` in src/lib.rs", or nothing.
    pub fn untested(&self) -> String {
        let line = |(file, i): &(usize, usize)| {
            let file = &self.files[*file];
            format!("- `{}` in {}\n", file.functions[*i].name, file.path)
        };
        self.untested.iter().map(line).collect()
    }

    /// The names of all tests in the project.
    pub fn tests(&self) -> BTreeSet<String> {
        let mut tests = BTreeSet::new();
        for file in &self.files {
            for function in file.functions.iter().filter(|f| f.is_test) {
                let head = &file.lines[function.lines.clone()];
                let marks = head.iter().take_while(|line| !line.code.contains("fn "));
                let mut marks = marks.map(|line| line.code.trim());
                if marks.any(|m| m.starts_with("#[") && m.contains("test")) {
                    tests.insert(function.name.clone());
                }
            }
        }
        tests
    }

    /// The names of all functions outside of tests.
    pub fn functions(&self) -> BTreeSet<String> {
        let all = self.files.iter().flat_map(|file| &file.functions);
        all.filter(|f| !f.is_test).map(|f| f.name.clone()).collect()
    }

    pub fn programs(&self) -> &[String] {
        &self.programs
    }

    /// The new code, for a prompt. Small files come as a whole, and of others the changed
    /// functions, because a model that has to search often looks at the wrong place.
    pub fn code(&self, only_untested: bool) -> String {
        let places = if only_untested {
            &self.untested
        } else {
            &self.changed
        };
        let mut text = String::new();
        let mut left_out = Vec::new();
        for (at, file) in self.files.iter().enumerate() {
            let mine = places.iter().filter(|(file, _)| *file == at);
            let mine: Vec<&Function> = mine.map(|(_, i)| &file.functions[*i]).collect();
            if mine.is_empty() {
                continue;
            }
            let whole = file.code_without_tests();
            let mut parts = vec![whole];
            if only_untested || parts[0].len() > MOST_BYTES / 2 {
                parts = mine.iter().map(|f| file.code(&f.lines)).collect();
            }
            let mut shown = String::new();
            for part in parts {
                if text.len() + shown.len() + part.len() < MOST_BYTES {
                    shown += &part;
                    shown.push('\n');
                } else if !left_out.contains(&file.path) {
                    left_out.push(file.path.clone());
                }
            }
            if !shown.is_empty() {
                text += &format!("`{}`:\n```rust\n{}\n```\n\n", file.path, shown.trim_end());
            }
        }
        if !left_out.is_empty() {
            text += &format!(
                "There is more in {}. Read it there.\n\n",
                left_out.join(", ")
            );
        }
        text
    }
}

/// Every target of this kind: its name and its file.
fn targets<'a>(meta: &'a Json, kind: &'a str) -> impl Iterator<Item = (String, String)> + 'a {
    let packages = meta.get("packages").list().iter();
    let all = packages.flat_map(|package| package.get("targets").list());
    let wanted = move |target: &&Json| {
        let kinds = target.get("kind").list();
        kind.is_empty() || kinds.iter().any(|k| k.str() == kind)
    };
    all.filter(wanted).map(|target| {
        let file = target.get("src_path").str().replace('\\', "/");
        (target.get("name").str().to_string(), file)
    })
}

/// Where things are. A small model that does not know it starts a new project next to this one.
pub fn outline(root: &Path) -> String {
    const MOST: usize = 30;
    let mut files = Vec::new();
    git::walk(root, &mut |path| {
        let is_manifest = path.file_name().is_some_and(|name| name == "Cargo.toml");
        if is_rust(path) || is_manifest {
            files.push(with_slashes(path.strip_prefix(root).unwrap_or(path)));
        }
    });
    if files.len() > MOST {
        files.retain(|file| file.ends_with("Cargo.toml"));
        files.truncate(MOST);
    }
    format!(
        "This folder is a Rust project already, so do not make a new one. It has `{}`.",
        files.join("`, `")
    )
}

/// New files that cargo does not know. The check passes, because it never saw them.
pub fn not_compiled(root: &Path, diff: &Diff) -> Result<Vec<String>, String> {
    let left_out = |path: &str| path.split('/').any(|part| NOT_BUILT.contains(&part));
    let new = diff.changes.iter().filter(|change| change.is_new);
    let new = new.map(|change| with_slashes(&change.path));
    let new = new.filter(|path| !left_out(path) && root.join(path).is_file());
    let is_manifest = |path: &String| path == "Cargo.toml" || path.ends_with("/Cargo.toml");
    let (manifests, files): (Vec<String>, Vec<String>) = new
        .filter(|path| is_manifest(path) || path.ends_with(".rs"))
        .partition(is_manifest);
    if manifests.is_empty() && files.is_empty() {
        return Ok(Vec::new());
    }

    let meta = api::metadata(root, &["--no-deps"])?;
    let place = |path: &str| with_slashes(&root.join(path));
    let packages = meta.get("packages").list().iter();
    let known: Vec<String> = packages
        .map(|package| package.get("manifest_path").str().replace('\\', "/"))
        .collect();
    let mut problems = Vec::new();
    let mut others = Vec::new();
    for path in manifests.iter().filter(|path| *path != "Cargo.toml") {
        if !known.contains(&place(path)) {
            let folder = path.trim_end_matches("Cargo.toml");
            problems.push(format!("{path}  is a project of its own, so nothing in `{folder}` was checked. Move the code into the project that was here before, and delete `{folder}`"));
            others.push(folder);
        }
    }

    let targets: Vec<String> = targets(&meta, "").map(|(_, file)| file).collect();
    let mut sources = Vec::new();
    git::walk(root, &mut |path| {
        if is_rust(path) {
            sources.push(std::fs::read_to_string(path).unwrap_or_default());
        }
    });
    for path in &files {
        let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
        let folder = folder.rsplit('/').next().unwrap_or("");
        let name = match file {
            "mod.rs" => folder,
            _ => file.trim_end_matches(".rs"),
        };
        let named = |source: &String| {
            let mut words = words(source);
            // `mod name;`, or `#[path = "name.rs"]` and `include!("name.rs")`
            while let Some(word) = words.next() {
                if word == "mod" && words.next() == Some(name) {
                    return true;
                }
            }
            source.contains(&format!("{file}\"")) || source.contains(&format!("mod r#{name};"))
        };
        let in_other = others.iter().any(|folder| path.starts_with(*folder));
        if !in_other && !targets.contains(&place(path)) && !sources.iter().any(named) {
            problems.push(format!("{path}  is never compiled, because no file says `mod {name};`, so nothing in it was checked. Add that line, or move the code to where it belongs"));
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything in these files is new. What of it has no test?
    fn untested(files: &[(&str, &str)]) -> (Vec<String>, bool) {
        let file = |(path, text): &(&str, &str)| File::new(Path::new(path), (*text).into());
        let files: Vec<File> = files.iter().map(file).collect();
        let mut changed = Vec::new();
        for (at, file) in files.iter().enumerate() {
            let all = file.functions.iter().enumerate();
            changed.extend(all.filter(|(_, f)| !f.is_test).map(|(i, _)| (at, i)));
        }
        let work = Work::judge(files, changed, Vec::new());
        let names = work.untested.iter();
        let names = names.map(|(file, i)| work.files[*file].functions[*i].name.clone());
        (names.collect(), work.nothing_is_tested())
    }

    #[test]
    fn finds_functions_with_their_attributes() {
        let text = "use a::b;\n\n#[inline]\npub fn a(x: [u8; 4], f: fn(u8) -> u8) -> u8\nwhere\n    u8: Copy,\n{\n    if true { 1 } else { 2 }\n}\nstruct S { x: u8 }\nimpl std::fmt::Display for S {\n    fn fmt(&self) {}\n}\nimpl S {\n    async fn go<T: Fn(u8)>(&self) {\n        fn inner() {}\n    }\n}\n";
        let file = File::new(Path::new("src/a.rs"), text.into());
        let found = file.functions.iter();
        let found: Vec<_> = found
            .map(|f| (f.name.as_str(), f.lines.clone(), f.of_trait))
            .collect();
        let expected = [
            ("a", 2..9, false),
            ("fmt", 11..12, true),
            ("go", 14..17, false),
            ("inner", 15..16, false),
        ];
        assert_eq!(found, expected);
        assert!(file.code(&found[0].1).starts_with("#[inline]\npub fn a("));
    }

    #[test]
    fn a_test_reaches_what_it_calls_and_so_on() {
        let lib = "pub fn a() { b(); }\nfn b() {}\nfn c() {}\nimpl Drop for X { fn drop(&mut self) { d(); } }\nfn d() {}\n";
        let test = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() { super::a(); }\n}\n";
        let both = format!("{lib}{test}");
        assert_eq!(
            untested(&[("src/lib.rs", &both)]),
            (vec!["c".into()], false)
        );
        // Tests in a folder of their own, and in the documentation.
        let outside = ("tests/t.rs", "#[test]\nfn t() { demo::a(); }\n");
        assert_eq!(untested(&[("src/lib.rs", lib), outside]).0, ["c"]);
        let documented = format!("/// ```\n/// demo::c();\n/// ```\n{lib}");
        assert_eq!(untested(&[("src/lib.rs", &documented)]).0, ["a", "b"]);
    }

    #[test]
    fn a_program_is_tested_by_starting_it() {
        let main = ("src/main.rs", "fn main() { go(); }\nfn go() {}\n");
        assert_eq!(untested(&[main]), (vec!["main".into(), "go".into()], true));
        let start = "#[test]\nfn t() { Command::new(env!(\"CARGO_BIN_EXE_demo\")); }\n";
        assert_eq!(untested(&[main, ("tests/t.rs", start)]), (vec![], false));
        let part = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() { super::go(); }\n}\n";
        let both = format!("{}{part}", main.1);
        assert_eq!(untested(&[("src/main.rs", &both)]), (vec![], false));
    }

    #[test]
    fn names_in_attributes_count_as_used() {
        let text = "#[derive(Deserialize)]\nstruct A {\n    #[serde(default = \"port\")]\n    port: u16,\n}\nfn port() -> u16 { 80 }\n";
        assert_eq!(untested(&[("src/lib.rs", text)]).0, [""; 0]);
    }
}
