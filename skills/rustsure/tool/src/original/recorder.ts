// Calls the original program and writes down what it answers.
//
// show(name, function, arguments...) calls it, and at the end also with similar input
// that often goes wrong. once(...) calls it only once, for things that remember calls.
import childProcess from "node:child_process";
import cluster from "node:cluster";
import dgram from "node:dgram";
import dns from "node:dns";
import fs from "node:fs";
import module from "node:module";
import net from "node:net";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { inspect } from "node:util";
import vm from "node:vm";
import workers from "node:worker_threads";

type Call = (...args: any[]) => unknown;
type Answer = { answer?: any; error?: string; nothing?: string };
type Asked = { name: string; call: Call; args: any[]; line: string; answer: Answer };

const ROOT = process.cwd();
const FOLDER = path.join(ROOT, "target", "rustsure");
const START = Date.now();
const { writeSync, readFileSync, existsSync, statSync } = fs;
const { setTimeout, clearTimeout } = globalThis;
const end = process.reallyExit?.bind(process) ?? process.exit.bind(process);
const FILE = fs.openSync(path.join(FOLDER, "original.jsonl"), "w");
// What is running now. If it never ends, or is stopped, rustsure reads it here.
const NOW = fs.openSync(path.join(FOLDER, "running.txt"), "w");

const calls = new Map<string, [Call, any[]][]>();
const answers: Asked[] = []; // what was asked with show(...), to ask it again at the end
let waiting: Promise<void>[] = [];
// Products of these end in exactly half a cent, where the rounding rules differ.
const HALVES = [5, 1, 25].flatMap((b) => [2.5, 12.5, 37.5, 0.5].map((a) => [a, b]));

const isDecimal = (value: any) => typeof value === "number" && !Number.isInteger(value);
const isNumberText = (value: any) => typeof value === "string" && value.trim() !== "" && Number.isFinite(Number(value));
const text = (value: unknown) => inspect(value, { depth: 9, breakLength: Infinity, maxArrayLength: null, maxStringLength: null });
const say = (line: string) => void writeSync(1, line + "\n");
const write = (record: object) => void writeSync(FILE, JSON.stringify(record) + "\n");
const now = (line: string) => {
  fs.ftruncateSync(NOW);
  writeSync(NOW, line, 0);
};

// What the original prints is no answer. It goes to the errors, and is noticed.
let printed = false;
process.stdout.write = ((chunk: any, ...rest: any[]) => {
  printed = true;
  return (process.stderr.write as any)(chunk, ...rest);
}) as any;

// --- One call

/** Prints one line for a person or a model, and writes one for rustsure. */
export function once(name: string, call: Call, ...args: any[]) {
  const done = ask(name, call, args, 10_000);
  if (done instanceof Promise) waiting.push(done.then(() => {}));
}

function ask(name: string, call: Call, args: any[], ms: number): Asked | Promise<Asked> {
  const line = `${name}(${args.map(text).join(", ")})`;
  const record = { name, args: args.map((arg) => plain(arg)) };
  now(line);
  printed = false;
  const done = (answer: Answer & { shown: string }): Asked => {
    const { shown, ...rest } = answer;
    say(`${line} => ${shown}`);
    write({ ...record, ...rest, prints: printed });
    return { name, call, args, line, answer: rest };
  };
  const answer = answered(call, args, ms);
  return answer instanceof Promise ? answer.then(done) : done(answer);
}

/** The answer as text and for the file. Only what the original itself throws is an error. */
function answered(call: Call, args: any[], ms: number): any {
  const good = (answer: any) => {
    // A generator is read to its end.
    const lazy = typeof answer?.next === "function" && typeof answer[Symbol.iterator] === "function";
    const value = lazy ? limited(() => [...answer], ms) : answer;
    return { shown: text(value), answer: plain(value) };
  };
  const bad = (error: any) => {
    const nothing = (why: string) => ({ shown: `nothing: ${why}`, nothing: why });
    if (error === LATE || error?.code === "ERR_SCRIPT_EXECUTION_TIMEOUT") return nothing(`it did not end within ${ms / 1000} s`);
    if (error instanceof RangeError && error.message.includes("call stack")) return nothing("it calls itself without an end");
    return { shown: `error ${String(error)}`, error: String(error).toWellFormed() };
  };
  try {
    const answer: any = limited(() => call(...args.map(copy)), ms);
    if (typeof answer?.then !== "function") return good(answer);
    let timer: any;
    const late = new Promise((_, reject) => (timer = setTimeout(() => reject(LATE), ms)));
    return Promise.race([answer, late]).then(good).catch(bad).finally(() => clearTimeout(timer));
  } catch (error) {
    return bad(error);
  }
}

