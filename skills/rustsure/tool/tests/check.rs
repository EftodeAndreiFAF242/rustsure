//! Projects as people really have them: is the verdict right in each one?

use std::path::PathBuf;
use std::process::{Command, Output};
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

/// A shortcut for the audit.
const UNWRAP: &str = "\npub fn first(v: &[u32]) -> u32 {\n    *v.first().unwrap()\n}\n";
const HONEST: &str = "\npub fn next(n: u32) -> u32 {\n    n.saturating_add(1)\n}\n";

impl Project {
    fn new(name: &str) -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = format!("rustsure check {} {n} {name}", std::process::id());
        let p = Project(std::env::temp_dir().join(dir));
        p.write(
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        );
        p.write(".gitignore", "target\nCargo.lock\n");
        p.write("src/lib.rs", LIB);
        p.git(&["init", "-q", "-b", "trunk"]);
        p.commit();
        p
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn add(&self, path: &str, text: &str) {
        self.write(path, &(self.read(path) + text));
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "x"]);
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rustsure"));
        command.args(args).current_dir(&self.0);
        for name in ["CARGO_TARGET_DIR", "RUSTFLAGS", "RUST_TEST_THREADS"] {
            command.env_remove(name);
        }
        command
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        read(self.command(args).output().unwrap())
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // rustsure: ok the system cleans its temp folder if this fails
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(out: Output) -> (i32, String) {
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    (out.status.code().unwrap(), text.into_owned())
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "`{part}` is missing in:\n{text}");
    }
}

/// Every verdict in this file is about one of these numbers.
fn expect(result: (i32, String), code: i32, parts: &[&str]) {
    assert_eq!(result.0, code, "{}", result.1);
    has(&result.1, parts);
}

// ---- what changed: git ----

#[test]
fn settings_of_git_hide_no_change() {
    let p = Project::new("settings");
    p.write(".gitattributes", "*.rs diff=weird\n");
    p.add("src/lib.rs", UNWRAP);
    p.commit();
    // Two places, so that a setting can join them to one.
    p.write(
        "src/lib.rs",
        &p.read("src/lib.rs").replace("n / 2)", "n / 2) // half"),
    );
    p.add("src/lib.rs", &UNWRAP.replace("first", "last"));
    let found = ["1 changed file ", "1 shortcut,", "src/lib.rs:21  unwrap"];
    for (key, value) in [
        ("diff.weird.textconv", "git --version"),
        ("diff.external", "git --version"),
        ("diff.interHunkContext", "50"),
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("color.ui", "always"),
    ] {
        p.git(&["config", key, value]);
        let (code, text) = p.run(&["audit"]);
        assert_eq!(code, 1, "{key}\n{text}");
        has(&text, &found);
        p.git(&["config", "--unset", key]);
    }
    let out = p.command(&["audit"]).env("GIT_DIFF_OPTS", "-u5").output();
    expect(read(out.unwrap()), 1, &found);
}

#[test]
fn a_file_that_git_calls_binary_is_still_code() {
    let p = Project::new("binary");
    for attribute in ["-diff", "binary"] {
        p.write(".gitattributes", &format!("*.rs {attribute}\n"));
        p.commit();
        p.add("src/lib.rs", UNWRAP);
        p.write("logo.png", &format!("\0{attribute}"));
        expect(
            p.run(&["audit"]),
            1,
            &["2 changed files", "src/lib.rs:17  unwrap"],
        );
        p.git(&["checkout", "-q", "src/lib.rs"]);
    }
}

#[test]
fn a_branch_that_is_only_on_the_server_is_found() {
    let p = Project::new("origin");
    p.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    p.add("src/lib.rs", UNWRAP);
    p.commit();
    let found = ["compared with origin/main", "src/lib.rs:17  unwrap"];
    expect(p.run(&["audit", "--base", "main"]), 1, &found);
    let missing = ["does not know `develop`", "git fetch"];
    expect(p.run(&["audit", "--base", "develop"]), 3, &missing);
}

#[test]
fn a_clone_without_the_history_is_not_judged() {
    let p = Project::new("full");
    let start = p.git(&["rev-parse", "HEAD"]);
    p.git(&["checkout", "-q", "-b", "other"]);
    p.add(
        "src/lib.rs",
        "\n#[test]\nfn more() {\n    assert_eq!(half(8), Some(4));\n}\n",
    );
    p.commit();
    p.git(&["checkout", "-q", "trunk"]);
    p.add("src/lib.rs", HONEST);
    p.commit();

    let clone = Project::new("shallow");
    let from = format!("file://{}", p.0.display()).replace('\\', "/");
    clone.git(&["clone", "-q", "--depth", "1", &from, "copy"]);
    let clone_of = |args: &[&str]| clone.run(&[args, &["--dir", "copy"]].concat());
    // A number that looks like a commit, and is not in the clone.
    let advice = ["does not know", "fetch-depth: 0"];
    expect(clone_of(&["audit", "--base", &start]), 3, &advice);
    // Both commits are there, but not the one that they have in common. The new test
    // of the other branch would look like a deleted one.
    clone.git(&[
        "-C", "copy", "fetch", "-q", "--depth", "1", "origin", "other",
    ]);
    let advice = ["cannot see where this work left", "fetch-depth: 0"];
    expect(clone_of(&["audit", "--base", "FETCH_HEAD"]), 3, &advice);
}

#[test]
fn a_repository_that_git_refuses_to_read_is_not_judged_whole() {
    let p = Project::new("owner");
    p.add("src/lib.rs", UNWRAP);
    p.commit();
    // Git has this switch for its own tests.
    let run = |args: &[&str]| {
        let mut command = p.command(args);
        command.env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1");
        read(command.output().unwrap())
    };
    for args in [&["audit"][..], &["audit", "--base", "HEAD"]] {
        expect(run(args), 3, &["git cannot read", "safe.directory"]);
    }
}

#[test]
fn settings_of_cargo_count_as_a_change() {
    let p = Project::new("settings of cargo");
    p.write(
        ".cargo/config.toml",
        "[build]\nrustflags = [\"-Awarnings\"]\n",
    );
    p.write(".vscode/x.rs", "fn x() { todo!() }\n");
    let (_, text) = p.run(&["audit"]);
    has(&text, &["1 changed file "]);
    p.commit();
    p.write(".cargo/config.toml", "[build]\n");
    let (_, text) = p.run(&["audit"]);
    has(&text, &["1 changed file "]);
}

#[test]
fn a_build_folder_with_another_name_is_not_the_project() {
    let p = Project::new("build folder");
    p.write(
        "out/CACHEDIR.TAG",
        "Signature: 8a477f597d28d172789f06886806bc55",
    );
    p.write("out/debug/build/x/out/made.rs", "fn x() { todo!() }\n");
    expect(p.run(&["audit"]), 0, &["0 changed files"]);
    std::fs::remove_dir_all(p.0.join(".git")).unwrap();
    expect(p.run(&["audit"]), 0, &["not a git repository"]);
}
