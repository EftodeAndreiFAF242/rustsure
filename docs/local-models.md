# rustsure with local models

Qwen, gpt-oss, MiMo and other open models, on your own machine: no account, no bill, and the code stays with you.

Small models know Rust. What they do not do is follow a long list of rules. In our tests they saw the skill and did not open it, saw the steps in `AGENTS.md` and skipped them, and wrote "all tests should pass now" without running a test. So for local models rustsure does not ask. It leads:

```sh
rustsure drive "Port legacy/invoice.py to Rust, in src/lib.rs" -- opencode run --model ollama/gpt-oss:20b
```

1. **Ask the original**, if this is a port from Python or TypeScript. The agent writes three or four calls for each old function. rustsure adds unusual input by itself (negative, empty, halves, accents, `1_000`), runs the old program, and turns its real answers into Rust tests. Without this, a model writes tests for what it *thinks* the old code does.
2. **Write.** The agent gets your task, the files that it names, and the mistakes that are made most often in this kind of project.
3. **Check.** rustsure itself runs the formatter, Clippy, the shortcut audit and the tests.
4. **Fix.** If something is wrong, the agent gets the exact report, for example `money(0.125) gives "0.13", the original gives "0.12"`, and goes on.
5. **Review.** When everything passes, the agent goes through the list of common mistakes once more, one by one.

It ends when the check passes, or after eight rounds. Every round is a new conversation, so the context stays small. A round in which the model only talks does not count. If two rounds make the work worse, the better state comes back, and what was taken back stays in `target/rustsure/taken-back`.

**How much does it help?** We do not have numbers that count yet. What we saw while building it: on a port from Python with eight traps, `gpt-oss:20b` alone passed none of the hidden tests, and with `drive` five of eight in the last run, after 38 minutes. That is one task that we also used to improve the tool, so it proves little. The [rules for the real measurement](../bench/README.md#with-a-local-model) are written down, and the results will be here, good or bad.

Be ready to wait: on a laptop, a port of eight small functions took about half an hour.

## Set it up

**1. Install the commands**

```sh
cargo install --locked --git https://github.com/EftodeAndreiFAF242/rustsure rustsure
npm install -g opencode-ai
ollama pull gpt-oss:20b
```

**2. Give the model enough context. This is the step that people miss.**

With less than 24 GB of video memory, Ollama starts every model with a context of [4,096 tokens](https://docs.ollama.com/context-length). The instructions of a coding agent alone are longer: OpenCode sends about 7,000 tokens before your first word. The rest is cut off without an error, and the model looks stupid. Start the server like this:

```sh
OLLAMA_CONTEXT_LENGTH=65536 OLLAMA_FLASH_ATTENTION=1 OLLAMA_KV_CACHE_TYPE=q8_0 ollama serve
```

In PowerShell: `$env:OLLAMA_CONTEXT_LENGTH=65536; ollama serve`. With the desktop app, move the context slider in its settings. `ollama ps` shows the real value in the column `CONTEXT`. The other two settings make the context take about half the memory.

**3. Tell OpenCode about the model, and what it may do.** Save this as `opencode.json` in your project, or in `~/.config/opencode/` for all projects:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "provider": {
    "ollama": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "Ollama",
      "options": { "baseURL": "http://127.0.0.1:11434/v1" },
      "models": { "gpt-oss:20b": { "limit": { "context": 65536, "output": 16384 } } }
    }
  },
  "permission": {
    "external_directory": "deny",
    "webfetch": "deny",
    "bash": { "*": "deny", "cargo *": "allow", "git status *": "allow", "git diff *": "allow", "ls *": "allow", "python *": "allow" }
  }
}
```

A small model makes mistakes with commands too, so it may only run the ones on the list. The last rule that matches decides.

**4. Commit, then start it** in your project, with `rustsure drive` as above. With a commit you can see and undo everything that the agent did.

## Which model

Measured on a laptop with 8 GB of video memory (RTX 5070 Laptop) and 32 GB of memory, with a context of 65,536 tokens:

| Model | Download | On the graphics card | Writes |
|---|---:|---:|---:|
| `gpt-oss:20b` | 14 GB | 38% | 32 tokens/s |
| `qwen3.5:9b` | 6.6 GB | 70% | 21 tokens/s |
| `mimo-v2.6:9b` | 6.6 GB | 70% | 22 tokens/s |
| `qwen3.5:4b` | 3.3 GB | 100% | 87 tokens/s |

gpt-oss is the largest and still faster than the 9B models, because it uses only a part of itself for each word. If you have 24 GB or more, take a bigger model; [the Ollama library](https://ollama.com/library) shows the sizes.

**If your laptop gets hot:** a model that does not fit on the card also runs on the processor, by default on half of its threads. More threads do not help, because the memory is the limit. `LLAMA_ARG_THREADS=8` halved the load of our processor and the speed stayed the same.

## Other agents

`drive` works with every agent that can be started with one command. The prompt goes to its stdin, or in place of `{}`:

| Agent | Command after `--` | Good to know |
|---|---|---|
| [OpenCode](https://opencode.ai/docs) | `opencode run --model ollama/gpt-oss:20b` | our numbers come from this one |
| [Qwen Code](https://qwenlm.github.io/qwen-code-docs) | `qwen --approval-mode auto-edit` | allow `cargo` in its settings |
| [Codex](https://learn.chatgpt.com/docs) | `codex exec --oss --local-provider ollama -m gpt-oss:20b --sandbox workspace-write -` | on Windows it can only read, until you add the two lines below |
| [Claude Code](https://docs.ollama.com/integrations/claude-code) | `claude -p --model gpt-oss:20b --permission-mode acceptEdits` | needs the three settings below |
| [Goose](https://github.com/block/goose) | `goose run --no-session --with-builtin developer -i -` | set `GOOSE_PROVIDER`, `GOOSE_MODEL` and `GOOSE_MODE=auto` |
| [Aider](https://aider.chat) | `aider --model ollama_chat/gpt-oss:20b --yes-always --message {}` | set `OLLAMA_API_BASE=http://127.0.0.1:11434` |

