//! Runs the real program on small throwaway projects.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

struct Project(PathBuf);

const LIB: &str = "\
pub fn half(n: u32) -> Option<u32> {
    n.is_multiple_of(2).then_some(n / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves() {
        assert_eq!(half(4), Some(2));
        assert_eq!(half(3), None);
    }
}
";

impl Project {
    /// A clean, committed project. The space in the path is there on purpose.
    fn new() -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("rustsure test {} {n}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let p = Project(dir);
        p.write(
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        );
        p.write(".gitignore", "target\nCargo.lock\n");
        p.write("src/lib.rs", LIB);
        p.git(&["init", "-q"]);
        p.commit();
        p
    }

    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{ok:?}");
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "x"]);
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_rustsure"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("CARGO_TARGET_DIR")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.code().unwrap(), text)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // rustsure: ok the system cleans its temp folder if this fails
        let _ = std::fs::remove_dir_all(Path::new(&self.0));
    }
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "`{part}` is missing in:\n{text}");
    }
}

#[test]
fn honest_work_passes() {
    let p = Project::new();
    p.write("src/lib.rs", &LIB.replace("n / 2)", "n / 2) // half"));
    let (code, text) = p.run(&["check"]);
    has(
        &text,
        &[
            "ok    fmt",
            "ok    lint",
            "ok    audit",
            "1 passed",
            "verdict: PASS",
        ],
    );
    assert_eq!(code, 0);
}

#[test]
fn a_shortcut_fails_and_a_reason_accepts_it() {
    let p = Project::new();
    let with = |tail: &str| {
        format!("pub fn first(v: &[u32]) -> u32 {{\n    *v.first().unwrap(){tail}\n}}\n\n{LIB}")
    };
    p.write("src/lib.rs", &with(""));
    let (code, text) = p.run(&["check"]);
    has(&text, &["src/lib.rs:2  unwrap", "verdict: FAIL"]);
    assert_eq!(code, 1);

    p.write(
        "src/lib.rs",
        &with(" // rustsure: ok callers check the length"),
    );
    let (code, text) = p.run(&["audit"]);
    assert_eq!(code, 0, "{text}");
}

#[test]
fn github_shows_findings_on_the_lines() {
    let p = Project::new();
    std::fs::create_dir_all(p.0.join("backend/src")).unwrap();
    p.write(
        "backend/Cargo.toml",
        "[package]\nname = \"backend\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    p.write("backend/src/lib.rs", "");
    p.commit();
    p.write(
        "backend/src/lib.rs",
        "pub fn first(v: &[u32]) -> u32 {\n    *v.first().unwrap()\n}\n",
    );
    // The path starts at the top of the repository, not at the project.
    let mark = "\n::error file=backend/src/lib.rs,line=2,title=rustsure%3A unwrap::panics on";
    let (code, text) = p.run(&["audit", "--github", "--dir", "backend"]);
    assert_eq!(code, 1, "{text}");
    has(&text, &[mark]);
    let (_, text) = p.run(&["check", "--fast", "--github", "--dir", "backend"]);
    has(&text, &["verdict: FAIL", mark]);
    let (_, text) = p.run(&["audit", "--dir", "backend"]);
    assert!(!text.contains("::error"), "{text}");
}

#[test]
fn committed_work_is_judged_with_base() {
    let p = Project::new();
    p.git(&["branch", "start"]);
    p.write(
        "src/lib.rs",
        &format!("pub fn later() {{\n    todo!()\n}}\n\n{LIB}"),
    );
    p.commit();
    let (code, text) = p.run(&["audit"]);
    has(&text, &["0 changed file(s)"]);
    assert_eq!(code, 0);
    let (code, text) = p.run(&["audit", "--base", "start"]);
    has(&text, &["src/lib.rs:2  unfinished"]);
    assert_eq!(code, 1);
    let (code, text) = p.run(&["audit", "--base", "nope"]);
    has(&text, &["does not know `nope`"]);
    assert_eq!(code, 3);
}

#[test]
fn old_warnings_are_not_blamed_on_new_work() {
    let p = Project::new();
    p.write("src/old.rs", "pub fn old(x: u64) -> u8 {\n    x as u8\n}\n");
    p.write("src/lib.rs", &format!("mod old;\npub use old::old;\n{LIB}"));
    p.commit();
    p.write("src/new.rs", "pub fn new(x: u64) -> u8 {\n    x as u8\n}\n");
    p.write(
        "src/lib.rs",
        &format!("mod new;\nmod old;\npub use new::new;\npub use old::old;\n{LIB}"),
    );
    let (code, text) = p.run(&["check"]);
    has(
        &text,
        &[
            "1 new warning(s) (1 on lines you did not touch",
            "src/new.rs:2  clippy::cast_possible_truncation",
        ],
    );
    assert!(!text.contains("src/old.rs"), "{text}");
    assert_eq!(code, 1);
}

#[test]
fn a_lint_is_not_a_compile_error() {
    let p = Project::new();
    let twice = "pub fn quote(c: char) -> bool {\n    c == 'x' || c == 'x'\n}\n";
    let test = "#[test]\nfn quotes() {\n    assert!(quote('y'));\n}\n";
    p.write("src/new.rs", &format!("{twice}\n{test}"));
    for deny in ["", "#![deny(clippy::eq_op)]\n"] {
        p.write(
            "src/lib.rs",
            &format!("{deny}mod new;\npub use new::quote;\n{LIB}"),
        );
        let (code, text) = p.run(&["check"]);
        assert_eq!(code, 1, "{text}");
        // The failing test is the real problem, so it has to be seen.
        has(&text, &["1 new warning(s)", "clippy::eq_op", "1 failed"]);
    }
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            if entry.file_name() != "target" {
                copy(&entry.path(), &to.join(entry.file_name()));
            }
        }
    } else {
        std::fs::copy(from, to).unwrap();
    }
}

