<picture>
  <source media="(max-width: 640px) and (prefers-color-scheme: light)" srcset="docs/hero-phone-light.svg">
  <source media="(max-width: 640px)" srcset="docs/hero-phone-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/hero-light.svg">
  <img alt="Your agent says the Rust is done. Check it. A code change that passes cargo test and default clippy, with the faults circled: a cast that cuts big totals, an unwrap that panics on bad input, a deleted test, and a blocking call in async code. rustsure check: FAIL, 4 findings." src="docs/hero-dark.svg" width="100%">
</picture>

# rustsure

**Catches what AI agents do to make a Rust build green: deleted tests, silenced lints, new `unwrap()`s.**

Clippy sees one version of your code. rustsure compares before and after, so it notices the test that is gone. It is a small checker for your terminal and your CI, and a skill that teaches Claude Code, Codex, Cursor, Gemini and [local models](docs/local-models.md) to work that way from the start.

[![CI](https://github.com/EftodeAndreiFAF242/rustsure/actions/workflows/ci.yml/badge.svg)](https://github.com/EftodeAndreiFAF242/rustsure/actions/workflows/ci.yml)
[![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-3a4d5a)](#license)

## Try it on your last 20 commits

```sh
cargo install --locked --git https://github.com/EftodeAndreiFAF242/rustsure rustsure
cd your-project
rustsure audit --base HEAD~20
```

`audit` reads only the changes. It builds nothing and sends nothing anywhere.

`rustsure check` does the whole round on your uncommitted work: format, Clippy, shortcuts and tests, in one report. This is a longer version of the change in the picture, with long lines cut:

```console
$ rustsure check
rustsure 0.3.1 | rustc 1.100.1 | 3 changed files compared with HEAD
  ok    fmt
  FAIL  lint    1 new warning
        src/price.rs:9  clippy::cast_possible_truncation  casting `u64` to `u32` may ...
  FAIL  audit   3 shortcuts, 0 notes
        src/cache.rs:21  blocking-in-async  `std::fs` holds up every other task on ...
        src/price.rs  weaker-tests  2 assertions removed and 0 added; if the ...
        src/price.rs:18  unwrap  panics when this fails; return an error with `?`, or ...
  ok    test    5 passed
verdict: FAIL
```

In plain words: big totals come out wrong, bad input crashes the program, two checks were deleted from the tests, and one slow file can hold up other requests. The tests that are left still pass.

Only changed lines are judged, so old code stays quiet. To keep a flagged line, write `// rustsure: ok <reason>` on it. The reason stays in the code, where a reviewer sees it.

## What gets past your CI

One small, clean project, with 20 shortcuts and slips planted in it, one at a time:

| | Stopped | False alarms on 15 good changes |
|---|---:|---:|
| `cargo test` and `cargo clippy -D warnings` | 1 of 20 | 0 |
| the same, with 13 stricter Clippy lints | 10 of 20 | 2 |
| `rustsure check` | **17 of 20** | **0** |

Strict lints find a lot, and are worth switching on. They do not see a deleted test, or a blocking call in async code.

The planted cases were made for this project, so here is real code too. In 600 commits of ten well-known projects that were not used to build it, the audit stops 49. For 41 of them it asks a fair question, such as a new `unwrap()` or a removed test. 8 are [false alarms](docs/results.md#real-commits).

[All 20 cases, including the 3 it misses](docs/results.md). To repeat it: `python bench/planted/run.py`.

## In your pull requests

```yaml
on: pull_request
jobs:
  rustsure:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0 # the whole history, to compare with the base branch
      - uses: EftodeAndreiFAF242/rustsure@v0.3.1
```

The findings appear next to the changed lines. It needs no token, so it also works for pull requests from forks. For the audit alone, without building your project, add `with: { command: audit }`.

## With your agent

Claude Code:

```sh
claude plugin marketplace add EftodeAndreiFAF242/rustsure
claude plugin install rustsure@rustsure
```

Codex, Cursor, Gemini CLI, Copilot and others, through the [skills](https://github.com/vercel-labs/skills) installer:

```sh
npx skills add EftodeAndreiFAF242/rustsure
```

Then open a new session in a Rust project and ask, for example:

> Use rustsure to check my last 10 commits. Explain each finding in plain words, I don't read Rust well.

After that it starts by itself when a task involves Rust. The agent looks up [real crate APIs](skills/rustsure/SKILL.md) instead of guessing them, opens a [short guide](skills/rustsure/references) when it needs one, and runs the check before it says "done". To make Claude Code run it every time, see [docs/enforce.md](docs/enforce.md).

To remove it: `claude plugin uninstall rustsure@rustsure`, or `npx skills remove rustsure`.

## Port from Python or TypeScript

<p>
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/port-light.svg">
  <img alt="Python: -7 // 2 is -4. Rust: -7 / 2 is -3. It compiles. Clippy is clean. The answer is wrong." src="docs/port-dark.svg" width="100%">
</picture>
</p>

Give rustsure a few calls of the old program. It adds unusual input, runs the old program, and writes its real answers down as Rust tests:

```console
$ rustsure original
23 answers of the original program are now tests in tests/original_behaviour.rs

$ cargo test
boxes(-7, 2) gives (-3, -1), the original gives (-4, 1)
money(0.125) gives "0.13", the original gives "0.12"
money(-0.5) gives "0.-50", the original gives "-0.50"
...
```

No AI writes these tests, so they cannot repeat the agent's mistakes. A program that deletes files, sends something or uses a database is not run unless you allow it.

## Does it make agents better?

Fast and small models, a lot. Strong models pass tasks of this size without help. For them the value is the check at the end, above all if you can't review the Rust yourself.

| Hidden tests passed, on the same five tasks | Alone | With rustsure | Minutes per task |
|---|---:|---:|---:|
| `gemini-4-hydrogen-low`, 3 runs | 105 of 129 | **121 of 129** | 0.7 → 1.0 |
| `claude-haiku-5-5`, 3 runs | 126 of 129 | 127 of 129 | 1.3 → 2.1 |
| `claude-opus-5-6`, 1 run | 43 of 43 | 43 of 43 | 1.1 → 1.3 |
| `gpt-oss:20b` on a laptop, 1 run, with `drive` | 6 of 43 | **31 of 43** | 4 → 37 |

`rustsure drive` leads a model on your own machine step by step: write, check, fix, review. Told only to check its work twice, the same model reached 11 of 43. With `drive` no run was perfect either.

[All results, also the bad ones](docs/results.md), [how they were measured](bench/README.md), and [how to set up a local model](docs/local-models.md).

## Questions

**Why not only Clippy?** rustsure runs Clippy, and adds what needs two versions of the code: a removed test, a new `#[ignore]`, a new `#[allow]`, and old code left in peace.

**Can an agent cheat it?** Yes. The easiest way is `.expect("ok")`: rustsure does not judge the message. It can also give a false reason after `rustsure: ok`, or write a test that checks nothing. All of that is visible in the diff. rustsure makes shortcuts visible, it does not replace a review.

**What can it not see?** The audit reads text line by line and does not know types. A blocking call behind an import like `use std::fs::{self, File}` gets past it, and so does a wrong formula without a test.

**What does it send out?** Nothing. No telemetry, no network calls of its own, no dependencies. It runs `cargo` and `git` on your machine, and cargo may download your project's crates. For a port, `rustsure original` also runs the old program with `python` or `node`.

**Which Rust?** The checker builds with Rust 1.74 and newer. The guides are written for the current stable release and the 2024 edition.

## Contributing

Found a shortcut it misses, or a false alarm? Open an issue with a few lines of code. The best pull request adds the case to [`bench/planted/cases.py`](bench/planted/cases.py) first. More in [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), whichever you prefer.
