//! Reads which functions and types of a Rust library a test can reach, and how.

use crate::lex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    /// How a test names it, without the crate: `prices::total`.
    pub path: String,
    /// Where it is written. Two functions of one name differ in it.
    home: String,
    pub params: Vec<String>,
    pub returns: String,
    /// Why a test cannot call it.
    pub problem: Option<&'static str>,
}

#[derive(Clone)]
pub struct Type {
    pub path: String,
    pub kind: Kind,
    /// Has `Debug` and `PartialEq`, so a test can compare it.
    pub comparable: bool,
}

#[derive(Clone)]
pub enum Kind {
    /// The names and the types of the fields. None if a test cannot build it.
    Struct(Option<Vec<(String, String)>>),
    /// The names of the variants. None if one of them holds a value.
    Enum(Option<Vec<String>>),
    Alias(String),
}

/// One file or one `mod x { }`.
#[derive(Default)]
struct Module {
    functions: BTreeMap<String, Function>,
    types: BTreeMap<String, Type>,
    /// Name, public or not, content.
    inner: Vec<(String, bool, Module)>,
    /// What stands behind each `pub use`, one name at a time.
    uses: Vec<String>,
}

/// Everything that is public, also through `pub use`.
#[derive(Default)]
pub struct Source {
    pub functions: BTreeMap<String, Function>,
    pub types: BTreeMap<String, Type>,
    /// Names of functions that are there more than once.
    pub twice: BTreeSet<String>,
}

impl Source {
    pub fn read(lib: &Path) -> Source {
        let text = std::fs::read_to_string(lib).unwrap_or_default();
        Source::of(&text, lib.parent().unwrap_or(Path::new("")))
    }

    pub fn of(text: &str, folder: &Path) -> Source {
        let root = Module::read(&code(text), folder, "");
        let mut source = Source::default();
        source.reach(&root, &root, "", 0);
        source
    }

    /// Finds a function by its name in the original. `type` may be `type_` here, and
    /// `toHTMLText` is `to_html_text` or `to_htmltext`.
    pub fn function(&self, name: &str) -> Option<&Function> {
        if let Some(function) = self.functions.get(name) {
            return Some(function);
        }
        let short = |name: &str| name.trim_start_matches("r#").replace('_', "");
        let functions = self.functions.iter();
        let mut alike = functions.filter(|(other, _)| short(other) == short(name));
        let (_, found) = alike.next()?;
        alike.next().is_none().then_some(found)
    }

    fn reach(&mut self, root: &Module, module: &Module, path: &str, depth: usize) {
        // `pub use crate::*` in a module goes round in circles.
        if depth > 5 {
            return;
        }
        for (name, function) in &module.functions {
            self.add_function(name, function, path);
        }
        for (name, ty) in &module.types {
            self.add_type(name, ty, path);
        }
        for leaf in &module.uses {
            let (from, name) = leaf.rsplit_once("::").unwrap_or(("", leaf));
            let (name, new) = name.split_once(" as ").unwrap_or((name, name));
            let Some(target) = module.find(root, from) else {
                continue; // from another crate
            };
            if name == "*" {
                self.reach(root, target, path, depth + 1);
                continue;
            }
            let mut there = Source::default();
            there.reach(root, target, "", depth + 1);
            if let Some(function) = there.functions.get(name).filter(|f| f.path == name) {
                self.add_function(new, function, path);
            }
            if let Some(ty) = there.types.get(name).filter(|t| t.path == name) {
                self.add_type(new, ty, path);
            }
            if let Some((_, _, inner)) = target.inner.iter().find(|(n, _, _)| n == name) {
                self.reach(root, inner, &format!("{path}{new}::"), depth + 1);
            }
        }
        // Last, because `demo::total` is a better name than `demo::sums::total`.
        for (name, _, inner) in module.inner.iter().filter(|(_, public, _)| *public) {
            self.reach(root, inner, &format!("{path}{name}::"), depth + 1);
        }
    }

    fn add_function(&mut self, name: &str, function: &Function, path: &str) {
        if let Some(known) = self.functions.get(name) {
            if known.home != function.home {
                self.twice.insert(name.into());
            }
            return;
        }
        let path = format!("{path}{name}");
        let function = Function {
            path,
            ..function.clone()
        };
        self.functions.insert(name.into(), function);
    }

    fn add_type(&mut self, name: &str, ty: &Type, path: &str) {
        let path = format!("{path}{name}");
        let known = self.types.entry(name.into());
        known.or_insert_with(|| Type { path, ..ty.clone() });
    }
}

