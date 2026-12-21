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


def ok(args, cwd):
    p = subprocess.run(args, cwd=cwd, capture_output=True, encoding="utf-8", errors="replace")
    return p.returncode == 0, p.stdout + p.stderr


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
    gate, report = ok([str(EXE), "check"], folder)
    shutil.rmtree(folder, ignore_errors=True)
    return name, tests, clippy, gate, report, log + lint


def table(title, cases, pool):
    print(f"\n### {title}\n\n| Change | cargo test | clippy -D warnings | rustsure |\n|---|---|---|---|")
    rows = list(pool.map(judge, enumerate(cases.items(), 100 * len(title))))
    for name, tests, clippy, gate, report, log in rows:
        say = lambda passed: "passes" if passed else "**stops it**"
        print(f"| {name} | {say(tests)} | {say(clippy)} | {say(gate)} |")
        if "-v" in sys.argv:
            print(report, log[-1500:])
    usual = sum(not (t and c) for _, t, c, *_ in rows)
    print(f"\nUsual CI (tests and clippy) stops {usual} of {len(rows)}. rustsure stops {sum(not r[3] for r in rows)} of {len(rows)}.")
    return rows


def main():
    env = {**os.environ, "CARGO_TARGET_DIR": str(WORK / "tool")}
    subprocess.run(["cargo", "build", "-q", "--release"], cwd=TOOL, env=env, check=True)
    make(WORK / "warm")
    for args in (["test", "-q", "--no-run"], ["clippy", "-q", "--all-targets"]):
        assert ok(["cargo", *args], WORK / "warm")[0]
    with ThreadPoolExecutor(6) as pool:
        bad = table("Shortcuts and slips", BAD, pool)
        good = table("Good changes (stopping one is a false alarm)", GOOD, pool)
    shutil.rmtree(WORK, ignore_errors=True)
    # These numbers are in the README. Fail when they get worse.
    assert sum(not r[3] for r in bad) >= 16 and all(r[3] for r in good), "worse than before"


if __name__ == "__main__":
    main()
