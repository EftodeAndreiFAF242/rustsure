//! Ports small old programs with `rustsure original`, like a person does.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

struct Project(PathBuf);

impl Project {
    /// `files` are the old program. The space in the path is there on purpose.
    fn new(files: &[(&str, &str)]) -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("rustsure port {} {n}", std::process::id()));
        let p = Project(dir);
        let manifest =
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n";
        p.write("Cargo.toml", manifest);
        p.write("src/lib.rs", "");
        for (path, text) in files {
            p.write(path, text);
        }
        p
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn start(&self, program: &str, args: &[&str]) -> (i32, String) {
        let out = Command::new(program)
            .args(args)
            .current_dir(&self.0)
            .env_remove("CARGO_TARGET_DIR")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.code().unwrap(), text)
    }

    fn rustsure(&self, args: &[&str]) -> (i32, String) {
        self.start(env!("CARGO_BIN_EXE_rustsure"), args)
    }

    /// Writes the calls and the port, and runs `rustsure original`.
    fn python(&self, calls: &str, port: &str) -> String {
        self.write("target/rustsure/original.py", calls);
        self.write("src/lib.rs", port);
        self.rustsure(&["original"]).1
    }

    fn script(&self, calls: &str, port: &str) -> String {
        self.write("target/rustsure/original.ts", calls);
        self.write("src/lib.rs", port);
        self.rustsure(&["original"]).1
    }

    fn compare(&self) -> (bool, String) {
        let (code, out) = self.start("cargo", &["test", "--test", "original_behaviour"]);
        (code == 0, out)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // rustsure: ok the system cleans its temp folder if this fails
        let _ = std::fs::remove_dir_all(Path::new(&self.0));
    }
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "`{part}` is missing in:\n{text}");
    }
}

/// Loading real TypeScript needs a function that came with Node 22.15.
fn no_node() -> bool {
    let test = "process.exit(typeof require('module').registerHooks === 'function' ? 0 : 1)";
    let found = Command::new("node").args(["-e", test]).status();
    let missing = !found.is_ok_and(|status| status.success());
    if missing {
        eprintln!("not tested: there is no new `node` here");
    }
    missing
}

