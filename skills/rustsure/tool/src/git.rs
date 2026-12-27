//! Reads what changed from git.

use std::collections::{HashMap, HashSet};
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

fn command(root: &Path) -> Command {
    let mut command = Command::new("git");
    command
        // Its messages are read below, so they have to be in English.
        .env("LC_ALL", "C")
        // Can ask for lines around the changes, which would look like changes.
        .env_remove("GIT_DIFF_OPTS")
        .arg("-C")
        .arg(root)
        // Unusual file names come out as they are, not as octal escapes.
        .args(["-c", "core.quotePath=false"]);
    command
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = command(root).args(args).output().ok()?;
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
    let out = command(root)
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

/// Why there is no history to compare with, or None if there is one.
fn no_history(root: &Path) -> Result<Option<&'static str>, String> {
    let Ok(out) = command(root).args(["rev-parse", "--git-dir"]).output() else {
        if root.ancestors().any(|dir| dir.join(".git").exists()) {
            return Err("this project has a git history, but git is not installed. Without it old code cannot be told from new code".into());
        }
        return Ok(Some("not a git repository"));
    };
    let said = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        if said.contains("not a git repository (or any") {
            return Ok(Some("not a git repository"));
        }
        // There is one, but git refuses to read it. In a container it often belongs
        // to another user. Git says itself what to do.
        return Err(format!(
            "git cannot read this repository\n{}",
            said.trim_end()
        ));
    }
    let empty = git(root, &["rev-parse", "--verify", "HEAD"]).is_none();
    Ok(empty.then_some("no commits yet"))
}

/// `HEAD~20` in a young project means all of its work. Gives the number of commits that
/// `~` can count here: it follows the first parent of each.
fn goes_past_the_first(root: &Path, wanted: &str) -> Option<u64> {
    let steps: u64 = wanted.strip_prefix("HEAD~")?.parse().ok()?;
    let count = git(root, &["rev-list", "--first-parent", "--count", "HEAD"])?;
    let count = count.trim().parse().ok()?;
    (0 < count && count <= steps).then_some(count)
}

/// The name of the commit to compare with, and the place where this work left it.
pub fn start(root: &Path, base: Option<&str>) -> Result<(String, String), String> {
    let wanted = base.unwrap_or("HEAD");
    // `--verify` alone accepts every number that could be a commit.
    let find = |name: &str| {
        git(
            root,
            &["rev-parse", "--verify", &format!("{name}^{{commit}}")],
        )
    };
    let is_shallow =
        || git(root, &["rev-parse", "--is-shallow-repository"]).is_some_and(|s| s.trim() == "true");
    const CUT_OFF: &str = "This clone has only a part of the history. Get all of it: `git fetch --unshallow`, or `fetch-depth: 0` in GitHub Actions";

    let mut name = wanted.to_string();
    let mut commit = None;
    if !wanted.starts_with('-') {
        commit = find(wanted);
        // A fresh clone has only one branch of its own. The others are on `origin`.
        if commit.is_none() && wanted != "HEAD" && !wanted.contains(['~', '^', '@', ':']) {
            name = format!("origin/{wanted}");
            commit = find(&name);
        }
        if commit.is_none() && !is_shallow() {
            if let Some(count) = goes_past_the_first(root, wanted) {
                let are = if count == 1 { "is" } else { "are" };
                name = format!("the first commit (there {are} only {count})");
                commit = find(&format!("HEAD~{}", count - 1));
            }
        }
    }
    let Some(commit) = commit else {
        let advice = if is_shallow() {
            CUT_OFF
        } else {
            "It has to be a branch, a tag or a commit that is in this clone (`git fetch` gets new ones)"
        };
        return Err(format!("git does not know `{wanted}`. {advice}"));
    };

    // Against a branch, compare with the point where this work left it. Otherwise
    // commits that landed on the branch later would show up as deletions.
    let start = match git(root, &["merge-base", commit.trim(), "HEAD"]) {
        Some(start) => start,
        None if is_shallow() => {
            return Err(format!(
                "git cannot see where this work left `{name}`. {CUT_OFF}"
            ))
        }
        None => commit, // two histories that never met
    };
    Ok((name, start.trim().to_string()))
}

