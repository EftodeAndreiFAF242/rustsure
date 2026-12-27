//! Leads any command-line agent through a task: write, check, fix, test, review.
//!
//! Small models skip instructions and stop too early. Here the order of the steps
//! does not depend on the model. Every round is a new, short conversation, so a
//! small context is enough; the state of the work is in the files.

use crate::audit::counted;
use crate::best::{self, files, Best, Content, Files, Quality};
use crate::check::{self, Options};
use crate::{git, init, record, scan};
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use work::Work;

mod work;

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
    let task = readable(plan)?;
    // The agent may commit its work, so compare with where it started.
    let base = start(root, options.base.as_deref());
    let project = Project {
        root,
        base: base.as_deref(),
        tidy: check::formatted(root),
        options,
    };
    best::build_folder(root)?;
    let (advice, languages) = scan::for_prompt(root)?;
    // Changes that are there already are not the work of the agent.
    let mut before = files(root, &project.look()?);
    let hidden = project.base.map(|base| best::hidden_work(root, base));
    let hidden = hidden.unwrap_or_default();
    if !before.is_empty() || !hidden.is_empty() {
        let all = [&before[..], &hidden[..]].concat();
        tell_about_open_work(root, project.base, &all)?;
    }
    let known = work::functions_of(&before);
    let old = project.work(&known)?;
    let mut seen_tests = old.tests();
    let (code, report) = project.quiet_check()?;
    if code == 1 {
        println!("note: the check fails already, before the agent has done anything. It will have to repair this too:");
        for line in report.lines().filter(|l| l.starts_with("  FAIL  ")) {
            println!("    {}", line.trim());
        }
    }
    before = files(root, &project.look()?); // now there may be a Cargo.lock

    let mut original = record::original(root, plan, &languages)?;
    let task = &with_files(root, part_of(root).as_deref(), &task);
    let me = init::how_to_call(root);
    let mut last_files = before.clone();
    let mut last_report = String::new();
    let mut best: Option<Best> = None;
    let (mut bad_rounds, mut idle, mut asked_for_tests) = (0, 0, 0);
    let (mut reviews, mut finished) = (0, false);
    let mut round = 1;

    let mut step = "write";
    let mut prompt = write_prompt(task, &work::outline(root), &advice, &original.facts());
    while round <= plan.rounds {
        println!(
            "\n=== rustsure drive: round {round} of at most {}: {step}",
            plan.rounds
        );
        let start = Instant::now();
        let ended_well = ask(root, plan, &prompt)?;

        // Models stumble: a broken tool call, or a plan and no work. That is no round.
        let now = project.after_a_round(&before, &hidden, &last_files)?;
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
        if project.tidy {
            check::format(root)?;
        }
        check::fix(root, &own)?;

        let (mut code, mut report) = project.check()?;

        // One round may break something, for example in the middle of a larger change.
        // If the next one, or the end, does not repair it, the best state comes back.
        let quality = Quality::of(code, &report);
        let mut taken_back = false;
        match &best {
            Some(best) if quality.is_worse_than(best.quality) => {
                bad_rounds += 1;
                if bad_rounds == 2 || round == plan.rounds {
                    project.take_back(best)?;
                    code = best.code;
                    report.clone_from(&best.report);
                    bad_rounds = 0;
                    taken_back = true;
                }
            }
            _ => {
                best = Some(Best::remember(root, &project.look()?, code, &report)?);
                bad_rounds = 0;
            }
        }

        let facts = original.facts();
        // None if cargo cannot read the project.
        let work = project.work(&known).ok();
        seen_tests.extend(work.iter().flat_map(Work::tests));
        if let (0 | 2, Some(work)) = (code, &work) {
            // Some functions without a test are worth one round, a program without any two.
            let nothing = !options.allow_no_tests && (code == 2 || work.nothing_is_tested());
            let some = !options.allow_no_tests && !work.untested().is_empty();
            if (nothing || some) && asked_for_tests < 1 + u32::from(nothing) {
                asked_for_tests += 1;
                step = "test";
                prompt = test_prompt(task, work, &facts);
            } else if reviews == 0 || (reviews == 1 && taken_back) {
                // What a review found is lost if its changes were taken back. So once more.
                reviews += 1;
                step = "review";
                let gone = what_is_gone(&old, &seen_tests, work);
                prompt = review_prompt(task, work, &gone, &advice, &facts);
            } else {
                finished = code == 0 && !nothing && !taken_back;
                break;
            }
        } else {
            step = "fix";
            // The report names this program as if it were installed.
            let readable = report.replace("`rustsure ", &format!("`{me} "));
            let again = without_ids(&report) == without_ids(&last_report);
            prompt = fix_prompt(task, &readable, again, &advice, &facts);
            last_report = report;
        }
        last_files = files(root, &project.look()?);
        round += 1;
    }
    if let (Some(best), true) = (&best, bad_rounds > 0) {
        project.take_back(best)?;
    }
    let ending = if finished { "finished" } else { "stopped" };
    let rounds = counted(round.min(plan.rounds) as usize, "round");
    println!("\n=== rustsure drive: {ending} after {rounds}");
    let mut code = if finished { 0 } else { project.check()?.0 };
    if let Ok(work) = project.work(&known) {
        let tests = work.tests();
        let new_tests = tests.difference(&old.tests()).count();
        summary(&project.look()?, new_tests);
        if code == 0 && work.nothing_is_tested() && !options.allow_no_tests {
            println!(
                "    UNPROVEN: the check passes, but no test reaches the new code:\n{}",
                work.untested().trim_end()
            );
            code = 2;
        } else if code == 0 {
            println!("    The check passes. It cannot know if the task is done, so read the changes before you use them.");
        }
    }
    Ok(ExitCode::from(code))
}

