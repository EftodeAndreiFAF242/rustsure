#![forbid(unsafe_code)]

mod api;
mod audit;
mod best;
mod check;
mod drive;
mod effects;
mod format;
mod git;
mod github;
mod golden;
mod init;
mod json;
mod lex;
mod project;
mod record;
mod runner;
mod scan;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

const HELP: &str = "\
rustsure: look up real APIs, run the checks, catch the shortcuts

  rustsure scan                     what this project is, and which guide to read
  rustsure api <crate> [name]       public items of the crate version in use
  rustsure check [options]          fmt + clippy + audit + tests, in one digest
  rustsure audit [options]          only the shortcut audit (instant)
  rustsure init                     write the steps into AGENTS.md, for models that do not open skills
  rustsure original                 for a port: turn the real answers of the Python, JavaScript
                                    or TypeScript program into Rust tests
  rustsure drive <task> -- <agent>  lead any agent through write, check, fix, test, review
                                    (<task> is text or a file; <agent> is its command,
                                    which gets the prompt on stdin or in place of {})

options
  --base <ref>          judge everything since <ref>, not only uncommitted work
  --fast                compile, lint and audit; no fmt, no tests
  --fix                 first apply the corrections that Clippy is sure of, on changed lines
  --timeout <seconds>   stop when the tests print nothing for this long (default 65)
  --allow-no-tests      accept a project where no test runs
  --allow-fewer-tests   accept that tests were removed on purpose
  --github              also mark the lines of the pull request, in GitHub Actions
  --dir <path>          run in another folder
  --rounds <n>          drive: at most this many rounds of work (default 8). A round in
                        which nothing changes does not count
  --minutes <n>         drive: stop a round after this time (default 30)
  --original <yes|no>   original, drive: may the original program be run? Without this,
                        only if it seems to change nothing outside of itself
  -- <cargo args>       pass the rest to cargo, for example: -- --all-features

exit code: 0 pass, 1 fail, 2 unproven (no test ran), 3 could not run";

fn main() -> ExitCode {
    // `cargo run` describes this tool in the environment. Do not hand that on to
    // the cargo processes that build the user's project.
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if name.starts_with("CARGO_PKG_") || name.starts_with("CARGO_MANIFEST_") {
            std::env::remove_var(&key);
        }
    }
    // CI often asks cargo for colours. Here its text is read, and shown without them.
    if std::env::var_os("CARGO_TERM_COLOR").is_some() {
        std::env::set_var("CARGO_TERM_COLOR", "never");
    }
    quiet_when_nobody_reads();
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match dispatch(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("rustsure: {message}");
            ExitCode::from(3)
        }
    }
}

/// `rustsure check | head -1` closes the output early. That is no crash of this program,
/// but it is no verdict either, so the exit code is never 0.
fn quiet_when_nobody_reads() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let text = panic.payload().downcast_ref::<String>();
        if text.is_some_and(|text| text.starts_with("failed printing to std")) {
            std::process::exit(3);
        }
        usual(panic);
    }));
}

struct Args {
    words: Vec<String>,
    dir: PathBuf,
    rounds: u32,
    minutes: u32,
    original: Option<bool>,
    options: check::Options,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args {
        words: Vec::new(),
        dir: PathBuf::from("."),
        rounds: 8,
        minutes: 30,
        original: None,
        options: check::Options {
            base: None,
            fast: false,
            fix: false,
            allow_no_tests: false,
            allow_fewer_tests: false,
            github: false,
            // Just after cargo has named the tests that run for over 60 s.
            timeout: Duration::from_secs(65),
            cargo_args: Vec::new(),
        },
    };
    let args = with_values_apart(args);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--base" => out.options.base = Some(value()?),
            "--dir" => out.dir = value()?.into(),
            "--timeout" => {
                out.options.timeout = Duration::from_secs(at_least_1(arg, &value()?)?.into());
            }
            "--rounds" => out.rounds = at_least_1(arg, &value()?)?,
            "--minutes" => out.minutes = at_least_1(arg, &value()?)?,
            "--original" => {
                out.original = match value()?.as_str() {
                    "yes" => Some(true),
                    "no" => Some(false),
                    other => return Err(format!("{arg} wants yes or no, not `{other}`")),
                }
            }
            "--fast" => out.options.fast = true,
            "--fix" => out.options.fix = true,
            "--allow-no-tests" => out.options.allow_no_tests = true,
            "--allow-fewer-tests" => out.options.allow_fewer_tests = true,
            "--github" => out.options.github = true,
            "--" => {
                out.options.cargo_args = rest.cloned().collect();
                break;
            }
            "-h" | "--help" => out.words = vec!["help".into()],
            "-V" | "--version" => out.words = vec!["version".into()],
            flag if flag.starts_with('-') => {
                return Err(format!(
                    "unknown option `{flag}`. If it is one for cargo, put it after `--`: rustsure check -- {flag}\n\n{HELP}"
                ))
            }
            word => out.words.push(word.into()),
        }
    }
    Ok(out)
}

