# Design: decide the data first

## Order of work

1. Name the data. One struct for each thing, one enum for each "either or".
2. Decide the owner of each. A tree of owners with short borrows is the shape Rust likes.
3. List what can fail and what the caller will do about each failure.
4. Write signatures. Read them as a user of the module. Then write the bodies.

## Make wrong states impossible

```rust
// Not: struct Payment { paid: bool, paid_at: Option<u64>, error: Option<String> }
enum Payment {
    Open,
    Paid { at: u64 },
    Failed { reason: String },
}
```

Parse at the border and keep the proof in the type. After that, no inner function has to check again:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Email(String); // the field is private, so `parse` is the only way in

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("not an email address: {0:?}")]
pub struct BadEmail(String);

impl Email {
    pub fn parse(raw: &str) -> Result<Self, BadEmail> {
        let s = raw.trim();
        match s.split_once('@') {
            Some((user, host)) if !user.is_empty() && host.contains('.') => Ok(Self(s.to_lowercase())),
            _ => Err(BadEmail(raw.to_owned())),
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
assert!(Email::parse("nobody").is_err());
```

Use a newtype for ids too (`struct UserId(i64)`), so that nobody passes an order id by mistake.

## Signatures

| You need to | Take | Return |
|---|---|---|
| read text, a list, a path | `&str`, `&[T]`, `&Path` | |
| keep it | `String`, `Vec<T>`; `impl Into<String>` for public constructors | |
| give back something new | | the owned type |
| give back part of the input | | `&str`, `&T`, `Option<&T>` |
| give back many items | | `Vec<T>`, or `impl Iterator<Item = T>` if callers may stop early |

- Two `bool` arguments in a row are a bug waiting to happen. Use an enum.
- More than about four arguments: use a struct with named fields.
- Start with concrete types. Add a generic or a trait when a second real use exists. A trait with one implementation is usually noise; a trait at the border to the network, clock or disk is useful for tests.

## Errors

| Code | Use |
|---|---|
| library, or a module whose caller reacts to the kind of failure | an enum with `thiserror` |
| application code that only reports | `anyhow` with `.context("what we were doing")` |
| a bug in this program, impossible by construction | `expect("why it cannot happen")` |
| absence that is normal | `Option` |

```rust
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    #[error("could not read {path}")]
    Read { path: String, source: std::io::Error },
    #[error("line {line}: expected `key=value`")]
    Syntax { line: usize },
}
```

Put the cause in `source` or in the message, not in both; otherwise reports print it twice. Do not make a variant from each crate you use: callers care about what failed, not about which library noticed.

## Habits from other languages

| Habit | In Rust |
|---|---|
| class hierarchy | enum for a closed set, trait for an open one, composition for shared fields |
| getters and setters for everything | public fields for plain data; methods where a rule must hold |
| objects that point at each other | ids or indexes into a `Vec` or a map |
| global singleton | build it in `main` and pass it in; `LazyLock` for constants such as a compiled regex |
| null or -1 as a marker | `Option` or an enum |
| `Arc<Mutex<_>>` around everything | one owner; share only what is really shared |
| index loops | iterators; they also remove the bounds checks |

## Modules and crates

- Keep `main.rs` thin and put the logic in `lib.rs`, so tests can call it.
- Split files by topic (`orders.rs`, `billing.rs`), not by kind (`types.rs`, `utils.rs`).
- Start private. `pub(crate)` before `pub`. Everything `pub` in a library is a promise.
- Before a library release, run `cargo semver-checks`. A new variant in a public enum or a new field in a public struct breaks users unless it is `#[non_exhaustive]`.
- Before you add a dependency, run `cargo info <crate>` and check its name, repository and date. Models invent crate names, and attackers register them.
