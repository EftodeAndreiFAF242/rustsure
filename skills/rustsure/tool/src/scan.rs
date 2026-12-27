//! Tells an agent what kind of project this is and which guide to read.

use crate::api;
use crate::git;
use crate::json::Json;
use crate::lex;
use std::collections::{BTreeMap, BTreeSet};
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

/// For every project, whatever it uses. Small models lose a whole round with it.
const ALWAYS: &str = "\
every Rust project
  - **`as` between number types** cuts bits off without a word, and the check reports it. Write `u32::try_from(n)`, or `u64::from(n)` where every value fits.
";

/// What the dependencies and the files say about a project.
#[derive(Default)]
struct Found {
    guides: BTreeSet<&'static str>,
    /// The guides for porting the other languages that are here, and their names.
    ports: BTreeMap<&'static str, &'static str>,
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
        git::walk(root, &mut |path| found.file(root, path));
        found
    }

    fn file(&mut self, root: &Path, path: &Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // Settings of a tool, like `vite.config.ts`, are not a program to port.
        let settings = name.contains(".config.") || name.ends_with(".d.ts");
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
            // The same files that `rustsure original` can call.
            Some("py" | "pyw") => {
                self.ports.insert("port-from-python.md", "Python");
            }
            Some("ts" | "mts" | "cts") if !settings => {
                self.ports.insert("port-from-typescript.md", "TypeScript");
            }
            Some("js" | "mjs" | "cjs") if !settings => {
                let guide = "port-from-typescript.md";
                if !self.ports.contains_key(guide) && is_program(root, path) {
                    self.ports.insert(guide, "JavaScript");
                }
            }
            _ => {}
        }
    }

    /// The most common mistakes of every guide, each under the title it is given.
    fn mistakes(&self, title: impl Fn(&str) -> String) -> String {
        let ports = self.ports.iter().map(|(guide, language)| {
            let title = title(guide);
            format!(
                "\n{title}   (if you port the {language} code)\n{}",
                most_often_wrong(guide)
            )
        });
        let guides = self.guides.iter();
        let guides = guides.map(|guide| format!("\n{}\n{}", title(guide), most_often_wrong(guide)));
        let all: String = ports.chain(guides).collect();
        format!("{ALWAYS}{all}")
    }
}

/// Is this JavaScript a program that somebody could port? In many Rust projects it is
/// the page of a website, the output of a build or a helper of a release.
fn is_program(root: &Path, path: &Path) -> bool {
    const FOLDERS: &[&str] = &[
        "assets", "bench", "benches", "build", "ci", "dist", "docs", "pkg", "public", "scripts",
        "static", "test", "tests", "vendor", "www",
    ];
    const PAGE: &[&str] = &[
        "document.",
        "window.",
        "wasm_bindgen",
        "__wbg",
        "addEventListener(",
    ];
    // A package with one of these is made for the browser.
    const FOR_PAGES: &[&str] = &[
        "react",
        "react-dom",
        "vue",
        "svelte",
        "preact",
        "solid-js",
        "next",
        "nuxt",
        "astro",
        "lit",
        "jquery",
        "@angular/core",
        "@tauri-apps/api",
    ];
    let folder = path.parent().unwrap_or(root);
    let inside = folder.strip_prefix(root).unwrap_or(folder);
    if inside
        .iter()
        .any(|part| FOLDERS.iter().any(|name| part == *name))
    {
        return false;
    }
    // A file of a megabyte was written by a tool.
    let small = path.metadata().is_ok_and(|data| data.len() < 1_000_000);
    let source = std::fs::read(path).ok().filter(|_| small);
    let source = String::from_utf8_lossy(&source.unwrap_or_default()).into_owned();
    if source.trim().is_empty() || PAGE.iter().any(|word| source.contains(word)) {
        return false;
    }
    let packages = folder
        .ancestors()
        .take_while(|above| above.starts_with(root));
    let package = packages
        .map(|above| above.join("package.json"))
        .find(|file| file.is_file());
    let package = package.and_then(|file| std::fs::read_to_string(file).ok());
    let package = package
        .and_then(|text| Json::parse(&text))
        .unwrap_or(Json::Null);
    let has = |name: &&str| {
        let lists = ["dependencies", "devDependencies"];
        lists
            .iter()
            .any(|list| !package.get(list).get(name).str().is_empty())
    };
    !FOR_PAGES.iter().any(has)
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
        let works = |cargo: &mut Command| {
            let out = cargo.args([tool, "--version"]).output();
            out.is_ok_and(|o| o.status.success())
        };
        // Only the toolchain of the project may have it, and this is no reason to download that.
        let own =
            |cargo: &mut Command| works(cargo.current_dir(root).env("RUSTUP_AUTO_INSTALL", "0"));
        works(&mut api::any_cargo()) || own(&mut Command::new("cargo"))
    });
    if tools.is_empty() {
        tools.push("none");
    }
    println!("  extra cargo tools: {}", tools.join(", "));

    let first = if found.guides.is_empty() && found.ports.is_empty() {
        ""
    } else {
        "read these guides before you write code. "
    };
    print!(
        "\n{first}What goes wrong most often:\n\n{}",
        found.mistakes(place)
    );
    Ok(())
}

/// For a prompt: the common mistakes, and the other languages in the project.
pub fn for_prompt(root: &Path) -> Result<(String, Vec<&'static str>), String> {
    let meta = api::metadata(root, &["--no-deps"])?;
    let found = Found::in_project(root, &meta);
    let title = |guide: &str| guide.trim_end_matches(".md").replace('-', " ");
    let languages = found.ports.values().copied();
    Ok((found.mistakes(title), languages.collect()))
}

/// The short list at the top of a guide. Fast agents skip the guide itself, so
/// the most important part comes to them. The tool is also published without the
/// guides, so it has a copy of the lists. `checks/skill.py` keeps the two the same.
fn most_often_wrong(guide: &str) -> String {
    let title = format!("# {guide}");
    include_str!("mistakes.md")
        .lines()
        .skip_while(|line| *line != title)
        .skip(1)
        .take_while(|line| !line.starts_with("# "))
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
