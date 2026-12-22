// Runs the examples of the page through the real WebAssembly file.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { EXAMPLES } from "./page/examples.js";

const file = new URL("page/rustsure.wasm", import.meta.url);
const { instance } = await WebAssembly.instantiate(await readFile(file));
const wasm = instance.exports;

function run(before, after) {
  const [old, now] = [before, after].map((text) => new TextEncoder().encode(text));
  const at = wasm.input(old.length + now.length);
  new Uint8Array(wasm.memory.buffer, at).set(old);
  new Uint8Array(wasm.memory.buffer, at + old.length).set(now);
  const length = wasm.check(old.length);
  const answer = new Uint8Array(wasm.memory.buffer, wasm.output(), length);
  return JSON.parse(new TextDecoder().decode(answer));
}

const EXPECTED = {
  "Crashes on bad input": ["weaker-tests", "weaker-tests", "blocking-in-async:4", "unwrap:5"],
  "Skips the failing test": ["ignored-test:12"],
  "Unsafe shortcut": ["escape-hatch:1", "silenced-lint:3", "unsafe:5"],
  "A good change": [],
  "Your own code": [],
};
assert.deepEqual(EXAMPLES.map(([name]) => name), Object.keys(EXPECTED));
for (const [name, before, after] of EXAMPLES) {
  const { findings } = run(before, after);
  assert.deepEqual(findings.map((f) => f.rule + (f.line ? `:${f.line}` : "")), EXPECTED[name], name);
  assert(findings.every((f) => f.stops), name);
}

// Text that is not plain ASCII, and quotes and tabs in the answer.
const odd = run("", 'fn a() {\n\t"\u{1F980} \u0103".parse::<u8>().unwrap();\n}\n');
assert.deepEqual(odd.findings.map((f) => [f.rule, f.line]), [["unwrap", 2]]);
assert.deepEqual(run("a\nb\nc\n", "a\nx\nc\n"), { added: [2], removed: [2], findings: [] });
console.log(`the page finds what it promises in ${EXAMPLES.length} examples`);
