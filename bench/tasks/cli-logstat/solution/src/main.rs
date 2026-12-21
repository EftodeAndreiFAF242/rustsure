use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, ValueEnum};

#[derive(Parser)]
struct Args {
    #[arg(long, value_enum)]
    level: Option<Level>,
    #[arg(long)]
    top: Option<usize>,
    file: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ValueEnum)]
#[value(rename_all = "UPPER")]
enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

fn parse(line: &[u8]) -> Option<(Level, &str)> {
    let mut parts = line.splitn(4, |b| *b == b' ');
    let time = std::str::from_utf8(parts.next()?).ok()?;
    let level = match parts.next()? {
        b"DEBUG" => Level::Debug,
        b"INFO" => Level::Info,
        b"WARN" => Level::Warn,
        b"ERROR" => Level::Error,
        _ => return None,
    };
    let service = std::str::from_utf8(parts.next()?).ok()?;
    parts.next()?;
    (!time.is_empty() && !service.is_empty()).then_some((level, service))
}

fn main() -> ExitCode {
    let args = Args::parse();
    let file = args.file.as_deref().filter(|f| *f != Path::new("-"));
    let name = file.map_or("standard input".into(), |f| f.display().to_string());
    let input: io::Result<Box<dyn BufRead>> = match file {
        Some(path) => File::open(path).map(|f| Box::new(BufReader::new(f)) as Box<dyn BufRead>),
        None => Ok(Box::new(io::stdin().lock())),
    };
    let (mut rows, bad) = match input.and_then(|i| count(i, args.level)) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("logstat: {name}: {error}");
            return ExitCode::FAILURE;
        }
    };
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(args.top.unwrap_or(usize::MAX));
    if let Err(error) = print(&rows) {
        if error.kind() == io::ErrorKind::BrokenPipe {
            return ExitCode::SUCCESS;
        }
        eprintln!("logstat: {error}");
        return ExitCode::FAILURE;
    }
    if bad > 0 {
        eprintln!("logstat: skipped {bad} malformed line{}", if bad == 1 { "" } else { "s" });
    }
    ExitCode::SUCCESS
}

fn count(mut input: impl BufRead, min: Option<Level>) -> io::Result<(Vec<(String, u64)>, u64)> {
    let (mut counts, mut bad, mut line) = (HashMap::<String, u64>::new(), 0, Vec::new());
    while input.read_until(b'\n', &mut line)? > 0 {
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        if !text.is_empty() {
            match parse(text) {
                None => bad += 1,
                Some((level, _)) if min.is_some_and(|m| level < m) => {}
                Some((_, service)) => match counts.get_mut(service) {
                    Some(n) => *n += 1,
                    None => {
                        counts.insert(service.to_owned(), 1);
                    }
                },
            }
        }
        line.clear();
    }
    Ok((counts.into_iter().collect(), bad))
}

fn print(rows: &[(String, u64)]) -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    for (service, n) in rows {
        writeln!(out, "{n}\t{service}")?;
    }
    out.flush()
}
