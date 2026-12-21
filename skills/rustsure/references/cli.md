# Command-line apps

Default stack: `clap` 4 with derive, `anyhow` in `main`, `thiserror` in the library, `assert_cmd` for tests. The starter in `assets/cli-app/` shows all of it.

## Most often wrong

- **A closed pipe** (`tool | head`): `println!` panics. Use `writeln!` and treat `BrokenPipe` as a normal end.
- **Half a result.** On an error, the exit code is not 0, the message goes to stderr, and stdout does not look like a complete answer.
- **Lost output.** `BufWriter` hides errors when it is dropped. Call `flush()?`.
- **Money and other exact amounts in `f64`.** Add integers, with `checked_add`.
- **Line numbers in messages** are wrong as soon as a quoted field spans lines. Ask the parser for the position.

## What users and scripts expect

- Results go to stdout, everything else to stderr. `tool | jq` must work.
- Exit code 0 only for success. Return `ExitCode` from `main`; `process::exit` skips destructors, so buffers and temporary files are left behind.
- An error says what was attempted, on what, and why it failed: `error: could not open data.csv: No such file`. Print with `{error:#}` to get the whole chain on one line.
- `-` means stdin or stdout. Read line by line, so that large input works.
- A closed pipe (`tool | head`) is not an error. Handle `ErrorKind::BrokenPipe`. `println!` panics there; `writeln!` returns it.
- Colour only when stdout is a terminal (`std::io::IsTerminal`) and `NO_COLOR` is not set.
- Ask before you destroy something, and offer `--yes` and `--dry-run`. Without a terminal, fail instead of waiting for an answer.

## Arguments

```rust
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Resize images
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// Print more; repeat for even more
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Convert one or more files
    Convert {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long, value_enum, default_value_t = Format::Png)]
        format: Format,
        /// 1 to 100
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100))]
        quality: Option<u8>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, ValueEnum)]
enum Format { Png, Webp }

let args = Args::try_parse_from(["img", "convert", "a.png", "--format", "webp"]).unwrap();
let Command::Convert { format, .. } = args.command;
assert_eq!(format, Format::Webp);
assert!(Args::try_parse_from(["img", "convert", "a.png", "--quality", "0"]).is_err());

// Finds clashing flags and wrong defaults. Keep this one as a test.
use clap::CommandFactory;
Args::command().debug_assert();
```

Let `clap` check ranges, choices and conflicts (`conflicts_with`, `requires`). Paths are `PathBuf`, never `String`: file names need not be UTF-8.

## Output

- Many lines: one `BufWriter::new(io::stdout().lock())`, then `flush()?` at the end.
- Offer `--json` for scripts and treat its fields as a public API.
- Progress bars (`indicatif`) go to stderr.

## Files

- To replace a file, write a temporary one in the same folder, then rename (`tempfile::NamedTempFile::persist`). A crash then leaves the old file whole.
- Config order: flag, environment variable, config file, default. Use `#[serde(deny_unknown_fields)]`, so typing errors in the file are reported.
- User folders come from the `directories` crate, not from `$HOME`.

## Speed and size

- Start-up time matters most. No async runtime unless the tool talks to many hosts.
- Work on many files: `rayon`. Walking folders: the `ignore` crate, which respects `.gitignore`.
- Small binary: `lto = true`, `codegen-units = 1`, `strip = true` in the release profile.

## Tests

Run the real binary with `assert_cmd` and check stdout, stderr and exit code separately. Cover: normal use, stdin, missing file, wrong flag, empty input. Use `tempfile::tempdir()` for files. Snapshot long output with `insta`.
