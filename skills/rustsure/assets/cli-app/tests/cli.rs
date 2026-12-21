//! Runs the real program and looks at what a user would see.

use assert_cmd::Command;
use predicates::str::contains;

fn app() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cli-app"))
}

#[test]
fn counts_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("in.txt");
    std::fs::write(&file, "one two two").unwrap();
    app()
        .arg(&file)
        .assert()
        .success()
        .stdout("2\ttwo\n1\tone\n");
}

#[test]
fn reads_stdin_and_limits_output() {
    app()
        .args(["-n", "1"])
        .write_stdin("a b b")
        .assert()
        .success()
        .stdout("2\tb\n");
}

#[test]
fn a_missing_file_is_a_clear_error() {
    app()
        .arg("nope.txt")
        .assert()
        .failure()
        .stdout("")
        .stderr(contains("could not open nope.txt"));
}
