//! Leads any command-line agent through a task: write, check, fix, review.
//!
//! Small models skip instructions and stop too early. Here the order of the steps
//! does not depend on the model. Every round is a new, short conversation, so a
//! small context is enough; the state of the work is in the files.

use crate::audit::counted;
use crate::best::{self, files, Best, Content, Files, Quality};
use crate::check::{self, Options};
use crate::{git, init, record, scan};
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub struct Plan<'a> {
    pub task: &'a str,
    /// The command that starts the agent. It gets the prompt on stdin, or in place of `{}`.
    pub agent: &'a [String],
    pub rounds: u32,
    pub limit: Duration,
    /// May a port run the original program? None: only if it looks harmless.
    pub original: Option<bool>,
}

pub fn run(root: &Path, plan: &Plan, options: &Options) -> Result<ExitCode, String> {
    if plan.task.trim().is_empty() || plan.agent.is_empty() {
        return Err("usage: rustsure drive \"<task>\" -- <agent command>, for example: rustsure drive \"Add a --json flag\" -- opencode run --model ollama/qwen3.5:9b".into());
    }
    // The agent may commit its work, so compare with where it started.
    let base = start(root, options.base.as_deref());
    let tidy = check::formatted(root);
    best::build_folder(root)?;
    let (advice, languages) = scan::for_prompt(root)?;
    let mut original = record::original(root, plan, &languages)?;
    let task = &with_files(root, plan.task.trim());
    let me = init::how_to_call(root);
    let mut reviewed = advice.is_empty();
    let mut last_report = String::new();
    let mut best: Option<Best> = None;
    let mut bad_rounds = 0;
    let mut idle = 0;
    let mut round = 1;

    // Changes that are there already are not the work of the agent.
    let before = files(root, &git::diff(root, base.as_deref())?);
    let mut last_files = before.clone();
    if !before.is_empty() {
        let copy = best::copy_for_user(root, &before)?;
        let files = counted(before.len(), "file");
        println!("note: {files} with changes that are not committed. A copy is in {copy}. A commit makes it easier to see and undo what the agent does.");
        for (path, _) in before.iter().filter(|(_, c)| matches!(c, Content::Big(..))) {
            println!("      {} is too big for the copy", path.display());
        }
    }

    let mut step = "write";
    let mut prompt = write_prompt(task, &advice, &original.facts());
    while round <= plan.rounds {
        println!(
            "\n=== rustsure drive: round {round} of at most {}: {step}",
            plan.rounds
        );
        let start = Instant::now();
        let ended_well = ask(root, plan, &prompt)?;

        // Models stumble: a broken tool call, or a plan and no work. That is no round.
        let mut now = files(root, &look(root, base.as_deref())?);
        let lost = lost(root, base.as_deref(), &before, &last_files, &now);
        if !lost.is_empty() {
            println!("\n=== rustsure drive: the agent threw work away that was not committed (git reset, checkout or stash), so it is back:");
            for (path, _) in &lost {
                println!("    {}", path.display());
            }
            best::write_all(root, &lost)?;
            now = files(root, &look(root, base.as_deref())?);
        }
        if now == last_files && !(step == "review" && ended_well) {
            idle += 1;
            let cannot_start = !ended_well && start.elapsed() < Duration::from_secs(10);
            if now == before && (idle == 3 || cannot_start) {
                return Err("the agent changed nothing. Run its command by hand to see why; it may need permission to edit files".into());
            }
            if idle == 3 {
                println!("\n=== rustsure drive: the agent does not go on");
                break;
            }
            println!("note: nothing changed, so the agent gets the same again");
            if idle == 1 {
                prompt =
                    format!("Do not explain and do not only plan: edit the files.\n\n{prompt}");
            }
            continue;
        }
        idle = 0;
        original.write_tests(root)?;
        // Not worth a round for the agent: what the tools can do by themselves.
        let own = Options {
            base: base.clone(),
            cargo_args: Vec::new(),
            ..*options
        };
        if tidy {
            check::format(root)?;
        }
        check::fix(root, &own)?;

        let (mut code, mut report) = check(root, base.as_deref(), options, tidy)?;

        // One round may break something, for example in the middle of a larger change.
        // If the next one, or the end, does not repair it, the best state comes back.
        let quality = Quality::of(code, &report);
        let diff = look(root, base.as_deref())?;
        match &best {
            Some(best) if quality.is_worse_than(best.quality) => {
                bad_rounds += 1;
                if bad_rounds == 2 || round == plan.rounds {
                    take_back(root, best, base.as_deref())?;
                    code = u8::from(best.quality != Quality::Passes);
                    report.clone_from(&best.report);
                    bad_rounds = 0;
                }
            }
            _ => {
                best = Some(Best::remember(root, &diff, quality, &report)?);
                bad_rounds = 0;
            }
        }

        if code == 0 && reviewed {
            let rounds = counted(round as usize, "round");
            println!("\n=== rustsure drive: finished after {rounds}");
            return Ok(ExitCode::SUCCESS);
        } else if code == 0 {
            reviewed = true;
            step = "review";
            prompt = review_prompt(task, &advice, &original.facts());
        } else {
            step = "fix";
            // The report names this program as if it were installed.
            let readable = report.replace("`rustsure ", &format!("`{me} "));
            prompt = fix_prompt(
                task,
                &readable,
                report == last_report,
                &advice,
                &original.facts(),
            );
            last_report = report;
        }
        last_files = files(root, &look(root, base.as_deref())?);
        round += 1;
    }
    if let (Some(best), true) = (&best, bad_rounds > 0) {
        take_back(root, best, base.as_deref())?;
    }
    println!(
        "\n=== rustsure drive: stopped after {}",
        counted(round.min(plan.rounds) as usize, "round")
    );
    let (code, _) = check(root, base.as_deref(), options, tidy)?;
    Ok(ExitCode::from(code))
}

