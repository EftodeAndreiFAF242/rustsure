//! Runs `cargo test`: stops it when it hangs, and reads what really ran.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How often to look whether cargo has ended.
const LOOK: Duration = Duration::from_millis(200);
/// Output can still be on its way when cargo has ended.
const REST: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq)]
pub enum End {
    /// True if cargo was content.
    Exited(bool),
    Silent,
}

/// Everything that was printed, and which test program was running at the time.
#[derive(Debug, Default)]
pub struct Log {
    pub stdout: String,
    pub stderr: String,
    /// The name of each program, and where its part of `stdout` begins.
    programs: Vec<(String, usize)>,
    /// Cargo has ended, but a process that a test has started still holds the output open.
    left_behind: bool,
}

/// Runs to the end, or until the tests print nothing for `limit`. Compiling may
/// take as long as it needs; the clock starts with the first test.
pub fn run(mut command: Command, limit: Duration) -> Result<(End, Log), String> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run cargo test: {e}"))?;
    let guard = Guard::of(&child);

    let (send, receive) = mpsc::channel::<(bool, Vec<u8>)>();
    if let Some(out) = child.stdout.take() {
        forward(out, true, send.clone());
    }
    if let Some(err) = child.stderr.take() {
        forward(err, false, send.clone());
    }
    drop(send);

    let mut tape = Tape::default();
    let mut end = None;
    loop {
        let quiet = match receive.recv_timeout(if end.is_some() { REST } else { LOOK }) {
            Ok((is_stdout, bytes)) => {
                tape.add(is_stdout, &bytes);
                false
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => true,
        };
        if let Some((_, since)) = end {
            // A process that a test has left behind can keep the pipe open for ever.
            if quiet || Instant::elapsed(&since) > 5 * REST {
                tape.left_behind = true;
                break;
            }
            continue;
        }
        let status = child.try_wait().map_err(|e| e.to_string())?;
        end = status.map(|status| (status, Instant::now()));
        if end.is_none() && tape.last_sign.is_some_and(|sign| sign.elapsed() >= limit) {
            kill_tree(&mut child);
            // The last line may name the test that hangs.
            while let Ok((is_stdout, bytes)) = receive.recv_timeout(LOOK) {
                tape.add(is_stdout, &bytes);
            }
            return Ok((End::Silent, tape.log()));
        }
    }
    let status = match end {
        Some((status, _)) => status,
        None => child.wait().map_err(|e| e.to_string())?,
    };
    drop(guard);
    Ok((End::Exited(status.success()), tape.log()))
}

/// The output so far.
#[derive(Default)]
struct Tape {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    /// How much of `stderr` has been read for the names of the programs.
    read: usize,
    programs: Vec<(String, usize)>,
    /// None while cargo compiles.
    last_sign: Option<Instant>,
    /// Documentation is being compiled, and `stdout` had this length when that began.
    docs: Option<usize>,
    left_behind: bool,
}

impl Tape {
    fn add(&mut self, is_stdout: bool, bytes: &[u8]) {
        if is_stdout {
            self.stdout.extend_from_slice(bytes);
            if let Some(from) = self.docs {
                // The last output of the program before can arrive only now.
                if !tests_are_running(&String::from_utf8_lossy(&self.stdout[from..])) {
                    return;
                }
                self.docs = None;
            }
            // Tests that take over 60 s are named. That is no sign of progress.
            let text = String::from_utf8_lossy(bytes);
            let mut lines = text.lines().filter(|line| !line.trim().is_empty());
            if self.last_sign.is_none() || lines.any(|line| !line.contains(SLOW_TEST)) {
                self.last_sign = Some(Instant::now());
            }
            return;
        }
        self.stderr.extend_from_slice(bytes);
        self.last_sign = self.last_sign.map(|_| Instant::now());
        while let Some(length) = self.stderr[self.read..].iter().position(|b| *b == b'\n') {
            let line = String::from_utf8_lossy(&self.stderr[self.read..self.read + length]);
            let program = program(&line);
            self.read += length + 1;
            if let Some(name) = program {
                // Documentation is compiled first, and that can take long.
                let is_docs = name.starts_with(DOC_TESTS);
                self.last_sign = (!is_docs).then(Instant::now);
                self.docs = is_docs.then_some(self.stdout.len());
                self.programs.push((name, self.stdout.len()));
            }
        }
    }

