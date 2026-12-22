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
    let (code, text) = p.run(&["check"]);
    has(
        &text,
        &[
            "0 passed, 1 failed",
            "---- tests::halves stdout ----",
            "left: Some(2)",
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