const LATE = Symbol("late");
const CURRENT = Symbol.for("rustsure");
const script = new vm.Script(`globalThis[Symbol.for("rustsure")]()`);

/** A loop without an end must not take all the other answers with it. */
function limited(call: () => unknown, ms: number) {
  (globalThis as any)[CURRENT] = call;
  return script.runInThisContext({ timeout: ms });
}

const isPlain = (value: any) => [Object.prototype, null].includes(Object.getPrototypeOf(value));

/** The original may change its input. An object of a class stays the same one: a copy would lose its methods. */
function copy(value: any): any {
  if (typeof value !== "object" || value === null) return value;
  if (!Array.isArray(value) && !isPlain(value) && ![Map, Set, Date].some((kind) => value instanceof kind)) return value;
  try {
    return structuredClone(value);
  } catch {
    if (Array.isArray(value)) return value.map(copy);
    return isPlain(value) ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, copy(item)])) : value;
  }
}

/** The value as JSON. What JSON cannot say becomes an object with a `$`. */
function plain(value: any, inside: any[] = []): any {
  if (value === undefined || value === null || typeof value === "boolean") return value ?? null;
  if (typeof value === "number") return Number.isFinite(value) && !Object.is(value, -0) ? value : { $float: text(value) };
  if (typeof value === "bigint") return { $int: String(value) };
  if (typeof value === "string") return value.isWellFormed() ? value : { $: "half a character" };
  if (inside.includes(value) || inside.length > 50) return { $: "a value that contains itself" };
  const deeper = (item: any) => plain(item, [...inside, value]);
  if (Array.isArray(value) || (ArrayBuffer.isView(value) && !(value instanceof DataView))) return Array.from(value as any, deeper);
  if (value instanceof Map) return { $map: [...value].map(([key, item]) => [deeper(key), deeper(item)]) };
  if (value instanceof Set) return { $set: [...value].map(deeper), $ordered: true };
  const strange = typeof value !== "object" || [Date, Promise, RegExp, Error, WeakMap, WeakSet].some((kind) => value instanceof kind);
  if (strange) return { $: `a value of type \`${value.constructor?.name ?? typeof value}\`` };
  return { $map: Object.entries(value).filter(([, item]) => item !== undefined).map(([key, item]) => [key, deeper(item)]) };
}

// --- More calls

