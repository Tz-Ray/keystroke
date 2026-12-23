// Runs the engine away from the page, so that typing never waits for it.
import init, { Keystroke } from "./engine/keystroke_wasm.js";

let engine;
const layouts = new Set();
const models = new Set();
let cold = true; // the browser still has to optimise the engine
let known = new Map(); // what is on the page, corrected, by what was typed

const start = (async () => {
  const [geometry] = await Promise.all([get("data/geometry.json"), init()]);
  engine = new Keystroke(await geometry.text());
})();

async function get(path) {
  const reply = await fetch(path);
  if (!reply.ok) throw new Error(`${path}: ${reply.status} ${reply.statusText}`);
  return reply;
}

async function fetchModel(lang, size, report) {
  const reply = await get(`models/${lang}.ksm`);
  const total = size || Number(reply.headers.get("Content-Length")) || 0;
  let bytes = new Uint8Array(total || 1 << 20);
  let done = 0;
  const reader = reply.body.getReader();
  for (;;) {
    const { value, done: end } = await reader.read();
    if (end) break;
    if (done + value.length > bytes.length) {
      const more = new Uint8Array(Math.max(bytes.length * 2, done + value.length));
      more.set(bytes);
      bytes = more;
    }
    bytes.set(value, done);
    done += value.length;
    report({ lang, done, total });
  }
  return bytes.subarray(0, done);
}

/**
 * What is corrected on its own: lines, and the sentences of long lines, so that
 * typing on in a long text does not mean reading all of it again.
 */
function parts(text) {
  const out = [];
  for (const line of text.split("\n")) {
    if (out.length) out.at(-1).gap += "\n";
    let typed = "";
    for (const sentence of line.length > 160 ? line.match(/.+?[.!?…]+\s+|.+$/gs) : [line]) {
      typed += sentence;
      if (typed.length < 80) continue;
      const end = typed.trimEnd();
      out.push({ typed: end, gap: typed.slice(end.length) });
      typed = "";
    }
    if (typed || !line) out.push({ typed, gap: "" });
  }
  return out;
}

const tasks = {
  /** Loads what is missing for these languages and layouts. */
  async open({ pairs, sizes }, report) {
    await start;
    const began = performance.now();
    for (const [lang, layout] of pairs) {
      if (!layouts.has(layout)) {
        engine.addLayout(await (await get(`data/layouts/${layout}.json`)).text());
        layouts.add(layout);
      }
      if (!models.has(lang)) {
        const bytes = await fetchModel(lang, sizes[lang], report);
        report({ lang, done: bytes.length, total: bytes.length, building: true });
        engine.addModel(bytes);
        models.add(lang);
      }
      engine.prepare(lang, layout);
    }
    return { ms: performance.now() - began };
  },

  correct({ text, lang, layout, also }) {
    const how = JSON.stringify([lang, layout, also]);
    const others = JSON.stringify(also);
    const now = new Map();
    let ms = 0;
    let words = 0;
    const done = parts(text).map(({ typed, gap }) => {
      const key = how + typed;
      let r = now.get(key) ?? known.get(key);
      if (!r) {
        if (cold && typed.trim()) {
          engine.correct(typed, lang, layout, others);
          cold = false;
        }
        const began = performance.now();
        const json = engine.correct(typed, lang, layout, others);
        ms += performance.now() - began;
        words += typed.split(/\s+/).filter(Boolean).length;
        r = JSON.parse(json);
      }
      now.set(key, r);
      return { ...r, typed, gap };
    });
    known = now;
    return { parts: done, msPerWord: words ? ms / words : null };
  },

  ask(question) {
    return JSON.parse(engine.ask(JSON.stringify(question)));
  },

  slip({ text, lang, layout, spread, seed }) {
    return JSON.parse(engine.slip(text, lang, layout, spread, seed));
  },
};

onmessage = async ({ data: { id, task, args } }) => {
  try {
    const value = await tasks[task](args, (progress) => postMessage({ id, progress }));
    postMessage({ id, value });
  } catch (e) {
    postMessage({ id, error: String(e?.message ?? e) });
  }
};
