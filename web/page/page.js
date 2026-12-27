import { EXAMPLES } from "./examples.js";

const $ = (id) => document.getElementById(id);

// Where on the line a finding is. The check itself only gives the line.
const SPOTS = {
  "unwrap": /\.unwrap(_err|_unchecked)?\(\)/,
  "unfinished": /(todo|unimplemented)!\([^)]*\)?/,
  "escape-hatch": /static mut|(mem::)?transmute|Box::leak|mem::forget/,
  "dropped-error": /let _ =|\.ok\(\);/,
  "panic": /(panic|unreachable)!/,
  "silenced-lint": /#!?\[allow\([^\]]*\]?/,
  "unsafe": /\bunsafe\b/,
  "ignored-test": /#\[ignore[^\]]*\]?/,
};
const LIMIT = 2000;
const texts = { old: "", new: "" };
let side = "new";
let seen = new Set();
let wasm = null;

function run() {
  const encoder = new TextEncoder();
  const [before, after] = [encoder.encode(texts.old), encoder.encode(texts.new)];
  const at = wasm.input(before.length + after.length);
  const room = new Uint8Array(wasm.memory.buffer, at, before.length + after.length);
  room.set(before);
  room.set(after, before.length);
  const length = wasm.check(before.length);
  const answer = new Uint8Array(wasm.memory.buffer, wasm.output(), length);
  return JSON.parse(new TextDecoder().decode(answer));
}

function draw() {
  const lines = texts[side].split("\n");
  const tooLong = [texts.old, texts.new].some((text) => text.split("\n").length > LIMIT);
  const result = wasm && !tooLong ? run() : { added: [], removed: [], findings: [] };
  const changed = new Set(side === "new" ? result.added : result.removed);
  // Without an old version every line is new, and colour would say nothing.
  const plain = !texts.old || !texts.new;

  $("view").replaceChildren(...lines.map((line, i) => {
    const row = document.createElement("span");
    row.dataset.n = i + 1;
    if (changed.has(i + 1) && !plain) row.className = side === "new" ? "added" : "removed";
    row.textContent = line;
    return row;
  }));
  const shown = side === "new" ? result.findings : [];
  mark(shown, lines);
  annotate(shown);
  tell(result.findings, tooLong);
}

function mark(findings, lines) {
  const probe = document.createElement("span");
  probe.style.cssText = "display:inline-block;padding:0;min-height:0;visibility:hidden;position:absolute";
  probe.textContent = "0".repeat(100);
  $("view").append(probe);
  const wide = probe.getBoundingClientRect().width / 100;
  probe.remove();
  const now = new Set();
  $("marks").replaceChildren(...findings.filter((f) => f.line).map((finding) => {
    const line = lines[finding.line - 1] ?? "";
    const named = finding.rule === "blocking-in-async" && /`([^`]+)`/.exec(finding.why);
    const hit = named ? { index: line.indexOf(named[1]), 0: named[1] } : SPOTS[finding.rule]?.exec(line);
    const spot = hit && hit.index >= 0 ? hit : { index: line.search(/\S|$/), 0: line.trim() };
    const row = $("view").children[finding.line - 1];
    const columns = (text) => [...text].reduce((n, c) => (c === "\t" ? n + 4 - (n % 4) : n + 1), 0);
    const left = parseFloat(getComputedStyle(row).paddingLeft) + columns(line.slice(0, spot.index)) * wide;
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", ring(left, row.offsetTop, spot[0].length * wide, row.offsetHeight));
    path.setAttribute("pathLength", "1");
    const key = finding.rule + line;
    now.add(key);
    path.setAttribute("class", (finding.stops ? "" : "soft ") + (seen.has(key) ? "" : "fresh"));
    return path;
  }));
  seen = now;
}

// The ring of the mark: it starts inside, runs anticlockwise, and ends outside of its start.
function ring(x, y, width, height) {
  const [cx, cy, rx, ry] = [x + width / 2, y + height / 2, width / 2 + 8, height * 0.6];
  const steps = 24;
  const points = Array.from({ length: steps + 1 }, (_, i) => {
    const angle = (-55 - (326 * i) / steps) * (Math.PI / 180);
    const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
    const size = (0.92 + (0.24 * i) / steps) * (Math.abs(cos) ** 2.5 + Math.abs(sin) ** 2.5) ** (-1 / 2.5);
    return `${(cx + rx * size * cos).toFixed(1)} ${(cy + ry * size * sin).toFixed(1)}`;
  });
  return `M${points.join("L")}`;
}

function annotate(findings) {
  const notes = findings.map((finding) => {
    const note = document.createElement("li");
    if (!finding.stops) note.className = "soft";
    const title = document.createElement("b");
    title.textContent = finding.rule + (finding.line ? `, line ${finding.line}` : "");
    note.append(title);
    const why = finding.why.replace("; if the behaviour changed on purpose, say so and pass --allow-fewer-tests", ". Look at the version before: what did they check?");
    const text = why[0].toUpperCase() + why.slice(1);
    text.split("`").forEach((part, i) => {
      const piece = i % 2 ? document.createElement("code") : document.createTextNode(part);
      if (i % 2) piece.textContent = part;
      note.append(piece);
    });
    return note;
  });
  // Findings with a line stand next to it; the others come last.
  const place = (f) => (f.line ? $("view").children[f.line - 1].offsetTop : Infinity);
  const order = findings.map((f, i) => [place(f), notes[i]]).sort((a, b) => a[0] - b[0]);
  $("notes").replaceChildren(...order.map(([, note]) => note));
  // Measure all, then move all. In turns, the browser lays out the page once for each note.
  const heights = order.map(([, note]) => note.offsetHeight);
  let free = 0;
  order.forEach(([top, note], i) => {
    const y = Math.max(free, Number.isFinite(top) ? top : free);
    note.style.top = `${y}px`;
    free = y + heights[i] + 14;
  });
  $("notes").style.minHeight = getComputedStyle(notes[0] ?? $("notes")).position === "absolute" ? `${free}px` : "";
}

