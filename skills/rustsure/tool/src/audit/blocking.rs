//! Finds calls that stop the whole worker thread when they run on an async runtime,
//! also behind an import: `use std::{fs, io};` and then `fs::read(..)`.

use crate::lex::{arguments, inside, Line};
use std::collections::HashMap;

/// Methods with such a name block, whatever they are called on.
const METHODS: &[&str] = &[".blocking_lock(", ".blocking_send(", ".blocking_recv("];

/// Full path, what may follow it, and the name for the report.
const CALLS: &[(&str, &[&str], &str)] = &[
    ("std::thread", &["sleep"], "std::thread::sleep"),
    ("std::io", &["stdin"], "std::io::stdin"),
    (
        "std::net::TcpStream",
        &["connect", "connect_timeout"],
        "std::net::TcpStream",
    ),
    ("std::process::Command", &["new"], "std::process::Command"),
    (
        "std::fs::File",
        &["open", "create", "create_new", "options"],
        "std::fs",
    ),
    ("std::fs::OpenOptions", &["new"], "std::fs"),
    ("std::fs::DirBuilder", &["new"], "std::fs"),
];

/// To ask what stdin is does not read from it.
const DOES_NOT_READ: &[&str] = &[".is_terminal(", ".as_raw_fd(", ".as_fd(", ".as_raw_handle("];

/// The short names in a file, and what each stands for. A name can come from two
/// imports, for example in two modules of one file.
pub struct Imports(HashMap<String, Vec<String>>);

impl Imports {
    pub fn of(lines: &[Line]) -> Imports {
        let mut imports = Imports(HashMap::new());
        let mut open: Option<String> = None;
        // Code outside of tests cannot use what a test module imports.
        for line in lines.iter().filter(|line| !line.in_test) {
            let code = line.code.trim();
            let start = code.strip_prefix("use ").or_else(|| {
                let (visible, rest) = code.split_once(" use ")?;
                visible.starts_with("pub").then_some(rest)
            });
            let text = match (&mut open, start) {
                (Some(text), _) => {
                    text.push(' ');
                    text.push_str(code);
                    text
                }
                (None, Some(start)) => open.insert(start.to_string()),
                (None, None) => continue,
            };
            if let Some((tree, _)) = text.split_once(';') {
                imports.add("", tree);
                open = None;
            }
        }
        imports
    }

    /// `std::{fs, io::{self, Read}}`
    fn add(&mut self, prefix: &str, tree: &str) {
        for part in arguments(tree) {
            if let Some((head, rest)) = part.split_once('{') {
                self.add(&format!("{prefix}{}", head.trim()), inside(rest));
                continue;
            }
            let (path, name) = part.split_once(" as ").unwrap_or((part, ""));
            let path = format!("{prefix}{}", path.trim());
            let path = path.trim_start_matches("::").trim_end_matches("::self");
            let last = path.rsplit("::").next().unwrap_or(path);
            let name = if name.is_empty() { last } else { name.trim() };
            let paths = self.0.entry(name.to_string()).or_default();
            paths.push(path.to_string());
        }
    }

    /// Everything that a path can mean.
    fn resolve(&self, path: &str) -> Vec<String> {
        let path = path.trim_start_matches("::");
        let (first, rest) = path.split_once("::").unwrap_or((path, ""));
        let full = |start: &String| match rest {
            "" => start.clone(),
            _ => format!("{start}::{rest}"),
        };
        match self.0.get(first) {
            Some(starts) => starts.iter().map(full).collect(),
            // Most often from `use super::*`. Only std has these two.
            None if matches!(path, "thread::sleep" | "io::stdin") => vec![format!("std::{path}")],
            None => vec![path.to_string()],
        }
    }

    /// The name of a call on line `i` that blocks.
    pub fn blocking_call(&self, lines: &[Line], i: usize) -> Option<&'static str> {
        let code = lines[i].code.as_str();
        if let Some(method) = METHODS.iter().find(|name| code.contains(*name)) {
            return Some(method.trim_matches(&['.', '('][..]));
        }
        if code.trim_start().starts_with("use ") {
            return None;
        }
        paths(code).into_iter().find_map(|(at, path)| {
            let after = &code[at + path.len()..];
            let is_function = path.contains("::") && !after.starts_with("::");
            if !is_function && !after.starts_with('(') {
                return None;
            }
            let meanings = self.resolve(path);
            let first = blocks(meanings.first()?)?;
            // Two meanings, and one of them is fine: rather miss it than cry wolf.
            let certain = meanings.iter().all(|path| blocks(path).is_some());
            let asks =
                path.ends_with("stdin") && does_not_read(&code[..at], after, &lines[i + 1..]);
            (certain && !asks).then_some(first)
        })
    }
}

