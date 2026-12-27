//! Compares every test with what it was before. A test that is still there, but no longer
//! runs or no longer checks anything, is the quiet way to a green build.

use super::has_assert;
use crate::lex::{holds, inside, is_test_marker, Line};
use std::collections::BTreeSet;
use std::ops::Range;

/// One test function in a file.
pub struct Test {
    pub name: String,
    /// The first line of its attributes, and the line with `fn`.
    first: usize,
    at: usize,
    /// From the line with `fn` to the last `}`.
    body: Range<usize>,
}

/// What got weaker, and the position of the line that shows it.
pub struct Weaker {
    pub at: usize,
    pub why: String,
    /// Not certain: only worth a look.
    pub is_note: bool,
}

pub fn tests(lines: &[Line]) -> Vec<Test> {
    let mut found = Vec::new();
    let mut next = 0;
    while next < lines.len() {
        let marker = next;
        next += 1;
        if !is_test_marker(&lines[marker].code) {
            continue;
        }
        let mut below = (marker..lines.len()).take(40);
        let named = below.find_map(|at| Some((at, function_name(&lines[at].code)?)));
        let Some((at, name)) = named else { continue };
        let above = lines[..marker].iter().rev();
        let more = above.take_while(|l| l.code.trim_start().starts_with("#["));
        next = at + 1;
        found.push(Test {
            name: name.to_string(),
            first: marker - more.count(),
            at,
            body: at..end_of_block(lines, at),
        });
    }
    found
}

pub fn function_name(code: &str) -> Option<&str> {
    let (before, rest) = code.split_once("fn ")?;
    let name = rest.trim_start().split(|c| !is_word(c)).next()?;
    (!before.ends_with(is_word) && !name.is_empty()).then_some(name)
}

/// The position after the line that closes the block which opens at or below `at`.
fn end_of_block(lines: &[Line], at: usize) -> usize {
    let mut depth = 0usize;
    for (i, line) in lines.iter().enumerate().skip(at) {
        for c in line.code.chars() {
            match c {
                '{' => depth += 1,
                '}' if depth <= 1 => return i + 1,
                '}' => depth -= 1,
                ';' if depth == 0 => return i + 1,
                _ => {}
            }
        }
    }
    lines.len()
}

