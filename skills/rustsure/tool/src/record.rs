//! Finds out what the original program really does, before a port begins.
//!
//! A model that writes tests for its own port repeats its own mistakes in them. So
//! it first writes a script that calls the original. This program runs the script,
//! and what the original answered goes into every later prompt.

use crate::best;
use crate::drive::{ask, program, wait, Plan};
use crate::effects;
use crate::git;
use crate::golden::{self, Case, Tests};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

/// Longer than this does not fit well into the context of a small model.
const MOST_BYTES: usize = 12_000;

struct Language {
    name: &'static str,
    /// The ends of the names of its files.
    files: &'static [&'static str],
    script: &'static str,
    /// The first one that works is used.
    programs: &'static [&'static str],
    options: &'static [&'static str],
    /// A program that is too old, or only a link to a shop, does not get through this.
    trial: &'static [&'static str],
    needs: &'static str,
    /// What the script starts with, so that the agent only adds the calls.
    template: &'static str,
    /// Does the real work. The agent only imports it.
    recorder: (&'static str, &'static str),
}

const LANGUAGES: [Language; 2] = [
    Language {
        name: "Python",
        files: &["py", "pyw"],
        script: "target/rustsure/original.py",
        // The environment of the project has the packages that the original imports.
        programs: if cfg!(windows) {
            &[
                ".venv/Scripts/python.exe",
                "venv/Scripts/python.exe",
                "python",
                "py",
                "python3",
            ]
        } else {
            &[".venv/bin/python", "venv/bin/python", "python3", "python"]
        },
        options: &[],
        // The recorder uses it to stop the original before it changes something.
        trial: &["-c", "import sys; sys.addaudithook"],
        needs: "`python`, version 3.8 or newer",
        template: include_str!("original/original.py"),
        recorder: ("recorder.py", include_str!("original/recorder.py")),
    },
    Language {
        name: "TypeScript",
        files: &["ts", "mts", "cts", "js", "mjs", "cjs"],
        script: "target/rustsure/original.ts",
        programs: &["node"],
        // Node 22 needs it, and newer versions accept it.
        options: &["--experimental-strip-types", "--no-warnings"],
        // Without it, an older Node leaves out an `enum`, and finds only `./price.ts`, not `./price`.
        trial: &["-e", "require('module').registerHooks.name"],
        needs: "`node`, version 22.15, 23.5 or newer",
        template: include_str!("original/original.ts"),
        recorder: ("recorder.ts", include_str!("original/recorder.ts")),
    },
];

/// What the original program answered. Empty if this is not a port.
#[derive(Default)]
pub struct Original {
    /// One line per call, for people and models.
    lines: Vec<String>,
    /// The same, for the test writer.
    cases: Vec<Case>,
    tests: Option<Tests>,
}

/// Lets the agent call the original program, and keeps the answers.
pub fn original(root: &Path, plan: &Plan, languages: &[&str]) -> Result<Original, String> {
    let nothing = Ok(Original::default());
    if !is_port(plan.task) || plan.original == Some(false) {
        return nothing;
    }
    let there = LANGUAGES
        .iter()
        .filter(|l| languages.contains(&l.name) || l.is_in(root));
    let there: Vec<&Language> = there.collect();
    // With two languages in the project, the task says which one is meant.
    let named = there.iter().find(|l| l.is_named_in(plan.task));
    let Some(language) = named.or(there.first()) else {
        return nothing;
    };
    if let (None, Some(sign)) = (plan.original, effects::sign(root)) {
        println!("\nnote: {sign}. It may change something outside of itself, so the original program is not run.");
        println!("      If it can do no harm here, start again with `--original yes`: the port will be more exact.");
        return nothing;
    }
    prepare(root, language, true)?;
    let mut prompt = prompt(plan.task, language);
    for attempt in 1..=3 {
        println!("\n=== rustsure drive: ask the original program, attempt {attempt} of 3");
        ask(root, plan, &prompt)?;
        let text = match answers(root, language, plan.original) {
            Ok(text) => text.and_then(|text| usable(&text).map(|()| text)),
            Err(problem) => {
                println!("note: {problem}");
                println!("      So the answers of the original program are not known.");
                return nothing;
            }
        };
        match text {
            Ok(text) => {
                let original = Original::read(root, &text);
                println!("{} answers of the original program", original.lines.len());
                return Ok(original);
            }
            Err(problem) => {
                println!("{problem}");
                prompt += &format!(
                    "\nYou wrote it already, but it does not work yet. Fix it:\n{problem}\n"
                );
            }
        }
    }
    println!("note: going on without the answers of the original program");
    nothing
}

