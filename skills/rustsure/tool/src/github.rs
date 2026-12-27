//! Puts the findings on the lines of a pull request, with the workflow commands
//! of GitHub Actions. That needs no token, so it also works for forks.

use crate::git;
use std::path::Path;

/// One place in the code, and what to say about it.
#[derive(Debug, PartialEq)]
pub struct Mark {
    /// It fails the check. The others are only shown.
    pub blocks: bool,
    pub file: String,
    /// 0 when it is about the whole file.
    pub line: usize,
    pub title: String,
    pub text: String,
}

/// GitHub shows ten errors and ten warnings of one step, and drops the rest.
const SHOWN: usize = 10;

pub fn print(root: &Path, marks: &[Mark]) {
    let folder = git::folder(root);
    for blocks in [true, false] {
        // An error in a dependency has a full path. There is no such file on GitHub.
        let shown = marks.iter().filter(|m| !Path::new(&m.file).is_absolute());
        let same: Vec<&Mark> = shown.filter(|m| m.blocks == blocks).collect();
        for mark in same.iter().take(SHOWN) {
            println!("{}", command(&folder, mark));
        }
        if same.len() > SHOWN {
            println!(
                "note: GitHub shows {SHOWN} of these {} on the lines; the report above has more",
                same.len()
            );
        }
    }
}

/// `folder` is where the project is in the repository, for example `backend/`.
fn command(folder: &str, mark: &Mark) -> String {
    let kind = if mark.blocks { "error" } else { "warning" };
    let file = property(&format!("{folder}{}", mark.file));
    let line = if mark.line == 0 {
        String::new()
    } else {
        format!(",line={}", mark.line)
    };
    let title = property(&format!("rustsure: {}", mark.title));
    format!(
        "::{kind} file={file}{line},title={title}::{}",
        data(&mark.text)
    )
}

/// A line break would end the command, and the rest would be read as a new one.
fn data(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn property(text: &str) -> String {
    data(text).replace(':', "%3A").replace(',', "%2C")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(line: usize, text: &str) -> Mark {
        Mark {
            blocks: true,
            file: "src/a,b.rs".into(),
            line,
            title: "clippy::dbg_macro".into(),
            text: text.into(),
        }
    }

    #[test]
    fn writes_the_command_of_github() {
        assert_eq!(
            command("backend/", &mark(7, "50% done: yes, no")),
            "::error file=backend/src/a%2Cb.rs,line=7,title=rustsure%3A clippy%3A%3Adbg_macro::50%25 done: yes, no"
        );
        let whole_file = command("", &mark(0, "x"));
        assert!(!whole_file.contains("line="), "{whole_file}");
    }

    #[test]
    fn code_cannot_add_a_command_of_its_own() {
        let text = command("", &mark(1, "a\r\n::add-mask::b"));
        assert_eq!(text.lines().count(), 1);
        assert!(text.ends_with("::a%0D%0A::add-mask::b"));
    }
}