/// The commit that the work is compared with. A branch can move on while the agent
/// works, and what is new there is not ours, so take the point where this work left it.
fn start(root: &Path, base: Option<&str>) -> Option<String> {
    let Some(base) = base else {
        return git::head(root);
    };
    let out = Command::new("git")
        .args(["merge-base", base, "HEAD"])
        .current_dir(root)
        .output();
    let commit = out.map_or_else(|_| Vec::new(), |out| out.stdout);
    let commit = String::from_utf8_lossy(&commit).trim().to_string();
    Some(if commit.is_empty() {
        base.into()
    } else {
        commit
    })
}

/// What has changed since the start. The agent can break this.
fn look(root: &Path, base: Option<&str>) -> Result<git::Diff, String> {
    git::diff(root, base).map_err(|e| match base {
        Some(_) if git::head(root).is_none() => {
            "the agent has deleted or broken the git repository of this project (`.git`). \
             The files are as the agent left them"
                .into()
        }
        _ => e,
    })
}

/// Work that `git reset --hard`, `git checkout` or `git stash` threw away in this round.
/// Nobody can bring back what was never committed. A file that the agent writes new, or
/// deletes by itself, is its own decision.
fn lost(root: &Path, base: Option<&str>, before: &Files, last: &Files, now: &Files) -> Files {
    let in_commit = |path: &Path| base.is_some_and(|b| git::content(root, b, path).is_some());
    let gone = |(path, content): &&(PathBuf, Content)| {
        matches!(content, Content::Kept(_)) && !now.iter().any(|(p, _)| p == path)
    };
    if !before.iter().chain(last).any(|file| gone(&file)) {
        return Vec::new();
    }
    // Everything went away, and nothing new came. Only files that git does not know stay.
    let nothing_new = now.iter().all(|file| last.contains(file));
    if nothing_new && !now.iter().any(|(path, _)| in_commit(path)) {
        return last.iter().filter(gone).cloned().collect();
    }
    let users = before.iter().filter(gone);
    users.filter(|(path, _)| in_commit(path)).cloned().collect()
}

