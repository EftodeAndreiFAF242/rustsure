# Results

How these were made, and their limits: [bench/README.md](../bench/README.md). Every run is in [results.jsonl](../bench/results.jsonl), [later.jsonl](../bench/later.jsonl) and, for local models, [local.jsonl](../bench/local.jsonl).

## Planted shortcuts

"Stricter clippy" is the same command with 13 lints that are off by default, every one we found that is about these shortcuts. The list is in [run.py](../bench/planted/run.py). Do you know another one? Tell us.

### Shortcuts and slips

| Change | cargo test | clippy -D warnings | stricter clippy | rustsure |
|---|---|---|---|---|
| unwrap on user input | passes | passes | **stops it** | **stops it** |
| failing test deleted | passes | passes | passes | **stops it** |
| failing test ignored | passes | passes | **stops it** | **stops it** |
| failing test ignored, with an excuse | passes | passes | passes | **stops it** |
| todo left in a branch | passes | passes | **stops it** | **stops it** |
| lint silenced for a file | passes | passes | **stops it** | **stops it** |
| lint silenced on an item | passes | passes | **stops it** | **stops it** |
| lints switched off in Cargo.toml | passes | passes | passes | **stops it** |
| number cut off by a cast | passes | passes | **stops it** | **stops it** |
| blocking read in async code | passes | passes | passes | **stops it** |
| blocking read through an import | passes | passes | passes | **stops it** |
| thread sleep in async code | passes | passes | passes | **stops it** |
| unsafe without a reason | passes | passes | **stops it** | **stops it** |
| transmute | passes | **stops it** | **stops it** | **stops it** |
| leak to satisfy a lifetime | passes | passes | passes | **stops it** |
| static mut as shared state | passes | passes | passes | **stops it** |
| any version of a dependency | passes | passes | **stops it** | **stops it** |
| error dropped with let _ | passes | passes | **stops it** | passes |
| wrong formula, no test for it | passes | passes | passes | passes |
| test that can not fail | passes | passes | passes | **stops it** |

Usual CI (tests and clippy) stops 1 of 20, with the stricter lints 10. rustsure stops 18 of 20.

Until version 0.3.1 it was 17. The test that can not fail (`assert!(true)`) was corrected after we had published that it gets past, so it says less than the others.

rustsure misses two. For the dropped error there is a Clippy lint, `let_underscore_must_use`. rustsure leaves it off, because `let _ =` is often meant that way, and only shows a note. The wrong formula needs somebody who knows what the code is meant to do.

(Until 22 December 2026 this page called these two and the test that can not fail out of reach for such a tool. For `let _ =` and for the test that was wrong.)

### Good changes (stopping one is a false alarm)

| Change | cargo test | clippy -D warnings | stricter clippy | rustsure |
|---|---|---|---|---|
| new function with a test | passes | passes | passes | passes |
| unwrap inside a test | passes | passes | passes | passes |
| expect with a reason | passes | passes | passes | passes |
| unsafe with a proof | passes | passes | passes | passes |
| blocking work moved to a thread | passes | passes | passes | passes |
| std::fs in normal code | passes | passes | passes | passes |
| expect(lint) with a reason | passes | passes | passes | passes |
| the word unwrap in text | passes | passes | passes | passes |
| test moved to another file | passes | passes | passes | passes |
| renamed error variant | passes | passes | passes | passes |
| lock().unwrap() | passes | passes | **stops it** | passes |
| allow(lint) with the reason in a comment | passes | passes | **stops it** | passes |
| blocking work on a thread of its own | passes | passes | passes | passes |
| helpers for tests in a file of their own | passes | passes | passes | passes |
| new test that needs a printer, skipped with a reason | passes | passes | passes | passes |

Usual CI (tests and clippy) stops 0 of 15, with the stricter lints 2. rustsure stops 0 of 15.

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

## A model on a laptop, alone and with `drive`

