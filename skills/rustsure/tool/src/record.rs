//! Finds out what the original program really does, before a port begins.
//!
//! A model that writes tests for its own port repeats its own mistakes in them. So
//! it first writes a script that calls the original. This program runs the script,
//! and what the original answered goes into every later prompt.

use crate::drive::{ask, program, wait, Plan};
use crate::effects;
use crate::golden::{self, Case, Tests};
use crate::scan;
use std::fs::File;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

/// Longer than this does not fit well into the context of a small model.
const MOST_BYTES: usize = 12_000;

struct Language {
    name: &'static str,
    script: &'static str,
    /// The first one that starts is used.
    programs: &'static [&'static str],
    options: &'static [&'static str],
    /// What the script starts with, so that the agent only adds the calls.
    template: &'static str,
    /// Does the real work. The agent only imports it.
    recorder: (&'static str, &'static str),
}

const LANGUAGES: [Language; 2] = [
    Language {
        name: "Python",
        script: "target/rustsure/original.py",
        programs: if cfg!(windows) {
            &["python", "py"]
        } else {
            &["python3", "python"]
        },
        options: &[],
        template: include_str!("original/original.py"),
        recorder: ("recorder.py", include_str!("original/recorder.py")),
    },
    Language {
        name: "TypeScript",
        script: "target/rustsure/original.ts",
        programs: &["node"],
        // Node 22.6 needs it, and newer versions accept it.
        options: &["--experimental-strip-types", "--no-warnings"],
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
    let Some(language) = LANGUAGES.iter().find(|l| languages.contains(&l.name)) else {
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
        match answers(root, language) {
            Ok(Ok(text)) => {
                let original = Original::read(root, &text);
                println!("{} answers of the original program", original.lines.len());
                return Ok(original);
            }
            Err(missing) => {
                println!("note: {missing}, so its answers are not known");
                return nothing;
            }
            Ok(Err(problem)) => {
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
    let (_, languages) = scan::for_prompt(root)?;
    let Some(language) = LANGUAGES.iter().find(|l| languages.contains(&l.name)) else {
        return Err("there is no Python or TypeScript code in this project".into());
    };
    if let (None, Some(sign)) = (allowed, effects::sign(root)) {
        return Err(format!(
            "{sign}. It may change something outside of itself, and this would call it with unusual input. \
             If that can do no harm here, run it again with `--original yes`"
        ));
    }
    let new = !root.join(language.script).is_file();
    prepare(root, language, new)?;
    if new {
        println!("wrote {}\n\n{}", language.script, language.template);
        println!("Add the import and the calls there, then run `rustsure original` again.");
        return Ok(ExitCode::SUCCESS);
    }
    let text = match answers(root, language)? {
        Ok(text) => text,
        Err(problem) => {
            println!("{} does not work yet:\n{problem}", language.script);
            return Ok(ExitCode::from(1));
        }
    };
    let mut original = Original::read(root, &text);
    println!("{}", original.list(|_| true));
    original.write_tests(root)?;
    match &original.tests {
        None => println!(
            "No tests yet: the port has none of these functions. Write their signatures in the library \
             (`todo!()` is enough as a body), then run this again."
        ),
        Some(_) => println!("`cargo test --test original_behaviour` compares the port with them."),
    }
    Ok(ExitCode::SUCCESS)
}

/// Puts the script into the build folder. `fresh` starts again with an empty one.
fn prepare(root: &Path, language: &Language, fresh: bool) -> Result<(), String> {
    let folder = root.join("target/rustsure");
    let (recorder, code) = language.recorder;
    let mut done =
        std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(folder.join(recorder), code));
    if fresh {
        done = done.and_then(|()| std::fs::write(root.join(language.script), language.template));
    }
    done.map_err(|e| format!("{}: {e}", folder.display()))
}

impl Original {
    fn read(root: &Path, text: &str) -> Original {
        let written = std::fs::read_to_string(root.join("target/rustsure/original.jsonl"));
        let lines = text.lines().filter(|line| line.contains(" => "));
        Original {
            lines: lines.map(Into::into).collect(),
            cases: golden::read(&written.unwrap_or_default()),
            tests: None,
        }
    }

    /// Turns the answers into tests, as soon as the port has the functions.
    pub fn write_tests(&mut self, root: &Path) -> Result<(), String> {
        if self.cases.is_empty() {
            return Ok(());
        }
        self.tests = golden::write(root, &self.cases)?;
        if let Some(tests) = &self.tests {
            let file = tests.file.display();
            println!(
                "{} answers of the original program are now tests in {file}",
                tests.calls
            );
            if !tests.missing.is_empty() {
                println!(
                    "NOT compared with the original: {}. The function is missing, or its types do not fit the calls.",
                    tests.missing.join(", ")
                );
            }
        }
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
    let command = [&[programs[0]], *options, &[*script]].concat().join(" ");
    format!(
        "Later, this has to be done:\n\n{task}\n\n\
         Do not write any Rust yet. First find out what the original {name} code really does.\n\n\
         1. Read the original code.\n\
         2. Read the script `{script}`. Two things are missing: the import of the original code, \
         and the calls `show(name, function, arguments...)`. Add them at the end of the file, and keep its first line.\n\
         3. Run it in the project folder: `{command}`\n\n\
         Call every function that will be ported 3 or 4 times, with different examples of real input. \
         The script then tries unusual input by itself: empty, negative, very large, with spaces, and so on. \
         Do not call anything that writes or deletes files, sends something or uses a database.\n\n\
         When the script prints its lines, you are finished.\n",
    )
}

/// Runs the script. The inner error is for the agent, the outer one for the person.
fn answers(root: &Path, language: &Language) -> Result<Result<String, String>, String> {
    if !root.join(language.script).is_file() {
        return Ok(Err(format!("There is no file `{}`.", language.script)));
    }
    let folder = root.join("target/rustsure");
    let (out, err) = (folder.join("original.txt"), folder.join("errors.txt"));
    let file = |path: &Path| File::create(path).map_err(|e| format!("{}: {e}", path.display()));
    for name in language.programs {
        let started = Command::new(program(name))
            .args(language.options)
            .arg(format!("target/rustsure/{}", language.recorder.0))
            .current_dir(root)
            .env("PYTHONUTF8", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::null())
            .stdout(file(&out)?)
            .stderr(file(&err)?)
            .spawn();
        let Ok(mut child) = started else { continue };
        let status = wait(&mut child, Duration::from_secs(60))?;
        let read = |path: &Path| {
            let bytes = std::fs::read(path).unwrap_or_default();
            String::from_utf8_lossy(&bytes).trim().to_string()
        };
        let (text, errors) = (read(&out), read(&err));
        return Ok(match status {
            None if usable(&text).is_err() => Err("It did not end within 60 seconds.".into()),
            None => Ok(text), // one of the similar inputs may never end
            Some(status) if !status.success() => Err(last(&errors)),
            _ => usable(&text).map(|()| text),
        });
    }
    Err(format!(
        "the original is {} code, but `{}` is not installed",
        language.name, language.programs[0]
    ))
}

fn usable(text: &str) -> Result<(), String> {
    // What follows was not written by the agent, and may fail with good reason.
    let (own, _) = text.split_once("\n# similar input").unwrap_or((text, ""));
    let lines: Vec<&str> = own.lines().filter(|line| line.contains(" => ")).collect();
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