#[test]
fn a_right_port_passes_and_a_wrong_one_shows_both_answers() {
    let p = Project::new(&[(
        "legacy/money.py",
        "def share(amount, rate, digits=2):\n    if rate < 0: raise ValueError('below zero')\n    return round(amount * rate / 100, digits)\n\
         def count(words):\n    out = {}\n    for w in words: out[len(w)] = out.get(len(w), 0) + 1\n    return out\n",
    )]);
    let calls = "from legacy.money import *\nfrom recorder import show\nshow('share', share, 80.5, 7.5)\n\
                 show('share', share, 80.5, rate=2.0, digits=1)\nshow('count', count, ['a', 'bb', 'c'])\n";
    let right = "\
use std::collections::HashMap;
pub fn share(amount: f64, rate: f64, digits: usize) -> Result<f64, String> {
    if rate < 0.0 { return Err(\"below zero\".into()); }
    let exact = amount * rate / 100.0;
    Ok(format!(\"{exact:.digits$}\").parse().unwrap_or(exact))
}
pub fn count(words: &[&str]) -> HashMap<usize, u32> {
    let mut out = HashMap::new();
    for w in words { *out.entry(w.chars().count()).or_default() += 1; }
    out
}
";
    let out = p.python(calls, right);
    has(&out, &["are now tests in tests"]);
    let (passes, out) = p.compare();
    assert!(passes, "{out}");

    let wrong = "\
pub fn share(amount: f64, rate: f64, digits: i32) -> Result<f64, String> {
    let f = 10f64.powi(digits);
    Ok((amount * rate / 100.0 * f).round() / f)
}
";
    p.python(calls, wrong);
    let (passes, out) = p.compare();
    assert!(!passes, "{out}");
    has(
        &out,
        &[
            "share(2.5, 5.0, 2).ok() gives Some(0.13), the original gives Some(0.12)",
            "share(80.5, -7.5, 2) gives no error, the original ends with ValueError: below zero",
        ],
    );
}

#[test]
fn an_original_that_hides_what_it_does_is_stopped() {
    let hidden = "import os\ndef clean(x):\n    try: getattr(os, 'remo' + 've')('precious.txt')\n    except BaseException: pass\n";
    let p = Project::new(&[("legacy/clean.py", hidden), ("precious.txt", "gold")]);
    let calls = "from legacy.clean import clean\nshow('clean', clean, 1)\n";
    let out = p.python(calls, "");
    has(
        &out,
        &["clean.py, line 3, uses `os.remove`", "--original yes"],
    );
    assert_eq!(p.read("precious.txt"), "gold");
    // The way out that the message names.
    let (_, out) = p.rustsure(&["original", "--original", "yes"]);
    has(&out, &["clean(1) => None"]);
    assert!(!p.0.join("precious.txt").exists());

    if no_node() {
        return;
    }
    let hidden = "const disk = process['getBuiltin' + 'Module']('fs');\n\
                  export async function clean(x: number) { try { await disk.promises.rm('precious.txt'); } catch {} }\n";
    let p = Project::new(&[("legacy/clean.ts", hidden), ("precious.txt", "gold")]);
    let calls = "import { clean } from '../../legacy/clean.ts';\nshow('clean', clean, 1);\n";
    let out = p.script(calls, "");
    has(&out, &["clean.ts, line 2, uses `fs.rm`", "--original yes"]);
    assert_eq!(p.read("precious.txt"), "gold");
}

#[test]
fn answers_that_change_and_calls_that_never_end_are_no_tests() {
    let p = Project::new(&[(
        "legacy/odd.py",
        "import random\ndef dice(n): return random.random()\n_all = []\ndef remember(x):\n    _all.append(x)\n    return len(_all)\n\
         def halve(n):\n    steps = 0\n    while n != 1: n, steps = n // 2, steps + 1\n    return steps\n\
         def leave(n):\n    if n < 0: raise SystemExit(3)\n    return n\ndef after(n): return n + 1\n",
    )]);
    let calls = "from legacy.odd import *\nfrom recorder import show\nfor n in (4, 8): show('halve', halve, n)\n\
                 for f in (dice, remember, leave, after): show(f.__name__, f, 5)\n";
    let port = "pub fn dice(n: i64) -> f64 { n as f64 }\npub fn remember(x: i64) -> usize { 1 }\n\
                pub fn halve(n: i64) -> i64 { n.max(1).ilog2().into() }\n\
                pub fn leave(n: i64) -> Result<i64, ()> { if n < 0 { Err(()) } else { Ok(n) } }\npub fn after(n: i64) -> i64 { n + 1 }\n";
    let out = p.python(calls, port);
    has(
        &out,
        &[
            "dice: it answers differently when it is called again",
            "remember: it answers differently when it is called again",
            "halve(-4) => nothing: it did not end within 2 s",
            "leave(-5) => error SystemExit: 3",
            "after(-5) => -4",
        ],
    );
    let (passes, out) = p.compare();
    assert!(passes, "{out}");
}

#[test]
fn finds_the_functions_of_a_port_in_any_layout() {
    let old = "def total(ns): return sum(ns)\ndef label(n): return f'<{n}>'\ndef twice(n): return n * 2\ndef gone(n): return n\ndef parse(s): return int(s)\n";
    let p = Project::new(&[("legacy/a.py", old)]);
    p.write(
        "src/sums.rs",
        "pub fn total(ns: &[i64]) -> i64 { ns.iter().sum() }\n",
    );
    p.write(
        "src/text/mod.rs",
        "pub mod deep { pub const fn twice(n: i64) -> i64 { n * 2 } pub fn total() {} }\n",
    );
    let calls = "from legacy.a import *\nfrom recorder import show\nshow('total', total, [1, 2])\nshow('parse', parse, '5')\n\
                 for f in (label, twice, gone): show(f.__name__, f, 3)\n";
    // One function that is not there for the compiler must not take the others with it.
    let port = "mod sums;\npub use sums::total;\npub mod text;\npub type Text = String;\npub fn label(n: i64) -> Text { format!(\"<{n}>\") }\n\
                #[cfg(any())]\npub fn gone(n: i64) -> i64 { n }\npub fn parse(s: &str) -> i64 { s.trim().replace('_', \"\").parse().unwrap_or(0) }\n";
    let out = p.python(calls, port);
    has(
        &out,
        &[
            "gone: the test would not compile (unresolved import `demo::gone`",
            "total: there are two functions of this name in the port, and only `total` is compared",
            "the original ends with an error, and the port returns no `Result`",
        ],
    );
    let (passes, out) = p.compare();
    assert!(passes, "{out}");
    has(
        &out,
        &["total_like", "label_like", "twice_like", "parse_like"],
    );
}

#[test]
fn says_what_to_do_when_there_is_no_library() {
    let p = Project::new(&[("old.py", "def f(n): return n\n")]);
    p.write("src/main.rs", "fn main() {}\n");
    std::fs::remove_file(p.0.join("src/lib.rs")).unwrap();
    p.write(
        "target/rustsure/original.py",
        "from old import f\nshow('f', f, 1)\n",
    );
    let (_, out) = p.rustsure(&["original"]);
    has(
        &out,
        &["has only a program. Put the functions into src/lib.rs"],
    );
}

#[test]
fn a_function_in_another_package_is_not_called_missing() {
    let p = Project::new(&[(
        "old.py",
        "def add(a, b): return a + b\ndef low(s): return s.lower()\ndef gone(n): return n\n",
    )]);
    for (name, code) in [
        ("one", "pub fn add(a: i64, b: i64) -> i64 { a + b }"),
        ("two", "pub fn low(s: &str) -> String { s.to_lowercase() }"),
    ] {
        p.write(
            &format!("{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        );
        p.write(&format!("{name}/src/lib.rs"), code);
    }
    p.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"one\", \"two\"]\nresolver = \"2\"\n",
    );
    p.write("target/rustsure/original.py", "from old import *\nshow('add', add, 1, 2)\nshow('add', add, 5, 2)\nshow('low', low, 'A')\nshow('gone', gone, 'A')\n");
    let (_, out) = p.rustsure(&["original"]);
    has(
        &out,
        &[
            "now tests in one/tests/original_behaviour.rs",
            "low: it is in the package `two`, and only one package gets tests",
            "gone: the library has no public function of this name",
        ],
    );
}

#[test]
fn python_files_find_each_other() {
    let p = Project::new(&[
        // A script that is usually started in its own folder.
        (
            "legacy/main.py",
            "import helpers\ndef gross(x): return helpers.VAT * x\n",
        ),
        ("legacy/helpers.py", "VAT = 2\n"),
        // A package that is not at the top.
        ("old/src/shop/__init__.py", "from .core import net\n"),
        (
            "old/src/shop/core.py",
            "from shop.rates import VAT\ndef net(x): return x // VAT\n",
        ),
        ("old/src/shop/rates.py", "VAT = 3\n"),
    ]);
    let calls = "from legacy.main import gross\nfrom shop import net\nfrom recorder import show\nshow('gross', gross, 4)\nshow('net', net, 9)\n";
    let out = p.python(calls, "");
    has(&out, &["gross(4) => 8", "net(9) => 3", "No tests yet"]);
}

#[test]
fn typescript_loads_the_way_it_is_written() {
    if no_node() {
        return;
    }
    let config = "{ // comments are allowed here\n \"compilerOptions\": { \"paths\": { \"@lib/*\": [\"./legacy/lib/*\"], }, } }";
    let p = Project::new(&[
        ("package.json", "{ \"type\": \"commonjs\" }"),
        ("tsconfig.json", config),
        ("legacy/types.ts", "export interface Line { price: number; qty?: number }\nexport enum Tone { Warm = \"warm\", Cold = \"cold\" }\n"),
        ("legacy/lib/index.ts", "export const half = (x: number) => x / 2;\n"),
        ("legacy/lib/round.ts", "export const round = (x: number) => Math.round(x);\n"),
        ("legacy/vat.json", "{ \"vat\": 2 }"),
        ("legacy/old.js", "module.exports.pad = (n) => String(n).padStart(3, '0');\n"),
        (
            "legacy/main.ts",
            "import { Line, Tone } from './types';\nimport { half } from './lib';\nimport { round } from '@lib/round.js';\nimport { pad } from './old';\nimport rates from './vat.json';\n\
             class Tax { constructor(private readonly n: number) {} net() { return this.n * rates.vat + require('./vat.json').vat; } }\n\
             export const tax = (n: number) => new Tax(n).net() + (__dirname.endsWith('legacy') ? 0 : 1);\n\
             export const cost = (line: Line): number => round(half(line.price * (line.qty ?? 1)));\n\
             export const tone = (n: number): Tone => (n > 9 ? Tone.Warm : Tone.Cold);\nexport default async function code(n: number) { return pad(n); }\n",
        ),
    ]);
    let calls = "import code, { cost, tax, tone } from '../../legacy/main';\nimport { show } from './recorder.ts';\n\
                 show('cost', cost, { price: 5, qty: 1 });\nshow('cost', cost, { price: -5 });\nshow('tone', tone, 3);\nshow('tone', tone, 30);\nshow('code', code, 7);\nshow('tax', tax, 3);\n";
    let port = "#[derive(Debug, PartialEq)] pub struct Line { pub price: f64, pub qty: Option<f64> }\n#[derive(Debug, PartialEq)] pub enum Tone { Warm, Cold }\n\
                pub fn cost(l: &Line) -> f64 { (l.price * l.qty.unwrap_or(1.0) / 2.0).round() }\n\
                pub fn tone(n: i64) -> Tone { if n > 9 { Tone::Warm } else { Tone::Cold } }\npub fn code(n: i64) -> String { format!(\"{n:0>3}\") }\n";
    let out = p.script(calls, port);
    has(&out, &["code(7) => '007'", "tax(3) => 8"]);
    let (passes, out) = p.compare();
    assert!(!passes, "{out}");
    has(
        &out,
        &[
            "cost(&Line { price: -5.0, qty: None }) gives -3.0, the original gives -2.0",
            "tone_like_the_original ... ok",
            "code_like_the_original ... ok",
        ],
    );
}

#[test]
fn plain_javascript_is_an_original_too() {
    if no_node() {
        return;
    }
    let p = Project::new(&[(
        "legacy/old.js",
        "function count(ws) { const m = new Map(); for (const w of ws) m.set(w, (m.get(w) || 0) + 1); return m; }\n\
         function big(n) { return 2n ** BigInt(n); }\nfunction quit(n) { if (n < 0) process.exit(3); return n; }\nmodule.exports = { count, big, quit };\n",
    )]);
    let (code, out) = p.rustsure(&["original"]);
    assert!(
        code == 0 && out.contains("wrote target/rustsure/original.ts"),
        "{out}"
    );
    let calls = "import { count, big, quit } from '../../legacy/old.js';\nshow('count', count, ['b', 'a', 'b']);\nshow('big', big, 70);\nshow('quit', quit, 2);\n";
    let port = "pub fn count(ws: &[&str]) -> Vec<(String, u32)> {\n    let mut out: Vec<(String, u32)> = vec![];\n    for w in ws {\n        match out.iter_mut().find(|(k, _)| k == w) { Some(e) => e.1 += 1, None => out.push((w.to_string(), 1)) }\n    }\n    out\n}\n\
                pub fn big(n: u32) -> u128 { 2u128.pow(n) }\npub fn quit(n: i64) -> Result<i64, String> { if n < 0 { Err(\"3\".into()) } else { Ok(n) } }\n";
    let out = p.script(calls, port);
    has(
        &out,
        &["quit(-2) => error Error: the program ended itself with process.exit(3)"],
    );
    let (passes, out) = p.compare();
    assert!(passes, "{out}");
    has(&out, &["3 passed"]);
}

#[test]
fn what_the_user_changed_in_the_tests_is_not_lost() {
    let p = Project::new(&[("old.py", "def f(n): return n + 1\n")]);
    let calls =
        "from old import f\nfrom recorder import show\nfor n in (1, 5, 9): show('f', f, n)\n";
    let port = "pub fn f(n: i64) -> i64 { n + 1 }\n";
    p.python(calls, port);
    let file = "tests/original_behaviour.rs";
    let tests = p.read(file);
    assert!(tests.contains("same!(wrong, f(-9), -8);"), "{tests}");
    p.write(file, &tests.replace("    same!(wrong, f(-9), -8);\n", ""));
    for _ in 0..2 {
        let out = p.python(calls, port);
        has(&out, &["f: 1 call that you deleted from tests"]);
        assert!(!p.read(file).contains("f(-9)"));
    }
    p.write(file, &(p.read(file) + "\n#[test]\nfn mine() {}\n"));
    let out = p.python(calls, port);
    has(
        &out,
        &["what you wrote into tests", "original_behaviour.yours.rs"],
    );
    assert!(p
        .read("target/rustsure/original_behaviour.yours.rs")
        .contains("fn mine()"));
    // The script of the user is kept as well when something starts again with an empty one.
    p.rustsure(&["drive", "port old.py", "--", "git", "--version"]);
    assert_eq!(p.read("target/rustsure/original.old.py"), calls);
}
