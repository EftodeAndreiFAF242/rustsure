//! Turns what an original program answered into Rust tests, without any AI.
//!
//! `price(2.5) => "2.50"` is known from the original, and `pub fn price(x: f64) ->
//! String` stands in the port. Together they are a test. The signature decides how
//! a value is written. What does not fit into the Rust types is left out.

use crate::api;
use crate::json::Json;
use crate::lex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const FILE: &str = "tests/original_behaviour.rs";
const FIRST_LINE: &str = "//! What the original program really answers, written down by rustsure.";
/// More calls than this per function only repeat what is known.
const MOST_CALLS: usize = 40;
const LONGEST_CALL: usize = 400;

/// One call of the original, and its answer. An error is text.
pub struct Case {
    pub name: String,
    pub args: Vec<Json>,
    pub answer: Result<Json, String>,
}

/// Reads the lines that the recorder has written.
pub fn read(text: &str) -> Vec<Case> {
    let case = |line: &str| {
        let line = Json::parse(line)?;
        let answer = match line.get("error") {
            Json::Str(error) => Err(error.clone()),
            _ => Ok(line.get("answer").clone()),
        };
        Some(Case {
            name: snake(line.get("name").str()),
            args: line.get("args").list().to_vec(),
            answer,
        })
    };
    text.lines().filter_map(case).collect()
}

/// The tests that were written.
pub struct Tests {
    pub file: PathBuf,
    pub calls: usize,
    /// Functions of the original for which no test could be written.
    pub missing: Vec<String>,
}