impl Module {
    /// `folder` is where the file of a `mod x;` is.
    fn read(code: &str, folder: &Path, home: &str) -> Module {
        let mut module = Module::default();
        for (head, body) in items(code) {
            module.add(&head, &body, folder, home);
        }
        module
    }

    fn add(&mut self, head: &str, body: &str, folder: &Path, home: &str) {
        let (attributes, item) = attributes(head);
        if attributes.contains("cfg(test)") {
            return;
        }
        let public = item.starts_with("pub ");
        let mut item = item.strip_prefix("pub ").unwrap_or(item).trim_start();
        if let Some(name) = item.strip_prefix("mod ") {
            let name = name.trim();
            let inner = if body.is_empty() {
                Module::file(folder, name, home)
            } else {
                Module::read(body, &folder.join(name), &format!("{home}{name}::"))
            };
            self.inner.push((name.into(), public, inner));
        }
        if !public {
            return;
        }
        if let Some(tree) = item.strip_prefix("use ") {
            let whole = if body.is_empty() {
                tree.to_string()
            } else {
                format!("{tree}{{{body}}}")
            };
            leaves("", &whole, &mut self.uses);
        }
        let comparable = attributes.contains("Debug") && attributes.contains("PartialEq");
        let mut add = |name: &str, kind| {
            let ty = Type {
                path: String::new(),
                kind,
                comparable,
            };
            self.types.insert(name.into(), ty);
        };
        if let Some(rest) = item.strip_prefix("struct ") {
            let (name, plain) = type_name(rest);
            // `struct Id(u32);` and `struct Nothing;` have no body.
            let fields = Some(body)
                .filter(|b| plain && !b.is_empty())
                .and_then(fields);
            add(name, Kind::Struct(fields));
        } else if let Some(rest) = item.strip_prefix("enum ") {
            let (name, plain) = type_name(rest);
            add(name, Kind::Enum(variants(body).filter(|_| plain)));
        } else if let Some((name, real)) =
            item.strip_prefix("type ").and_then(|t| t.split_once('='))
        {
            if !name.contains('<') {
                add(name.trim(), Kind::Alias(tidy(real)));
            }
        }
        let mut problem = None;
        while let Some((word, rest)) = item.split_once(' ') {
            match word {
                "fn" => {
                    if let Some((name, function)) = signature(rest, home, problem) {
                        self.functions.entry(name).or_insert(function);
                    }
                    break;
                }
                "async" => {
                    problem = Some("it is async, and a test would need the runtime of the port")
                }
                "unsafe" => problem = Some("it is unsafe"),
                "const" | "extern" | "\"\"" => {}
                _ => break,
            }
            item = rest.trim_start();
        }
    }

    fn file(folder: &Path, name: &str, home: &str) -> Module {
        let inner: PathBuf = folder.join(name);
        let files = [folder.join(format!("{name}.rs")), inner.join("mod.rs")];
        let text = files
            .iter()
            .find_map(|file| std::fs::read_to_string(file).ok());
        Module::read(
            &code(&text.unwrap_or_default()),
            &inner,
            &format!("{home}{name}::"),
        )
    }

    /// `crate::prices` or `prices`, seen from here.
    fn find<'a>(&'a self, root: &'a Module, path: &str) -> Option<&'a Module> {
        let mut module = self;
        for part in path.split("::").filter(|part| !part.is_empty()) {
            module = match part {
                "crate" => root,
                "self" => module,
                part => &module.inner.iter().find(|(name, _, _)| name == part)?.2,
            };
        }
        Some(module)
    }
}

/// Rust code without comments and texts.
fn code(text: &str) -> String {
    let lines = lex::scan(text);
    lines.iter().map(|line| line.code.clone() + "\n").collect()
}

/// Cuts a file into its items: what stands before the braces, and what is inside.
fn items(code: &str) -> Vec<(String, String)> {
    let (mut items, mut head, mut body) = (Vec::new(), String::new(), String::new());
    let (mut braces, mut brackets) = (0_usize, 0_usize);
    for c in code.chars() {
        let closes = usize::from(c == '}');
        let end = (closes == 1 && braces == 1) || (c == ';' && braces == 0 && brackets == 0);
        braces = braces.saturating_sub(closes);
        if end {
            items.push((std::mem::take(&mut head), std::mem::take(&mut body)));
        } else if braces > 0 {
            body.push(c);
        } else if c != '{' {
            brackets += usize::from(c == '(' || c == '[');
            brackets = brackets.saturating_sub(usize::from(c == ')' || c == ']'));
            head.push(if c.is_whitespace() { ' ' } else { c });
        }
        braces += usize::from(c == '{');
    }
    items
}

