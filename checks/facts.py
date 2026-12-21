"""Checks the Python column of port-from-python.md against a real Python."""

import json
from collections import Counter

facts = [
    (-7 // 2, -4), (-7 % 3, 2), (7 // -2, -4), (7 % -3, -2),
    (round(2.5), 2), (round(2.675, 2), 2.67), (round(1.005, 2), 1.0), (round(0.125, 2), 0.12),
    (len("héllo"), 5), ("héllo"[-3:100], "llo"), ("ab"[5:9], ""),
    ("a  b".split(" "), ["a", "", "b"]), (" a  b ".split(), ["a", "b"]),
    ("abcba".strip("ab"), "c"), ("they're".title(), "They'Re"),
    (list({"b": 1, "a": 2}), ["b", "a"]),
    (Counter("bbaacc").most_common(), [("b", 2), ("a", 2), ("c", 2)]),
    (max(["bb", "a", "cc"], key=len), "bb"), (min(["aa", "b", "c"], key=len), "b"),
    ({1: "x", True: "y", 1.0: "z"}, {1: "z"}),
    (int(" 42 "), 42), (int("1_000"), 1000), (str(1.0), "1.0"), (str(1e16), "1e+16"),
    (json.dumps({"a": [1, "é"]}), '{"a": [1, "\\u00e9"]}'),
    (0 or 5, 5), ("" or "x", "x"),
]
wrong = [(i, got, want) for i, (got, want) in enumerate(facts) if got != want]
assert not wrong, wrong
print(f"{len(facts)} Python facts hold")