/// Writes the tests into the package that has these functions. None if there is no
/// such package yet, or if the tests would not compile.
pub fn write(root: &Path, cases: &[Case]) -> Result<Option<Tests>, String> {
    let meta = api::metadata(root, &["--no-deps"])?;
    for package in meta.get("packages").list() {
        let is_lib = |target: &&Json| target.get("kind").list().iter().any(|k| k.str() == "lib");
        let Some(lib) = package.get("targets").list().iter().find(is_lib) else {
            continue;
        };
        let source = Source::read(Path::new(lib.get("src_path").str()));
        let krate = lib.get("name").str().replace('-', "_");
        let Some((text, calls, missing)) = source.tests(&krate, cases) else {
            continue;
        };
        let manifest = Path::new(package.get("manifest_path").str());
        let folder = manifest.parent().unwrap_or(root);
        let file = folder.join(FILE);
        let old = std::fs::read_to_string(&file).unwrap_or_default();
        if !old.is_empty() && !old.starts_with(FIRST_LINE) {
            return Ok(None); // somebody else's file
        }
        std::fs::create_dir_all(folder.join("tests"))
            .and_then(|()| std::fs::write(&file, text))
            .map_err(|e| format!("could not write {}: {e}", file.display()))?;
        let builds = |what: &[&str]| {
            Command::new("cargo")
                .args(["check", "-q", "--manifest-path"])
                .arg(manifest)
                .args(what)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        if !builds(&["--test", "original_behaviour"]) && builds(&["--lib"]) {
            // The port is fine, so these tests are not. That must not become its problem.
            std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            return Ok(None);
        }
        return Ok(Some(Tests {
            file: PathBuf::from(file.strip_prefix(root).unwrap_or(&file)),
            calls,
            missing,
        }));
    }
    Ok(None)
}

#[derive(Debug, PartialEq)]
struct Function {
    module: String,
    params: Vec<String>,
    returns: String,
}

struct Struct {
    fields: Vec<(String, String)>,
    /// Has `Debug` and `PartialEq`, so a test can compare it.
    comparable: bool,
}

/// The public functions and structs of a library, as far as a test can reach them.
#[derive(Default)]
struct Source {
    functions: BTreeMap<String, Function>,
    structs: BTreeMap<String, Struct>,
}

impl Source {
    fn read(lib: &Path) -> Source {
        let mut source = Source::default();
        let text = std::fs::read_to_string(lib).unwrap_or_default();
        source.add(&text, "");
        for module in outside(&text).split("pub mod ").skip(1) {
            let name: String = module.chars().take_while(|c| is_word(*c)).collect();
            for file in [format!("{name}.rs"), format!("{name}/mod.rs")] {
                if let Ok(text) = std::fs::read_to_string(lib.with_file_name(file)) {
                    source.add(&text, &format!("{name}::"));
                }
            }
        }
        source
    }

    fn add(&mut self, text: &str, module: &str) {
        for part in outside(text).split("pub fn ").skip(1) {
            if let Some((name, function)) = signature(part, module) {
                self.functions.entry(name).or_insert(function);
            }
        }
        let code = code(text);
        let mut before = "";
        for (i, part) in code.split("pub struct ").enumerate() {
            if i > 0 {
                let attributes = before.rsplit(['}', ';']).next().unwrap_or("");
                let has = |name| attributes.contains(name);
                let comparable = has("Debug") && has("PartialEq");
                if let Some((name, fields)) = fields(part) {
                    let known = Struct { fields, comparable };
                    self.structs.entry(name).or_insert(known);
                }
            }
            before = part;
        }
    }

    /// The text of the test file, the number of calls, and the functions without one.
    fn tests(&self, krate: &str, cases: &[Case]) -> Option<(String, usize, Vec<String>)> {
        let mut calls: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for case in cases {
            let lines = calls.entry(&case.name).or_default();
            let line = self.functions.get(&case.name);
            if let Some(line) = line.and_then(|function| self.call(case, function)) {
                if !lines.contains(&line) && lines.len() < MOST_CALLS && line.len() < LONGEST_CALL {
                    lines.push(line);
                }
            }
        }
        let missing = calls.iter().filter(|(_, lines)| lines.is_empty());
        let missing = missing.map(|(name, _)| (*name).to_string()).collect();
        calls.retain(|_, lines| !lines.is_empty());
        let count = calls.values().map(Vec::len).sum();
        if count == 0 {
            return None;
        }

        let mut text = format!("{FIRST_LINE}\n{HEAD}\n");
        let mut modules: Vec<&str> = calls.keys().map(|n| &*self.functions[*n].module).collect();
        modules.push(""); // structs are often in the root
        modules.sort_unstable();
        modules.dedup();
        for module in modules {
            text += &format!("use {krate}::{module}*;\n");
        }
        text += HELPERS;
        for (name, lines) in calls {
            text += &format!(
                "\n#[test]\nfn {name}_like_the_original() {{\n    let mut wrong = Vec::new();\n{}    assert!(wrong.is_empty(), \"{{}} of {} calls differ\\n{{}}\", wrong.len(), wrong.join(\"\\n\"));\n}}\n",
                lines.concat(),
                lines.len()
            );
        }
        Some((text, count, missing))
    }

    /// `same!(wrong, half(3), 1);`
    fn call(&self, case: &Case, function: &Function) -> Option<String> {
        if case.args.len() != function.params.len() {
            return None;
        }
        let args = case.args.iter().zip(&function.params);
        let args: Option<Vec<String>> = args.map(|(arg, ty)| self.literal(arg, ty)).collect();
        let call = format!("{}({})", case.name, args?.join(", "));
        let returns = function.returns.as_str();
        let fallible = inside(returns, "Result").map(|both| split(both)[0].clone());
        let (call, wanted, ty) = match (&case.answer, fallible) {
            (Err(_), Some(_)) => (format!("{call}.is_err()"), "true".into(), "bool".into()),
            // Without a Result, the port has to do something else here anyway.
            (Err(_), None) => return None,
            (Ok(answer), Some(ty)) if ty == "()" => {
                let _: &Json = answer;
                (format!("{call}.is_ok()"), "true".into(), ty)
            }
            (Ok(answer), Some(ty)) => {
                let wanted = format!("Some({})", self.literal(answer, &ty)?);
                (format!("{call}.ok()"), wanted, ty)
            }
            (Ok(answer), None) => {
                let wanted = self.literal(answer, returns)?;
                (call, wanted, returns.to_string())
            }
        };
        let hidden = |(name, known): (&String, &Struct)| has_word(&ty, name) && !known.comparable;
        if self.structs.iter().any(hidden) {
            return None;
        }
        let compare = if ty == returns && matches!(returns, "f64" | "f32") {
            "near"
        } else {
            "same"
        };
        Some(format!("    {compare}!(wrong, {call}, {wanted});\n"))
    }

    /// Writes a value the way Rust wants it for this type.
    fn literal(&self, value: &Json, ty: &str) -> Option<String> {
        let ty = ty.trim();
        if let Some(rest) = ty.strip_prefix('&') {
            let rest = match rest.strip_prefix('\'') {
                Some(named) => named.split_once(' ')?.1,
                None => rest,
            };
            return match (value, rest.trim()) {
                (_, rest) if rest.starts_with("mut ") => None,
                (Json::Str(text), "str") => Some(format!("{text:?}")),
                (_, "str") => None,
                (_, rest) => Some(format!("&{}", self.literal(value, rest)?)),
            };
        }
        if !matches!(value.get("$"), Json::Null) {
            return None; // the recorder could not write it down
        }
        if let Some(inner) = inside(ty, "Option") {
            return match value {
                Json::Null => Some("None".into()),
                _ => Some(format!("Some({})", self.literal(value, inner)?)),
            };
        }
        if let Some(inner) = inside(ty, "Vec") {
            return Some(format!("vec![{}]", self.literals(value, inner)?));
        }
        if let Some(inner) = ty.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            let (inner, size) = inner.split_once(';').unwrap_or((inner, ""));
            let fits = size.is_empty() || size.trim().parse() == Ok(value.list().len());
            return fits.then_some(format!("[{}]", self.literals(value, inner)?));
        }
        if let Some(inner) = ty.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            let (types, values) = (split(inner), value.list());
            if types.len() != values.len() || types.len() < 2 {
                return None;
            }
            let parts = values.iter().zip(&types);
            let parts: Option<Vec<String>> = parts.map(|(v, t)| self.literal(v, t)).collect();
            return Some(format!("({})", parts?.join(", ")));
        }
        for map in ["HashMap", "BTreeMap"] {
            if let (Some(inner), Json::Obj(entries)) = (inside(ty, map), value) {
                let types = split(inner);
                let entries = entries.iter().map(|(key, value)| {
                    let key = self.literal(&Json::Str(key.clone()), types.first()?)?;
                    Some(format!("({key}, {})", self.literal(value, types.get(1)?)?))
                });
                let entries: Option<Vec<String>> = entries.collect();
                let all = entries?.join(", ");
                return Some(format!(
                    "[{all}].into_iter().collect::<std::collections::{map}<_, _>>()"
                ));
            }
        }
        if inside(ty, "Cow").is_some() {
            return Some(format!("{}.into()", self.literal(value, "&str")?));
        }
        match (value, ty) {
            (Json::Bool(yes), "bool") => Some(yes.to_string()),
            (Json::Str(text), "String") => Some(format!("{text:?}.to_string()")),
            (Json::Str(text), "char") => {
                let mut chars = text.chars();
                let one = chars.next().filter(|_| chars.next().is_none())?;
                Some(format!("{one:?}"))
            }
            (Json::Num(text), _) => number(text, ty),
            (Json::Obj(_), "f64" | "f32") => Some(format!("{ty}::{}", special(value)?)),
            (Json::Obj(entries), name) => {
                let known = self.structs.get(name)?;
                let fields = known.fields.iter().map(|(field, ty)| {
                    let entry = entries.iter().find(|(key, _)| snake(key) == *field);
                    let value = entry.map_or(&Json::Null, |(_, value)| value);
                    Some(format!("{field}: {}", self.literal(value, ty)?))
                });
                let fields: Option<Vec<String>> = fields.collect();
                Some(format!("{name} {{ {} }}", fields?.join(", ")))
            }
            _ => None,
        }
    }

    fn literals(&self, value: &Json, ty: &str) -> Option<String> {
        let Json::Arr(items) = value else { return None };
        let items: Option<Vec<String>> = items.iter().map(|v| self.literal(v, ty)).collect();
        Some(items?.join(", "))
    }
}

