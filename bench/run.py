"""Runs coding agents on the tasks, with and without the skill, and grades the
result with hidden tests.

  python bench/run.py --self-test                 are the tests fair? (no agent, free)
  python bench/run.py --agent claude --model claude-haiku-5-5 --reps 3
  python bench/run.py --agent opencode --model qwen3.5:9b --jobs 1     a local model in Ollama
  python bench/run.py --report                    print the tables again

The agent never sees `hidden/` or `solution/`. All arms get the same prompt:
  plain   the agent alone
  skill   the skill is installed in the project, nothing else
  init    the same, and `rustsure init` has written the steps into AGENTS.md
  drive   `rustsure drive` leads the agent
  again   no rustsure, but the agent is told twice to check and fix its own work.
          Shows how much of the effect of `drive` is only the extra time.
Runs cost real usage.
"""

import argparse, json, os, re, shutil, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

HERE = Path(__file__).resolve().parent
TASKS = HERE / "tasks"  # a task is named like "development/port-python"
SKILL = HERE.parent / "skills" / "rustsure"
RESULTS = HERE / "results.jsonl"
WORK = Path(tempfile.gettempdir()) / "rustsure-bench"
WARM = WORK / "warm"
FROZEN = WORK / f"skill-{os.getpid()}"  # the skill as it was when this batch started
LOCAL = ("opencode", "qwen")  # agents that work with a model on this machine
IGNORE = shutil.ignore_patterns("target", "node_modules", "__pycache__")


def sh(args, cwd, seconds=600, **kw):
    """Runs a command; returns (exit code, output, seconds). Kills the whole tree on timeout."""
    start = time.time()
    p = subprocess.Popen(args, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, encoding="utf-8", errors="replace", **kw)
    try:
        out, err = p.communicate(timeout=seconds)
        return p.returncode, out, err, time.time() - start
    except subprocess.TimeoutExpired:
        if os.name == "nt":
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], capture_output=True)
        p.kill()
        out, err = p.communicate()
        return -9, out, err, time.time() - start


def tests_in(task):
    text = (TASKS / task / "hidden/hidden.rs").read_text(encoding="utf-8")
    return re.findall(r"#\[(?:tokio::)?test[^\n]*\]\s*(?:async )?fn (\w+)", text)


def grade(task, project):
    """Copies the hidden tests in and counts how many pass. No build means zero."""
    (project / "tests").mkdir(exist_ok=True)
    shutil.copy(TASKS / task / "hidden/hidden.rs", project / "tests/hidden.rs")
    # Tests may use what the start project offers them, even if the agent dropped it.
    code, out, err, _ = sh(["cargo", "test", "--test", "hidden", "--no-fail-fast"], project, 400)
    names = tests_in(task)
    passed = [n for n in names if re.search(rf"^test {n} \.\.\. ok$", out, re.M)]
    if "running " in out and "test result:" not in out:
        # One test took the whole process down. Judge each on its own.
        def alone(n):
            return sh(["cargo", "test", "--test", "hidden", "--", "--exact", n], project, 120)[1]
        passed = [n for n in names if re.search(rf"^test {n} \.\.\. ok$", alone(n), re.M)]
    clippy, _, _, _ = sh(["cargo", "clippy", "--", "-D", "warnings"], project, 300)
    return {"passed": len(passed), "total": len(names), "failed": [n for n in names if n not in passed],
            "built": "running " in out, "clippy_clean": clippy == 0,
            "error": "" if "running " in out else err[-1500:]}


def prepare(task, folder, warm=True):
    shutil.copytree(TASKS / task / "start", folder, ignore=IGNORE)
    # Dependencies are compiled once per task and copied, so that all runs start equal.
    if warm and (WARM / task / "target").exists():
        shutil.copytree(WARM / task / "target", folder / "target")
        shutil.copy(WARM / task / "Cargo.lock", folder / "Cargo.lock")


def warm_up(task):
    folder = WARM / task
    if (folder / "target").exists():
        return
    shutil.rmtree(folder, ignore_errors=True)
    prepare(task, folder, warm=False)
    sh(["cargo", "test", "--no-run"], folder)
    sh(["cargo", "clippy", "--all-targets"], folder)


def self_test(task):
    """The reference solution must pass everything, and the untouched start must not."""
    folder = Path(tempfile.mkdtemp(dir=WORK)) / task
    prepare(task, folder)
    before = grade(task, folder)
    (folder / "tests/hidden.rs").unlink()
    # plain `copy` gives the files a new date, otherwise cargo sees nothing to rebuild
    shutil.copytree(TASKS / task / "solution", folder, dirs_exist_ok=True, copy_function=shutil.copy)
    after = grade(task, folder)
    shutil.rmtree(folder.parent, ignore_errors=True)
    return task, before, after