/// `rustsure original`: the same for a person or a strong agent, one step per call.
pub fn step_by_step(root: &Path, allowed: Option<bool>) -> Result<ExitCode, String> {
    if allowed == Some(false) {
        return Err("`--original no` says that the original program must not run, and this command only runs it".into());
    }
    let languages: Vec<&Language> = LANGUAGES.iter().filter(|l| l.is_in(root)).collect();
    if languages.is_empty() {
        return Err(
            "there is no Python, TypeScript or JavaScript code in this project. \
                    Copy the original program into it, for example into the folder `legacy`"
                .into(),
        );
    }
    if let (None, Some(sign)) = (allowed, effects::sign(root)) {
        return Err(harmful(&sign));
    }
    // With two languages, the script that somebody has written says which one is meant.
    let Some(language) = languages.iter().rev().find(|l| l.has_script(root)) else {
        for language in &languages {
            prepare(root, language, true)?;
            println!("wrote {}\n\n{}", language.script, language.template);
        }
        if languages.len() > 1 {
            println!(
                "There is code in two languages here. Use the script for the one that you port."
            );
        }
        println!("Add the import and the calls there, then run `rustsure original` again.");
        return Ok(ExitCode::SUCCESS);
    };
    prepare(root, language, false)?;
    let text = answers(root, language, allowed)?;
    // One good call is enough here: whoever writes the script knows what is in it.
    let text = text.and_then(|text| {
        let good = text
            .lines()
            .any(|line| is_answer(line) && !line.contains(" => error "));
        if good {
            Ok(text)
        } else {
            usable(&text).map(|()| text)
        }
    });
    let text = match text {
        Ok(text) => text,
        Err(problem) => {
            println!("{} does not work yet:\n{problem}", language.script);
            return Ok(ExitCode::from(1));
        }
    };
    let mut original = Original::read(root, &text);
    println!("{}", original.list(|_| true));
    for line in text
        .lines()
        .filter(|line| line.starts_with("# ") && *line != "# similar input")
    {
        println!("note: {}", &line[2..]);
    }
    if let Some(word) = effects::clock(root) {
        println!(
            "note: {word}. If an answer depends on the day, its test fails tomorrow. \
             Take such a function out of the script, or give it the day as an argument."
        );
    }
    original.write_tests_for(root, true)?;
    if original.tests.is_some() {
        println!("`cargo test --test original_behaviour` compares the port with them.");
    }
    Ok(ExitCode::SUCCESS)
}

fn harmful(sign: &str) -> String {
    format!(
        "{sign}. It may change something outside of itself, and this would call it with unusual input. \
         If that can do no harm here, run it again with `--original yes`"
    )
}

impl Language {
    fn is_in(&self, root: &Path) -> bool {
        let mut found = false;
        git::walk(root, &mut |path| {
            let end = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            found |= self.files.contains(&end) && !path.to_string_lossy().ends_with(".d.ts");
        });
        found
    }

    fn is_named_in(&self, task: &str) -> bool {
        let word = |word: &str| self.files.contains(&word) || word.eq_ignore_ascii_case(self.name);
        task.split(|c: char| !c.is_alphanumeric()).any(word)
    }

    /// Has somebody added calls to the script?
    fn has_script(&self, root: &Path) -> bool {
        let text = std::fs::read_to_string(root.join(self.script)).unwrap_or_default();
        !text.trim().is_empty()
            && text.replace('\r', "").trim() != self.template.replace('\r', "").trim()
    }

    /// The program that can run the script, as a command without the script.
    fn command(&self, root: &Path) -> Result<Command, String> {
        for name in self.programs {
            // `.venv/bin/python` is a file of the project, `python` is on the path.
            let path = if name.contains('/') {
                root.join(name)
            } else {
                program(name)
            };
            let mut command = Command::new(&path);
            command.args(self.options).current_dir(root);
            let tried = Command::new(&path)
                .args(self.options)
                .args(self.trial)
                .current_dir(root)
                .output();
            if tried.is_ok_and(|out| out.status.success()) {
                return Ok(command);
            }
        }
        Err(format!(
            "to run the original, rustsure needs {}, and it is not here",
            self.needs
        ))
    }
}

/// Puts the script into the build folder. `fresh` starts again with an empty one.
fn prepare(root: &Path, language: &Language, fresh: bool) -> Result<(), String> {
    let folder = root.join("target/rustsure");
    let (recorder, code) = language.recorder;
    let script = root.join(language.script);
    let write = |path: PathBuf, text: &str| std::fs::write(path, text);
    best::build_folder(root)?;
    let mut done = std::fs::create_dir_all(&folder)
        .and_then(|()| write(folder.join(recorder), code))
        // The package.json of the original may say that its files are modules of the older kind.
        .and_then(|()| write(folder.join("package.json"), "{ \"type\": \"module\" }\n"));
    if fresh && language.has_script(root) {
        let old = script.with_extension(format!("old.{}", language.files[0]));
        println!("note: the script from before is now {}", old.display());
        done = done.and_then(|()| std::fs::rename(&script, old));
    }
    if fresh {
        done = done.and_then(|()| write(script, language.template));
    }
    done.map_err(|e| format!("{}: {e}", folder.display()))
}

