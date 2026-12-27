# Make the check a rule

A skill is advice. These make it a rule.

## In CI, for everyone

Use the GitHub Action from the [README](../README.md#in-ci) and mark the job as required in the branch protection settings. This works for people and for every agent.

The findings appear on the changed lines. GitHub shows at most ten errors and ten notes of one step there; the full report is in the log and in the summary of the run. To switch this off, add `with: { annotations: false }`. For the audit alone, without building your project, add `with: { command: audit }`. For a project in a subfolder, add `with: { args: --dir backend }`.

On other CI systems:

```sh
cargo install --locked --git https://github.com/EftodeAndreiFAF242/rustsure --tag v0.4.0 rustsure
git fetch origin main
rustsure check --base origin/main
```

This needs the full history. In GitLab CI, set `GIT_DEPTH: 0`.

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
      {
        "hooks": [
          {
            "type": "command",
            "shell": "bash",
            "command": "rustsure check >&2 || { [ $? -lt 3 ] && echo FAIL && exit 2; exit 1; }",
            "timeout": 600
          }
        ]
      }
    ]
  }
}
```

If your agent commits its work, write `rustsure check --base origin/main`. Without that, only changes that are not committed are judged.

| Agent | File in your project | Before it runs | When it gives up |
|---|---|---|---|
| Claude Code | `.claude/settings.json` | nothing to do | after 8 refusals in a row without any work in between |
| [Qwen Code](https://qwenlm.github.io/qwen-code-docs/en/users/features/hooks/) | `.qwen/settings.json` | approve the hook once when it asks | after 8 refusals in a row |
| [Codex](https://learn.chatgpt.com/docs/hooks) | `.codex/hooks.json` | trust it with `/hooks` | its documentation names no limit |

We ran it in Claude Code, and an earlier form of it in Qwen Code. The line for Codex follows its documentation and is not tested yet.

Good to know:

- The check runs after every answer, also after one that changed nothing. Use it in projects where most of the work is Rust.
- For a project in a subfolder, add `--dir backend`. For one without tests, add `--allow-no-tests`, or the agent has to write one first.
- Exit code 2 is what sends the agent back. If the check cannot run, for example because a colleague has not installed it, the agent may stop.
- Keep the `echo`. Without it, Claude Code takes a report with the words "No such file" for a missing script, and lets the agent stop.
- On Windows it needs Git Bash.

## With a small local model

A hook only says "not yet". Small models also need to be told the next step. For them there is [`rustsure drive`](local-models.md).

## In any agent

Add one line to `AGENTS.md`, `CLAUDE.md` or `GEMINI.md`:

```text
Use the rustsure skill for all Rust work. Do not say that work is done before `rustsure check` passes.
```

Or let `rustsure init` write the steps into `AGENTS.md`, and keep them up to date.
