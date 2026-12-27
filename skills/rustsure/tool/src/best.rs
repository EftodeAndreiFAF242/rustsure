//! Remembers the best state of the work, so that a bad round cannot spoil it.

use crate::git::Diff;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// How far the work is. A later one in this order is better.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Quality {
    Broken { errors: usize },
    Compiles { failed_tests: usize },
    Passes,
}

impl Quality {
    pub fn of(code: u8, report: &str) -> Quality {
        let stage = |start: &str| {
            let mut lines = report.lines();
            lines.find_map(|line| line.trim_start().strip_prefix(start))
        };
        let lint = stage("FAIL  lint    ").and_then(|text| text.split_once(" error"));
        if let Some(errors) = lint.and_then(|(count, _)| count.parse().ok()) {
            return Quality::Broken { errors };
        }
        if code == 0 {
            return Quality::Passes;
        }
        // Cargo.toml is wrong or gone, so nothing could be compiled.
        if code > 2 || stage("FAIL  build   ").is_some() {
            return Quality::Broken { errors: usize::MAX };
        }
        // "5 passed, 3 failed", or a sentence about a test that never ends. A crash
        // leaves "0 failed", but nobody knows how many tests did not run.
        let failed_tests = stage("FAIL  test    ").map_or(0, |text| {
            let mut parts = text.split(", ");
            let count = parts.find_map(|part| part.strip_suffix(" failed")?.parse().ok());
            count.filter(|n| *n > 0).unwrap_or(usize::MAX)
        });
        Quality::Compiles { failed_tests }
    }

    pub fn is_worse_than(self, other: Quality) -> bool {
        use Quality::*;
        match (self, other) {
            // A few more errors are normal while something is being rebuilt.
            (Broken { errors: now }, Broken { errors: then }) => {
                now > then.saturating_mul(3).saturating_add(5)
            }
            (Compiles { failed_tests: now }, Compiles { failed_tests: then }) => now > then,
            (Broken { .. }, _) | (Compiles { .. }, Passes) => true,
            _ => false,
        }
    }
}

/// Bigger files are not kept in memory. No source file comes near this.
const MOST_BYTES: u64 = 10_000_000;

/// A file as it was at one moment.
#[derive(Clone, PartialEq, Debug)]
pub enum Content {
    Missing,
    Kept(Vec<u8>),
    /// Too big to keep: its size and its date, to see that it changed.
    Big(u64, Option<SystemTime>),
}

impl Content {
    pub fn read(file: &Path) -> Content {
        match std::fs::metadata(file) {
            Ok(about) if about.len() > MOST_BYTES => {
                Content::Big(about.len(), about.modified().ok())
            }
            _ => std::fs::read(file).map_or(Content::Missing, Content::Kept),
        }
    }

    /// As git would check it out, with the line ends of this system.
    pub fn in_commit(root: &Path, commit: &str, path: &Path) -> Content {
        let name = path.to_string_lossy().replace('\\', "/");
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["cat-file", "--filters", &format!("{commit}:./{name}")])
            .output();
        match out {
            Ok(out) if out.status.success() => Content::Kept(out.stdout),
            _ => Content::Missing,
        }
    }
}

/// Every changed file with its content.
pub type Files = Vec<(PathBuf, Content)>;

pub fn files(root: &Path, diff: &Diff) -> Files {
    let paths = diff.changes.iter().map(|change| change.path.clone());
    paths
        .map(|path| (path.clone(), Content::read(&root.join(path))))
        .collect()
}

/// Work of the user in hidden files, such as `.github/workflows/ci.yml`. The check leaves
/// them out, but `git reset --hard` does not.
pub fn hidden_work(root: &Path, base: &str) -> Files {
    let changed = ["diff", "--name-only", "--relative", "-z", base];
    let new = ["ls-files", "--others", "--exclude-standard", "-z"];
    let names = |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(root).args(args).output();
        let out = out.map_or_else(|_| Vec::new(), |out| out.stdout);
        String::from_utf8_lossy(&out).into_owned()
    };
    let all = names(&changed) + &names(&new);
    let is_hidden = |name: &&str| name.split('/').any(|part| part.starts_with('.'));
    let files = all.split('\0').filter(is_hidden);
    files
        .map(|name| (PathBuf::from(name), Content::read(&root.join(name))))
        .collect()
}

pub struct Best {
    /// How the check ended.
    pub code: u8,
    pub quality: Quality,
    pub report: String,
    files: Files,
}

impl Best {
    pub fn remember(root: &Path, diff: &Diff, code: u8, report: &str) -> Result<Best, String> {
        let files = files(root, diff);
        // Also on the disk, for somebody who stops this program in the middle of a bad round.
        let copy = root.join(FOLDER).join("best");
        std::fs::remove_dir_all(&copy).ok();
        write_all(&copy, &files)?;
        Ok(Best {
            code,
            quality: Quality::of(code, report),
            report: report.into(),
            files,
        })
    }

