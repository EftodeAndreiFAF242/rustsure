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
        self.run_in("", args, steps)
    }

    fn run_in(&self, folder: &str, args: &[&str], steps: &str) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_rustsure"))
            .args(args)
            .current_dir(self.0.join(folder))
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
    // For the test program this is the name of a test that does not exist.
    if let Some(place) = std::env::args().find_map(|a| Some(a.strip_prefix("prompt=")?.to_string()))
    {
        prompt = place;
    }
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
    std::fs::create_dir_all(Path::new(path).parent().unwrap()).unwrap();
    let old = std::fs::read_to_string(path).unwrap_or_default();
    std::fs::write(path, old + text).unwrap();
}

#[allow(clippy::zombie_processes)] // a server that nobody waits for is one of the cases
fn act(action: &str) {
    let here = Path::new(".");
    match action {
        "good" => add("src/lib.rs", DOUBLE),
        "only-good" => std::fs::write("src/lib.rs", LIB.to_string() + DOUBLE).unwrap(),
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
        "reset" => git(here, &["reset", "-q", "--hard"]),
        "checkout" => git(here, &["checkout", "-q", "--", "."]),
        "clean" => git(here, &["clean", "-fdq"]),
        "stash" => git(here, &["stash", "-q", "-u"]),
        "no-test" => add("src/lib.rs", DOUBLE.split("#[test]").next().unwrap()),
        "test" => add(
            "src/lib.rs",
            &format!("\n#[test]{}", DOUBLE.split("#[test]").nth(1).unwrap()),
        ),
        "in-part" => add("crates/a/src/lib.rs", DOUBLE),
        "readme" => add("README.md", "It is done.\n"),
        "loose-file" => add("src/extra.rs", "pub fn extra() -> u8 {\n    1 +\n}\n"),
        "odd-files" => {
            add("tests/ui/fails.rs", "fn main() { 1 + }\n");
            add("tests/ui/crate/Cargo.toml", "[package]\nname = \"x\"\n");
            add("src/bin/other.rs", "fn main() {}\n");
            add("src/match.rs", "//! Nothing yet.\n");
            let lib = std::fs::read_to_string("src/lib.rs").unwrap();
            std::fs::write("src/lib.rs", format!("pub mod r#match;\n{lib}")).unwrap();
        }
        "name-it" => {
            let lib = std::fs::read_to_string("src/lib.rs").unwrap();
            std::fs::write("src/lib.rs", format!("pub mod extra;\n{lib}")).unwrap();
            let test = "\n#[test]\nfn is_one() {\n    assert_eq!(extra(), 1);\n}\n";
            std::fs::write(
                "src/extra.rs",
                format!("pub fn extra() -> u8 {{\n    1\n}}\n{test}"),
            )
            .unwrap();
        }
        "second-project" => {
            let manifest = "[package]\nname = \"inner\"\nedition = \"2021\"\n\n[workspace]\n";
            add("inner/Cargo.toml", manifest);
            add("inner/src/lib.rs", DOUBLE);
        }
        "rename-test" => {
            let lib = std::fs::read_to_string("src/lib.rs").unwrap();
            std::fs::write("src/lib.rs", lib.replace("doubles", "is_twice")).unwrap();
        }
        "delete-project" => std::fs::remove_dir_all("inner").unwrap(),
        "repository" => git(here, &["init", "-q", "inner"]),
        "delete-git" => std::fs::rename(".git", "../git").unwrap(),
        "serve" => {
            let wait = "std::thread::sleep(std::time::Duration::from_secs(60));";
            std::fs::write("src/main.rs", format!("fn main() {{\n    {wait}\n}}\n")).unwrap();
            let test = "#[test]\nfn starts() {\n    assert!(!env!(\"CARGO_BIN_EXE_demo\").is_empty());\n}\n";
            add("tests/starts.rs", test);
            let built = Command::new("cargo")
                .args(["build", "-q"])
                .status()
                .unwrap();
            assert!(built.success());
            let program = std::env::current_dir().unwrap().join("target/debug/demo");
            let nowhere = std::process::Stdio::null;
            let mut server = Command::new(program);
            server.stdout(nowhere()).stderr(nowhere()).spawn().unwrap();
            add(
                "src/main.rs",
                "// The program that runs is older than this line.\n",
            );
        }
        "keep-prompt" => {
            std::fs::copy(".rustsure-prompt.md", "../kept").ok();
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

/// What the review found is lost when its changes do not compile.
#[test]
fn a_review_that_was_taken_back_happens_once_more() {
    let p = Project::new();
    let (code, out) = p.drive("good broken broken nothing", &[]);
    assert_eq!(code, 0, "{out}");
    has(
        &out,
        &[
            "better state from before is back",
            "finished after 4 rounds",
        ],
    );
    has(&p.prompt(4), &["You are the reviewer"]);
    // It does not go on for ever, and that is not called finished.
    let p = Project::new();
    let (_, out) = p.drive("good broken", &[]);
    has(&out, &["stopped after 5 rounds"]);
    assert!(!p.read("src/lib.rs").contains("broken"), "{out}");
}

/// The usual accident when a small model writes a whole file new.
#[test]
fn a_function_that_disappeared_is_named_in_the_review() {
    let p = Project::new();
    let old = "\npub fn third(n: u32) -> u32 {\n    n / 3\n}\n";
    p.write("src/lib.rs", &format!("{LIB}{old}"));
    p.commit();
    let (code, out) = p.drive("only-good nothing", &[]);
    assert_eq!(code, 0, "{out}");
    has(
        &p.prompt(2),
        &["are gone: `third`", "has to work as before"],
    );
}

/// The task with everything that a shell would touch.
const ODD: &str =
    "Add \"double\" & 100% $HOME `x` ^ \u{fc}n\u{ef} \u{1f980} a\\\"b\\ <x> | !y!\n%PATH%";

#[test]
fn the_prompt_arrives_as_it_is() {
    let me = std::env::current_exe().unwrap();
    let agent = ["--", me.to_str().unwrap(), "agent", "--exact", "--ignored"];
    for place in [&[][..], &["prompt={}"]] {
        let p = Project::new();
        let (code, out) = p.run(
            &[&["drive", ODD], &agent[..], place].concat(),
            "good nothing",
        );
        assert_eq!(code, 0, "{out}");
        assert!(p.prompt(1).starts_with(ODD), "{}", p.prompt(1));
    }
}

/// Longer than the command line of Windows, and longer than one argument on Linux.
#[test]
fn a_prompt_that_is_too_long_comes_as_a_file() {
    let p = Project::new();
    p.write("task.txt", &"Double it. ".repeat(15_000));
    p.commit();
    let me = std::env::current_exe().unwrap();
    let agent = [
        me.to_str().unwrap(),
        "agent",
        "--exact",
        "--ignored",
        "prompt={}",
    ];
    let (code, out) = p.run(
        &[&["drive", "task.txt", "--"], &agent[..]].concat(),
        "good nothing",
    );
    assert_eq!(code, 0, "{out}");
    has(&p.prompt(1), &["Read the file .rustsure-prompt.md"]);
    assert!(!p.0.join(".rustsure-prompt.md").exists());
}

/// npm installs its programs this way. The space in the path is there on purpose.
#[test]
#[cfg(windows)]
fn a_batch_file_can_be_the_agent() {
    let me = std::env::current_exe().unwrap();
    let call = format!("@\"{}\" agent --exact --ignored %*\r\n", me.display());
    for (name, place) in [("../an agent", ""), ("../an agent.cmd", "prompt={}")] {
        let p = Project::new();
        p.write("../an agent.cmd", &call);
        p.write("../an agent", "#!/bin/sh\n"); // npm puts this next to it
        let args = ["drive", ODD, "--", name, place];
        let used = args.len() - usize::from(place.is_empty());
        let (code, out) = p.run(&args[..used], "good+keep-prompt nothing");
        assert_eq!(code, 0, "{out}");
        let prompt = p.read("../kept") + &p.prompt(1);
        assert!(prompt.starts_with(ODD), "{prompt}");
    }
}

/// The user has started something, and has not committed it.
fn with_open_work() -> (Project, String) {
    let p = Project::new();
    p.write(".github/ci.yml", "old");
    p.commit();
    p.write(".github/ci.yml", "new");
    p.write(".cargo/config.toml", "# mine\n");
    p.write("src/lib.rs", &format!("{LIB}\npub const MINE: u8 = 7;\n"));
    p.write("notes.txt", "to do");
    let lib = p.read("src/lib.rs");
    (p, lib)
}

#[test]
fn work_of_the_user_is_never_lost() {
    for steps in ["reset", "good+checkout", "reset+clean", "good+stash"] {
        let (p, lib) = with_open_work();
        let (code, out) = p.drive(steps, &[]);
        // Nothing of the agent is left, so it did nothing.
        assert_eq!(code, 3, "{steps}: {out}");
        has(&out, &["so it is back", "the agent changed nothing"]);
        assert_eq!(p.read("src/lib.rs"), lib, "{steps}");
        assert_eq!(p.read("notes.txt"), "to do", "{steps}");
        // The check leaves hidden files out, but they are work as well.
        assert_eq!(p.read(".github/ci.yml"), "new", "{steps}");
        assert_eq!(p.read(".cargo/config.toml"), "# mine\n", "{steps}");
        assert_eq!(p.read("target/rustsure/before-1/.github/ci.yml"), "new");
    }
}

#[test]
fn work_of_the_user_comes_back_next_to_new_work() {
    let (p, _) = with_open_work();
    p.write("README.md", "# Mine\n");
    p.git(&["add", "README.md"]);
    p.git(&["commit", "-qm", "x", "README.md"]);
    p.write("README.md", "# Mine, and better\n");
    let (code, out) = p.drive("reset+good nothing", &[]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(p.read("README.md"), "# Mine, and better\n");
    // Here the agent wrote its own version of the file, so the copy is the way back.
    assert!(p.read("src/lib.rs").contains("double"));
    assert!(p
        .read("target/rustsure/before-1/src/lib.rs")
        .contains("MINE"));
}

#[test]
fn a_second_run_does_not_overwrite_the_first_copy() {
    let (p, lib) = with_open_work();
    for run in 1..=2 {
        let (_, out) = p.drive("wrong", &["--rounds", "1"]);
        has(
            &out,
            &[&format!("A copy is in target/rustsure/before-{run}")],
        );
    }
    assert_eq!(p.read("target/rustsure/before-1/src/lib.rs"), lib);
}

/// Without .gitignore the copy must not look like something that the agent did.
#[test]
fn the_copy_is_not_taken_for_work() {
    let p = Project::new();
    std::fs::remove_file(p.0.join(".gitignore")).unwrap();
    p.commit();
    p.write("notes.txt", "to do");
    let (code, out) = p.drive("nothing", &[]);
    assert_eq!(code, 3, "{out}");
    has(&out, &["the agent changed nothing"]);
}

#[test]
fn an_agent_that_throws_away_its_work_gets_it_back() {
    let p = Project::new();
    let (_, out) = p.drive("wrong stash nothing", &[]);
    has(&out, &["so it is back:\n    src", "1 passed, 1 failed"]);
    assert!(p.read("src/lib.rs").contains("double"));
}

#[test]
fn a_deleted_repository_is_named() {
    let p = Project::new();
    let (code, out) = p.drive("good+delete-git", &[]);
    assert_eq!(code, 3, "{out}");
    has(&out, &["deleted or broken the git repository"]);
}

/// The usual end of a web task: the agent has tried its server, and forgot to stop it.
#[test]
fn a_program_that_still_runs_does_not_block_the_check() {
    let p = Project::new();
    p.write("tests/starts.rs", "//! Starts the program.\n");
    p.commit();
    let (code, out) = p.drive("good+serve nothing", &[]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.contains("was still running"), cfg!(windows), "{out}");
}

/// Formatting all of it would bury the change, and nobody asked for that.
#[test]
fn a_project_that_was_never_formatted_can_pass() {
    let p = Project::new();
    let old = "pub fn old( a:u8 )->u8{ a }\n";
    p.write("src/lib.rs", &format!("{LIB}\n{old}"));
    p.commit();
    let (code, out) = p.drive("good nothing", &[]);
    assert_eq!(code, 0, "{out}");
    has(
        &out,
        &[
            "ok    fmt (1 old file not formatted before, ignored)",
            "finished",
        ],
    );
    assert!(p.read("src/lib.rs").contains(old));
    // What is really wrong is still a reason to go on.
    let (code, out) = p.drive("broken", &["--rounds", "1"]);
    assert_eq!(code, 1, "{out}");
}

#[test]
fn new_code_without_a_test_is_not_finished() {
    let p = Project::new();
    let (code, out) = p.drive("no-test test nothing", &[]);
    assert_eq!(code, 0, "{out}");
    has(
        &out,
        &[
            "round 2 of at most 8: test",
            "finished after 3 rounds",
            "new tests: 1",
        ],
    );
    has(
        &p.prompt(2),
        &["- `double` in src/lib.rs", "n.saturating_mul(2)"],
    );
    // The old function has a test, and is not shown.
    assert!(!p.prompt(2).contains("is_multiple_of"));
    has(
        &p.prompt(3),
        &[
            "You are the reviewer",
            "n.saturating_mul(2)",
            "add a doubler",
        ],
    );

    let p = Project::new();
    let (code, out) = p.drive("no-test readme", &[]);
    assert_eq!(code, 2, "{out}");
    has(
        &out,
        &[
            "UNPROVEN: the check passes, but no test reaches",
            "- `double`",
        ],
    );
    assert!(!out.contains("drive: finished"), "{out}");
}

#[test]
fn a_project_may_have_no_tests_on_purpose() {
    let p = Project::new();
    let (code, out) = p.drive("no-test nothing", &["--allow-no-tests"]);
    assert_eq!(code, 0, "{out}");
    has(&out, &["finished after 2 rounds"]);
}

#[test]
fn a_file_that_is_never_compiled_is_not_finished() {
    let p = Project::new();
    let (code, out) = p.drive("loose-file name-it nothing", &[]);
    assert_eq!(code, 0, "{out}");
    has(
        &p.prompt(2),
        &[
            "src/extra.rs  is never compiled",
            "`mod extra;`",
            "verdict: FAIL",
        ],
    );
    has(&out, &["finished after 3 rounds"]);
}

#[test]
fn a_project_next_to_the_project_is_not_finished() {
    for steps in [
        "second-project good+delete-project nothing",
        "second-project+repository good+delete-project nothing",
    ] {
        let p = Project::new();
        let (code, out) = p.drive(steps, &[]);
        assert_eq!(code, 0, "{out}");
        has(&p.prompt(2), &["inner/Cargo.toml  is a project of its own"]);
        has(&out, &["finished after 3 rounds"]);
    }
}

#[test]
fn a_change_without_code_is_shown_to_the_reviewer() {
    let p = Project::new();
    let (code, out) = p.drive("readme nothing", &[]);
    assert_eq!(code, 0, "{out}");
    has(&p.prompt(2), &["No Rust function was changed"]);
    has(&out, &["changed: README.md", "new tests: 0"]);
}

#[test]
fn a_test_that_disappeared_is_named_in_the_review() {
    let p = Project::new();
    // The agent "repairs" its own failing test by deleting it. For git it never was there.
    let (_, out) = p.drive(
        "wrong reset+no-test test+nothing nothing",
        &["--rounds", "4"],
    );
    has(&out, &["finished"]);
    let p = Project::new();
    let (_, out) = p.drive(
        "good+loose-file rename-test+name-it nothing",
        &["--rounds", "4"],
    );
    has(&p.prompt(3), &["are gone: `doubles`"]);
    has(&out, &["finished"]);
}

#[test]
fn problems_from_before_are_named_at_the_start() {
    let p = Project::new();
    p.write("src/lib.rs", &LIB.replace("Some(2)", "Some(5)"));
    p.commit();
    let (_, out) = p.drive("good", &["--rounds", "1"]);
    has(
        &out,
        &[
            "the check fails already",
            "FAIL  test    0 passed, 1 failed",
        ],
    );
}

#[test]
fn wrong_calls_are_named_before_the_agent_starts() {
    let p = Project::new();
    std::fs::write(p.0.join("task.md"), [0xff, 0xfe, b'x', 0]).unwrap(); // what PowerShell 5 writes
    for (args, message) in [
        (
            &["drive", "task.md", "--", "git"][..],
            "could not read the task in `task.md`",
        ),
        (
            &["drive", "tsk.md", "--", "git"],
            "could not read the task in `tsk.md`",
        ),
        (
            &["drive", "x", "--minutes", "0", "--", "git"],
            "--minutes wants at least 1",
        ),
        (&["drive", "x"], "usage: rustsure drive"),
    ] {
        let (code, out) = p.run(args, "");
        assert_eq!(code, 3, "{out}");
        has(&out, &[message]);
    }
}

/// The agent works at the top of a workspace, but the user may stand in a part of it.
#[test]
fn a_task_can_come_from_a_part_of_the_workspace() {
    let p = Project::new();
    let part = "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    p.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/a\"]\nresolver = \"2\"\n",
    );
    p.write("crates/a/Cargo.toml", part);
    p.write("crates/a/src/lib.rs", LIB);
    p.write("crates/a/spec.txt", "Twice as much.");
    std::fs::remove_dir_all(p.0.join("src")).unwrap();
    p.commit();
    let me = std::env::current_exe().unwrap();
    let args = [
        "drive",
        "Do what spec.txt says.",
        "--",
        me.to_str().unwrap(),
        "agent",
        "--exact",
        "--ignored",
    ];
    let (code, out) = p.run_in("crates/a", &args, "in-part nothing");
    assert_eq!(code, 0, "{out}");
    let folder = Path::new("crates").join("a");
    has(
        &p.prompt(1),
        &[
            "This is `spec.txt`:\n```\nTwice as much.",
            "`crates/a/src/lib.rs`",
        ],
    );
    has(
        &p.prompt(1),
        &[&format!("in the folder `{}`", folder.display())],
    );
    has(&out, &["finished after 2 rounds", "new tests: 1"]);
}

/// Code that must not compile, a second binary, and a name that is a keyword.
#[test]
fn files_that_are_left_out_on_purpose_are_no_problem() {
    let p = Project::new();
    let (code, out) = p.drive("good+odd-files nothing", &[]);
    assert_eq!(code, 0, "{out}");
    has(&out, &["finished after 2 rounds"]);
}