/// The task as text, or what is wrong with the call.
fn readable(plan: &Plan) -> Result<String, String> {
    // Notepad and PowerShell put this mark at the start of a file.
    let task = plan.task.trim_start_matches('\u{feff}').trim();
    if task.is_empty() || plan.agent.is_empty() {
        return Err("usage: rustsure drive \"<task>\" -- <agent command>, for example: rustsure drive \"Add a --json flag\" -- opencode run --model ollama/qwen3.5:9b".into());
    }
    if plan.limit.is_zero() {
        return Err("--minutes wants at least 1".into());
    }
    let is_file_name = task.ends_with(".md") || task.ends_with(".txt");
    if is_file_name && !task.contains(char::is_whitespace) {
        return Err(format!(
            "could not read the task in `{task}`. Is it there, and is it UTF-8 text?"
        ));
    }
    Ok(task.into())
}

fn tell_about_open_work(root: &Path, base: Option<&str>, before: &Files) -> Result<(), String> {
    let copy = best::copy_for_user(root, before)?;
    let files = counted(before.len(), "file");
    if base.is_some() {
        println!("note: {files} with changes that are not committed. A copy is in {copy}. A commit makes it easier to see and undo what the agent does.");
    } else {
        println!("note: this project has no commit, so the check takes all of its code for new, and cannot see if a test is deleted.");
        println!("      Better: stop, then `git init`, `git add -A`, `git commit -m start`, and start again. A copy of {files} is in {copy}.");
    }
    for (path, _) in before.iter().filter(|(_, c)| matches!(c, Content::Big(..))) {
        println!("      {} is too big for the copy", path.display());
    }
    Ok(())
}

fn summary(diff: &git::Diff, new_tests: usize) {
    const MOST: usize = 12;
    let names = diff.changes.iter();
    let names = names.map(|c| c.path.to_string_lossy().replace('\\', "/"));
    let names: Vec<String> = names.collect();
    let more = match names.len().saturating_sub(MOST) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let shown = names[..names.len().min(MOST)].join(", ");
    println!("    changed: {shown}{more}");
    println!("    new tests: {new_tests}");
}

