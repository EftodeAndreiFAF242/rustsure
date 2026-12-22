"""How often does the audit stop real commits of well-known projects?

  python bench/commits.py            all sets, a few minutes, needs a network
  python bench/commits.py unseen     one set
  python bench/commits.py unseen -v  and print every line that it stops

Takes the last 60 commits that touch Rust code, before a fixed commit, so the answer
is the same every time. Nothing of these projects is built or run.
"""

import os, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

TOOL = Path(__file__).resolve().parent.parent / "skills/rustsure/tool"
WORK = Path(tempfile.gettempdir()) / "rustsure-commits"
EXE = WORK / "tool/release" / ("rustsure.exe" if os.name == "nt" else "rustsure")
COUNT = 60

SETS = {
    # We read every stop in these and corrected the false alarms, so they are no proof.
    "tuned": """
sharkdp/bat 4e78c0abd4c23af348396be3d15739d7038fbe0c
helix-editor/helix ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4
hyperium/hyper c8161f4358fd8f09949785c93d57fca852491bdf
nushell/nushell 7e2d7363bd25f7fcc543a05d5c34c7b1825bda54
seanmonstar/reqwest 963798d8293fd3036017d015bdb264c868070a7a
rustls/rustls b99155a4332a0fe7da78661da8b1c1a18d4130bb
serde-rs/serde 0233d417233589e5429d6235cacdb93d738d543a
launchbadge/sqlx b509740f5f65c31547f9565ffbb69809926abdda
starship/starship 6d0aa72f1641038027ca34a655fc4923e3dc62af
tokio-rs/tokio 5215cd5653846f36a767c8a8e3da9801a5fc750a
""",
    # Chosen after the rules were final.
    "unseen": """
actix/actix-web a07227a446c7435349e19458c46ddc30e4df3c2c
diesel-rs/diesel e1bc9e66b8cb58330ebdb24eea61a599ca5b2506
sharkdp/fd d5e53849ce96ee1dd8a9a8daa50942bc820d7811
casey/just 7b1914ed7d48aae02c006fb7067b5bfb81eee209
nextest-rs/nextest 1e2e0f7c3daecc9c4262d510d3213f5547042330
ratatui/ratatui 87dd4e3b853bd2edc622112243c00deae1f47590
rayon-rs/rayon 599425d4a4c64714632817f48496dbc53f656a90
rust-lang/regex fde4946d4a3cb367338a21493ec91ec7106a12b4
tokio-rs/tracing 99fd592c547612414a2d639fc4b4f91ffbeebf6a
ajeetdsouza/zoxide 155acd3c836306a662b02983e4b77bcfe3a5e9dd
""",
    # The four that we measured first, for version 0.1.
    "first": """
BurntSushi/ripgrep 3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f
tokio-rs/axum b04b2988591c79793d964ebdac2b50e88eccc648
clap-rs/clap 275db34ea9ac56b0f07bba784ab77a535bb492cc
astral-sh/uv cf84444f465fa1ecef4506859e348a96eb4df7f7
""",
}


def run(args, cwd):
    # Do not install the toolchain that a project asks for. We build nothing of it.
    env = {**os.environ, "RUSTUP_TOOLCHAIN": "stable"}
    p = subprocess.run(args, cwd=cwd, env=env, capture_output=True, encoding="utf-8", errors="replace")
    return p.returncode, p.stdout + p.stderr


def git(folder, *args):
    code, text = run(["git", *args], folder)
    assert code == 0, (folder.name, args, text[-500:])
    return text


def download(name, head):
    folder = WORK / name.replace("/", "-")
    if not (folder / ".git").exists():
        folder.mkdir(parents=True)
        git(folder, "init", "-q")
        # Other line endings on the disk would make whole files look new.
        git(folder, "config", "core.autocrlf", "false")
        git(folder, "remote", "add", "origin", f"https://github.com/{name}")
    git(folder, "fetch", "-q", "--depth", "400", "origin", head)
    return folder


def judge(project):
    name, head = project.split()
    folder = download(name, head)
    log = git(folder, "log", "--format=%h", "--no-merges", "--min-parents=1", "--first-parent", f"-{COUNT}", head, "--", "*.rs")
    stopped = {}
    for commit in log.split():
        git(folder, "checkout", "-q", "-f", commit)
        assert not git(folder, "diff", "--stat", commit), f"{name}: the files are not those of {commit}"
        code, report = run([str(EXE), "audit", "--base", f"{commit}~1"], folder)
        assert code in (0, 1), (name, commit, report[-500:])
        if code == 1:
            stopped[commit] = re.findall(r"^        (?!To keep)(?!.*  note: )(.+)$", report, re.M)
    return name, len(log.split()), stopped


def main():
    words = [w for w in sys.argv[1:] if w != "-v"]
    env = {**os.environ, "CARGO_TARGET_DIR": str(WORK / "tool")}
    subprocess.run(["cargo", "build", "-q", "--release"], cwd=TOOL, env=env, check=True)
    for title in words or SETS:
        print(f"\n### {title}\n\n| Project | Stopped |\n|---|---:|", flush=True)
        with ThreadPoolExecutor(5) as pool:
            rows = list(pool.map(judge, SETS[title].strip().splitlines()))
        for name, count, stopped in rows:
            print(f"| {name} | {len(stopped)} of {count} |")
        print(f"| **All** | **{sum(len(s) for *_, s in rows)} of {sum(c for _, c, _ in rows)}** |")
        for name, _, stopped in rows if "-v" in sys.argv else []:
            for commit, lines in stopped.items():
                print(f"\n{name} {commit}", *lines, sep="\n    ")


if __name__ == "__main__":
    main()
