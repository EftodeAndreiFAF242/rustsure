# Ports from Python and TypeScript

<p>
<picture>
  <source media="(prefers-color-scheme: light)" srcset="port-light.svg">
  <img alt="The same division, two answers. In Python, -7 // 2 is -4. In Rust, -7 / 2 is -3." src="port-dark.svg" width="100%">
</picture>
</p>

In Python, `-7 // 2` is `-4`. In Rust, `-7 / 2` is `-3`. The port compiles, Clippy is clean, and the answer is wrong.

`rustsure original` asks the old program. It can be Python, TypeScript or JavaScript.

**1.** The first run writes a short script into `target/rustsure`. Add a few calls of the old functions to it:

```python
from stock import boxes, money

show("boxes", boxes, 7, 2)
show("money", money, 0.5)
show("money", money, 2.5)
```

**2.** The next run starts the old program with these calls. It adds unusual input, such as negative numbers, empty text and halves.

**3.** The real answers become Rust tests, in `tests/original_behaviour.rs`:

```console
$ rustsure original
...
22 answers of the original program are now tests in tests/original_behaviour.rs
NOT compared with the original:
  boxes: 1 of 11 calls, the original ends with an error, and the port returns no `Result`
`cargo test --test original_behaviour` compares the port with them.

$ cargo test
...
boxes(-7, 2) gives (-3, -1), the original gives (-4, 1)
money(-0.5) gives "0.-50", the original gives "-0.50"
money(0.125) gives "0.13", the original gives "0.12"
...
```

No AI writes these tests, so they cannot repeat the agent's mistakes.

## What is compared

The tests call the public functions of your library, so the port needs a `src/lib.rs`. The names may follow the rules of Rust: `totalPrice` is found as `total_price`. The bodies can still be `todo!()`.

- Decimal numbers may differ in the last digits, because the order of a sum may.
- Where the original ends with an error, a port that returns a `Result` has to give an `Err`. The text of the error is not compared.
- What a function prints is not compared, and neither is a change of its input.
- An answer that is different the second time, for example a random number, is not compared.

The list under `NOT compared with the original` names every function and call that is left out, and the reason. Look at it: a green test says nothing about them.

Some calls need a little help in the script:

- **A method of a class:** write a small function that creates the object, calls the method and returns the answer.
- **A function that remembers its calls**, such as a counter: use `once(...)` in place of `show(...)`.

If a call can never happen in your program, delete its line from the tests. The next run leaves it out too. Put your own tests into another file, because this one is written again.

## Is it safe to run the old program?

There are two checks:

1. Before the start, rustsure looks in the code for calls that delete, write, send or use a database. If it finds one, it does not run the program.
2. While the program runs, the same things are stopped before they happen. The message names the file and the line.

This is a safety net and not a sandbox: do not run a program that you do not trust. You can also decide yourself. `--original no` never runs the program. `--original yes` always does, and switches both checks off.

A call that does not end is stopped after 10 seconds, and all calls together after 60 seconds.

It needs `python` 3.8 or newer, or `node` 22.15, 23.5 or newer. If the project has a `.venv`, its Python is used.

## More

The agent gets a list of the differences between the languages: [Python](../skills/rustsure/references/port-from-python.md), [TypeScript](../skills/rustsure/references/port-from-typescript.md). It is worth reading for people too.
