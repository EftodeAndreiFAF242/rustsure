# Performance

## Measure first

1. Build with `--release`. Debug builds are often 10 to 100 times slower, and numbers from them mean nothing.
2. Get one number for the real task (`hyperfine`, or a `criterion` bench) and write it down.
3. Find the hot spot: `samply record ./target/release/app`, or `cargo flamegraph`. Set `debug = "line-tables-only"` in the release profile to see names.
4. Change one thing and measure again. Take the change back if the number does not move.

Report before, after and how you measured. Without these there is no speed-up.

## Usual causes, most frequent first

| Cause | Fix |
|---|---|
| work inside a loop that belongs outside: compiling a regex, opening a file, a query per row | move it out; `LazyLock<Regex>`; one query for all rows |
| wrong structure: `Vec::contains` in a loop, `remove(0)` | `HashSet`, `VecDeque`, or sort and search |
| no buffer around files and sockets | `BufReader`, `BufWriter`, `stdout().lock()` |
| clones of large data | borrow, move, or `Arc` |
| a new `String` or `Vec` for each step | reuse one: `clear()`, `write!` into it, `read_line` into the same buffer |
| growing step by step | `with_capacity`, `extend` |
| `collect()` only to loop again | keep the iterator |
| one core busy, the others idle | `rayon`: `par_iter()` for independent work above about a millisecond in total |
| the default hasher with small keys in a very hot map | `rustc-hash` or `ahash`; not for keys an attacker chooses |

```rust
use std::io::BufRead;

/// Longest line in bytes, with one buffer for the whole input.
fn longest(mut input: impl BufRead) -> std::io::Result<usize> {
    let mut line = String::new();
    let mut longest = 0;
    while input.read_line(&mut line)? > 0 {
        longest = longest.max(line.trim_end_matches(['\r', '\n']).len());
        line.clear(); // read_line appends
    }
    Ok(longest)
}
assert_eq!(longest("ab\nabcd\r\n".as_bytes()).unwrap(), 4);
```

## Release profile

```toml
[profile.release]
lto = "thin"        # "fat" is a little faster and builds much longer
codegen-units = 1
panic = "abort"     # only if nothing relies on catch_unwind; a panicking task then ends the process
```

`target-cpu=native` makes a binary that may crash on other machines. Use it only for programs that stay where they are built.

## Benchmarks that do not lie

- `std::hint::black_box` around inputs and results, or the compiler removes the work.
- Use data of the real size and shape. Ten items fit in the cache; ten million do not.
- Compare on a quiet machine, more than once. Differences under about 3 percent are noise.

## Slow builds

`cargo build --timings` shows what takes long. Usual gains: fewer features (`default-features = false`), a faster linker, splitting one large crate, and `cargo check` instead of `cargo build` while you work.
