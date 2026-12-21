use std::io::{Read, Write};
use std::process::{Command, Output, Stdio};

fn logstat(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_logstat"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It may exit without reading, for example when the arguments are wrong.
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n")
}

const LOG: &[u8] = b"t1 INFO web started\nt2 ERROR db lost connection\nt3 WARN web slow\nt4 INFO auth ok\nt5 DEBUG db x\nt6 INFO web done\n";

#[test]
fn counts_and_sorts() {
    let o = logstat(&[], LOG);
    assert_eq!(out(&o), "3\tweb\n2\tdb\n1\tauth\n");
    assert_eq!(o.status.code(), Some(0));
    assert!(o.stderr.is_empty());
    assert_eq!(out(&logstat(&["-"], LOG)), "3\tweb\n2\tdb\n1\tauth\n");
}

#[test]
fn equal_counts_are_alphabetical() {
    let o = logstat(&["--top", "3"], b"t INFO d x\nt INFO b x\nt INFO c x\nt INFO a x\n");
    assert_eq!(out(&o), "1\ta\n1\tb\n1\tc\n");
}

#[test]
fn level_includes_more_severe_ones() {
    assert_eq!(out(&logstat(&["--level", "WARN"], LOG)), "1\tdb\n1\tweb\n");
    assert_eq!(out(&logstat(&["--level", "ERROR", "--top", "5"], LOG)), "1\tdb\n");
}

#[test]
fn malformed_lines_go_to_stderr() {
    let o = logstat(&[], b"t INFO web ok\nnonsense\nt LOUD web x\n\nt INFO  x\nt INFO\r\n");
    assert_eq!(out(&o), "1\tweb\n");
    assert_eq!(String::from_utf8_lossy(&o.stderr).trim_end(), "logstat: skipped 4 malformed lines");
    assert_eq!(o.status.code(), Some(0));
    let o = logstat(&[], b"t INFO web \nbad\n");
    assert_eq!(out(&o), "1\tweb\n");
    assert_eq!(String::from_utf8_lossy(&o.stderr).trim_end(), "logstat: skipped 1 malformed line");
}

#[test]
fn malformed_lines_count_with_a_level_filter_too() {
    let o = logstat(&["--level", "ERROR"], b"t INFO web ok\nbad\n");
    assert_eq!(out(&o), "");
    assert_eq!(String::from_utf8_lossy(&o.stderr).trim_end(), "logstat: skipped 1 malformed line");
}

#[test]
fn bytes_that_are_not_utf8() {
    let o = logstat(&[], b"t INFO web caf\xe9\nt INFO w\xffb x\nt INFO web ok\n");
    assert_eq!(out(&o), "2\tweb\n");
    assert_eq!(String::from_utf8_lossy(&o.stderr).trim_end(), "logstat: skipped 1 malformed line");
}

#[test]
fn a_missing_file_is_exit_code_1() {
    let o = logstat(&["no-such-file.log"], b"");
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no-such-file.log"));
    assert!(o.stdout.is_empty());
}

#[test]
fn wrong_arguments_are_exit_code_2() {
    for args in [&["--level", "LOUD"][..], &["--top", "x"], &["--nope"], &["--top", "-1"], &["a", "b"]] {
        assert_eq!(logstat(args, LOG).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn a_closed_pipe_is_quiet() {
    let log: String = (0..200_000).map(|n| format!("t INFO service-{n} x\n")).collect();
    let dir = std::env::temp_dir().join(format!("logstat-{}", std::process::id()));
    std::fs::write(&dir, log).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_logstat"))
        .arg(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = [0; 10];
    child.stdout.take().unwrap().read_exact(&mut first).unwrap(); // and then closes it
    let mut err = String::new();
    child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    child.wait().unwrap();
    std::fs::remove_file(&dir).unwrap();
    assert_eq!(err, "");
}