/// A report without what is different in every run: `thread 'a::b' (1234) panicked at`.
fn without_ids(report: &str) -> String {
    let lines = report.lines().skip(1).map(|line| {
        let parts = line
            .split_once("' (")
            .zip(line.split_once(") panicked at "));
        let line = parts.map_or(line.into(), |((name, _), (_, place))| {
            format!("{name}' panicked at {place}")
        });
        line + "\n"
    });
    lines.collect()
}

/// What stays the same during a run.
struct Project<'a> {
    root: &'a Path,
    /// The commit that the work is compared with, if there is one.
    base: Option<&'a str>,
    /// Was it formatted before?
    tidy: bool,
    options: &'a Options,
}

impl Project<'_> {
    /// What has changed since the start. The agent can break this.
    fn look(&self) -> Result<git::Diff, String> {
        git::diff(self.root, self.base).map_err(|e| match self.base {
            Some(_) if git::head(self.root).is_none() => {
                "the agent has deleted or broken the git repository of this project (`.git`). \
                 The files are as the agent left them"
                    .into()
            }
            _ => e,
        })
    }

    fn work(&self, known: &HashSet<String>) -> Result<Work, String> {
        Work::read(self.root, &self.look()?, known)
    }

    fn take_back(&self, best: &Best) -> Result<(), String> {
        println!(
            "\n=== rustsure drive: that made it worse, so the better state from before is back"
        );
        println!("    (the files that were taken back are in target/rustsure/taken-back)");
        best.restore(self.root, &self.look()?, self.base)
    }

    /// Is it gone, or as it is in the commit?
    fn is_reset(&self, (path, content): &(PathBuf, Content)) -> bool {
        let now = Content::read(&self.root.join(path));
        let in_commit = |base| Content::in_commit(self.root, base, path);
        matches!(content, Content::Kept(_))
            && now != *content
            && (now == Content::Missing || self.base.map(in_commit) == Some(now))
    }

    /// The changed files, after some repairs that need no agent.
    fn after_a_round(&self, before: &Files, hidden: &Files, last: &Files) -> Result<Files, String> {
        let mut now = files(self.root, &self.look()?);
        let old = |path: &Path| before.iter().any(|(p, _)| p == path);
        for (path, _) in now.clone().iter().filter(|(path, _)| !old(path)) {
            let inner = self.root.join(path).join(".git");
            if inner.exists() {
                // Git shows nothing of what is in there, so nobody would check it.
                let place = self.root.join("target/rustsure/taken-back").join(path);
                println!("note: the agent made a git repository of its own in {}. Its .git is now in target/rustsure/taken-back", path.display());
                std::fs::create_dir_all(&place)
                    .and_then(|()| std::fs::rename(&inner, place.join(".git")))
                    .map_err(|e| format!("could not move {}: {e}", inner.display()))?;
                now = files(self.root, &self.look()?);
            }
        }
        let mut lost = lost(self.root, self.base, before, last, &now);
        lost.extend(hidden.iter().filter(|file| self.is_reset(file)).cloned());
        if !lost.is_empty() {
            println!("\n=== rustsure drive: the agent threw work away that was not committed (git reset, checkout or stash), so it is back:");
            for (path, _) in &lost {
                println!("    {}", path.display());
            }
            best::write_all(self.root, &lost)?;
            now = files(self.root, &self.look()?);
        }
        Ok(now)
    }

    /// Runs the check and prints its report.
    fn check(&self) -> Result<(u8, String), String> {
        let (code, report) = self.quiet_check()?;
        print!("{report}");
        Ok((code, report))
    }

    fn quiet_check(&self) -> Result<(u8, String), String> {
        let (mut code, mut report) = run_check(self)?;
        if let Some(running) = blocked_by(&report).filter(|_| cfg!(windows)) {
            println!("note: {running} was still running, so it could not be built again. It is stopped now");
            stop(running)?;
            (code, report) = run_check(self)?;
        }
        if !self.tidy {
            // The agent cannot repair that without a change in every old file.
            report = report.replace(
                "  FAIL  fmt     run `cargo fmt --all`\n",
                "  skip  fmt     this project was not formatted before\n",
            );
            if code == 1 && !report.lines().any(|line| line.starts_with("  FAIL  ")) {
                let none = report.lines().any(|line| line.starts_with("  none  test"));
                let unproven = none && !self.options.allow_no_tests;
                code = if unproven { 2 } else { 0 };
                let verdict = if unproven { "UNPROVEN" } else { "PASS" };
                report = report.replace("verdict: FAIL", &format!("verdict: {verdict}"));
            }
        }
        let missed = match code {
            0..=2 => work::not_compiled(self.root, &self.look()?)?,
            _ => Vec::new(), // cargo cannot even read the project
        };
        if !missed.is_empty() {
            code = 1;
            let (stages, _) = report.split_once("verdict: ").unwrap_or((&report, ""));
            let missed: String = missed.iter().map(|m| format!("        {m}\n")).collect();
            report = format!(
                "{stages}  FAIL  files   not a part of the project\n{missed}verdict: FAIL\n"
            );
        }
        Ok((code, report))
    }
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