/// Compares the files on disk with `base`, or with the last commit.
pub fn diff(root: &Path, base: Option<&str>) -> Result<Diff, String> {
    match no_history(root)? {
        Some(why) if base.is_some() => return Err(format!("--base needs a commit: {why}")),
        Some(why) => return Ok(everything(root, &format!("nothing ({why})"))),
        None => {}
    }
    let (base, start) = start(root, base)?;
    let mut changes = parse(&patch(root, &start, &[], &[])?);

    // Git shows no lines of a file that .gitattributes calls binary or generated.
    let names = ["--name-only", "-z", "--no-renames", "--relative", &start];
    let names = git(root, &[&["diff"], &names[..], &["--"]].concat()).ok_or("git diff failed")?;
    let known: HashSet<PathBuf> = changes.iter().map(|c| c.path.clone()).collect();
    let silent = names.split_terminator('\0');
    let silent: Vec<&str> = silent.filter(|n| !known.contains(Path::new(n))).collect();
    let (code, other): (Vec<&str>, Vec<&str>) = silent
        .into_iter()
        .partition(|name| name.ends_with(".rs") || name.ends_with(".toml"));
    for some in code.chunks(100) {
        changes.extend(parse(&patch(root, &start, &["--text"], some)?));
    }
    changes.extend(other.into_iter().map(|path| Change {
        path: PathBuf::from(path),
        ..Change::default()
    }));

    let untracked = ["ls-files", "--others", "--exclude-standard", "-z"];
    let untracked = git(root, &untracked).unwrap_or_default();
    let mut build_folders = HashMap::new();
    changes.extend(
        untracked
            .split_terminator('\0')
            .map(PathBuf::from)
            .filter(|path| !is_built(root, path, &mut build_folders))
            .map(|path| Change {
                // The code behind a link was there before.
                is_new: !root.join(&path).is_symlink(),
                path,
                ..Change::default()
            }),
    );
    changes.retain(|c| !is_hidden(&c.path) && !is_installed_copy(&c.path));
    Ok(Diff { base, changes })
}

/// Changed Rust files of the repository that are not in the folder of this project, for
/// example of a library next to it. The project may well use them.
pub fn outside(root: &Path, base: Option<&str>) -> Vec<String> {
    let folder = folder(root);
    let Ok((_, start)) = start(root, base) else {
        return Vec::new();
    };
    if folder.is_empty() {
        return Vec::new();
    }
    let changed = ["diff", "--name-only", "-z", "--no-renames", "--no-relative"];
    let changed = git(root, &[&changed[..], &[&start, "--", ":/"]].concat());
    let new = ["ls-files", "--others", "--exclude-standard", "--full-name"];
    let new = git(root, &[&new[..], &["-z", "--", ":/"]].concat());
    let names = changed.unwrap_or_default() + &new.unwrap_or_default();
    let names = names.split_terminator('\0').filter(|name| {
        let path = Path::new(name);
        let ours = name.starts_with(&folder) || is_hidden(path) || is_installed_copy(path);
        name.ends_with(".rs") && !ours
    });
    names.map(String::from).collect()
}

/// The changed lines, whatever the user has set for the look of `git diff`.
fn patch(root: &Path, start: &str, more: &[&str], paths: &[&str]) -> Result<String, String> {
    let options = [
        "--literal-pathspecs",
        "diff",
        "--relative",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--submodule=short",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "-U0",
        "--inter-hunk-context=0",
    ];
    let args = [&options[..], more, &[start, "--"], paths].concat();
    git(root, &args).ok_or_else(|| "git diff failed".into())
}

/// The settings of cargo and Clippy can switch warnings off, so they count.
const HIDDEN_SETTINGS: [&str; 3] = [".cargo/config.toml", ".cargo/config", ".clippy.toml"];

/// Hidden folders hold installed skills and editor files, not the project.
fn is_hidden(path: &Path) -> bool {
    let hidden = |part: &std::ffi::OsStr| part.to_string_lossy().starts_with('.');
    let is_settings = HIDDEN_SETTINGS.iter().any(|name| path.ends_with(name));
    path.iter().filter(|part| hidden(part)).count() > usize::from(is_settings)
}

