"""Do the scripts that `rustsure drive` hands to an agent find the usual traps?

One friendly call goes in. The traps have to come out by themselves."""

import json, shutil, subprocess, sys, tempfile
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent.parent / "skills/rustsure/tool/src/original"

PYTHON = '''
def split(a, b): return a // b, a % b
def money(x): return f"{x:,.2f}"
def number(s): return int(s)
def share(amount, rate): return round(amount * rate / 100, 2)
def wipe(path): print("wiped", path)
'''
PYTHON_CALLS = '''
from legacy.old import split, money, number, share, wipe
show("split", split, 60, 15)
show("money", money, 12.5)
show("number", number, "10", "77")
show("share", share, 100, 20)
show("share", share, 80.5, 7.5)
once("wipe", wipe, "/tmp/x")
'''
PYTHON_TRAPS = ["split(60, -16) => (-4, -4)", "split(60, 0) => error ZeroDivisionError", "money(0.125) => '0.12'",
                "number('1_000') => 1000", "number(' 10\\n') => 10", "number('') => error ValueError",
                "number('1__000') => error ValueError", "share(2.5, 5.0) => 0.12", "share(37.5, 1.0) => 0.38", "number('77') => 77"]

TYPESCRIPT = '''
export const whole = (n: number) => Math.round(n);
export const order = (ids: number[]) => ids.sort();
export const cents = (a: number, rate: number) => Math.round(a * rate) / 100;
export const parse = (s: string) => parseInt(s, 10);
export const sums = (list: [string, number][]) => {
  const all: Record<string, number> = {};
  for (const [key, n] of list) all[key] = (all[key] ?? 0) + n;
  return Object.keys(all).join();
};
export const size = (s: string | null) => s!.length;
export const wipe = (path: string) => console.log("wiped", path);
'''
TYPESCRIPT_CALLS = '''
import { cents, parse, sums, whole, order, size, wipe } from "../../legacy/old.ts";
show("whole", whole, 3.2, 8.5);
show("both", (a, b = 2) => a + b, 1, 5);
show("one", n => n, 4, 6);
show("cents", cents, 80.5, 7.5);
show("parse", parse, "10");
show("sums", sums, [["b", 1], ["a", 2], ["c", 3]]);
show("order", order, [1, 2, 10]);
show("size", size, "abc");
show("size", size, null);
once("wipe", wipe, "/tmp/x");
'''
TYPESCRIPT_TRAPS = ["whole(-2.5) => -2", "whole(NaN) => NaN", "size('') => 0", "order([ 1, 2, 10 ]) => [ 1, 10, 2 ]",
                    "order([]) => []", "size('👍🏽abc') => 7", "size(null) => error TypeError",
                    "cents(2.5, 5) => 0.13", "parse('12px') => 12", "parse('- 5') => NaN",
                    "whole(8.5) => 9", "both(1, 5) => 6", "one(6) => 6",
                    "sums([ [ '10', 1 ], [ 'b', 2 ], [ '2', 3 ] ]) => '2,10,b'"]


def run(name, original, calls, traps, command, keep=True):
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / "legacy").mkdir()
        (root / "target/rustsure").mkdir(parents=True)
        (root / "legacy/old").with_suffix(name).write_text(original, encoding="utf-8")
        script = root / f"target/rustsure/original{name}"
        shutil.copy(SCRIPTS / f"recorder{name}", script.parent)
        start = (SCRIPTS / f"original{name}").read_text(encoding="utf-8") if keep else ""
        script.write_text(start + calls, encoding="utf-8")
        done = subprocess.run([*command, str(script.with_name(f"recorder{name}"))], cwd=root, capture_output=True, encoding="utf-8", timeout=60)
        records = [json.loads(line) for line in (root / "target/rustsure/original.jsonl").read_text(encoding="utf-8").splitlines()]
    assert done.returncode == 0, done.stderr
    assert len(records) == done.stdout.count(" => "), "every line has to be there for the test writer too"
    missing = [trap for trap in traps if trap not in done.stdout]
    assert not missing, f"{name}: not found: {missing}\n{done.stdout}"
    assert (done.stdout + done.stderr).count("wiped") == 1, f"{name}: once() has to call exactly once"
    print(f"ok  original{name}{'' if keep else ' without its first line'}: {len(traps)} traps found, {done.stdout.count(' => ')} calls")


