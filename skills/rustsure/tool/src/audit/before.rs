//! The old side of a change. The old file is put together from the new one and the diff,
//! so both sides are read with the same eyes: a line alone does not show that it stood
//! in a test, in a comment or below a SAFETY note.

use crate::git::Change;
use std::ops::Range;

#[derive(Debug, Default)]
pub struct Before {
    pub text: String,
    /// The old lines of each hunk of the change, as positions in `text`.
    pub hunks: Vec<Range<usize>>,
    /// The lines that stayed: their positions in the old and in the new text.
    pub same: Vec<(usize, usize)>,
}

impl Before {
    pub fn of(change: &Change, source: &str) -> Before {
        let mut before = Before::default();
        if change.is_new {
            return before;
        }
        let new: Vec<&str> = source.lines().collect();
        let mut old: Vec<&str> = Vec::new();
        let mut next = 0;
        for hunk in &change.hunks {
            // Where nothing is new, git names the line before the place.
            let first = hunk.new.start - usize::from(!hunk.new.is_empty());
            for (at, line) in new.iter().enumerate().take(first).skip(next) {
                before.same.push((old.len(), at));
                old.push(line);
            }
            let start = old.len();
            let gone = change.removed.get(hunk.old.clone()).unwrap_or(&[]);
            old.extend(gone.iter().map(String::as_str));
            before.hunks.push(start..old.len());
            next = first + hunk.new.len();
        }
        for (at, line) in new.iter().enumerate().skip(next) {
            before.same.push((old.len(), at));
            old.push(line);
        }
        before.text = old.join("\n");
        before
    }

    pub fn removed(&self) -> impl Iterator<Item = usize> + '_ {
        self.hunks.iter().cloned().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Hunk;

    #[test]
    fn puts_the_old_file_together_again() {
        // Line 2 was edited, `c` went away after line 3, line 5 is new.
        let change = Change {
            added: vec![2, 5],
            removed: vec!["b".into(), "bb".into(), "c".into()],
            hunks: vec![
                Hunk {
                    new: 2..3,
                    old: 0..2,
                },
                Hunk {
                    new: 3..3,
                    old: 2..3,
                },
                Hunk {
                    new: 5..6,
                    old: 3..3,
                },
            ],
            ..Change::default()
        };
        let before = Before::of(&change, "a\nB\nx\nd\nnew\ne\n");
        assert_eq!(before.text, "a\nb\nbb\nx\nc\nd\ne");
        assert_eq!(before.hunks, [1..3, 4..5, 6..6]);
        assert_eq!(before.same, [(0, 0), (3, 2), (5, 3), (6, 5)]);
        assert_eq!(before.removed().collect::<Vec<_>>(), [1, 2, 4]);
    }

    #[test]
    fn a_deleted_and_a_new_file() {
        let gone = Change {
            removed: vec!["a".into(), "b".into()],
            hunks: vec![Hunk {
                new: 0..0,
                old: 0..2,
            }],
            ..Change::default()
        };
        assert_eq!(Before::of(&gone, "").text, "a\nb");
        let new = Change {
            is_new: true,
            ..Change::default()
        };
        assert_eq!(Before::of(&new, "a\n").text, "");
    }
}