/// `npx skills add` also puts a copy into `agent/skills`, which is not hidden.
#[test]
fn an_installed_copy_of_rustsure_is_not_the_project() {
    let p = Project::new();
    let skill = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    copy(skill, &p.0.join("agent/skills/rustsure"));
    let (code, text) = p.run(&["check"]);
    assert_eq!(code, 0, "{text}");
    has(&text, &["0 changed file(s)"]);
    let (_, text) = p.run(&["scan"]);
    assert!(!text.contains("port-from"), "{text}");
}

#[test]
fn fix_corrects_only_changed_lines() {
    let p = Project::new();
    let sloppy =
        |name: &str| format!("pub fn {name}() -> i32 {{\n    let mut x = 1;\n    return x;\n}}\n");
    p.write("src/lib.rs", &format!("{LIB}\n{}", sloppy("old")));
    p.commit();
    p.write(
        "src/lib.rs",
        &format!("{LIB}\n{}\n{}", sloppy("old"), sloppy("new")),
    );
    let (code, text) = p.run(&["check", "--fix"]);
    assert_eq!(code, 0, "{text}");
    has(
        &text,
        &[
            "fixed lint    ",
            "0 new warnings (3 on lines you did not touch",
        ],
    );
    let lib = std::fs::read_to_string(p.0.join("src/lib.rs")).unwrap();
    assert!(
        lib.contains(&sloppy("old")) && !lib.contains(&sloppy("new")),
        "{lib}"
    );
}

#[test]
fn compile_errors_are_grouped_with_a_hint() {
    let p = Project::new();
    p.write(
        "src/lib.rs",
        &format!("fn eat(_: String) {{}}\npub fn a(s: String) {{\n    eat(s);\n    eat(s);\n}}\npub fn b(s: String) {{\n    eat(s);\n    eat(s);\n}}\n\n{LIB}"),
    );
    let (code, text) = p.run(&["check"]);
    has(
        &text,
        &[
            "2 error(s)",
            "error[E0382]",
            "also 1 more: src",
            "think: Two places want",
            "does not compile yet",
        ],
    );
    assert_eq!(text.matches("error[E0382]").count(), 1, "{text}");
    assert_eq!(code, 1);
}

#[test]
fn deleting_a_failing_test_is_noticed() {
    let p = Project::new();
    p.write(
        "src/lib.rs",
        "pub fn half(n: u32) -> Option<u32> {\n    Some(n / 2)\n}\n",
    );
    let (code, text) = p.run(&["check"]);
    has(
        &text,
        &["weaker-tests", "1 test(s) removed", "verdict: FAIL"],
    );
    assert_eq!(code, 1);
    let (code, text) = p.run(&["check", "--allow-fewer-tests"]);
    has(&text, &["0 tests ran", "verdict: UNPROVEN"]);
    assert_eq!(code, 2);
}

