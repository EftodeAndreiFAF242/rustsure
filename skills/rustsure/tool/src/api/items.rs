//! Reads the items of one source file: their names, who may use them, under which
//! condition they exist, and their whole signature.

use super::cfg::Cfg;
use super::tokens::Tokens;
use std::ops::Range;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fn,
    Struct,
    Enum,
    Union,
    Trait,
    Type,
    Const,
    Static,
    Mod,
    Macro,
    Use,
    ExternCrate,
    Impl,
    Variant,
    Field,
    /// A macro that is called where items stand. It may write items of its own.
    Call,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub kind: Kind,
    /// For an `impl` the name of the trait, or nothing. For `use a::*` a star.
    pub name: String,
    pub public: bool,
    pub file: Rc<str>,
    pub line: usize,
    pub text: String,
    pub cfg: Vec<Cfg>,
    pub deprecated: bool,
    pub hidden: bool,
    pub unstable: bool,
    /// What a `use` or a type alias points to, and the type that an `impl` is for.
    pub path: Vec<String>,
    /// Methods, variants, public fields, the items of a module with a body.
    pub inside: Vec<Item>,
    /// A module without a body, and the files that `#[path]` names for it.
    pub elsewhere: bool,
    pub files: Vec<String>,
    /// For a macro like tokio's `cfg_rt!`: the condition it puts on the items in it.
    pub gate: Option<Cfg>,
    /// For a macro that puts `#[macro_export]` on the macro in it.
    pub exports: bool,
    /// A macro without arguments that writes items, or a call without arguments.
    pub plain: bool,
}

/// `file` is the name that is shown for it.
pub fn read(source: &str, file: &str) -> Vec<Item> {
    let tokens = Tokens::read(source);
    let mut out = Vec::new();
    let all = 0..tokens.list.len();
    let reader = Reader {
        t: &tokens,
        file: file.into(),
    };
    reader.items(all, &Place::default(), &mut out);
    out
}

/// What the surroundings say about an item.
#[derive(Default, Clone)]
struct Place {
    cfg: Vec<Cfg>,
    /// In a trait every item is public, also without `pub`.
    in_trait: bool,
}

#[derive(Default)]
struct Attributes {
    cfg: Vec<Cfg>,
    deprecated: bool,
    hidden: bool,
    unstable: bool,
    exported: bool,
    files: Vec<String>,
    /// The function is a macro: how to call it, and its name if that is different.
    macro_call: Option<(String, String)>,
}

struct Reader<'a> {
    t: &'a Tokens<'a>,
    file: Rc<str>,
}

