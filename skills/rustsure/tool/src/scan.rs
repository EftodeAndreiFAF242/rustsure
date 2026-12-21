//! Tells an agent what kind of project this is and which guide to read.

use crate::api;
use crate::git;
use crate::lex;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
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

pub fn run(root: &Path) -> Result<(), String> {
    let meta = api::metadata(root, &["--no-deps"])?;
    let mut guides = BTreeSet::new();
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
        let mut deps = Vec::new();
        for d in p.get("dependencies").list() {
            let name = d.get("name").str();
            deps.push(format!(
                "{name} {}",
                d.get("req").str().trim_start_matches('^')
            ));
            for (names, guide) in GUIDES {
                if names
                    .iter()
                    .any(|n| name == *n || (n.ends_with('-') && name.starts_with(n)))
                {
                    guides.insert(*guide);
                }
            }
        }
        if !deps.is_empty() {
            println!("    deps: {}", deps.join(", "));
        }
    }

    let (mut tests, mut unsafes) = (0, 0);
    let mut others = BTreeSet::new();
    git::walk(root, &mut |path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match path.extension().and_then(|e| e.to_str()) {
            Some("rs") => {
                let source = std::fs::read_to_string(path).unwrap_or_default();
                for line in lex::scan(&source) {
                    tests +=
                        usize::from(line.code.contains("test]") || line.code.contains("::test("));
                    unsafes += usize::from(line.code.contains("unsafe {"));
                    if line.code.contains("#![no_std]") {
                        guides.insert("low-level.md");
                    }
                }
            }
            Some("py") => {
                others.insert(("Python", "port-from-python.md"));
            }
            Some("ts" | "tsx") if !name.ends_with(".d.ts") => {
                others.insert(("TypeScript", "port-from-typescript.md"));
            }
            _ => {}
        }
    });
    println!("  about {tests} tests, {unsafes} unsafe blocks");
    let tools: Vec<&str> = [
        ("nextest", "nextest"),
        ("miri", "miri"),
        ("deny", "deny"),
        ("audit", "audit"),
    ]
    .iter()
    .filter(|(sub, _)| {
        Command::new("cargo")
            .args([sub, "--version"])
            .current_dir(root)
            .output()
            .is_ok_and(|o| o.status.success())
    })
    .map(|(_, name)| *name)
    .collect();
    println!(
        "  extra cargo tools: {}",
        if tools.is_empty() {
            "none".into()
        } else {
            tools.join(", ")
        }
    );
    if guides.is_empty() && others.is_empty() {
        return Ok(());
    }
    println!("\nread these guides before you write code. What goes wrong most often:");
    for (language, guide) in others {
        println!("\n{}   (if you port the {language} code)", place(guide));
        print!("{}", most_often_wrong(guide));
    }
    for guide in guides {
        println!("\n{}", place(guide));
        print!("{}", most_often_wrong(guide));
    }
    Ok(())
}

/// The short list at the top of a guide. Fast agents skip the guide itself, so
/// the most important part comes to them.
fn most_often_wrong(guide: &str) -> String {
    let text = std::fs::read_to_string(guide_path(guide)).unwrap_or_default();
    text.lines()
        .skip_while(|line| *line != "## Most often wrong")
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| !line.is_empty())
        .map(|line| format!("  {line}\n"))
        .collect()
}

fn guide_path(guide: &str) -> PathBuf {
    let references = Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("references");
    references.join(guide)
}

/// Full path of a guide. The tool is built from inside the skill folder, so the
/// guides are next to it, unless it was installed on its own.
fn place(guide: &str) -> String {
    let path = guide_path(guide);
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
