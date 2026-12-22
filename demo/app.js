import { Board, distance, legend } from "./keyboard.js";
import { EXAMPLES, SAMPLES } from "./samples.js";

const $ = (id) => document.getElementById(id);
const ui = Object.fromEntries(
  ["lang", "layout", "also", "typed", "meant", "loading", "progress", "retry", "status", "copy",
   "slop", "again", "note", "presses", "others", "alternatives"].map((id) => [id, $(id)]),
);
const RTL = new Set(["ar", "fa", "he", "ur"]);
const names = new Intl.DisplayNames(["en"], { type: "language" });
const count = (n, one, many = one + "s") => `${n} ${n === 1 ? one : many}`;

// ---------------------------------------------------------------- the engine

const worker = new Worker("worker.js", { type: "module" });
const waiting = new Map();
let nextId = 0;

worker.onmessage = ({ data }) => {
  const w = waiting.get(data.id);
  if (data.progress) return w.progress?.(data.progress);
  waiting.delete(data.id);
  if ("error" in data) w.reject(new Error(data.error));
  else w.resolve(data.value);
};
worker.onerror = () => failed(new Error("this browser could not start the engine"));

function call(task, args, progress) {
  return new Promise((resolve, reject) => {
    waiting.set(++nextId, { resolve, reject, progress });
    worker.postMessage({ id: nextId, task, args });
  });
}

/** Runs `job` again whenever it was asked for while busy, never twice at once. */
function latest(job) {
  let again = false;
  let busy = null;
  return () => {
    again = true;
    busy ??= (async () => {
      try {
        while (again) {
          again = false;
          await job();
        }
      } finally {
        busy = null;
      }
    })();
    return busy;
  };
}

// ----------------------------------------------------------------- the state

const state = {
  lang: "en",
  layout: "us",
  also: "",
  ready: false,
  held: false, // the last word is still being typed
  truth: "", // the sentence behind the sloppy one
  seed: 7,
  words: [], // every changed word
  selected: null,
  chosen: new Map(), // typed word to the reading that was picked by hand
  steps: [],
};
let sizes = {};
let index = {};
let board;
const layoutFiles = new Map();

async function json(path) {
  const reply = await fetch(path);
  if (!reply.ok) throw new Error(`${path}: ${reply.status} ${reply.statusText}`);
  return reply.json();
}

function layoutFile(id) {
  if (!layoutFiles.has(id)) layoutFiles.set(id, json(`data/layouts/${id}.json`));
  return layoutFiles.get(id);
}

const alsoPairs = () => (state.also ? [[state.also, index[state.also][0]]] : []);

// --------------------------------------------------------------- setting up

function fill(select, options, value) {
  select.replaceChildren(...options.map(([v, text]) => new Option(text, v)));
  select.value = value;
  select.disabled = options.length < 2;
}

async function setUp({ lang = state.lang, layout, also = state.also }) {
  state.ready = false;
  state.lang = lang;
  state.also = also === lang ? "" : also;
  state.layout = layout ?? (index[lang].includes(state.layout) ? state.layout : index[lang][0]);
  const languages = Object.keys(sizes)
    .map((l) => [l, names.of(l)])
    .sort((a, b) => a[1].localeCompare(b[1]));
  fill(ui.lang, languages, lang);
  fill(ui.also, [["", "nothing else"], ...languages.filter(([l]) => l !== lang)], state.also);
  const files = await Promise.all(index[lang].map(layoutFile));
  fill(ui.layout, files.map((f) => [f.id, f.name]), state.layout);
  board.show(await layoutFile(state.layout), []);
  await load();
}

