// Calls the original program and writes down what it answers.
//
// show(name, function, arguments...) calls it, and at the end also with similar input
// that often goes wrong. once(...) calls it only once, for things that remember calls.
import { appendFileSync, writeFileSync } from "node:fs";
import { inspect } from "node:util";

type Call = (...args: any[]) => unknown;
const FILE = "target/rustsure/original.jsonl";
const calls = new Map<string, [Call, any[][]]>();
// Products of these end in exactly half a cent, where the rounding rules differ.
const HALVES = [5, 1, 25].flatMap((b) => [2.5, 12.5, 37.5, 0.5].map((a) => [a, b]));
const isDecimal = (value: any) => typeof value === "number" && !Number.isInteger(value);
const isNumberText = (value: any) => typeof value === "string" && value.trim() !== "" && Number.isFinite(Number(value));
const text = (value: unknown) => inspect(value, { depth: 9, breakLength: Infinity, maxArrayLength: null, maxStringLength: null });
writeFileSync(FILE, "");

/** Prints one line for a person or a model, and writes one for rustsure. */
export function once(name: string, call: Call, ...args: any[]) {
  const start = `${name}(${args.map(text).join(", ")}) =>`;
  const record: any = { name, args: plain(args) };
  try {
    const answer = call(...structuredClone(args));
    record.answer = plain(answer);
    console.log(start, text(answer));
  } catch (error) {
    record.error = String(error);
    console.log(start, "error", record.error);
  }
  appendFileSync(FILE, JSON.stringify(record) + "\n");
}

export function show(name: string, call: Call, ...args: any[]) {
  if (!calls.has(name)) calls.set(name, [call, []]);
  for (const one of single(name, call, args)) {
    once(name, call, ...one);
    calls.get(name)![1].push(one);
  }
}

/** Small models put several calls into one: show("half", half, 1, 2, 3). JavaScript ignores the rest without a word. */
function single(name: string, call: Call, args: any[]): any[][] {
  const most = call.length;
  const params = String(call).replace(/^(async )?\w+ *=>/, "").split(")")[0];
  // With a default value or a rest parameter, `length` is not the whole truth.
  if (args.length <= most || /=|\.\.\./.test(params) || /\barguments\b/.test(String(call))) return [args];
  if (most === 0 || args.length % most !== 0) {
    throw new TypeError(`${name} takes ${most} argument(s), but here it gets ${args.length}. Write one show(...) for each call.`);
  }
  return Array.from({ length: args.length / most }, (_, i) => args.slice(i * most, (i + 1) * most));
}

/** The value as JSON. What JSON cannot say becomes {"$": text}. */
function plain(value: any): any {
  if (value === undefined || value === null || typeof value === "boolean") return value ?? null;
  if (typeof value === "number") return Number.isFinite(value) ? value : { $float: String(value) };
  if (typeof value === "string") return value.isWellFormed() ? value : { $: "half a character" };
  if (Array.isArray(value)) return Array.from(value, plain);
  const simple = typeof value === "object" && ![Map, Set, Date, Promise, RegExp].some((kind) => value instanceof kind);
  return simple ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, plain(item)])) : { $: text(value) };
}

/** Input like this one. `others` is what the other calls have in the same place. */
function similar(value: any, others: any[]): any[] {
  if (typeof value === "boolean") return [!value];
  // A whole number is probably an index or a count, so it stays whole.
  if (Number.isInteger(value) && !others.some(isDecimal)) return [-value, -value - 1, 0, -1, value + 1, 2 ** 31];
  if (typeof value === "number") return [-value, -value - 1, 0, 0.125, -2.5, 2.675, NaN, 1234567.891, -123456.789, 999.996, value + 0.5];
  if (others.some(isNumberText)) return ["", ` ${value}\n`, `-${value}`, `+${value}`, "12px", "1_000", "1,000", "4.0", ".5", "1e3", "0x1F", "- 5"];
  if (typeof value === "string") return ["", ` ${value} `, `-${value}`, "1_000", `é${value}ß`, "it's a 2nd TEST", "4.0", "10", "👍🏽" + value];
  if (Array.isArray(value)) {
    const more = [[], [...value].reverse(), [...value, ...value.slice(0, 1)], value.slice(0, 1)];
    // As keys of an object, texts that look like whole numbers come first.
    const key = (i: number) => ["10", "b", "2", "1"][i % 4];
    if (value.length > 1 && value.every((item) => typeof item === "string")) more.push(value.map((_, i) => key(i)));
    if (value.length > 1 && value.every((item) => Array.isArray(item) && typeof item[0] === "string")) {
      more.push(value.map((item, i) => [key(i), ...item.slice(1)]));
    }
    return more;
  }
  if (value === null) return [undefined];
  return [];
}

// Changes one argument at a time. Every kind of change comes once, then again.
// Two decimal numbers are also changed together.
process.on("exit", () => {
  if (calls.size > 0) console.log("\n# similar input");
  for (const [name, [call, all]] of calls) {
    const seen = new Set(all.map(text));
    const changes = new Map<string, any[]>();
    const kinds = new Map<string, number>();
    for (const args of all) {
      args.forEach((value, place) =>
        similar(value, all.map((other) => other[place])).forEach((other, number) => {
          const kind = `${number} ${place} ${typeof value}`;
          const changed = args.with(place, other);
          if (seen.has(text(changed))) return;
          seen.add(text(changed));
          const count = kinds.get(kind) ?? 0;
          kinds.set(kind, count + 1);
          changes.set(`${String(count).padStart(4, "0")} ${kind}`, changed);
        }),
      );
    }
    for (const key of [...changes.keys()].sort().slice(0, 20)) once(name, call, ...changes.get(key)!);
    const decimal = all[0].map((_, place) => place).filter((place) => all.some((args) => isDecimal(args[place])));
    if (decimal.length > 1) {
      for (const [a, b] of HALVES) once(name, call, ...all[0].with(decimal[0], a).with(decimal[1], b));
    }
  }
});

// rustsure starts the calls from here. Whoever wrote them may have lost the import of `show`.
if (process.argv[1]?.endsWith("recorder.ts")) {
  Object.assign(globalThis, { once, show });
  import("./original.ts").catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
}