fn take_back(root: &Path, best: &Best, base: Option<&str>) -> Result<(), String> {
    println!("\n=== rustsure drive: that made it worse, so the better state from before is back");
    println!("    (the files that were taken back are in target/rustsure/taken-back)");
    best.restore(root, &look(root, base)?, base)
}

/// The files that the task names, such as the original of a port. A small model
/// does not always open them, and then it invents what they say.
fn with_files(root: &Path, task: &str) -> String {
    const MOST_BYTES: usize = 12_000;
    let mut text = task.to_string();
    let mut seen = Vec::new();
    for word in task.split(|c: char| c.is_whitespace() || "`'\"(),;:".contains(c)) {
        let word = word.trim_end_matches('.');
        // Rust files change in every round, so the agent has to read them itself.
        if !word.contains('.') || word.ends_with(".rs") || seen.contains(&word) {
            continue;
        }
        seen.push(word);
        let inside = !Path::new(word).is_absolute() && !word.contains("..");
        let content = inside.then(|| std::fs::read_to_string(root.join(word)));
        if let Some(Ok(content)) = content {
            if text.len() + content.len() < task.len() + MOST_BYTES {
                text += &format!("\n\nThis is `{word}`:\n```\n{}\n```", content.trim_end());
            }
        }
    }
    text
}

fn write_prompt(task: &str, advice: &str, facts: &str) -> String {
    // Tests that a small model invents for a port are wrong as often as the port is.
    let tests = if facts.is_empty() {
        "Write tests as well: for empty, negative, very large and non-ASCII input, and for errors. \
         Run `cargo test` before you finish."
    } else {
        "Write no tests for the calls in the list below, only the code. Run `cargo check` before you finish."
    };
    let mut prompt = format!(
        "{task}\n\n\
         This is a Rust project. Read the files that matter first, then edit the files. {tests}\n"
    );
    if !advice.is_empty() {
        prompt += &format!("\nThese mistakes are made most often in this kind of project. Avoid each of them:\n{advice}");
    }
    prompt + facts
}

fn fix_prompt(task: &str, report: &str, again: bool, advice: &str, facts: &str) -> String {
    // The way to keep a line comes only when fixing did not work. Otherwise a small
    // model takes it every time.
    let report: String = report
        .lines()
        .filter(|line| again || !line.contains("rustsure: ok"))
        .map(|line| format!("{line}\n"))
        .collect();
    let again = if again {
        "Your last change did not solve it: the report is the same as before. Read the code again and solve it in a different way.\n"
    } else {
        ""
    };
    // Every round is a new conversation, so it does not know the list from the first one.
    let advice = if advice.is_empty() {
        String::new()
    } else {
        format!("The cause is often one of these mistakes:\n{advice}\n")
    };
    let tests = if facts.is_empty() {
        "Do not delete tests"
    } else {
        "A test that you wrote for one of these functions is not needed: delete it if it is in the way. \
         Do not delete other tests"
    };
    format!(
        "The Rust code in this folder was written for the task below, but the check did not pass.\n\n\
         Report of the check:\n{report}\n{again}\
         Read the files, then fix the cause of every problem in the report. \
         If an edit of a file fails, read the file again, or write the whole file new. \
         Keep the names, the parameters and the types that the task asks for. \
         {tests}, do not silence warnings, do not use `unwrap()` outside tests. \
         Run `cargo test` before you finish.\n\n{advice}\
         The task was:\n{task}\n{facts}"
    )
}

fn review_prompt(task: &str, advice: &str, facts: &str) -> String {
    format!(
        "The Rust code in this folder was written for the task below. It compiles and its tests pass, \
         but the tests were written by the same author, so they can contain the same mistake.\n\n\
         Read the code. Then go through this list, one point at a time. For each point find the lines it is about, \
         and decide: is this mistake in the code? If it is, fix it and add a test that would have found it.\n{advice}\n\
         If everything is right, change nothing.\n\n\
         The task was:\n{task}\n{facts}"
    )
}