/// `--base=main` means the same as `--base main`. What comes after `--` is for others.
fn with_values_apart(args: &[String]) -> Vec<String> {
    let own = args.iter().take_while(|arg| *arg != "--").count();
    let mut out = Vec::new();
    for arg in &args[..own] {
        match arg
            .split_once('=')
            .filter(|(name, _)| name.starts_with("--"))
        {
            Some((name, value)) => out.extend([name.to_string(), value.to_string()]),
            None => out.push(arg.clone()),
        }
    }
    out.extend_from_slice(&args[own..]);
    out
}

fn at_least_1(option: &str, text: &str) -> Result<u32, String> {
    match text.parse() {
        Ok(0) => Err(format!("{option} wants at least 1")),
        Ok(number) => Ok(number),
        Err(_) => Err(format!("{option} wants a whole number, not `{text}`")),
    }
}

fn dispatch(args: &[String]) -> Result<ExitCode, String> {
    let args = parse(args)?;
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    match words[..] {
        [] | ["help", ..] => println!("{HELP}"),
        ["version"] => println!("rustsure {}", env!("CARGO_PKG_VERSION")),
        ["check"] => match project::root(&args.dir) {
            Ok(root) => return check::run(&root, &args.options),
            // Whoever broke Cargo.toml has to repair it. That is a fail, unlike a project
            // that is not there: a hook sends the agent back for the first one only.
            Err(why) if why.contains("Cargo.toml") && !why.starts_with("no Cargo.toml") => {
                println!("  FAIL  build   cargo cannot read this project\n{why}\nverdict: FAIL");
                return Ok(ExitCode::FAILURE);
            }
            Err(why) => return Err(why),
        },
        ["audit"] => {
            let root = project::root_without_cargo(&args.dir)?;
            return check::only_audit(&root, &args.options);
        }
        ["api", krate] => api::run(&project::root(&args.dir)?, krate, None)?,
        ["api", krate, name] => api::run(&project::root(&args.dir)?, krate, Some(name))?,
        ["drive", ref task @ ..] => {
            let task = task.join(" ");
            let task = match std::fs::read_to_string(&task) {
                Ok(text) => text,
                Err(_) => task, // not a file, so it is the task itself
            };
            let plan = drive::Plan {
                task: &task,
                agent: &args.options.cargo_args,
                rounds: args.rounds,
                limit: Duration::from_secs(u64::from(args.minutes) * 60),
                original: args.original,
            };
            return drive::run(&project::root(&args.dir)?, &plan, &args.options);
        }
        ["original"] => return record::step_by_step(&project::root(&args.dir)?, args.original),
        ["init"] => init::run(&project::root(&args.dir)?)?,
        ["scan"] => scan::run(&project::root(&args.dir)?)?,
        _ => return Err(format!("unknown command `{}`\n\n{HELP}", words.join(" "))),
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(String::from).collect()
    }

    #[test]
    fn options_can_come_in_any_order() {
        let a = parse(&words(
            "--base main check --timeout 5 -- --all-features -p x",
        ))
        .unwrap();
        assert_eq!(a.words, ["check"]);
        assert_eq!(a.options.base.as_deref(), Some("main"));
        assert_eq!(a.options.timeout.as_secs(), 5);
        assert_eq!(a.options.cargo_args, ["--all-features", "-p", "x"]);
    }

    #[test]
    fn wrong_options_are_errors() {
        assert!(parse(&words("check --bse main")).is_err());
        assert!(parse(&words("check --base")).is_err());
        assert!(parse(&words("check --timeout soon")).is_err());
        assert!(parse(&words("check --timeout 0")).is_err());
        assert!(parse(&words("check --fast=yes")).is_ok_and(|a| a.words != ["check"]));
    }

    #[test]
    fn a_value_can_follow_an_equals_sign() {
        let a = parse(&words("check --base=a=b --timeout=5 -- --features=x")).unwrap();
        assert_eq!(a.options.base.as_deref(), Some("a=b"));
        assert_eq!(a.options.timeout.as_secs(), 5);
        assert_eq!(a.options.cargo_args, ["--features=x"]);
    }
}
