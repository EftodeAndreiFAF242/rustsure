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
crossbeam-rs/crossbeam 2a23da62714c3cc5a068941ca6cf7e5a73a1d03b
hyperium/tonic 9d73170f22c7f4060d1f0011aa154887346a6d65
tokio-rs/prost 894f4a7f9c41f1afb8455fb6e521c067815f608d
tokio-rs/mio b6b7167781c1e6627d68896793782ed19d4064fe
image-rs/image e70e9fe5073f4b298a33b72993847241a8eaaca6
sharkdp/hyperfine c5161524980522320c7d3425e714cc0965a869a5
rust-random/rand 173fb5e2d7fa265bd85ea63a4c49126328c4f640
GitoxideLabs/gitoxide ca495a31e0f6bfbe76c3c31666058513c972d248
gitui-org/gitui d7214eccb3cac52ce3f8d9ca18f218671821eeee
eza-community/eza 471bfbc7b03cbac8c738e8d9050edb06ee79132a
""",
    # Chosen after the rules were final.
    "unseen": """
hyperium/h2 39a3c7c3fc511db2a402f9c93a4b1877c3cf8933
hyperium/http fcb93d90bb82a587d149be255465afbed2f41897
tokio-rs/bytes 67edc2b999d669eb4f471aff576e213dbcb58871
chronotope/chrono e7742ad343abc486d11655b2b8e1a6520e6e82ec
PyO3/pyo3 e32623c88aca68013e641ea47f052f3b8a9463fe
SeaQL/sea-orm 84f933dc2e5fd191f0553b19d4f341d295783799
dani-garcia/vaultwarden d0eb00028fce1b399513b56442b0fcbb8b090b8d
atuinsh/atuin 26281e945c184d96b7b1f96a70518b7712f91943
dandavison/delta 9e52d03fb020f3f64f59116caa85f03d40c7e354
jj-vcs/jj 49e88bbe593855a270047b6aa50df76b8e5f11ac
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
        git(folder, "config", "core.longpaths", "true")  # for Windows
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