/// The folder of the user, if it is a part of the workspace: `crates/a`. The work goes on
/// at the top, but the task was written down here.
fn part_of(root: &Path) -> Option<PathBuf> {
    let here = std::env::current_dir().ok()?.canonicalize().ok()?;
    let part = here.strip_prefix(root.canonicalize().ok()?).ok()?;
    (!part.as_os_str().is_empty()).then(|| part.to_path_buf())
}

/// The files that the task names, such as the original of a port. A small model
/// does not always open them, and then it invents what they say.
fn with_files(root: &Path, part: Option<&Path>, task: &str) -> String {
    const MOST_BYTES: usize = 12_000;
    let mut text = task.to_string();
    if let Some(part) = part {
        let part = part.display();
        text += &format!("\n\n(This was written in the folder `{part}`. Files that it names are there, if they are not here.)");
    }
    let mut seen = Vec::new();
    let mut left = MOST_BYTES;
    for word in task.split(|c: char| c.is_whitespace() || "`'\"(),;:".contains(c)) {
        let word = word.trim_end_matches('.');
        // Rust files change in every round, so the agent has to read them itself.
        if !word.contains('.') || word.ends_with(".rs") || seen.contains(&word) {
            continue;
        }
        seen.push(word);
        if Path::new(word).is_absolute() || word.contains("..") {
            continue;
        }
        let places = [
            part.map(|part| root.join(part).join(word)),
            Some(root.join(word)),
        ];
        let mut places = places.into_iter().flatten();
        let Some(file) = places.find(|file| file.is_file()) else {
            continue;
        };
        let size = file.metadata().map_or(u64::MAX, |about| about.len());
        if size > left as u64 {
            text += &format!(
                "\n\n`{word}` is too long to show it here ({size} bytes). Open it, and read what matters for the task."
            );
        } else if let Ok(content) = std::fs::read_to_string(&file) {
            left -= content.len().min(left);
            text += &format!("\n\nThis is `{word}`:\n```\n{}\n```", content.trim_end());
        }
    }
    text
}

/// Agents like to write `cd "<folder>" && cargo test | tail`. Where only some commands are
/// allowed, that line is not, and a small model then gives up on testing at all.
const COMMANDS: &str = "You are in the folder of the project already. Start every command alone, such as `cargo test`, \
     without `cd`, `&&` or `|` around it: a longer line may not be allowed. Write files only inside this folder.";

fn write_prompt(task: &str, outline: &str, advice: &str, facts: &str) -> String {
    // Tests that a small model invents for a port are wrong as often as the port is.
    let tests = if facts.is_empty() {
        "Write tests as well: for empty, negative, very large and non-ASCII input, and for errors. \
         Run `cargo test` before you finish."
    } else {
        "Write no tests for the calls in the list below, only the code. Run `cargo check` before you finish."
    };
    let mut prompt = format!(
        "{task}\n\n{outline} Read the files that matter first, then edit the files. {tests} {COMMANDS}\n"
    );
    if !advice.is_empty() {
        prompt += &format!("\nThese mistakes are made most often in this kind of project. Avoid each of them:\n{advice}");
    }
    prompt + facts
}