/// Starts the agent and waits. False if it ended with an error or took too long.
pub fn ask(root: &Path, plan: &Plan, prompt: &str) -> Result<bool, String> {
    let name = &plan.agent[0];
    let program = program(name);
    let in_place = plan.agent[1..].iter().any(|arg| is_place(arg));
    let mut text = prompt.to_string();
    let file = root.join(PROMPT_FILE);
    let too_long = in_place && !fits(&program, prompt);
    if too_long {
        std::fs::write(&file, prompt).map_err(|e| format!("{}: {e}", file.display()))?;
        text = format!("Read the file {PROMPT_FILE} in this folder and do what it says.");
    }
    let args = plan.agent[1..].iter().map(|arg| match is_place(arg) {
        true => arg.replace("{}", &text),
        false => arg.clone(),
    });
    let mut child = Command::new(&program)
        .args(args)
        .current_dir(root)
        .env("PWD", root) // some agents trust this more than the real folder
        .env("PYTHONDONTWRITEBYTECODE", "1") // no __pycache__ next to an original program
        .stdin(if in_place {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .spawn()
        .map_err(|e| format!("could not start `{name}`: {e}{}", hint(&e)))?;
    if let Some(mut stdin) = child.stdin.take() {
        // In a thread, because an agent that never reads would block this program.
        let name = name.clone();
        std::thread::spawn(move || {
            if stdin.write_all(text.as_bytes()).is_err() {
                println!("note: `{name}` did not read its prompt from stdin. Put {{}} where the prompt belongs in its command.");
            }
        });
    }
    let status = wait(&mut child, plan.limit)?;
    if too_long {
        std::fs::remove_file(&file).ok();
    }
    Ok(status.is_some_and(|status| status.success()))
}

/// Not in `target`: some agents do not open what `.gitignore` names. The comparison with
/// git leaves hidden files out, so this one is not taken for work.
const PROMPT_FILE: &str = ".rustsure-prompt.md";

/// Is this where the prompt belongs? The `{}` in JSON such as `{"mcpServers":{}}` is not.
fn is_place(arg: &str) -> bool {
    arg.contains("{}") && !arg.contains("\":")
}

/// Can this program get the prompt as an argument? Windows takes 32,767 characters for
/// the whole command, and quotes count twice. A batch file, and that is what npm installs
/// there, takes one line only. Linux takes 131,072 bytes for one argument.
fn fits(program: &Path, prompt: &str) -> bool {
    if !cfg!(windows) {
        return prompt.len() < 120_000;
    }
    let is_batch = |ext: &OsStr| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat");
    let marks = prompt.matches(['"', '\\']).count();
    !program.extension().is_some_and(is_batch) && prompt.encode_utf16().count() + marks < 28_000
}

/// What to do when Windows says that this is "not a valid Win32 application".
fn hint(error: &std::io::Error) -> &'static str {
    if cfg!(windows) && error.raw_os_error() == Some(193) {
        ". Windows starts only .exe, .cmd and .bat files by themselves. Put the program that runs it in front, for example `powershell -File` or `bash`"
    } else {
        ""
    }
}

/// None if it took too long and was stopped.
pub fn wait(child: &mut Child, limit: Duration) -> Result<Option<ExitStatus>, String> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(Some(status));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!(
        "note: stopped after {} s, that is too long",
        limit.as_secs()
    );
    if cfg!(windows) {
        check::kill_tree(child); // npm programs run inside a shell
    } else {
        // A process group of its own would be simpler, but then Ctrl+C in the terminal
        // would end only this program, and the agent would go on.
        let ids = with_children(child.id(), &processes());
        let ids = ids.iter().map(u32::to_string);
        let mut kill = Command::new("sh");
        kill.args(["-c", "kill -9 \"$@\"", "sh"]).args(ids);
        if !kill.output().is_ok_and(|out| out.status.success()) {
            child.kill().map_err(|e| e.to_string())?;
        }
    }
    child.wait().map_err(|e| e.to_string())?;
    Ok(None)
}

