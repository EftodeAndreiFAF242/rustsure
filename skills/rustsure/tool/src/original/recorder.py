"""Calls the original program and writes down what it answers.

show(name, function, arguments...) calls it, and at the end also with similar input
that often goes wrong. once(...) calls it only once, for things that remember calls.
"""
import ast
import atexit
import collections
import copy
import dataclasses
import inspect
import itertools
import json
import math
import os
import sys

sys.path.insert(0, ".")  # the project folder, to import the original from
FILE = open("target/rustsure/original.jsonl", "w", encoding="utf-8")
CALLS = {}
# Products of these end in exactly half a cent, where the rounding rules differ.
HALVES = [(a, b) for b in (5.0, 1.0, 25.0) for a in (2.5, 12.5, 37.5, 0.5)]


def once(name, function, *args):
    """Prints one line for a person or a model, and writes one for rustsure."""
    call = f"{name}({', '.join(map(repr, args))})"
    record = {"name": name, "args": plain(args)}
    try:
        answer = function(*copy.deepcopy(args))
        record["answer"] = plain(answer)
        print(call, "=>", repr(answer), flush=True)
    except Exception as error:
        record["error"] = f"{type(error).__name__}: {error}"
        print(call, "=>", "error", record["error"], flush=True)
    print(json.dumps(record), file=FILE, flush=True)


def show(name, function, *args):
    for call in single(name, function, args):
        once(name, function, *call)
        CALLS.setdefault(name, (function, []))[1].append(call)


def single(name, function, args):
    """Small models put several calls into one: show("half", half, 1, 2, 3)."""
    try:
        params = inspect.signature(function).parameters.values()
    except (TypeError, ValueError):
        return [args]
    places = [p for p in params if p.kind in (p.POSITIONAL_ONLY, p.POSITIONAL_OR_KEYWORD)]
    most = len(places)
    if len(args) <= most or any(p.kind == p.VAR_POSITIONAL for p in params):
        return [args]
    if most and len(args) % most == 0 and all(p.default is p.empty for p in places):
        return [args[i : i + most] for i in range(0, len(args), most)]
    raise TypeError(f"{name} takes {most} argument(s), but here it gets {len(args)}. Write one show(...) for each call.")


def plain(value):
    """The value as JSON. What JSON cannot say becomes {"$": text}."""
    if value is None or isinstance(value, (bool, int)):
        return value
    if isinstance(value, float):
        return value if math.isfinite(value) else {"$float": str(value)}
    if isinstance(value, str):
        half = any("\ud800" <= c <= "\udfff" for c in value)
        return {"$": "half a character"} if half else value
    if isinstance(value, (list, tuple)):
        return [plain(item) for item in value]
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return {field.name: plain(getattr(value, field.name)) for field in dataclasses.fields(value)}
    if isinstance(value, dict) and all(isinstance(key, str) for key in value):
        return {key: plain(item) for key, item in value.items()}
    return {"$": repr(value)}


def is_number(text):
    try:
        return math.isfinite(float(text))
    except ValueError:
        return False


def similar(value, others):
    """Input like this one. `others` is what the other calls have in the same place."""
    if type(value) is int and any(isinstance(other, float) for other in others):
        value = float(value)
    if isinstance(value, bool):
        return [not value]
    if isinstance(value, int):
        return [-value, -value - 1, 0, -1, value + 1]
    if isinstance(value, float):
        return [-value, 0.125, 2.675, 2.5, 0.0, 1234567.891, -123456.789, 999.996, value + 0.005]
    if isinstance(value, str) and any(isinstance(other, str) and is_number(other) for other in others):
        odd = ["1_000", "1__000", "_5", "5_", "- 5", "4.0", "0x1F", str(2**63), str(-(2**63))]
        return ["", f" {value}\n", f"-{value}", f"+{value}", *odd]
    if isinstance(value, str):
        return ["", f" {value} ", f"-{value}", "1_000", f"é{value}ß", "it's a 2nd TEST", f"+{value}", "4.0"]
    if isinstance(value, (list, tuple)):
        items = list(value)
        return [type(value)(some) for some in ([], items[::-1], items + items[:1], items[:1])]
    if isinstance(value, dict):
        return [{}, dict(reversed(value.items()))]
    return []


@atexit.register
def more():
    """Changes one argument at a time. Every kind of change comes once, then again.
    Two decimal numbers are also changed together."""
    if CALLS:
        print("\n# similar input", flush=True)
    for name, (function, calls) in CALLS.items():
        changes, kinds = {}, collections.Counter()
        places = list(itertools.zip_longest(*calls))
        for args in calls:
            for place, value in enumerate(args):
                for number, other in enumerate(similar(value, places[place])):
                    changed = args[:place] + (other,) + args[place + 1 :]
                    if changed not in calls and changed not in changes.values():
                        kind = (number, place, type(value).__name__)
                        changes[kinds[kind], *kind] = changed
                        kinds[kind] += 1
        for key in sorted(changes)[:20]:
            once(name, function, *changes[key])
        decimal = [place for place, all in enumerate(places) if any(isinstance(one, float) for one in all)]
        if len(decimal) > 1 and len(calls[0]) > decimal[1]:
            for pair in HALVES:
                args = list(calls[0])
                args[decimal[0]], args[decimal[1]] = pair
                once(name, function, *args)


if __name__ == "__main__":
    # rustsure starts the calls from here. Whoever wrote them may have lost the import
    # of `show`, or have made one of their own.
    sys.modules["recorder"] = sys.modules["__main__"]
    path = os.path.abspath("target/rustsure/original.py")
    with open(path, encoding="utf-8") as script:
        tree = ast.parse(script.read(), path)
    tree.body = [part for part in tree.body if getattr(part, "name", "") not in ("show", "once")]
    exec(compile(tree, path, "exec"), {"__name__": "__main__", "__file__": path, "show": show, "once": once})
