# Port from Python

A port is right when it does what the original does, including the odd parts. Do not improve and port in the same step.

## Most often wrong

- **`//` and `%` with negative numbers.** Use `div_euclid` and `rem_euclid` for a positive divisor.
- **`round()`.** Python rounds the exact binary value and takes ties to even. Use `round_ties_even`, or `format!("{x:.2}").parse()` for decimals. `(x * 100.0).round() / 100.0` is wrong.
- **Text positions.** Python counts characters, Rust counts bytes, and a slice outside the range is no error in Python.
- **Order.** A dict keeps insertion order, a `HashMap` does not. `max` returns the first maximum, `max_by_key` the last.
- **Input.** `int()` accepts spaces, a sign and `1_000`; `parse` accepts only the sign.
- **Tests from your own head.** They repeat your assumption. Run the original and copy what it prints.

## Order of work

1. **Write the signatures** in the library, with `todo!()` as the body.
2. **Ask the original.** `rustsure original` writes a short script. Add calls that hit every branch, and run it again. It adds unusual input by itself (negative, empty, halves, accents, `1_000`) and turns the answers into `tests/original_behaviour.rs`. These tests fail now; that is the goal to reach. For what does not fit into them, such as files or output, save input and output yourself and replay them.
3. Port leaf functions first, then what calls them. Compare after each.
4. Run both versions on random input and compare (see `testing.md`). This finds what you did not think of.
5. Write down every difference you leave in, and why.
6. Only then make it idiomatic or faster, with the tests as a net.

If only one slow function matters, do not port the program. Write that function in Rust and call it from Python with `pyo3` and `maturin`.

## Same look, different result

| Python | In Rust |
|---|---|
| `-7 // 2 == -4`, `-7 % 3 == 2` | `/` gives -3 and `%` gives -1. For a positive divisor use `div_euclid` and `rem_euclid`. For a negative one, see below |
| `round(2.5) == 2` | `f64::round` gives 3. Use `round_ties_even` |
| `round(x, 2)` | rounds the exact binary value. `(x * 100.0).round() / 100.0` differs, for example for 2.675 and 1.005. Use `format!("{x:.2}").parse()` |
| ints never overflow | choose `i64`, use `checked_` operations, or use `num-bigint`. Ask how large values get |
| `len(s)`, `s[i]`, `s[a:b]` count code points | `len()` counts bytes. Use `chars()`; for many accesses collect a `Vec<char>` |
| `s[-3:]`, `s[:100]` never fail | slices panic outside the range. Use `get`, `saturating_sub`, `min` |
| `s.split()` | `split_whitespace()`. But `s.split(" ")` is `split(' ')` and keeps empty parts |
| `s.strip("ab")` removes any of these characters | `trim_matches(['a', 'b'])` |
| `s.title()`, `s.capitalize()` | not in std; write it and test it on `"they're"`, which becomes `"They'Re"` |
| dict keeps insertion order | `HashMap` does not. Use `IndexMap`, or `BTreeMap` for sorted keys |
| `Counter.most_common()`: equal counts in first-seen order | sort by count only with the stable `sort_by`, starting from first-seen order |
| `sorted()` is stable | `sort_by_key` is stable; `sort_unstable` is not |
| `max(items, key=f)` returns the first maximum | `max_by_key` returns the **last**. `min_by_key` returns the first, like Python |
| `if x:` is false for `0`, `""`, `[]`, `None` | write which of these you mean |
| `x or default` replaces `0` and `""` too | `unwrap_or` replaces only `None` |
| `True == 1`, `1 == 1.0` as dict keys | separate types in Rust. Look at mixed keys |
| `int(" 42 ")`, `int("1_000")` work | `parse` rejects both. Trim, and decide about `_` |
| `float("inf")`, `float("nan")` work | they work in Rust too; reject them if they make no sense |
| `str(1.0) == "1.0"`, `str(1e16) == "1e+16"` | `{}` prints `1` and `10000000000000000`. `{:?}` prints `1.0` and `1e16` |
| `json.dumps` writes `", "` and `": "` and escapes non-ASCII | `serde_json` writes compact UTF-8. Matters when bytes are hashed or compared |
| `datetime.now()` has no time zone | decide: `jiff::Zoned` or `Timestamp`. Say what you chose |
| `open(path)` uses the system encoding before Python 3.15, then UTF-8, and turns `\r\n` into `\n` | Rust reads UTF-8 and keeps `\r`. `lines()` removes it |
| `re` has look-around and back-references | `regex` has neither. Use `fancy-regex`, or restructure. `\d` matches all Unicode digits in both |
| default arguments are created once | a mutable default is shared between calls; check if the original relies on it |
| generators run lazily | iterators do too. A `Vec` changes when side effects happen and how much memory is used |