/// Every process on Linux or macOS, and the one that started it.
fn processes() -> Vec<(u32, u32)> {
    // A small container has no `ps`, but there `/proc` says the same: `12 (name) S 1 ...`
    let folders = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let lines = folders.filter_map(|f| std::fs::read_to_string(f.path().join("stat")).ok());
    let mut text: String = lines
        .filter_map(|line| {
            let (id, _) = line.split_once(' ')?;
            let parent = line.rsplit_once(')')?.1.split_whitespace().nth(1)?;
            Some(format!("{id} {parent}\n"))
        })
        .collect();
    if text.is_empty() {
        let out = Command::new("ps")
            .args(["-A", "-o", "pid=", "-o", "ppid="])
            .output();
        text = out.map_or_else(
            |_| String::new(),
            |out| String::from_utf8_lossy(&out.stdout).into_owned(),
        );
    }
    let pair = |line: &str| {
        let (id, parent) = line.trim().split_once(' ')?;
        Some((id.parse().ok()?, parent.trim().parse().ok()?))
    };
    text.lines().filter_map(pair).collect()
}

/// This process, its children, their children, and so on.
fn with_children(id: u32, all: &[(u32, u32)]) -> Vec<u32> {
    let mut found = vec![id];
    let mut next = 0;
    while let Some(parent) = found.get(next).copied() {
        let children = all.iter().filter(|(id, of)| *of == parent && *id != parent);
        found.extend(children.map(|(id, _)| id));
        next += 1;
    }
    found
}

/// The file of a program. Windows finds only `.exe` files by their short name, but npm
/// installs `.cmd` files, with a script for other systems next to them.
pub fn program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    // `./agent` starts in the folder of the user, and that can be a part of the workspace.
    let has_path = name.contains(['/', '\\']);
    if has_path {
        folders = vec![std::env::current_dir().unwrap_or_default()];
    }
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[]
    };
    let mut files = folders.iter().flat_map(|folder| {
        let with = |end: &&str| folder.join(format!("{name}{end}"));
        endings.iter().map(with)
    });
    if let Some(file) = files.find(|file| file.is_file()) {
        return file;
    }
    match folders.first().map(|folder| folder.join(name)) {
        Some(file) if has_path && file.is_file() => file,
        _ => name.into(),
    }
}

/// Runs the check and prints its report. `tidy`: the project was formatted at the start.
fn check(
    root: &Path,
    base: Option<&str>,
    options: &Options,
    tidy: bool,
) -> Result<(u8, String), String> {
    let (mut code, mut report) = run_check(root, base, options)?;
    if let Some(running) = blocked_by(&report).filter(|_| cfg!(windows)) {
        println!(
            "note: {running} was still running, so it could not be built again. It is stopped now"
        );
        stop(running)?;
        (code, report) = run_check(root, base, options)?;
    }
    if !tidy {
        // The agent cannot repair that without a change in every old file.
        report = report.replace(
            "  FAIL  fmt     run `cargo fmt --all`\n",
            "  skip  fmt     this project was not formatted before\n",
        );
        if code == 1 && !report.lines().any(|line| line.starts_with("  FAIL  ")) {
            let ran = !report.lines().any(|line| line.starts_with("  none  test"));
            code = if ran || options.allow_no_tests { 0 } else { 2 };
            let verdict = if code == 0 { "PASS" } else { "UNPROVEN" };
            report = report.replace("verdict: FAIL", &format!("verdict: {verdict}"));
        }
    }
    print!("{report}");
    Ok((code, report))
}

