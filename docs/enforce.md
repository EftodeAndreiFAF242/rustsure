# Make the check a rule

A skill is advice. These make it a rule.

## In CI, for everyone

Use the GitHub Action from the [README](../README.md#in-ci) and mark the job as required in the branch protection settings. This works for people and for every agent.

On other CI systems:

```sh
git clone --depth 1 --branch v0.1.0 https://github.com/EftodeAndreiFAF242/rustsure /tmp/rustsure
cargo run -q --release --manifest-path /tmp/rustsure/skills/rustsure/tool/Cargo.toml -- check --base origin/main
```

Exit codes: 0 pass, 1 fail, 2 no test ran, 3 the check could not run.

## In Claude Code, before it may stop

First install the checker as a command:

```sh
cargo install --locked --git https://github.com/EftodeAndreiFAF242/rustsure rustsure
```

Then add this to `.claude/settings.json` in your project:

```json
{
  "hooks": {
    "Stop": [
      { "hooks": [{ "type": "command", "command": "rustsure check >&2 || exit 2", "timeout": 600 }] }
    ]
  }
}
```

Exit code 2 sends the report back to the agent, which then goes on working. Good to know:

- If the agent cannot or may not fix the problem, Claude Code lets it stop after eight refusals in a row, so it does not run for ever.
- The check runs after every answer, also after one that changed nothing. Use it in projects where most of the work is Rust.
- On Windows the command needs Git Bash, which Claude Code uses when it is installed.

## In any agent

Add one line to `AGENTS.md`, `CLAUDE.md` or `GEMINI.md`:

```text
Use the rustsure skill for all Rust work. Do not say that work is done before `rustsure check` passes.
```