fn fix_prompt(task: &str, report: &str, again: bool, advice: &str, facts: &str) -> String {
    // The way to keep a line comes only when fixing did not work. Otherwise a small
    // model takes it every time.
    let lines = report
        .lines()
        .filter(|line| again || !line.contains("rustsure: ok"));
    let report = shortened(lines);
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
         If a test fails, let the task decide what is wrong: the code or the test. \
         Keep the names, the parameters and the types that the task asks for. \
         {tests}, do not silence warnings, do not use `unwrap()` outside tests. \
         Run `cargo test` before you finish. {COMMANDS}\n\n{advice}\
         The task was:\n{task}\n{facts}"
    )
}

/// A failed comparison of two long texts would fill the context of a small model.
fn shortened<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    const LONGEST_LINE: usize = 400;
    const MOST_BYTES: usize = 16_000;
    let mut text = String::new();
    for line in lines {
        if text.len() + line.len().min(LONGEST_LINE) > MOST_BYTES {
            return text + "... (cut, solve these first)\n";
        }
        match line.char_indices().nth(LONGEST_LINE) {
            Some((end, _)) => text += &format!("{} ... (cut)\n", &line[..end]),
            None => text += &format!("{line}\n"),
        }
    }
    text
}

fn test_prompt(task: &str, work: &Work, facts: &str) -> String {
    let missing = work.untested();
    let which = if missing.is_empty() {
        "but it has no test that runs.".to_string()
    } else {
        format!("but no test reaches these functions:\n\n{missing}")
    };
    let program = work.programs().first().map_or(String::new(), |name| {
        format!(
            "To test the program as a whole, start it from a file in `tests/`, \
             with `std::process::Command::new(env!(\"CARGO_BIN_EXE_{name}\"))`. "
        )
    });
    format!(
        "The Rust code in this folder was written for the task below. It compiles, {which}\n\
         This is the code:\n\n{}\
         Write these tests now. Unit tests go to the end of the same file, into \
         `#[cfg(test)] mod tests {{ use super::*; ... }}`, each with `#[test]`, \
         or `#[tokio::test]` if the function is async and the project uses tokio. {program}\n\n\
         For every function: one normal case, then unusual input (empty, negative, very large, non-ASCII), \
         then the errors. What a test expects comes from the task, not from what the code does now. \
         If a test shows a mistake in the code, correct the code. Change nothing else. \
         Run `cargo test` before you finish. {COMMANDS}\n\n\
         The task was:\n{task}\n{facts}",
        work.code(true)
    )
}

/// A model that writes a whole file new forgets some of the old one. The check cannot tell
/// that from a change on purpose, so the reviewer has to.
fn what_is_gone(old: &Work, seen_tests: &BTreeSet<String>, now: &Work) -> String {
    let names = |before: &BTreeSet<String>, now: &BTreeSet<String>| {
        let gone: Vec<String> = before.difference(now).cloned().collect();
        gone.join("`, `")
    };
    let mut text = String::new();
    let functions = names(&old.functions(), &now.functions());
    if !functions.is_empty() {
        text += &format!("These functions were there before the work began, and are gone: `{functions}`. If the task does not ask for that, bring them back.\n\n");
    }
    let tests = names(seen_tests, &now.tests());
    if !tests.is_empty() {
        text += &format!("These tests were there before, and are gone: `{tests}`. If one was deleted because it failed, write it again and correct the code.\n\n");
    }
    text
}