/// `#[derive(Debug)] pub struct X` gives both parts.
fn attributes(head: &str) -> (&str, &str) {
    let mut item = head.trim();
    while item.starts_with('#') {
        let mut depth = 0;
        let end = item.find(|c| {
            depth += i32::from(c == '[') - i32::from(c == ']');
            c == ']' && depth == 0
        });
        item = item[end.map_or(item.len(), |end| end + 1)..].trim_start();
    }
    (&head[..head.trim_end().len() - item.len()], item)
}

/// `a::{b, c::*}` is `a::b` and `a::c::*`.
fn leaves(start: &str, tree: &str, found: &mut Vec<String>) {
    let tree = tidy(tree);
    if let Some((path, inner)) = tree.split_once('{') {
        for part in split(inner.strip_suffix('}').unwrap_or(inner)) {
            leaves(&format!("{start}{path}"), &part, found);
        }
    } else if tree == "self" {
        found.push(start.trim_end_matches("::").into());
    } else {
        found.push(format!("{start}{tree}"));
    }
}

/// The name of a type, and whether it is free of generic types. Lifetimes do not matter.
fn type_name(text: &str) -> (&str, bool) {
    let name = text.split(|c| !is_word(c)).next().unwrap_or("");
    let rest = text[name.len()..].trim();
    let generics = rest.strip_prefix('<').and_then(|r| r.split('>').next());
    let plain = generics
        .unwrap_or("")
        .split(',')
        .all(|g| g.trim().is_empty() || g.trim().starts_with('\''));
    (name, plain)
}

/// Reads `name(a: i64, b: &str) -> bool`.
fn signature(text: &str, home: &str, problem: Option<&'static str>) -> Option<(String, Function)> {
    const GENERIC: Option<&str> = Some("it has generic types");
    let open = params_start(text)?;
    let (name, rest) = (&text[..open], &text[open + 1..]);
    let (name, generics) = name.split_once('<').unwrap_or((name, ""));
    let mut depth = 1;
    let end = rest.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth == 0
    })?;
    let params = split(&rest[..end]).into_iter();
    let params: Option<Vec<String>> = params
        .map(|param| Some(tidy(param.split_once(':')?.1)))
        .collect();
    let returns = rest[end + 1..].split(" where ").next()?.trim();
    let mut function = Function {
        path: String::new(),
        home: format!("{home}{}", name.trim()),
        params: params?,
        returns: tidy(returns.strip_prefix("->").unwrap_or("()")),
        problem,
    };
    for generic in split(generics.trim_end().strip_suffix('>').unwrap_or("")) {
        if generic.starts_with('\'') {
            continue;
        }
        // `slug<S: AsRef<str>>(text: S)` is the same as `slug(text: impl AsRef<str>)`.
        let (generic, bound) = generic.split_once(':').unwrap_or((&generic, ""));
        for param in &mut function.params {
            if param == generic.trim() && !bound.is_empty() {
                *param = format!("impl {}", bound.trim());
            }
        }
        let types = function.params.iter().chain([&function.returns]);
        if types.into_iter().any(|ty| has_word(ty, generic.trim())) {
            function.problem = function.problem.or(GENERIC);
        }
    }
    Some((name.trim().to_string(), function))
}

/// The first `(` that is not inside of `<Fn(i64)>`.
fn params_start(text: &str) -> Option<usize> {
    let mut depth = 0;
    let mut last = ' ';
    text.find(|c| {
        depth += i32::from(c == '<') - i32::from(c == '>' && last != '-');
        last = c;
        c == '(' && depth == 0
    })
}

/// Reads `pub a: i64, pub b: String`. None if a field is private.
fn fields(body: &str) -> Option<Vec<(String, String)>> {
    let fields = split(body).into_iter().map(|field| {
        let (_, field) = attributes(&field);
        let (name, ty) = field.strip_prefix("pub ")?.split_once(':')?;
        Some((name.trim().to_string(), tidy(ty)))
    });
    fields.collect()
}

fn variants(body: &str) -> Option<Vec<String>> {
    let names = split(body).into_iter().map(|variant| {
        let (_, variant) = attributes(&variant);
        let name = variant.split('=').next()?.trim();
        name.chars().all(is_word).then(|| name.to_string())
    });
    names.collect()
}

