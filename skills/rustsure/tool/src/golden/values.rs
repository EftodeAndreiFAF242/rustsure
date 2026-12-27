//! Writes a call of the original, and its answer, as a line of Rust.

use super::source::{has_word, split, Function, Kind, Source};
use super::{Answer, Case};
use crate::json::Json;
use std::cell::RefCell;
use std::collections::BTreeSet;

pub struct Values<'a> {
    pub source: &'a Source,
    /// Fields of an answer that the struct of the port does not have.
    pub lost: RefCell<BTreeSet<String>>,
}

type Literal = Result<String, String>;

const MAPS: [(&str, &str); 3] = [
    ("HashMap", "std::collections::HashMap"),
    ("BTreeMap", "std::collections::BTreeMap"),
    ("IndexMap", "indexmap::IndexMap"),
];
const SETS: [(&str, &str); 3] = [
    ("HashSet", "std::collections::HashSet"),
    ("BTreeSet", "std::collections::BTreeSet"),
    ("IndexSet", "indexmap::IndexSet"),
];

impl Values<'_> {
    /// `    same!(wrong, half(3), 1);`, or why there is no such line.
    pub fn call(&self, case: &Case) -> Literal {
        let function = self.source.function(&case.name);
        let function = function.ok_or(super::NO_FUNCTION)?;
        if let Some(problem) = function.problem {
            return Err(problem.into());
        }
        let args = arguments(case, function)?.into_iter().zip(&function.params);
        let args: Result<Vec<String>, String> =
            args.map(|(arg, ty)| self.literal(arg, ty)).collect();
        let name = function.path.rsplit("::").next().unwrap_or(&case.name);
        let call = format!("{name}({})", args?.join(", "));
        let answer = match &case.answer {
            Answer::Value(answer) => Ok(answer),
            Answer::Error(error) => Err(error),
            Answer::Nothing(why) => return Err(format!("the original gives no answer: {why}")),
            Answer::Changes => return Err("it answers differently when it is called again".into()),
        };
        let returns = self.real(&function.returns);
        let fallible = inside(returns, "Result").map(|both| split(both).remove(0));
        let (call, wanted, ty) = match (answer, fallible) {
            (Err(error), Some(_)) => {
                let error: String = error.chars().take(200).collect();
                return Ok(format!("    fails!(wrong, {call}, {error:?});\n"));
            }
            (Err(_), None) => {
                return Err(
                    "the original ends with an error, and the port returns no `Result`".into(),
                )
            }
            (Ok(_), Some(ty)) if ty == "()" => {
                (format!("{call}.is_ok()"), "true".into(), "bool".into())
            }
            (Ok(answer), Some(ty)) => {
                let (collected, wanted) = self.answer(&case.name, answer, &ty)?;
                let call = format!(
                    "{call}{}",
                    if collected.is_empty() {
                        ".ok()".into()
                    } else {
                        format!(".ok().map(|all| all{collected})")
                    }
                );
                (call, format!("Some({wanted})"), ty)
            }
            (Ok(_), None) if returns == "()" => return Err("it returns nothing".into()),
            (Ok(answer), None) => {
                let (collected, wanted) = self.answer(&case.name, answer, returns)?;
                (call + collected, wanted, returns.to_string())
            }
        };
        let ty = iterated(&ty).unwrap_or(&ty);
        if let Some(name) = self.hidden(ty) {
            return Err(format!(
                "the type `{name}` needs `#[derive(Debug, PartialEq)]`"
            ));
        }
        let compare = match (self.mentions(ty, "f32", 0), self.mentions(ty, "f64", 0)) {
            (true, _) => "near32",
            (_, true) => "near",
            _ => "same",
        };
        Ok(format!("    {compare}!(wrong, {call}, {wanted});\n"))
    }

    /// What has to be added to the call, and the value it must give.
    fn answer(
        &self,
        name: &str,
        answer: &Json,
        ty: &str,
    ) -> Result<(&'static str, String), String> {
        self.look_for_lost_fields(name, answer, ty);
        if let Some(item) = iterated(ty) {
            return Ok((
                ".collect::<Vec<_>>()",
                format!("vec![{}]", self.literals(answer, item)?),
            ));
        }
        Ok(("", self.literal(answer, ty)?))
    }

    /// Follows `type Text = String;`.
    fn real<'b>(&'b self, ty: &'b str) -> &'b str {
        match self.source.types.get(last(ty)).map(|known| &known.kind) {
            Some(Kind::Alias(real)) if real != ty => real,
            _ => ty,
        }
    }

    /// Writes a value the way Rust wants it for this type.
    fn literal(&self, value: &Json, ty: &str) -> Literal {
        let ty = self.real(ty.trim());
        if let Json::Str(why) = value.get("$") {
            return Err(format!("{why} cannot be written as a test"));
        }
        if let Some(rest) = ty.strip_prefix('&') {
            let rest = if rest.starts_with('\'') {
                rest.split_once(' ').map_or("", |r| r.1)
            } else {
                rest
            };
            return match rest.trim() {
                "str" => Ok(format!("{:?}", text(value).ok_or_else(|| wrong(ty))?)),
                rest if rest.starts_with("mut ") => Err("it changes its arguments".into()),
                rest => Ok(format!("&{}", self.literal(value, rest)?)),
            };
        }
        if let Some(inner) = inside(ty, "Option") {
            return match value {
                Json::Null => Ok("None".into()),
                _ => Ok(format!("Some({})", self.literal(value, inner)?)),
            };
        }
        if let Some(inner) = inside(ty, "Vec").or_else(|| iterated(ty)) {
            return Ok(format!("vec![{}]", self.literals(value, inner)?));
        }
        if let Some(inner) = between(ty, '[', ']') {
            let (inner, size) = inner.rsplit_once(';').unwrap_or((inner, ""));
            let count = items(value).map_or(0, |items| items.len());
            if !size.is_empty() && size.trim().parse() != Ok(count) {
                return Err(wrong(ty));
            }
            return Ok(format!("[{}]", self.literals(value, inner)?));
        }
        if let Some(inner) = between(ty, '(', ')') {
            return self.tuple(value, &split(inner)).ok_or_else(|| wrong(ty))?;
        }
        if let Some(inner) = inside(ty, "Box") {
            return Ok(format!("Box::new({})", self.literal(value, inner)?));
        }
        for (name, path) in MAPS {
            if let (Some(inner), Some(pairs)) = (inside(ty, name), pairs(value)) {
                let types = split(inner);
                let [key, item, ..] = &types[..] else {
                    return Err(wrong(ty));
                };
                let entry = |(k, v): &(&Json, &Json)| {
                    Ok(format!(
                        "({}, {})",
                        self.key(k, key)?,
                        self.literal(v, item)?
                    ))
                };
                let all: Literal = pairs
                    .iter()
                    .map(entry)
                    .collect::<Result<Vec<_>, String>>()
                    .map(|all| all.join(", "));
                return Ok(format!(
                    "vec![{}].into_iter().collect::<{path}<_, _>>()",
                    all?
                ));
            }
        }
        for (name, path) in SETS {
            if let (Some(inner), Json::Arr(_)) = (inside(ty, name), value.get("$set")) {
                let all = self.literals(value.get("$set"), inner)?;
                return Ok(format!("vec![{all}].into_iter().collect::<{path}<_>>()"));
            }
        }
        if let Some(known) = self.source.types.get(last(ty)) {
            return match &known.kind {
                Kind::Struct(fields) => self.build(value, last(ty), fields.as_deref()),
                Kind::Enum(names) => variant(value, last(ty), names.as_deref()),
                Kind::Alias(_) => Err(wrong(ty)),
            };
        }
        let value = if value.get("$enum") == &Json::Null {
            value
        } else {
            value.get("value")
        };
        let bound = ty.strip_prefix("impl ").unwrap_or(ty);
        let bound = bound.split(" + ").next().unwrap_or(bound);
        match (value, last(bound)) {
            (Json::Bool(yes), "bool") => Ok(yes.to_string()),
            (Json::Str(text), "String") => Ok(format!("{text:?}.to_string()")),
            (Json::Str(text), "Cow") => Ok(format!("{text:?}.into()")),
            (Json::Str(text), "AsRef" | "Into" | "ToString") if !bound.contains("Path") => {
                Ok(format!("{text:?}"))
            }
            (Json::Str(text), "char") => {
                let mut chars = text.chars();
                let one = chars.next().filter(|_| chars.next().is_none());
                one.map(|one| format!("{one:?}")).ok_or_else(|| wrong(ty))
            }
            _ => number(value, ty).ok_or_else(|| wrong(ty)),
        }
    }

    fn literals(&self, value: &Json, ty: &str) -> Literal {
        let items = items(value).ok_or_else(|| wrong(&format!("[{}]", ty.trim())))?;
        let items: Result<Vec<String>, String> =
            items.iter().map(|v| self.literal(v, ty)).collect();
        Ok(items?.join(", "))
    }

    /// None if the number of parts is another one.
    fn tuple(&self, value: &Json, types: &[String]) -> Option<Literal> {
        let named = value
            .get("$tuple")
            .is_true()
            .then(|| pairs(value))
            .flatten();
        let values = match named {
            Some(pairs) => pairs.into_iter().map(|(_, value)| value).collect(),
            None => match value {
                Json::Arr(items) => items.iter().collect::<Vec<_>>(),
                Json::Null if types.is_empty() => Vec::new(),
                _ => return None,
            },
        };
        if types.len() != values.len() {
            return None;
        }
        let parts = values.iter().zip(types).map(|(v, t)| self.literal(v, t));
        let parts: Result<Vec<String>, String> = parts.collect();
        let comma = if types.len() == 1 { "," } else { "" };
        Some(parts.map(|parts| format!("({}{comma})", parts.join(", "))))
    }

    /// The keys of an object are always text in JavaScript.
    fn key(&self, key: &Json, ty: &str) -> Literal {
        self.literal(key, ty).or_else(|why| {
            let number = text(key).and_then(|key| number(&Json::Num(key.into()), ty));
            number.ok_or(why)
        })
    }

    fn build(&self, value: &Json, name: &str, fields: Option<&[(String, String)]>) -> Literal {
        let fields = fields.ok_or(format!(
            "a test cannot build the type `{name}`: a field is not public or has no name"
        ))?;
        let entries = pairs(value).ok_or_else(|| wrong(name))?;
        let fields = fields.iter().map(|(field, ty)| {
            let entry = entries
                .iter()
                .find(|(key, _)| same_name(text(key).unwrap_or(""), field));
            if entry.is_none() && inside(self.real(ty), "Option").is_none() {
                return Err(format!(
                    "the original has no `{field}` for the type `{name}`"
                ));
            }
            let value = entry.map_or(&Json::Null, |(_, value)| value);
            Ok(format!("{field}: {}", self.literal(value, ty)?))
        });
        let fields: Result<Vec<String>, String> = fields.collect();
        Ok(format!("{name} {{ {} }}", fields?.join(", ")))
    }

    fn look_for_lost_fields(&self, function: &str, value: &Json, ty: &str) {
        let types = self
            .source
            .types
            .iter()
            .filter(|(name, _)| has_word(ty, name));
        for (name, known) in types {
            let Kind::Struct(Some(fields)) = &known.kind else {
                continue;
            };
            // Directly, or in a list.
            let one = pairs(value).is_some() || items(value).is_none();
            let all = if one {
                vec![value]
            } else {
                items(value).unwrap_or_default()
            };
            for (key, _) in all.into_iter().filter_map(pairs).flatten() {
                let key = text(key).unwrap_or("");
                if !key.is_empty() && !fields.iter().any(|(field, _)| same_name(key, field)) {
                    let lost = format!("{function}: `{key}` in the answer, because the type `{name}` has no such field");
                    self.lost.borrow_mut().insert(lost);
                }
            }
        }
    }

    /// A type in here that has no `Debug` or no `PartialEq`.
    fn hidden(&self, ty: &str) -> Option<&str> {
        let types = self.source.types.iter();
        let mut hidden = types.filter(|(name, known)| {
            !known.comparable && !matches!(known.kind, Kind::Alias(_)) && has_word(ty, name)
        });
        hidden.next().map(|(name, _)| name.as_str())
    }

    /// Is there an `f64` in this type, or in the fields of it?
    fn mentions(&self, ty: &str, word: &str, depth: usize) -> bool {
        let mut inner = self
            .source
            .types
            .iter()
            .filter(|(name, _)| has_word(ty, name));
        has_word(ty, word)
            || depth < 5
                && inner.any(|(_, known)| match &known.kind {
                    Kind::Struct(Some(fields)) => fields
                        .iter()
                        .any(|(_, ty)| self.mentions(ty, word, depth + 1)),
                    Kind::Alias(real) => self.mentions(real, word, depth + 1),
                    _ => false,
                })
    }
}