    fn log(self) -> Log {
        // Broken characters get longer, and then the positions are not right any more.
        let mut stdout = String::new();
        let mut programs = Vec::new();
        let mut from = 0;
        for (name, at) in self.programs {
            stdout += &String::from_utf8_lossy(&self.stdout[from..at]);
            programs.push((name, stdout.len()));
            from = at;
        }
        stdout += &String::from_utf8_lossy(&self.stdout[from..]);
        Log {
            stdout,
            stderr: String::from_utf8_lossy(&self.stderr).into_owned(),
            programs,
            left_behind: self.left_behind,
        }
    }
}

const DOC_TESTS: &str = "the documentation of ";
const SLOW_TEST: &str = " has been running for over ";

/// `     Running unittests src/lib.rs (target/debug/deps/demo-1f)` or `   Doc-tests demo`
fn program(line: &str) -> Option<String> {
    let line = line.strip_prefix("   ")?.trim();
    if let Some(name) = line.strip_prefix("Doc-tests ") {
        return Some(format!("{DOC_TESTS}`{name}`"));
    }
    let (name, _) = line
        .strip_prefix("Running ")?
        .strip_suffix(')')?
        .rsplit_once(" (")?;
    let name = name.strip_prefix("unittests ").unwrap_or(name);
    Some(name.replace('\\', "/"))
}

impl Log {
    /// The number of tests that passed, failed and were ignored.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut totals = (0, 0, 0);
        for line in self.stdout.lines().filter(|l| is_result(l)) {
            totals.0 += number(line, "passed");
            totals.1 += number(line, "failed");
            totals.2 += number(line, "ignored");
        }
        totals
    }

    /// The programs that began with their tests and never came to a result. Cargo sees
    /// no error if a test has called `exit(0)`.
    pub fn unfinished(&self) -> Vec<&str> {
        let parts = self.parts();
        let mut open: Vec<Start> = Vec::new();
        let mut begun = vec![0; parts.len()];
        for (part, (_, text)) in parts.iter().enumerate() {
            let mut has_result = false;
            for line in text.lines() {
                if let Some(tests) = start(line) {
                    begun[part] += 1;
                    open.push(Start {
                        tests,
                        part,
                        overtaken: false,
                        late: self.left_behind && has_result,
                    });
                } else if is_result(line) {
                    has_result = true;
                    let words = ["passed", "failed", "ignored", "measured"];
                    let sum: usize = words.iter().map(|word| number(line, word)).sum();
                    let same = open.iter().rposition(|start| start.tests == sum);
                    let Some(at) = same.or(open.len().checked_sub(1)) else {
                        continue;
                    };
                    // A test can run other tests and show their output. What began
                    // inside of this program and was stopped is no loss.
                    open.truncate(at);
                    for before in open.iter_mut().filter(|start| start.part == part) {
                        before.overtaken = true;
                    }
                }
            }
        }
        // A process that this program, or the one before, has left behind can print late.
        open.retain(|start| {
            let before = start.part.checked_sub(1).map_or(0, |part| begun[part]);
            !start.late && (!start.overtaken || before == 0)
        });
        let mut names: Vec<&str> = open.iter().map(|start| parts[start.part].0).collect();
        names.dedup();
        names
    }

    /// The output of each program, with its name.
    fn parts(&self) -> Vec<(&str, &str)> {
        if self.programs.is_empty() {
            return vec![("a test program", &self.stdout)];
        }
        let ends = self.programs.iter().skip(1).map(|(_, at)| *at);
        let ends = ends.chain([self.stdout.len()]);
        let parts = self.programs.iter().zip(ends);
        parts
            .map(|((name, from), to)| (name.as_str(), &self.stdout[*from..to]))
            .collect()
    }

    /// How many programs ran that do not count their tests (`harness = false`).
    pub fn without_count(&self) -> usize {
        let (docs, programs): (Vec<_>, Vec<_>) = self
            .programs
            .iter()
            .partition(|(name, _)| name.starts_with(DOC_TESTS));
        let begun = self.stdout.lines().filter_map(start).count();
        programs
            .len()
            .saturating_sub(begun.saturating_sub(docs.len()))
    }

    pub fn has_programs(&self) -> bool {
        !self.programs.is_empty()
    }

    pub fn last_program(&self) -> Option<&str> {
        self.programs.last().map(|(name, _)| name.as_str())
    }

    /// Is there a line about this test? `test a::name ... ok`, `test name::case_1 ... ok`
    pub fn names_test(&self, name: &str) -> bool {
        let tests = self.stdout.lines().filter_map(|l| l.strip_prefix("test "));
        tests
            .filter_map(|line| line.split([' ', '(']).next())
            .any(|path| path.split("::").any(|part| part == name))
    }

    /// The tests that did not end: `test a::b has been running for over 60 seconds`, or
    /// `test a::b ... ` and nothing more, when only one test may run at a time.
    pub fn stuck(&self) -> Vec<&str> {
        let tests = self.stdout.lines().filter_map(|l| l.strip_prefix("test "));
        let slow = tests.clone().filter_map(|l| l.split_once(SLOW_TEST));
        let mut names: Vec<&str> = slow.map(|(name, _)| name).collect();
        names.retain(|name| {
            let mut later = tests.clone().filter_map(|l| l.strip_prefix(name));
            // `test a ... ok`, or `test a - should panic ... ok`
            !later.any(|rest| rest.starts_with(' ') && rest.contains(" ... "))
        });
        let last = self.stdout.lines().last().unwrap_or("");
        let open = last
            .strip_prefix("test ")
            .and_then(|l| l.split_once(" ..."));
        if let Some((name, "" | " ")) = open {
            names.push(name);
        }
        names
    }
}

