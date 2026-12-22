# async.md

- **A blocking call in a task** (`std::fs`, `std::thread::sleep`, hashing, long loops) stops every other task on that thread.
- **A lock held over an `.await`**, also a hidden one in the head of a `match` or `if let`.
- **A caller that goes away drops its future** at the last `.await`. Work that others wait for, or that must finish, belongs in its own task.
- **A panic in a spawned task is silent.** Await the `JoinHandle` and handle its error, or the ones who wait for the result wait for ever.
- **One task per item** of a list whose size you do not control. Set a limit.
- **`select!` loops that never end**, because one branch only waits.

# cli.md

- **A closed pipe** (`tool | head`): `println!` panics. Use `writeln!` and treat `BrokenPipe` as a normal end.
- **Half a result.** On an error, the exit code is not 0, the message goes to stderr, and stdout does not look like a complete answer.
- **Lost output.** `BufWriter` hides errors when it is dropped. Call `flush()?`.
- **Money and other exact amounts in `f64`.** Add integers, with `checked_add`.
- **Line numbers in messages** are wrong as soon as a quoted field spans lines. Ask the parser for the position.

# low-level.md

- **A `// SAFETY:` comment that says "this is safe".** It has to answer every point of the function's `# Safety` section.
- **Edge sizes.** Zero-sized types, zero capacity and an overflow in `len * size` break hand-written containers.
- **A panic in the middle.** `clone`, `drop` or a closure from the caller can panic. The value must not be dropped twice after that.
- **`unsafe impl Send` or `Sync` without a bound on `T`.**
- **Trusting tests.** Undefined behaviour passes tests. Run Miri.

# port-from-python.md

- **`//` and `%` with negative numbers.** Use `div_euclid` and `rem_euclid` for a positive divisor.
- **`round()`.** Python rounds the exact binary value and takes ties to even. Use `round_ties_even`, or `format!("{x:.2}").parse()` for decimals. `(x * 100.0).round() / 100.0` is wrong.
- **Text positions.** Python counts characters, Rust counts bytes, and a slice outside the range is no error in Python.
- **Order.** A dict keeps insertion order, a `HashMap` does not. `max` returns the first maximum, `max_by_key` the last.
- **Input.** `int()` accepts spaces, a sign and `1_000`; `parse` accepts only the sign.
- **Tests from your own head.** They repeat your assumption. Run the original and copy what it prints.

# port-from-typescript.md

- **`Math.round`** takes ties up, so -2.5 becomes -2. `f64::round` gives -3. Use `js_round` below.
- **Text length and positions** count UTF-16 units. `chars().count()` is different for every emoji.
- **`sort()` without a comparator** sorts as text, also numbers.
- **Text to number.** `Number("")` is 0, and `parseInt("42px")` is 42. Rust's `parse` refuses both, but accepts `inf` and `nan`, which JavaScript does not.
- **`a || b` and `if (x)`** treat `0`, `""` and `NaN` as missing. `NaN || 0` is 0.
- **Order of object keys.** Keys that look like integers come first.
- **Tests from your own head.** They repeat your assumption. Run the original with `node` and copy what it prints.

# web-backend.md

- **Read, decide, write in separate statements.** Two requests at the same moment both pass the check: the last item is sold twice, a balance goes below zero. Decide inside one SQL statement, let a `UNIQUE` constraint decide, or take the write lock first (see Database). A plain transaction does not prevent it.
- **Not testing that.** Send the same request 20 times at once and count the successes.
- **Wrong status.** A missing row is 404, a duplicate 409, bad input 422. A 500 is only for our own faults, and its cause goes to the log, not to the client.
- **A list without limits.** Page it, and cap the page size at both ends: in SQLite `LIMIT -1` means everything.
- **Old names from memory.** See the table of versions below, and use `rustsure api`.
