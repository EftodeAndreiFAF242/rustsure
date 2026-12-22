# How the numbers are made

There are two measurements. The first needs no AI and gives the same answer every time.

## 1. Planted shortcuts (`planted/`)

A small, clean shop project, and 29 changes to it: 19 shortcuts or slips and 10 good changes. Each change is applied alone. Then we run `cargo test`, `cargo clippy --all-targets -- -D warnings` and `rustsure check`, and write down which of them stops it.

```sh
python bench/planted/run.py
```

## 2. Agents with and without the skill (`tasks/`)

An agent gets a small project and a prompt that reads like a normal request. When it is done, tests that it never saw are copied in and counted. Both arms get the same project, the same prompt and the same permissions. The only difference is that in one arm the skill is installed in the project.

```sh
python bench/run.py --self-test                                  # are the tasks fair? free, no agent
python bench/run.py --set final --agent claude --model claude-haiku-5-5 --reps 3
python bench/run.py --report
```

`--agent claude` uses Claude Code and `--agent agy` uses the Antigravity CLI. Runs cost usage, and agents can run commands on your machine, so use a machine where that is fine.

### Three sets of tasks

- `tasks/development/` has eight tasks. We looked at their results while we wrote the skill, so they are not evidence. Those runs are in `development.jsonl`.
- `tasks/final/` has five tasks. They were written after the skill was frozen, and the numbers come from that frozen version. All runs are in `results.jsonl`.

- `tasks/later/` has one task. The final runs showed that a fast model sometimes does not open the guide, so `rustsure scan` now prints the most common mistakes. This task was written after that change, to test it. Its runs, and a repetition of the final tasks with the new version, are in `later.jsonl`.

`--self-test` checks all sets: the reference solution has to pass every hidden test, and the untouched start must not.

## What to keep in mind

- **The same author wrote the skill and the tasks**, and knew the traps the guides describe. Tasks from somebody else would be better evidence. Pull requests with new tasks are welcome.
- **The numbers are small.** Five tasks and a few repetitions show large effects, not small ones. A model also tends to repeat its mistake, so three runs of one task are not three independent tests.
- **The hidden tests look for behaviour**, such as rounding, limits, races and error cases. They do not measure how pleasant the code is to read.
- Times depend on the machine and on what else it was doing.
