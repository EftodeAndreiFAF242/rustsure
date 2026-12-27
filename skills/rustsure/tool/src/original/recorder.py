"""Calls the original program and writes down what it answers.

show(name, function, arguments...) calls it, and at the end also with similar input
that often goes wrong. once(...) calls it only once, for things that remember calls.
"""
import _thread
import ast
import asyncio
import atexit
import collections.abc
import copy
import dataclasses
import enum
import importlib.machinery
import inspect
import itertools
import json
import math
import os
import signal
import sys
import threading
import time

ROOT = os.getcwd()  # the project folder, to import the original from
FOLDER = os.path.join(ROOT, "target", "rustsure")
sys.path.insert(0, ROOT)
sys.dont_write_bytecode = True  # no __pycache__ next to the original
FILE = open(os.path.join(FOLDER, "original.jsonl"), "w", encoding="utf-8")
# What is running now. If it never ends, or is stopped, rustsure reads it here.
NOW = open(os.path.join(FOLDER, "running.txt"), "w", encoding="utf-8")
START = time.monotonic()
CALLS = {}
ANSWERS = []  # what was asked with show(...), to ask it again at the end
# Products of these end in exactly half a cent, where the rounding rules differ.
HALVES = [(a, b) for b in (5.0, 1.0, 25.0) for a in (2.5, 12.5, 37.5, 0.5)]


class Printed:
    """What the original prints is no answer. It goes to the errors, and is noticed."""

    seen = False

    def write(self, text):
        Printed.seen = True
        return sys.stderr.write(text)

    def __getattr__(self, name):
        return getattr(sys.stderr, name)


OUT, sys.stdout = sys.stdout, Printed()
OUT.reconfigure(encoding="utf-8", errors="backslashreplace")


def say(*words):
    print(*words, file=OUT, flush=True)


# --- What must not happen

WRITING = os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC | os.O_APPEND
HARMFUL = tuple(
    """os.remove os.rename os.rmdir os.mkdir os.chmod os.chown os.chflags os.link os.symlink os.truncate os.utime
    os.setxattr os.removexattr os.system os.exec os.posix_spawn os.spawn os.startfile os.fork os.kill
    subprocess. shutil. _winapi.CreateProcess socket.connect socket.bind socket.send socket.getaddrinfo
    socket.gethostby sqlite3.connect http.client. urllib. smtplib. ftplib. imaplib. poplib. nntplib. telnetlib.
    webbrowser. syslog. winreg.CreateKey winreg.DeleteKey winreg.DeleteValue winreg.SetValue""".split()
)


def guard(event, args):
    """Python calls this before everything that reaches outside of the program."""
    if event == "open":
        path, mode, flags = args
        writes = set(mode or "") & set("wax+") or (flags or 0) & WRITING
        if writes and not isinstance(path, int) and path != os.devnull:
            refuse("open(...) for writing")
    elif event.startswith(HARMFUL):
        if event.startswith("socket.") and "socketpair" in places(lambda frame: frame.f_code.co_name[-10:]):
            return  # asyncio talks to itself this way on Windows
        if event == "sqlite3.connect/handle" or event == "sqlite3.connect" and args[0] == ":memory:":
            return
        refuse(event)


def refuse(what):
    """Ends at once: an exception could be caught, and the next line could do harm too."""
    own = places(lambda frame: f"{frame.f_code.co_filename}\n{frame.f_lineno}")
    own = [place.split("\n") for place in own if is_original(place)]
    where = f"{os.path.relpath(own[0][0], ROOT)}, line {own[0][1]}," if own else "the original program"
    now(f"{where} uses `{what}`")
    os._exit(77)


def places(what):
    frame, found = sys._getframe(2), []
    while frame:
        found.append(what(frame))
        frame = frame.f_back
    return found


def is_original(path):
    """Is this a file of the user, and not of Python or of a package?"""
    foreign = (FOLDER, sys.prefix, sys.base_prefix)
    return os.path.isabs(path) and not path.startswith(foreign) and "site-packages" not in path


def now(text):
    NOW.seek(0)
    NOW.truncate()
    NOW.write(text)
    NOW.flush()


# --- One call


def once(name, function, *args, **kwargs):
    """Prints one line for a person or a model, and writes one for rustsure."""
    ask(name, function, args, kwargs, 10)


def ask(name, function, args, kwargs, seconds):
    call = f"{name}({', '.join([*map(shown, args), *(f'{key}={shown(value)}' for key, value in kwargs.items())])})"
    record = {"name": name, "args": plain([*args, *kwargs.values()])}
    record.update(filled(function, args, kwargs))
    now(call)
    began = time.monotonic()
    Printed.seen = False
    text, answer = answered(function, args, kwargs, seconds)
    record.update(answer, prints=Printed.seen)
    say(call, "=>", text)
    print(json.dumps(record), file=FILE, flush=True)
    return call, answer, time.monotonic() - began


