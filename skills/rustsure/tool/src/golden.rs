//! Turns what an original program answered into Rust tests, without any AI.
//!
//! `price(2.5) => "2.50"` is known from the original, and `pub fn price(x: f64) ->
//! String` stands in the port. Together they are a test. The signature decides how
//! a value is written. What does not fit into the Rust types is left out, and the
//! report says so.

mod source;
mod values;

use crate::api;
use crate::json::Json;
use source::{has_word, Kind, Source};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use values::Values;

const FILE: &str = "tests/original_behaviour.rs";
/// What was written the last time, to see what the user has changed since.
const COPY: &str = "target/rustsure/original_behaviour.rs";
const FIRST_LINE: &str = "//! What the original program really answers, written down by rustsure.";
/// More calls than this per function only repeat what is known.
const MOST_CALLS: usize = 40;
const LONGEST_CALL: usize = 1000;

pub const NO_FUNCTION: &str = "the library has no public function of this name";

/// One call of the original, and what came of it.
pub struct Case {
    pub name: String,
    args: Vec<Json>,
    /// The same with the default values, if the original has some.
    all: Vec<Json>,
    answer: Answer,
    prints: bool,
}

enum Answer {
    Value(Json),
    Error(String),
    /// It never ended, for example.
    Nothing(String),
    /// Another answer when it is called again. That is true for the whole function.
    Changes,
}

/// Reads the lines that the recorder has written.
pub fn read(text: &str) -> Vec<Case> {
    let case = |line: &str| {
        let line = Json::parse(line)?;
        let answer = match (line.get("error"), line.get("nothing"), line.get("changes")) {
            (Json::Str(error), _, _) => Answer::Error(error.clone()),
            (_, Json::Str(why), _) => Answer::Nothing(why.clone()),
            (_, _, Json::Str(_)) => Answer::Changes,
            _ => Answer::Value(line.get("answer").clone()),
        };
        Some(Case {
            name: snake(line.get("name").str()),
            args: line.get("args").list().to_vec(),
            all: line.get("all").list().to_vec(),
            answer,
            prints: line.get("prints").is_true(),
        })
    };
    text.lines().filter_map(case).collect()
}

/// The tests that were written.
#[derive(Default)]
pub struct Tests {
    pub file: PathBuf,
    /// 0 if there is no test yet, and then there is no file.
    pub calls: usize,
    /// Functions of the original for which no test could be written.
    pub missing: Vec<String>,
    /// What is not compared, and why. One line each.
    pub notes: Vec<String>,
}

/// Writes the tests into the package that has these functions. With `keep`, calls that
/// the user has deleted from the file stay out.
pub fn write(root: &Path, cases: &[Case], keep: bool) -> Result<Tests, String> {
    let meta = api::metadata(root, &["--no-deps"])?;
    let packages = meta.get("packages").list().iter();
    let libs: Vec<(PathBuf, String, Source)> = packages.filter_map(library).collect();
    if libs.is_empty() {
        return Ok(Tests {
            notes: vec![no_library(&meta)],
            ..Tests::default()
        });
    }
    let drafts = libs
        .iter()
        .map(|(folder, krate, source)| (folder, Draft::new(source, krate, cases)));
    let Some((folder, mut draft)) = drafts.max_by_key(|(_, draft)| draft.count()) else {
        return Ok(Tests::default());
    };

    let file = folder.join(FILE);
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let mut edits = Edits::default();
    if !old.is_empty() && !old.starts_with(FIRST_LINE) {
        let note = format!("{FILE} is a file of your own, so it stays as it is. Give it another name to get these tests");
        return Ok(Tests {
            notes: vec![note],
            ..Tests::default()
        });
    }
    let copy = root.join(COPY);
    if let (true, Ok(before)) = (keep && !old.is_empty(), std::fs::read_to_string(&copy)) {
        edits = draft.keep_edits(root, &before, &old)?;
    }
    let save = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap_or(root))
            .and_then(|()| std::fs::write(path, text))
            .map_err(|e| format!("could not write {}: {e}", path.display()))
    };
    // What does not compile is taken out, a few lines at a time. If the port itself does
    // not compile yet, the errors are in other files, and the tests stay.
    for _ in 0..12 {
        if draft.count() == 0 {
            break;
        }
        save(&file, &draft.text())?;
        let errors = compile_errors(folder);
        if errors.is_empty() || !draft.leave_out(&errors) {
            break;
        }
    }
    if draft.count() == 0 {
        if !old.is_empty() || file.is_file() {
            std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        return Ok(draft.report(PathBuf::new()));
    }
    let shown = file.strip_prefix(root).unwrap_or(&file).display();
    let mut tests = draft.report(shown.to_string().replace('\\', "/").into());
    for note in &mut tests.notes {
        let name = note
            .strip_suffix(NO_FUNCTION)
            .unwrap_or("")
            .trim_end_matches(": ");
        let other = libs
            .iter()
            .find(|(_, _, source)| source.function(name).is_some());
        if let Some((_, krate, _)) = other {
            *note = format!(
                "{name}: it is in the package `{krate}`, and only one package gets tests. For that one, take \
                 the calls of the others out of the script"
            );
        }
    }
    tests.notes.extend(edits.notes);
    // Next time, a call that is in the copy and not in the file is one that the user deleted.
    for (name, lines) in edits.deleted {
        if let Some(group) = draft.groups.get_mut(name.as_str()) {
            group.lines.extend(lines);
        }
    }
    save(&copy, &draft.text())?;
    Ok(tests)
}