/// As many values as the port has parameters, or an explanation.
fn arguments<'a>(case: &'a Case, function: &Function) -> Result<Vec<&'a Json>, String> {
    let wanted = function.params.len();
    for args in [&case.all, &case.args] {
        if args.len() == wanted {
            return Ok(args.iter().collect());
        }
    }
    // What is missing in a call of JavaScript is `undefined`.
    let more = function.params.get(case.args.len()..).unwrap_or(&[]);
    if case.all.is_empty()
        && !more.is_empty()
        && more.iter().all(|ty| inside(ty, "Option").is_some())
    {
        let more = more.iter().map(|_| &Json::Null);
        return Ok(case.args.iter().chain(more).collect());
    }
    let given = case.all.len().max(case.args.len());
    Err(format!(
        "the port takes {wanted} arguments, and this call has {given}"
    ))
}

fn wrong(ty: &str) -> String {
    format!("a value does not fit into `{ty}`")
}

/// The keys and values of a dict, an object or a class.
fn pairs(value: &Json) -> Option<Vec<(&Json, &Json)>> {
    let Json::Arr(pairs) = value.get("$map") else {
        return None;
    };
    pairs
        .iter()
        .map(|pair| Some((pair.list().first()?, pair.list().get(1)?)))
        .collect()
}

