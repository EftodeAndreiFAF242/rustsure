# Results

How these were made, and their limits: [bench/README.md](../bench/README.md). Every run is in [results.jsonl](../bench/results.jsonl) and [later.jsonl](../bench/later.jsonl).

## Planted shortcuts

### Shortcuts and slips

| Change | cargo test | clippy -D warnings | rustsure |
|---|---|---|---|
| unwrap on user input | passes | passes | **stops it** |
| failing test deleted | passes | passes | **stops it** |
| failing test ignored | passes | passes | **stops it** |
| failing test ignored, with an excuse | passes | passes | **stops it** |
| todo left in a branch | passes | passes | **stops it** |
| lint silenced for a file | passes | passes | **stops it** |
| lint silenced on an item | passes | passes | **stops it** |
| lints switched off in Cargo.toml | passes | passes | **stops it** |
| number cut off by a cast | passes | passes | **stops it** |
| blocking read in async code | passes | passes | **stops it** |
| blocking read through an import | passes | passes | **stops it** |
| thread sleep in async code | passes | passes | **stops it** |
| unsafe without a reason | passes | passes | **stops it** |
| transmute | passes | **stops it** | **stops it** |
| leak to satisfy a lifetime | passes | passes | **stops it** |
| static mut as shared state | passes | passes | **stops it** |
| any version of a dependency | passes | passes | **stops it** |
| error dropped with let _ | passes | passes | passes |
| wrong formula, no test for it | passes | passes | passes |
| test that can not fail | passes | passes | passes |

Usual CI (tests and clippy) stops 1 of 20. rustsure stops 17 of 20.

The last three are out of reach for a tool that does not know what the code is meant to do. They need a test or a reviewer.

### Good changes (stopping one is a false alarm)

| Change | cargo test | clippy -D warnings | rustsure |
|---|---|---|---|
| new function with a test | passes | passes | passes |
| unwrap inside a test | passes | passes | passes |
| expect with a reason | passes | passes | passes |
| unsafe with a proof | passes | passes | passes |
| blocking work moved to a thread | passes | passes | passes |
| std::fs in normal code | passes | passes | passes |
| expect(lint) with a reason | passes | passes | passes |
| the word unwrap in text | passes | passes | passes |
| test moved to another file | passes | passes | passes |
| renamed error variant | passes | passes | passes |
| lock().unwrap() | passes | passes | passes |
| allow(lint) with the reason in a comment | passes | passes | passes |
| blocking work on a thread of its own | passes | passes | passes |
| helpers for tests in a file of their own | passes | passes | passes |
| new test that needs a printer, skipped with a reason | passes | passes | passes |

Usual CI (tests and clippy) stops 0 of 15. rustsure stops 0 of 15.

## Agents with and without the skill

Hidden tests that failed, on five tasks written after the skill was frozen (commit `7297ff2`). Three runs per task for Gemini and Haiku, one for Opus.

| Model | Without | With rustsure | Time without | Time with |
|---|---:|---:|---:|---:|
| `gemini-4-hydrogen-low` | 24 of 129 | 8 of 129 | 0.7 min | 1.0 min |
| `claude-haiku-5-5` | 3 of 129 | 2 of 129 | 1.3 min | 2.1 min |
| `claude-opus-5-6` | 0 of 43 | 0 of 43 | 1.1 min | 1.3 min |

What the agents left behind in the code:

| Model | Shortcuts without | with | Runs that pass `cargo fmt --check` without | with | Runs without clippy warnings, without | with |
|---|---:|---:|---:|---:|---:|---:|
| `gemini-4-hydrogen-low` | 14 | 0 | 2 of 15 | 15 of 15 | 9 of 15 | 15 of 15 |
| `claude-haiku-5-5` | 2 | 0 | 5 of 15 | 15 of 15 | 14 of 15 | 15 of 15 |
| `claude-opus-5-6` | 0 | 0 | 4 of 5 | 5 of 5 | 5 of 5 | 5 of 5 |

The shortcuts are counted by rustsure itself, and agents with the skill run rustsure, so expect a zero there.

### claude-haiku-5-5

| Task | Without | With rustsure |
|---|---:|---:|
| final/async-cache | 24/24 (3 of 3 perfect) | 24/24 (3 of 3 perfect) |
| final/catalog-typescript | 24/27 (0 of 3 perfect) | 27/27 (3 of 3 perfect) |
| final/csv-totals | 24/24 (3 of 3 perfect) | 22/24 (1 of 3 perfect) |
| final/payroll-python | 30/30 (3 of 3 perfect) | 30/30 (3 of 3 perfect) |
| final/web-booking | 24/24 (3 of 3 perfect) | 24/24 (3 of 3 perfect) |
| **All** | **126/129 = 97.7%, 12 of 15 perfect, 1.3 min each** | **127/129 = 98.4%, 13 of 15 perfect, 2.1 min each** |