/// The folder, the name and the code of a package that a test can call.
fn library(package: &Json) -> Option<(PathBuf, String, Source)> {
    let kinds = |target: &&Json| {
        let kinds = target.get("kind").list();
        kinds.iter().any(|k| ["lib", "rlib"].contains(&k.str()))
    };
    let lib = package.get("targets").list().iter().find(kinds)?;
    let manifest = Path::new(package.get("manifest_path").str());
    Some((
        manifest.parent()?.to_path_buf(),
        lib.get("name").str().replace('-', "_"),
        Source::read(Path::new(lib.get("src_path").str())),
    ))
}

fn no_library(meta: &Json) -> String {
    let targets = meta.get("packages").list().iter();
    let mut kinds = targets
        .flat_map(|p| p.get("targets").list())
        .flat_map(|t| t.get("kind").list());
    if kinds.any(|k| k.str() == "cdylib") {
        return "a test cannot call a `cdylib`. Write `crate-type = [\"cdylib\", \"rlib\"]` in Cargo.toml".into();
    }
    "a test can only call a library, and this package has only a program. Put the functions into src/lib.rs, \
     and call them from src/main.rs"
        .into()
}

/// The lines of the test file that do not compile, and what the compiler says.
fn compile_errors(folder: &Path) -> Vec<(usize, String)> {
    let out = Command::new("cargo")
        .args([
            "check",
            "-q",
            "--message-format=short",
            "--test",
            "original_behaviour",
        ])
        .current_dir(folder)
        .stdin(Stdio::null())
        .output();
    let text = out.map(|out| String::from_utf8_lossy(&out.stderr).into_owned());
    text.unwrap_or_default()
        .lines()
        .filter_map(error_line)
        .collect()
}

/// `tests/original_behaviour.rs:12:5: error[E0308]: mismatched types: expected ...`
fn error_line(line: &str) -> Option<(usize, String)> {
    let (_, rest) = line.split_once("original_behaviour.rs:")?;
    let (at, message) = rest.split_once(": error")?;
    let message = message.split_once(": ")?.1.trim();
    Some((at.split(':').next()?.parse().ok()?, message.to_string()))
}

/// The tests of one function, and why some of its calls have none.
#[derive(Default)]
struct Group {
    lines: Vec<String>,
    left_out: BTreeMap<String, usize>,
    prints: bool,
}

/// The test file before it is written.
struct Draft<'a> {
    source: &'a Source,
    krate: &'a str,
    groups: BTreeMap<&'a str, Group>,
    /// Fields of an answer that the port does not have.
    lost: BTreeSet<String>,
}