impl Original {
    fn read(root: &Path, text: &str) -> Original {
        let written = std::fs::read_to_string(root.join("target/rustsure/original.jsonl"));
        let lines = text.lines().filter(|line| is_answer(line));
        Original {
            lines: lines.map(Into::into).collect(),
            cases: golden::read(&written.unwrap_or_default()),
            tests: None,
        }
    }

    /// Turns the answers into tests, as soon as the port has the functions.
    pub fn write_tests(&mut self, root: &Path) -> Result<(), String> {
        self.write_tests_for(root, false)
    }

    /// `person`: what was deleted from the tests stays deleted. An agent would delete what fails.
    fn write_tests_for(&mut self, root: &Path, person: bool) -> Result<(), String> {
        self.tests = None;
        if self.cases.is_empty() {
            return Ok(());
        }
        let tests = golden::write(root, &self.cases, person)?;
        let none = "No tests yet: the port has none of these functions. Write their signatures in the library \
                    (`todo!()` is enough as a body), then run this again.";
        if tests.calls > 0 {
            let file = tests.file.display();
            println!(
                "{} answers of the original program are now tests in {file}",
                tests.calls
            );
        } else if tests
            .notes
            .iter()
            .all(|note| note.ends_with(golden::NO_FUNCTION))
        {
            println!("{none}");
            return Ok(());
        }
        if !tests.notes.is_empty() {
            println!("NOT compared with the original:");
        }
        for note in &tests.notes {
            println!("  {note}");
        }
        self.tests = Some(tests).filter(|tests| tests.calls > 0);
        Ok(())
    }

    /// What the prompt says about it.
    pub fn facts(&self) -> String {
        if self.lines.is_empty() {
            return String::new();
        }
        let Some(tests) = &self.tests else {
            return format!(
                "\nThis is what the original program really answers. The Rust code must give the same results.\n\n{}\n\
                 Do not check this list in your head, and do not copy it into tests: rustsure turns it into tests by itself \
                 as soon as the functions are there.\n",
                self.list(|_| true)
            );
        };
        let file = tests.file.display();
        let mut text = format!(
            "\nrustsure has written {} real answers of the original program as tests into `{file}`. They are right. \
             The file is written again before every check, so do not edit it, change the code. \
             `cargo test --test original_behaviour` shows every call that differs.\n",
            tests.calls
        );
        if !tests.missing.is_empty() {
            let missing = |line: &str| {
                let name = line.split('(').next().unwrap_or("");
                tests.missing.contains(&golden::snake(name))
            };
            text += &format!(
                "It has no tests for the following calls, because the function is missing or its types do not fit. \
                 If the function is there, write these tests yourself, with exactly these results:\n\n{}\n",
                self.list(missing)
            );
        }
        text
    }

    fn list(&self, wanted: impl Fn(&str) -> bool) -> String {
        let mut kept = String::new();
        for line in self.lines.iter().filter(|line| wanted(line)) {
            if kept.len() + line.len() > MOST_BYTES {
                break;
            }
            kept += line;
            kept.push('\n');
        }
        kept
    }
}

fn is_port(task: &str) -> bool {
    const WORDS: [&str; 8] = [
        "port",
        "ports",
        "porting",
        "ported",
        "rewrite",
        "translate",
        "convert",
        "migrate",
    ];
    task.split(|c: char| !c.is_alphanumeric())
        .any(|word| WORDS.contains(&word.to_lowercase().as_str()))
}

fn prompt(task: &str, language: &Language) -> String {
    let Language {
        name,
        script,
        programs,
        options,
        ..
    } = language;
    let program = programs
        .iter()
        .find(|name| !name.contains('/'))
        .unwrap_or(&programs[0]);
    let recorder = format!("target/rustsure/{}", language.recorder.0);
    let command = [&[*program], *options, &[&recorder]].concat().join(" ");
    format!(
        "Later, this has to be done:\n\n{task}\n\n\
         Do not write any Rust yet. First find out what the original {name} code really does.\n\n\
         1. Read the original code.\n\
         2. Read the script `{script}`. Two things are missing: the import of the original code, \
         and the calls `show(name, function, arguments...)`. Add them at the end of the file, and keep its first line.\n\
         3. Run this in the project folder, it starts the script: `{command}`\n\
         You are in that folder already. Start the command alone, without `cd`, `&&` or `|` around it: \
         a longer line may not be allowed.\n\n\
         Call every function that will be ported 3 or 4 times, with different examples of real input. \
         The script then tries unusual input by itself: empty, negative, very large, with spaces, and so on. \
         Do not call anything that writes or deletes files, sends something or uses a database.\n\n\
         When the script prints its lines, you are finished.\n",
    )
}