def refused(name, original, calls, words, command):
    """A call with a wrong number of arguments must not become an answer."""
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / "target/rustsure").mkdir(parents=True)
        for file in ("recorder", "original"):
            shutil.copy(SCRIPTS / f"{file}{name}", root / "target/rustsure")
        with open(root / f"target/rustsure/original{name}", "a", encoding="utf-8") as script:
            script.write(original + calls)
        done = subprocess.run([*command, f"target/rustsure/recorder{name}"], cwd=root, capture_output=True, encoding="utf-8", timeout=60)
    assert done.returncode != 0 and words in done.stderr, f"{name}: {done.stdout}{done.stderr}"
    print(f"ok  original{name}: a wrong number of arguments is refused")


OWN = "def show(*args): print('mine')\n"  # small models do this
NODE = ["node", "--experimental-strip-types", "--no-warnings"]
run(".py", PYTHON, PYTHON_CALLS, PYTHON_TRAPS, [sys.executable, "-X", "utf8"])
run(".py", PYTHON, OWN + PYTHON_CALLS, PYTHON_TRAPS, [sys.executable, "-X", "utf8"], keep=False)
run(".ts", TYPESCRIPT, TYPESCRIPT_CALLS, TYPESCRIPT_TRAPS, NODE)
run(".ts", TYPESCRIPT, TYPESCRIPT_CALLS, TYPESCRIPT_TRAPS, NODE, keep=False)
refused(".py", "def add(a, b): return a + b\n", 'show("add", add, 1, 2, 3)\n', "add takes 2 argument(s), but here it gets 3", [sys.executable, "-X", "utf8"])
refused(".ts", "const add = (a: number, b: number) => a + b;\n", 'show("add", add, 1, 2, 3);\n', "add takes 2 argument(s), but here it gets 3", NODE)

# Node 26 can only take types away. What the recorder writes out itself has to do the same as the "transform" of Node 22 to 25.
WRITTEN_OUT = r"""
const module = require("node:module");
const code = module.stripTypeScriptTypes(require("node:fs").readFileSync(process.argv[1], "utf8"));
const writtenOut = new Function(code.slice(code.indexOf("const TEXTS"), code.indexOf("/** `import { Line }")) + "; return writtenOut;")();
const cases = [
  "enum L { Low, High }\nout(L);",
  "enum L { A = 3, B, C = 'x', 'd-e' = 9, F }\nout(L);",
  "const n = 4;\nenum P { Read = 1 << 0, Write = 1 << 1, Both = Read | Write, Odd = n, Neg = -1, More = P.Read + 5 }\nout(P);",
  "enum L { // the {first}\n  A, // one, two\n  /* B */ C = \"a, } b\", // last\n}\nout(L);",
  "function f() { const enum L { A, B } return L.B; }\nout(f(), 'enum X { A }');",
  "class A { constructor(public cb: (a: number, b: { c: number }) => number = (a, b) => a, private m: Map<string, number> = new Map()) {} }\nout(new A().cb(3, { c: 1 }), Object.keys(new A()));",
  "class A { constructor(protected a: number) {} }\nclass B extends A { constructor(a: number, public b: string) { super(a + (1)); this.b += '!'; } }\nout({ ...new B(1, 'x') });",
  "class A { constructor(a: number); constructor(a: string); constructor(public a: any) {} }\nout({ ...new A('q') });",
  "enum E { A }\nconst r = 'https://a'.replace(/^https?:\\/\\//, ''); const q = 'a\"b'.replace(/\"/g, '{');\nout(E, r, q);",
  "class A { constructor(\n    private readonly a: number, // the first\n    public b: string,\n  ) {\n    out(this.a, this.b);\n  }\n}\nnew A(1, 'b');",
];
const run = (code) => { const got = []; new Function("out", code)((...all) => got.push(all)); return JSON.stringify(got); };
try { module.stripTypeScriptTypes("", { mode: "transform" }); } catch { console.log("not compared, this Node has no transform"); process.exit(); }
for (const code of cases) {
  const own = module.stripTypeScriptTypes(writtenOut(code));
  const same = run(own) === run(module.stripTypeScriptTypes(code, { mode: "transform" })) && own.split("\n").length === code.split("\n").length;
  if (!same) throw new Error("not the same:\n" + code + "\n\n" + own);
}
console.log(`${cases.length} the same as in Node`);
"""
done = subprocess.run(["node", "--no-warnings", "-e", WRITTEN_OUT, str(SCRIPTS / "recorder.ts")], capture_output=True, encoding="utf-8", timeout=60)
assert done.returncode == 0, done.stderr
print("ok  recorder.ts: enums and constructors,", done.stdout.strip())