impl<'a> Draft<'a> {
    fn new(source: &'a Source, krate: &'a str, cases: &'a [Case]) -> Draft<'a> {
        let mut groups: BTreeMap<&str, Group> = BTreeMap::new();
        let changes = |name: &str| {
            let mut same = cases.iter().filter(|c| c.name == name);
            same.any(|c| matches!(c.answer, Answer::Changes))
        };
        let changing: BTreeSet<&str> = cases
            .iter()
            .map(|c| &*c.name)
            .filter(|n| changes(n))
            .collect();
        let values = Values {
            source,
            lost: BTreeSet::new().into(),
        };
        for case in cases {
            let group = groups.entry(&case.name).or_default();
            group.prints |= case.prints;
            if changing.contains(&*case.name) {
                group.skip("it answers differently when it is called again");
                continue;
            }
            match values.call(case) {
                Ok(line) if line.len() > LONGEST_CALL => group.skip("too long for a test"),
                Ok(line) if group.lines.contains(&line) || group.lines.len() == MOST_CALLS => {}
                Ok(line) => group.lines.push(line),
                Err(why) => group.skip(&why),
            }
        }
        Draft {
            source,
            krate,
            groups,
            lost: values.lost.into_inner(),
        }
    }

    fn count(&self) -> usize {
        self.groups.values().map(|group| group.lines.len()).sum()
    }

    fn text(&self) -> String {
        let mut text = format!("{FIRST_LINE}\n{HEAD}\n");
        let mut code = String::new();
        for (name, group) in self
            .groups
            .iter()
            .filter(|(_, group)| !group.lines.is_empty())
        {
            let known = self.source.function(name);
            text += &format!(
                "use {}::{};\n",
                self.krate,
                known.map_or(*name, |f| &f.path)
            );
            code += &format!(
                "\n#[test]\nfn {name}_like_the_original() {{\n    let mut wrong = Vec::new();\n{}    assert!(wrong.is_empty(), \"{{}} of {} calls differ\\n{{}}\", wrong.len(), wrong.join(\"\\n\"));\n}}\n",
                group.lines.concat(),
                group.lines.len()
            );
        }
        for (name, ty) in &self.source.types {
            if !matches!(ty.kind, Kind::Alias(_)) && has_word(&code, name) {
                text += &format!("use {}::{};\n", self.krate, ty.path);
            }
        }
        text + HELPERS + &code
    }

    /// Takes the calls out that are in these lines. False if there is none in them.
    fn leave_out(&mut self, errors: &[(usize, String)]) -> bool {
        let before = self.count();
        let text = self.text();
        let lines: Vec<&str> = text.lines().collect();
        for (number, message) in errors {
            let line = lines.get(number - 1).unwrap_or(&"");
            let used = line
                .strip_prefix("use ")
                .map(|path| path.trim_end_matches(';'));
            let used = used.and_then(|path| path.rsplit("::").next());
            for (name, group) in &mut self.groups {
                let function = self.source.function(name).map(|f| f.path.as_str());
                let function = function.and_then(|path| path.rsplit("::").next());
                let wrong = |call: &str| {
                    call.trim_end() == *line
                        || used.is_some_and(|used| function == Some(used) || has_word(call, used))
                };
                let (out, kept) = std::mem::take(&mut group.lines)
                    .into_iter()
                    .partition(|call| wrong(call));
                group.lines = kept;
                for _ in 0..Vec::len(&out) {
                    group.skip(&format!("the test would not compile ({message})"));
                }
            }
        }
        self.count() < before
    }

    /// The user may delete a call that can never happen: it stays out, and comes back as a
    /// list. What the user has written into the file is put aside.
    fn keep_edits(&mut self, root: &Path, before: &str, now: &str) -> Result<Edits, String> {
        let lines = |text: &str| -> BTreeSet<String> {
            text.lines().map(|line| line.trim().to_string()).collect()
        };
        let (old, new) = (lines(before), lines(now));
        let mut edits = Edits::default();
        for (name, group) in &mut self.groups {
            let deleted = |call: &String| old.contains(call.trim()) && !new.contains(call.trim());
            let (out, kept) = std::mem::take(&mut group.lines)
                .into_iter()
                .partition(deleted);
            group.lines = kept;
            if !Vec::is_empty(&out) {
                edits.notes.push(format!(
                    "{name}: {} that you deleted from {FILE}",
                    counted(out.len())
                ));
                edits.deleted.push(((*name).to_string(), out));
            }
        }
        // The number of calls stands in a message, and changes by itself.
        if new
            .iter()
            .any(|line| !old.contains(line) && !line.starts_with("assert!(wrong.is_empty()"))
        {
            let aside = "target/rustsure/original_behaviour.yours.rs";
            std::fs::write(root.join(aside), now).map_err(|e| format!("{aside}: {e}"))?;
            edits.notes.push(format!(
                "what you wrote into {FILE} yourself: rustsure writes this file again every time. \
                 Your text is in {aside}. Put your own tests into another file"
            ));
        }
        Ok(edits)
    }

    fn report(&self, file: PathBuf) -> Tests {
        let (mut missing, mut notes) = (Vec::new(), Vec::new());
        for (name, group) in &self.groups {
            let all = group.lines.is_empty();
            if all {
                missing.push((*name).to_string());
            }
            for (why, count) in &group.left_out {
                let which = if all && group.left_out.len() == 1 {
                    String::new()
                } else {
                    let total = group.lines.len() + group.left_out.values().sum::<usize>();
                    format!("{count} of {}, ", counted(total))
                };
                notes.push(format!("{name}: {which}{why}"));
            }
            if group.prints {
                notes.push(format!("{name}: what it prints"));
            }
            if self.source.twice.contains(*name) {
                let path = self.source.function(name).map_or("", |f| &f.path);
                notes.push(format!("{name}: there are two functions of this name in the port, and only `{path}` is compared"));
            }
        }
        notes.extend(self.lost.iter().cloned());
        Tests {
            file,
            calls: self.count(),
            missing,
            notes,
        }
    }
}

/// What the user has changed in the file.
#[derive(Default)]
struct Edits {
    deleted: Vec<(String, Vec<String>)>,
    notes: Vec<String>,
}

impl Group {
    fn skip(&mut self, why: &str) {
        *self.left_out.entry(why.into()).or_default() += 1;
    }
}

fn counted(calls: usize) -> String {
    format!("{calls} call{}", if calls == 1 { "" } else { "s" })
}

const HEAD: &str =
    "//! If a test fails, change the port, not the test. Only a call that can never happen may be
//! deleted. `rustsure original` and `rustsure drive` write this file.
#![cfg_attr(rustfmt, rustfmt_skip)]
#![allow(warnings, clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)] // rustsure: ok this file is generated
";

const HELPERS: &str = r##"
/// Compares one call with the answer of the original, and goes on in any case.
fn rustsure_compare<T: std::fmt::Debug + PartialEq>(
    wrong: &mut Vec<String>,
    call: &str,
    port: impl FnOnce() -> T,
    original: T,
    tolerance: f64,
) {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(port)) {
        Ok(port) if port == original || rustsure_near(&port, &original, tolerance) => {}
        Ok(port) => wrong.push(format!("{call} gives {port:?}, the original gives {original:?}")),
        Err(_) => wrong.push(format!("{call} panics, the original gives {original:?}")),
    }
}

