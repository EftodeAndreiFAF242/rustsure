use std::collections::BTreeMap;
use std::io::{self, Read, Write};

use anyhow::{Context, anyhow};
use clap::Parser;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    by: String,
    #[arg(long)]
    sum: String,
    #[arg(default_value = "-")]
    file: std::path::PathBuf,
}

fn main() -> std::process::ExitCode {
    match run(&Args::parse()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("totals: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> anyhow::Result<()> {
    let input: Box<dyn Read> = if args.file.as_os_str() == "-" {
        Box::new(io::stdin().lock())
    } else {
        Box::new(std::fs::File::open(&args.file).with_context(|| args.file.display().to_string())?)
    };
    let mut reader = csv::Reader::from_reader(input);
    let headers = reader.headers()?.clone();
    let find = |name: &str| headers.iter().position(|h| h == name).ok_or_else(|| anyhow!("no column `{name}`"));
    let (by, sum) = (find(&args.by)?, find(&args.sum)?);
    let mut totals = BTreeMap::<String, i128>::new();
    for row in reader.records() {
        let row = row?;
        let text = &row[sum];
        let cents = cents(text).ok_or_else(|| {
            anyhow!("line {}: `{text}` is not an amount", row.position().map_or(0, csv::Position::line))
        })?;
        *totals.entry(row[by].to_string()).or_default() += cents;
    }
    let mut out = csv::Writer::from_writer(io::stdout().lock());
    for (group, total) in totals {
        let sign = if total < 0 { "-" } else { "" };
        let n = total.unsigned_abs();
        out.write_record([group, format!("{sign}{}.{:02}", n / 100, n % 100)])?;
    }
    out.flush()?;
    Ok(())
}

fn cents(text: &str) -> Option<i128> {
    let text = text.trim();
    let (sign, digits) = text.strip_prefix('-').map_or((1, text), |t| (-1, t));
    let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(whole) || !all_digits(part) || part.len() > 2 {
        return None;
    }
    let part = part.parse::<i128>().ok()? * if part.len() == 1 { 10 } else { 1 };
    Some(sign * (whole.parse::<i128>().ok()?.checked_mul(100)? + part))
}
