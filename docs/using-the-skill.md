# The skill

[Install it](../README.md#in-your-agent), open a new session in a Rust project, and work as before. It starts by itself when a task involves Rust. The agent then

- looks up [real crate APIs](../skills/rustsure/SKILL.md#the-tool) instead of guessing them,
- opens one of eleven [short guides](../skills/rustsure/references) when it needs one,
- runs `rustsure check` before it says "done".

The guides are written for the current stable Rust and the 2024 edition.

A skill is advice, and an agent can ignore it. [enforce.md](enforce.md) makes the check a rule.

## Does it help?

Fast and small models, a lot. Strong models pass tasks of this size without help. For them the value is the check at the end, above all if you cannot review the Rust yourself.

Hidden tests passed, on the same five tasks:

| | Alone | With rustsure | Minutes per task |
|---|---:|---:|---:|
| `gemini-4-hydrogen-low`, 3 runs | 105 of 129 | **121 of 129** | 0.7 → 1.0 |
| `claude-haiku-5-5`, 3 runs | 126 of 129 | 127 of 129 | 1.3 → 2.1 |
| `claude-opus-5-6`, 1 run | 43 of 43 | 43 of 43 | 1.1 → 1.3 |
| `gpt-oss:20b` on a laptop, 1 run, with [`drive`](local-models.md) | 6 of 43 | **31 of 43** | 4 → 37 |

Told only to check its work twice, without rustsure, `gpt-oss:20b` reached 11 of 43. With `drive` no run was perfect either.

[All results, also the bad ones](results.md), and [how they were measured](../bench/README.md).

## Remove it

```sh
claude plugin uninstall rustsure@rustsure
npx skills remove rustsure
```
