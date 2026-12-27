//! Leads fake agents through real projects. Each one does what a real agent did, or could do.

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

/// What the task asks for, with a test.
const DOUBLE: &str = "
pub fn double(n: i64) -> i64 {
    n.saturating_mul(2)
}

#[test]
fn doubles() {
    assert_eq!(double(2), 4);
}
";

impl Project {
    /// A clean, committed project. What the agent writes down goes into the folder above it.
    fn new() -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let above = std::env::temp_dir().join(format!("rustsure drive {} {n}", std::process::id()));
        let p = Project(above.join("p"));
        p.write(
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        );
        p.write(".gitignore", "target\nCargo.lock\n");
        p.write("src/lib.rs", LIB);
        p.git(&["init", "-q"]);
        p.git(&["config", "core.autocrlf", "false"]);
        p.git(&["config", "user.name", "t"]);
        p.git(&["config", "user.email", "t@example.com"]);
        p.commit();
        p
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// Empty if there is no such file.
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).unwrap_or_default()
    }

    fn git(&self, args: &[&str]) {
        git(&self.0, args);
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "x"]);
    }

    /// Leads the fake agent. It takes one of the steps for every call, and then repeats the last.
    fn drive(&self, steps: &str, options: &[&str]) -> (i32, String) {
        let me = std::env::current_exe().unwrap();
        let agent = [me.to_str().unwrap(), "agent", "--exact", "--ignored"];
        self.run(
            &[&["drive", "add a doubler"], options, &["--"], &agent].concat(),
            steps,
        )
    }

    fn run(&self, args: &[&str], steps: &str) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_rustsure"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("CARGO_TARGET_DIR")
            .env("STEPS", steps)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.code().unwrap(), text)
    }

    /// The prompt of this call, counted from 1. Empty if there was no such call.
    fn prompt(&self, call: usize) -> String {
        self.read(&format!("../prompt{call}"))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // rustsure: ok the system cleans its temp folder if this fails
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

fn git(folder: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "`{part}` is missing in:\n{text}");
    }
}

/// Not a test: `drive` starts this very program as its agent.
#[test]
#[ignore = "the stand-in for an agent"]
fn agent() {
    let mut prompt = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut prompt).unwrap();
    let mut call = 1;
    while Path::new(&format!("../prompt{call}")).exists() {
        call += 1;
    }
    std::fs::write(format!("../prompt{call}"), &prompt).unwrap();
    let steps = std::env::var("STEPS").unwrap();
    let steps: Vec<&str> = steps.split(' ').collect();
    for action in steps[(call - 1).min(steps.len() - 1)].split('+') {
        act(action);
    }
}

fn add(path: &str, text: &str) {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    std::fs::write(path, old + text).unwrap();
}

fn act(action: &str) {
    let here = Path::new(".");
    match action {
        "good" => add("src/lib.rs", DOUBLE),
        "wrong" => add("src/lib.rs", &DOUBLE.replace("), 4", "), 5")),
        "broken" => add("src/lib.rs", "\npub fn broken() -> i64 {\n    \"x\"\n}\n"),
        "crash" => std::process::exit(1),
        "delete-tests" if Path::new("tests").exists() => {
            std::fs::remove_dir_all("tests").unwrap();
        }
        "bad-manifest" => add("Cargo.toml", "\n[dependencies\n"),
        "repair-manifest" => {
            let text = std::fs::read_to_string("Cargo.toml").unwrap();
            std::fs::write("Cargo.toml", text.replace("\n[dependencies\n", "")).unwrap();
        }
        "delete-manifest" => {
            std::fs::remove_file("Cargo.toml").ok();
        }
        "nothing" | "delete-tests" => {}
        "other-file" => std::fs::write("a.txt", "agent").unwrap(),
        "commit" => {
            git(here, &["add", "-A"]);
            git(here, &["commit", "-qm", "agent"]);
        }
        _ => panic!("no such action: {action}"),
    }
}

#[test]
fn a_folder_that_was_deleted_comes_back() {
    let p = Project::new();
    let test = "#[test]\nfn quarter() {\n    assert_eq!(demo::half(8), Some(4));\n}\n";
    p.write("tests/a.rs", test);
    p.commit();
    let (code, out) = p.drive("wrong broken+delete-tests", &["--rounds", "3"]);
    has(&out, &["the better state from before is back"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(p.read("tests/a.rs"), test);
    assert!(!p.read("src/lib.rs").contains("broken"));
}

/// The branch `main` has moved on in the meantime. Its newer files are not ours.
#[test]
fn a_file_comes_back_as_it_was_on_this_branch() {
    let p = Project::new();
    // The default of Git for Windows. The line ends have to stay as they are, too.
    p.git(&["config", "core.autocrlf", "true"]);
    p.write("a.txt", "one\r\n");
    p.commit();
    p.git(&["branch", "-M", "main"]);
    p.git(&["checkout", "-qb", "work"]);
    p.git(&["checkout", "-q", "main"]);
    p.write("a.txt", "two\r\n");
    p.commit();
    p.git(&["checkout", "-q", "work"]);
    let options = ["--rounds", "3", "--base", "main"];
    let (_, out) = p.drive("wrong broken+other-file", &options);
    has(&out, &["the better state from before is back"]);
    assert_eq!(p.read("a.txt"), "one\r\n");
}

#[test]
fn the_better_state_is_also_back_when_the_agent_gives_up() {
    let p = Project::new();
    let (code, out) = p.drive("wrong broken crash", &[]);
    has(&out, &["the agent does not go on", "1 failed"]);
    assert_eq!(code, 1, "{out}");
    assert!(!p.read("src/lib.rs").contains("broken"), "{out}");
}

#[test]
fn the_better_state_comes_back_without_git() {
    let p = Project::new();
    std::fs::remove_dir_all(p.0.join(".git")).unwrap();
    let (_, out) = p.drive("wrong broken+other-file", &["--rounds", "3"]);
    has(&out, &["the better state from before is back"]);
    let code = p.read("src/lib.rs");
    assert!(
        code.contains("double") && !code.contains("broken"),
        "{code}"
    );
    assert_eq!(p.read("a.txt"), "");
    assert_eq!(p.read("target/rustsure/taken-back/a.txt"), "agent");
}

#[test]
fn a_broken_manifest_is_a_reason_to_go_on() {
    let p = Project::new();
    let (code, out) = p.drive("good+bad-manifest repair-manifest nothing", &[]);
    assert_eq!(code, 0, "{out}");
    has(
        &p.prompt(2),
        &["Report of the check", "unclosed table", "Cargo.toml:8"],
    );
    has(&out, &["finished"]);
}

#[test]
fn a_deleted_manifest_comes_back() {
    let p = Project::new();
    let manifest = p.read("Cargo.toml");
    let (_, out) = p.drive("wrong delete-manifest", &["--rounds", "3"]);
    has(&out, &["the better state from before is back", "1 failed"]);
    assert_eq!(p.read("Cargo.toml"), manifest);
}