/// A server that the agent has started and forgotten blocks the build on Windows, because
/// its file cannot be replaced. No agent finds that out from the message of cargo.
fn stop(program: &str) -> Result<(), String> {
    let full = std::fs::canonicalize(program).unwrap_or_default();
    let stop = "Get-Process | Where-Object { $_.Path -and ($_.Path -eq $env:STOP -or $_.Path -eq $env:STOP_FULL) } | Stop-Process -Force";
    let done = Command::new("powershell")
        .args(["-NoProfile", "-Command", stop])
        .env("STOP", program)
        .env(
            "STOP_FULL",
            full.to_string_lossy().trim_start_matches(r"\\?\"),
        )
        .stdin(Stdio::null())
        .output();
    done.map(|_| ())
        .map_err(|e| format!("could not stop {program}: {e}"))
}

/// "error: failed to remove file `C:\x\target\debug\x.exe`", and then "Access is denied".
fn blocked_by(report: &str) -> Option<&str> {
    let (file, _) = report
        .split_once("failed to remove file `")?
        .1
        .split_once('`')?;
    file.ends_with(".exe").then_some(file)
}

/// Starts this program again, to get the report as text.
fn run_check(root: &Path, base: Option<&str>, options: &Options) -> Result<(u8, String), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(me);
    command.arg("check").current_dir(root);
    command.args(["--timeout", &options.timeout.as_secs().to_string()]);
    if let Some(base) = base {
        command.args(["--base", base]);
    }
    if options.allow_no_tests {
        command.arg("--allow-no-tests");
    }
    if options.allow_fewer_tests {
        command.arg("--allow-fewer-tests");
    }
    let out = command.output().map_err(|e| e.to_string())?;
    let code = out
        .status
        .code()
        .and_then(|c| u8::try_from(c).ok())
        .unwrap_or(3);
    // A Cargo.toml that cargo cannot read is on stderr. The agent did that, so it has to know.
    let report = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok((code, report + &String::from_utf8_lossy(&out.stderr)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_the_task_are_in_the_prompt() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let text = with_files(root, "Look at `Cargo.toml`, src/main.rs and ../SKILL.md.");
        assert!(text.contains("This is `Cargo.toml`:\n```\n[package]"));
        assert_eq!(text.matches("This is").count(), 1);
        let plain = "Add a flag, e.g. --json.";
        assert_eq!(with_files(root, plain), plain);
    }

    #[test]
    fn the_prompt_goes_only_where_it_belongs() {
        assert!(is_place("{}") && is_place("--message={}"));
        assert!(!is_place(r#"{"mcpServers":{}}"#) && !is_place("--yes"));
        assert!(fits(Path::new("agent.exe"), "two\nlines") && fits(Path::new("agent"), ""));
        assert_eq!(fits(Path::new("a.CMD"), "two\nlines"), !cfg!(windows));
        assert!(!fits(Path::new("agent"), &"long ".repeat(30_000)));
    }

    #[test]
    fn an_agent_that_takes_too_long_ends_with_all_its_children() {
        let all = [(1, 0), (5, 1), (6, 5), (7, 1), (8, 6), (9, 5)];
        assert_eq!(with_children(5, &all), [5, 6, 9, 8]);

        let beat = std::env::temp_dir().join(format!("rustsure-beat-{}", std::process::id()));
        // A shell in a shell, and that one writes a sign of life again and again.
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd");
            command.args(["/C", "cmd /C ping -n 60 127.0.0.1"]);
            command
        } else {
            let mut command = Command::new("sh");
            let inner = "while :; do echo x; sleep 0.2; done";
            command.args(["-c", &format!("sh -c '{inner}'; true")]);
            command
        };
        let file = std::fs::File::create(&beat).unwrap();
        let mut child = command.stdout(file).spawn().unwrap();
        assert_eq!(wait(&mut child, Duration::from_secs(2)), Ok(None));
        let size = || std::fs::metadata(&beat).unwrap().len();
        let before = size();
        assert!(before > 0);
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(size(), before, "something still runs");
        std::fs::remove_file(&beat).unwrap();
    }

    #[test]
    fn the_way_out_is_not_offered_at_once() {
        let report = "  FAIL  audit\n  To keep one on purpose, write `// rustsure: ok <reason>` on that line.\nverdict: FAIL\n";
        let prompt = fix_prompt("Add x", report, true, "- a trap\n", "");
        assert!(prompt.contains("FAIL  audit") && prompt.contains("Add x"));
        assert!(prompt.contains("- a trap"));
        assert!(prompt.contains("the same as before") && prompt.contains("rustsure: ok"));
        let first = fix_prompt("Add x", report, false, "", "");
        assert!(!first.contains("the same as before") && !first.contains("rustsure: ok"));
    }
}