    pub fn restore(&self, root: &Path, now: &Diff, base: Option<&str>) -> Result<(), String> {
        restore(root, &self.files, now, base)
    }
}

/// Where everything goes that is not part of the project.
const FOLDER: &str = "target/rustsure";

/// Makes the build folder, if this project was never built. Cargo marks it, but only when
/// cargo itself makes it. Without the mark, the copies in it look like changes.
pub fn build_folder(root: &Path) -> Result<(), String> {
    let folder = root.join("target");
    if folder.exists() {
        return Ok(());
    }
    let mark = "Signature: 8a477f597d28d172789f06886806bc55\n";
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(folder.join("CACHEDIR.TAG"), mark))
        .map_err(|e| format!("could not make {}: {e}", folder.display()))
}

fn write(file: &Path, content: &[u8]) -> Result<(), String> {
    // The folder may be gone as well.
    let folder = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(file, content))
        .map_err(|e| format!("could not write {}: {e}", file.display()))
}

pub fn write_all(folder: &Path, files: &Files) -> Result<(), String> {
    for (path, content) in files {
        if let Content::Kept(content) = content {
            write(&folder.join(path), content)?;
        }
    }
    Ok(())
}

/// Copies what the user has not committed. Every run gets a folder of its own, because the
/// copy of the last one may be the only one. Returns its name.
pub fn copy_for_user(root: &Path, files: &Files) -> Result<String, String> {
    let names = (1..).map(|n| format!("{FOLDER}/before-{n}"));
    let mut free = names.skip_while(|name| root.join(name).exists());
    let name = free.next().unwrap_or_default();
    write_all(&root.join(&name), files)?;
    Ok(name)
}

/// Brings the files back. What is there now moves to `target/rustsure/taken-back`.
/// Without a commit as `base`, `wanted` has every file of the project.
fn restore(root: &Path, wanted: &Files, now: &Diff, base: Option<&str>) -> Result<(), String> {
    let mut paths: BTreeSet<&PathBuf> = now.changes.iter().map(|change| &change.path).collect();
    paths.extend(wanted.iter().map(|(path, _)| path));
    for path in paths {
        let file = root.join(path);
        let failed = |e: std::io::Error| format!("could not restore {}: {e}", file.display());
        let content = match (wanted.iter().find(|(known, _)| known == path), base) {
            (Some((_, content)), _) => content.clone(),
            (None, Some(base)) => Content::in_commit(root, base, path),
            (None, None) => Content::Missing,
        };
        let current = Content::read(&file);
        if current == content || matches!(content, Content::Big(..)) {
            continue;
        }
        if current != Content::Missing {
            let copy = root.join(FOLDER).join("taken-back").join(path);
            std::fs::create_dir_all(copy.parent().unwrap_or(root)).map_err(failed)?;
            std::fs::copy(&file, copy).map_err(failed)?;
        }
        match content {
            Content::Kept(content) => write(&file, &content)?,
            _ => std::fs::remove_file(&file).map_err(failed)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(failed_tests: usize) -> Quality {
        Quality::Compiles { failed_tests }
    }

    #[test]
    fn reads_the_quality_from_a_report() {
        let broken = "  ok    fmt\n  FAIL  lint    12 errors\n";
        assert_eq!(Quality::of(1, broken), Quality::Broken { errors: 12 });
        let warnings = "  FAIL  lint    2 new warnings\n  ok    test    5 passed\n";
        assert_eq!(Quality::of(1, warnings), failed(0));
        let tests =
            "  ok    lint    0 new warnings\n  FAIL  test    5 passed, 3 failed, 1 ignored\n";
        assert_eq!(Quality::of(1, tests), failed(3));
        let hangs = "  FAIL  test    no output for 65 s, so it was stopped. Still running: a\n";
        assert_eq!(Quality::of(1, hangs), failed(usize::MAX));
        let crash = "  FAIL  test    3 passed, 0 failed\n";
        assert_eq!(Quality::of(1, crash), failed(usize::MAX));
        let nothing = Quality::Broken { errors: usize::MAX };
        let manifest = "  FAIL  build   cargo stopped before compiling this project\n";
        assert_eq!(Quality::of(1, manifest), nothing);
        assert_eq!(Quality::of(3, "rustsure: error: unclosed table"), nothing);
        assert_eq!(Quality::of(0, "verdict: PASS"), Quality::Passes);
    }

    #[test]
    fn only_a_clear_step_back_is_worse() {
        let broken = |errors| Quality::Broken { errors };
        assert!(broken(80).is_worse_than(broken(1)) && !broken(6).is_worse_than(broken(1)));
        assert!(broken(usize::MAX).is_worse_than(broken(1)));
        assert!(!broken(usize::MAX).is_worse_than(broken(usize::MAX)));
        assert!(broken(1).is_worse_than(failed(9)));
        assert!(failed(3).is_worse_than(failed(2)) && !failed(2).is_worse_than(failed(2)));
        assert!(failed(0).is_worse_than(Quality::Passes));
    }
}