def filled(function, args, kwargs):
    """All arguments in the order of the parameters, with the default values: Rust has none."""
    try:
        call = inspect.signature(function).bind(*args, **kwargs)
    except (TypeError, ValueError):
        return {}
    call.apply_defaults()
    empty = [p.name for p in call.signature.parameters.values() if p.kind == p.VAR_KEYWORD]
    return {"all": plain([value for name, value in call.arguments.items() if name not in empty or value])}


def answered(function, args, kwargs, seconds):
    """The answer as text and for the file. Only what the original itself raises is an error."""
    try:
        answer = limited(lambda: finished(function(*copied(args), **copied(kwargs))), seconds)
    except TimeoutError as error:
        if error.args != (LATE,):
            return failed(error)
        return no_answer(f"it did not end within {seconds} s")
    except (RecursionError, MemoryError) as error:
        return no_answer(f"{type(error).__name__}")
    except (Exception, SystemExit) as error:
        return failed(error)
    return shown(answer), {"answer": plain(answer)}


def failed(error):
    text = f"{type(error).__name__}: {error}"
    return f"error {text}", {"error": text.encode("utf-8", "replace").decode()}


def no_answer(why):
    return f"nothing: {why}", {"nothing": why}


LATE = "rustsure"


def limited(call, seconds):
    """A loop without an end must not take all the other answers with it."""
    late = []

    def stop():
        late.append(True)
        if hasattr(signal, "pthread_kill"):
            signal.pthread_kill(threading.main_thread().ident, signal.SIGINT)
        elif hasattr(signal, "raise_signal"):
            signal.raise_signal(signal.SIGINT)
        else:
            _thread.interrupt_main()

    signal.signal(signal.SIGINT, signal.default_int_handler)  # the original may have its own
    timer = threading.Timer(seconds, stop)
    timer.daemon = True
    timer.start()
    try:
        return call()
    except KeyboardInterrupt:
        if late:
            raise TimeoutError(LATE) from None
        raise
    finally:
        timer.cancel()


def finished(answer):
    """Waits for a coroutine, and reads a generator to its end."""
    if inspect.iscoroutine(answer):
        answer = asyncio.run(answer)
    is_lazy = isinstance(answer, collections.abc.Iterator) and not hasattr(answer, "read")
    return list(answer) if is_lazy else answer


def copied(value):
    """The original may change its input. Not everything can be copied, for example an open file."""
    try:
        return copy.deepcopy(value)
    except Exception:
        return value


def shown(value):
    try:
        return repr(value)
    except Exception:
        return f"<{type(value).__name__}>"


def plain(value, inside=()):
    """The value as JSON. What JSON cannot say becomes an object with a `$`."""
    if value is None or isinstance(value, bool):
        return value
    if id(value) in inside or len(inside) > 50:
        return {"$": "a value that contains itself"}
    inside = (*inside, id(value))
    if type(value).__module__ == "numpy" and hasattr(value, "tolist"):
        value = value.tolist()
    if isinstance(value, enum.Enum):
        return {"$enum": value.name, "value": plain(value.value, inside)}
    if isinstance(value, int):
        return int(value) if value.bit_length() < 10_000 else {"$": "a very large number"}
    if isinstance(value, float):
        return float(value) if math.isfinite(value) else {"$float": str(float(value))}
    if isinstance(value, str):
        half = any("\ud800" <= c <= "\udfff" for c in value)
        return {"$": "half a character"} if half else str(value)
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return {"$map": [[f.name, plain(getattr(value, f.name, None), inside)] for f in dataclasses.fields(value)]}
    if isinstance(value, tuple) and hasattr(value, "_fields"):
        return {"$map": [[key, plain(item, inside)] for key, item in zip(value._fields, value)], "$tuple": True}
    if isinstance(value, collections.abc.Mapping):
        return {"$map": [[plain(key, inside), plain(item, inside)] for key, item in value.items()]}
    if isinstance(value, collections.abc.Set):
        return {"$set": sorted((plain(item, inside) for item in value), key=json.dumps)}
    if isinstance(value, (list, tuple, bytes, bytearray, collections.deque)):
        return [plain(item, inside) for item in value]
    return {"$": f"a value of type `{type(value).__name__}`"}


# --- More calls


def show(name, function, *args, **kwargs):
    for call in [args] if kwargs else single(name, function, args):
        remember(name, function, call, kwargs, 10)
        CALLS.setdefault(name, []).append((function, call, kwargs))