impl Reader<'_> {
    fn items(&self, range: Range<usize>, place: &Place, out: &mut Vec<Item>) {
        let mut at = range.start;
        // The conditions of `cfg_if!` that came before an `else`.
        let mut before: Vec<Cfg> = Vec::new();
        while at < range.end {
            match self.t.text(at) {
                "if" if self.t.text(at + 1) == "#" => {
                    let mut a = Attributes::default();
                    at = self.attributes(at + 1, &mut a);
                    let mut inner = place.clone();
                    inner.cfg.extend(before.iter().map(|c| c.clone().not()));
                    inner.cfg.extend(a.cfg.clone());
                    before.push(Cfg::All(a.cfg));
                    self.items(self.t.inside(at), &inner, out);
                    at = self.t.after(at);
                }
                "else" if self.t.text(at + 1) == "{" => {
                    let mut inner = place.clone();
                    inner.cfg.extend(before.drain(..).map(Cfg::not));
                    self.items(self.t.inside(at + 1), &inner, out);
                    at = self.t.after(at + 1);
                }
                // `$( pub fn $name() {} )*` in the body of a macro
                "$" if self.t.text(at + 1) == "(" => {
                    self.items(self.t.inside(at + 1), place, out);
                    at = self.t.after(at + 1);
                }
                // The body of a macro can hold items between things that are not Rust.
                "{" => {
                    self.items(self.t.inside(at), place, out);
                    at = self.t.after(at);
                }
                _ => at = self.item(at, range.end, place, out),
            }
        }
    }

    /// Reads one item and returns the position after it.
    fn item(&self, start: usize, end: usize, place: &Place, out: &mut Vec<Item>) -> usize {
        let t = self.t;
        let mut a = Attributes::default();
        let first = self.attributes(start, &mut a);
        let mut at = first;
        let mut public = place.in_trait;
        if t.text(at) == "pub" {
            at += 1;
            public = t.text(at) != "(";
            if !public {
                at = t.after(at); // `pub(crate)`
            }
        }
        at = self.qualifiers(at);
        let mut cfg = place.cfg.clone();
        cfg.append(&mut a.cfg);
        let item = |kind, name: &str, text: String| Item {
            kind,
            name: name.trim_start_matches("r#").to_string(),
            public,
            file: self.file.clone(),
            line: t.line(first),
            text,
            cfg: cfg.clone(),
            deprecated: a.deprecated,
            hidden: a.hidden,
            unstable: a.unstable,
            path: Vec::new(),
            inside: Vec::new(),
            elsewhere: false,
            files: Vec::new(),
            gate: None,
            exports: false,
            plain: false,
        };
        let name = self.name(at + 1);
        match t.text(at) {
            "fn" if !name.is_empty() => {
                let (header, next) = self.until_body(at, end);
                if let Some((call, name)) = &a.macro_call {
                    let own = if name.is_empty() {
                        self.name(at + 1)
                    } else {
                        name.clone()
                    };
                    let text = call.replace("NAME", &own);
                    out.push(item(Kind::Macro, &own, text));
                } else {
                    out.push(item(Kind::Fn, &name, t.join(first..header)));
                }
                next
            }
            word @ ("struct" | "enum" | "union" | "trait") if !name.is_empty() => {
                let (header, next) = self.until_body(at, end);
                let kind = match word {
                    "struct" => Kind::Struct,
                    "enum" => Kind::Enum,
                    "union" => Kind::Union,
                    _ => Kind::Trait,
                };
                let mut new = item(kind, &name, t.join(first..header));
                if t.text(header) == "{" {
                    let body = t.inside(header);
                    let inner = Place {
                        cfg: Vec::new(),
                        in_trait: true,
                    };
                    match kind {
                        Kind::Trait => self.items(body, &inner, &mut new.inside),
                        Kind::Enum => self.parts(body, Kind::Variant, &mut new.inside),
                        _ => self.parts(body, Kind::Field, &mut new.inside),
                    }
                }
                out.push(new);
                next
            }
            word @ ("type" | "const" | "static") if !name.is_empty() => {
                let next = self.until_sign(at, end, ";");
                let kind = match word {
                    "type" => Kind::Type,
                    "const" => Kind::Const,
                    _ => Kind::Static,
                };
                let equals = self.until_equals(at, next);
                let mut new = item(kind, &name, t.join(first..next));
                if kind == Kind::Type {
                    new.path = self.path(equals + 1, next).0;
                } else if new.text.chars().count() > 120 {
                    new.text = t.join(first..equals);
                }
                out.push(new);
                next + 1
            }
            "mod" if !name.is_empty() => {
                let mut new = item(Kind::Mod, &name, t.join(first..at + 2));
                new.elsewhere = t.text(at + 2) != "{";
                new.files = a.files.clone();
                if !new.elsewhere {
                    let inner = Place {
                        cfg: cfg.clone(),
                        in_trait: false,
                    };
                    self.items(t.inside(at + 2), &inner, &mut new.inside);
                }
                out.push(new);
                t.after(at + 2)
            }
            "use" => {
                let next = self.until_sign(at, end, ";");
                let mut leaves = Vec::new();
                self.use_tree(at + 1..next, &[], &mut leaves);
                let text = t.join(first..next);
                for (path, name) in leaves {
                    let mut new = item(Kind::Use, &name, text.clone());
                    new.path = path;
                    out.push(new);
                }
                next + 1
            }
            "extern" if t.text(at + 1) == "crate" => {
                let next = self.until_sign(at, end, ";");
                let krate = self.name(at + 2);
                let renamed = t.text(at + 3) == "as";
                let name = if renamed {
                    self.name(at + 4)
                } else {
                    krate.clone()
                };
                let mut new = item(Kind::ExternCrate, &name, t.join(first..next));
                new.path = vec![krate];
                out.push(new);
                next + 1
            }
            "impl" => {
                let (header, next) = self.until_body(at, end);
                let mut new = item(Kind::Impl, "", t.join(first..header));
                let of = self.impl_for(at, header);
                if let Some(of) = of {
                    // The name of the trait: its last part before any `<`.
                    let start = if t.text(at + 1) == "<" {
                        self.after_angles(at + 1, of)
                    } else {
                        at + 1
                    };
                    let trait_path = self.path(start, of).0;
                    let not = if t.text(start) == "!" { "!" } else { "" };
                    new.name = format!("{not}{}", trait_path.last().map_or("?", |n| n));
                }
                let start = match of {
                    Some(of) => of + 1,
                    None if t.text(at + 1) == "<" => self.after_angles(at + 1, header),
                    None => at + 1,
                };
                new.path = self.path(start, header).0;
                let inner = Place {
                    cfg: Vec::new(),
                    in_trait: of.is_some(),
                };
                self.items(t.inside(header), &inner, &mut new.inside);
                out.push(new);
                next
            }
            "macro_rules" if t.text(at + 1) == "!" => {
                let mut new = item(Kind::Macro, &self.name(at + 2), String::new());
                new.public = a.exported;
                self.macro_rules(t.inside(at + 3), &mut new);
                out.push(new);
                t.after(at + 3)
            }
            "macro" if !name.is_empty() && matches!(t.text(at + 2), "(" | "{") => {
                let mut body = at + 2;
                if t.text(body) == "(" {
                    body = t.after(body);
                }
                out.push(item(Kind::Macro, &name, t.join(first..body)));
                t.after(body)
            }
            // `extern "C" { ... }`
            "{" => {
                let inner = Place {
                    cfg: cfg.clone(),
                    in_trait: false,
                };
                self.items(t.inside(at), &inner, out);
                t.after(at)
            }
            _ => self.call(at, end, &item, place, out),
        }
    }

    /// `name! { ... }` where an item can stand. Anything else is stepped over.
    fn call(
        &self,
        at: usize,
        end: usize,
        item: &dyn Fn(Kind, &str, String) -> Item,
        place: &Place,
        out: &mut Vec<Item>,
    ) -> usize {
        let t = self.t;
        let (path, after) = self.path(at, end);
        let mut open = after + 1;
        if t.is_word(open) {
            open += 1;
        }
        let bracket = matches!(t.text(open), "(" | "{" | "[");
        let Some(name) = path.last().filter(|_| t.text(after) == "!" && bracket) else {
            return t.after(at).max(at + 1);
        };
        let body = t.inside(open);
        let next = t.after(open);
        let mut new = item(Kind::Call, name, short(&t.join(at..next.min(end)), 2000));
        new.plain = body.is_empty();
        let mut inner = place.clone();
        inner.cfg = new.cfg.clone();
        if name != "cfg_if" {
            inner.cfg.push(Cfg::Macro(name.clone()));
        }
        // `cfg_feature! { #![feature = "http1"] mod http1; }`
        let first = body.start;
        if t.text(first) == "#" && t.text(first + 1) == "!" {
            let condition = t.inside(first + 2);
            if matches!(
                t.text(condition.start),
                "feature" | "all" | "any" | "not" | "unix" | "windows"
            ) {
                inner.cfg.extend(self.cfg(condition));
            }
        }
        out.push(new);
        self.items(body, &inner, out);
        next
    }

    /// The patterns a macro accepts, and the items it writes.
    fn macro_rules(&self, body: Range<usize>, new: &mut Item) {
        let t = self.t;
        let mut patterns = Vec::new();
        let mut at = body.start;
        while at < body.end {
            let pattern = t.inside(at);
            let written = self.until_text(at, body.end, ">") + 1;
            patterns.push(t.join(pattern.clone()));
            let inner = t.inside(written);
            let (gate, exports) = self.gate(inner.clone());
            new.gate = new.gate.take().or(gate);
            new.exports |= exports;
            if patterns.len() == 1 {
                new.plain = pattern.is_empty();
            }
            self.items(inner, &Place::default(), &mut new.inside);
            at = t.after(written);
            if t.text(at) == ";" {
                at += 1;
            }
        }
        // Rules that start with `@` are for the macro itself.
        patterns.retain(|p| !p.starts_with('@'));
        let calls = patterns
            .iter()
            .map(|p| format!("{}!({})", new.name, short(p, 160)));
        new.text = calls.collect::<Vec<_>>().join("  or  ");
    }

    /// The condition in `$( #[cfg(feature = "rt")] $item )*`, and `#[macro_export]` there.
    fn gate(&self, body: Range<usize>) -> (Option<Cfg>, bool) {
        let t = self.t;
        let mut at = body.start;
        if t.text(at) == "$" && t.text(at + 1) == "(" {
            at += 2;
        }
        let mut a = Attributes::default();
        let next = self.attributes(at, &mut a);
        if t.text(next) != "$" {
            return (None, false);
        }
        ((!a.cfg.is_empty()).then_some(Cfg::All(a.cfg)), a.exported)
    }

    /// Variants of an enum or fields of a struct.
    fn parts(&self, body: Range<usize>, kind: Kind, out: &mut Vec<Item>) {
        let t = self.t;
        let mut at = body.start;
        while at < body.end {
            let mut a = Attributes::default();
            let first = self.attributes(at, &mut a);
            let public = t.text(first) == "pub" && t.text(first + 1) != "(";
            let mut name = first + usize::from(t.text(first) == "pub");
            if t.text(name) == "(" {
                name = t.after(name);
            }
            let next = self.until_sign(first, body.end, ",");
            if (public || kind == Kind::Variant) && t.is_word(name) {
                out.push(Item {
                    kind,
                    name: self.name(name),
                    public: true,
                    file: self.file.clone(),
                    line: t.line(first),
                    text: t.join(first..next),
                    cfg: a.cfg,
                    deprecated: a.deprecated,
                    hidden: a.hidden,
                    unstable: a.unstable,
                    path: Vec::new(),
                    inside: Vec::new(),
                    elsewhere: false,
                    files: Vec::new(),
                    gate: None,
                    exports: false,
                    plain: false,
                });
            }
            at = next + 1;
        }
    }

    fn attributes(&self, mut at: usize, a: &mut Attributes) -> usize {
        let t = self.t;
        while t.text(at) == "#" {
            let open = at + 1 + usize::from(t.text(at + 1) == "!");
            if t.text(open) != "[" {
                break;
            }
            self.attribute(t.inside(open), a);
            at = t.after(open);
        }
        at
    }

    fn attribute(&self, range: Range<usize>, a: &mut Attributes) {
        let t = self.t;
        let mut at = range.start;
        if t.text(at) == "unsafe" {
            at = t.inside(at + 1).start;
        }
        let arguments = t.inside(at + 1);
        match t.text(at) {
            "cfg" => a.cfg.extend(self.cfg(arguments)),
            "cfg_attr" => {
                // Not the condition, only what matters here whether it holds or not.
                let rest = self.until_sign(arguments.start, arguments.end, ",") + 1;
                if matches!(t.text(rest), "path" | "macro_export") {
                    self.attribute(rest..arguments.end, a);
                }
            }
            "deprecated" | "rustc_deprecated" => a.deprecated = true,
            "doc" => a.hidden |= t.text(at + 2) == "hidden",
            "unstable" => a.unstable = true,
            "macro_export" => a.exported = true,
            "path" => a.files.push(t.text(at + 2).trim_matches('"').to_string()),
            "proc_macro" => a.macro_call = Some(("NAME!(..)".into(), String::new())),
            "proc_macro_attribute" => a.macro_call = Some(("#[NAME(..)]".into(), String::new())),
            "proc_macro_derive" => {
                let helpers = t.inside(arguments.start + 3);
                let mut call = "#[derive(NAME)]".to_string();
                if t.text(arguments.start + 2) == "attributes" {
                    call += &format!("   with the attributes: {}", t.join(helpers));
                }
                a.macro_call = Some((call, self.name(arguments.start)));
            }
            _ => {}
        }
    }

    fn cfg(&self, range: Range<usize>) -> Vec<Cfg> {
        let t = self.t;
        let mut out = Vec::new();
        let mut at = range.start;
        while at < range.end {
            let next = self.until_sign(at, range.end, ",");
            let inner = || self.cfg(t.inside(at + 1));
            out.push(match t.text(at) {
                "all" => Cfg::All(inner()),
                "any" => Cfg::Any(inner()),
                "not" => Cfg::All(inner()).not(),
                "feature" => Cfg::Feature(t.text(at + 2).trim_matches('"').into()),
                _ => Cfg::Flag(t.join(at..next)),
            });
            at = next + 1;
        }
        out
    }

    /// `const`, `async` and the like in front of `fn`, `trait` and `impl`.
    fn qualifiers(&self, mut at: usize) -> usize {
        let t = self.t;
        loop {
            let next = t.text(at + 1);
            let more = match t.text(at) {
                "const" => matches!(
                    next,
                    "fn" | "unsafe" | "async" | "extern" | "trait" | "impl"
                ),
                "async" | "unsafe" | "safe" | "default" | "auto" | "gen" => {
                    matches!(
                        next,
                        "fn" | "unsafe"
                            | "extern"
                            | "trait"
                            | "impl"
                            | "async"
                            | "const"
                            | "static"
                            | "type"
                            | "gen"
                            | "auto"
                    )
                }
                "extern" => t.is_value(at + 1) || matches!(next, "fn" | "{"),
                _ => false,
            };
            if !more {
                return at;
            }
            at += 1 + usize::from(t.is_value(at + 1));
        }
    }

    fn name(&self, at: usize) -> String {
        let t = self.t;
        if t.text(at) == "$" {
            return format!("${}", t.text(at + 1)); // in the body of a macro
        }
        let name = if t.is_word(at) { t.text(at) } else { "" };
        name.trim_start_matches("r#").to_string()
    }

    /// Where the header of a function, type or `impl` ends, and where the item ends.
    fn until_body(&self, mut at: usize, end: usize) -> (usize, usize) {
        let t = self.t;
        while at < end {
            match t.text(at) {
                ";" => return (at, at + 1),
                // `Foo<{ N }>` is still the header.
                "{" if t.text(at - 1) != "<" => return (at, t.after(at)),
                _ => at = t.after(at),
            }
        }
        (end, end)
    }

    /// The position of a sign that is not inside any brackets, or the end.
    fn until_sign(&self, mut at: usize, end: usize, sign: &str) -> usize {
        let t = self.t;
        let mut angles = 0;
        // Behind a `=` stands a value, and there `<` is a comparison or a shift.
        let mut value = false;
        while at < end {
            match t.text(at) {
                text if text == sign && (angles <= 0 || value || sign == ";") => return at,
                "=" if angles == 0 => value = true,
                "<" => angles += 1,
                ">" if !matches!(t.text(at - 1), "-" | "=") => angles -= 1,
                _ => {}
            }
            at = t.after(at);
        }
        end
    }

    fn until_text(&self, mut at: usize, end: usize, text: &str) -> usize {
        while at < end && self.t.text(at) != text {
            at = self.t.after(at);
        }
        at.min(end)
    }

    /// The `=` of a type or constant, not one in `Iterator<Item = u8>`.
    fn until_equals(&self, at: usize, end: usize) -> usize {
        self.until_sign(at, end, "=")
    }

    fn after_angles(&self, mut at: usize, end: usize) -> usize {
        let t = self.t;
        let mut depth = 0;
        while at < end {
            match t.text(at) {
                "<" => depth += 1,
                ">" if !matches!(t.text(at - 1), "-" | "=") => depth -= 1,
                _ => {}
            }
            at = t.after(at);
            if depth == 0 {
                break;
            }
        }
        at
    }

    /// The `for` between trait and type, not one in `for<'a> Fn(&'a T)`.
    fn impl_for(&self, mut at: usize, end: usize) -> Option<usize> {
        let t = self.t;
        while at < end && t.text(at) != "where" {
            if t.text(at) == "for" && t.text(at + 1) != "<" {
                return Some(at);
            }
            at = t.after(at);
        }
        None
    }

    /// Reads `a::b::C` in front of any `<..>`, and says where it ends. For a type it
    /// looks behind `&'a mut` and `dyn`.
    fn path(&self, mut at: usize, end: usize) -> (Vec<String>, usize) {
        let t = self.t;
        while at < end
            && (matches!(t.text(at), "&" | "mut" | "dyn" | "!" | "*" | "const")
                || t.text(at).starts_with('\''))
        {
            at += 1;
        }
        let mut path = Vec::new();
        if t.text(at) == "[" {
            return (vec!["slice".into()], t.after(at));
        }
        if t.text(at) == ":" && t.text(at + 1) == ":" {
            path.push(String::new()); // `::serde`: a crate for certain
            at += 2;
        }
        if t.text(at) == "$" && t.text(at + 1) == "crate" {
            at += 1;
        }
        while at < end && t.is_word(at) {
            path.push(self.name(at));
            at += 1;
            if t.text(at) != ":" || t.text(at + 1) != ":" || !t.is_word(at + 2) {
                break;
            }
            at += 2;
        }
        (path, at)
    }

    /// `a::{b, c as d, e::*}` as single paths, each with the name it gets here.
    fn use_tree(
        &self,
        range: Range<usize>,
        start: &[String],
        out: &mut Vec<(Vec<String>, String)>,
    ) {
        let t = self.t;
        let mut path = start.to_vec();
        let mut at = range.start;
        if t.text(at) == ":" && path.is_empty() {
            path.push(String::new());
            at += 2;
        }
        while at < range.end {
            match t.text(at) {
                "{" => {
                    let inner = t.inside(at);
                    let mut from = inner.start;
                    while from < inner.end {
                        let next = self.until_sign(from, inner.end, ",");
                        self.use_tree(from..next, &path, out);
                        from = next + 1;
                    }
                    return;
                }
                "*" => {
                    out.push((path, "*".into()));
                    return;
                }
                "as" => {
                    out.push((path, self.name(at + 1)));
                    return;
                }
                ":" | "$" => at += 1,
                // `a::{self}` is `a`.
                "self" if !start.is_empty() && at == range.start => at += 1,
                _ => {
                    path.push(self.name(at));
                    at += 1;
                }
            }
        }
        let name = path.last().cloned().unwrap_or_default();
        out.push((path, name));
    }
}

/// Cuts a text that is too long for one line of output.
pub fn short(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((at, _)) => format!("{} ...", text[..at].trim_end()),
        None => text.to_string(),
    }
}
