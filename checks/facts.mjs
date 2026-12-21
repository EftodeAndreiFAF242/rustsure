// Checks the JavaScript column of port-from-typescript.md against a real Node.
import { deepStrictEqual } from "node:assert";

const facts = [
  [Math.round(-2.5), -2], [Math.round(2.5), 3], [Math.round(0.49999999999999994), 0],
  [-7 % 2, -1], [4294967297 | 0, 1], [-1.5 | 0, -1], [2147483648 | 0, -2147483648], [1 << 32, 1],
  ["🦀".length, 2], ["hello".slice(-3), "llo"], ["hello".substring(5, 2), "llo"], ["hello".substring(-3, 2), "he"],
  [[10, 9, 1].sort(), [1, 10, 9]], [0 || 5, 5], [0 ?? 5, 0], [null ?? 5, 5],
  [Object.keys({ b: 1, 2: 1, a: 1, 1: 1 }), ["1", "2", "b", "a"]],
  [JSON.stringify({ a: 1.0, b: NaN, c: undefined }), '{"a":1,"b":null}'],
  [parseInt("42px"), 42], [Number(""), 0], [[1][99], undefined],
  ["aa".replace("a", "b"), "ba"], ["aa".replaceAll("a", "b"), "bb"],
  [new Date(2024, 0, 31).getMonth(), 0],
];
for (const [got, want] of facts) deepStrictEqual(got, want);
console.log(`${facts.length} JavaScript facts hold`);
