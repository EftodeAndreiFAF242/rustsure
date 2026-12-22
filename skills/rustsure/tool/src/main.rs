#![forbid(unsafe_code)]

mod api;
mod audit;
mod check;
mod git;
mod init;
mod json;
mod lex;
mod scan;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const HELP: &str = "\
rustsure: look up real APIs, run the checks, catch the shortcuts

  rustsure scan                     what this project is, and which guide to read
  rustsure api <crate> [name]       public items of the crate version in use
  rustsure check [options]          fmt + clippy + audit + tests, in one digest
  rustsure audit [options]          only the shortcut audit (instant)
  rustsure init                     write the steps into AGENTS.md, for models that do not open skills

options
  --base <ref>          judge everything since <ref>, not only uncommitted work
  --fast                compile, lint and audit; no fmt, no tests
  --timeout <seconds>   stop when the tests print nothing for this long (default 65)
  --allow-no-tests      accept a project where no test runs
  --allow-fewer-tests   accept that tests were removed on purpose
  --dir <path>          run in another folder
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

struct Args {
    words: Vec<String>,
    dir: PathBuf,
    options: check::Options,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args {
        words: Vec::new(),
        dir: PathBuf::from("."),
        options: check::Options {
            base: None,
            fast: false,
            allow_no_tests: false,
            allow_fewer_tests: false,
            // Just after cargo has named the tests that run for over 60 s.
            timeout: Duration::from_secs(65),
            cargo_args: Vec::new(),
        },
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--base" => out.options.base = Some(value()?),
            "--dir" => out.dir = value()?.into(),
            "--timeout" => {
                let seconds = value()?;
                out.options.timeout = seconds
                    .parse()
                    .map(Duration::from_secs)
                    .map_err(|_| format!("--timeout wants seconds, not `{seconds}`"))?;
            }
            "--fast" => out.options.fast = true,
            "--allow-no-tests" => out.options.allow_no_tests = true,
            "--allow-fewer-tests" => out.options.allow_fewer_tests = true,
            "--" => {
                out.options.cargo_args = rest.cloned().collect();
                break;
            }
            "-h" | "--help" => out.words = vec!["help".into()],
            "-V" | "--version" => out.words = vec!["version".into()],
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option `{flag}`\n\n{HELP}"))
            }
            word => out.words.push(word.into()),
        }
    }
    Ok(out)
}

fn dispatch(args: &[String]) -> Result<ExitCode, String> {
    let args = parse(args)?;
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    match words[..] {
        [] | ["help", ..] => println!("{HELP}"),
        ["version"] => println!("rustsure {}", env!("CARGO_PKG_VERSION")),
        ["check"] => return check::run(&workspace(&args.dir)?, &args.options),
        ["audit"] => {
            let root = workspace(&args.dir)?;
            let diff = git::diff(&root, args.options.base.as_deref())?;
            println!(
                "{} changed file(s) compared with {}",
                diff.changes.len(),
                diff.base
            );
            let mut findings = audit::run(&root, &diff);
            if args.options.allow_fewer_tests {
                findings.retain(|f| f.rule != "weaker-tests");
            }
            if !check::print_audit(&findings) {
                return Ok(ExitCode::from(1));
            }
        }
        ["api", krate] => api::run(&workspace(&args.dir)?, krate, None)?,
        ["api", krate, name] => api::run(&workspace(&args.dir)?, krate, Some(name))?,
        ["init"] => init::run(&workspace(&args.dir)?)?,
        ["scan"] => scan::run(&workspace(&args.dir)?)?,
        _ => return Err(format!("unknown command `{}`\n\n{HELP}", words.join(" "))),
    }
    Ok(ExitCode::SUCCESS)
}

/// The compiler reports paths from the workspace root, so work from there.
fn workspace(dir: &Path) -> Result<PathBuf, String> {
    let meta = api::metadata(dir, &["--no-deps"])?;
    Ok(PathBuf::from(meta.get("workspace_root").str()))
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
    }
}
