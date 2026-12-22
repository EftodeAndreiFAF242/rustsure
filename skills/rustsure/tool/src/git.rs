//! Reads what changed from git.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;

/// One changed file: which lines are new, and the text of the lines that went away.
#[derive(Debug, Default, PartialEq)]
pub struct Change {
    pub path: PathBuf,
    /// Line numbers in the current file, counted from 1.
    pub added: Vec<usize>,
    pub removed: Vec<String>,
    pub hunks: Vec<Hunk>,
    /// True when the whole file is new, so every line counts as added.
    pub is_new: bool,
}

/// One place in a file where old lines were replaced with new ones.
#[derive(Debug, Default, PartialEq)]
pub struct Hunk {
    /// Line numbers in the current file.
    pub new: Range<usize>,
    /// Positions in `Change::removed`.
    pub old: Range<usize>,
}

impl Change {
    pub fn touches(&self, line: usize) -> bool {
        self.is_new || self.added.binary_search(&line).is_ok()
    }

    /// The place in the file that this new line belongs to.
    pub fn hunk(&self, line: usize) -> Option<&Hunk> {
        self.hunks.iter().find(|hunk| hunk.new.contains(&line))
    }

    /// The old lines that stood where this new line is now.
    pub fn old_lines(&self, line: usize) -> &[String] {
        let old = self.hunk(line).map(|hunk| hunk.old.clone());
        old.and_then(|old| self.removed.get(old)).unwrap_or(&[])
    }

    pub fn has_extension(&self, ext: &str) -> bool {
        self.path.extension().is_some_and(|e| e == ext)
    }
}

pub struct Diff {
    /// What the working tree was compared with, for the report.
    pub base: String,
    pub changes: Vec<Change>,
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        // Unusual file names come out as they are, not as octal escapes.
        .args(["-c", "core.quotePath=false"])
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The commit the project is on. None without git or without commits.
pub fn head(root: &Path) -> Option<String> {
    git(root, &["rev-parse", "--verify", "HEAD"]).map(|id| id.trim().to_string())
}

/// Where the project is inside its repository: `backend/`, or nothing at the top.
pub fn folder(root: &Path) -> String {
    git(root, &["rev-parse", "--show-prefix"]).map_or_else(String::new, |f| f.trim_end().into())
}

/// A file as it is in a commit. None if it is not there.
pub fn content(root: &Path, commit: &str, path: &Path) -> Option<Vec<u8>> {
    let name = path.to_string_lossy().replace('\\', "/");
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("{commit}:./{name}")])
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Is this file part of rustsure itself, installed for an agent? In the repository of
/// rustsure `skills` is at the top, and there it is the project.
fn is_installed_copy(path: &Path) -> bool {
    let parts: Vec<_> = path.iter().collect();
    let inside = parts.windows(2).skip(1);
    inside.into_iter().any(|two| two == ["skills", "rustsure"])
}

/// Compares the files on disk with `base`, or with the last commit.
pub fn diff(root: &Path, base: Option<&str>) -> Result<Diff, String> {
    if git(root, &["rev-parse", "--git-dir"]).is_none() {
        if base.is_some() {
            return Err("--base needs a git repository, and this is not one".into());
        }
        return Ok(everything(root, "nothing (not a git repository)"));
    }
    if base.is_none() && git(root, &["rev-parse", "--verify", "HEAD"]).is_none() {
        return Ok(everything(root, "nothing (no commits yet)"));
    }

    // Against a branch, compare with the point where this work left it. Otherwise
    // commits that landed on the branch later would show up as deletions.
    let wanted = base.unwrap_or("HEAD");
    if wanted.starts_with('-') || git(root, &["rev-parse", "--verify", wanted]).is_none() {
        return Err(format!(
            "git does not know `{wanted}`. Is the history that long? In CI, check out all of it (fetch-depth: 0)"
        ));
    }
    let start = git(root, &["merge-base", wanted, "HEAD"])
        .map_or_else(|| wanted.to_string(), |s| s.trim().to_string());

    let text = git(
        root,
        &[
            "diff",
            "--relative",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "-U0",
            &start,
            "--",
        ],
    )
    .ok_or("git diff failed")?;
    let mut changes = parse(&text);

    let untracked = git(root, &["ls-files", "--others", "--exclude-standard"]).unwrap_or_default();
    changes.extend(untracked.lines().map(|path| Change {
        path: PathBuf::from(path),
        is_new: true,
        ..Change::default()
    }));
    // Hidden folders hold installed skills and editor files, not the project. The
    // build folder shows up when .gitignore does not name it; cargo marks it.
    let has_build_folder = root.join("target/CACHEDIR.TAG").is_file();
    changes.retain(|c| {
        let hidden = |part: &std::ffi::OsStr| part.to_string_lossy().starts_with('.');
        let built = has_build_folder && c.path.starts_with("target");
        !built && !c.path.iter().any(hidden) && !is_installed_copy(&c.path)
    });
    Ok(Diff {
        base: wanted.to_string(),
        changes,
    })
}