let loads = 0;
async function load() {
  const mine = ++loads;
  ui.loading.hidden = false;
  ui.retry.hidden = true;
  ui.progress.hidden = false;
  ui.progress.removeAttribute("value");
  $("loading-text").textContent = "Starting the engine";
  const pairs = [[state.lang, state.layout], ...alsoPairs()];
  const mb = (n) => (n / 1e6).toFixed(1);
  try {
    await call("open", { pairs, sizes }, ({ lang, done, total, building }) => {
      if (mine !== loads) return;
      if (total && !building) ui.progress.value = done / total;
      else ui.progress.removeAttribute("value");
      $("loading-text").textContent = building
        ? `Getting ${names.of(lang)} ready`
        : `Loading ${names.of(lang)}: ${mb(done)}${total ? ` of ${mb(total)}` : ""} MB`;
    });
  } catch (e) {
    if (mine === loads) failed(e);
    return;
  }
  if (mine !== loads) return;
  ui.loading.hidden = true;
  state.ready = true;
  ui.slop.disabled = !SAMPLES[state.lang];
  if (state.truth) await slip();
  else await correct();
}

function failed(e) {
  ui.loading.hidden = false;
  ui.progress.hidden = true;
  ui.retry.hidden = false;
  $("loading-text").textContent = `The engine could not be loaded (${e.message}).`;
}

// --------------------------------------------------------------- correcting

const correct = latest(async () => {
  if (!state.ready) return;
  const typed = ui.typed.value;
  const held = state.held ? (/\S+$/.exec(typed)?.[0] ?? "") : "";
  const text = typed.slice(0, typed.length - held.length);
  const { lang, layout } = state;
  const result = await call("correct", { text, lang, layout, also: alsoPairs() });
  if (!state.ready) return;
  await render(result, held);
});

/** What a changed word shows: the engine's reading, or the one picked by hand. */
const shown = (change) => state.chosen.get(change.from.toLowerCase()) ?? change.to;

async function render({ parts, msPerWord }, held) {
  const before = state.words[state.selected];
  const focused = document.activeElement?.dataset?.word;
  state.words = [];
  let start = 0;
  let output = "";
  const pieces = []; // [text, index of the changed word or null]
  for (const line of parts) {
    let at = 0;
    for (const change of line.changes) {
      pieces.push([line.typed.slice(at, change.start), null]);
      pieces.push([shown(change), state.words.length]);
      state.words.push({ line, change, start: start + change.start, piece: pieces.length - 1 });
      at = change.end;
    }
    pieces.push([line.typed.slice(at) + line.gap, null]);
    start += line.typed.length + line.gap.length;
  }
  output = pieces.map((p) => p[0]).join("");
  state.pieces = pieces;
  state.output = output + held;

  const wrong = state.truth ? stillWrong(output, state.truth) : { ranges: [] };
  const isWrong = (a, b) => wrong.ranges.some(([c, d]) => a < d && c < b);
  const nodes = [];
  let at = 0;
  for (const [text, word] of pieces) {
    if (word !== null) {
      const { change } = state.words[word];
      const b = document.createElement("button");
      b.type = "button";
      b.dataset.word = word;
      b.textContent = text;
      b.className = text === change.from ? "word kept" : "word";
      b.title = `Typed: ${change.from}`;
      b.classList.toggle("wrong", isWrong(at, at + text.length));
      nodes.push(b);
    } else {
      for (const m of text.matchAll(/\s+|\S+/g)) {
        const a = at + m.index;
        if (isWrong(a, a + m[0].length)) {
          const s = document.createElement("span");
          s.className = "wrong";
          s.textContent = m[0];
          nodes.push(s);
        } else nodes.push(m[0]);
      }
    }
    at += text.length;
  }
  if (held) {
    const s = document.createElement("span");
    s.className = "held";
    s.textContent = held;
    nodes.push(s);
  }
  ui.meant.replaceChildren(...nodes);
  if (focused) ui.meant.querySelector(`[data-word="${focused}"]`)?.focus();

  const total = output.split(/\s+/).filter(Boolean).length;
  const changed = state.words.length;
  if (msPerWord !== null) state.ms = msPerWord;
  const speed = state.ms >= 0 ? `, ${state.ms.toFixed(1)} ms per word` : "";
  ui.status.textContent = total
    ? `${count(total, "word")}, ${changed || "none"} changed${speed}`
    : "";
  ui.copy.hidden = !total;
  if (state.truth) {
    $("slop-text").textContent =
      `${state.slipped.missed} of ${state.slipped.presses} presses hit the wrong key. ` +
      `${wrong.right} of ${wrong.total} words came back right.`;
  }

  let next = state.words.findIndex(
    (w) => before && w.start === before.start && w.change.from === before.change.from,
  );
  if (next < 0 && state.truth) {
    const length = (w) => w.change.from.length;
    next = state.words.reduce((b, w, i) => (b < 0 || length(w) > length(state.words[b]) ? i : b), -1);
  }
  await select(next < 0 ? state.words.length - 1 : next);
}