export function show(name: string, call: Call, ...args: any[]) {
  if (!calls.has(name)) calls.set(name, []);
  for (const one of single(name, call, args)) {
    calls.get(name)!.push([call, one]);
    const done = ask(name, call, one, 10_000);
    if (done instanceof Promise) waiting.push(done.then((asked) => void answers.push(asked)));
    else answers.push(done);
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

/** Input like this one. `others` is what the other calls have in the same place. */
function similar(value: any, others: any[]): any[] {
  if (typeof value === "boolean") return [!value];
  if (typeof value === "bigint") return [0n - value, 0n, -1n, value + 1n];
  // A whole number is probably an index or a count, so it stays whole.
  if (Number.isInteger(value) && !others.some(isDecimal)) return [0 - value, -value - 1, 0, -1, value + 1, 2 ** 31];
  if (typeof value === "number") return [0 - value, -value - 1, 0, 0.125, -2.5, 2.675, NaN, 1234567.891, -123456.789, 999.996, value + 0.5];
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

/** Changes one argument at a time. Every kind of change comes once, then again. Two decimal numbers are also changed together. */
async function more() {
  if (calls.size > 0) say("\n# similar input");
  for (const [name, all] of calls) {
    const seen = new Set(all.map(([, args]) => text(args)));
    const changes = new Map<string, [Call, any[]]>();
    const kinds = new Map<string, number>();
    for (const [call, args] of all) {
      args.forEach((value, place) =>
        similar(value, all.map(([, other]) => other[place])).forEach((other, number) => {
          const kind = `${String(number).padStart(2, "0")} ${place} ${typeof value}`;
          const changed = args.with(place, other);
          if (seen.has(text(changed))) return;
          seen.add(text(changed));
          const count = kinds.get(kind) ?? 0;
          kinds.set(kind, count + 1);
          changes.set(`${String(count).padStart(4, "0")} ${kind}`, [call, changed]);
        }),
      );
    }
    const wanted = [...changes.keys()].sort().slice(0, 20).map((key) => changes.get(key)!);
    const places = Math.max(...all.map(([, args]) => args.length));
    const decimal = Array.from({ length: places }, (_, i) => i).filter((place) => all.some(([, args]) => isDecimal(args[place])));
    const long = all.find(([, args]) => args.length > decimal[1]);
    if (long) for (const [a, b] of HALVES) wanted.push([long[0], long[1].with(decimal[0], a).with(decimal[1], b)]);
    await tryAll(name, wanted);
  }
}

async function tryAll(name: string, wanted: [Call, any[]][]) {
  let late = 0;
  for (const [number, [call, args]] of wanted.entries()) {
    if (late === 3 || Date.now() - START > 40_000) {
      return say(`# ${name} is slow, so ${wanted.length - number} more calls with similar input were not made`);
    }
    const asked = await ask(name, call, args, 2000);
    late += Number(asked.answer.nothing !== undefined);
    answers.push(asked);
  }
}

/** An answer that depends on chance, on the clock or on earlier calls is no test. */
async function again() {
  const changed = new Set<string>();
  for (const { name, call, args, line, answer } of answers) {
    if (changed.has(name) || answer.nothing !== undefined || Date.now() - START > 50_000) continue;
    now(line);
    const { shown, ...second } = await answered(call, args, 10_000);
    if (JSON.stringify(second) === JSON.stringify(answer)) continue;
    changed.add(name);
    say(`# ${name} is not compared: ${line} answers differently when it is called again`);
    write({ name, changes: line });
  }
}

let finished = false;
async function finish() {
  if (finished) return;
  finished = true;
  await Promise.all(waiting);
  await more();
  await again();
}

// --- What must not happen

/** The first file of the user in the list of calls. */
function where() {
  const files = [...(new Error().stack ?? "").matchAll(/(?:at |async |\()(file:\/\/.+?|[A-Za-z]:\\.+?|\/.+?):(\d+):\d+\)?$/gm)];
  const own = files.map(([, file, line]) => [file.startsWith("file:") ? fileURLToPath(file) : file, line]).find(([file]) => !file.startsWith(FOLDER));
  return own ? `${path.relative(ROOT, own[0])}, line ${own[1]},` : "the original program";
}

/** Ends at once: an exception could be caught, and the next line could do harm too. */
function refuse(what: string): never {
  now(`${where()} uses \`${what}\``);
  return end(77) as never;
}

function guard() {
  const forbid = (object: any, name: string, names: RegExp) => {
    for (const key of Object.keys(object)) if (names.test(key) && typeof object[key] === "function") object[key] = () => refuse(`${name}.${key}`);
  };
  const changing = /^(append|chmod|chown|copyFile|cp|createWriteStream|lchmod|lchown|link|lutimes|mkdir|mkdtemp|rename|rm|symlink|truncate|unlink|utimes|writeFile)/;
  for (const disk of [fs, fs.promises] as any[]) {
    forbid(disk, "fs", changing);
    for (const key of ["open", "openSync"]) {
      const open = disk[key];
      const reads = (flags: any) => flags === undefined || typeof flags === "function" || flags === "r" || flags === "rs" || flags === fs.constants.O_RDONLY;
      if (open) disk[key] = (file: any, flags: any, ...rest: any[]) => (reads(flags) ? open.call(disk, file, flags, ...rest) : refuse("fs.open for writing"));
    }
  }
  forbid(childProcess, "child_process", /^(exec|fork|spawn)/);
  forbid(cluster, "cluster", /^fork/);
  forbid(dns, "dns", /^(lookup|resolve|reverse)/);
  forbid(dns.promises, "dns", /^(lookup|resolve|reverse)/);
  forbid(net.Socket.prototype, "net", /^connect$/); // also what fetch, http and tls use
  forbid(net.Server.prototype, "net", /^listen$/);
  forbid(dgram.Socket.prototype, "dgram", /^(send|bind|connect)$/);
  forbid(process, "process", /^(kill|dlopen|binding|abort)$/);
  (workers as any).Worker = class { constructor() { refuse("worker_threads.Worker"); } };
  const sqlite: any = process.getBuiltinModule?.("node:sqlite" as any);
  if (sqlite) sqlite.DatabaseSync = class { constructor() { refuse("node:sqlite"); } };
  module.syncBuiltinESMExports();
}

// --- How the files of the original find each other

const ENDINGS = ["", ".ts", ".mts", ".cts", ".js", ".mjs", ".cjs", ".json", "/index.ts", "/index.mts", "/index.js", "/index.mjs"];

/** Node wants the whole name of a file. TypeScript does not: "./price" and "./price.js" can both be price.ts. */
function file(start: string): string | undefined {
  const typed = start.replace(/\.([mc]?)jsx?$/, ".$1ts");
  return [...ENDINGS.map((ending) => start + ending), typed].find((name) => existsSync(name) && statSync(name).isFile());
}

/** What `paths` and `baseUrl` in the nearest tsconfig.json make of a name such as "@/lib/price". */
function mapped(name: string, from: string): string[] {
  for (let folder = path.dirname(from); ; folder = path.dirname(folder)) {
    const config = path.join(folder, "tsconfig.json");
    if (existsSync(config)) {
      const { baseUrl, paths = {} } = settings(config);
      const base = path.join(folder, baseUrl ?? ".");
      const found = Object.entries<string[]>(paths).flatMap(([pattern, targets]) => {
        const [start, rest] = pattern.split("*");
        const fits = rest === undefined ? name === start : name.startsWith(start) && name.endsWith(rest);
        return fits ? targets.map((target) => path.join(base, target.replace("*", name.slice(start.length, name.length - (rest ?? "").length)))) : [];
      });
      return baseUrl === undefined ? found : [...found, path.join(base, name)];
    }
    if (folder === ROOT || folder === path.dirname(folder)) return [];
  }
}

function settings(config: string): any {
  const code = readFileSync(config, "utf8").replace(/^\uFEFF/, "");
  // It may have comments and commas at the end, but "@lib/*" is a text.
  const clean = code.replace(/("(?:\\.|[^"\\])*")|\/\/.*|\/\*[\s\S]*?\*\//g, "$1").replace(/,(\s*[}\]])/g, "$1");
  try {
    return JSON.parse(clean).compilerOptions ?? {};
  } catch {
    return {};
  }
}

function resolve(name: string, context: any, next: any) {
  try {
    return next(name, context);
  } catch (error) {
    if (!context.parentURL?.startsWith("file:") || name.startsWith("node:")) throw error;
    const from = fileURLToPath(context.parentURL);
    const beside = /^\.{0,2}\//.test(name) ? [path.resolve(path.dirname(from), name)] : mapped(name, from);
    const found = beside.map(file).find(Boolean);
    if (!found) throw error;
    return next(pathToFileURL(found).href, context);
  }
}

const isModule = (code: string) => /^\s*(import\b\s*["'{*\w]|export\b\s*[{*\w])/m.test(code);

/** Takes the types away. Node does it too, but not for an enum, and not for `import` in a package of the older kind. */
function load(url: string, context: any, next: any) {
  const name = url.startsWith("file:") ? fileURLToPath(url) : "";
  // `import data from "./data.json"` is right in TypeScript, but Node wants more words.
  if (name.endsWith(".json") && context.conditions?.includes("import") && context.importAttributes?.type !== "json") {
    return { format: "module", source: `export default ${readFileSync(name, "utf8").replace(/^\uFEFF/, "")}`, shortCircuit: true };
  }
  if (!/\.[mc]?[jt]s$/.test(name) || name.startsWith(FOLDER) || name.includes("node_modules")) return next(url, context);
  const code = readFileSync(name, "utf8");
  const typed = name.endsWith("ts");
  const isNew = !/\.c[jt]s$/.test(name) && (/\.m[jt]s$/.test(name) || isModule(code));
  if (!typed && !isNew) return next(url, context);
  const source = typed ? withoutTypes(code) + (isNew ? typeNames(code) : "") : code;
  return { format: isNew ? "module" : "commonjs", source: isNew ? olderNames(source) + source : source, shortCircuit: true };
}

/** What a file with `import` had too when it was compiled to the older kind of module. */
function olderNames(code: string): string {
  const missing = (name: string) => new RegExp(`(?<![\\w$.])${name}\\b`).test(bare(code)) && !new RegExp(`\\b(const|let|var|function)\\s+${name}\\b`).test(code);
  const values = { require: "process.getBuiltinModule('module').createRequire(import.meta.url)", __dirname: "import.meta.dirname", __filename: "import.meta.filename" };
  return Object.entries(values).filter(([name]) => missing(name)).map(([name, value]) => `const ${name} = ${value}; `).join("");
}

function withoutTypes(code: string): string {
  const strip = (module as any).stripTypeScriptTypes;
  try {
    return strip(code, { mode: "strip" }); // keeps the line numbers
  } catch (error: any) {
    if (error.code !== "ERR_UNSUPPORTED_TYPESCRIPT_SYNTAX") throw error;
    try {
      return strip(code, { mode: "transform" });
    } catch (second: any) {
      if (second.code !== "ERR_INVALID_ARG_VALUE") throw second;
      return strip(writtenOut(code), { mode: "strip" }); // Node 26 has no "transform" any more
    }
  }
}

const TEXTS = /\/\/.*|\/\*[\s\S]*?\*\/|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`/g;
const blank = (part: string) => part.replace(/[^\n]/g, " ");
/** The code with spaces in place of texts and comments, so that a bracket in them does not count. */
const bare = (code: string) => code.replace(TEXTS, blank);

/** The place after the bracket that closes the one at `start`. */
function closed(shape: string, start: number): number {
  for (let i = start, depth = 0; i < shape.length; i++) {
    if ("([{".includes(shape[i])) depth++;
    if (")]}".includes(shape[i]) && --depth === 0) return i + 1;
  }
  return shape.length;
}

/** Cuts a list at the commas that are not inside of brackets. */
function parts(list: string): string[] {
  const code = list.replace(TEXTS, (part) => (part.startsWith("/") ? blank(part) : part)); // no comments
  const shape = bare(code);
  const found: string[] = [];
  for (let start = 0, i = 0; i <= code.length; i++) {
    if (i < code.length && "([{".includes(shape[i])) i = closed(shape, i) - 1;
    else if (i === code.length || shape[i] === ",") {
      found.push(code.slice(start, i));
      start = i + 1;
    }
  }
  return found.filter((part) => part.trim() !== "");
}

/** Writes `enum` and `constructor(private x: number)` as JavaScript. The lines keep their numbers. */
function writtenOut(code: string): string {
  const shape = bare(code);
  let out = "";
  let last = 0;
  const upTo = (place: number) => {
    out += code.slice(last, place);
    last = place;
  };
  for (const found of shape.matchAll(/\b(?:const\s+)?enum\s+(\w+)\s*(?=\{)|\bconstructor\s*(?=\()/g)) {
    const open = found.index + found[0].length;
    const close = closed(shape, open);
    const list = parts(code.slice(open + 1, close - 1));
    upTo(found.index);
    last = close;
    const lines = (part: string) => part.split("\n").length;
    const put = (part: string) => void (out += part + "\n".repeat(lines(code.slice(found.index, close)) - lines(part)));
    if (found[1]) {
      put(enumeration(found[1], list));
      continue;
    }
    const field = /^(\s*)(?:(?:public|private|protected|readonly|override)\s+)+(\w+)/;
    const names = list.map((part) => field.exec(part)?.[2]).filter(Boolean);
    put(`constructor(${list.map((part) => part.replace(field, "$1$2")).join(",")})`);
    const body = /^\s*\{/.exec(shape.slice(close));
    if (!body || names.length === 0) continue;
    upTo(close + body[0].length);
    const above = /^\s*super\s*(?=\()/.exec(shape.slice(last));
    if (above) upTo(closed(shape, last + above[0].length));
    out += (above ? ";" : "") + names.map((name) => ` this.${name} = ${name};`).join("");
  }
  return (out + code.slice(last)).replace(/^(\s*)import\s+(\w+)\s*=\s*require\b/gm, "$1const $2 = require");
}

function enumeration(name: string, list: string[]): string {
  const known: string[] = [];
  const lines = list.map((part) => {
    const [, space, key, value] = /^(\s*)([\w$]+|"[^"]*"|'[^']*')\s*(?:=([\s\S]*))?$/.exec(part.trimEnd()) ?? [];
    if (key === undefined) throw new SyntaxError(`enum ${name} is too difficult for this version of Node`);
    const before = known.at(-1);
    known.push(key.replace(/^["']|["']$/g, ""));
    // `ReadWrite = Read | Write` means the names from above.
    const own = value?.replace(/"[^"]*"|'[^']*'|(?<![\w$.])[A-Za-z_$][\w$]*/g, (word) => (known.includes(word) ? `${name}.${word}` : word));
    return `${space}_add(${JSON.stringify(known.at(-1))}, ${own ?? (before === undefined ? "0" : `${name}[${JSON.stringify(before)}] + 1`)});`;
  });
  const add = `(key, value) => { ${name}[key] = value; if (typeof value === "number") ${name}[value] = key; }`;
  return `var ${name} = (() => { const ${name} = {}, _add = ${add};${lines.join("")} return ${name}; })();`;
}

/** `import { Line } from "./types"` fails without `type`, because a type is gone at run time. So its name stays. */
function typeNames(code: string): string {
  const list = (text: string) => text.split(",").map((part) => part.trim().split(/\s+as\s+/).pop()!);
  const all = (pattern: RegExp) => [...code.matchAll(pattern)].map((found) => found[1]);
  const types = [...all(/^\s*export\s+(?:declare\s+)?(?:interface|type)\s+(\w+)/gm), ...all(/^\s*export\s+type\s*\{([^}]*)\}/gm).flatMap(list)];
  const values = [...all(/^\s*export\s+(?:declare\s+|abstract\s+|async\s+|const\s+(?=enum))*(?:const|let|var|function\*?|class|enum|namespace)\s+(\w+)/gm), ...all(/^\s*export\s*\{([^}]*)\}/gm).flatMap(list)];
  const names = [...new Set(types)].filter((name) => /^\w+$/.test(name) && name !== "default" && !values.includes(name));
  return names.length > 0 ? `\nconst __onlyTypes = undefined; export { ${names.map((name) => `__onlyTypes as ${name}`).join(", ")} };` : "";
}

// --- Start

function stopped(code?: any): never {
  throw new Error(`the program ended itself with process.exit(${code ?? ""})`);
}

// rustsure starts the calls from here. Whoever wrote them may have lost the import of `show`.
if (process.argv[1]?.endsWith("recorder.ts")) {
  process.exit = stopped as any;
  // An error in something that runs on by itself is not the answer to any call.
  for (const event of ["uncaughtException", "unhandledRejection"]) process.on(event, (error) => void console.error("later:", error));
  if (process.env.RUSTSURE_ORIGINAL !== "yes") guard();
  (module as any).registerHooks({ resolve, load });
  Object.assign(globalThis, { once, show });
  import("./original.ts").then(finish).then(
    () => end(0),
    (error) => {
      console.error(error);
      end(1);
    },
  );
} else {
  process.once("beforeExit", finish);
}