fn is_result(line: &str) -> bool {
    line.starts_with("test result:")
}

/// Is there a `running 3 tests` without its `test result:`?
fn tests_are_running(text: &str) -> bool {
    let mut lines = text.lines().rev();
    let last = lines.find(|line| start(line).is_some() || is_result(line));
    last.is_some_and(|line| !is_result(line))
}

/// The number in front of this word: `test result: ok. 5 passed; 0 failed; ...`
fn number(result: &str, word: &str) -> usize {
    let mut parts = result.split(['.', ';']);
    parts
        .find_map(|part| part.trim().strip_suffix(word)?.trim().parse().ok())
        .unwrap_or(0)
}

/// `running 3 tests`
fn start(line: &str) -> Option<usize> {
    let count = line.strip_prefix("running ")?;
    let count = count
        .strip_suffix(" tests")
        .or_else(|| count.strip_suffix(" test"))?;
    count.parse().ok()
}

/// A program that has said how many tests it is going to run.
struct Start {
    tests: usize,
    /// Its place in the order of the programs.
    part: usize,
    /// Another one began later in the same part, and ended.
    overtaken: bool,
    /// It began after a result, while a process that was left behind could still print.
    late: bool,
}

fn forward(
    mut stream: impl Read + Send + 'static,
    is_stdout: bool,
    send: mpsc::Sender<(bool, Vec<u8>)>,
) {
    std::thread::spawn(move || {
        // Not by lines: a test can print dots for minutes before the line ends.
        let mut buffer = vec![0; 64 * 1024];
        while let Ok(length @ 1..) = stream.read(&mut buffer) {
            if send.send((is_stdout, buffer[..length].to_vec())).is_err() {
                return;
            }
        }
    });
}

/// `cargo test` starts the test binaries itself, so killing cargo is not enough.
pub fn kill_tree(child: &mut Child) {
    let id = child.id().to_string();
    let result = if cfg!(windows) {
        Command::new("taskkill")
            .args(["/T", "/F", "/PID", &id])
            .output()
    } else {
        // The shell has its own `kill`. Small containers have no other one.
        Command::new("sh").args(["-c", KILL_GROUP, &id]).output()
    };
    if !result.is_ok_and(|o| o.status.success()) {
        // rustsure: ok it may have exited by itself in the meantime
        let _ = child.kill();
    }
}

/// Without `--`: dash takes that for a number.
const KILL_GROUP: &str = "kill -9 \"-$0\"";