/** Compares with the sentence that was meant, word by word. */
function stillWrong(output, truth) {
  const cut = (s) =>
    [...s.matchAll(/\S+/g)].map((m) => ({
      word: m[0].replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "").toLowerCase(),
      range: [m.index, m.index + m[0].length],
    }));
  const [a, b] = [cut(output), cut(truth).filter((t) => t.word)];
  // Longest common subsequence, so that one lost space does not shift the rest.
  const best = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      best[i][j] =
        a[i].word === b[j].word
          ? best[i + 1][j + 1] + 1
          : Math.max(best[i + 1][j], best[i][j + 1]);
    }
  }
  const ranges = [];
  let j = 0;
  a.forEach((t, i) => {
    while (j < b.length && t.word !== b[j].word && best[i][j + 1] > best[i + 1][j]) j++;
    if (j < b.length && t.word === b[j].word) j++;
    else if (t.word) ranges.push(t.range);
  });
  return { ranges, right: best[0][0], total: b.length };
}

// ------------------------------------------------------- explaining one word

let asked = 0;
async function select(i) {
  const mine = ++asked;
  state.selected = i;
  for (const b of ui.meant.querySelectorAll("[data-word]")) {
    b.setAttribute("aria-pressed", String(Number(b.dataset.word) === i));
  }
  const word = state.words[i];
  if (!word) {
    const empty = !ui.typed.value.trim();
    const own = await layoutFile(state.layout);
    if (mine !== asked) return;
    ui.note.textContent = empty
      ? "Type something, or pick an example."
      : "Nothing to correct here. Every word reads fine as it is.";
    ui.presses.replaceChildren();
    ui.others.hidden = true;
    state.steps = [];
    board.show(own, []);
    $("corner").hidden = true;
    return;
  }
  const { line, change } = word;
  const near = (from, to) => {
    const text = state.pieces.slice(from, to).map((p) => p[0]).join("");
    return from === 0 ? text.split("\n").pop() : text.split("\n")[0];
  };
  const meant = shown(change);
  const { steps, alternatives } = await call("ask", {
    typed: change.from,
    meant,
    left: near(0, word.piece),
    right: near(word.piece + 1, undefined),
    lang: line.lang,
    layout: line.layout,
    reading: line.reading,
    typing: line.typing,
    count: 5,
  });
  const active = line.reading.kind === "wrong_layout" ? line.reading.active : null;
  const [layout, was] = await Promise.all([layoutFile(line.layout), active && layoutFile(active)]);
  if (mine !== asked) return;
  state.steps = steps;
  ui.note.textContent = describe(steps, line, layout, was);
  board.show(layout, steps, was);
  $("corner").hidden = !was;
  if (was) $("corner").textContent = `Small letters: ${was.name}`;
  showPresses(steps, layout, was, RTL.has(line.lang));
  showAlternatives(alternatives, change, meant);
}

