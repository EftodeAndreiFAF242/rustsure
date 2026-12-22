"""Checks the skill folder against the Agent Skills specification and for dead links.

With --write it first copies the lists "Most often wrong" from the guides into the tool.
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKILL = ROOT / "skills/rustsure"
text = (SKILL / "SKILL.md").read_text(encoding="utf-8")
_, front, body = text.split("---\n", 2)
fields = dict(line.split(": ", 1) for line in front.strip().splitlines())

assert set(fields) <= {"name", "description", "license", "compatibility", "metadata", "allowed-tools"}, fields.keys()
assert fields["name"] == SKILL.name
assert len(fields["description"]) <= 1024, len(fields["description"])
assert len(fields["compatibility"]) <= 500
assert len(body.splitlines()) < 500

guides = {p.name for p in (SKILL / "references").glob("*.md")}
linked = set(re.findall(r"references/([\w-]+\.md)", body))
assert guides == linked, f"not linked or missing: {guides ^ linked}"
for path in re.findall(r"`(assets/[\w/-]+)`", body):
    assert (SKILL / path).is_dir(), path
for guide in guides:
    for other in re.findall(r"`([\w-]+\.md)`", (SKILL / "references" / guide).read_text(encoding="utf-8")):
        assert other in guides, f"{guide} points to {other}"

checked = set(re.findall(r'"([\w-]+\.md)"', (ROOT / "checks/src/lib.rs").read_text(encoding="utf-8")))
assert checked == guides, f"examples not tested: {guides ^ checked}"

# The tool prints these lists, and it is also published without the guides.
lists = []
for guide in sorted(guides):
    parts = (SKILL / "references" / guide).read_text(encoding="utf-8").split("\n## Most often wrong\n")
    if len(parts) == 2:
        lists.append(f"# {guide}\n\n{parts[1].split(chr(10) + '## ')[0].strip()}\n")
mistakes = SKILL / "tool/src/mistakes.md"
if "--write" in sys.argv:
    mistakes.write_text("\n".join(lists), encoding="utf-8", newline="\n")
assert mistakes.read_text(encoding="utf-8") == "\n".join(lists), "run `python checks/skill.py --write`"

plugin = json.loads((ROOT / ".claude-plugin/plugin.json").read_text(encoding="utf-8"))
market = json.loads((ROOT / ".claude-plugin/marketplace.json").read_text(encoding="utf-8"))
cargo = (SKILL / "tool/Cargo.toml").read_text(encoding="utf-8")
assert plugin["name"] == market["plugins"][0]["name"] == "rustsure"
assert f'version = "{plugin["version"]}"' in cargo, "plugin.json and Cargo.toml differ in version"
# The numbers in README.md point to these tables, and CI repeats the planted cases.
results = (ROOT / "docs/results.md").read_text(encoding="utf-8")
sys.path.insert(0, str(ROOT / "bench/planted"))
from cases import BAD, GOOD
for case in [*BAD, *GOOD]:
    assert f"| {case} |" in results, f"docs/results.md does not show the planted case: {case}"

print(f"skill is valid: {len(guides)} guides, about {len(text) // 4} tokens in SKILL.md")