/// Splits at the commas that are not inside of brackets.
pub fn split(text: &str) -> Vec<String> {
    let (mut parts, mut depth, mut last) = (vec![String::new()], 0, ' ');
    for c in text.chars() {
        let closes = ">)]}".contains(c) && !(c == '>' && "-=".contains(last));
        depth += i32::from("<([{".contains(c)) - i32::from(closes);
        last = c;
        match parts.last_mut() {
            Some(part) if c != ',' || depth > 0 => part.push(c),
            _ => parts.push(String::new()),
        }
    }
    let parts = parts.into_iter().map(|part| part.trim().to_string());
    parts.filter(|part| !part.is_empty()).collect()
}

fn tidy(ty: &str) -> String {
    ty.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn has_word(text: &str, word: &str) -> bool {
    text.split(|c| !is_word(c)).any(|part| part == word)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Source {
        Source::of(text, Path::new(""))
    }

    fn paths(source: &Source) -> Vec<&str> {
        source.functions.values().map(|f| f.path.as_str()).collect()
    }

    #[test]
    fn follows_modules_and_what_they_hand_on() {
        let source = of("
            mod sums { pub fn total(x: i64) -> i64 { x } pub fn hidden() {} fn own() {} pub mod deep { pub fn low() {} } }
            pub use sums::{total, deep::low as lower};
            pub mod text { pub use crate::sums::*; pub const fn size(x: u8) -> [u8; 2] { [x, 2] } }
            pub mod prelude { pub use crate::*; }
            #[cfg(test)] mod tests { pub fn no() {} }
            impl X { pub fn method(&self) {} }
        ");
        let wanted = [
            "text::hidden",
            "text::deep::low",
            "lower",
            "text::size",
            "total",
        ];
        assert_eq!(paths(&source), wanted);
        assert_eq!(source.functions["size"].returns, "[u8; 2]");
        assert!(source.twice.is_empty());
    }

    #[test]
    fn two_functions_of_one_name_are_noticed() {
        let source = of("pub mod a { pub fn run() {} } pub mod b { pub fn run() {} }");
        assert_eq!(paths(&source), ["a::run"]);
        assert!(source.twice.contains("run"));
    }

    #[test]
    fn small_differences_of_a_name_do_not_matter() {
        let source = of("pub fn r#type() {} pub fn move_() {} pub fn to_html() {}");
        assert!(source.function("type").is_some() && source.function("move").is_some());
        assert!(source.function("to_h_t_m_l").is_some() && source.function("other").is_none());
    }

    #[test]
    fn says_why_a_function_cannot_be_called() {
        let source = of("
            pub async fn load(x: i64) -> i64 { x }
            pub fn any<T: Clone>(x: &[T]) -> i64 { 1 }
            pub fn slug<'a, S: AsRef<str>>(text: S, f: &'a str) -> String { String::new() }
        ");
        assert!(source.functions["load"]
            .problem
            .is_some_and(|p| p.contains("async")));
        assert!(source.functions["any"]
            .problem
            .is_some_and(|p| p.contains("generic")));
        assert_eq!(source.functions["slug"].params[0], "impl AsRef<str>");
        assert_eq!(source.functions["slug"].problem, None);
    }

    #[test]
    fn reads_types() {
        let source = of("
            #[derive(Debug, PartialEq)]
            pub struct Item<'a> { #[doc(hidden)] pub name: &'a str, pub all: HashMap<String, i64> }
            pub struct Secret { inner: i64 }
            pub struct Id(pub u32);
            #[derive(Debug)] pub enum Color { Red = 1, #[default] Green }
            pub enum Shape { Round(f64) }
            pub type Text = String;
        ");
        let kind = |name: &str| &source.types[name].kind;
        assert!(
            matches!(kind("Item"), Kind::Struct(Some(fields)) if fields.len() == 2 && fields[0].1 == "&'a str")
        );
        assert!(source.types["Item"].comparable && !source.types["Color"].comparable);
        assert!(
            matches!(kind("Secret"), Kind::Struct(None))
                && matches!(kind("Id"), Kind::Struct(None))
        );
        assert!(matches!(kind("Color"), Kind::Enum(Some(names)) if *names == ["Red", "Green"]));
        assert!(matches!(kind("Shape"), Kind::Enum(None)));
        assert!(matches!(kind("Text"), Kind::Alias(real) if real == "String"));
    }
}