const HEAD: &str =
    "//! If a test fails, change the port, not the test. Only a call that can never happen may be
//! deleted. `rustsure original` and `rustsure drive` write this file.
#![allow(clippy::all, unused)] // rustsure: ok this file is generated
";

const HELPERS: &str = r#"
/// Compares one call with the answer of the original, and goes on in any case.
fn compare<T: std::fmt::Debug>(
    wrong: &mut Vec<String>,
    call: &str,
    port: impl FnOnce() -> T,
    original: T,
    alike: impl Fn(&T, &T) -> bool,
) {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(port)) {
        Ok(port) if alike(&port, &original) || format!("{port:?}") == format!("{original:?}") => {}
        Ok(port) => wrong.push(format!("{call} gives {port:?}, the original gives {original:?}")),
        Err(_) => wrong.push(format!("{call} panics, the original gives {original:?}")),
    }
}

macro_rules! same {
    ($wrong:ident, $call:expr, $original:expr) => {
        compare(&mut $wrong, stringify!($call), || $call, $original, |a, b| a == b)
    };
}

/// For floats. The last digit may differ, because the order of a sum may.
macro_rules! near {
    ($wrong:ident, $call:expr, $original:expr) => {
        compare(&mut $wrong, stringify!($call), || $call, $original, |a, b| {
            a == b || (a - b).abs() <= b.abs() * 1e-12
        })
    };
}
"#;