function describe(steps, line, layout, was) {
  if (was) return `Right keys, wrong layout: ${was.name} was on instead of ${layout.name}.`;
  const { reading } = line;
  if (reading.kind === "shifted_hands") {
    const hands = reading.hand === "both" ? "Both hands were" : `The ${reading.hand} hand was`;
    return `${hands} resting one key too far to the ${reading.columns > 0 ? "right" : "left"}.`;
  }
  const of = (kind) => steps.filter((s) => s.kind === kind && !s.habit);
  const slips = of("slip");
  const said = [];
  if (slips.length) {
    const next = slips.filter(
      (s) => s.pressed && s.meant && distance(board.geometry, s.pressed, s.meant) < 1.6,
    ).length;
    const presses = steps.filter((s) => s.kind !== "skip").length;
    const where =
      next === slips.length ? (next === 1 ? "right next to the one meant" : "each next to the one meant")
      : next ? `${next} of them next to the one meant`
      : "";
    said.push(`${slips.length} of ${count(presses, "press", "presses")} hit the wrong key${where && `, ${where}`}.`);
  }
  if (of("swap").length) said.push("Two keys went down in the wrong order.");
  if (of("skip").length) said.push(`${count(of("skip").length, "key was", "keys were")} never pressed.`);
  if (of("extra").length) said.push(`${count(of("extra").length, "press", "presses")} too many.`);
  if (steps.some((s) => s.habit && s.kind !== "hit")) {
    said.push(said.length ? "The rest is a common misspelling." : "A common misspelling, not a slip of the fingers.");
  }
  return said.join(" ") || "The right keys, written another way.";
}

function showPresses(steps, layout, was, rtl) {
  const name = (l, code) => (code ? legend(l, code) : "?");
  ui.presses.dir = rtl ? "rtl" : "ltr";
  ui.presses.style.setProperty("--n", steps.length);
  ui.presses.replaceChildren(
    ...steps.map((s, i) => {
      const down = s.kind === "skip" ? "" : name(was ?? layout, s.pressed);
      const up = s.kind === "extra" ? "" : name(layout, s.meant);
      const li = document.createElement("li");
      li.className = s.kind;
      li.dataset.step = i;
      const say = document.createElement("span");
      say.className = "hidden";
      say.textContent = !down ? `Never pressed ${up}` : !up ? `Pressed ${down} by accident`
        : s.kind === "hit" && !was ? `Pressed ${down}` : `Pressed ${down}, meant ${up}`;
      li.append(say);
      for (const [cls, text] of [["down", down], ["link", ""], ["up", up]]) {
        const e = document.createElement("span");
        e.className = cls;
        e.ariaHidden = "true";
        e.textContent = text;
        li.append(e);
      }
      return li;
    }),
  );
}

function showAlternatives(found, change, current) {
  const list = found.map((a) => [a.text, a.probability]);
  if (!list.some(([t]) => t === current)) list.unshift([current, null]);
  if (!list.some(([t]) => t === change.from)) list.push([change.from, null]);
  const percent = (p) => (p >= 0.995 ? "over 99%" : p < 0.01 ? "under 1%" : `${Math.round(100 * p)}%`);
  ui.alternatives.replaceChildren(
    ...list.map(([text, p]) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "other";
      b.setAttribute("aria-pressed", String(text === current));
      b.style.setProperty("--p", p ?? 0);
      b.dataset.text = text;
      const word = document.createElement("span");
      word.textContent = text;
      word.dir = "auto";
      const chance = document.createElement("small");
      chance.textContent = text === change.from ? (p ? `as typed, ${percent(p)}` : "as typed") : p === null ? "" : percent(p);
      b.append(word, chance);
      return b;
    }),
  );
  ui.others.hidden = false;
}

// ------------------------------------------------------------ sloppy fingers

const slip = latest(async () => {
  const text = SAMPLES[state.lang];
  if (!state.ready || !text) return;
  const { lang, layout, seed } = state;
  const spread = ui.slop.value / 100;
  state.slipped = await call("slip", { text, lang, layout, spread, seed });
  state.truth = text;
  state.held = false;
  ui.typed.value = state.slipped.text;
  grow();
  ui.again.hidden = false;
  await correct();
});

function endSample() {
  state.truth = "";
  ui.slop.value = 0;
  ui.again.hidden = true;
  $("slop-text").textContent = "Drag to type a sentence with worse and worse aim.";
}

// -------------------------------------------------------------------- events

