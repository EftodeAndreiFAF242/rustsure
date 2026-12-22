//! Looks for signs that a program changes something outside of itself. Such an
//! original must not be called with unusual input: `delete_old(-1)` is no test.
//!
//! This reads single words, so it can be wrong. It is meant to be too careful.

use crate::git;
use std::path::Path;

const PYTHON_MODULES: &str = "shutil subprocess multiprocessing socket smtplib ftplib telnetlib imaplib \
    http urllib requests httpx aiohttp websockets paramiko fabric sqlite3 psycopg psycopg2 asyncpg pymysql \
    MySQLdb mysql sqlalchemy django peewee pymongo redis celery pika kafka boto3 botocore google azure stripe \
    twilio ctypes cffi winreg serial RPi pyautogui selenium playwright";
const PYTHON_CALLS: &str = "os.remove os.unlink os.rmdir os.removedirs os.rename os.renames os.replace os.system \
    os.popen os.startfile os.kill os.chmod os.chown os.mkdir os.makedirs os.truncate os.link os.symlink os.write \
    unlink rmdir write_text write_bytes touch mkdir eval exec __import__";
const SCRIPT_MODULES: &str = "fs child_process net tls http https http2 dgram cluster fs-extra graceful-fs rimraf del \
    execa shelljs zx axios got ky undici node-fetch superagent ws socket.io-client pg postgres mysql mysql2 sqlite \
    sqlite3 better-sqlite3 mongodb mongoose redis ioredis knex sequelize typeorm drizzle-orm nodemailer stripe twilio \
    amqplib kafkajs serialport puppeteer playwright";
const SCRIPT_CALLS: &str = "fetch XMLHttpRequest WebSocket eval Deno Bun";

/// The first file and word that look like an effect, for example "legacy/clean.py uses `os.remove`".
pub fn sign(root: &Path) -> Option<String> {
    let mut found = None;
    git::walk(root, &mut |path| {
        if found.is_some() {
            return;
        }
        let word = match path.extension().and_then(|e| e.to_str()) {
            Some("py") => std::fs::read_to_string(path).map(|text| text.lines().find_map(python)),
            Some("ts" | "tsx" | "js" | "mjs" | "cjs" | "mts" | "cts") => {
                std::fs::read_to_string(path).map(|text| text.lines().find_map(script))
            }
            _ => return,
        };
        let name = path.strip_prefix(root).unwrap_or(path).display();
        found = match word {
            Ok(word) => word.map(|word| format!("{name} uses `{word}`")),
            Err(_) => Some(format!("{name} could not be read")),
        };
    });
    found
}

fn python(line: &str) -> Option<String> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    if let Some(rest) = line.strip_prefix("import ") {
        let modules = rest
            .split(',')
            .filter_map(|part| part.split_whitespace().next());
        return modules
            .map(first_part)
            .find_map(|m| known(m, PYTHON_MODULES));
    }
    if let Some((module, names)) = line
        .strip_prefix("from ")
        .and_then(|l| l.split_once(" import "))
    {
        // `from os import remove` hides where `remove` comes from later.
        let from_os = names
            .split(|c: char| !is_word(c))
            .find_map(|name| known(&format!("{module}.{name}"), PYTHON_CALLS));
        return known(first_part(module), PYTHON_MODULES).or(from_os);
    }
    if line.contains("open(") {
        // The mode is a short text such as "w", "ab" or "r+".
        let writes = |text: &str| {
            text.len() <= 3 && (text.starts_with(['w', 'a', 'x']) || text.ends_with('+'))
        };
        if line.split(['"', '\'']).skip(1).step_by(2).any(writes) {
            return Some("open(...) for writing".into());
        }
    }
    calls(line, PYTHON_CALLS)
}

fn script(line: &str) -> Option<String> {
    let line = line.trim();
    if line.starts_with("//") || line.starts_with('*') {
        return None;
    }
    if ["import", "require(", " from "]
        .iter()
        .any(|word| line.contains(word))
    {
        let texts = line.split(['"', '\'', '`']).skip(1).step_by(2);
        let module = |text: &str| {
            let name = text.trim_start_matches("node:");
            let scoped = name.starts_with("@prisma/") || name.starts_with("@aws-sdk/");
            let first = name.split('/').next().unwrap_or(name);
            known(first, SCRIPT_MODULES).or(scoped.then(|| name.to_string()))
        };
        if let Some(found) = texts.into_iter().find_map(module) {
            return Some(found);
        }
    }
    calls(line, SCRIPT_CALLS)
}

/// A known name directly before `(` or `.`, for example `os.remove(` or `path.unlink(`.
fn calls(line: &str, names: &str) -> Option<String> {
    line.split(|c: char| !is_word(c) && c != '.')
        .find_map(|word| {
            let last = word.rsplit('.').next().unwrap_or(word);
            let called = line.contains(&format!("{word}("));
            let whole = known(word, names).or_else(|| known(first_part(word), names));
            whole.or(known(last, names)).filter(|_| called)
        })
}

fn known(name: &str, names: &str) -> Option<String> {
    names
        .split_whitespace()
        .find(|n| *n == name)
        .map(Into::into)
}

fn first_part(module: &str) -> &str {
    module.split('.').next().unwrap_or(module)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_python_that_changes_something() {
        for line in [
            "import os, shutil",
            "import urllib.request",
            "from requests import get",
            "from os import path, remove",
            "    os.remove(path)",
            "    Path(name).unlink()",
            "with open(name, 'w') as f:",
            "f = open(name, mode=\"a+\")",
            "eval(text)",
        ] {
            assert!(python(line).is_some(), "{line}");
        }
    }

    #[test]
    fn finds_scripts_that_change_something() {
        for line in [
            "import { rmSync } from \"node:fs\";",
            "import fs from 'fs/promises'",
            "const { exec } = require('child_process');",
            "import { PrismaClient } from \"@prisma/client\";",
            "const r = await fetch(url);",
            "await Deno.remove(path);",
        ] {
            assert!(script(line).is_some(), "{line}");
        }
    }

    #[test]
    fn plain_calculations_are_harmless() {
        for line in [
            "from collections import Counter",
            "import os.path",
            "from os import path",
            "# os.remove(path)",
            "text = open(\"access.log\").read()",
            "requests = [r for r in rows]",
            "value = ast.literal_eval(text)",
            "removed = names.remove(name)",
        ] {
            assert_eq!(python(line), None, "{line}");
        }
        for line in [
            "import { total } from \"./net-price.ts\";",
            "const match = /a+/.exec(text);",
            "// fetch(url)",
            "const fs = 3;",
        ] {
            assert_eq!(script(line), None, "{line}");
        }
    }
}
