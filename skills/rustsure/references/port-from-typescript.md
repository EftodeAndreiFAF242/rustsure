# Port from TypeScript or JavaScript

The types help, but they are promises, not checks: values from JSON, `any` and `as` may not match them. The behaviour at run time is JavaScript's, and that is what you port.

## Most often wrong

- **`Math.round`** takes ties up, so -2.5 becomes -2. `f64::round` gives -3. Use `js_round` below.
- **Text length and positions** count UTF-16 units. `chars().count()` is different for every emoji.
- **`sort()` without a comparator** sorts as text, also numbers.
- **Text to number.** `Number("")` is 0, and `parseInt("42px")` is 42. Rust's `parse` refuses both, but accepts `inf` and `nan`, which JavaScript does not.
- **`a || b` and `if (x)`** treat `0`, `""` and `NaN` as missing. `NaN || 0` is 0.
- **Order of object keys.** Keys that look like integers come first.
- **Tests from your own head.** They repeat your assumption. Run the original with `node` and copy what it prints.

## Order of work

1. Turn the interfaces into structs and the unions into enums. Decide at every `?` and `| null` what missing means. Write the signatures, with `todo!()` as the body.
2. **Ask the original.** `rustsure original` writes a short script. Add calls that hit every branch, and run it again. It adds unusual input by itself (negative, empty, `NaN`, emoji) and turns the answers into `tests/original_behaviour.rs`. If there is a test suite, port it as well.
3. Port leaf functions first and compare after each one.
4. Compare both versions on random input (see `testing.md`).
5. List the differences you leave in, and why.

## Same look, different result

| TypeScript | In Rust |
|---|---|
| `number` is `f64` | choose: `i64`/`u32` for counts and ids, `f64` for measures. `x / 2` on odd integers gives .5 in JS and cuts in Rust |
| `a % b` | same sign rule as Rust. No change needed |
| `x \| 0`, `~~x`, `x >>> 0`, `<<` | work on 32 bits and wrap: go through `as i64 as i32`, then `wrapping_` operations |
| `Math.round(-2.5) === -2` | `f64::round` gives -3. Use `js_round` below |
| `s.length`, `s[i]`, `s.slice` count UTF-16 units | use `encode_utf16()` where the number is visible or stored. `"🦀".length === 2` |
| `slice(-3)`, `substring(5, 2)` never throw | `slice` counts negative positions from the end; `substring` swaps its arguments and treats negatives as 0 |
| `[10, 9, 1].sort()` gives `[1, 10, 9]` | sorts as text, by UTF-16 units, when there is no comparator |
| `sort((a, b) => a - b)` | stable, like `sort_by`. Use `total_cmp` for floats |
| `localeCompare` | not the order of `str::cmp`. Use `icu_collator`, or agree on a simpler order |
| `undefined`, `null` and a missing key | `Option` merges them. For PATCH requests use `Option<Option<T>>`, see below |
| `a \|\| b` | replaces `0`, `""`, `NaN` and `false` too. `a ?? b` is `unwrap_or` |
| object keys that look like integers come first, in ascending order; then insertion order | `IndexMap` keeps insertion order only. Sort integer-like keys first if the output shows them |
| `Map` and `Set` keep insertion order | `IndexMap`, `IndexSet` |
| `JSON.stringify(1.0)` is `1`; `NaN` becomes `null`; `undefined` fields vanish | `serde_json` writes `1.0`. Use integers, and `skip_serializing_if = "Option::is_none"` |
| `parseInt("42px") === 42`, `Number("") === 0` | `parse` fails on both. Decide what the program needs |
| `arr[99]` is `undefined` | panics. Use `get` |
| `arr.map(f)` calls `f` now | iterators run only when consumed |
| objects and arrays are shared by reference | Rust moves or copies. Look for code that relies on two names for one object |
| `str.replace("a", "b")` replaces the first only | `replacen(.., 1)`. `replaceAll` is `replace` |
| `new Date(2024, 0, 31)`: months from 0, local time | use `jiff`; check every `getMonth()` |
| regex with look-around or back-references | the `regex` crate has neither. Use `fancy-regex` |