function grow() {
  ui.typed.style.height = "auto";
  ui.typed.style.height = `${ui.typed.scrollHeight + 2}px`;
}

let pause;
ui.typed.addEventListener("input", (e) => {
  if (state.truth) endSample();
  grow();
  // Leave a word alone until it is finished, or the typist stops to think.
  const end = ui.typed.selectionEnd === ui.typed.value.length;
  state.held = Boolean(end && e.inputType?.startsWith("insert") && e.inputType !== "insertFromPaste");
  clearTimeout(pause);
  if (state.held) {
    pause = setTimeout(() => {
      state.held = false;
      correct();
    }, 600);
  }
  correct();
});
for (const [event, down] of [["keydown", true], ["keyup", false]]) {
  ui.typed.addEventListener(event, (e) => board?.press(e.code, down));
}
ui.typed.addEventListener("blur", () => {
  for (const code of board?.keys?.keys() ?? []) board.press(code, false);
});

$("setup").addEventListener("submit", (e) => e.preventDefault());
const change = (settings) => {
  state.chosen.clear();
  setUp(settings).catch(failed);
};
ui.lang.addEventListener("change", () => change({ lang: ui.lang.value }));
ui.layout.addEventListener("change", () => change({ layout: ui.layout.value }));
ui.also.addEventListener("change", () => change({ also: ui.also.value }));
ui.retry.addEventListener("click", () => location.reload());

ui.meant.addEventListener("click", (e) => {
  const b = e.target.closest("[data-word]");
  if (b) select(Number(b.dataset.word));
});

ui.alternatives.addEventListener("click", async (e) => {
  const b = e.target.closest("[data-text]");
  const word = state.words[state.selected];
  if (!b || !word) return;
  state.chosen.set(word.change.from.toLowerCase(), b.dataset.text);
  await correct();
  const again = [...ui.alternatives.children].find((x) => x.dataset.text === b.dataset.text);
  again?.focus();
});

const point = (e) => {
  const li = e.target.closest?.("[data-step]");
  board.point(li ? Number(li.dataset.step) : -1);
};
ui.presses.addEventListener("pointerover", point);
ui.presses.addEventListener("pointerdown", point);
ui.presses.addEventListener("pointerleave", () => board.point(-1));

document.querySelector(".examples").addEventListener("click", (e) => {
  const example = EXAMPLES[e.target.closest("[data-example]")?.dataset.example];
  if (!example) return;
  if (state.truth) endSample();
  clearTimeout(pause);
  state.chosen.clear();
  state.held = false;
  ui.typed.value = example.text;
  grow();
  const also = example.also ?? state.also;
  if (state.lang !== "en" || state.layout !== "us" || also !== state.also || !state.ready) {
    setUp({ lang: "en", layout: "us", also }).catch(failed);
  } else correct();
});

ui.slop.addEventListener("input", slip);
ui.again.addEventListener("click", () => {
  state.seed += 1;
  if (ui.slop.value === "0") ui.slop.value = 35;
  slip();
});

ui.copy.addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText(state.output);
    ui.copy.textContent = "Copied";
  } catch {
    ui.copy.textContent = "Copying is blocked here";
  }
  setTimeout(() => (ui.copy.textContent = "Copy the result"), 1500);
});

// --------------------------------------------------------------------- start

async function main() {
  const [geometry, layouts, models] = await Promise.all([
    json("data/geometry.json"),
    json("data/layouts/index.json"),
    json("models/index.json"),
  ]);
  index = layouts.languages;
  board = new Board($("board"), geometry);
  for (const [lang, { size }] of Object.entries(models.models)) {
    if (index[lang]) sizes[lang] = size;
  }
  for (const b of document.querySelectorAll("[data-example]")) {
    const { also } = EXAMPLES[b.dataset.example];
    b.hidden = !sizes.en || Boolean(also && !sizes[also]);
  }
  grow();
  const lang = sizes.en ? "en" : Object.keys(sizes)[0];
  await setUp({ lang, layout: index[lang][0] });
}

main().catch(failed);