/// `NaN`, `inf` and `-inf` are no JSON, so they come as `{"$float": "nan"}`.
fn special(value: &Json) -> Option<&'static str> {
    match value.get("$float").str().to_lowercase().as_str() {
        "nan" => Some("NAN"),
        "inf" | "infinity" => Some("INFINITY"),
        "-inf" | "-infinity" => Some("NEG_INFINITY"),
        _ => None,
    }
}

fn number(text: &str, ty: &str) -> Option<String> {
    macro_rules! whole {
        ($($name:ident)*) => {
            match ty {
                $(stringify!($name) => {
                    // Python says 3.0 where Rust says 3.
                    let whole = text.strip_suffix(".0").unwrap_or(text);
                    whole.parse::<$name>().ok().map(|n| n.to_string())
                })*
                "f64" => text.parse::<f64>().ok().map(|n| format!("{n:?}")),
                "f32" => text.parse::<f32>().ok().map(|n| format!("{n:?}")),
                _ => None,
            }
        };
    }
    whole!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize)
}

/// Rust code without comments and texts.
fn code(text: &str) -> String {
    let lines = lex::scan(text);
    lines.iter().map(|line| line.code.clone() + "\n").collect()
}

/// Only what is not inside braces, so no methods, no bodies and no inner modules.
fn outside(text: &str) -> String {
    let mut depth = 0_usize;
    let mut out = String::new();
    for c in code(text).chars() {
        depth -= usize::from(c == '}' && depth > 0);
        if depth == 0 {
            out.push(c);
        }
        depth += usize::from(c == '{');
    }
    out
}

/// Reads `name(a: i64, b: &str) -> bool {}`. None for generic functions.
fn signature(text: &str, module: &str) -> Option<(String, Function)> {
    let (name, rest) = text.split_once('(')?;
    let name = match name.split_once('<') {
        // Names of lifetimes do not matter here, types do.
        Some((name, generics)) if generics.split(',').all(|g| g.trim().starts_with('\'')) => name,
        Some(_) => return None,
        None => name,
    };
    let mut depth = 1;
    let end = rest.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth == 0
    })?;
    let params = split(&rest[..end]).into_iter();
    let params: Option<Vec<String>> = params
        .map(|param| Some(tidy(param.split_once(':')?.1)))
        .collect();
    let returns = rest[end + 1..].split(['{', ';']).next()?;
    let returns = returns.split(" where").next()?.trim();
    let function = Function {
        module: module.into(),
        params: params?,
        returns: tidy(returns.strip_prefix("->").unwrap_or("()")),
    };
    Some((name.trim().to_string(), function))
}

/// Reads `Name { pub a: i64, }`. None if a field is private.
fn fields(text: &str) -> Option<(String, Vec<(String, String)>)> {
    let (name, rest) = text.split_once('{')?;
    let name = name.trim();
    if !name.chars().all(is_word) {
        return None;
    }
    let fields = split(rest.split_once('}')?.0).into_iter().map(|field| {
        let (_, field) = field.rsplit_once("pub ")?;
        let (name, ty) = field.split_once(':')?;
        Some((name.trim().to_string(), tidy(ty)))
    });
    Some((name.to_string(), fields.collect::<Option<_>>()?))
}

/// Splits at the commas that are not inside of brackets.
fn split(text: &str) -> Vec<String> {
    let (mut parts, mut depth) = (vec![String::new()], 0);
    for c in text.chars() {
        depth += i32::from("<([".contains(c)) - i32::from(">)]".contains(c));
        match parts.last_mut() {
            Some(last) if c != ',' || depth > 0 => last.push(c),
            _ => parts.push(String::new()),
        }
    }
    let parts = parts.into_iter().map(|part| part.trim().to_string());
    parts.filter(|part| !part.is_empty()).collect()
}

