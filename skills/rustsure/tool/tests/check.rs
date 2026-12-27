//! Projects as people really have them: is the verdict right in each one?

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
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

/// For tests that are about `--timeout`. The clock starts before the test program does,
/// and a slow computer needs seconds to start a new one.
const TIMEOUT: &str = "10";

/// A shortcut for the audit.
const UNWRAP: &str = "\npub fn first(v: &[u32]) -> u32 {\n    *v.first().unwrap()\n}\n";
/// A warning for the lint stage.
const CAST: &str = "\npub fn cut(v: u64) -> u8 {\n    v as u8\n}\n";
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

    /// Does not wait for a process that is left behind. On Windows that one would hold
    /// a pipe of this test open.
    fn run_into_file(&self, mut command: Command) -> (i32, String) {
        let report = std::fs::File::create(self.0.join("report")).unwrap();
        command.stdout(report.try_clone().unwrap()).stderr(report);
        let status = command.status().unwrap();
        (status.code().unwrap(), self.read("report"))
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
fn more_steps_back_than_there_are_commits_mean_the_first_one() {
    let p = Project::new("young");
    let all = ["audit", "--base", "HEAD~20"];
    let one = "0 changed files compared with the first commit (there is only 1)";
    expect(p.run(&all), 0, &[one]);
    p.add("src/lib.rs", UNWRAP);
    p.commit();
    p.add("src/lib.rs", HONEST);
    p.commit();
    let three = "1 changed file compared with the first commit (there are only 3)";
    expect(p.run(&all), 1, &[three, "unwrap"]);
    expect(p.run(&["audit", "--base", "HEAD~2"]), 1, &["with HEAD~2"]);
    expect(p.run(&["audit", "--base", "HEAD~x"]), 3, &["does not know"]);

    // Here nobody knows how many there are.
    let clone = Project::new("young-shallow");
    let from = format!("file://{}", p.0.display()).replace('\\', "/");
    clone.git(&["clone", "-q", "--depth", "2", &from, "copy"]);
    let result = clone.run(&[&all[..], &["--dir", "copy"]].concat());
    expect(result, 3, &["does not know", "fetch-depth: 0"]);
}

#[test]
fn a_repository_that_git_refuses_to_read_is_not_judged_whole() {
    let p = Project::new("owner");
    p.add("src/lib.rs", UNWRAP);
    p.commit();
    // Git has this switch for its own tests. The machines of GitHub trust every folder,
    // so the settings of the machine must not count here.
    p.write(".git/no-settings", "");
    let run = |args: &[&str]| {
        let mut command = p.command(args);
        command
            .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", p.0.join(".git/no-settings"));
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

// ---- what ran: tests ----

const QUITS: &str = "\
#[test]
fn a() {
    std::process::exit(0);
}

#[test]
fn b() {
    assert_eq!(1, 2);
}
";

#[test]
fn a_test_that_ends_the_program_is_not_a_pass() {
    let p = Project::new("exit");
    p.write("tests/quits.rs", QUITS);
    let why = [
        "1 passed, but tests/quits.rs ended before",
        "process::exit",
        "verdict: FAIL",
    ];
    expect(p.run(&["check"]), 1, &why);
}

#[test]
fn a_process_that_a_test_leaves_behind_is_not_a_hanging_test() {
    let p = Project::new("server");
    let server = "\
#[test]
fn starts_a_server() {
    let me = std::env::current_exe().expect(\"a path\");
    let args = [\"server\", \"--exact\", \"--ignored\", \"--nocapture\"];
    let mut server = std::process::Command::new(me);
    // It keeps the pipes open, and prints `running 1 test` some time later.
    let child = server.args(args).spawn();
    assert!(child.is_ok());
}

#[test]
#[ignore = \"not a test: the server\"]
fn server() {
    for _ in 0..300 {
        if std::path::Path::new(\"stop\").exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}
";
    p.write("tests/server.rs", server);
    let result = p.run_into_file(p.command(&["check", "--timeout", TIMEOUT]));
    p.write("stop", "");
    let passed = ["2 passed, 1 ignored", "verdict: PASS"];
    expect(result, 0, &passed);
}

#[test]
fn a_crash_is_shown_also_behind_many_good_tests() {
    let p = Project::new("crash");
    let good: Vec<String> = (0..40)
        .map(|n| format!("#[test]\nfn good{n}() {{}}\n"))
        .collect();
    p.write("tests/z_good.rs", &good.join("\n"));
    p.write(
        "tests/deep.rs",
        "#[test]\nfn falls() {\n    std::process::abort();\n}\n",
    );
    let (code, text) = p.run(&["check"]);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        &[
            "41 passed, but not everything ran well: `cargo test --test deep`",
            "process didn't exit successfully",
        ],
    );
    assert!(!text.contains("good7"), "{text}");
}

#[test]
fn the_reason_of_a_failed_test_is_short_and_there() {
    let p = Project::new("noise");
    let noisy = "\
#[test]
fn noisy() {
    for n in 0..50 {
        println!(\"step {n}\");
    }
    assert_eq!(vec![0u8; 20_000], vec![1u8; 20_000]);
}
";
    p.write("tests/noisy.rs", noisy);
    let (code, text) = p.run(&["check", "--github"]);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        &[
            "assertion `left == right` failed",
            "::error file=tests/noisy.rs,line=6,title=rustsure%3A test noisy failed",
        ],
    );
    assert!(text.len() < 8_000, "{} bytes", text.len());
}

#[test]
fn a_test_program_without_a_count_is_a_test() {
    let p = Project::new("harness");
    p.write("src/lib.rs", LIB.split("\n#[cfg(test)]").next().unwrap());
    p.add("Cargo.toml", "[[test]]\nname = \"own\"\nharness = false\n");
    // Dots for longer than `TIMEOUT`, and never the end of a line.
    let own = "\
use std::io::Write;

fn main() {
    for _ in 0..22 {
        print!(\".\");
        std::io::stdout().flush().expect(\"a terminal\");
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    assert_eq!(demo::half(4), Some(2));
}
";
    p.write("tests/own.rs", own);
    p.commit();
    let run = || p.run(&["check", "--timeout", TIMEOUT]);
    expect(run(), 0, &["1 program without a count", "verdict: PASS"]);
    let wrong = own.replace("Some(2)", "Some(3)").replace("0..22", "0..1");
    p.write("tests/own.rs", &wrong);
    expect(
        run(),
        1,
        &["`cargo test --test own`", "Some(3)", "verdict: FAIL"],
    );
}

#[test]
fn a_hanging_test_is_named_and_leaves_nothing_behind() {
    let p = Project::new("hangs");
    let hangs = "\
#[test]
fn fast() {}

#[test]
fn stuck() {
    let me = std::env::current_exe().expect(\"a path\");
    let args = [\"child\", \"--exact\", \"--ignored\"];
    let out = std::process::Command::new(me).args(args).output();
    assert!(out.is_ok());
}

#[test]
#[ignore = \"not a test: what the other one starts\"]
fn child() {
    for n in 0..300 {
        std::fs::write(\"alive\", n.to_string()).expect(\"a disk\");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}
";
    p.write("tests/hangs.rs", hangs);
    let mut command = p.command(&["check", "--timeout", TIMEOUT]);
    // One at a time, so there is no line about a test that runs for long.
    command.env("RUST_TEST_THREADS", "1");
    let result = p.run_into_file(command);
    let why = [
        "no output for 10 s",
        "Still running: stuck",
        "verdict: FAIL",
    ];
    expect(result, 1, &why);
    // The child counts while it lives. On a busy computer its end can take a moment.
    let has_stopped = || {
        let last = p.read("alive");
        std::thread::sleep(std::time::Duration::from_secs(2));
        last == p.read("alive")
    };
    assert!((0..5).any(|_| has_stopped()), "the child still runs");
}

#[test]
fn tests_for_another_system_are_unproven() {
    let p = Project::new("wasm");
    // Any program that is not for this computer will do, so take one that is no program.
    p.write(
        ".cargo/config.toml",
        "[target.'cfg(all())']\nrunner = \"not-installed-anywhere\"\n",
    );
    p.write("src/lib.rs", LIB);
    p.commit();
    let why = ["cannot run here", "-- --target ", "verdict: UNPROVEN"];
    expect(p.run(&["check"]), 2, &why);
}

// ---- format ----

const UGLY: &str = "\npub fn ugly( a:u32 )->u32{a}\n";

#[test]
fn only_new_disorder_is_reported() {
    let p = Project::new("fmt");
    for name in ["ugly", "tidy", "more"] {
        p.write(&format!("src/{name}.rs"), HONEST.trim_start());
    }
    p.add(
        "src/lib.rs",
        "pub mod more;\npub mod tidy;\npub mod ugly;\n",
    );
    p.add("src/ugly.rs", UGLY);
    p.commit();

    // The whole project does not pass, and neither does a file that was changed.
    p.add("src/ugly.rs", &HONEST.replace("next", "after"));
    p.add("src/tidy.rs", &HONEST.replace("next", "after"));
    let (_, text) = p.run(&["check"]);
    has(
        &text,
        &[
            "ok    fmt (1 old file not formatted before",
            "verdict: PASS",
        ],
    );

    // `cargo fmt --all` would also change the old file.
    p.add("src/tidy.rs", UGLY);
    let (code, text) = p.run(&["check"]);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        &[
            "FAIL  fmt     src/tidy.rs (1 old file",
            "`rustfmt --edition 2021 <file>`",
        ],
    );

    p.git(&["checkout", "-q", "."]);
    p.write("src/new.rs", UGLY.trim_start());
    p.add("src/lib.rs", "pub mod new;\n");
    let (_, text) = p.run(&["check"]);
    has(&text, &["FAIL  fmt     src/lib.rs, src/new.rs (1 old file"]);
}

#[test]
fn code_that_rustfmt_cannot_read_is_not_badly_formatted() {
    let p = Project::new("generated");
    // The build script writes this module, so it is not there before the first build.
    p.write(
        "build.rs",
        "fn main() {\n    std::fs::write(\"src/made.rs\", \"\").expect(\"a disk\");\n}\n",
    );
    p.write("src/lib.rs", &format!("mod made;\n\n{LIB}"));
    p.write(".gitignore", "target\nCargo.lock\nsrc/made.rs\n");
    p.commit();
    let known = ["skip  fmt     rustfmt cannot read this", "verdict: PASS"];
    expect(p.run(&["check"]), 0, &known);
}

// ---- lints ----

#[test]
fn a_project_where_warnings_are_errors_can_have_old_ones() {
    let p = Project::new("deny");
    p.add("src/lib.rs", "\npub fn old() {\n    let x = 1;\n}\n");
    p.commit();
    p.add("src/lib.rs", HONEST);
    let run = |flags: &str| {
        let mut command = p.command(&["check", "--fast"]);
        read(command.env("RUSTFLAGS", flags).output().unwrap())
    };
    expect(run("-Dwarnings"), 0, &["0 new warnings (2 on lines"]);
    p.add("src/lib.rs", CAST);
    let both = [
        "1 new warning (2 on lines",
        "clippy::cast_possible_truncation",
    ];
    expect(run("-Dwarnings"), 1, &both);
}

#[test]
fn a_benchmark_for_nightly_does_not_stop_the_check() {
    let p = Project::new("bench");
    let bench = "#![feature(test)]\nextern crate test;\n\n#[bench]\nfn b(b: &mut test::Bencher) {\n    b.iter(|| demo::half(4));\n}\n";
    p.write("benches/speed.rs", bench);
    p.commit();
    p.add("src/lib.rs", HONEST);
    let mut command = p.command(&["check"]);
    // On a nightly compiler there is nothing to see here.
    let is_nightly = p.run(&["check", "--fast"]).1.contains("nightly 2");
    if !is_nightly {
        let known = [
            "1 benchmark for a nightly compiler left out",
            "verdict: PASS",
        ];
        expect(read(command.output().unwrap()), 0, &known);
        // The rest is checked all the same.
        p.add("src/lib.rs", CAST);
        expect(p.run(&["check"]), 1, &["1 new warning", "1 benchmark"]);
        // A new one is the work of this change.
        p.write("benches/new.rs", bench);
        expect(p.run(&["check"]), 1, &["E0554", "benches"]);
    }
}

#[test]
fn a_moved_file_brings_no_new_warnings() {
    let p = Project::new("moved");
    p.write("src/old.rs", CAST.trim_start());
    p.add("src/lib.rs", "\nmod old;\npub use old::cut;\n");
    p.commit();
    p.git(&["mv", "src/old.rs", "src/fresh.rs"]);
    let lib = p.read("src/lib.rs").replace("old", "fresh");
    p.write("src/lib.rs", &lib);
    expect(p.run(&["check"]), 0, &["0 new warnings", "verdict: PASS"]);
    // The old line excuses one new line, not two.
    p.add("src/fresh.rs", &CAST.replace("cut", "cut_again"));
    expect(
        p.run(&["check"]),
        1,
        &["2 new warnings (1 on lines", "src/fresh.rs:6"],
    );
}

#[test]
fn the_lints_that_a_project_switched_off_stay_off() {
    let p = Project::new("lints table");
    p.add(
        "Cargo.toml",
        "\n[lints.clippy]\ncast_possible_truncation = \"allow\"\n",
    );
    p.commit();
    p.add("src/lib.rs", CAST);
    expect(p.run(&["check"]), 0, &["0 new warnings (", "verdict: PASS"]);
}

#[test]
fn a_change_inside_of_an_old_block_is_not_blamed_for_the_block() {
    let p = Project::new("block");
    let block = "
pub fn old(a: u32, b: u32) -> u32 {
    let mut sum = 0;
    if a > 1 {
        if b > 1 {
            sum += 1;
        }
    }
    sum
}
";
    p.add("src/lib.rs", block);
    p.commit();
    p.write("src/lib.rs", &p.read("src/lib.rs").replace("+= 1", "+= 2"));
    let changed = p.read("src/lib.rs");
    expect(p.run(&["check", "--fix"]), 0, &["0 new warnings ("]);
    assert_eq!(p.read("src/lib.rs"), changed);
}

#[test]
fn a_new_await_under_an_old_lock_is_new() {
    let p = Project::new("await");
    let old = "
pub async fn tick() {}

pub async fn add(m: &std::sync::Mutex<u32>) -> u32 {
    let mut guard = m.lock().expect(\"never poisoned\");
    *guard += 1;
    *guard
}
";
    p.add("src/lib.rs", old);
    p.commit();
    let new = p
        .read("src/lib.rs")
        .replace("+= 1;", "+= 1;\n    tick().await;");
    p.write("src/lib.rs", &new);
    expect(p.run(&["check"]), 1, &["clippy::await_holding_lock"]);
}

#[test]
fn a_module_with_a_path_of_its_own_is_checked() {
    let p = Project::new("path");
    p.write("shared/x.rs", HONEST.trim_start());
    p.add("src/lib.rs", "\n#[path = \"../shared/x.rs\"]\npub mod x;\n");
    p.commit();
    p.add("shared/x.rs", CAST);
    expect(p.run(&["check"]), 1, &["shared/x.rs:6  clippy::cast"]);
}

#[test]
fn options_for_cargo_reach_the_right_command() {
    let p = Project::new("options");
    p.add("Cargo.toml", "members = [\"other\"]\n");
    p.write(
        "other/Cargo.toml",
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    p.write(
        "other/src/lib.rs",
        "pub fn broken() -> u8 {\n    \"no\"\n}\n",
    );
    p.commit();
    expect(p.run(&["check"]), 1, &["E0308"]);
    let member = [
        "check",
        "--",
        "-p",
        "demo",
        "halves",
        "--",
        "--test-threads=1",
    ];
    expect(p.run(&member), 0, &["1 passed", "verdict: PASS"]);
}

#[test]
fn an_error_without_a_place_is_shown() {
    let p = Project::new("linker");
    p.write(
        "build.rs",
        "#[link(name = \"not_there_at_all\")]\nextern \"C\" {\n    fn nope();\n}\n\nfn main() {\n    // SAFETY: it never gets as far as this\n    unsafe { nope() }\n}\n",
    );
    expect(p.run(&["check"]), 1, &["FAIL  build", "not_there_at_all"]);
}

#[test]
fn fix_does_not_break_what_compiles() {
    let p = Project::new("fix");
    // Clippy calls this import unused, but the tests get it from here.
    let lib = LIB.replace(
        "assert_eq!(half(3), None);",
        "assert_eq!(half(3), None);\n        assert!(HashMap::<u32, u32>::new().is_empty());",
    );
    let sloppy = "\npub fn one() -> i32 {\n    return 1;\n}\n";
    p.write(
        "src/lib.rs",
        &format!("use std::collections::HashMap;\n\n{lib}{sloppy}"),
    );
    let (_, text) = p.run(&["check", "--fix"]);
    has(
        &text,
        &["fixed lint    1 warning", "unused_imports", "1 passed"],
    );
    let fixed = p.read("src/lib.rs");
    assert!(
        fixed.starts_with("use std") && !fixed.contains("return 1"),
        "{fixed}"
    );
}

// ---- which project, and how it is called ----

const PACKAGE: &str = "[package]\nname = \"NAME\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

/// The audit reads the files to find the project, `check` asks cargo. Both have to
/// come to the same folder.
#[test]
fn the_audit_finds_the_same_project_as_cargo() {
    let p = Project::new("layouts");
    let package = |name: &str, more: &str| {
        let manifest = PACKAGE.replace("NAME", &name.replace('/', "-")) + more;
        p.write(&format!("{name}/Cargo.toml"), &manifest);
        p.write(&format!("{name}/src/lib.rs"), "");
    };
    p.write(
        "Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\nexclude = [\n  \"alone\", # not ours\n]\n",
    );
    std::fs::remove_dir_all(p.0.join("src")).unwrap();
    package("crates/member", "");
    package("alone", "");
    package("own", "\n[workspace]\n");
    p.commit();
    for name in ["crates/member", "alone", "own"] {
        p.write(&format!("{name}/src/lib.rs"), UNWRAP.trim_start());
    }
    for (folder, changes) in [
        (".", 3),
        ("crates/member/src", 3),
        ("alone", 1),
        ("own/src", 1),
    ] {
        let files = format!("{changes} changed file");
        let args = ["--dir", folder];
        expect(p.run(&[&["audit"], &args[..]].concat()), 1, &[&files]);
        let fast = [&["check", "--fast"], &args[..]].concat();
        expect(p.run(&fast), 1, &[&files]);
    }
}

#[test]
fn the_audit_needs_no_toolchain() {
    let p = Project::new("toolchain");
    // Rustup would try to download it. There is no such version.
    p.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.0.99\"\n");
    p.commit();
    p.add("src/lib.rs", UNWRAP);
    let found = ["1 changed file ", "src/lib.rs:17  unwrap"];
    let mut command = p.command(&["audit"]);
    command.env_remove("RUSTUP_TOOLCHAIN");
    expect(read(command.output().unwrap()), 1, &found);

    // Nor does it need cargo: only git is left here.
    let paths = std::env::var_os("PATH").unwrap();
    let is_in = |dir: &PathBuf, name: &str| {
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        dir.join(file).is_file()
    };
    let others: Vec<PathBuf> = std::env::split_paths(&paths)
        .filter(|dir| !is_in(dir, "cargo"))
        .collect();
    if others.iter().any(|dir| is_in(dir, "git")) {
        let mut command = p.command(&["audit"]);
        command.env("PATH", std::env::join_paths(others).unwrap());
        expect(read(command.output().unwrap()), 1, &found);
    }
}

#[test]
fn a_folder_without_a_project_gets_advice() {
    let p = Project::new("monorepo");
    std::fs::rename(p.0.join("Cargo.toml"), p.0.join("moved")).unwrap();
    std::fs::create_dir_all(p.0.join("backend")).unwrap();
    std::fs::rename(p.0.join("moved"), p.0.join("backend/Cargo.toml")).unwrap();
    for command in ["check", "audit"] {
        let advice = [
            "no Cargo.toml in",
            "There is 1 project below it",
            "--dir backend",
        ];
        expect(p.run(&[command]), 3, &advice);
        let advice = ["there is no folder `nowhere`"];
        expect(p.run(&[command, "--dir", "nowhere"]), 3, &advice);
    }
    let advice = ["unknown option `--all-features`", "check -- --all-features"];
    expect(p.run(&["check", "--all-features"]), 3, &advice);
    std::fs::remove_file(p.0.join("backend/Cargo.toml")).unwrap();
    expect(p.run(&["scan"]), 3, &["no Cargo.toml in", "`cargo init`"]);
}

#[test]
fn a_broken_manifest_is_a_fail_and_a_missing_one_is_not() {
    let p = Project::new("broken manifest");
    p.add("Cargo.toml", "\n[dependencies\n");
    let found = [
        "  FAIL  build   cargo cannot read",
        "Cargo.toml",
        "verdict: FAIL",
    ];
    expect(p.run(&["check"]), 1, &found);
    std::fs::remove_file(p.0.join("Cargo.toml")).unwrap();
    expect(p.run(&["check"]), 3, &["no Cargo.toml in"]);
}

#[test]
fn nobody_has_to_read_the_whole_report() {
    let p = Project::new("pipe");
    p.write("old.py", "def double(n):\n    return n * 2\n");
    p.add("src/lib.rs", UNWRAP);
    for args in [
        &["check"][..],
        &["check", "--fast"],
        &["audit"],
        &["scan"],
        &["api", "demo"],
        &["original"],
        &["drive", "add a doubler", "--", "git", "--version"],
        &["help"],
    ] {
        let mut command = p.command(args);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        drop(child.stdout.take()); // like `| head -0`
        let (code, text) = read(child.wait_with_output().unwrap());
        assert_eq!((code, text.as_str()), (3, ""), "{args:?}");
    }
}

#[test]
fn a_report_has_no_colours_in_it() {
    let p = Project::new("colours");
    p.write("build.rs", "fn main() {\n    panic!(\"no protoc\");\n}\n");
    let mut command = p.command(&["check"]);
    let out = command.env("CARGO_TERM_COLOR", "always").output().unwrap();
    let (code, text) = read(out);
    assert!(code == 1 && text.contains("no protoc"), "{text}");
    assert!(!text.contains('\u{1b}'), "{text:?}");
}

#[test]
fn a_change_next_to_the_project_is_mentioned() {
    let p = Project::new("next to it");
    for name in ["app", "shared"] {
        let manifest = PACKAGE.replace("NAME", name) + "\n[workspace]\n";
        p.write(&format!("{name}/Cargo.toml"), &manifest);
        p.write(&format!("{name}/src/lib.rs"), "");
    }
    p.commit();
    let (_, text) = p.run(&["audit", "--dir", "app"]);
    assert!(!text.contains("note:"), "{text}");
    p.write("shared/src/lib.rs", UNWRAP.trim_start());
    p.write("shared/src/new.rs", UNWRAP.trim_start());
    for command in [&["audit"][..], &["check", "--fast"]] {
        let (_, text) = p.run(&[command, &["--dir", "app"]].concat());
        has(
            &text,
            &["2 changed Rust files outside", "shared/src/lib.rs"],
        );
    }
}

#[test]
fn a_new_test_that_never_ran_is_mentioned() {
    let p = Project::new("orphan");
    let test = "#[test]\nfn never() {\n    assert_eq!(1, 2);\n}\n";
    p.write("tests/unit/orphan.rs", test);
    let (_, text) = p.run(&["check", "--github"]);
    has(
        &text,
        &[
            "1 new test did not run, for example `never` (tests/unit/orphan.rs:2)",
            "::warning file=tests/unit/orphan.rs,line=2,",
        ],
    );
    p.write("tests/unit/main.rs", "mod orphan;\n");
    let (code, text) = p.run(&["check"]);
    assert!(code == 1 && !text.contains("did not run"), "{text}");
}

#[cfg(unix)]
#[test]
fn the_code_behind_a_link_is_not_new() {
    let p = Project::new("link");
    p.write("shared.rs", UNWRAP.trim_start());
    p.commit();
    std::os::unix::fs::symlink("../shared.rs", p.0.join("src/link.rs")).unwrap();
    expect(p.run(&["audit"]), 0, &["1 changed file "]);
}

#[test]
fn hidden_settings_of_clippy_are_judged_and_can_be_accepted() {
    let p = Project::new("clippy-toml");
    p.write(".clippy.toml", "too-many-arguments-threshold = 7\n");
    p.commit();
    p.write(".clippy.toml", "too-many-arguments-threshold = 50\n");
    let keep = "write `# rustsure: ok <reason>` on that line";
    let (code, text) = p.run(&["audit"]);
    assert_eq!(code, 1, "{text}");
    has(&text, &[".clippy.toml:1  ", keep]);
    let accepted = "too-many-arguments-threshold = 50 # rustsure: ok the C API has 40\n";
    p.write(".clippy.toml", accepted);
    expect(p.run(&["audit"]), 0, &["0 shortcuts"]);
}

#[test]
fn fewer_tests_are_accepted_but_not_a_test_that_is_switched_off() {
    let p = Project::new("switched-off");
    let more = "\n#[cfg(test)]\nmod more {\n    #[test]\n    fn a() {\n        assert_eq!(1 + 1, 2);\n    }\n\n    #[test]\n    fn b() {\n        assert_eq!(2 + 2, 4);\n    }\n}\n";
    p.add("src/lib.rs", more);
    p.commit();
    let old = p.read("src/lib.rs");
    let gone = "    #[test]\n    fn a() {\n        assert_eq!(1 + 1, 2);\n    }\n\n";
    p.write("src/lib.rs", &old.replace(gone, ""));
    let (code, text) = p.run(&["audit"]);
    assert!(code == 1 && !text.contains("on that line"), "{text}");
    expect(
        p.run(&["audit", "--allow-fewer-tests"]),
        0,
        &["0 shortcuts"],
    );

    let off = old.replace("fn b() {\n", "fn b() {\n        return;\n");
    p.write("src/lib.rs", &off);
    let (code, text) = p.run(&["audit", "--allow-fewer-tests"]);
    assert_eq!(code, 1, "{text}");
    has(
        &text,
        &["weaker-tests", "write `// rustsure: ok <reason>` on"],
    );
}

#[test]
fn an_empty_file_is_not_badly_formatted() {
    let p = Project::new("empty");
    p.write("src/later.rs", "");
    p.add("src/lib.rs", "\nmod later;\n");
    expect(p.run(&["check"]), 0, &["ok    fmt"]);
}

#[cfg(windows)]
#[test]
fn a_program_that_still_runs_is_named() {
    let p = Project::new("running");
    let main =
        "fn main() {\n    std::io::stdin().read_line(&mut String::new()).expect(\"input\");\n}\n";
    p.write("src/main.rs", main);
    let uses_it =
        "#[test]\nfn runs() {\n    assert!(!env!(\"CARGO_BIN_EXE_demo\").is_empty());\n}\n";
    p.write("tests/cli.rs", uses_it);
    p.commit();
    expect(p.run(&["check"]), 0, &["2 passed"]);

    let mut program = Command::new(p.0.join("target/debug/demo.exe"));
    let mut program = program.stdin(Stdio::piped()).spawn().unwrap();
    p.add("src/main.rs", "// more\n");
    let result = p.run(&["check"]);
    program.kill().unwrap();
    program.wait().unwrap();
    expect(result, 1, &["`demo.exe` is still running", "Stop it"]);
}

#[test]
fn a_limit_of_zero_is_refused() {
    let p = Project::new("zero");
    for option in ["--rounds", "--minutes", "--timeout"] {
        let args = ["drive", "x", option, "0", "--", "git", "--version"];
        expect(p.run(&args), 3, &[option, "wants at least 1"]);
    }
}