Checked by the test suite of this skill:

```rust
fn py_floordiv(a: i64, b: i64) -> i64 {
    let q = a / b;
    if a % b != 0 && (a < 0) != (b < 0) { q - 1 } else { q }
}
fn py_mod(a: i64, b: i64) -> i64 {
    let r = a % b;
    if r != 0 && (r < 0) != (b < 0) { r + b } else { r }
}
assert_eq!((py_floordiv(-7, 2), py_mod(-7, 3)), (-4, 2));
assert_eq!((py_floordiv(7, -2), py_mod(7, -3)), (-4, -2));

fn py_round(x: f64, digits: usize) -> f64 {
    format!("{x:.digits$}").parse().unwrap_or(x)
}
assert_eq!(2.5_f64.round_ties_even(), 2.0);
assert_eq!((py_round(2.675, 2), py_round(1.005, 2), py_round(0.125, 2)), (2.67, 1.0, 0.12));

/// `s[start:end]` with Python's rules for negative and too large positions.
fn py_slice(s: &str, start: isize, end: isize) -> String {
    let n = s.chars().count() as isize;
    let fix = |i: isize| if i < 0 { (i + n).max(0) } else { i.min(n) };
    let (a, b) = (fix(start), fix(end));
    s.chars().skip(a as usize).take((b - a).max(0) as usize).collect()
}
assert_eq!(py_slice("héllo", -3, 100), "llo");

let words = ["bb", "a", "cc"];
assert_eq!(words.iter().max_by_key(|w| w.len()), Some(&"cc")); // Python: "bb"
assert_eq!(words.iter().rev().max_by_key(|w| w.len()), Some(&"bb")); // first maximum
```

## Exceptions

List what each function can raise and what its callers catch. Then:

- `except KeyError: default` becomes `get(..).unwrap_or(..)`.
- An exception that callers handle becomes an enum variant.
- An exception that ends the program becomes `anyhow` with context.
- `except Exception: pass` hides errors. Keep the behaviour, log it, and mention it in your report.
- `finally` and `with` become `Drop`; for files and guards this happens by itself.

## Libraries

| Python | Rust |
|---|---|
| requests, httpx | `reqwest` |
| FastAPI, Flask | `axum` |
| pydantic | `serde` for the shape, a `parse` function for the rules |
| argparse, click | `clap` |
| SQLAlchemy | `sqlx`, or `diesel` / `sea-orm` for an ORM |
| pandas | `polars` |
| numpy | `ndarray` |
| asyncio | `tokio`. A coroutine starts at `await` in both; `create_task` is `tokio::spawn` |
| multiprocessing | `rayon` |
| pytest | `cargo test`, `rstest` for parameters |
| logging | `tracing` |
| decimal | `rust_decimal` (96-bit), `bigdecimal` for more digits |

## Classes

A class with data only: a struct. Inheritance used to share code: a function or a field. Inheritance used to choose behaviour: an enum, or a trait if others add types. `__eq__` and `__hash__`: derive them, but check whether the original compares all fields. `**kwargs`: a struct with `Default`.
