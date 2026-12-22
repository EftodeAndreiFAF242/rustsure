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

`rustsure audit` on each of the last 60 commits that touch Rust code, in 44 well-known projects. A stop is not always a mistake: many of these commits do add an `unwrap()` without a reason, or remove a test. So we read the stops.

The number that counts comes from ten projects that we had not looked at before the rules were final:

| Project | Stopped |
|---|---:|
| h2 | 2 of 60 |
| http | 1 of 60 |
| bytes | 2 of 60 |
| chrono | 6 of 60 |
| pyo3 | 10 of 60 |
| sea-orm | 7 of 60 |
| vaultwarden | 5 of 60 |
| atuin | 9 of 60 |
| delta | 6 of 60 |
| jj | 1 of 60 |
| **All** | **49 of 600 (8%)** |

In our judgement 41 of the 49 ask a fair question: a new `unwrap()`, `unsafe` or `#[allow]` without a reason, or tests that were removed. The authors may have had good reasons; rustsure wants them in the code. **Eight are mistakes of rustsure**, about 1 in 75 commits:

- An explanation next to the line that it does not recognise (chrono `ebc808e`, pyo3 `714d286`)
- Test code in a file that does not look like one (atuin `5724631`, sea-orm `d782b3e` and `22f6400`)
- Code that a program wrote (chrono `6a85301`)
- `io::stdin().is_terminal()` in async code, which does not block (atuin `d6c56aa`)
- A regular expression that is written in the code, over several lines (delta `f8c55e2`)

They are left as they are, so that the number stays a fair one.

### How it got there

We did this three times. Each time we chose ten new projects, measured, read every stop, and only then corrected the rules:

| Projects | Rules at that time | Stopped | Our mistakes | Same projects now |
|---|---|---:|---:|---:|
| actix-web, diesel, fd, just, nextest, ratatui, rayon, regex, tracing, zoxide | 0.3.0 | 49 of 557 (9%) | 16 | 33 of 557 (6%) |
| crossbeam, tonic, prost, mio, image, hyperfine, rand, gitoxide, gitui, eza | between 0.3.0 and 0.3.1 | 63 of 541 (12%) | 22 | 46 of 541 (9%) |
| the ten above | 0.3.1 | 49 of 600 (8%) | 8 | |

The last column proves little, because the rules were corrected with these projects. The same is true for ten others that we used before (bat, helix, hyper, nushell, reqwest, rustls, serde, sqlx, starship, tokio: 52 of 600 (9%)) and for the first four (ripgrep, axum, clap, uv: 6 of 240 (2%)).

Two corrections. This page once said that version 0.3.0 made 7 mistakes in the first row. It was 16: in 9 commits the `unwrap()` was there before, and the author only edited its line. And after we had read the last ten projects we found an error in the new rule, which let some copied lines pass. The numbers here are measured again without it; the last ten projects gave the same 49 commits.

Repeat it with `python bench/commits.py unseen -v`. The commits are fixed, so the answer is always the same.
