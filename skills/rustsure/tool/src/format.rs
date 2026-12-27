//! Is the changed code formatted? Many projects have files that never were, and
//! those are not the fault of this change.

use crate::api;
use crate::git::{self, Diff};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub enum Found {
    /// The number of old files that are not formatted.
    Fine(usize),
    Badly {
        /// Formatted before this change, or new.
        files: Vec<String>,
        old: usize,
        edition: String,
    },
    Unknown(String),
}

pub fn look(root: &Path, base: Option<&str>, diff: &Diff) -> Result<Found, String> {
    let out = Command::new("cargo")
        .args(["fmt", "--all", "--check", "--", "-l"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("could not run cargo fmt: {e}"))?;
    if out.status.success() {
        return Ok(Found::Fine(0));
    }
    let said = String::from_utf8_lossy(&out.stderr);
    // The second one is what cargo from a Linux package says.
    if said.contains("is not installed") || said.contains("no such command") {
        let advice = "rustfmt is not installed (rustup component add rustfmt)";
        return Ok(Found::Unknown(advice.into()));
    }
    let names = String::from_utf8_lossy(&out.stdout);
    let mut files: Vec<String> = names.lines().filter_map(|l| inside(root, l)).collect();
    let listed = files.len();
    // Rustfmt wants a line break in an empty file. Nobody has to care.
    files.retain(|file| !is_blank(&root.join(file)));
    if files.is_empty() && listed > 0 {
        return Ok(Found::Fine(0));
    }
    if files.is_empty() {
        // Broken code shows up in the lint stage. Here it can also be a module that
        // the build script writes.
        let why = said.lines().find(|line| !line.starts_with("Warning"));
        let why = why.unwrap_or("it gives no reason").trim();
        return Ok(Found::Unknown(format!("rustfmt cannot read this: {why}")));
    }

    let packages = packages(root)?;
    let edition = |file: &str| {
        let path = root.join(file);
        let around = packages.iter().filter(|(dir, _)| path.starts_with(dir));
        let nearest = around.max_by_key(|(dir, _)| dir.components().count());
        nearest.map_or("2021", |(_, edition)| edition)
    };
    let start = git::start(root, base).map(|(_, commit)| commit);
    let (mut bad, mut new, mut old) = (Vec::new(), Vec::new(), 0);
    for file in files {
        let path = Path::new(&file);
        let changed = diff.changes.iter().any(|c| c.path == path);
        let before = match &start {
            Ok(commit) if changed => git::content(root, commit, path),
            _ => None,
        };
        match before {
            _ if !changed => old += 1,
            None => new.push(file),
            Some(text) if is_formatted(root, path, &text, edition(&file)) => bad.push(file),
            Some(_) => old += 1,
        }
    }
    // A new file looks like the others. If those do not follow rustfmt, it need not.
    if 2 * old <= old_files(root, diff) {
        bad.append(&mut new);
    }
    let Some(first) = bad.first() else {
        return Ok(Found::Fine(old + new.len()));
    };
    let edition = edition(first).to_string();
    Ok(Found::Badly {
        files: bad,
        old,
        edition,
    })
}

/// The name that git uses. Rustfmt prints the full path, on Windows as `\\?\C:\...`.
fn inside(root: &Path, line: &str) -> Option<String> {
    let root = root.canonicalize().unwrap_or_else(|_| root.into());
    let path = Path::new(line.trim()).strip_prefix(&root).ok()?;
    Some(path.to_string_lossy().replace('\\', "/"))
}

/// The folder and the edition of each package.
fn packages(root: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let meta = api::metadata(root, &["--no-deps"])?;
    let packages = meta.get("packages").list().iter();
    let of = |p: &crate::json::Json| {
        let manifest = Path::new(p.get("manifest_path").str());
        let folder = manifest.parent().unwrap_or(root).to_path_buf();
        (folder, p.get("edition").str().to_string())
    };
    Ok(packages.map(of).collect())
}

fn is_blank(file: &Path) -> bool {
    std::fs::read(file).is_ok_and(|text| text.iter().all(u8::is_ascii_whitespace))
}

fn old_files(root: &Path, diff: &Diff) -> usize {
    let mut count = 0;
    git::walk(root, &mut |path| {
        let name = path.strip_prefix(root).unwrap_or(path);
        let is_new = diff.changes.iter().any(|c| c.is_new && c.path == name);
        count += usize::from(path.extension().is_some_and(|e| e == "rs") && !is_new);
    });
    count
}

/// True also if there is no way to know.
fn is_formatted(root: &Path, file: &Path, text: &[u8], edition: &str) -> bool {
    let program = std::env::var_os("RUSTFMT").unwrap_or_else(|| "rustfmt".into());
    let child = Command::new(program)
        .args(["--check", "--edition", edition])
        // It looks for its settings from here upwards.
        .current_dir(root.join(file).parent().unwrap_or(root))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return true };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(text).is_err() {
            return true;
        }
    }
    // With text from a pipe the exit code is 0 in any case.
    let out = child.wait_with_output();
    out.map_or(true, |out| out.status.success() && out.stdout.is_empty())
}