/// Are the texts equal, and the decimal numbers in them almost equal?
fn rustsure_near<T: std::fmt::Debug>(port: &T, original: &T, tolerance: f64) -> bool {
    let (port, original) = (format!("{port:?}"), format!("{original:?}"));
    let ((text, numbers), (same_text, same_numbers)) = (rustsure_decimals(&port), rustsure_decimals(&original));
    let mut pairs = numbers.iter().zip(&same_numbers);
    text == same_text && pairs.all(|(a, b)| (a - b).abs() <= b.abs() * tolerance)
}

/// Takes the decimal numbers out of a text, but not those in quotes.
fn rustsure_decimals(text: &str) -> (String, Vec<f64>) {
    let (mut rest, mut found, mut quoted) = (String::new(), Vec::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        quoted ^= c == '"';
        if quoted || !(c == '-' || c.is_ascii_digit()) {
            rest.push(c);
            if quoted && c == '\\' {
                rest.extend(chars.next());
            }
            continue;
        }
        let mut number = String::from(c);
        while let Some(c) = chars.next_if(|c| c.is_ascii_digit() || ".e-".contains(*c)) {
            number.push(c);
        }
        match number.parse() {
            Ok(decimal) if number.contains(['.', 'e']) => {
                rest.push('#');
                found.push(decimal);
            }
            _ => rest += &number,
        }
    }
    (rest, found)
}

