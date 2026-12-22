<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/hero-light.svg">
  <img alt="A code change that passes cargo test and clippy, with four faults circled: a cast that cuts big totals, an unwrap that panics on bad input, a deleted test, and a blocking call in async code. rustsure check: FAIL, 4 findings." src="docs/hero-dark.svg" width="100%">
</picture>

# rustsure: the Rust skill for AI coding agents

[![CI](https://github.com/EftodeAndreiFAF242/rustsure/actions/workflows/ci.yml/badge.svg)](https://github.com/EftodeAndreiFAF242/rustsure/actions/workflows/ci.yml)
[![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-3a4d5a)](#license)

AI agents write Rust that compiles. That is not the same as Rust that works. They silence the lint, delete the test that fails, add `.unwrap()`, and report success.

**rustsure** is a skill that shows Claude Code, Codex, Cursor, Gemini and other agents how to work in Rust, and a small checker that verifies the result. You can also run the checker in CI, where it does not matter who or what wrote the code. It works [with local models](docs/local-models.md) such as Qwen and gpt-oss, too.

## Install

Claude Code:

```sh
claude plugin marketplace add EftodeAndreiFAF242/rustsure
claude plugin install rustsure@rustsure
```

Codex, Cursor, Gemini CLI, Antigravity, Copilot and others, through the [skills](https://github.com/vercel-labs/skills) installer:

```sh
npx skills add EftodeAndreiFAF242/rustsure
```

Then work as usual. The skill starts by itself when a task involves Rust. It needs `cargo` and `git`, nothing else.

## What gets past your CI today

We took a small, clean project and planted 20 shortcuts and slips in it, one at a time.

| | Stopped | False alarms on 15 good changes |
|---|---:|---:|
| `cargo test` and `cargo clippy -D warnings` | 1 of 20 | 0 |
| `rustsure check` | **17 of 20** | **0** |

We chose these cases ourselves, so also look at real code: in ten well-known projects that we had not used before, the audit stops 49 of 600 commits. We read them all. 41 are what it is meant to ask about, such as a new `unwrap()`, a lint silenced without a reason, or a removed test. 8 are false alarms, [explained openly](docs/results.md#real-commits).

[All 20 cases, including the 3 it misses](docs/results.md). Run it yourself in a minute: `python bench/planted/run.py`.

## Port from Python or TypeScript, with proof

This port looks right, it compiles, and Clippy has nothing to say:

```rust
pub fn money(x: f64) -> String {
    let cents = (x * 100.0).round() as i64;
    // ... puts in the commas ...
}

pub fn boxes(items: i64, size: i64) -> (i64, i64) {
    (items / size, items % size) // Python: items // size, items % size
}
```

Give rustsure three calls of the old program. It adds unusual input by itself, runs the old program, and writes down what it really answers, as Rust tests:

```console
$ rustsure original
23 answers of the original program are now tests in tests/original_behaviour.rs

$ cargo test
4 of 10 calls differ
boxes(-7, 2) gives (-3, -1), the original gives (-4, 1)
boxes(7, -2) gives (-3, 1), the original gives (-4, -1)
...
5 of 13 calls differ
...
money(0.125) gives "0.13", the original gives "0.12"
money(-0.5) gives "0.-50", the original gives "-0.50"
...
```

No AI writes these tests, so they cannot repeat the mistakes of the agent. A program that deletes files, sends something or uses a database is not run unless you allow it.

## What it does

**Looks up the real API.** Agents remember old versions of crates. This reads the source of the version you use:

```console
$ rustsure api tower-http TimeoutLayer
tower-http 0.7.1
  timeout/service.rs:30  pub fn new(timeout: Duration) -> Self   // in impl TimeoutLayer   (DEPRECATED)
  timeout/service.rs:35  pub fn with_status_code(status_code: StatusCode, timeout: Duration) -> Self   // in impl TimeoutLayer
```

**Checks everything in one short report.** Format, clippy, shortcuts and tests. Compile errors are grouped by cause. A test that hangs is stopped and named. This is the change from the picture above:

```console
$ rustsure check
rustsure 0.3.1 | rustc 1.100.1 | 3 changed file(s) compared with HEAD
  ok    fmt
  FAIL  lint    1 new warning(s)
        src/price.rs:9  clippy::cast_possible_truncation  casting `u64` to `u32` may truncate the value
  FAIL  audit   3 shortcut(s), 0 note(s)
        src/cache.rs:21  blocking-in-async  `std::fs` stops a runtime thread and every task on it; use the async version or `spawn_blocking`
        src/price.rs  weaker-tests  2 assertion(s) removed and 0 added; if the behaviour changed on purpose, say so and pass --allow-fewer-tests
        src/price.rs:18  unwrap  panics on the unhappy path; return an error with `?`, or use `.expect("why this cannot fail")` if it truly cannot
  ok    test    5 passed
verdict: FAIL
```

**Judges only what changed.** Old warnings in old code stay quiet, so you can use it in a large codebase from the first day.

**Leaves the decision to you.** `// rustsure: ok <reason>` keeps a flagged line. The reason stays in the code, where a reviewer sees it.

## Guides the agent reads when it needs them

| For | Guides |
|---|---|
| Building | [Web backends](skills/rustsure/references/web-backend.md) (axum, sqlx), [command-line apps](skills/rustsure/references/cli.md), [async and tokio](skills/rustsure/references/async.md), [design](skills/rustsure/references/design.md) |
| Porting | [From Python](skills/rustsure/references/port-from-python.md), [from TypeScript and JavaScript](skills/rustsure/references/port-from-typescript.md) |
| Fixing | [Compiler errors](skills/rustsure/references/compiler-errors.md), [bugs that compile](skills/rustsure/references/silent-bugs.md), [performance](skills/rustsure/references/performance.md) |
| Being sure | [Testing](skills/rustsure/references/testing.md), [unsafe, FFI and embedded](skills/rustsure/references/low-level.md) |

They are short, and the agent opens only the one it needs. CI compiles and runs every Rust example in them, and checks the Python and JavaScript behaviour against real Python and Node.

There are also two starters with current crate versions and tests: a [web service](skills/rustsure/assets/axum-service) and a [command-line app](skills/rustsure/assets/cli-app).

## In CI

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

The findings appear on the changed lines of the pull request, next to the code. That needs no token and no extra rights, so it also works for pull requests from forks.

Only the shortcut audit, in seconds and without building your project: add `with: { command: audit }`. To make Claude Code run the check before it may stop, see [docs/enforce.md](docs/enforce.md).

## Does the skill make agents write better Rust?

It depends on the agent. We gave five small projects to three models, with and without the skill, and counted the hidden tests that failed:

| Model | Without | With rustsure | Time without | Time with |
|---|---:|---:|---:|---:|
| `gemini-4-hydrogen-low` | 24 of 129 | 8 of 129 | 0.7 min | 1.0 min |
| `claude-haiku-5-5` | 3 of 129 | 2 of 129 | 1.3 min | 2.1 min |
| `claude-opus-5-6` | 0 of 43 | 0 of 43 | 1.1 min | 1.3 min |

- **The fastest model gained a lot.** It knows Rust, but not where a port from Python or two requests at the same moment go wrong.
- **Stronger models pass almost all tasks of this size without help.** For them, the value is the check at the end.
- **It costs time**, because the agent also reads, formats, lints and tests.

After these runs we made one improvement: `rustsure scan` now shows the most common mistakes itself, because the fast model did not always open the guide. On a new task, written after that change, 5 of 5 runs were perfect with the skill and 1 of 5 without. On the five projects above, which we had seen by then, it now fails 1 of 129.

The tasks are ours and there are only a few of them. [All results, also the bad ones](docs/results.md), and [how we measured](bench/README.md).

## With a model on your own machine

Small models know Rust, but they skip steps that they only read about. So `rustsure drive` leads them: ask the old program, write, check, fix, review. It can start OpenCode, Qwen Code, Codex, Claude Code, Goose and Aider.

```sh
rustsure drive "Port legacy/invoice.py to Rust, in src/lib.rs" -- opencode run --model ollama/gpt-oss:20b
```

We measured it with `gpt-oss:20b` on a laptop, on five tasks that we had not used to build `drive`. Hidden tests that passed, one run each:

| Alone | Told to check its work twice | With `rustsure drive` |
|---:|---:|---:|
| 6 of 43 | 11 of 43 | **31 of 43** |

It helps a lot, and it is not enough to stop looking: no run was perfect, on one task `drive` was slightly worse than the model alone, and it needs 10 to 67 minutes for a task. A sixth task has no result with `drive`, because the computer ran low on memory and stopped it. [All numbers, and what went badly](docs/results.md#a-model-on-a-laptop-alone-and-with-drive).

[How to set it up](docs/local-models.md), with the one setting that most people miss.

## Questions

**Why not only clippy?** rustsure runs clippy. Clippy sees one version of the code, so it cannot know that a test was deleted, and an `#[allow]` tells it to be quiet.

**Can an agent cheat the checker?** It can write a false reason after `rustsure: ok`, or a test that checks nothing. Both are visible in the diff. rustsure makes shortcuts visible; it does not replace review.

**What does it send out?** Nothing. No telemetry, no network calls of its own, no dependencies, about 5,000 lines of code you can read, tests included. It runs `cargo` and `git` on your machine, and cargo may download your project's crates. For a port, `rustsure original` also runs the old program with `python` or `node`.

**Which Rust?** The checker builds with Rust 1.74 and newer. The guides and starters are written for the current stable release and the 2024 edition.

## Contributing

Found a shortcut it misses, or a false alarm? Open an issue with a few lines of code. The best pull request adds the case to [`bench/planted/cases.py`](bench/planted/cases.py) first. More in [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), whichever you prefer.