/// The items of a list. A dict is a list of pairs, and a set of JavaScript has an order.
fn items(value: &Json) -> Option<Vec<&Json>> {
    match value {
        Json::Arr(items) => Some(items.iter().collect()),
        _ if value.get("$ordered").is_true() => Some(value.get("$set").list().iter().collect()),
        _ if value.get("$tuple") == &Json::Null => match value.get("$map") {
            Json::Arr(pairs) => Some(pairs.iter().collect()),
            _ => None,
        },
        _ => None,
    }
}

fn text(value: &Json) -> Option<&str> {
    match value {
        Json::Str(text) => Some(text),
        Json::Obj(_) if value.get("$enum") != &Json::Null => text(value.get("value")),
        _ => None,
    }
}

fn variant(value: &Json, ty: &str, names: Option<&[String]>) -> Literal {
    let names = names.ok_or(format!("a variant of `{ty}` holds a value"))?;
    for wanted in [value.get("$enum").str(), text(value).unwrap_or("")] {
        if let Some(name) = names
            .iter()
            .find(|name| !wanted.is_empty() && same_name(wanted, name))
        {
            return Ok(format!("{ty}::{name}"));
        }
    }
    Err(wrong(ty))
}

/// `unitPrice` is `unit_price`, and `in-progress` is `InProgress`.
fn same_name(a: &str, b: &str) -> bool {
    let short = |name: &str| {
        let letters = name
            .trim_start_matches("r#")
            .chars()
            .filter(|c| c.is_alphanumeric());
        letters.flat_map(char::to_lowercase).collect::<String>()
    };
    short(a) == short(b)
}