fn does_not_read(before: &str, after: &str, below: &[Line]) -> bool {
    let next = after.trim_start_matches("()").trim();
    let next = match below.iter().find(|line| !line.code.trim().is_empty()) {
        Some(line) if next.is_empty() => line.code.trim(),
        _ => next,
    };
    before.ends_with("is_terminal(&") || DOES_NOT_READ.iter().any(|call| next.starts_with(call))
}

fn blocks(path: &str) -> Option<&'static str> {
    if path.starts_with("reqwest::blocking") {
        return Some("reqwest::blocking");
    }
    let (owner, name) = path.rsplit_once("::")?;
    // All functions of `std::fs` block. Types such as `Metadata` do not.
    if owner == "std::fs" && name.starts_with(|c: char| c.is_lowercase()) {
        return Some("std::fs");
    }
    let mut calls = CALLS.iter();
    calls
        .find(|(start, names, _)| *start == owner && names.contains(&name))
        .map(|(_, _, label)| *label)
}

/// The paths in a line, such as `std::fs::read`, and where they start. Methods and
/// function names behind `fn` are no paths.
fn paths(code: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, c) in code.char_indices().chain([(code.len(), ' ')]) {
        let continues = c.is_alphanumeric()
            || c == '_'
            || c == ':' && (code[at..].starts_with("::") || code[..at].ends_with(':'));
        if continues {
            start.get_or_insert(at);
        } else if let Some(from) = start.take() {
            let before = code[..from].trim_end();
            if !before.ends_with('.') && !before.ends_with("fn") {
                found.push((from, code[from..at].trim_end_matches(':')));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex;

    fn found(source: &str) -> Vec<(usize, &'static str)> {
        let lines = lex::scan(source);
        let imports = Imports::of(&lines);
        let calls =
            (0..lines.len()).filter_map(|i| Some((i + 1, imports.blocking_call(&lines, i)?)));
        calls.collect()
    }

    #[test]
    fn follows_imports_of_every_shape() {
        for import in [
            "use std::fs;",
            "pub(crate) use std::fs;",
            "use std::{fs, io};",
            "use std::fs::{self, File};",
            "use ::std::{io::{self, Read}, fs};",
        ] {
            assert_eq!(
                found(&format!("{import}\nfs::read(a)")).len(),
                1,
                "{import}"
            );
        }
        let lines = "use std::{\n    collections::HashMap,\n    fs,\n    io::{self, Read},\n};\nfs::read(a);";
        assert_eq!(found(lines), [(6, "std::fs")]);
        for source in [
            "use std::fs as disk;\ndisk::read(a);",
            "use std::fs::read_to_string;\nread_to_string(a)?;",
            "use std::thread::sleep;\nsleep(a);",
            "use std::process::Command;\nCommand::new(a);",
            "use std::fs::File;\nlet f = File::open(a);",
            "use std::fs;\nlet f = a.map(fs::read);",
            "// no import, so from `super::*`\nthread::sleep(a);",
        ] {
            assert_eq!(found(source).len(), 1, "{source}");
        }
    }

    #[test]
    fn leaves_the_async_versions_and_plain_names_alone() {
        for source in [
            "use tokio::{fs, io};\nfs::read(a); io::stdin();",
            "use tokio::fs;\n#[cfg(test)]\nmod t {\n    use std::fs;\n}\nfs::read(a);",
            // Which of the two? Not certain, so quiet.
            "use tokio::fs;\nfs::read(a);\nmod b {\n    use std::fs;\n}",
            "tokio::io::stdin(); tokio::fs::read(a);",
            "use std::fs;\nlet a: fs::Metadata = b; let p = fs::Permissions::from_mode(c);",
            "let a: std::fs::File = b.into_std().await;",
            "let a = std::net::TcpStream::from(b);",
            "use std::fs::read;\na.read(b); fn read(c: C) {}",
            "use std::{fs, thread};",
        ] {
            assert_eq!(found(source), [], "{source}");
        }
    }

    #[test]
    fn only_reading_from_stdin_blocks() {
        for source in [
            "std::io::stdin().is_terminal()",
            "io::stdin()\n    // what is it?\n    .is_terminal()",
            "IsTerminal::is_terminal(&std::io::stdin())",
        ] {
            assert_eq!(found(source), [], "{source}");
        }
        let both = "if io::stdin().is_terminal() { io::stdin().read_line(&mut a)?; }";
        assert_eq!(found(both), [(1, "std::io::stdin")]);
        let both = "let a = std::io::stdin().is_terminal();\nstd::io::stdin().read_line(&mut b)?;";
        assert_eq!(found(both), [(2, "std::io::stdin")]);
    }
}