#[test]
fn failing_and_hanging_tests_fail() {
    let p = Project::new();
    p.write("src/lib.rs", &LIB.replace("Some(2)", "Some(5)"));
    let (code, text) = p.run(&["check", "--github"]);
    has(
        &text,
        &[
            "0 passed, 1 failed",
            "---- tests::halves stdout ----",
            "left: Some(2)",
            "::error file=src/lib.rs,line=11,title=rustsure%3A test tests%3A%3Ahalves failed::assertion",
        ],
    );
    assert_eq!(code, 1);

    let hang = "std::thread::sleep(std::time::Duration::from_secs(120));\n        assert_eq!(half(4), Some(2));";
    p.write(
        "src/lib.rs",
        &LIB.replace("assert_eq!(half(4), Some(2));", hang),
    );
    let (code, text) = p.run(&["check", "--timeout", "8"]);
    has(&text, &["no output for 8 s"]);
    assert_eq!(code, 1);
}

#[test]
fn a_folder_without_git_is_judged_whole() {
    let p = Project::new();
    std::fs::remove_dir_all(p.0.join(".git")).unwrap();
    let (code, text) = p.run(&["check"]);
    has(&text, &["not a git repository", "verdict: PASS"]);
    assert_eq!(code, 0);
}

#[test]
fn api_and_scan_describe_the_project() {
    let p = Project::new();
    let (code, text) = p.run(&["api", "demo", "hal"]);
    has(
        &text,
        &["demo 0.1.0", "lib.rs:1  pub fn half(n: u32) -> Option<u32>"],
    );
    assert_eq!(code, 0);
    let (code, text) = p.run(&["api", "serde"]);
    has(&text, &["not a dependency", "cargo info serde"]);
    assert_eq!(code, 3);
    let (code, text) = p.run(&["scan"]);
    has(&text, &["demo 0.1.0  edition 2021", "about 1 tests"]);
    assert_eq!(code, 0);
}

/// Not a test: `drive` starts this very program as its agent. It makes the
/// mistakes of a small model, and corrects them when it is told.
#[test]
#[ignore = "the stand-in for an agent"]
fn agent() {
    let mut prompt = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut prompt).unwrap();
    let code = std::fs::read_to_string("src/lib.rs").unwrap();
    let (step, code) = if prompt.contains("Do not write any Rust yet") {
        // The first try fails. That has to come back as a message.
        let file = "target/rustsure/original.py";
        let script = std::fs::read_to_string(file).unwrap();
        let script = if prompt.contains("NameError") {
            script.replace("# 1.", "from old import double\n# 1.")
        } else {
            script + "for n in range(6): show(\"double\", double, n)\n"
        };
        std::fs::write(file, script).unwrap();
        ("ask", code)
    } else if prompt.contains("Report of the check") {
        has(
            &prompt,
            &[
                "error[E0308]",
                "port the doubler",
                "tests/original_behaviour.rs",
            ],
        );
        let test = "#[test]\nfn doubles() { assert_eq!(double(2), 4); }\n";
        ("fix", code.replace("\"2\"", "n * 2") + test)
    } else if prompt.contains("go through this list") {
        has(&prompt, &["port from python", "round", "real answers"]);
        let tests = std::fs::read_to_string("tests/original_behaviour.rs").unwrap();
        has(&tests, &["same!(wrong, double(5), 10);", "double(-1), -2"]);
        ("review", code)
    } else {
        has(&prompt, &["double(5) => 10"]);
        let wrong = "pub fn double(n: i64) -> i64 { \"2\" }\n";
        ("write", code + wrong)
    };
    std::fs::write("src/lib.rs", code).unwrap();
    let old = std::fs::read_to_string("target/steps").unwrap_or_default();
    std::fs::create_dir_all("target").unwrap();
    std::fs::write("target/steps", format!("{old}{step} ")).unwrap();
}

#[test]
fn drive_leads_an_agent_to_the_end() {
    let p = Project::new();
    p.write("old.py", "def double(n):\n    return n * 2\n");
    p.commit();
    let me = std::env::current_exe().unwrap();
    let agent = [me.to_str().unwrap(), "agent", "--exact", "--ignored"];
    let (code, out) = p.run(&[&["drive", "port the doubler", "--"], &agent[..]].concat());
    assert_eq!(code, 0, "{out}");
    let steps = std::fs::read_to_string(p.0.join("target/steps")).unwrap();
    assert_eq!(steps, "ask ask write fix review ", "{out}");
    assert!(out.contains("finished after 3 round(s)"), "{out}");
}

