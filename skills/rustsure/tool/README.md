# rustsure

A small checker for Rust that was written by an AI agent, or by anybody in a hurry. It finds what `cargo test` and Clippy let through: a deleted test, a silenced lint, an `unwrap()` on user input, a blocking call in async code.

```console
$ rustsure check
rustsure 0.3.0 | rustc 1.100.1 | 3 changed file(s) compared with HEAD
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

It judges only the lines that changed, so you can use it in a large codebase from the first day. `// rustsure: ok <reason>` keeps a line that it asks about.

| Command | What it does |
|---|---|
| `rustsure check` | Format, Clippy, shortcuts and tests, in one short report |
| `rustsure audit` | Only the shortcuts, in seconds and without a build |
| `rustsure api <crate> <name>` | The real signature, in the version that your project uses |
| `rustsure original` | For a port from Python or TypeScript: turns the real answers of the old program into Rust tests |
| `rustsure drive "<task>" -- <agent>` | Leads any agent, also one with a small local model, until the check passes |
| `rustsure init` | Writes the steps into `AGENTS.md` |

It needs `cargo` and `git`. It has no dependencies, no telemetry and no network code of its own.

This is the checker alone. The [repository](https://github.com/EftodeAndreiFAF242/rustsure) has the whole skill for Claude Code, Codex, Cursor, Gemini and others, with guides, a GitHub Action, and [all measurements, also the bad ones](https://github.com/EftodeAndreiFAF242/rustsure/blob/main/docs/results.md).
