//! Looks for signs that a program changes something outside of itself. Such an
//! original must not be called with unusual input: `delete_old(-1)` is no test.
//!
//! This reads single words, so it can be wrong. It is meant to be too careful. What it
//! overlooks, the recorders stop while the program runs.

use crate::git;
use std::path::Path;

const PYTHON_MODULES: &str = "shutil subprocess multiprocessing socket smtplib ftplib telnetlib imaplib \
    http urllib requests httpx aiohttp websockets paramiko fabric sqlite3 psycopg psycopg2 asyncpg pymysql \
    MySQLdb mysql sqlalchemy django peewee pymongo redis celery pika kafka boto3 botocore google azure stripe \
    twilio ctypes cffi winreg serial RPi pyautogui selenium playwright shelve dbm webbrowser";
const PYTHON_CALLS: &str = "os.remove os.unlink os.rmdir os.removedirs os.rename os.renames os.replace os.system \
    os.popen os.startfile os.kill os.chmod os.chown os.mkdir os.makedirs os.truncate os.link os.symlink os.write \
    os.fork os.execv os.execvp os.spawnl os.spawnv unlink rmdir write_text write_bytes touch mkdir eval exec \
    __import__ create_subprocess_exec create_subprocess_shell open_connection start_server";
const SCRIPT_MODULES: &str = "fs child_process net tls http https http2 dgram cluster fs-extra graceful-fs rimraf del \
    execa shelljs zx axios got ky undici node-fetch superagent ws socket.io-client pg postgres mysql mysql2 sqlite \
    sqlite3 better-sqlite3 mongodb mongoose redis ioredis knex sequelize typeorm drizzle-orm nodemailer stripe twilio \
    amqplib kafkajs serialport puppeteer playwright worker_threads";
const SCRIPT_CALLS: &str =
    "fetch XMLHttpRequest WebSocket eval Deno Bun getBuiltinModule process.kill process.binding \
    process.dlopen";

const PYTHON_FILES: [&str; 2] = ["py", "pyw"];
const SCRIPT_FILES: [&str; 8] = ["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"];

/// The first file and word that look like an effect, for example "legacy/clean.py uses `os.remove`".
pub fn sign(root: &Path) -> Option<String> {
    let mut found = None;
    git::walk(root, &mut |path| {
        if found.is_some() {
            return;
        }
        let end = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let search = if PYTHON_FILES.contains(&end) {
            in_python
        } else if SCRIPT_FILES.contains(&end) {
            in_script
        } else {
            return;
        };
        let name = path.strip_prefix(root).unwrap_or(path).display();
        // An old file may have an old encoding. The words to look for are the same in it.
        found = match std::fs::read(path) {
            Ok(text) => {
                search(&String::from_utf8_lossy(&text)).map(|word| format!("{name} uses `{word}`"))
            }
            Err(_) => Some(format!("{name} could not be read")),
        };
    });
    found
}

/// The first file and word that depend on the day, for example "legacy/age.py uses `today()`".
pub fn clock(root: &Path) -> Option<String> {
    const WORDS: [&str; 7] = [
        "today()",
        "now()",
        "time.time()",
        "localtime()",
        "gmtime()",
        "Date.now()",
        "new Date()",
    ];
    let mut found = None;
    git::walk(root, &mut |path| {
        let end = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if found.is_none() && (PYTHON_FILES.contains(&end) || SCRIPT_FILES.contains(&end)) {
            let text = std::fs::read(path).unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            let word = WORDS.iter().find(|word| text.contains(*word));
            let name = path.strip_prefix(root).unwrap_or(path).display();
            found = word.map(|word| format!("{name} uses `{word}`"));
        }
    });
    found
}