# What a local model may do. Small models make mistakes, so: no shell command that
# is not on this list, and nothing outside the project.
SHELL = ["cargo", "rustc", "git status", "git diff", "git log", "ls", "dir", "cat", "head", "tail", "grep", "rg", "pwd", "cd",
         "echo", "mkdir", "python", "python3", "node", "type", "Get-Content", "Get-ChildItem", "Select-String", "Get-Location",
         "Set-Location", "Select-Object", "Out-String", "New-Item", "Test-Path"]
SERVER = os.environ.get("RUSTSURE_BENCH_SERVER", "http://127.0.0.1:11434/v1")
EFFORT = {"options": {"reasoningEffort": os.environ["RUSTSURE_BENCH_EFFORT"]}} if "RUSTSURE_BENCH_EFFORT" in os.environ else {}
CONTEXT = int(os.environ.get("RUSTSURE_BENCH_CONTEXT", 65536))


def local_home(agent, model):
    """An empty home folder with only the settings for this agent. The model does
    not see the settings, skills or notes of the person who runs the benchmark."""
    home = WORK / "home" / re.sub(r"\W", "-", f"{agent}-{model}")
    if agent == "opencode":
        file = home / ".config/opencode/opencode.json"
        denied = {a: "deny" for a in ("external_directory", "webfetch", "websearch", "question", "task")}
        settings = {"$schema": "https://opencode.ai/config.json", "autoupdate": False, "share": "disabled",
                    "model": f"local/{model}", "small_model": f"local/{model}", "enabled_providers": ["local"],
                    "permission": {**denied, "bash": {"*": "deny", **{f"{c} *": "allow" for c in SHELL}}},
                    "provider": {"local": {"name": "local", "npm": "@ai-sdk/openai-compatible",
                                           "options": {"baseURL": SERVER, "apiKey": "local"},
                                           "models": {model: {"name": model, **EFFORT, "limit": {"context": CONTEXT, "output": 16384}}}}}}
    else:
        file = home / ".qwen/settings.json"
        settings = {"telemetry": {"enabled": False}, "privacy": {"usageStatisticsEnabled": False},
                    "general": {"enableAutoUpdate": False},
                    "permissions": {"allow": [f"Bash({c} *)" for c in SHELL], "deny": ["WebFetch", "WebSearch", "Agent"]},
                    "env": {"LOCAL_KEY": "local"},
                    "modelProviders": {"openai": [{"id": model, "name": model, "envKey": "LOCAL_KEY", "baseUrl": SERVER,
                                                   "generationConfig": {"contextWindowSize": CONTEXT, "timeout": 1200000,
                                                                        "streamIdleTimeoutMs": 1200000, "maxRetries": 1}}]},
                    "security": {"auth": {"selectedType": "openai"}}, "model": {"name": model}}
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(json.dumps(settings, indent=1), encoding="utf-8")
    real = Path.home()
    return {**os.environ, "HOME": str(home), "USERPROFILE": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"), "XDG_DATA_HOME": str(home / ".local/share"),
            "CARGO_HOME": os.environ.get("CARGO_HOME", str(real / ".cargo")),
            "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(real / ".rustup"))}


def command(agent, model, prompt=None):
    """Without a prompt: the command that waits for one on stdin."""
    if agent == "opencode":
        return [shutil.which("opencode"), "run", "--pure", "--format", "json", "--model", f"local/{model}", *([prompt] if prompt else [])]
    if agent == "qwen":
        return [shutil.which("qwen"), "--approval-mode", "auto-edit", "--output-format", "stream-json", "--model", model, *([prompt] if prompt else [])]
    if agent == "claude":
        settings = {"claudeMdExcludes": ["**/CLAUDE.md"], "autoMemoryEnabled": False}
        return [shutil.which("claude"), "-p", prompt, "--model", model, "--setting-sources", "project",
                "--settings", json.dumps(settings), "--strict-mcp-config", "--no-session-persistence",
                "--output-format", "stream-json", "--verbose", "--permission-mode", "acceptEdits",
                "--allowedTools", "Bash,PowerShell,Read,Edit,Write,Glob,Grep,Skill,TodoWrite",
                "--disallowedTools", "Agent,WebSearch,WebFetch,AskUserQuestion"]
    return [shutil.which("agy"), "-p", prompt, "--model", model, "--output-format", "stream-json",
            "--mode", "auto", "--no-server"]


AGAIN = """The Rust code in this folder was written for the task below. Check it: read the code, look for \
mistakes and missing cases, add tests, run `cargo test` and `cargo clippy`, and fix everything that is wrong.

The task was:
"""


def run(job):
    task, arm, agent, model, rep = job
    folder = Path(tempfile.mkdtemp(prefix=f"{Path(task).name}-", dir=WORK)) / "project"
    prepare(task, folder)
    home = ".claude" if agent == "claude" else ".agents"
    tool = ["cargo", "run", "-q", "--release", "--manifest-path", f"{home}/skills/rustsure/tool/Cargo.toml", "--"]
    if arm in ("skill", "init", "drive"):
        shutil.copytree(FROZEN, folder / home / "skills/rustsure")
    if arm == "init":
        code, out, err, _ = sh([*tool, "init"], folder)
        assert code == 0, out + err
    with open(folder / ".gitignore", "a") as f:
        f.write("/.claude\n/.agents\n")
    for args in (["init", "-q"], ["add", "-A"],
                 ["-c", "user.name=bench", "-c", "user.email=bench@example.com", "commit", "-qm", "start"]):
        sh(["git", *args], folder)
    prompt = (TASKS / task / "prompt.md").read_text(encoding="utf-8")
    local = {"env": {**local_home(agent, model), "PWD": str(folder)}} if agent in LOCAL else {}  # OpenCode trusts PWD
    limit = 3000 if agent in LOCAL else 1500
    if arm == "drive":
        steps = [[*tool, "drive", prompt, "--", *command(agent, model)]]
        limit *= 3
    else:
        steps = [command(agent, model, p) for p in [prompt] + [AGAIN + prompt] * (2 if arm == "again" else 0)]
    code, out, err, seconds = 0, "", "", 0
    for step in steps:
        code, o, e, used = sh(step, folder, limit, **local)
        out, err, seconds = out + o, err + e, seconds + used

    logs = HERE / "runs"
    logs.mkdir(exist_ok=True)
    name = re.sub(r"[^\w.-]", "-", f"{Path(task).name}.{model}.{arm}.{rep}")
    (logs / f"{name}.log").write_text(out + "\n--- stderr\n" + err, encoding="utf-8")
    sh(["git", "add", "-A"], folder)
    (logs / f"{name}.diff").write_text(sh(["git", "diff", "--cached", "HEAD", "--", ".", ":!Cargo.lock"], folder)[1], encoding="utf-8")

    review = left_behind(folder)

    result = {"task": task, "arm": arm, "agent": agent, "model": model, "rep": rep,
              "exit": code, "seconds": round(seconds), "used_skill": arm not in ("plain", "again") and uses_skill(out),
              "rounds": out.count("=== rustsure drive: round") or len(steps),
              "read_guide": reads_guide(out), "used_tool": bool(re.search(r"tool[/\\]+Cargo\.toml", out)), **review, **usage(out), **grade(task, folder)}
    if agent_failed(result, out, err):
        result["invalid"] = (out + err)[-400:]
    shutil.rmtree(folder.parent, ignore_errors=True)
    return result


def left_behind(folder):
    """What a reviewer gets, measured before the hidden tests go in."""
    diff = sh(["git", "diff", "--cached", "-U0", "HEAD", "--", "*.rs"], folder)[1]
    added = "\n".join(l[1:] for l in diff.splitlines() if l.startswith("+"))
    _, audit, _, _ = sh(["cargo", "run", "-q", "--release", "--manifest-path", str(SKILL / "tool/Cargo.toml"), "--", "audit"],
                        folder, env={**os.environ, "CARGO_TARGET_DIR": str(WORK / "tool")})
    found = re.search(r"audit   (\d+) shortcut", audit)
    return {"tests_added": len(re.findall(r"^\s*#\[(?:\w+::)?test\b|proptest!", added, re.M)),
            "shortcuts": int(found[1]) if found else None, "audit": audit[-1500:],
            "formatted": sh(["cargo", "fmt", "--check"], folder)[0] == 0}


def uses_skill(out):
    return bool(re.search(r'"skill"\s*:\s*"[^"]*rustsure|"skill"[^\n]{0,200}"(?:id|name)"\s*:\s*"rustsure"|rustsure[/\\]+SKILL\.md', out))


def reads_guide(out):
    """The name of a guide next to a reading tool. The list in SKILL.md does not count."""
    return sorted({m[1] for m in re.finditer(r'references[/\\\\]+([\w-]+\.md)"', out)})


def usage(out):
    for line in reversed(out.splitlines()):
        if line.startswith("{") and '"result"' in line:
            try:
                r = json.loads(line)
            except ValueError:
                continue
            u = r.get("usage") or {}
            return {"turns": r.get("num_turns"), "output_tokens": u.get("output_tokens"), "cost_usd": r.get("total_cost_usd")}
    return {}


def agent_failed(r, out, err):
    """The agent never got to work: usage limit, login, network. Not a result."""
    return r["exit"] not in (0, -9) and r["seconds"] < 60


def load(file):
    if not file.exists():
        return []
    return [json.loads(l) for l in file.read_text(encoding="utf-8").splitlines() if l.strip()]


ARMS = {"plain": "Without", "again": "Told to check twice", "skill": "With rustsure", "init": "With `init`", "drive": "With `drive`"}


def report(file):
    rows = [r for r in load(file) if "invalid" not in r]
    for model in sorted({r["model"] for r in rows}):
        mine = [r for r in rows if r["model"] == model]
        arms = [a for a in ARMS if any(r["arm"] == a for r in mine)]
        print(f"\n### {model}\n\n| Task | {' | '.join(ARMS[a] for a in arms)} |\n|---{'|---:' * len(arms)}|")
        for task in [*sorted({r["task"] for r in mine}), "**All**"]:
            cells = []
            for arm in arms:
                rs = [r for r in mine if r["arm"] == arm and task in (r["task"], "**All**")]
                passed, total = sum(r["passed"] for r in rs), sum(r["total"] for r in rs)
                perfect = sum(r["passed"] == r["total"] for r in rs)
                cell = f"{passed}/{total} ({perfect} of {len(rs)} perfect)" if rs else "-"
                if rs and task == "**All**":
                    minutes = sum(r["seconds"] for r in rs) / len(rs) / 60
                    cell = f"**{100 * passed / total:.1f}%, {perfect} of {len(rs)} perfect, {minutes:.1f} min each**"
                cells.append(cell)
            print(f"| {task} | {' | '.join(cells)} |")


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--self-test", action="store_true")
    a.add_argument("--report", action="store_true")
    a.add_argument("--results", type=Path, default=RESULTS, help="file to add the runs to, and to report from")
    a.add_argument("--agent", choices=["claude", "agy", *LOCAL], default="claude")
    a.add_argument("--model", default="claude-haiku-5-5")
    a.add_argument("--tasks", default="", help="comma separated; default all")
    a.add_argument("--set", default="*", help="development, final or later; see bench/README.md")
    a.add_argument("--arms", default="plain,skill")
    a.add_argument("--reps", type=int, default=1)
    a.add_argument("--jobs", type=int, default=4)
    args = a.parse_args()
    if args.report:
        return report(args.results)

    WORK.mkdir(exist_ok=True)
    tasks = args.tasks.split(",") if args.tasks else sorted(p.parent.relative_to(TASKS).as_posix() for p in TASKS.glob(f"{args.set}/*/prompt.md"))
    with ThreadPoolExecutor(args.jobs) as pool:
        list(pool.map(warm_up, tasks))
        if args.self_test:
            bad = 0
            for task, before, after in pool.map(self_test, tasks):
                ok = after["passed"] == after["total"] and before["passed"] < before["total"]
                bad += not ok
                print(f"{'ok  ' if ok else 'BAD '} {task}: start {before['passed']}/{before['total']}, solution {after['passed']}/{after['total']}", after["failed"] or "", after["error"][-900:])
            sys.exit(bool(bad))
        done = {(r["task"], r["arm"], r["agent"], r["model"], r["rep"]) for r in load(args.results) if "invalid" not in r}
        jobs = [(t, arm, args.agent, args.model, rep) for rep in range(1, args.reps + 1) for t in tasks
                for arm in args.arms.split(",") if (t, arm, args.agent, args.model, rep) not in done]
        print(f"{len(jobs)} runs", flush=True)
        shutil.copytree(SKILL, FROZEN, ignore=IGNORE, dirs_exist_ok=True)
        for r in (f.result() for f in as_completed([pool.submit(run, j) for j in jobs])):
            with open(args.results, "a", encoding="utf-8") as f:
                f.write(json.dumps(r) + "\n")
            print(f"{r['task']:<28} {r['arm']:<6} {r['passed']}/{r['total']} {r['seconds']:>4}s rounds={r['rounds']} skill={r['used_skill']} guide={r['read_guide']} {r['failed']} {r.get('invalid', '')[:200]}", flush=True)
        shutil.rmtree(FROZEN, ignore_errors=True)


if __name__ == "__main__":
    main()