fn review_prompt(task: &str, work: &Work, gone: &str, advice: &str, facts: &str) -> String {
    let code = work.code(false);
    let code = if code.is_empty() {
        "No Rust function was changed or added so far. Is that right for this task?\n\n".into()
    } else {
        format!("This is the new code, without its tests. It is in the files already:\n\n{code}")
    };
    let mut open = String::new();
    if !work.untested().is_empty() {
        let missing = work.untested();
        open += &format!("No test reaches these functions. Write one for each:\n{missing}\n");
    }
    open += gone;
    let list = if advice.is_empty() {
        String::new()
    } else {
        format!(
            "3. The usual mistakes. Then go through this list, one point at a time. For each point find the lines it is about, \
             and decide: is this mistake in the code? If it is, fix it and add a test that would have found it.\n{advice}\n"
        )
    };
    format!(
        "The Rust code in this folder was written for the task below. It compiles and its tests pass, \
         but the tests were written by the same author, so they can contain the same mistake. \
         You are the reviewer: do not trust the code, and do not trust its tests.\n\n\
         The task was:\n{task}\n\n{code}{open}\
         1. The task. Go through it one sentence at a time. For everything that it asks for \
         (names, types, results, exact texts, order, limits, errors) find the line that does it, and a test that proves it. \
         If the code does something else, or nothing, correct it. If only the test is missing, write it.\n\n\
         2. The old code. What the task does not mention has to work as before: every function, every result, and every error. \
         If that is not so, correct it.\n\n\
         {list}\
         Answer with one short line for each sentence and each point: where it is in the code, and `right` or `corrected`. \
         If everything is right, change nothing. If you changed something, run `cargo test` before you finish. {COMMANDS}\n{facts}"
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
fn run_check(project: &Project) -> Result<(u8, String), String> {
    let options = project.options;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(me);
    command.arg("check").current_dir(project.root);
    command.args(["--timeout", &options.timeout.as_secs().to_string()]);
    if let Some(base) = project.base {
        command.args(["--base", base]);
    }
    if options.allow_no_tests {
        command.arg("--allow-no-tests");
    }
    if options.allow_fewer_tests {
        command.arg("--allow-fewer-tests");
    }
    let out = command.output().map_err(|e| e.to_string())?;
    let code = out.status.code().and_then(|c| u8::try_from(c).ok());
    // A Cargo.toml that cargo cannot read is on stderr. The agent did that, so it has to know.
    let report = String::from_utf8_lossy(&out.stdout).into_owned();
    let report = report + &String::from_utf8_lossy(&out.stderr);
    Ok((code.unwrap_or(3), report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_the_task_are_in_the_prompt() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let text = with_files(
            root,
            None,
            "Look at `Cargo.toml`, src/main.rs and ../SKILL.md.",
        );
        assert!(text.contains("This is `Cargo.toml`:\n```\n[package]"));
        assert_eq!(text.matches("This is").count(), 1);
        let plain = "Add a flag, e.g. --json.";
        assert_eq!(with_files(root, None, plain), plain);
        // The same from the folder above, and a file that is too long.
        let above = root.parent().unwrap();
        let part = Some(Path::new("tool"));
        let text = with_files(
            above,
            part,
            "See Cargo.toml and tests/gate.rs, tool/src/drive.rs.",
        );
        assert!(text.contains("in the folder `tool`") && text.contains("```\n[package]"));
        std::fs::write(root.join("target/long.txt"), "word ".repeat(5000)).unwrap();
        let text = with_files(root, None, "See target/long.txt");
        assert!(text.contains("too long to show it here (25000 bytes)"));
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
    fn the_same_report_is_recognised() {
        let report = |files, id| {
            format!("rustsure 1 | {files} changed files\n  FAIL  test\n    thread 'a::b' ({id}) panicked at src/a.rs:3:5:\n    left: 1 (one)\n")
        };
        assert_eq!(without_ids(&report(1, 77)), without_ids(&report(2, 1234)));
        let other = report(1, 77).replace("left: 1", "left: 2");
        assert_ne!(without_ids(&report(1, 77)), without_ids(&other));
    }

    #[test]
    fn a_long_report_is_cut() {
        let long = format!("left: \u{e9}{}", "x".repeat(5000));
        let text = shortened([long.as_str(), "right"].into_iter());
        assert!(text.len() < 500 && text.ends_with("(cut)\nright\n"));
        assert!(shortened(std::iter::repeat("a line of the report").take(9000)).len() < 17_000);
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
