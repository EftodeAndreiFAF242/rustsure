# Compiler errors: fix the plan, not the line

The compiler reports where a plan breaks, not where it went wrong. Read the first error completely, including the `help:` lines, and ignore the rest until it is fixed. Many of them follow from the first.

## Who owns this value?

Ask this before you change anything:

| The value is... | Use |
|---|---|
| used by one place at a time | move it |
| read by a function that returns before the owner ends | `&T`, `&str`, `&[T]` |
| changed by one function at a time | `&mut T` |
| small and plain (numbers, ids) | derive `Copy` |
| read by several threads or tasks | `Arc<T>` |
| changed by several threads or tasks | one task owns it and gets messages; or `Arc<Mutex<T>>` |
| part of a graph or tree with links back | keep the nodes in a `Vec` and link with indexes |
| kept by two owners that go separate ways | `clone()`, and that is fine |

A clone that expresses the last row is design. A clone that only makes E0382 go away hides a wrong plan; often the two copies then drift apart.

## E0382, E0505, E0507: use after move

Usually a function takes ownership but only reads. Change the function, not the caller:

```rust
// fn total(items: Vec<u32>) -> u32   forces every caller to clone
fn total(items: &[u32]) -> u32 {
    items.iter().sum()
}
let items = vec![1, 2];
assert_eq!(total(&items) + total(&items), 6);
```

To take a value out of a `&mut` struct, leave something behind:

```rust
#[derive(Default)]
struct Batch { rows: Vec<u32>, title: Option<String> }

fn flush(batch: &mut Batch) -> (Vec<u32>, Option<String>) {
    (std::mem::take(&mut batch.rows), batch.title.take())
}
let mut b = Batch { rows: vec![1], title: Some("a".into()) };
assert_eq!(flush(&mut b), (vec![1], Some("a".to_string())));
assert!(b.rows.is_empty());
```

`Option` fields: `as_ref()`, `as_deref()` and `as_mut()` let you look inside without moving.

## E0499, E0502, E0506: borrows overlap

**A method borrows all of `self`.** Borrow only the fields you need:

```rust
struct Game { players: Vec<u32>, log: Vec<String> }

impl Game {
    fn heal_all(&mut self) {
        // `self.note(..)` would borrow all of self while `players` is in use.
        let Self { players, log } = self;
        for p in players.iter_mut() {
            *p += 1;
            log.push(format!("now {p}"));
        }
    }
}
let mut g = Game { players: vec![1], log: vec![] };
g.heal_all();
assert_eq!(g.log, ["now 2"]);
```

**Reading and writing the same collection.** Take out the small value first, or collect the changes and apply them after the loop:

```rust
let mut v = vec![3, 1, 2];
let last = v[v.len() - 1]; // a copy; the borrow is over
v.push(last);

let doubled: Vec<i32> = v.iter().filter(|x| **x > 1).map(|x| x * 2).collect();
v.extend(doubled);
assert_eq!(v, [3, 1, 2, 2, 6, 4, 4]);
```

**Look up or insert** in a map: `entry()`. **Two items of one slice**: `split_at_mut` or `get_disjoint_mut`. **Remove while looping**: `retain` or `extract_if`.

## E0515, E0597, E0716, E0106: a reference outlives its data

A lifetime annotation describes how long something lives. It never makes it live longer.

- Returning a reference to something created in the function: return the owned value.
- A struct that needs `<'a>` only to store text: store `String`. Use a borrowing struct for short-lived views such as parsers, not for state you keep.
- "Temporary value dropped": give the temporary a name with `let`.
- A struct that borrows from its own field cannot be written in safe Rust. Store an index or a range instead.

```rust
use std::ops::Range;

struct Doc { text: String, title: Range<usize> }

impl Doc {
    fn new(text: String) -> Doc {
        let end = text.find('\n').unwrap_or(text.len());
        Doc { text, title: 0..end }
    }
    fn title(&self) -> &str {
        &self.text[self.title.clone()]
    }
}
assert_eq!(Doc::new("Hi\nthere".into()).title(), "Hi");
```

## E0277 with "cannot be sent between threads safely"

Something that is not `Send` is alive across an `.await` in a spawned task. The note `has type ... which is not Send` names it.

- `MutexGuard` from std: end it before the await with a block or a small function that does the locked work. Calling `drop(guard)` often is not enough for the compiler.
- `Rc`, `RefCell`: use `Arc`, `Mutex`, or keep them out of async code.
- `Box<dyn Error>`: use `Box<dyn Error + Send + Sync>` or `anyhow::Error`.

```rust,compile_fail
# async fn save(_: u32) {}
fn needs_send(_: impl Send) {}
let m = std::sync::Arc::new(std::sync::Mutex::new(1));
needs_send(async move {
    let guard = m.lock().unwrap();
    save(*guard).await; // the guard is still alive here
});
```

```rust
# async fn save(_: u32) {}
fn needs_send(_: impl Send) {}
let m = std::sync::Arc::new(std::sync::Mutex::new(1));
needs_send(async move {
    let value = *m.lock().unwrap(); // copied out; the guard is gone
    save(value).await;
});
```

## E0277, other missing traits

- "`?` couldn't convert the error": add `#[from]` to your error enum, or `.map_err(...)`, or use `anyhow` in an application.
- "the trait `Handler` is not implemented" in axum: see `web-backend.md`. The cause is nearly always an argument or return type, not the function itself.
- "can't compare `&T` with `T`": dereference one side; do not clone.
- "the size cannot be known": you wrote `str`, `[T]` or `dyn Trait` without `&` or `Box`.

## E0432, E0433, E0425, E0599, E0061: the name or the arguments are wrong

You are probably remembering another version. Do not try variations:

1. `rustsure api <crate> <name>` shows what exists in the version in use.
2. The method exists but is "not found": import its trait. The compiler's `help:` names it.
3. The module exists in the docs but not here: turn on its cargo feature. `cargo add <crate> --features <name>` lists the valid ones when the name is wrong.
4. Two versions of one crate in the tree look like "expected `Foo`, found `Foo`". `cargo tree -d` shows them; use one version.

## E0038: not dyn compatible

A trait with generic methods or with methods that return `Self` cannot be `dyn`. If you know all the types, an `enum` is simpler and faster. If not, make the caller generic, or add `where Self: Sized` to the method that is in the way. `async fn` in a trait also rules out `dyn`; return `Pin<Box<dyn Future<Output = T> + Send + '_>>` instead.

## E0308: mismatched types

Find the side that is wrong. A missing `?`, a stray semicolon after the last expression and a forgotten `.await` cause most of these. Numbers: convert with `From` when it always fits and `try_from` when it may not.