We started each of them through `drive` and checked that the prompt arrives (December 2026, on Windows).

**Codex on Windows** works read-only, without saying so, until its sandbox is switched on in `~/.codex/config.toml`:

```toml
[windows]
sandbox = "unelevated"
```

**Claude Code** talks to Ollama with these settings. Without the last one it assumes that every unknown model can remember a million tokens:

```sh
export ANTHROPIC_BASE_URL=http://localhost:11434 ANTHROPIC_AUTH_TOKEN=ollama ANTHROPIC_API_KEY=""
export CLAUDE_CODE_MAX_CONTEXT_TOKENS=65536
```

## Without `drive`

The skill also works alone, as described in the [README](../README.md#install). For agents that do not open skills by themselves, put the steps where they are always read:

```sh
rustsure init
```

This writes a short block into `AGENTS.md`, and updates it when you run it again. OpenCode, Qwen Code, Codex, Goose, Crush and Cline read that file by themselves. Larger models follow it. The small ones in our tests often did not.

## What runs on your machine

The list of allowed commands in `opencode.json` is one limit. It does not cover everything, because tests are code too: when rustsure or the agent runs `cargo test`, it runs what the model wrote, with your rights. If you do not want that, use a container or a separate user.

**Ports run the original program**, with unusual input. rustsure first looks for calls that delete, write, send or use a database. If it finds one, it says so and does not run the program. It can overlook something, so you can also decide yourself: `--original no` never runs it, and `--original yes` always does.

rustsure itself starts only `cargo`, `rustc`, `git`, the agent, and for a port `python` or `node`. It has no network code of its own; cargo may download the crates of your project.
