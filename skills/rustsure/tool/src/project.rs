//! Finds the project: the folder of the workspace. The compiler reports paths from
//! there, so everything works from there.

use crate::api;
use crate::audit::counted;
use crate::git;
use std::path::{Path, PathBuf};

/// Asks cargo, which may first install the toolchain that the project wants.
pub fn root(dir: &Path) -> Result<PathBuf, String> {
    manifest_above(&folder(dir)?)?; // its message says more than the one of cargo
    let meta = api::metadata(dir, &["--no-deps"])?;
    Ok(PathBuf::from(meta.get("workspace_root").str()))
}

/// Reads only the files. The audit builds nothing, so it must not download a compiler,
/// and it does not need one.
pub fn root_without_cargo(dir: &Path) -> Result<PathBuf, String> {
    let manifest = manifest_above(&folder(dir)?)?;
    let package = manifest.parent().unwrap_or(&manifest).to_path_buf();
    let text = read(&manifest);
    if has_section(&text, "workspace") {
        return Ok(package);
    }
    if let Some(elsewhere) = value(&text, "package", "workspace") {
        return folder(&package.join(elsewhere.trim_matches('"')));
    }
    for folder in package.ancestors().skip(1) {
        let text = read(&folder.join("Cargo.toml"));
        if has_section(&text, "workspace") && !excludes(folder, &text, &package) {
            return Ok(folder.into());
        }
    }
    Ok(package)
}

fn folder(dir: &Path) -> Result<PathBuf, String> {
    let full = dir.canonicalize().ok().filter(|full| full.is_dir());
    let full = full.ok_or_else(|| format!("there is no folder `{}`", dir.display()))?;
    // Windows answers with `\\?\C:\...`, which git does not take.
    let text = full.to_string_lossy();
    let plain = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).into(),
    };
    Ok(if cfg!(windows) { plain.into() } else { full })
}

fn manifest_above(dir: &Path) -> Result<PathBuf, String> {
    let mut all = dir.ancestors().map(|folder| folder.join("Cargo.toml"));
    all.find(|file| file.is_file()).ok_or_else(|| {
        let mut below = Vec::new();
        git::walk(dir, &mut |file| {
            if file.ends_with("Cargo.toml") {
                let folder = file.parent().and_then(|f| f.strip_prefix(dir).ok());
                below.extend(folder.map(|f| f.to_string_lossy().replace('\\', "/")));
            }
        });
        below.sort_by_key(|folder| folder.matches('/').count());
        let advice = match below.first() {
            Some(first) => format!(
                ". There {} below it. Name one, for example: --dir {first}",
                match below.len() {
                    1 => "is 1 project".into(),
                    n => format!("are {}", counted(n, "project")),
                }
            ),
            None => ". For a new project, run `cargo init` first".into(),
        };
        format!("no Cargo.toml in `{}` or above it{advice}", dir.display())
    })
}

fn read(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

/// The text of `[name]`, without comments.
fn section(text: &str, name: &str) -> String {
    let mut inside = false;
    let mut out = String::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') && line.ends_with(']') && !line.contains(['"', ',']) {
            inside = line.trim_matches(&['[', ']'][..]).trim() == name;
        } else if inside {
            out += line;
            out.push('\n');
        }
    }
    out
}

fn has_section(text: &str, name: &str) -> bool {
    let mut lines = text.lines().map(str::trim);
    lines.any(|line| {
        let name_of = line.strip_prefix('[').and_then(|l| l.split_once(']'));
        name_of.is_some_and(|(found, _)| {
            let found = found.trim();
            found == name || found.starts_with(&format!("{name}."))
        })
    })
}

/// The text of a key, over several lines if it is a list.
fn value(text: &str, of: &str, key: &str) -> Option<String> {
    let text = section(text, of);
    let mut lines = text.lines();
    let mut found = lines.find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().to_string())
    })?;
    while found.starts_with('[') && !found.contains(']') {
        found += lines.next()?;
    }
    Some(found)
}

fn excludes(workspace: &Path, text: &str, package: &Path) -> bool {
    let list = value(text, "workspace", "exclude").unwrap_or_default();
    let mut names = list.split('"').skip(1).step_by(2);
    names.any(|name| package.starts_with(workspace.join(name.trim_end_matches('/'))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_workspace_leaves_out() {
        let text = "[package]\nname = \"a\" # [workspace]\n[workspace]\nmembers = [\"x\"]\nexclude = [\n  \"fuzz\", # by hand\n  \"tools/old/\",\n]\n[workspace.package]\nedition = \"2021\"\n";
        let root = Path::new("root");
        for (folder, out) in [
            ("fuzz", true),
            ("tools/old/a", true),
            ("x", false),
            ("fuzzy", false),
        ] {
            assert_eq!(excludes(root, text, &root.join(folder)), out, "{folder}");
        }
        assert_eq!(value(text, "package", "name").as_deref(), Some("\"a\""));
        assert!(has_section(text, "workspace") && !has_section(text, "lib"));
        assert!(has_section("[workspace.package]\n", "workspace"));
        assert!(!has_section("# [workspace]\n[workspaces]\n", "workspace"));
    }
}
