---
name: rustsure
description: Write, fix, port and review Rust that is checked, not just Rust that compiles. Use this skill for any task that touches .rs files, Cargo.toml or cargo - new Rust services, APIs, CLIs and libraries; borrow checker, lifetime, trait and Send errors; async and tokio; axum, sqlx, clap, serde; unsafe, FFI and embedded; porting Python, TypeScript or JavaScript to Rust; reviewing Rust written by an AI. Also use it when the user picks a language for a new backend or tool and Rust is an option. It ships a small checker that looks up real crate APIs, runs fmt, clippy and tests in one short report, and catches shortcuts such as unwrap, silenced lints and deleted tests.
license: MIT OR Apache-2.0
compatibility: Needs cargo (Rust 1.74 or newer). Git is optional but makes the checks sharper.
---

# rustsure

Rust that compiles is not finished. Agents lose time and quality in three places:

1. **Remembered APIs.** Crates change faster than training data. Look the signature up.
2. **Patching the borrow checker** one error at a time with clones. Decide who owns the data first.
3. **Stopping at "it compiles".** The compiler cannot see wrong behaviour. Tests can.

The tool in this folder helps with all three.

## The tool

```sh
cargo run -q --release --manifest-path "<this skill's folder>/tool/Cargo.toml" -- <command>
```

Run it from the user's project. Below it is written as `rustsure`. The first run compiles it (a few seconds, no dependencies, no network).

| Command | Use it |
|---|---|
| `rustsure scan` | First, in an existing project: crates, versions, which guide to read and what goes wrong most often in this kind of work |
| `rustsure api <crate> <name>` | Before you call something you are not certain about. `<name>` can also be `Type::method`. Shows the real signature, the path to import and a missing feature, in the version this project uses, and marks deprecated items |
| `rustsure check --fast` | After each small piece: compile errors grouped by cause, new lints, shortcuts |
| `rustsure check` | To run the tests, and before you say it is done. Unlike `cargo test`, it stops a test that hangs and names it |
| `rustsure original` | In a port from Python, TypeScript or JavaScript, before you write the bodies: calls the old functions, also with unusual input, and turns the real answers into Rust tests |
| `rustsure check --base main` | When the work is already committed |

If the skill folder is read-only, set `CARGO_TARGET_DIR` to a temp folder for this command. If the project's `.cargo/config.toml` sets a build target, add `--target` with the host triple before `--`. If the tool cannot run at all, run `cargo fmt --check`, `cargo clippy --all-targets` and `cargo test` yourself.

## Guides

Open the one that fits before you write code. One is usually enough.

| Task | File |
|---|---|
| New types, modules, public API, error types | `references/design.md` |
| A compiler error that will not go away | `references/compiler-errors.md` |
| Reviewing code, or a bug that compiles fine | `references/silent-bugs.md` |
| Web service, REST API, database | `references/web-backend.md`, starter: `assets/axum-service/` |
| Command-line app | `references/cli.md`, starter: `assets/cli-app/` |
| async, tokio, channels, locks, cancellation | `references/async.md` |
| Port from Python | `references/port-from-python.md` |
| Port from TypeScript or JavaScript | `references/port-from-typescript.md` |
| unsafe, FFI, no_std, embedded | `references/low-level.md` |
| What to test and with which tool | `references/testing.md` |
| It is too slow | `references/performance.md` |

The starters compile, pass their tests and use current crate versions. For a new project, copy one; that is faster and safer than writing `Cargo.toml` from memory. Then:

1. Replace its name everywhere in `Cargo.toml`, `src/` and `tests/`: `axum-service` and, in code, `axum_service` (or `cli-app` and `cli_app`).
2. Inside of a workspace, delete the empty `[workspace]` at the end of `Cargo.toml`.
3. Run `cargo fmt` and `cargo test`.

## How to work

1. **Open the guide for the task** (table above) before you write code. It lists the places where a careful agent still goes wrong, and the tests you write yourself will not reveal them: they repeat your own assumption.
2. **Look at the project.** Run `rustsure scan`. Match the style and the crates that are already there.
3. **Pin down the behaviour.** List the inputs that could go wrong: empty, huge, negative, non-ASCII, duplicate, concurrent, missing. When porting, let `rustsure original` record what the old program really does.
4. **Decide the data before the code.** For each main value: who owns it, who only looks at it, what can fail. Write the types and signatures, then the bodies.
5. **Build in small pieces** and run `check --fast` after each. Ten errors from one piece are readable; two hundred are not.
6. **Prove it.** Write tests for the list from step 3, not only the happy path. Check that a new test can fail.
7. **Run `rustsure check`** and act on the verdict:
   - `FAIL`: fix the cause.
   - `UNPROVEN`: no test ran. Write one.
   - `PASS`: the listed checks passed. It does not mean that the requirements are met; compare with the request once more.
8. **Report honestly**: the verdict, what you did not test, and any shortcut you kept and why.

When the same compiler error survives two attempts, stop editing that line. The ownership plan is wrong, not the syntax. Read `references/compiler-errors.md` and change the plan.

When the audit flags something, fix it. `// rustsure: ok <reason>` is for the rare line that is right as it stands, with a reason a reviewer would accept.

## Compiles, passes clippy, still wrong

Check your code against this list. Nothing else will.

- **Integer overflow** panics in debug and wraps silently in release. For numbers from outside use `checked_`, `saturating_` or `try_from`; `as` cuts bits off.
- **`/` and `%`** round toward zero: `-7 / 2 == -3`, `-7 % 2 == -1`. Use `div_euclid` and `rem_euclid` for buckets, clocks and wrap-around.
- **`s.len()` counts bytes**, and `&s[..n]` panics inside a character. Use `chars()`, `char_indices()` or `get(..n)`.
- **`HashMap` order changes on every run.** Sort before you print, hash or compare; or use `BTreeMap` or `IndexMap`.
- **A lock guard lives to the end of its statement.** In `match m.lock().unwrap().kind { ... }` the lock is held in every arm; locking again there deadlocks. Copy the value out first.
- **Dropping a future cancels it** at its last `.await`. In `select!` and timeouts, half-finished work is lost.
- **A panic or error in a spawned task is silent** until someone awaits its handle.
- **`BufWriter` ignores write errors on drop.** Call `flush()?`.
- **`path.join(user_input)`** returns `user_input` itself when it is absolute, and keeps `..`.
- **`collect::<Result<_, _>>()?` stops at the first error; `filter_map(Result::ok)` hides all of them.** Choose on purpose.
- **Time of check, time of use**: two requests can both pass `if !exists` and then both insert. Let the database constraint or one lock decide.
