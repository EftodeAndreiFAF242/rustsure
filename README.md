<h1>
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/logo-light.svg">
    <img alt="rustsure" src="docs/logo-dark.svg" height="36">
  </picture>
</h1>

<p>
<picture>
  <source media="(max-width: 640px) and (prefers-color-scheme: light)" srcset="docs/hero-phone-light.svg">
  <source media="(max-width: 640px)" srcset="docs/hero-phone-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/hero-light.svg">
  <img alt="Your agent says the Rust is done. Check it. A change makes big totals wrong and deletes the check that would have noticed. cargo test and Clippy see only the code after the change, and pass. rustsure sees both sides, and fails." src="docs/hero-dark.svg" width="100%">
</picture>
</p>

rustsure catches what AI agents do to make a Rust build green: **deleted tests, silenced warnings, new `unwrap()` calls** that crash on bad input. It runs in your terminal, in CI, and as a skill in Claude Code, Codex, Cursor and others.

## Try it

```sh
cargo install --locked --git https://github.com/EftodeAndreiFAF242/rustsure rustsure
cd your-project
rustsure audit --base HEAD~20
```

This compares your files with the state 20 commits ago. It builds nothing and sends nothing. For the change in the picture it prints:

```console
$ rustsure audit
1 changed file compared with HEAD
  FAIL  audit   1 shortcut, 0 notes
        src/price.rs  weaker-tests  1 assertion removed and 0 added; if the behaviour changed ...
```

Only changed lines are judged, so old code stays quiet. To keep a flagged line, write `// rustsure: ok <reason>` on it.

## What it catches

20 shortcuts and slips, planted one at a time in a small, clean project. A block means stopped, a line that runs on means that it got past. Solid yellow: only rustsure stopped it.

<p>
<picture>
  <source media="(max-width: 640px) and (prefers-color-scheme: light)" srcset="docs/cases-phone-light.svg">
  <source media="(max-width: 640px)" srcset="docs/cases-phone-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/cases-light.svg">
  <img alt="cargo test stops 0 of 20, Clippy with its default lints 1, Clippy with 13 stricter lints 10, rustsure check 17. Eight are stopped only by rustsure, among them the deleted test. Three get past it: an error dropped with let _, a wrong formula without a test, and a test that can not fail. Good changes stopped by mistake, of 15: 0, 0, 2 and 0." src="docs/cases-dark.svg" width="100%">
</picture>
</p>

These cases were made for this project, so `audit` also ran on 600 commits of ten well-known projects that were not used to build it:

- 551 pass
- 41 get a question that is fair in our judgement, such as a new `unwrap()` or a removed test
- 8 are [false alarms](docs/results.md#real-commits)

[All results, also the bad ones](docs/results.md). To repeat the first test: `python bench/planted/run.py`.

## What it misses

It reads text, not types, so a [grouped import](https://github.com/EftodeAndreiFAF242/rustsure/issues/23) can hide a blocking call. An agent can still cheat with `.expect("ok")`, a false reason, or a test that checks nothing. rustsure makes shortcuts visible. It does not replace a review.

## In your agent

```sh
# Claude Code
claude plugin marketplace add EftodeAndreiFAF242/rustsure
claude plugin install rustsure@rustsure

# Codex, Cursor, Gemini CLI, Copilot and others
npx skills add EftodeAndreiFAF242/rustsure
```

The agent then looks up crate APIs instead of guessing them, and runs the check before it says "done". You can [make the check a rule](docs/enforce.md), or ask for it:

> Use rustsure to check my last 10 commits. Explain each finding in plain words, I don't read Rust well.

Small models gain the most. In one run for each task, `gpt-oss:20b` on a laptop passed 6 of 43 hidden tests alone, 11 when told to check twice, and 31 led by `rustsure drive`, at 37 minutes a task instead of 4. No run was perfect. `claude-opus-5-6` passed all 43 with and without the skill. [All models](docs/using-the-skill.md#does-it-help)

## In CI

```yaml
# .github/workflows/rustsure.yml
on: pull_request
jobs:
  rustsure:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0 # to compare with the base branch
      - uses: EftodeAndreiFAF242/rustsure@v0.3.1
```

The findings appear on the changed lines. It needs no token, so pull requests from forks work too.

## Commands

| Command | What it does |
|---|---|
| `rustsure check` | format, Clippy, shortcuts and tests, in one report |
| `rustsure audit` | only the shortcuts, without a build |
| `rustsure api` | the real signature, in the crate version you use |
| `rustsure original` | turns the answers of an old Python or TypeScript program [into Rust tests](docs/ports.md) |
| `rustsure drive` | leads a [local model](docs/local-models.md) step by step: write, check, fix, review |

The checker is [one crate](skills/rustsure/tool) without dependencies, telemetry or network code. It needs Rust 1.74 or newer.

## Contributing

Found a shortcut it misses, or a false alarm? [Open an issue](https://github.com/EftodeAndreiFAF242/rustsure/issues/new/choose) with a few lines of code, or read [CONTRIBUTING.md](CONTRIBUTING.md).

Licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
