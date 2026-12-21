"""Runs coding agents on the tasks, with and without the skill, and grades the
result with hidden tests.

  python bench/run.py --self-test                 are the tests fair? (no agent, free)
  python bench/run.py --agent claude --model claude-haiku-5-5 --reps 3
  python bench/run.py --report                    print the tables again

The agent never sees `hidden/` or `solution/`. Both arms get the same prompt; the
"skill" arm only has the skill installed in the project. Runs cost real usage.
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


def command(agent, model, prompt):
    if agent == "claude":
        settings = {"claudeMdExcludes": ["**/CLAUDE.md"], "autoMemoryEnabled": False}
        return [shutil.which("claude"), "-p", prompt, "--model", model, "--setting-sources", "project",
                "--settings", json.dumps(settings), "--strict-mcp-config", "--no-session-persistence",
                "--output-format", "stream-json", "--verbose", "--permission-mode", "acceptEdits",
                "--allowedTools", "Bash,PowerShell,Read,Edit,Write,Glob,Grep,Skill,TodoWrite",
                "--disallowedTools", "Agent,WebSearch,WebFetch,AskUserQuestion"]
    return [shutil.which("agy"), "-p", prompt, "--model", model, "--output-format", "stream-json",
            "--mode", "auto", "--no-server"]


def run(job):
    task, arm, agent, model, rep = job
    folder = Path(tempfile.mkdtemp(prefix=f"{Path(task).name}-", dir=WORK)) / "project"
    prepare(task, folder)
    if arm == "skill":
        home = ".claude" if agent == "claude" else ".agents"
        shutil.copytree(SKILL, folder / home / "skills/rustsure", ignore=IGNORE)
    with open(folder / ".gitignore", "a") as f:
        f.write("/.claude\n/.agents\n")
    for args in (["init", "-q"], ["add", "-A"],
                 ["-c", "user.name=bench", "-c", "user.email=bench@example.com", "commit", "-qm", "start"]):
        sh(["git", *args], folder)
    prompt = (TASKS / task / "prompt.md").read_text(encoding="utf-8")
    code, out, err, seconds = sh(command(agent, model, prompt), folder, 1500)

    logs = HERE / "runs"
    logs.mkdir(exist_ok=True)
    name = f"{Path(task).name}.{model}.{arm}.{rep}"
    (logs / f"{name}.log").write_text(out + "\n--- stderr\n" + err, encoding="utf-8")
    sh(["git", "add", "-A"], folder)
    (logs / f"{name}.diff").write_text(sh(["git", "diff", "--cached", "HEAD", "--", ".", ":!Cargo.lock"], folder)[1], encoding="utf-8")

    review = left_behind(folder)

    result = {"task": task, "arm": arm, "agent": agent, "model": model, "rep": rep,
              "exit": code, "seconds": round(seconds), "used_skill": "rustsure" in out and arm == "skill" and uses_skill(out),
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
    return bool(re.search(r'"skill"\s*:\s*"[^"]*rustsure|rustsure[/\\]+SKILL\.md', out))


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


def report(file):
    rows = [r for r in load(file) if "invalid" not in r]
    for model in sorted({r["model"] for r in rows}):
        print(f"\n### {model}\n\n| Task | Without | With rustsure |\n|---|---:|---:|")
        sums = {}
        for task in sorted({r["task"] for r in rows if r["model"] == model}):
            cells = []
            for arm in ("plain", "skill"):
                rs = [r for r in rows if (r["model"], r["task"], r["arm"]) == (model, task, arm)]
                s = sums.setdefault(arm, [0, 0, 0, 0, 0])
                p, t, full = sum(r["passed"] for r in rs), sum(r["total"] for r in rs), sum(r["passed"] == r["total"] for r in rs)
                for i, v in enumerate((p, t, full, len(rs), sum(r["seconds"] for r in rs))):
                    s[i] += v
                cells.append(f"{p}/{t} ({full} of {len(rs)} perfect)" if rs else "-")
            print(f"| {task} | {cells[0]} | {cells[1]} |")
        line = [f"**{p}/{t} = {100 * p / t:.1f}%, {f} of {n} perfect, {s / n / 60:.1f} min each**" if n else "-"
                for p, t, f, n, s in (sums["plain"], sums["skill"])]
        print(f"| **All** | {line[0]} | {line[1]} |")


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--self-test", action="store_true")
    a.add_argument("--report", action="store_true")
    a.add_argument("--results", type=Path, default=RESULTS, help="file to add the runs to, and to report from")
    a.add_argument("--agent", choices=["claude", "agy"], default="claude")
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
        done = {(r["task"], r["arm"], r["model"], r["rep"]) for r in load(args.results) if "invalid" not in r}
        jobs = [(t, arm, args.agent, args.model, rep) for rep in range(1, args.reps + 1) for t in tasks
                for arm in args.arms.split(",") if (t, arm, args.model, rep) not in done]
        print(f"{len(jobs)} runs", flush=True)
        for r in (f.result() for f in as_completed([pool.submit(run, j) for j in jobs])):
            with open(args.results, "a", encoding="utf-8") as f:
                f.write(json.dumps(r) + "\n")
            print(f"{r['task']:<28} {r['arm']:<6} {r['passed']}/{r['total']} {r['seconds']:>4}s skill={r['used_skill']} guide={r['read_guide']} {r['failed']} {r.get('invalid', '')[:200]}", flush=True)


if __name__ == "__main__":
    main()
