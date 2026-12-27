//! What the audit asks about files that are not in the change.

use crate::lex::{self, Line};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The project as it is now. The page in `web/` has no disk and knows only one file.
pub struct Project<'a> {
    /// The text of a file, empty when there is none.
    pub read: &'a dyn Fn(&Path) -> String,
    /// The Rust files in a folder and below it.
    pub rust_files: &'a dyn Fn(&Path) -> Vec<PathBuf>,
    pub modules: RefCell<HashMap<PathBuf, Vec<Module>>>,
}

/// `mod name;`
#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub name: String,
    pub in_test: bool,
    /// Position of the line in its file.
    pub at: usize,
}

pub fn modules(lines: &[Line]) -> Vec<Module> {
    let module = |(at, line): (usize, &Line)| {
        let (before, rest) = line.code.split_once("mod ")?;
        let name = rest.trim_end().strip_suffix(';')?.trim();
        let is_start = before.trim_end().is_empty() || before.ends_with([' ', ')', ']']);
        (is_start && !line.is_off && !line.in_macro).then(|| Module {
            name: name.trim_start_matches("r#").to_string(),
            in_test: line.in_test,
            at,
        })
    };
    lines.iter().enumerate().filter_map(module).collect()
}

impl Project<'_> {
    /// Remembers the modules of a changed file, before and after the change: a deleted
    /// file is a test file if its old `mod x;` said so.
    pub fn learn(&self, path: &Path, old: &[Line], new: &[Line]) {
        let mut all = modules(new);
        for module in modules(old) {
            if !all.iter().any(|m| m.name == module.name) {
                all.push(module);
            }
        }
        self.modules.borrow_mut().insert(path.to_path_buf(), all);
    }

    /// Does only the test build have this file? Follows `mod x;` up to the crate root.
    pub fn is_test_module(&self, path: &Path) -> bool {
        let mut path = path.to_path_buf();
        for _ in 0..10 {
            let Some((name, parents)) = parents(&path) else {
                return false;
            };
            let declared = parents.into_iter().find_map(|parent| {
                let is_test = self.declares(&parent, &name)?;
                Some((parent, is_test))
            });
            match declared {
                Some((_, true)) => return true,
                Some((parent, false)) => path = parent,
                None => return false,
            }
        }
        false
    }

    /// Whether this file has `mod name;`, and whether that is only for tests.
    fn declares(&self, file: &Path, name: &str) -> Option<bool> {
        let mut known = self.modules.borrow_mut();
        let modules = known
            .entry(file.to_path_buf())
            .or_insert_with(|| modules(&lex::scan(&(self.read)(file))));
        let mut found = modules.iter().filter(|m| m.name == name).peekable();
        found.peek()?;
        Some(found.all(|module| module.in_test))
    }
}

/// The name of the module in this file, and the files that may have `mod name;`.
fn parents(path: &Path) -> Option<(String, Vec<PathBuf>)> {
    let folder = path.parent()?;
    let stem = path.file_stem()?.to_str()?;
    let (name, base) = match stem {
        "lib" | "main" => return None,
        "mod" => (folder.file_name()?.to_str()?, folder.parent()?),
        _ => (stem, folder),
    };
    let mut files: Vec<PathBuf> = ["mod.rs", "lib.rs", "main.rs"]
        .iter()
        .map(|file| base.join(file))
        .collect();
    if base.file_name().is_some() {
        files.push(base.with_extension("rs"));
    }
    files.retain(|file| file != path);
    Some((name.to_string(), files))
}

/// Where the file of `mod name;` can be.
pub fn places(parent: &Path, name: &str) -> Vec<PathBuf> {
    let is_root = ["lib", "main", "mod"].iter().any(|stem| {
        let is = |s: &std::ffi::OsStr| s == *stem;
        parent.file_stem().is_some_and(is)
    });
    let folder = if is_root {
        parent.parent().unwrap_or(Path::new("")).to_path_buf()
    } else {
        parent.with_extension("")
    };
    vec![
        folder.join(format!("{name}.rs")),
        folder.join(name).join("mod.rs"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_modules_up_to_the_root() {
        let files = [
            (
                "src/lib.rs",
                "pub mod a;\n#[cfg(test)]\nmod checks;\n#[cfg(test)] pub(crate) mod b;\nmod dir;",
            ),
            ("src/b.rs", "mod c;"),
            ("src/dir/mod.rs", "mod d;\n#[cfg(test)]\nmod e;"),
            ("src/dir/e/mod.rs", "mod f;"),
        ];
        let read = |path: &Path| {
            let file = files.iter().find(|(name, _)| Path::new(name) == path);
            file.map_or(String::new(), |(_, text)| text.to_string())
        };
        let project = Project {
            read: &read,
            rust_files: &|_| Vec::new(),
            modules: RefCell::default(),
        };
        for path in [
            "src/checks.rs",
            "src/checks/mod.rs",
            "src/b.rs",
            "src/b/c.rs",
            "src/dir/e/mod.rs",
            "src/dir/e/f.rs",
        ] {
            assert!(project.is_test_module(Path::new(path)), "{path}");
        }
        for path in ["src/lib.rs", "src/a.rs", "src/dir/d.rs", "src/x.rs", "a.rs"] {
            assert!(!project.is_test_module(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn knows_where_a_module_can_be() {
        let of = |parent: &str| places(Path::new(parent), "x");
        assert_eq!(
            of("src/lib.rs"),
            [Path::new("src/x.rs"), Path::new("src/x/mod.rs")]
        );
        assert_eq!(
            of("src/a.rs"),
            [Path::new("src/a/x.rs"), Path::new("src/a/x/mod.rs")]
        );
    }
}