/// The build folder shows up when .gitignore does not name it. Cargo marks it.
fn is_built(root: &Path, path: &Path, known: &mut HashMap<PathBuf, bool>) -> bool {
    let folders = path.ancestors().skip(1);
    let mut folders = folders.filter(|folder| !folder.as_os_str().is_empty());
    folders.any(|folder| match known.get(folder) {
        Some(built) => *built,
        None => {
            let built = root.join(folder).join("CACHEDIR.TAG").is_file();
            known.insert(folder.into(), built);
            built
        }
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
        } else if old_left > 0 && new_left > 0 && !line.starts_with('\\') {
            // A line around the change. Git was told to leave these out.
            (old_left, new_left, new_line) = (old_left - 1, new_left - 1, new_line + 1);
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
        } else if let (Some(path), Some(change)) = (file_name(line), changes.last_mut()) {
            // The new name comes second and wins; a deleted file keeps its old name.
            change.path = path;
        }
    }
    changes.retain(|c| !c.path.as_os_str().is_empty());
    changes
}

/// Reads `--- a/name` and `+++ b/name`. Git puts a name with a quote or a tab in it
/// between quotes: `+++ "b/a \"b\".rs"`.
fn file_name(line: &str) -> Option<PathBuf> {
    let name = line
        .strip_prefix("+++ ")
        .or_else(|| line.strip_prefix("--- "))?;
    let name = match name.strip_prefix('"') {
        Some(quoted) => unquote(quoted.trim_end().strip_suffix('"')?),
        None => name.trim_end_matches('\t').to_string(),
    };
    let name = name
        .strip_prefix("b/")
        .or_else(|| name.strip_prefix("a/"))?;
    Some(PathBuf::from(name))
}

fn unquote(text: &str) -> String {
    let mut bytes = text.bytes();
    let mut out = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        out.push(match bytes.next() {
            Some(b'n') => b'\n',
            Some(b't') => b'\t',
            Some(b'r') => b'\r',
            Some(b'a') => 7,
            Some(b'b') => 8,
            Some(b'v') => 11,
            Some(b'f') => 12,
            Some(digit @ b'0'..=b'3') => {
                let mut next = || bytes.next().unwrap_or(b'0').wrapping_sub(b'0') & 7;
                (digit - b'0') << 6 | next() << 3 | next()
            }
            Some(other) => other,
            None => break,
        });
    }
    String::from_utf8_lossy(&out).into_owned()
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
    let settings = HIDDEN_SETTINGS.map(PathBuf::from);
    let settings = settings.into_iter().filter(|p| root.join(p).is_file());
    changes.extend(settings.map(|path| Change {
        path,
        is_new: true,
        ..Change::default()
    }));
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
        // Cargo marks a build folder that has another name than `target`.
        let foreign = ["pyvenv.cfg", "SKILL.md", "CACHEDIR.TAG"];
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
    fn lines_around_a_change_do_not_shift_it() {
        let text = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,5 @@\n one\n-two\n+2\n three\n\n+five\n@@ -9 +10 @@\n-x\n+y\n";
        let changes = parse(text);
        assert_eq!(changes[0].added, [2, 5, 10]);
        assert_eq!(changes[0].removed, ["two", "x"]);
    }

    #[test]
    fn reads_the_name_of_any_file() {
        let name = |line: &str| file_name(line).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(name("+++ b/src/a b.rs\t").unwrap(), "src/a b.rs");
        assert_eq!(
            name(r#"+++ "b/a \"b\" \303\251\t\\.rs""#).unwrap(),
            "a \"b\" é\t\\.rs"
        );
        assert_eq!(name("+++ /dev/null"), None);
        assert_eq!(name(r#"+++ "b/a\"#), None);
    }

    #[test]
    fn of_the_hidden_files_only_settings_are_seen() {
        let hidden = |path: &str| is_hidden(Path::new(path));
        assert!(hidden(".github/a.rs") && hidden("a/.cargo/audit.toml"));
        assert!(!hidden(".cargo/config.toml") && !hidden("a/.cargo/config"));
        assert!(!hidden(".clippy.toml") && !hidden("a/.clippy.toml"));
        assert!(hidden(".rustfmt.toml") && hidden(".claude/.clippy.toml"));
        assert!(hidden(".claude/x/.cargo/config.toml") && !hidden("src/a.rs"));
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