function tell(findings, tooLong) {
  const stops = findings.filter((f) => f.stops).length;
  const [first, second] = !wasm ? ["Loading the check", ""]
    : tooLong ? [`This page takes up to ${LIMIT} lines.`, "Install the tool to check more."]
    : !texts.new.trim() && !texts.old.trim() ? ["Nothing to check yet.", "Paste Rust code above. Put the version before the change under “Before”, and only the changed lines are judged."]
    : stops ? [`rustsure stops this change: ${stops} ${stops === 1 ? "finding" : "findings"}.`, "A stop is a question. If there is a good reason, write it in the code: // rustsure: ok <reason>"]
    : ["No shortcut found in this change.", "The tool would now build it and run Clippy and the tests."];
  const small = document.createElement("small");
  small.textContent = second;
  const line = document.createElement(stops && !tooLong ? "span" : "div");
  line.textContent = first;
  $("verdict").replaceChildren(line, small);
}

function show(which) {
  side = which;
  $("show-old").setAttribute("aria-pressed", String(which === "old"));
  $("show-new").setAttribute("aria-pressed", String(which === "new"));
  $("text").setAttribute("aria-label", `Rust code ${which === "old" ? "before" : "after"} the change`);
  $("text").placeholder = which === "old" ? "The version before the change (optional)" : "Paste Rust code here";
  $("text").value = texts[which];
  draw();
}

function pick(index) {
  [texts.old, texts.new] = EXAMPLES[index].slice(1);
  document.querySelectorAll("#examples button").forEach((b, i) => b.setAttribute("aria-pressed", String(i === index)));
  seen = new Set();
  show("new");
}

function theme(name) {
  document.documentElement.dataset.theme = name;
  $("theme").textContent = name === "dark" ? "Light mode" : "Dark mode";
}

EXAMPLES.forEach(([name], index) => {
  const item = document.createElement("li");
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = name;
  button.addEventListener("click", () => {
    pick(index);
    if (!texts.new) $("text").focus();
  });
  item.append(button);
  $("examples").append(item);
});
$("show-old").addEventListener("click", () => show("old"));
$("show-new").addEventListener("click", () => show("new"));
$("text").addEventListener("input", () => {
  texts[side] = $("text").value;
  draw();
});
$("theme").addEventListener("click", () => {
  const next = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
  theme(next);
  try { localStorage.setItem("theme", next); } catch { /* private windows may refuse */ }
});
window.addEventListener("resize", draw);

try { theme(localStorage.getItem("theme") === "light" ? "light" : "dark"); } catch { theme("dark"); }
pick(0);
fetch("rustsure.wasm")
  .then((response) => (response.ok ? response.arrayBuffer() : Promise.reject(new Error(String(response.status)))))
  .then((bytes) => WebAssembly.instantiate(bytes))
  .then(({ instance }) => {
    wasm = instance.exports;
    seen = new Set();
    draw();
  })
  .catch((error) => {
    console.error(error);
    $("verdict").textContent = "The check did not load. Reload the page, or open it in a newer browser.";
  });