```rust
fn js_round(x: f64) -> f64 {
    // not `(x + 0.5).floor()`: the addition itself rounds, and 0.49999999999999994 becomes 1
    let down = x.floor();
    if x - down >= 0.5 { down + 1.0 } else { down }
}
assert_eq!(js_round(0.49999999999999994), 0.0);
assert_eq!((js_round(-2.5), js_round(2.5), (-2.5_f64).round()), (-2.0, 3.0, -3.0));

fn js_length(s: &str) -> usize { s.encode_utf16().count() }
assert_eq!((js_length("🦀"), "🦀".len(), "🦀".chars().count()), (2, 4, 1));

fn js_default_sort(items: &mut [i64]) {
    items.sort_by_cached_key(|n| n.to_string()); // digits and '-' sort the same in UTF-16
}
let mut v = [10, 9, 1];
js_default_sort(&mut v);
assert_eq!(v, [1, 10, 9]);

fn js_to_int32(x: f64) -> i32 {
    // `x | 0`: modulo 2^32, unlike `as i32`, which stops at the limits
    if x.is_finite() { x.trunc().rem_euclid(4_294_967_296.0) as u32 as i32 } else { 0 }
}
assert_eq!((js_to_int32(4_294_967_297.0), js_to_int32(-1.5), js_to_int32(2_147_483_648.0)), (1, -1, i32::MIN));
```

## Types

Tagged unions map exactly:

```rust
use serde::{Deserialize, Serialize};

// type Event = { type: "click"; x: number } | { type: "keyPress"; key: string }
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Event {
    Click { x: f64 },
    KeyPress { key: String },
}
let e: Event = serde_json::from_str(r#"{"type":"keyPress","key":"a"}"#).unwrap();
assert_eq!(e, Event::KeyPress { key: "a".into() });
```

Missing or null, when the difference counts:

```rust
use serde::{Deserialize, Deserializer};

#[derive(Deserialize)]
struct Patch {
    /// None: leave it. Some(None): clear it. Some(Some(x)): set it.
    #[serde(default, deserialize_with = "present")]
    note: Option<Option<String>>,
}
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(d).map(Some)
}
let read = |s: &str| serde_json::from_str::<Patch>(s).unwrap().note;
assert_eq!(read("{}"), None);
assert_eq!(read(r#"{"note":null}"#), Some(None));
assert_eq!(read(r#"{"note":"x"}"#), Some(Some("x".into())));
```

`Partial<T>`: a separate struct of `Option`s. `Record<string, T>`: `HashMap` or `IndexMap`. String unions: an enum with `rename_all`. `any` and `unknown`: `serde_json::Value`, only until you know the shape. Ids above 2^53 arrive as strings; keep them so in JSON.

## Async

- A promise starts at once. A Rust future does nothing until it is awaited or spawned. `const p = f(); ... await p` that relies on running early needs `tokio::spawn` or `join!`.
- `Promise.all` is `try_join!` or `try_join_all`. `Promise.allSettled` is `join_all` over `Result`s. `Promise.race` is `select!`, but there the losers are cancelled; promises keep running.
- JavaScript never runs two callbacks at the same time. Code between two awaits was safe without a lock; on a tokio thread pool it is not. Look at each shared variable.
- An endless `setInterval` is a spawned loop with `tokio::time::interval` and a `CancellationToken`.

## Errors

`throw` becomes `Err`. Find where the original catches: that is where the type must tell failures apart. `catch {}` that hides an error stays the same in behaviour; log it and mention it in your report. A rejected promise that nobody handles stops Node; the error of a spawned task stays silent.

## Libraries

| npm | Rust |
|---|---|
| express, fastify, hono, nest | `axum` |
| zod | `serde` for the shape, a `parse` function for the rules |
| prisma, drizzle, knex | `sqlx` |
| axios, fetch | `reqwest` |
| commander, yargs | `clap` |
| date-fns, luxon | `jiff` |
| vitest, jest | `cargo test`, `insta` for snapshots |
| ws, socket.io | `axum::extract::ws`, `tokio-tungstenite` |
| bullmq | no equal. A table with `FOR UPDATE SKIP LOCKED`, or `apalis` |

To keep the front end in TypeScript, generate its types from the Rust structs with `ts-rs` or an OpenAPI document from `utoipa`. To use Rust from Node, build a module with `napi-rs`; for the browser, `wasm-bindgen`.
