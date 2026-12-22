# Ports from Python and TypeScript

<p>
<picture>
  <source media="(prefers-color-scheme: light)" srcset="port-light.svg">
  <img alt="The same division, two answers. In Python, -7 // 2 is -4. In Rust, -7 / 2 is -3." src="port-dark.svg" width="100%">
</picture>
</p>

In Python, `-7 // 2` is `-4`. In Rust, `-7 / 2` is `-3`. The port compiles, Clippy is clean, and the answer is wrong.

`rustsure original` asks the old program. It works in three steps:

1. The first run writes a short script. Add a few calls of the old functions to it.
2. The next run adds unusual input, such as negative numbers, empty text and halves, and starts the old program.
3. The real answers become Rust tests, in `tests/original_behaviour.rs`.

```console
$ rustsure original
23 answers of the original program are now tests in tests/original_behaviour.rs

$ cargo test
boxes(-7, 2) gives (-3, -1), the original gives (-4, 1)
money(0.125) gives "0.13", the original gives "0.12"
money(-0.5) gives "0.-50", the original gives "-0.50"
...
```

No AI writes these tests, so they cannot repeat the agent's mistakes.

## Is it safe to run the old program?

rustsure first looks for calls that delete, write, send or use a database. If it finds one, it does not run the program. It can overlook something, so you can also decide yourself: `--original no` never runs it, `--original yes` always does.

It needs `python` or `node`.

## More

The agent gets a list of the differences between the languages: [Python](../skills/rustsure/references/port-from-python.md), [TypeScript](../skills/rustsure/references/port-from-typescript.md). It is worth reading for people too.