fn in_python(text: &str) -> Option<String> {
    let mut other_names = Vec::new(); // `import os as o`
    let mut quote = "";
    let mut open = String::new(); // the first lines of a call or an import with brackets
    let mut depth = 0;
    for line in text.lines() {
        // Not the text between three quotes: it often describes what the program does.
        let marks = |mark: &str| line.matches(mark).count() % 2 == 1;
        if !quote.is_empty() {
            quote = if marks(quote) { "" } else { quote };
            continue;
        }
        quote = ["\"\"\"", "'''"]
            .into_iter()
            .find(|mark| marks(mark))
            .unwrap_or("");
        for part in line.split(';') {
            let part = part.trim();
            // `try: import os`
            let part = part.split_once(": ").map_or(part, |(_, rest)| {
                if rest.starts_with("import ") || rest.starts_with("from ") {
                    rest
                } else {
                    part
                }
            });
            for module in part.strip_prefix("import ").unwrap_or("").split(',') {
                other_names.extend(module.trim().split_once(" as "));
            }
            let mut renamed = part.to_string();
            for (module, name) in &other_names {
                renamed = with_real_name(&renamed, name, module);
            }
            if let Some(found) = python(&renamed) {
                return Some(found);
            }
        }
        depth += brackets(line);
        open = format!("{open} {}", line.trim());
        if depth <= 0 || open.len() > 2000 {
            if let Some(found) = python(&open) {
                return Some(found);
            }
            (open, depth) = (String::new(), 0);
        }
    }
    None
}

/// `o.remove(x)` is `os.remove(x)` after `import os as o`.
fn with_real_name(line: &str, name: &str, module: &str) -> String {
    let mut out = String::new();
    for (i, part) in line.split(&format!("{name}.")).enumerate() {
        if i > 0 {
            let inside = out.ends_with(|c| is_word(c) || c == '.');
            out += if inside { name } else { module };
            out.push('.');
        }
        out += part;
    }
    out
}

/// How many brackets stay open at the end of the line, without those in texts.
fn brackets(line: &str) -> i32 {
    let (mut depth, mut quote) = (0, None);
    for c in line.chars() {
        match quote {
            Some(q) if q == c => quote = None,
            Some(_) => {}
            None if c == '#' => break,
            None if c == '"' || c == '\'' => quote = Some(c),
            None => depth += i32::from("([{".contains(c)) - i32::from(")]}".contains(c)),
        }
    }
    depth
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
        let all = (module == "os" && names.trim() == "*").then(|| "from os import *".to_string());
        return known(first_part(module), PYTHON_MODULES)
            .or(from_os)
            .or(all);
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

fn in_script(text: &str) -> Option<String> {
    let mut before = "";
    for line in text.lines().map(str::trim) {
        // `from` and the name of the module may be on two lines.
        let whole = if before.ends_with("from")
            || before.ends_with("require(")
            || before.ends_with("import(")
        {
            format!("{before} {line}")
        } else {
            line.to_string()
        };
        if let Some(found) = script(&whole) {
            return Some(found);
        }
        before = line;
    }
    None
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
/// A name such as `os.remove` counts without a call too: `delete = os.remove`.
fn calls(line: &str, names: &str) -> Option<String> {
    line.split(|c: char| !is_word(c) && c != '.')
        .find_map(|word| {
            let last = word.rsplit('.').next().unwrap_or(word);
            let called = line.contains(&format!("{word}("));
            let whole = known(word, names).or_else(|| known(first_part(word), names));
            let whole = whole.filter(|name| called || (name.contains('.') && name == word));
            whole.or(known(last, names).filter(|_| called))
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
            assert!(in_python(line).is_some(), "{line}");
        }
    }

    #[test]
    fn finds_python_that_hides_it() {
        for text in [
            "import os as o\no.remove(path)",
            "from os import *\nremove(path)",
            "import json; import shutil",
            "try: import shutil\nexcept ImportError: pass",
            "delete = os.remove\ndelete(path)",
            "from os import (\n    path,\n    remove,\n)",
            "with open(\n    name,\n    'w',\n) as f:\n    pass",
            "\"\"\"A text (with one bracket.\n\"\"\"\nimport shutil",
        ] {
            assert!(in_python(text).is_some(), "{text}");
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
            "import {\n  rmSync,\n} from\n  'fs';",
            "process.getBuiltinModule('fs').rmSync(path)",
            "process.kill(id)",
        ] {
            assert!(in_script(line).is_some(), "{line}");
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
            "\"\"\"Works like\n    os.remove(path)\n\"\"\"\nx = 1",
            "import numpy as np\nnp.exp(1); gnp.remove(1)",
            "a = f(\n  'w',\n)\nb = open(name)",
        ] {
            assert_eq!(in_python(line), None, "{line}");
        }
        for line in [
            "import { total } from \"./net-price.ts\";",
            "const match = /a+/.exec(text);",
            "// fetch(url)",
            "const fs = 3;",
        ] {
            assert_eq!(in_script(line), None, "{line}");
        }
    }
}