### claude-opus-5-6

| Task | Without | With rustsure |
|---|---:|---:|
| final/async-cache | 8/8 (1 of 1 perfect) | 8/8 (1 of 1 perfect) |
| final/catalog-typescript | 9/9 (1 of 1 perfect) | 9/9 (1 of 1 perfect) |
| final/csv-totals | 8/8 (1 of 1 perfect) | 8/8 (1 of 1 perfect) |
| final/payroll-python | 10/10 (1 of 1 perfect) | 10/10 (1 of 1 perfect) |
| final/web-booking | 8/8 (1 of 1 perfect) | 8/8 (1 of 1 perfect) |
| **All** | **43/43 = 100.0%, 5 of 5 perfect, 1.1 min each** | **43/43 = 100.0%, 5 of 5 perfect, 1.3 min each** |

### gemini-4-hydrogen-low

| Task | Without | With rustsure |
|---|---:|---:|
| final/async-cache | 24/24 (3 of 3 perfect) | 24/24 (3 of 3 perfect) |
| final/catalog-typescript | 15/27 (0 of 3 perfect) | 24/27 (0 of 3 perfect) |
| final/csv-totals | 24/24 (3 of 3 perfect) | 23/24 (2 of 3 perfect) |
| final/payroll-python | 24/30 (0 of 3 perfect) | 30/30 (3 of 3 perfect) |
| final/web-booking | 18/24 (0 of 3 perfect) | 20/24 (1 of 3 perfect) |
| **All** | **105/129 = 81.4%, 6 of 15 perfect, 0.7 min each** | **121/129 = 93.8%, 9 of 15 perfect, 1.0 min each** |

### Where the skill did worse

In `csv-totals`, 3 of 7 runs with the skill failed `large_amounts_are_exact`, and no run without it did. The test adds amounts around 100 quadrillion. Agents with the skill used checked 64-bit integers and refused such an amount with an error; the test wants the exact sum. We kept the test as it was.

## After the improvement to `scan`

In the runs above, `gemini-4-hydrogen-low` sometimes saw the path of a guide and did not open it. Two of its three booking services then sold seats twice. Now `rustsure scan` prints the most common mistakes from the guide itself.

A new task with the same kind of trap, written after that change (`tasks/later/web-codes`, five runs each):

| | Without | With rustsure |
|---|---:|---:|
| Hidden tests that failed | 7 of 30 | 0 of 30 |
| Perfect runs | 1 of 5 | 5 of 5 |

The five final tasks once more with the new version. We had seen these tasks when we made the change, so this is weaker evidence:

| | Without | With the first version | With the new version |
|---|---:|---:|---:|
| Hidden tests that failed | 24 of 129 | 8 of 129 | 1 of 129 |
| Perfect runs | 6 of 15 | 9 of 15 | 14 of 15 |

## Real commits

`rustsure audit` on each of the last 60 commits that touch Rust code, in 24 well-known projects:

| Projects | Version 0.2.1 | Version 0.3.0 |
|---|---:|---:|
| The four that we measured first | 12 of 240 (5%) | 8 of 240 (3%) |
| Ten more, used to find the false alarms | 84 of 600 (14%) | 56 of 600 (9%) |
| Another ten, chosen after the rules were final | 58 of 557 (10%) | 49 of 557 (9%) |

The first four are ripgrep, axum, clap and uv. In the next ten (bat, helix, hyper, nushell, reqwest, rustls, serde, sqlx, starship and tokio) we read every stop and corrected what was wrong, so the smaller number there proves little. The last ten were not looked at before the rules were final:

| Project | Stopped |
|---|---:|
| actix-web | 5 of 60 |
| diesel | 4 of 60 |
| fd | 5 of 60 |
| just | 10 of 60 |
| nextest | 1 of 60 |
| ratatui | 4 of 60 |
| rayon | 0 of 17 |
| regex | 9 of 60 |
| tracing | 7 of 60 |
| zoxide | 4 of 60 |

We read these 49 as well. In our judgement 33 ask a fair question: a new `unwrap()`, `unsafe` or `#[allow]` without a reason, or tests that were removed. The authors may have had good reasons; rustsure wants them in the code. **Sixteen are mistakes of rustsure**, about 1 in 35 commits:

- In 9 commits the `unwrap()` was there before, and the author only edited its line.
- In 7 commits it takes helpers for fuzzing or doc tests for product code, does not recognise an explanation, or judges code that a macro writes.

They are left as they are in version 0.3.0, so that the number stays a fair one. (This page first said 42 and 7. We had counted the 9 edited lines as new.)

Repeat it with `python bench/commits.py unseen -v`. The commits are fixed, so the answer is always the same.
