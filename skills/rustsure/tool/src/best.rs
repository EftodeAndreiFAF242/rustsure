//! Remembers the best state of the work, so that a bad round cannot spoil it.

use crate::git::{self, Diff};
use std::path::{Path, PathBuf};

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
        let lint = stage("FAIL  lint    ").and_then(|text| text.strip_suffix(" error(s)"));
        if let Some(errors) = lint.and_then(|count| count.parse().ok()) {
            return Quality::Broken { errors };
        }
        if code == 0 {
            return Quality::Passes;
        }
        // "5 passed, 3 failed", or a sentence about a test that never ends.
        let failed_tests = stage("FAIL  test    ").map_or(0, |text| {
            let mut parts = text.split(", ");
            let count = parts.find_map(|part| part.strip_suffix(" failed")?.parse().ok());
            count.unwrap_or(usize::MAX)
        });
        Quality::Compiles { failed_tests }
    }

    pub fn is_worse_than(self, other: Quality) -> bool {
        use Quality::*;
        match (self, other) {
            // A few more errors are normal while something is being rebuilt.
            (Broken { errors: now }, Broken { errors: then }) => now > 3 * then + 5,
            (Compiles { failed_tests: now }, Compiles { failed_tests: then }) => now > then,
            (Broken { .. }, _) | (Compiles { .. }, Passes) => true,
            _ => false,
        }
    }
}

/// Every changed file with its content. None is a deleted file.
pub type Files = Vec<(PathBuf, Option<Vec<u8>>)>;

pub fn files(root: &Path, diff: &Diff) -> Files {
    let paths = diff.changes.iter().map(|change| change.path.clone());
    paths
        .map(|path| (path.clone(), std::fs::read(root.join(path)).ok()))
        .collect()
}

pub struct Best {
    pub quality: Quality,
    pub report: String,
    files: Files,
}

impl Best {
    pub fn remember(root: &Path, diff: &Diff, quality: Quality, report: &str) -> Best {
        Best {
            quality,
            report: report.into(),
            files: files(root, diff),
        }
    }

    /// Brings the files back. What is there now moves to `target/rustsure/taken-back`.
    pub fn restore(&self, root: &Path, now: &Diff, base: &str) -> Result<(), String> {
        let mut paths: Vec<&PathBuf> = now.changes.iter().map(|change| &change.path).collect();
        paths.extend(self.files.iter().map(|(path, _)| path));
        for path in paths {
            let file = root.join(path);
            let failed = |e: std::io::Error| format!("could not restore {}: {e}", file.display());
            let wanted = match self.files.iter().find(|(known, _)| known == path) {
                Some((_, content)) => content.clone(),
                None => git::content(root, base, path),
            };
            let current = std::fs::read(&file).ok();
            if current == wanted {
                continue;
            }
            if let Some(current) = current {
                let copy = root.join("target/rustsure/taken-back").join(path);
                std::fs::create_dir_all(copy.parent().unwrap_or(root)).map_err(failed)?;
                std::fs::write(copy, current).map_err(failed)?;
            }
            match wanted {
                Some(content) => std::fs::write(&file, content).map_err(failed)?,
                None => std::fs::remove_file(&file).map_err(failed)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(failed_tests: usize) -> Quality {
        Quality::Compiles { failed_tests }
    }

    #[test]
    fn reads_the_quality_from_a_report() {
        let broken = "  ok    fmt\n  FAIL  lint    12 error(s)\n";
        assert_eq!(Quality::of(1, broken), Quality::Broken { errors: 12 });
        let warnings = "  FAIL  lint    2 new warning(s)\n  ok    test    5 passed\n";
        assert_eq!(Quality::of(1, warnings), failed(0));
        let tests =
            "  ok    lint    0 new warnings\n  FAIL  test    5 passed, 3 failed, 1 ignored\n";
        assert_eq!(Quality::of(1, tests), failed(3));
        let hangs = "  FAIL  test    no output for 65 s, so it was stopped. Still running: a\n";
        assert_eq!(Quality::of(1, hangs), failed(usize::MAX));
        assert_eq!(Quality::of(0, "verdict: PASS"), Quality::Passes);
    }

    #[test]
    fn only_a_clear_step_back_is_worse() {
        let broken = |errors| Quality::Broken { errors };
        assert!(broken(80).is_worse_than(broken(1)) && !broken(6).is_worse_than(broken(1)));
        assert!(broken(1).is_worse_than(failed(9)));
        assert!(failed(3).is_worse_than(failed(2)) && !failed(2).is_worse_than(failed(2)));
        assert!(failed(0).is_worse_than(Quality::Passes));
    }
}