fn parse(text: &str) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    // Lines of the current hunk still to come. Counting them is what separates a
    // removed SQL comment (`--- x`) from a file header.
    let (mut old_left, mut new_left, mut new_line) = (0usize, 0usize, 0usize);

    for line in text.lines() {
        if old_left > 0 && line.starts_with('-') {
            old_left -= 1;
            if let Some(change) = changes.last_mut() {
                change.removed.push(line[1..].to_string());
                if let Some(hunk) = change.hunks.last_mut() {
                    hunk.old.end += 1;
                }
            }
        } else if new_left > 0 && line.starts_with('+') {
            new_left -= 1;
            if let Some(change) = changes.last_mut() {
                change.added.push(new_line);
            }
            new_line += 1;
        } else if let Some(header) = line.strip_prefix("@@ ") {
            let mut parts = header.split(' ');
            old_left = range(parts.next()).1;
            (new_line, new_left) = range(parts.next());
            if let Some(change) = changes.last_mut() {
                let seen = change.removed.len();
                change.hunks.push(Hunk {
                    new: new_line..new_line + new_left,
                    old: seen..seen,
                });
            }
        } else if line.starts_with("diff --git ") {
            changes.push(Change::default());
        } else if let (Some(path), Some(change)) = (
            line.strip_prefix("+++ b/")
                .or_else(|| line.strip_prefix("--- a/")),
            changes.last_mut(),
        ) {
            // The new name comes second and wins; a deleted file keeps its old name.
            change.path = PathBuf::from(path.trim_end_matches('\t'));
        }
    }
    changes.retain(|c| !c.path.as_os_str().is_empty());
    changes
}

/// Reads `-3,2` or `+7` into (start, length).
fn range(part: Option<&str>) -> (usize, usize) {
    let part = part.unwrap_or("").trim_start_matches(['-', '+']);
    let (start, len) = part.split_once(',').unwrap_or((part, "1"));
    (start.parse().unwrap_or(0), len.parse().unwrap_or(0))
}

fn everything(root: &Path, base: &str) -> Diff {
    let mut changes = Vec::new();
    walk(root, &mut |path| {
        let relative = path.strip_prefix(root).unwrap_or(path).to_path_buf();
        changes.push(Change {
            path: relative,
            is_new: true,
            ..Change::default()
        });
    });
    Diff {
        base: base.into(),
        changes,
    }
}

/// Visits every file below `dir`, skipping build output and hidden folders.
pub fn walk(dir: &Path, visit: &mut impl FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        // Links, Python environments and installed skills are full of other people's code.
        let foreign = ["pyvenv.cfg", "SKILL.md"];
        if path.is_symlink() || foreign.iter().any(|file| path.join(file).is_file()) {
            continue;
        }
        if path.is_dir() {
            walk(&path, visit);
        } else {
            visit(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_added_and_removed_lines() {
        let text = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -3,2 +3 @@ fn x\n-old one\n--- old two\n+new\n@@ -9,0 +10,2 @@\n+p\n+++ q\n";
        let changes = parse(text);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, PathBuf::from("src/a.rs"));
        assert_eq!(changes[0].added, [3, 10, 11]);
        assert_eq!(changes[0].removed, ["old one", "-- old two"]);
    }

    #[test]
    fn knows_an_installed_copy_of_itself() {
        let installed = |path: &str| is_installed_copy(Path::new(path));
        assert!(installed("agent/skills/rustsure/tool/src/main.rs"));
        assert!(!installed("skills/rustsure/tool/src/main.rs"));
        assert!(!installed("src/skills/rustsure.rs") && !installed("src/skills/other/a.rs"));
    }

    #[test]
    fn keeps_the_name_of_a_deleted_file() {
        let text = "diff --git a/tests/t.rs b/tests/t.rs\ndeleted file mode 100644\n--- a/tests/t.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-#[test]\n";
        let changes = parse(text);
        assert_eq!(changes[0].path, PathBuf::from("tests/t.rs"));
        assert_eq!(changes[0].removed, ["#[test]"]);
        assert!(changes[0].added.is_empty());
    }
}
