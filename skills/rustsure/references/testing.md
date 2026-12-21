# Testing: choose the tool by the risk

| Risk | Tool |
|---|---|
| wrong result for a known case | `#[test]` with a table of inputs and results |
| wrong result for a case nobody thought of | `proptest` |
| differs from the original it was ported from | recorded cases, then both programs on random input |
| large text or JSON output changes | `insta` snapshots |
| the parts work, the whole does not | `tests/` folder: the router with `oneshot`, the binary with `assert_cmd` |
| timing, timeouts, retries | `#[tokio::test(start_paused = true)]` |
| data race in your own atomics or lock-free code | `loom` |
| undefined behaviour | `cargo +nightly miri test` |
| crash on hostile input (parsers, protocols) | `cargo fuzz` |
| tests that pass whatever the code does | `cargo mutants` |
| a public API breaks its users | `cargo semver-checks` |

## A test has to be able to fail

Break the code on purpose and watch the test go red. Take the expected value from the requirement or from the original program, never from the output of the code under test.

```rust
fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let factor = match unit.trim() {
        "" | "B" => 1,
        "K" => 1 << 10,
        "M" => 1 << 20,
        _ => return None,
    };
    number.parse::<u64>().ok()?.checked_mul(factor)
}

for (input, expected) in [
    ("10", Some(10)),
    (" 2 K ", Some(2048)),
    ("", None),
    ("K", None),
    ("-1", None),
    ("1.5M", None),
    ("18446744073709551615K", None), // does not fit in u64
] {
    assert_eq!(parse_size(input), expected, "input: {input:?}");
}
```

Name the input in the message, or a red test in a loop tells you nothing.

## Properties

Look for a rule that always holds: decoding undoes encoding, sorting twice equals sorting once, the fast version equals the slow one, no input makes it panic.

```rust
use proptest::prelude::*;

fn encode(data: &[u8]) -> Vec<(u8, u8)> {
    let mut out: Vec<(u8, u8)> = Vec::new();
    for &b in data {
        match out.last_mut() {
            Some((value, n)) if *value == b && *n < u8::MAX => *n += 1,
            _ => out.push((b, 1)),
        }
    }
    out
}
fn decode(runs: &[(u8, u8)]) -> Vec<u8> {
    runs.iter().flat_map(|&(b, n)| std::iter::repeat_n(b, n.into())).collect()
}

proptest!(|(data in prop::collection::vec(0..3_u8, 0..600))| {
    prop_assert_eq!(decode(&encode(&data)), data);
});
```

Commit the `proptest-regressions` folder; it holds the failures found so far.

## Compare with the original

For a port, let the old program judge the new one. Write random inputs to a file, one per line. Run both programs on it. Compare the outputs line by line and print the first input that differs. A few thousand lines take seconds and find more than an hour of reading. Keep every difference you find as a normal test.

## Concurrency

- Do not test with `sleep`. Wait for an event: a channel, a `Barrier`, a joined handle.
- To prove "only one wins", start many tasks behind a `Barrier`, then count the winners.
- Give each test its own database, folder and port (`127.0.0.1:0`). Tests in one file run at the same time.
- `std::env::set_var` affects all threads and is `unsafe` in edition 2024. Pass settings as arguments instead.

## Mocks

Use the real thing when it is fast: a temporary folder, SQLite in memory, a local server (`wiremock`). For a clock or a payment service, write a small trait and a fake by hand. Tests full of mocks check the mocks.
