# Make the check a rule

A skill is advice. These make it a rule.

## In CI, for everyone

Use the GitHub Action from the [README](../README.md#in-ci) and mark the job as required in the branch protection settings. This works for people and for every agent.

The findings appear on the changed lines. GitHub shows at most ten errors and ten notes of one step there; the full report is in the log and in the summary of the run. To switch this off, add `with: { annotations: false }`. For the audit alone, without building your project, add `with: { command: audit }`.

On other CI systems:

```sh
git clone --depth 1 --branch v0.3.1 https://github.com/EftodeAndreiFAF242/rustsure /tmp/rustsure
cargo run -q --release --manifest-path /tmp/rustsure/skills/rustsure/tool/Cargo.toml -- check --base origin/main
```

Exit codes: 0 pass, 1 fail, 2 no test ran, 3 the check could not run.

## In the agent, before it may stop

Claude Code, Qwen Code and Codex can run a command when the agent wants to stop. If the check fails, the agent gets the report and has to go on.

First install the checker as a command:

```sh
cargo install --locked --git https://github.com/EftodeAndreiFAF242/rustsure rustsure
```

Then add this to the settings:

```json
{
  "hooks": {
    "Stop": [
      { "hooks": [{ "type": "command", "command": "rustsure check >&2 || exit 2", "timeout": 600 }] }
    ]
  }
}
```

| Agent | File in your project | Before it runs | When it gives up |
|---|---|---|---|
| Claude Code | `.claude/settings.json` | nothing to do | after 8 refusals in a row |
| [Qwen Code](https://qwenlm.github.io/qwen-code-docs/en/users/features/hooks/) | `.qwen/settings.json` | approve the hook once when it asks | after 8 refusals in a row |
| [Codex](https://learn.chatgpt.com/docs/hooks) | `.codex/hooks.json` | trust it with `/hooks` | its documentation names no limit |

We ran it in Claude Code and Qwen Code. The line for Codex follows its documentation and is not tested yet.

Good to know:

- The check runs after every answer, also after one that changed nothing. Use it in projects where most of the work is Rust.
- Exit code 2 is what sends the agent back. Any other error would let it stop.
- On Windows the command needs a shell that knows `||` and `>&2`, for example Git Bash. Claude Code uses it when it is installed.

## With a small local model

A hook only says "not yet". Small models also need to be told the next step. For them there is [`rustsure drive`](local-models.md).

## In any agent

Add one line to `AGENTS.md`, `CLAUDE.md` or `GEMINI.md`:

```text
Use the rustsure skill for all Rust work. Do not say that work is done before `rustsure check` passes.
```

Or let `rustsure init` write the steps into `AGENTS.md`, and keep them up to date.