/// The tests have a process group of their own, so that all of them can be stopped. That
/// also keeps Ctrl+C away from them. A shell waits until this program is gone, for
/// whatever reason, and then stops the tests.
struct Guard(Option<Child>);

impl Guard {
    #[cfg(unix)]
    fn of(child: &Child) -> Guard {
        use std::os::unix::process::CommandExt;
        let wait = format!("read -r _; {KILL_GROUP}");
        let shell = Command::new("sh")
            .args(["-c", &wait, &child.id().to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
        Guard(shell.ok())
    }

    /// On Windows Ctrl+C reaches every program in the window.
    #[cfg(not(unix))]
    fn of(_: &Child) -> Guard {
        Guard(None)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(shell) = &mut self.0 {
            // rustsure: ok nothing is left to guard
            let _ = shell.kill().and_then(|()| shell.wait());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(parts: &[(bool, &str)]) -> Log {
        let mut tape = Tape::default();
        for (is_stdout, text) in parts {
            tape.add(*is_stdout, text.as_bytes());
        }
        tape.log()
    }

    const LIB: (bool, &str) = (
        false,
        "     Running unittests src\\lib.rs (target\\a.exe)\n",
    );
    const FILE: (bool, &str) = (false, "     Running tests/quits.rs (target/b)\n");
    const GOOD: (bool, &str) = (
        true,
        "\nrunning 1 test\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n",
    );

    #[test]
    fn adds_up_every_test_binary() {
        let text = "test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s\nx\ntest result: FAILED. 2 passed; 4 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.20s\n";
        assert_eq!(log(&[(true, text)]).counts(), (5, 4, 1));
    }

    #[test]
    fn finds_the_program_that_did_not_come_to_a_result() {
        let quits = (true, "\nrunning 2 tests\n");
        let docs = (false, "   Doc-tests demo\n");
        let found = log(&[LIB, GOOD, FILE, quits, docs, GOOD]);
        assert_eq!(found.unfinished(), ["tests/quits.rs"]);
        assert_eq!(log(&[LIB, quits]).unfinished(), ["src/lib.rs"]);
        assert!(log(&[LIB, GOOD, docs, GOOD, GOOD]).unfinished().is_empty());
        // The pipe for errors can be faster than the one for the output.
        assert_eq!(log(&[FILE, LIB, quits, GOOD]).unfinished().len(), 1);
    }

    #[test]
    fn tests_inside_of_a_test_are_no_loss() {
        let docs = (false, "   Doc-tests demo\n");
        let (outer, ends) = (
            (true, "running 2 tests\n"),
            (true, "test result: ok. 2 passed;\n"),
        );
        let inner = (true, "running 1 test\n");
        // It runs to its end, it is stopped on purpose, or it is left behind and prints late.
        for parts in [
            &[LIB, outer, GOOD, ends, FILE, GOOD][..],
            &[LIB, outer, inner, ends, FILE, GOOD],
            &[
                FILE,
                outer,
                ends,
                docs,
                inner,
                (true, "running 0 tests\ntest result: ok. 0 passed;\n"),
            ],
        ] {
            assert!(log(parts).unfinished().is_empty(), "{parts:?}");
        }
    }

    #[test]
    fn a_process_that_was_left_behind_can_print_after_the_result() {
        let outer = (true, "running 2 tests\n");
        let ends = (true, "test result: ok. 2 passed;\n");
        let inner = (true, "running 1 test\n");
        let unfinished = |parts: &[(bool, &str)], left_behind| {
            let found = Log {
                left_behind,
                ..log(parts)
            };
            found.unfinished().len()
        };
        let late = [LIB, GOOD, FILE, outer, ends, inner];
        assert_eq!(unfinished(&late, true), 0);
        // With nobody there who could have printed it, tests are missing.
        assert_eq!(unfinished(&late, false), 1);
        // It does not excuse a program that has no result of its own.
        assert_eq!(unfinished(&[LIB, GOOD, FILE, outer], true), 1);
    }

    #[test]
    fn broken_characters_do_not_move_the_borders() {
        let mut tape = Tape::default();
        tape.add(false, LIB.1.as_bytes());
        tape.add(
            true,
            &[b"running 1 test\n", &[0xff; 9][..], GOOD.1.as_bytes()].concat(),
        );
        tape.add(false, FILE.1.as_bytes());
        tape.add(true, GOOD.1.as_bytes());
        // One start too many, and it was in the first program.
        assert_eq!(tape.log().unfinished(), ["src/lib.rs"]);
    }

    #[test]
    fn counts_programs_with_their_own_way_to_test() {
        let own = (true, "all good\n");
        let docs = (false, "   Doc-tests demo\n");
        assert_eq!(log(&[LIB, GOOD, FILE, own, docs, GOOD]).without_count(), 1);
        assert_eq!(log(&[LIB, GOOD, docs, GOOD]).without_count(), 0);
        assert_eq!(log(&[docs]).without_count(), 0);
    }

    #[test]
    fn names_the_stuck_test() {
        let text = "running 4 tests\ntest a has been running for over 60 seconds\ntest t::b has been running for over 60 seconds\ntest a - should panic ... ok\n";
        assert_eq!(log(&[(true, text)]).stuck(), ["t::b"]);
        let one_at_a_time = "running 2 tests\ntest a ... ok\ntest t::b ... ";
        assert_eq!(log(&[(true, one_at_a_time)]).stuck(), ["t::b"]);
        assert!(log(&[GOOD]).stuck().is_empty());
        let done = log(&[(
            true,
            "test a::b - should panic ... ok\ntest c::case_1 ... ok\n",
        )]);
        assert!(done.names_test("b") && done.names_test("c") && !done.names_test("case"));
    }

    #[test]
    fn the_clock_runs_only_while_tests_run() {
        let mut tape = Tape::default();
        tape.add(false, b"   Compiling demo v0.1.0\n");
        assert!(tape.last_sign.is_none());
        tape.add(false, FILE.1.as_bytes());
        let first = tape.last_sign;
        assert!(first.is_some());
        std::thread::sleep(Duration::from_millis(20));
        tape.add(true, b"test a has been running for over 60 seconds\n");
        assert_eq!(tape.last_sign, first);
        tape.add(true, b".");
        assert!(tape.last_sign > first);
        // Documentation is compiled before its tests run.
        tape.add(false, b"   Doc-tests demo\n");
        assert!(tape.last_sign.is_none());
    }

    #[test]
    fn late_output_does_not_start_the_clock_of_the_documentation() {
        let mut tape = Tape::default();
        for (is_stdout, text) in [
            FILE,
            (false, "   Doc-tests demo\n"),
            // All of this is from the program before.
            (true, "test a ... ok\n\ntest result: ok. 1 passed;\n"),
            GOOD,
        ] {
            tape.add(is_stdout, text.as_bytes());
        }
        assert!(tape.last_sign.is_none());
        // Now its own tests begin, and one of them can hang.
        tape.add(true, b"\nrunning 2 te");
        assert!(tape.last_sign.is_none());
        tape.add(true, b"sts\n");
        let first = tape.last_sign;
        assert!(first.is_some());
        std::thread::sleep(Duration::from_millis(20));
        tape.add(true, b"test src/lib.rs - half (line 1) ... ok\n");
        assert!(tape.last_sign > first);
        // The next program has a clock from its first moment.
        tape.add(false, b"   Doc-tests other\n");
        tape.add(false, FILE.1.as_bytes());
        assert!(tape.last_sign.is_some());
    }

    /// Prints a line and then waits, as itself or through a program that it starts.
    fn waits() -> Command {
        let mut command = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
        if cfg!(windows) {
            command.args(["/C", "echo running 1 test&ping -n 30 127.0.0.1 >nul"]);
        } else {
            command.args(["-c", "echo running 1 test; sleep 30"]);
        }
        command
    }

    #[test]
    fn stops_a_command_that_goes_silent() {
        let start = Instant::now();
        let (end, log) = run(waits(), Duration::from_millis(300)).unwrap();
        assert_eq!(end, End::Silent);
        assert!(log.stdout.starts_with("running 1 test"));
        assert!(start.elapsed() < Duration::from_secs(25)); // it would take 30
    }
}