/// `NaN`, `inf`, `-inf` and `-0` are no JSON, so they come as `{"$float": "nan"}`, and a
/// BigInt as `{"$int": "5"}`.
fn number(value: &Json, ty: &str) -> Option<String> {
    let text = match (value, value.get("$float"), value.get("$int")) {
        (Json::Num(text), _, _) | (_, _, Json::Str(text)) => text.as_str(),
        (_, Json::Str(special), _) => match (special.to_lowercase().as_str(), ty) {
            ("-0", "f64" | "f32") => return Some("-0.0".into()),
            ("-0", _) => "0",
            ("nan", "f64" | "f32") => return Some(format!("{ty}::NAN")),
            ("inf" | "infinity", "f64" | "f32") => return Some(format!("{ty}::INFINITY")),
            ("-inf" | "-infinity", "f64" | "f32") => return Some(format!("{ty}::NEG_INFINITY")),
            _ => return None,
        },
        _ => return None,
    };
    macro_rules! whole {
        ($($name:ident)*) => {
            match ty {
                $(stringify!($name) => {
                    // Python says 3.0 where Rust says 3.
                    let whole = text.strip_suffix(".0").unwrap_or(text);
                    whole.parse::<$name>().ok().map(|n| n.to_string())
                })*
                "f64" | "impl Into<f64>" => text.parse::<f64>().ok().map(|n| format!("{n:?}")),
                "f32" => text.parse::<f32>().ok().map(|n| format!("{n:?}")),
                _ => None,
            }
        };
    }
    whole!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize)
}

/// `models::Item<'a>` is `Item`.
fn last(ty: &str) -> &str {
    let name = ty.split('<').next().unwrap_or(ty);
    name.rsplit("::").next().unwrap_or(name).trim()
}

/// `Option<T>` and `std::option::Option<T>` give `T`.
fn inside<'a>(ty: &'a str, name: &str) -> Option<&'a str> {
    let (outer, inner) = ty.split_once('<')?;
    let outer = outer.rsplit("::").next()?.trim();
    (outer == name).then_some(inner.trim().strip_suffix('>')?)
}

fn between(ty: &str, open: char, close: char) -> Option<&str> {
    ty.strip_prefix(open)?.strip_suffix(close)
}

/// `impl Iterator<Item = T> + 'a` gives `T`.
fn iterated(ty: &str) -> Option<&str> {
    let bound = ty.strip_prefix("impl ")?.split(" + ").next()?;
    let inner = inside(bound, "Iterator").or_else(|| inside(bound, "IntoIterator"))?;
    Some(
        inner
            .strip_prefix("Item")?
            .trim_start()
            .strip_prefix('=')?
            .trim(),
    )
}
