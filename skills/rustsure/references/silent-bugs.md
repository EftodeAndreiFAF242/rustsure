# Bugs that compile

Use this for review, and when a program builds but does the wrong thing. Each part shows the trap and the fix.

## Numbers

Overflow panics in debug builds and wraps in release builds, so tests can pass while production is wrong.

```rust
fn total_cents(price: u32, count: u32) -> Option<u32> {
    price.checked_mul(count) // None instead of a wrong total
}
assert_eq!(total_cents(5_000_000, 1_000), None);

// `as` never fails. It cuts bits, changes signs and saturates floats.
assert_eq!(300_u32 as u8, 44);
assert_eq!(-1_i32 as u32, 4_294_967_295);
assert_eq!(f64::NAN as i32, 0);
assert!(u8::try_from(300_u32).is_err());
```

`usize` subtraction is the most common case: `items.len() - 1` on an empty list panics or becomes 18 quintillion. Use `checked_sub`, `saturating_sub`, or methods that need no index (`last()`, `split_last()`, `windows(2)`).

Division rounds toward zero, unlike Python:

```rust
assert_eq!((-7 / 2, -7 % 2), (-3, -1));
assert_eq!((-7_i32).div_euclid(2), -4);
assert_eq!((-7_i32).rem_euclid(2), 1);
```

Floats: `NaN != NaN`, so `partial_cmp().unwrap()` panics on NaN and sorting needs `total_cmp`. Never keep money in `f64`; use integer cents or `rust_decimal`.

```rust
let mut v = vec![2.0, f64::NAN, 1.0];
v.sort_by(f64::total_cmp);
assert_eq!(v[0], 1.0);
```

`Duration - Duration` panics when the result is negative; use `saturating_sub` or `checked_sub`. Measure elapsed time with `Instant`; `SystemTime` can jump backwards.

## Text

```rust
let s = "naïve 🦀";
assert_eq!(s.len(), 11); // bytes
assert_eq!(s.chars().count(), 7);
assert!(s.get(..3).is_none()); // `&s[..3]` would panic: it cuts the ï in half

fn shorten(s: &str, max_chars: usize) -> &str {
    s.char_indices().nth(max_chars).map_or(s, |(at, _)| &s[..at])
}
assert_eq!(shorten(s, 3), "naï");
```

- One visible character can be several `char`s (flags, family emoji, e + accent). For cursors and visible lengths use the `unicode-segmentation` crate.
- `read_line` keeps the line ending. `lines()` removes `\n` and `\r\n`.
- `to_lowercase()` can change the length, so do not reuse byte positions from the original.
- `"".split(',')` gives one empty item, not zero items.

## Collections and iterators

- `HashMap` and `HashSet` have a random order on each run. Tests that compare their printed output are flaky.
- `zip` stops at the shorter side without a word. Compare the lengths first if they must match.
- Iterators are lazy: `v.iter().map(save);` does nothing. The compiler warns; do not silence it.
- `sort_unstable` may reorder equal items. Use `sort` when the order among equals matters.
- `dedup()` removes only neighbours that are equal. Sort first.
- `chunks_exact` leaves out the rest; read `remainder()`.

Errors in a list, two different meanings:

```rust
let input = ["1", "x", "3"];
let all: Result<Vec<i32>, _> = input.iter().map(|s| s.parse::<i32>()).collect();
assert!(all.is_err()); // one bad item fails everything

let (good, bad): (Vec<_>, Vec<_>) = input.iter().map(|s| s.parse::<i32>()).partition(Result::is_ok);
assert_eq!((good.len(), bad.len()), (2, 1)); // keep the good ones and report the bad ones
```

## Locks and shared state

A guard made inside a `match` or `for` header lives until the end of the whole block:

```rust
use std::sync::Mutex;

let state = Mutex::new(vec![1, 2, 3]);

// Deadlock: `for x in state.lock().unwrap().iter() { state.lock() ... }`
let snapshot = state.lock().unwrap().clone(); // the guard ends here
for x in snapshot {
    state.lock().unwrap().push(x * 10);
}
assert_eq!(state.lock().unwrap().len(), 6);
```

- `let _ = lock.lock()` drops the guard at once and protects nothing. `let _guard = ...` keeps it.
- Two locks taken in different orders in two places will deadlock some day. Pick one order.
- Check and act under the same lock. `if !map.lock().unwrap().contains_key(k) { map.lock().unwrap().insert(..) }` has a gap; use `entry()` under one guard.
- `Arc` cycles never get freed. Use `Weak` for the pointer back to the parent.
- `Ordering::Relaxed` is right for counters only. If one atomic says "the other data is ready", use `Release` to store and `Acquire` to load.

## Files, paths, processes

- `BufWriter` swallows errors when it is dropped. End with `flush()?`.
- `File::create` empties the file at once. To replace a file safely, write a temporary file in the same folder and `rename` it.
- `Path::join` with an absolute path throws the base away, and `..` stays in. For paths that come from users:

```rust
use std::path::{Component, Path, PathBuf};

fn inside(base: &Path, user: &str) -> Option<PathBuf> {
    let user = Path::new(user);
    user.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| base.join(user))
}
assert!(inside(Path::new("/data"), "a/b.txt").is_some());
assert!(inside(Path::new("/data"), "../etc/passwd").is_none());
assert!(inside(Path::new("/data"), "/etc/passwd").is_none());
```

  Symbolic links inside the base can still lead out. If users can create links, compare `canonicalize()` results too.
- `Command::output()` succeeds when the program starts. Check `status.success()` as well.
- `std::process::exit` runs no destructors: buffers are not flushed and temporary files stay.

## Drop order

Local variables drop in reverse order; struct fields drop from top to bottom. A `TempDir` in a field above the file handle that uses it is deleted first, and on Windows that fails.

## Serde

- A missing `Option` field becomes `None`, but a misspelled field is ignored. Use `#[serde(deny_unknown_fields)]` for config files and requests.
- `#[serde(untagged)]` tries the variants from top to bottom and takes the first that fits. Put the most specific first.
- `#[serde(default)]` hides a missing value that you may want to report.
- `u64` values above 2^53 lose digits in JavaScript clients. Send them as strings.