def remember(name, function, args, kwargs, seconds):
    call, answer, took = ask(name, function, args, kwargs, seconds)
    if "nothing" not in answer and took < 1:
        ANSWERS.append((name, function, args, kwargs, call, answer))
    return "nothing" in answer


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
    if isinstance(value, enum.Enum) or hasattr(value, "_fields"):
        return []
    if isinstance(value, int):
        return [-value, -value - 1, 0, -1, value + 1]
    if isinstance(value, float):
        return [-value, 0.125, 2.675, 2.5, 0.0, 1234567.891, -123456.789, 999.996, value + 0.005]
    if isinstance(value, str) and any(isinstance(other, str) and is_number(other) for other in others):
        odd = ["1_000", "1__000", "_5", "5_", "- 5", "4.0", "0x1F", str(2**63), str(-(2**63))]
        return ["", f" {value}\n", f"-{value}", f"+{value}", *odd]
    if isinstance(value, str):
        return ["", f" {value} ", f"-{value}", "1_000", f"é{value}ß", "it's a 2nd TEST", f"+{value}", "4.0"]
    if type(value) in (list, tuple, bytes):
        items = list(value)
        return [type(value)(some) for some in ([], items[::-1], items + items[:1], items[:1])]
    if type(value) is dict:
        return [{}, dict(reversed(list(value.items())))]
    return []


def more():
    """Changes one argument at a time. Every kind of change comes once, then again.
    Two decimal numbers are also changed together."""
    if CALLS:
        say("\n# similar input")
    for name, calls in CALLS.items():
        seen = {shown(args) + shown(kwargs) for _, args, kwargs in calls}
        changes, kinds = {}, collections.Counter()
        places = list(itertools.zip_longest(*(args for _, args, _ in calls)))
        for function, args, kwargs in calls:
            for place, value in enumerate(args):
                for number, other in enumerate(similar(value, places[place])):
                    changed = args[:place] + (other,) + args[place + 1 :]
                    if shown(changed) + shown(kwargs) not in seen:
                        seen.add(shown(changed) + shown(kwargs))
                        kind = (number, place, type(value).__name__)
                        changes[(kinds[kind], *kind)] = (function, changed, kwargs)
                        kinds[kind] += 1
        wanted = [changes[key] for key in sorted(changes)[:20]]
        decimal = [place for place, all in enumerate(places) if any(isinstance(one, float) for one in all)][:2]
        for function, args, kwargs in calls:
            if len(decimal) == 2 and len(args) > decimal[1]:
                for pair in HALVES:
                    args = list(args)
                    args[decimal[0]], args[decimal[1]] = pair
                    wanted.append((function, tuple(args), kwargs))
                break
        try_all(name, wanted)


def try_all(name, wanted):
    late = 0
    for number, call in enumerate(wanted):
        if late == 3 or time.monotonic() - START > 40:
            say(f"# {name} is slow, so {len(wanted) - number} more calls with similar input were not made")
            return
        late += remember(name, *call, 2)


def again():
    """An answer that depends on chance, on the clock or on earlier calls is no test."""
    changed = set()
    for name, function, args, kwargs, call, answer in ANSWERS:
        if name in changed or time.monotonic() - START > 50:
            continue
        now(call)
        if answered(function, args, kwargs, 10)[1] != answer:
            changed.add(name)
            say(f"# {name} is not compared: {call} answers differently when it is called again")
            print(json.dumps({"name": name, "changes": call}), file=FILE, flush=True)


@atexit.register
def finish():
    if CALLS:
        more()
        again()
        CALLS.clear()


class Beside:
    """Finds `import helpers` next to the file that says so, as when that file is started by itself."""

    @staticmethod
    def find_spec(name, path=None, target=None):
        if path is not None:
            return None
        files = [file for file in places(lambda frame: frame.f_code.co_filename) if is_original(file)]
        for file in files[:1]:
            folder = os.path.dirname(file)
            while folder.startswith(ROOT) and folder != ROOT:
                found = importlib.machinery.PathFinder.find_spec(name, [folder])
                if found:
                    return found
                folder = os.path.dirname(folder)
        return None if files else package(name)


def package(name):
    """`from shop import x` in the script, and the package is in oldapp/src/shop."""
    found = []
    for folder, names, files in os.walk(ROOT):
        skip = {"target", "node_modules", "site-packages"} | {n for n in names if n[0] == "."}
        names[:] = [n for n in names if n not in skip and not os.path.isfile(os.path.join(folder, n, "pyvenv.cfg"))]
        if name in names or f"{name}.py" in files:
            found.append(importlib.machinery.PathFinder.find_spec(name, [folder]))
    return found[0] if len(found) == 1 else None


sys.meta_path.append(Beside)
if os.environ.get("RUSTSURE_ORIGINAL") != "yes":
    sys.addaudithook(guard)

if __name__ == "__main__":
    # rustsure starts the calls from here. Whoever wrote them may have lost the import
    # of `show`, or have made one of their own.
    sys.modules["recorder"] = sys.modules["__main__"]
    path = os.path.join(FOLDER, "original.py")
    with open(path, encoding="utf-8-sig") as script:
        tree = ast.parse(script.read(), path)
    tree.body = [part for part in tree.body if getattr(part, "name", "") not in ("show", "once")]
    try:
        exec(compile(tree, path, "exec"), {"__name__": "__main__", "__file__": path, "show": show, "once": once})
    except SystemExit as end:
        sys.exit(f"The original program ended itself with sys.exit({end.code!r}) while it was imported.")
    finish()
    # Threads of the original may still run.
    sys.stderr.flush()
    os._exit(0)
