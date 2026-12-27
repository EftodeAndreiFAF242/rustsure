//! The shortcut audit for a web page. It is the same code as in the tool.
//!
//! JavaScript and WebAssembly share memory: `input` makes room for the text, the page
//! writes it there, `check` leaves the answer as JSON for `output`.

#[path = "../../skills/rustsure/tool/src/audit.rs"]
#[expect(dead_code, reason = "a page has no disk, so it does not use `run`")]
mod audit;
#[path = "../../skills/rustsure/tool/src/git.rs"]
#[expect(dead_code, reason = "a browser has no git; only the types are used")]
mod git;
#[path = "../../skills/rustsure/tool/src/lex.rs"]
mod lex;

use git::{Change, Diff, Hunk};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

/// What the text of the visitor is called.
const FILE: &str = "src/lib.rs";

static INPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static OUTPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn open(buffer: &'static Mutex<Vec<u8>>) -> MutexGuard<'static, Vec<u8>> {
    buffer.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Room for the old and the new text, one after the other.
#[no_mangle]
pub extern "C" fn input(len: usize) -> *mut u8 {
    let mut buffer = open(&INPUT);
    *buffer = vec![0; len];
    buffer.as_mut_ptr()
}

/// The first `old_len` bytes are the old text. Returns the length of the answer.
#[no_mangle]
pub extern "C" fn check(old_len: usize) -> usize {
    let buffer = open(&INPUT);
    let (old, new) = buffer.split_at(old_len.min(buffer.len()));
    let json = answer(&String::from_utf8_lossy(old), &String::from_utf8_lossy(new));
    let mut output = open(&OUTPUT);
    *output = json.into_bytes();
    output.len()
}

#[no_mangle]
pub extern "C" fn output() -> *const u8 {
    open(&OUTPUT).as_ptr()
}

fn answer(old: &str, new: &str) -> String {
    let (change, removed) = compare(old, new);
    let added = change.added.clone();
    let diff = Diff {
        base: String::new(),
        changes: vec![change],
    };
    // The page knows one file. All others are empty, as if they were not there.
    let read = |path: &Path| match path.to_str() {
        Some(FILE) => new.to_string(),
        _ => String::new(),
    };
    let findings = audit::run_on(&diff, &read, &|_| Vec::new());
    let findings: Vec<String> = findings
        .iter()
        .map(|f| {
            let stops = f.level == audit::Level::Block;
            format!(
                r#"{{"stops":{stops},"rule":{},"line":{},"why":{}}}"#,
                quoted(f.rule),
                f.line,
                quoted(&f.why)
            )
        })
        .collect();
    format!(
        r#"{{"added":{added:?},"removed":{removed:?},"findings":[{}]}}"#,
        findings.join(",")
    )
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

/// What git would report: the longest common lines stay, the rest was changed. Also the
/// numbers of the old lines that went away.
fn compare(old: &str, new: &str) -> (Change, Vec<usize>) {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    // `common[i][j]` is the number of lines that a[i..] and b[j..] share.
    let mut common = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i][j] = if a[i] == b[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let mut change = Change {
        path: FILE.into(),
        ..Change::default()
    };
    let mut removed = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let (new_start, old_start) = (j + 1, change.removed.len());
        while i < a.len() || j < b.len() {
            if i < a.len() && j < b.len() && a[i] == b[j] {
                break;
            }
            if j == b.len() || i < a.len() && common[i + 1][j] >= common[i][j + 1] {
                change.removed.push(a[i].to_string());
                removed.push(i + 1);
                i += 1;
            } else {
                change.added.push(j + 1);
                j += 1;
            }
        }
        // Where nothing is new, git names the line before the place.
        let is_gap = new_start > j;
        change.hunks.push(Hunk {
            new: if is_gap { j..j } else { new_start..j + 1 },
            old: old_start..change.removed.len(),
        });
    }
    (change, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_like_git() {
        let (change, removed) = compare("a\nb\nc\nd\n", "a\nx\ny\nc\nd\ne\n");
        assert_eq!(change.added, [2, 3, 6]);
        assert_eq!((change.removed, removed), (vec!["b".to_string()], vec![2]));
        let hunks: Vec<_> = change
            .hunks
            .iter()
            .map(|h| (h.new.clone(), h.old.clone()))
            .collect();
        assert_eq!(hunks, [(2..4, 0..1), (6..7, 1..1)]);
        let (change, _) = compare("a\nb\nc\n", "a\nc\n");
        assert_eq!(
            (change.hunks[0].new.clone(), change.hunks[0].old.clone()),
            (1..1, 0..1)
        );
    }

    #[test]
    fn answers_with_json() {
        let json = answer(
            "fn a() {}\n",
            "fn a() {\n    \"q\".parse::<u8>().unwrap();\n}\n",
        );
        assert!(
            json.starts_with(
                r#"{"added":[1, 2, 3],"removed":[1],"findings":[{"stops":true,"rule":"unwrap","line":2,"why":""#
            ),
            "{json}"
        );
        assert!(
            json.contains(r#"`.expect(\"why this cannot fail\")`"#),
            "{json}"
        );
        assert_eq!(answer("", ""), r#"{"added":[],"removed":[],"findings":[]}"#);
        assert_eq!(quoted("a\n\"\\"), r#""a\u000a\"\\""#);
    }

    #[test]
    fn a_test_that_no_longer_runs_is_found() {
        let old = "#[test]\nfn a() {\n    assert!(b);\n}\n";
        let json = answer(old, &format!("#[cfg(any())]\n{old}"));
        assert!(json.contains(r#""rule":"weaker-tests","line":3"#), "{json}");
        // The page has no other files, so nothing is said about them.
        assert_eq!(
            answer("mod a;\nfn b() {}\n", "fn b() {}\n")
                .matches("rule")
                .count(),
            0
        );
    }

    #[test]
    fn a_removed_test_is_found() {
        let json = answer("#[test]\nfn a() { assert!(b); }\n", "");
        assert!(json.contains(r#""rule":"weaker-tests","line":0"#), "{json}");
    }
}
