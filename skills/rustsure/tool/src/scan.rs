//! Tells an agent what kind of project this is and which guide to read.

use crate::api;
use crate::git;
use crate::json::Json;
use crate::lex;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// Dependency name (or start of a name) and the guide that covers it.
const GUIDES: &[(&[&str], &str)] = &[
    (
        &[
            "axum",
            "actix-web",
            "rocket",
            "warp",
            "tonic",
            "hyper",
            "sqlx",
            "diesel",
            "sea-orm",
            "tower-http",
        ],
        "web-backend.md",
    ),
    (&["tokio", "smol", "async-std", "futures"], "async.md"),
    (
        &["clap", "argh", "lexopt", "ratatui", "indicatif"],
        "cli.md",
    ),
    (
        &[
            "libc",
            "windows-sys",
            "bindgen",
            "cc",
            "cxx",
            "embassy-",
            "cortex-m",
            "embedded-hal",
            "pyo3",
            "napi",
        ],
        "low-level.md",
    ),
];

/// What the dependencies and the files say about a project.
#[derive(Default)]
struct Found {
    guides: BTreeSet<&'static str>,
    /// Other languages next to the Rust code, and the guide for porting them.
    ports: BTreeSet<(&'static str, &'static str)>,
    tests: usize,
    unsafes: usize,
}

impl Found {
    fn in_project(root: &Path, meta: &Json) -> Found {
        let mut found = Found::default();
        for p in meta.get("packages").list() {
            for d in p.get("dependencies").list() {
                let name = d.get("name").str();
                let is = |n: &&str| name == *n || (n.ends_with('-') && name.starts_with(n));
                for (names, guide) in GUIDES {
                    if names.iter().any(is) {
                        found.guides.insert(guide);
                    }
                }
            }
        }
        git::walk(root, &mut |path| found.file(path));
        found
    }

    fn file(&mut self, path: &Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match path.extension().and_then(|e| e.to_str()) {
            Some("rs") => {
                let source = std::fs::read_to_string(path).unwrap_or_default();
                for line in lex::scan(&source) {
                    let test = line.code.contains("test]") || line.code.contains("::test(");
                    self.tests += usize::from(test);
                    self.unsafes += usize::from(line.code.contains("unsafe {"));
                    if line.code.contains("#![no_std]") {
                        self.guides.insert("low-level.md");
                    }
                }
            }
            Some("py") => {
                self.ports.insert(("Python", "port-from-python.md"));
            }
            Some("ts" | "tsx") if !name.ends_with(".d.ts") => {
                self.ports.insert(("TypeScript", "port-from-typescript.md"));
            }
            _ => {}
        }
    }

    /// The most common mistakes of every guide, each under the title it is given.
    fn mistakes(&self, title: impl Fn(&str) -> String) -> String {
        let ports = self.ports.iter().map(|(language, guide)| {
            let title = title(guide);
            format!(
                "\n{title}   (if you port the {language} code)\n{}",
                most_often_wrong(guide)
            )
        });
        let guides = self.guides.iter();
        let guides = guides.map(|guide| format!("\n{}\n{}", title(guide), most_often_wrong(guide)));
        ports.chain(guides).collect()
    }
}

pub fn run(root: &Path) -> Result<(), String> {
    let meta = api::metadata(root, &["--no-deps"])?;
    println!("workspace {}", root.display());
    for p in meta.get("packages").list() {
        let msrv = p.get("rust_version").str();
        println!(
            "  {} {}  edition {}{}",
            p.get("name").str(),
            p.get("version").str(),
            p.get("edition").str(),
            if msrv.is_empty() {
                String::new()
            } else {
                format!("  rust-version {msrv}")
            }
        );
        let deps = p.get("dependencies").list().iter().map(|d| {
            let version = d.get("req").str().trim_start_matches('^');
            format!("{} {version}", d.get("name").str())
        });
        let deps: Vec<String> = deps.collect();
        if !deps.is_empty() {
            println!("    deps: {}", deps.join(", "));
        }
    }

    let found = Found::in_project(root, &meta);
    println!(
        "  about {} tests, {} unsafe blocks",
        found.tests, found.unsafes
    );
    let mut tools = vec!["nextest", "miri", "deny", "audit"];
    tools.retain(|tool| {
        Command::new("cargo")
            .args([tool, "--version"])
            .current_dir(root)
            .output()
            .is_ok_and(|o| o.status.success())
    });
    if tools.is_empty() {
        tools.push("none");
    }
    println!("  extra cargo tools: {}", tools.join(", "));

    let mistakes = found.mistakes(place);
    if !mistakes.is_empty() {
        print!(
            "\nread these guides before you write code. What goes wrong most often:\n{mistakes}"
        );
    }
    Ok(())
}

/// For a prompt: the common mistakes, and the other languages in the project.
pub fn for_prompt(root: &Path) -> Result<(String, Vec<&'static str>), String> {
    let meta = api::metadata(root, &["--no-deps"])?;
    let found = Found::in_project(root, &meta);
    let title = |guide: &str| guide.trim_end_matches(".md").replace('-', " ");
    let languages = found.ports.iter().map(|(language, _)| *language);
    Ok((found.mistakes(title), languages.collect()))
}

/// The short list at the top of a guide. Fast agents skip the guide itself, so
/// the most important part comes to them.
fn most_often_wrong(guide: &str) -> String {
    let text = match guide {
        "web-backend.md" => include_str!("../../references/web-backend.md"),
        "async.md" => include_str!("../../references/async.md"),
        "cli.md" => include_str!("../../references/cli.md"),
        "low-level.md" => include_str!("../../references/low-level.md"),
        "port-from-python.md" => include_str!("../../references/port-from-python.md"),
        "port-from-typescript.md" => include_str!("../../references/port-from-typescript.md"),
        _ => "",
    };
    text.lines()
        .skip_while(|line| *line != "## Most often wrong")
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| !line.is_empty())
        .map(|line| format!("  {line}\n"))
        .collect()
}

/// Full path of a guide. The tool is built from inside the skill folder, so the
/// guides are next to it, unless it was installed on its own.
fn place(guide: &str) -> String {
    let references = Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("references");
    let path = references.join(guide);
    if path.exists() {
        path.display().to_string()
    } else {
        format!("https://github.com/EftodeAndreiFAF242/rustsure/blob/main/skills/rustsure/references/{guide}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_guide_that_scan_names_has_its_list() {
        let ports = ["port-from-python.md", "port-from-typescript.md"];
        for guide in GUIDES.iter().map(|(_, guide)| *guide).chain(ports) {
            let lines = most_often_wrong(guide).lines().count();
            assert!((4..=8).contains(&lines), "{guide}: {lines} lines");
        }
    }
}
