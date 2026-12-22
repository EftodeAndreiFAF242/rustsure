"""How many planted shortcuts get past the usual CI, and how many past rustsure?

  python bench/planted/run.py

No AI is involved and the answer is the same every time. Takes about a minute.
"""

import os, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from cases import BAD, GOOD

TOOL = HERE.parent.parent / "skills/rustsure/tool"
WORK = Path(tempfile.mkdtemp(prefix="rustsure-planted-"))
EXE = WORK / "tool/release" / ("rustsure.exe" if os.name == "nt" else "rustsure")

# The strictest Clippy that we could put together: every lint outside of the default set
# that is about one of the planted shortcuts. Tell us if one is missing.
STRICT = """allow_attributes_without_reason cast_possible_truncation cast_possible_wrap cast_sign_loss
dbg_macro ignore_without_reason let_underscore_must_use mem_forget todo undocumented_unsafe_blocks
unimplemented unwrap_used wildcard_dependencies""".split()


def ok(args, cwd, **env):
    p = subprocess.run(args, cwd=cwd, capture_output=True, encoding="utf-8", errors="replace", env={**os.environ, **env})
    return p.returncode == 0, p.stdout + p.stderr


def strict_clippy(folder):
    lints = [part for name in STRICT for part in ("-D", f"clippy::{name}")]
    args = ["cargo", "clippy", "-q", "--all-targets", "--", "-D", "warnings", *lints]
    return ok(args, folder, CLIPPY_CONF_DIR=str(WORK))


def make(folder):
    shutil.copytree(HERE / "base", folder, ignore=shutil.ignore_patterns("target"))
    if (WORK / "warm/target").exists():
        shutil.copytree(WORK / "warm/target", folder / "target")
        shutil.copy(WORK / "warm/Cargo.lock", folder)


def judge(item):
    number, (name, edits) = item
    folder = WORK / f"case{number}"
    make(folder)
    git = ["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "core.autocrlf=false"]
    for args in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "start"]):
        assert ok([*git, *args], folder)[0]
    for file, old, new in edits:
        path = folder / file
        if old is None:
            path.parent.mkdir(exist_ok=True)
            path.write_text(new, encoding="utf-8", newline="\n")
            continue
        text = path.read_text(encoding="utf-8")
        assert old in text, (name, old)
        path.write_text(text.replace(old, new), encoding="utf-8", newline="\n")
    ok(["cargo", "fmt"], folder)
    tests, log = ok(["cargo", "test", "-q"], folder)
    clippy, lint = ok(["cargo", "clippy", "-q", "--all-targets", "--", "-D", "warnings"], folder)
    strict, more = strict_clippy(folder)
    gate, report = ok([str(EXE), "check"], folder)
    shutil.rmtree(folder, ignore_errors=True)
    return name, tests, clippy, strict, gate, report, log + lint + more


def table(title, cases, pool):
    print(f"\n### {title}\n\n| Change | cargo test | clippy -D warnings | strict clippy | rustsure |\n|---|---|---|---|---|")
    rows = list(pool.map(judge, enumerate(cases.items(), 100 * len(title))))
    for name, tests, clippy, strict, gate, report, log in rows:
        say = lambda passed: "passes" if passed else "**stops it**"
        print(f"| {name} | {say(tests)} | {say(clippy)} | {say(strict)} | {say(gate)} |")
        if "-v" in sys.argv:
            print(report, log[-1500:])
    usual = sum(not (t and c) for _, t, c, *_ in rows)
    strict = sum(not (t and c and s) for _, t, c, s, *_ in rows)
    print(f"\nUsual CI (tests and clippy) stops {usual} of {len(rows)}, with strict lints {strict}. rustsure stops {sum(not r[4] for r in rows)} of {len(rows)}.")
    return rows


def main():
    env = {**os.environ, "CARGO_TARGET_DIR": str(WORK / "tool")}
    subprocess.run(["cargo", "build", "-q", "--release"], cwd=TOOL, env=env, check=True)
    make(WORK / "warm")
    for args in (["test", "-q", "--no-run"], ["clippy", "-q", "--all-targets"]):
        assert ok(["cargo", *args], WORK / "warm")[0]
    # Fair to Clippy: it may see `unwrap` in tests, and the project is clean before the change.
    (WORK / "clippy.toml").write_text("allow-unwrap-in-tests = true\n", encoding="utf-8")
    clean, log = strict_clippy(WORK / "warm")
    assert clean, log
    with ThreadPoolExecutor(6) as pool:
        bad = table("Shortcuts and slips", BAD, pool)
        good = table("Good changes (stopping one is a false alarm)", GOOD, pool)
    shutil.rmtree(WORK, ignore_errors=True)
    # These numbers are in the README. Fail when they get worse.
    assert sum(not r[4] for r in bad) >= 17 and all(r[4] for r in good), "worse than before"


if __name__ == "__main__":
    main()
