# Contributing

Small, tested changes are welcome.

## A shortcut it misses, or a false alarm

1. Add the case to `bench/planted/cases.py`, under `BAD` or `GOOD`.
2. Run `python bench/planted/run.py` and see it fail.
3. Fix the rule in `skills/rustsure/tool/src/audit.rs` or `src/audit/`, and add a unit test.
4. Run the planted cases again. A new rule must not stop any `GOOD` change.

False alarms cost more than misses: people switch off a tool that cries wolf.

## The guides

- Write for an agent in the middle of a task: what to do, then why, in few words.
- Write only what a good model gets wrong. It already knows what a `Vec` is.
- Every Rust example has to run: `cargo test --doc` in `checks/`.
- `python checks/skill.py` finds dead links and broken front matter. If you change a list "Most often wrong", add `--write`: the tool has a copy of these lists.

## The checker

It has no dependencies, and it should stay that way: it is compiled on other people's machines. In `skills/rustsure/tool`, run `cargo fmt`, `cargo clippy --all-targets` and `cargo test`.

## The benchmark

`python bench/run.py --self-test` is free and shows that the tasks are fair. Runs with real agents cost usage. Publish every result, also the ones that look bad for the skill.
