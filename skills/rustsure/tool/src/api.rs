//! Looks up public items in the source of the exact crate versions this project
//! uses, so nobody has to trust a remembered signature.

use crate::json::Json;
use crate::{git, lex};
use std::path::{Path, PathBuf};
use std::process::Command;

const KINDS: &[&str] = &[
    "fn",
    "struct",
    "enum",
    "trait",
    "type",
    "const",
    "static",
    "mod",
    "macro_rules!",
    "union",
    "use",
];
const MAX_HITS: usize = 40;

pub struct Package {
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
}

pub fn metadata(root: &Path, extra: &[&str]) -> Result<Json, String> {
    let out = Command::new("cargo")
        .args(["metadata", "--format-version", "1"])
        .args(extra)
        .current_dir(root)
        .output()
        .map_err(|e| format!("could not run cargo: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Json::parse(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| "cargo metadata returned something that is not JSON".into())
}

pub fn packages(meta: &Json) -> Vec<Package> {
    meta.get("packages")
        .list()
        .iter()
        .map(|p| Package {
            name: p.get("name").str().into(),
            version: p.get("version").str().into(),
            dir: Path::new(p.get("manifest_path").str())
                .parent()
                .unwrap_or(Path::new("."))
                .into(),
        })
        .collect()
}

pub fn run(root: &Path, krate: &str, pattern: Option<&str>) -> Result<(), String> {
    let all = packages(&metadata(root, &[])?);
    let wanted = krate.replace('_', "-");
    let found: Vec<&Package> = all
        .iter()
        .filter(|p| p.name.replace('_', "-") == wanted)
        .collect();
    if found.is_empty() {
        let near: Vec<&str> = all
            .iter()
            .map(|p| p.name.as_str())
            .filter(|n| n.contains(&wanted) || wanted.contains(*n))
            .take(8)
            .collect();
        return Err(format!(
            "`{krate}` is not a dependency of this project{}. Add it with `cargo add {krate}` first (check it with `cargo info {krate}`).",
            if near.is_empty() { String::new() } else { format!(" (close: {})", near.join(", ")) }
        ));
    }
    for package in found {
        println!(
            "{} {}  {}",
            package.name,
            package.version,
            package.dir.display()
        );
        let hits = search(&package.dir.join("src"), pattern);
        for hit in hits.iter().take(MAX_HITS) {
            println!("  {hit}");
        }
        if hits.len() > MAX_HITS {
            println!(
                "  ... {} more; use a narrower pattern",
                hits.len() - MAX_HITS
            );
        }
        let Some(name) = pattern else { continue };
        if hits.is_empty() {
            println!("  no public item matches `{name}` in this version.");
        }
        // Many crates only re-export. Say where the item really is.
        if hits.iter().all(|h| h.contains("  pub use ")) {
            for other in all.iter().filter(|p| p.dir != package.dir) {
                for hit in search(&other.dir.join("src"), pattern) {
                    if defines(&hit, name) {
                        println!("  defined in {} {}: {hit}", other.name, other.version);
                    }
                }
            }
        }
    }
    Ok(())
}

/// True for a line like `x.rs:1  pub struct Name<T>`, false for methods and re-exports.
fn defines(hit: &str, name: &str) -> bool {
    let item = hit.split_once("  ").map_or(hit, |(_, item)| item);
    !item.contains("// in ")
        && !item.starts_with("pub use")
        && name_of(item).is_some_and(|n| n == name)
}

fn search(src: &Path, pattern: Option<&str>) -> Vec<String> {
    let mut hits = Vec::new();
    git::walk(src, &mut |path| {
        if !path.extension().is_some_and(|e| e == "rs") {
            return;
        }
        let Ok(source) = std::fs::read_to_string(path) else {
            return;
        };
        let file = path.strip_prefix(src).unwrap_or(path).display().to_string();
        for (line, text) in items(&source, pattern) {
            hits.push(format!("{}:{line}  {text}", file.replace('\\', "/")));
        }
    });
    hits
}

/// Public items, plus the methods of public traits, with their whole signature.
fn items(source: &str, pattern: Option<&str>) -> Vec<(usize, String)> {
    let raw: Vec<&str> = source.lines().collect();
    let lines = lex::scan(source);
    let mut out = Vec::new();
    let mut owner = String::new();
    let mut trait_indent = None;

    for (i, line) in lines.iter().enumerate() {
        let code = line.code.trim();
        let indent = line.code.len() - line.code.trim_start().len();
        if line.in_test || code.is_empty() {
            continue;
        }
        if code.starts_with("impl") || code.starts_with("pub trait ") {
            owner = code.trim_end_matches('{').trim().to_string();
        }
        if code == "}" && indent == 0 {
            owner.clear();
        }
        if trait_indent == Some(indent) && code.starts_with('}') {
            trait_indent = None;
        }
        let is_trait = code.starts_with("pub trait ") || code.starts_with("pub unsafe trait ");
        let exported_macro =
            code.starts_with("macro_rules!") && i > 0 && lines[i - 1].code.contains("macro_export");
        let in_trait = trait_indent.is_some()
            && (code.starts_with("fn ")
                || code.starts_with("async fn ")
                || code.starts_with("type "));
        if !(code.starts_with("pub ") || exported_macro || in_trait) {
            continue;
        }
        if is_trait && !code.contains('}') {
            trait_indent = Some(indent);
        }
        let Some(name) = name_of(code) else { continue };
        // Asking for a type also shows what it can do, which is usually the question.
        let matches = pattern.map_or(indent == 0 && !code.starts_with("pub use"), |p| {
            name.to_lowercase().contains(&p.to_lowercase()) || (indent > 0 && mentions(&owner, p))
        });
        if !matches {
            continue;
        }
        let signature = signature(&raw, i);
        let owner = if indent > 0 && !owner.is_empty() {
            format!("   // in {owner}")
        } else {
            String::new()
        };
        let old = if is_deprecated(&lines, i) {
            "   (DEPRECATED)"
        } else {
            ""
        };
        out.push((i + 1, format!("{signature}{owner}{old}")));
    }
    out
}

/// `word` in `text` as a whole name: `Router` is in `Router<S>`, not in `RouterInner`.
fn mentions(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|w| w == word)
}

/// Looks at the attributes and doc comments directly above an item.
fn is_deprecated(lines: &[lex::Line], i: usize) -> bool {
    lines[..i]
        .iter()
        .rev()
        .take_while(|l| !l.code.trim_end().ends_with(['}', ';', '{']))
        .take(60)
        .any(|l| l.code.trim_start().starts_with("#[deprecated"))
}

fn name_of(code: &str) -> Option<String> {
    let words: Vec<&str> = code.split_whitespace().collect();
    let kind = words.iter().position(|w| KINDS.contains(w))?;
    if words[kind] == "use" {
        return Some(words[kind + 1..].join(" "));
    }
    let name = words.get(kind + 1)?;
    Some(
        name.chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect(),
    )
}

/// Joins a signature that rustfmt spread over several lines.
fn signature(raw: &[&str], start: usize) -> String {
    let mut text = String::new();
    for line in raw.iter().skip(start).take(16) {
        let line = line.split("//").next().unwrap_or("").trim();
        if !text.is_empty() && !line.is_empty() {
            text.push(' ');
        }
        text.push_str(line);
        if line.ends_with(['{', ';', '}']) {
            break;
        }
    }
    let text = text.trim_end_matches('{').trim();
    if text.chars().count() > 300 {
        return text.chars().take(300).collect::<String>() + " ...";
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "\
pub struct Router<S = ()> {
    inner: u8,
}
impl<S> Router<S> {
    /// Adds a route.
    pub fn route(
        self,
        path: &str,
    ) -> Self {
        self
    }
    fn hidden_route() {}
}
pub trait Layer<S> {
    type Service;
    fn layer(&self, inner: S) -> Self::Service;
}
pub use other::routing;
fn private() {}
";

    #[test]
    fn finds_methods_with_their_full_signature() {
        let hits = items(SRC, Some("ROUTE"));
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1].0, 6);
        assert_eq!(
            hits[1].1,
            "pub fn route( self, path: &str, ) -> Self   // in impl<S> Router<S>"
        );
    }

    #[test]
    fn includes_trait_methods_and_reexports() {
        assert!(items(SRC, Some("layer"))[1]
            .1
            .starts_with("fn layer(&self, inner: S)"));
        assert_eq!(items(SRC, Some("routing"))[0].1, "pub use other::routing;");
    }

    #[test]
    fn a_type_brings_its_methods_and_marks_old_ones() {
        let hits = items(SRC, Some("Router"));
        assert_eq!(hits.len(), 2);
        assert!(hits[1].1.starts_with("pub fn route("));
        let src =
            "impl A {\n    #[deprecated = \"use b\"]\n    pub fn a() {}\n    pub fn b() {}\n}\n";
        let hits = items(src, Some("A"));
        assert!(hits[0].1.ends_with("(DEPRECATED)"));
        assert!(!hits[1].1.contains("DEPRECATED"));
    }

    #[test]
    fn a_definition_is_not_a_reexport_or_a_method() {
        assert!(defines("a.rs:3  pub struct Json<T>", "Json"));
        assert!(!defines("a.rs:3  pub struct JsonRejection", "Json"));
        assert!(!defines("a.rs:3  pub use x::Json;", "Json"));
        assert!(!defines(
            "a.rs:3  pub fn new() -> Self   // in impl Json",
            "new"
        ));
    }

    #[test]
    fn without_a_pattern_lists_top_level_items() {
        let names: Vec<String> = items(SRC, None).into_iter().map(|(_, s)| s).collect();
        assert_eq!(names, ["pub struct Router<S = ()>", "pub trait Layer<S>"]);
    }
}