#[test]
fn original_turns_answers_into_tests() {
    let p = Project::new();
    p.write("old.py", "def halfDown(n):\n    return n // 2\n");
    p.commit();
    let (code, out) = p.run(&["original"]);
    assert!(
        code == 0 && out.contains("wrote target/rustsure/original.py"),
        "{out}"
    );

    let script = "from recorder import show\nfrom old import halfDown\nfor n in (1, 7, 8): show('halfDown', halfDown, n)\n";
    p.write("target/rustsure/original.py", script);
    let (_, out) = p.run(&["original"]);
    has(&out, &["halfDown(-7) => -4", "No tests yet"]);

    // The usual mistake: `/` rounds toward zero.
    p.write(
        "src/lib.rs",
        &format!("{LIB}\npub fn half_down(n: i64) -> i64 {{\n    n / 2\n}}\n"),
    );
    let (code, out) = p.run(&["original"]);
    assert!(code == 0 && out.contains("are now tests in"), "{out}");
    let (code, out) = p.run(&["check"]);
    assert_eq!(code, 1, "{out}");
    has(&out, &["half_down(-7) gives -3, the original gives -4"]);
}

#[test]
fn drive_does_not_run_an_original_that_changes_something() {
    let p = Project::new();
    p.write(
        "old.py",
        "import os\n\ndef clean(days):\n    os.remove('log')\n",
    );
    p.commit();
    // An "agent" that does nothing.
    let agent = ["--", "git", "--version"];
    let (_, out) = p.run(&[&["drive", "port the cleaner"], &agent[..]].concat());
    has(&out, &["old.py uses `os.remove`", "--original yes"]);
    assert!(!out.contains("ask the original program"), "{out}");
    let (_, out) = p.run(
        &[
            &["drive", "port the cleaner", "--original", "no"],
            &agent[..],
        ]
        .concat(),
    );
    assert!(!out.contains("os.remove"), "{out}");
}

#[test]
fn drive_says_when_the_agent_does_nothing() {
    let p = Project::new();
    // This change was there before, so it is not the agent's work.
    p.write("notes.txt", "to do");
    let (code, out) = p.run(&["drive", "add a doubler", "--", "git", "--version"]);
    assert_eq!(code, 3, "{out}");
    assert!(out.contains("the agent changed nothing"), "{out}");
}

#[test]
fn init_writes_the_steps_once() {
    let p = Project::new();
    p.write("AGENTS.md", "# House rules\n");
    for word in ["wrote the steps", "is up to date"] {
        let (code, out) = p.run(&["init"]);
        assert!(code == 0 && out.contains(word), "{out}");
    }
    let text = std::fs::read_to_string(p.0.join("AGENTS.md")).unwrap();
    assert!(
        text.starts_with("# House rules\n") && text.contains(" check`"),
        "{text}"
    );
}

/// Not a test: an agent that does good work first and then ruins it.
#[test]
#[ignore = "the stand-in for an agent"]
fn vandal() {
    let mut prompt = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut prompt).unwrap();
    let first = !prompt.contains("The Rust code in this folder was written");
    let code = std::fs::read_to_string("src/lib.rs").unwrap();
    let more = if first {
        "\npub fn double(n: i64) -> i64 {\n    n * 2\n}\n\n#[test]\nfn doubles() {\n    assert_eq!(double(2), 4);\n}\n"
    } else {
        std::fs::write("src/extra.rs", "pub fn extra() {}\n").unwrap();
        std::fs::remove_file(".gitignore").ok();
        "\npub fn broken() -> i64 {\n    \"x\"\n}\n"
    };
    std::fs::write("src/lib.rs", code + more).unwrap();
}

#[test]
fn drive_takes_back_what_made_it_worse() {
    let p = Project::new();
    p.write("old.py", "def double(n):\n    return n * 2\n");
    p.commit();
    let me = std::env::current_exe().unwrap();
    let agent = [me.to_str().unwrap(), "vandal", "--exact", "--ignored"];
    let (code, out) = p.run(&[&["drive", "add a doubler", "--"], &agent[..]].concat());
    assert_eq!(code, 0, "{out}");
    has(&out, &["the better state from before is back"]);
    let read = |path: &str| std::fs::read_to_string(p.0.join(path));
    let code = read("src/lib.rs").unwrap();
    assert!(
        code.contains("double") && !code.contains("broken"),
        "{code}"
    );
    assert!(read("src/extra.rs").is_err());
    // Without .gitignore the build folder looks like new files. It is left alone.
    assert!(
        read("target/CACHEDIR.TAG").is_ok() && read("target/rustsure/taken-back/target").is_err()
    );
    // Nothing is lost.
    let taken = read("target/rustsure/taken-back/src/lib.rs").unwrap();
    assert!(taken.contains("broken"));
    assert!(read("target/rustsure/taken-back/src/extra.rs").is_ok());
}
