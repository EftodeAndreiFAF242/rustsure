# How the numbers are made

There are three measurements. The first two need no AI and give the same answer every time.

## 1. Planted shortcuts (`planted/`)

A small, clean shop project, and 35 changes to it: 20 shortcuts or slips and 15 good changes. Each change is applied alone. Then we run `cargo test`, `cargo clippy --all-targets -- -D warnings`, the same Clippy with 13 stricter lints, and `rustsure check`, and write down which of them stops it.

```sh
python bench/planted/run.py
```

## 2. Real commits (`commits.py`)

The audit on the last 60 commits of 44 well-known projects. Nothing of these projects is built or run. The commits are fixed, so this gives the same answer every time as well.

```sh
python bench/commits.py unseen -v
```

The set `unseen` counts. We corrected false alarms with the set `tuned`, so it is no proof.

## 3. Agents with and without the skill (`tasks/`)

An agent gets a small project and a prompt that reads like a normal request. When it is done, tests that it never saw are copied in and counted. Both arms get the same project, the same prompt and the same permissions. The only difference is that in one arm the skill is installed in the project.

```sh
python bench/run.py --self-test                                  # are the tasks fair? free, no agent
python bench/run.py --set final --agent claude --model claude-haiku-5-5 --reps 3
python bench/run.py --report
```

`--agent claude` uses Claude Code, `--agent agy` uses the Antigravity CLI, and `opencode` and `qwen` work with a local model. Runs cost usage, and agents can run commands on your machine, so use a machine where that is fine.

### Three sets of tasks

- `tasks/development/` has eight tasks. We looked at their results while we wrote the skill, so they are not evidence. Those runs are in `development.jsonl`.
- `tasks/final/` has five tasks. They were written after the skill was frozen, and the numbers come from that frozen version. All runs are in `results.jsonl`.

- `tasks/later/` has one task. The final runs showed that a fast model sometimes does not open the guide, so `rustsure scan` now prints the most common mistakes. This task was written after that change, to test it. Its runs, and a repetition of the final tasks with the new version, are in `later.jsonl`.

`--self-test` checks all sets: the reference solution has to pass every hidden test, and the untouched start must not.

### With a local model

Small models need more than a skill, so here we measure `rustsure drive` as well. A local model runs in [Ollama](https://ollama.com), and [OpenCode](https://opencode.ai) is the agent:

```sh
python bench/run.py --set final --agent opencode --model gpt-oss:20b --arms plain,again,drive --jobs 1 --results bench/local.jsonl
```

| Arm | What happens |
|---|---|
| `plain` | The agent alone, one conversation |
| `again` | The agent alone, then told twice to read its code, test it and fix what is wrong. Without rustsure. This shows how much of the effect is only the extra time |
| `drive` | `rustsure drive` leads the agent |

The rules, written down before the first of these runs:

- We tuned `drive` on `development/` only. The runs there are not evidence, and we do not report them as such. The tasks in `final/` and `later/` decide.
- The version is frozen before the first run. If it changes later, new runs go to a new file.
- Every run counts, also a bad one. Only a run that never started is repeated, for example because the model server was down.
- Two things that are not perfect: before this work we looked at one run of another model on `final/payroll-python`, and while writing the test generator we looked at the function signatures of the two ports in `final/`. We did not open their hidden tests for it, but the same author wrote them.

The runs are in `local.jsonl`. In the error texts we replaced the path of the home folder; everything else is as the script wrote it. One is missing: `later/web-codes` with `drive` was stopped after 20 minutes, because the computer ran low on memory. It is not counted as a zero and not as a success; [the results](../docs/results.md#a-model-on-a-laptop-alone-and-with-drive) name it.

The model sees nothing of the machine: it gets an empty home folder, and a list of the shell commands that it may run.

## What to keep in mind

- **The same author wrote the skill and the tasks**, and knew the traps the guides describe. Tasks from somebody else would be better evidence. Pull requests with new tasks are welcome.
- **The numbers are small.** Five tasks and a few repetitions show large effects, not small ones. A model also tends to repeat its mistake, so three runs of one task are not three independent tests.
- **The hidden tests look for behaviour**, such as rounding, limits, races and error cases. They do not measure how pleasant the code is to read.
- Times depend on the machine and on what else it was doing.
