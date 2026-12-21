use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::Parser;
use cli_app::count_words;

/// Count the words of a text file.
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// File to read; `-` reads standard input
    #[arg(default_value = "-")]
    file: PathBuf,

    /// Show only the N most frequent words
    #[arg(short = 'n', long, value_name = "N")]
    top: Option<usize>,
}

fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        // `cli-app file | head` closes our output early. That is not a failure.
        Err(error) if is_broken_pipe(&error) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> anyhow::Result<()> {
    let input: Box<dyn BufRead> = if args.file.as_os_str() == "-" {
        Box::new(io::stdin().lock())
    } else {
        let file = File::open(&args.file)
            .with_context(|| format!("could not open {}", args.file.display()))?;
        Box::new(BufReader::new(file))
    };
    let counts = count_words(input)?;

    // `println!` locks and flushes for every line; one buffered writer does it once.
    let mut out = BufWriter::new(io::stdout().lock());
    for (word, count) in counts.iter().take(args.top.unwrap_or(usize::MAX)) {
        writeln!(out, "{count}\t{word}")?;
    }
    out.flush()?;
    Ok(())
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}