/// `Option<T>` and `std::option::Option<T>` give `T`.
fn inside<'a>(ty: &'a str, name: &str) -> Option<&'a str> {
    let (outer, inner) = ty.split_once('<')?;
    let outer = outer.rsplit("::").next()?.trim();
    (outer == name).then_some(inner.trim().strip_suffix('>')?)
}

fn tidy(ty: &str) -> String {
    ty.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|c| !is_word(c)).any(|part| part == word)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `totalPrice` is `total_price` in Rust.
pub fn snake(name: &str) -> String {
    let mut out = String::new();
    let mut small = false;
    for c in name.chars() {
        if c.is_uppercase() && small {
            out.push('_');
        }
        small = c.is_lowercase() || c.is_ascii_digit();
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
        #[derive(Debug, Clone, PartialEq)]
        pub struct Item { pub unit_price: f64, pub note: Option<String> }
        pub struct Secret { inner: i64 }
        impl Item { pub fn method(&self, x: i64) -> i64 { x } }
        mod tests { pub fn hidden(x: i64) -> i64 { x } }
    "#;

    fn call(line: &str) -> Option<String> {
        let mut source = Source::default();
        source.add(LIB, "");
        let case = read(line).remove(0);
        let call = source.call(&case, source.functions.get(&case.name)?)?;
        Some(call.trim().to_string())
    }

    #[test]
    fn reads_only_functions_that_a_test_can_call() {
        let mut source = Source::default();
        source.add(LIB, "");
        let names: Vec<&str> = source.functions.keys().map(String::as_str).collect();
        assert_eq!(names, ["first", "half", "names", "split", "total"]);
        assert_eq!(source.functions["total"].params, ["&[Item]"]);
        assert_eq!(source.functions["total"].returns, "Result<f64, String>");
        assert_eq!(source.structs.len(), 1);
    }

    #[test]
    fn writes_values_the_way_the_signature_wants_them() {
        let same = |line: &str, wanted: &str| assert_eq!(call(line).as_deref(), Some(wanted));
        same(
            r#"{"name":"split","args":[-7,2],"answer":[-4,1]}"#,
            "same!(wrong, split(-7, 2), (-4, 1));",
        );
        same(
            r#"{"name":"names","args":[[["é\"",null],["b",2]],1],"answer":["é\""]}"#,
            r#"same!(wrong, names(&[("é\"", None), ("b", Some(2.0))], 1), vec!["é\"".to_string()]);"#,
        );
        same(
            r#"{"name":"half","args":[{"$float":"NaN"}],"answer":{"$float":"NaN"}}"#,
            "near!(wrong, half(f64::NAN), f64::NAN);",
        );
        same(
            r#"{"name":"total","args":[[{"unitPrice":2}]],"answer":2.5}"#,
            "same!(wrong, total(&[Item { unit_price: 2.0, note: None }]).ok(), Some(2.5));",
        );
        same(
            r#"{"name":"total","args":[[]],"error":"empty"}"#,
            "same!(wrong, total(&[]).is_err(), true);",
        );
        same(
            r#"{"name":"first","args":[[]],"answer":null}"#,
            "same!(wrong, first(vec![]), None);",
        );
    }

    #[test]
    fn leaves_out_what_does_not_fit() {
        for line in [
            r#"{"name":"names","args":[[],-1],"answer":[]}"#, // -1 is no usize
            r#"{"name":"split","args":[7,0],"error":"division by zero"}"#, // no Result
            r#"{"name":"split","args":[99999999999999999999,1],"answer":[1,1]}"#,
            r#"{"name":"split","args":[1.5,1],"answer":[1,1]}"#,
            r#"{"name":"split","args":[1],"answer":[1,1]}"#,
            r#"{"name":"half","args":[{"$":"<object>"}],"answer":1}"#,
            r#"{"name":"missing","args":[],"answer":1}"#,
        ] {
            assert_eq!(call(line), None, "{line}");
        }
    }

    #[test]
    fn names_change_like_in_rust() {
        assert_eq!(snake("totalPrice"), "total_price");
        assert_eq!(snake("parseHTML5Page"), "parse_html5_page");
        assert_eq!(snake("already_good"), "already_good");
    }
}