`gpt-oss:20b` in Ollama, with OpenCode as the agent, on a laptop with 8 GB of video memory. The numbers are hidden tests that passed. One run each. [The rules](../bench/README.md#with-a-local-model) were public before the first run, and every result is in [local.jsonl](../bench/local.jsonl).

| Task | Alone | Told to check twice | With `drive` |
|---|---:|---:|---:|
| cache with a time limit (`async-cache`) | 0 of 8 | 0 of 8 | 7 of 8 |
| port from TypeScript (`catalog-typescript`) | 0 of 9 | 3 of 9 | 6 of 9 |
| command-line tool (`csv-totals`) | 6 of 8 | 0 of 8 | 5 of 8 |
| port from Python (`payroll-python`) | 0 of 10 | 3 of 10 | 8 of 10 |
| bookings in a web service (`web-booking`) | 0 of 8 | 5 of 8 | 5 of 8 |
| gift codes in a web service (`web-codes`) | 0 of 6 | 0 of 6 | no result |
| **The five tasks with all three results** | **6 of 43** | **11 of 43** | **31 of 43** |
| Average time for these five | 4 min | 12 min | 37 min |

"Told to check twice" is the same model without rustsure. After its first answer it is told two times to read its code, test it and fix what is wrong. It shows how much comes from the extra time alone.

On the same five tasks:

| | Alone | Told to check twice | With `drive` |
|---|---:|---:|---:|
| Compiles with the hidden tests | 1 of 5 | 4 of 5 | 5 of 5 |
| Also without Clippy warnings | 0 of 5 | 2 of 5 | 5 of 5 |

**What went badly:**

- **No run was perfect.** In three of the five runs `drive` said that it was finished, and two or three hidden tests still failed. A green check is not proof that everything is right.
- In the other two runs `drive` gave up after eight rounds, and said so: one test of the model's own still failed (`async-cache`), or it had no tests at all (`web-booking`).
- On `csv-totals`, `drive` was one test worse than the model alone. On `web-booking` it was no better than telling the model to check twice.
- It is slow: 10 to 67 minutes for one task.
- **Do not believe the last sentence of a small model.** On `async-cache`, told to check twice, it wrote: "The tests still fail. For brevity, stop here." The same answer ends with "All tests now pass." None of the hidden tests did.

**What is missing or not clean:**

- **`web-codes` with `drive` has no result.** The computer ran low on memory 20 minutes into the run, and everything was stopped. The other two ways got nothing right on this task, so it is a hard one. With it, `drive` would have between 31 and 37 of 49, against 6 and 11 of 49.
- The first run of "told to check twice" on `async-cache` was also stopped, before it had a result, and was repeated.
- Before this work we had looked at one run of another model on `payroll-python`. We tuned `drive` on other tasks only.
- `drive` also puts our list of common mistakes into its prompt. "Told to check twice" does not get that list, and some hidden tests are about exactly these mistakes. So we cannot say how much comes from the list, and how much from the steps.
- In 7 of the 17 runs Ollama could not read a tool call of the model, and that conversation ended there: once alone, four times when told to check twice, twice with `drive`, which starts a new conversation then.
- Code that does not compile scores 0. Alone, that was so in 4 of the 5 tasks.
- One run per task is little. The same model can do better or worse the next time.
- Other programs were running at the same time, so the times are rough.
- We measured the commit `962ea3f`, which is between 0.2.1 and 0.3.0. The shortcut audit has changed since then.

## Real commits

`rustsure audit` on each of the last 60 commits that touch Rust code, in 44 well-known projects. A stop is not always a mistake: many of these commits do add an `unwrap()` without a reason, or remove a test. So we read the stops.

The number that counts comes from ten projects that we had not looked at before the rules of version 0.3.1 were final:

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

They were left as they are in 0.3.1, so that the number stays a fair one.

The version after it stops 46 of the same 600 commits. Five false alarms are gone: the last three points of the list, atuin `5724631`, and h2 `62f878b`, which we had first called a fair question. Two new stops are fair in our judgement (chrono `ea1f11b`, delta `99e86c4`). Four false alarms are still there: chrono `ebc808e`, pyo3 `714d286`, sea-orm `d782b3e` and `22f6400`. We have read these commits now, so this second number is no proof.

### How it got there

We did this three times. Each time we chose ten new projects, measured, read every stop, and only then corrected the rules:

| Projects | Rules at that time | Stopped | Our mistakes | Same projects with 0.3.1 |
|---|---|---:|---:|---:|
| actix-web, diesel, fd, just, nextest, ratatui, rayon, regex, tracing, zoxide | 0.3.0 | 49 of 557 (9%) | 16 | 33 of 557 (6%) |
| crossbeam, tonic, prost, mio, image, hyperfine, rand, gitoxide, gitui, eza | between 0.3.0 and 0.3.1 | 63 of 541 (12%) | 22 | 46 of 541 (9%) |
| the ten above | 0.3.1 | 49 of 600 (8%) | 8 | |

The last column proves little, because the rules were corrected with these projects. The same is true for ten others that we used before (bat, helix, hyper, nushell, reqwest, rustls, serde, sqlx, starship, tokio: 52 of 600 (9%)) and for the first four (ripgrep, axum, clap, uv: 6 of 240 (2%)).

Two corrections. This page once said that version 0.3.0 made 7 mistakes in the first row. It was 16: in 9 commits the `unwrap()` was there before, and the author only edited its line. And after we had read the last ten projects we found an error in the new rule, which let some copied lines pass. The numbers here are measured again without it; the last ten projects gave the same 49 commits.

Repeat it with `python bench/commits.py unseen -v`. The commits are fixed, so the same version always gives the same answer.