macro_rules! same {
    ($wrong:ident, $call:expr, $original:expr) => {
        rustsure_compare(&mut $wrong, stringify!($call), || $call, $original, 0.0)
    };
}

/// For floats. The last digit may differ, because the order of a sum may.
macro_rules! near {
    ($wrong:ident, $call:expr, $original:expr) => {
        rustsure_compare(&mut $wrong, stringify!($call), || $call, $original, 1e-12)
    };
}

/// The same for `f32`, which has only 7 digits.
macro_rules! near32 {
    ($wrong:ident, $call:expr, $original:expr) => {
        rustsure_compare(&mut $wrong, stringify!($call), || $call, $original, 1e-6)
    };
}

/// For calls that end with an error in the original.
macro_rules! fails {
    ($wrong:ident, $call:expr, $error:expr) => {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| $call.is_err())) {
            Ok(true) => {}
            Ok(false) => $wrong.push(format!("{} gives no error, the original ends with {}", stringify!($call), $error)),
            Err(_) => $wrong.push(format!("{} panics, the original ends with {}", stringify!($call), $error)),
        }
    };
}
"##;

/// `totalPrice` is `total_price` in Rust, and `parseHTMLPage` is `parse_html_page`.
pub fn snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate() {
        let small = |c: Option<&char>| c.is_some_and(|c| c.is_lowercase() || c.is_ascii_digit());
        let last = i.checked_sub(1).and_then(|i| chars.get(i));
        let starts = small(last)
            || last.is_some_and(|c| c.is_uppercase())
                && chars.get(i + 1).is_some_and(|c| c.is_lowercase());
        if c.is_uppercase() && starts {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIB: &str = r#"
        use std::collections::HashMap;
        /// pub fn in_a_comment(x: i64) -> i64
        pub fn split(minutes: i64, block: i64) -> (i64, i64) { if minutes > 0 { (1, 2) } else { (3, 4) } }
        pub fn names<'a>(all: &'a [(&'a str, Option<f64>)], n: usize) -> Vec<String> { vec![] }
        pub fn total(
            items: &[Item],
        ) -> Result<f64, String> { Ok(0.0) }
        pub fn first(items: Vec<Item>) -> Option<Item> { None }
        pub fn half(x: f64) -> f64 { x / 2.0 }
        pub fn any<T: Clone>(x: T) -> T { x }
        pub fn count(words: &[&str]) -> HashMap<String, usize> { HashMap::new() }
        pub fn order(words: &[&str]) -> Vec<(String, usize)> { vec![] }
        pub fn by_id(all: BTreeMap<u32, bool>) -> HashSet<char> { HashSet::new() }
        pub fn tone(tone: Tone, text: impl AsRef<str>) -> Label { Tone::Warm }
        pub fn evens(n: i64) -> impl Iterator<Item = i64> { (0..n) }
        pub fn pad(n: i64, width: usize, fill: Option<char>) -> [u8; 2] { [1, 2] }
        pub fn secret(x: i64) -> Secret { Secret { inner: x } }
        pub fn done(x: i64) {}
        pub type Label = String;
        #[derive(Debug, Clone, PartialEq)]
        pub struct Item { pub unit_price: f64, pub note: Option<String> }
        #[derive(Debug, PartialEq)]
        pub enum Tone { Warm, IceCold }
        pub struct Secret { inner: i64 }
        impl Item { pub fn method(&self, x: i64) -> i64 { x } }
        mod tests { pub fn hidden(x: i64) -> i64 { x } }
    "#;

    fn call(line: &str) -> Result<String, String> {
        let source = Source::of(LIB, Path::new(""));
        let lost = BTreeSet::new().into();
        let values = Values {
            source: &source,
            lost,
        };
        let call = values.call(&read(line).remove(0))?;
        Ok(call.trim().to_string())
    }

    #[test]
    fn writes_values_the_way_the_signature_wants_them() {
        let same = |line: &str, wanted: &str| assert_eq!(call(line).as_deref(), Ok(wanted));
        same(
            r#"{"name":"split","args":[-7,2],"answer":[-4,1]}"#,
            "same!(wrong, split(-7, 2), (-4, 1));",
        );
        same(
            r#"{"name":"names","args":[[["é\"",null],["b",2]],1],"answer":["é\""]}"#,
            r#"same!(wrong, names(&[("é\"", None), ("b", Some(2.0))], 1), vec!["é\"".to_string()]);"#,
        );
        same(
            r#"{"name":"half","args":[{"$float":"NaN"}],"answer":{"$float":"-0"}}"#,
            "near!(wrong, half(f64::NAN), -0.0);",
        );
        same(
            r#"{"name":"total","args":[[{"$map":[["unitPrice",2]]}]],"answer":2.5}"#,
            "near!(wrong, total(&[Item { unit_price: 2.0, note: None }]).ok(), Some(2.5));",
        );
        same(
            r#"{"name":"total","args":[[]],"error":"ValueError: \"empty\""}"#,
            r#"fails!(wrong, total(&[]), "ValueError: \"empty\"");"#,
        );
        same(
            r#"{"name":"first","args":[[]],"answer":null}"#,
            "near!(wrong, first(vec![]), None);",
        );
    }

    #[test]
    fn writes_what_json_does_not_have() {
        let same = |line: &str, wanted: &str| assert_eq!(call(line).as_deref(), Ok(wanted));
        same(
            r#"{"name":"count","args":[["a"]],"answer":{"$map":[["a",1]]}}"#,
            "same!(wrong, count(&[\"a\"]), vec![(\"a\".to_string(), 1)].into_iter().collect::<std::collections::HashMap<_, _>>());",
        );
        // A list of pairs keeps the order of a dict.
        same(
            r#"{"name":"order","args":[[]],"answer":{"$map":[["b",1],["a",2]]}}"#,
            r#"same!(wrong, order(&[]), vec![("b".to_string(), 1), ("a".to_string(), 2)]);"#,
        );
        // The keys of an object are text in JavaScript, also if they are numbers.
        same(
            r#"{"name":"byId","args":[{"$map":[["7",true]]}],"answer":{"$set":["x"]}}"#,
            "same!(wrong, by_id(vec![(7, true)].into_iter().collect::<std::collections::BTreeMap<_, _>>()), \
             vec!['x'].into_iter().collect::<std::collections::HashSet<_>>());",
        );
        same(
            r#"{"name":"tone","args":["ice-cold","a"],"answer":{"$enum":"WARM","value":"warm"}}"#,
            r#"same!(wrong, tone(Tone::IceCold, "a"), "warm".to_string());"#,
        );
        same(
            r#"{"name":"evens","args":[{"$int":"3"}],"answer":[0,2]}"#,
            "same!(wrong, evens(3).collect::<Vec<_>>(), vec![0, 2]);",
        );
    }

    #[test]
    fn missing_arguments_get_their_default() {
        let python = r#"{"name":"pad","args":[4],"all":[4,8,"0"],"answer":[1,2]}"#;
        let wanted = "same!(wrong, pad(4, 8, Some('0')), [1, 2]);";
        assert_eq!(call(python).as_deref(), Ok(wanted));
        let script = r#"{"name":"pad","args":[4,8],"answer":[1,2]}"#;
        assert_eq!(
            call(script).as_deref(),
            Ok("same!(wrong, pad(4, 8, None), [1, 2]);")
        );
    }

    #[test]
    fn says_why_a_call_is_left_out() {
        for (line, why) in [
            (
                r#"{"name":"names","args":[[],-1],"answer":[]}"#,
                "does not fit into `usize`",
            ),
            (
                r#"{"name":"split","args":[7,0],"error":"division by zero"}"#,
                "no `Result`",
            ),
            (
                r#"{"name":"split","args":[99999999999999999999,1],"answer":[1,1]}"#,
                "into `i64`",
            ),
            (
                r#"{"name":"split","args":[1.5,1],"answer":[1,1]}"#,
                "into `i64`",
            ),
            (
                r#"{"name":"split","args":[1],"answer":[1,1]}"#,
                "takes 2 arguments, and this call has 1",
            ),
            (
                r#"{"name":"half","args":[{"$":"a value of type `Decimal`"}],"answer":1}"#,
                "`Decimal`",
            ),
            (
                r#"{"name":"half","args":[1],"nothing":"it did not end within 2 s"}"#,
                "did not end",
            ),
            (r#"{"name":"any","args":[1],"answer":1}"#, "generic"),
            (
                r#"{"name":"secret","args":[1],"answer":{"$map":[["inner",1]]}}"#,
                "`Secret`",
            ),
            (
                r#"{"name":"done","args":[1],"answer":null}"#,
                "returns nothing",
            ),
            (r#"{"name":"hidden","args":[1],"answer":1}"#, NO_FUNCTION),
        ] {
            assert!(call(line).is_err_and(|e| e.contains(why)), "{line}");
        }
    }

    #[test]
    fn the_report_names_what_is_not_compared() {
        let source = Source::of(LIB, Path::new(""));
        let cases = read(
            r#"{"name":"half","args":[1],"answer":0.5}
               {"name":"half","args":["x"],"answer":0.5}
               {"name":"split","args":[1,2],"answer":[1,1],"prints":true}
               {"name":"split","changes":"split(1, 2)"}
               {"name":"first","args":[[]],"answer":{"$map":[["unitPrice",1],["tax",2]]}}"#,
        );
        let tests = Draft::new(&source, "demo", &cases).report(PathBuf::new());
        assert_eq!((tests.calls, tests.missing), (2, vec!["split".to_string()]));
        let wanted = [
            "half: 1 of 2 calls, a value does not fit into `f64`",
            "split: it answers differently when it is called again",
            "split: what it prints",
            "first: `tax` in the answer, because the type `Item` has no such field",
        ];
        assert_eq!(tests.notes, wanted);
    }

    #[test]
    fn a_line_that_does_not_compile_is_taken_out_alone() {
        let source = Source::of(LIB, Path::new(""));
        let cases = read(
            r#"{"name":"half","args":[1],"answer":0.5}
               {"name":"half","args":[3],"answer":1.5}
               {"name":"split","args":[1,2],"answer":[1,1]}"#,
        );
        let mut draft = Draft::new(&source, "demo", &cases);
        let text = draft.text();
        let line = |part: &str| 1 + text.lines().position(|l| l.contains(part)).unwrap();
        let output = format!(
            "tests\\original_behaviour.rs:{}:9: error[E0308]: mismatched types\n",
            line("half(3")
        );
        let errors: Vec<_> = output.lines().filter_map(error_line).collect();
        assert!(draft.leave_out(&errors) && draft.count() == 2);
        assert!(draft.leave_out(&[(line("use demo::split"), "unresolved import".into())]));
        assert!(draft.count() == 1 && !draft.leave_out(&[(1, "in a comment".into())]));
        let notes = draft.report(PathBuf::new()).notes;
        assert_eq!(
            notes[0],
            "half: 1 of 2 calls, the test would not compile (mismatched types)"
        );
    }

    #[test]
    fn names_change_like_in_rust() {
        assert_eq!(snake("totalPrice"), "total_price");
        assert_eq!(snake("parseHTML5Page"), "parse_html5_page");
        assert_eq!(snake("toHTMLText"), "to_html_text");
        assert_eq!(snake("already_good"), "already_good");
    }
}