/// Runs the script. The inner error is for the agent, the outer one for the person.
fn answers(
    root: &Path,
    language: &Language,
    allowed: Option<bool>,
) -> Result<Result<String, String>, String> {
    if !root.join(language.script).is_file() {
        return Ok(Err(format!("There is no file `{}`.", language.script)));
    }
    let folder = root.join("target/rustsure");
    let (out, err) = (folder.join("original.txt"), folder.join("errors.txt"));
    let file = |path: &Path| File::create(path).map_err(|e| format!("{}: {e}", path.display()));
    let mut child = language
        .command(root)?
        .arg(format!("target/rustsure/{}", language.recorder.0))
        .env("PYTHONUTF8", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        // The recorder stops the original before it changes something, unless this says yes.
        .env(
            "RUSTSURE_ORIGINAL",
            if allowed == Some(true) { "yes" } else { "no" },
        )
        .stdin(Stdio::null())
        .stdout(file(&out)?)
        .stderr(file(&err)?)
        .spawn()
        .map_err(|e| format!("could not start the original program: {e}"))?;
    let status = wait(&mut child, Duration::from_secs(60))?;
    let read = |path: &Path| {
        let bytes = std::fs::read(path).unwrap_or_default();
        String::from_utf8_lossy(&bytes).trim().to_string()
    };
    let (text, errors, running) = (read(&out), read(&err), read(&folder.join("running.txt")));
    Ok(match status {
        None => {
            println!("note: `{running}` did not end, so the calls after it are missing");
            println!("      `once(...)` in place of `show(...)` does not try similar input.");
            Ok(text)
        }
        Some(status) if status.code() == Some(REFUSED) => return Err(harmful(&running)),
        Some(status) if !status.success() && errors.is_empty() => Err(format!(
            "It ended with {status} and without a message. The last call was `{running}`."
        )),
        Some(status) if !status.success() => Err(last(&errors)),
        Some(_) => Ok(text),
    })
}

/// The exit code of the recorders when they have stopped the original.
const REFUSED: i32 = 77;

fn is_answer(line: &str) -> bool {
    line.contains(" => ") && !line.starts_with("# ")
}

fn usable(text: &str) -> Result<(), String> {
    // What follows was not written by the agent, and may fail with good reason.
    let (own, _) = text.split_once("\n# similar input").unwrap_or((text, ""));
    let lines: Vec<&str> = own.lines().filter(|line| is_answer(line)).collect();
    let failed = lines.iter().filter(|line| line.contains(" => error "));
    if lines.len() < 3 {
        return Err(format!(
            "Only {} calls came through. Call `show(name, function, arguments...)` directly, not inside a function, \
             and do not write a `show` of your own: it is there already.",
            lines.len()
        ));
    }
    if failed.clone().count() * 2 > lines.len() {
        let examples: Vec<&str> = failed.take(3).copied().collect();
        return Err(format!(
            "Most of the calls end in an error:\n{}\nGive the arguments one by one: `show(\"f\", f, 1, 2)` calls `f(1, 2)`.",
            examples.join("\n")
        ));
    }
    Ok(())
}

/// The end of an error message is where the cause is.
fn last(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(15)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_not_a_port() {
        assert!(is_port("Port `a.py` to Rust") && is_port("please rewrite it"));
        assert!(!is_port("Add a report about the support for exports"));
    }

    #[test]
    fn long_answers_are_cut_at_a_line() {
        let original = Original {
            lines: vec!["f(1) => 2".into(); 5000],
            ..Default::default()
        };
        let text = original.facts();
        assert!(text.len() < MOST_BYTES + 800 && text.contains("f(1) => 2\n\n"));
    }

    #[test]
    fn a_list_in_place_of_arguments_is_noticed() {
        let good = "f(1) => 2\nf(2) => 3\nf(3) => 4\nf('') => error TypeError: x\nf(5) => 6\n";
        assert_eq!(usable(good), Ok(()));
        let bad = "f([1]) => error TypeError: x\n".repeat(8);
        assert!(usable(&bad).is_err_and(|e| e.contains("one by one")));
        assert!(usable("f(1) => 2\n\n# similar input\nf(2) => 3\nf(3) => 4\nf(4) => 5").is_err());
    }

    #[test]
    fn the_cause_of_an_error_is_kept() {
        let text = "line\n".repeat(50) + "NameError: x";
        assert!(last(&text).ends_with("NameError: x") && last(&text).len() < 100);
    }
}