/// `touched` says which new lines belong to the change.
pub fn compare(old: &[Line], new: &[Line], touched: impl Fn(usize) -> bool) -> Vec<Weaker> {
    let (before, after) = (tests(old), tests(new));
    let count = |tests: &[Test], name: &str| tests.iter().filter(|t| t.name == name).count();
    let mut found = Vec::new();
    let mut off: Vec<&Test> = Vec::new();
    for test in &after {
        // Two tests with one name, in two modules: which was which?
        let same = |t: &&Test| t.name == test.name;
        let (Some(was), 1, 1) = (
            before.iter().find(same),
            count(&before, &test.name),
            count(&after, &test.name),
        ) else {
            continue;
        };
        if new[test.at].is_off && !old[was.at].is_off {
            off.push(test);
            continue;
        }
        found.extend(attributes(test, was, old, new));
        found.extend(leaves_early(test, new, &touched));
        found.extend(checks_nothing(test, was, old, new));
    }
    if let Some(first) = off.first() {
        let more = match off.len() - 1 {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        found.push(Weaker {
            at: first.at,
            why: format!(
                "`{}`{more} ran before, and now a condition that is never true switches this off",
                first.name
            ),
            is_note: false,
        });
    }
    found
}

fn attributes(test: &Test, was: &Test, old: &[Line], new: &[Line]) -> Option<Weaker> {
    let has = |lines: &[Line], word: &str| lines.iter().any(|l| l.code.contains(word));
    let (was, now) = (&old[was.first..=was.at], &new[test.first..=test.at]);
    let place = |word: &str| now.iter().position(|l| l.code.contains(word));
    if let Some(at) = place("should_panic").filter(|_| !has(was, "should_panic")) {
        return Some(Weaker {
            at: test.first + at,
            why: "this test had to succeed before, and now it passes when it panics".into(),
            is_note: false,
        });
    }
    let conditions = ["cfg(", "ignore)", "ignore ="];
    let new_condition = conditions.iter().find_map(|word| {
        // `#[ignore]` has a rule of its own, and Miri is no reason to worry.
        let at = place(word).filter(|_| !has(was, word))?;
        let code = &now[at].code;
        (!code.contains("#[ignore") && !code.contains("miri")).then_some(at)
    });
    new_condition.map(|at| Weaker {
        at: test.first + at,
        why: "this test always ran before, and now only under a condition".into(),
        is_note: true,
    })
}

/// A new `return` that every run reaches, with more of the test below it.
fn leaves_early(test: &Test, new: &[Line], touched: impl Fn(usize) -> bool) -> Option<Weaker> {
    let returns = |code: &str| {
        let rest = code.trim().strip_prefix("return");
        rest.is_some_and(|rest| !rest.starts_with(is_word))
    };
    // `if true { return; }` is a way around the warning about unreachable code.
    let always = |at: usize| {
        let rest = new[at].code.trim().strip_prefix("if true {");
        let next = new.get(at + 1).map_or("", |line| line.code.as_str());
        rest.is_some_and(|rest| returns(rest) || rest.is_empty() && returns(next))
    };
    let mut depth = 0usize;
    for at in test.body.clone() {
        let code = new[at].code.as_str();
        let leaves = match depth {
            0 => returns(body_on_first_line(&new[at..])),
            _ => depth == 1 && (returns(code) || always(at)),
        };
        let below = new[at + 1..test.body.end].iter();
        // The last line is the `}` of the test.
        let has_more = below.filter(|l| !l.code.trim().is_empty()).count() > 1;
        if leaves && has_more && touched(at) {
            return Some(Weaker {
                at,
                why: "the test ends here now, and what is below never runs".into(),
                is_note: false,
            });
        }
        for c in code.chars() {
            match c {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    None
}

/// All checks are gone, and no new function is called that could have taken them over.
fn checks_nothing(test: &Test, was: &Test, old: &[Line], new: &[Line]) -> Option<Weaker> {
    let (was, now) = (&old[was.body.clone()], &new[test.body.clone()]);
    let checks = |lines: &[Line]| {
        let words = ["unwrap", "expect", "panic", "assert", "?"];
        let any = |code: &str| words.iter().any(|word| code.contains(word));
        lines.iter().skip(1).any(|l| any(&l.code)) || any(body_on_first_line(lines))
    };
    let had = was.iter().any(|l| has_assert(&l.code));
    let is_empty = had && !checks(now) && calls(now).is_subset(&calls(was));
    is_empty.then(|| Weaker {
        at: test.at,
        why: format!(
            "`{}` checked something before, and now it can not fail",
            test.name
        ),
        is_note: false,
    })
}

/// The name of the test may have the word `panic` in it.
fn body_on_first_line(lines: &[Line]) -> &str {
    let code = lines.first().map_or("", |l| l.code.as_str());
    code.split_once('{').map_or("", |(_, body)| body)
}

/// The names in front of `(`, except those in the head of the function.
fn calls(lines: &[Line]) -> BTreeSet<&str> {
    let below = lines.iter().skip(1).map(|l| l.code.as_str());
    let mut names = BTreeSet::new();
    for code in below.chain([body_on_first_line(lines)]) {
        for (at, _) in code.match_indices('(') {
            let before = code[..at].trim_end_matches('!');
            names.extend(before.rsplit(|c| !is_word(c)).next());
        }
    }
    names.remove("");
    names
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A condition on a feature that the crate does not have. `declared` answers for a name.
pub fn needs_unknown_feature(code: &str, raw: &str, declared: impl Fn(&str) -> bool) -> bool {
    let Some((_, condition)) = code.split_once("cfg(") else {
        return false;
    };
    let mut names = raw.split("feature").skip(1).filter_map(|part| {
        let value = part.trim_start().strip_prefix('=')?;
        value.trim_start().strip_prefix('"')?.split('"').next()
    });
    let mut parts = inside(condition).split("feature = \"\"");
    let mut text = parts.next().unwrap_or("").to_string();
    for part in parts {
        let is_unknown = names.next().is_some_and(|name| !declared(name));
        text += if is_unknown { "false" } else { "maybe" };
        text += part;
    }
    text.contains("false") && holds(&text, true) == Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex::scan;

    const TEST: &str = "#[test]\nfn a() {\n    let b = c();\n    assert_eq!(b, 1);\n}\n";

    /// The findings when `TEST` becomes this. All lines count as new.
    fn after(new: &str) -> Vec<(usize, bool)> {
        let found = compare(&scan(TEST), &scan(new), |_| true);
        found.iter().map(|w| (w.at + 1, w.is_note)).collect()
    }

    #[test]
    fn notices_a_test_that_no_longer_runs() {
        for (new, line) in [
            ("#[cfg(any())]\n#[test]\nfn a() {\n    let b = c();\n    assert_eq!(b, 1);\n}", 3),
            ("#[test]\n#[cfg(not(test))]\nfn a() {\n    assert_eq!(c(), 1);\n}", 3),
            ("#![cfg(FALSE)]\n#[test]\nfn a() {\n    assert_eq!(c(), 1);\n}", 3),
            ("#[cfg(any())]\nmod t {\n    #[test]\n    fn a() {\n        assert_eq!(c(), 1);\n    }\n}", 4),
            ("#[test]\nfn a() {\n    return;\n    let b = c();\n    assert_eq!(b, 1);\n}", 3),
            ("#[test]\nfn a() { return;\n    assert_eq!(c(), 1);\n}", 2),
            ("#[test]\nfn a() {\n    if true { return; }\n    assert_eq!(c(), 1);\n}", 3),
            ("#[test]\nfn a() {\n    if true {\n        return;\n    }\n    assert_eq!(c(), 1);\n}", 3),
            ("#[test]\n#[should_panic]\nfn a() {\n    assert_eq!(c(), 1);\n}", 2),
        ] {
            assert_eq!(after(new), [(line, false)], "{new}");
        }
    }

    #[test]
    fn notices_a_test_that_checks_nothing() {
        for body in ["", "    let b = c();\n", "    // assert_eq!(b, 1);\n"] {
            let new = format!("#[test]\nfn a() {{\n{body}}}\n");
            assert_eq!(after(&new), [(2, false)], "{new}");
        }
        assert_eq!(after("#[test]\nfn a() {}"), [(2, false)]);
    }

    #[test]
    fn honest_edits_of_a_test_pass() {
        for new in [
            TEST,
            "#[test]\nfn a() {\n    assert_eq!(c(), 2);\n}",
            // The checks moved into a helper.
            "#[test]\nfn a() {\n    round_trip(c());\n}",
            "#[test]\nfn a() -> R {\n    c()?;\n    Ok(())\n}",
            // A `return` for some of the runs, or at the end.
            "#[test]\nfn a() {\n    if d {\n        return;\n    }\n    assert_eq!(c(), 1);\n}",
            "#[test]\nfn a() -> R {\n    assert!(c());\n    return Ok(());\n}",
            // Another test with a condition is no change of the old one.
            "#[cfg(any())]\n#[test]\nfn b() {}\n#[test]\nfn a() {\n    assert_eq!(c(), 1);\n}",
            "#[test]\n#[cfg_attr(miri, ignore)]\nfn a() {\n    assert_eq!(c(), 1);\n}",
        ] {
            assert_eq!(after(new), [], "{new}");
        }
        // Worth a look, and no more.
        let unix = "#[cfg(unix)]\n#[test]\nfn a() {\n    assert_eq!(c(), 1);\n}";
        assert_eq!(after(unix), [(1, true)]);
    }

    #[test]
    fn a_feature_that_nobody_declared_is_never_on() {
        let off = |raw: &str| {
            let code = scan(raw).remove(0).code;
            needs_unknown_feature(&code, raw, |name| name == "fast")
        };
        assert!(off("#[cfg(feature = \"never\")]"));
        assert!(off("#![cfg(all(test, feature = \"never\"))]"));
        assert!(!off("#[cfg(feature = \"fast\")]"));
        assert!(!off("#[cfg(not(feature = \"never\"))]"));
        assert!(!off("#[cfg(any(unix, feature = \"never\"))]"));
        assert!(!off("#[cfg(any(feature = \"never\", feature = \"fast\"))]"));
    }
}
