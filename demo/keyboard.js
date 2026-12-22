// Draws a keyboard, and on it which key every press landed on and which key it
// was meant for.

const NS = "http://www.w3.org/2000/svg";
const U = 100; // drawing units per key width
const CAP = 0.47; // half a keycap

/** What is printed on a key. */
export function legend(layout, code) {
  if (code === "Space") return "␣";
  const [plain = "", shift = ""] = layout?.keys[code] ?? [];
  if (/^\p{M}/u.test(plain)) return "◌" + plain;
  // Capitals, as on real keycaps, where Shift gives one.
  if (/^\p{Ll}$/u.test(plain) && /^\p{Lu}$/u.test(shift)) return shift;
  return plain || shift;
}

/** How far apart two keys are, in key widths. */
export function distance(geometry, a, b) {
  const [p, q] = [geometry.keys[a], geometry.keys[b]];
  return Math.hypot(p.x - q.x, p.y - q.y);
}

function el(name, attrs, parent) {
  const e = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  parent?.append(e);
  return e;
}

/** Tab, Shift and the rest: [left edge, right edge, row]. */
function blanks(has) {
  return [
    [has("IntlYen") ? 13.5 : 12.5, 14.5, 0],
    [-0.5, 1, 1],
    [-0.5, 1.25, 2],
    [12.25, 14.5, 2],
    [-0.5, has("IntlBackslash") ? 0.75 : 1.75, 3],
    [has("IntlRo") ? 12.75 : 11.75, 14.5, 3],
    [-0.5, 0.75, 4],
    [0.75, 2, 4],
    [2, 3.25, 4],
    [9.5, 10.75, 4],
    [10.75, 12, 4],
    [12, 13.25, 4],
    [13.25, 14.5, 4],
  ];
}

export class Board {
  constructor(home, geometry) {
    this.home = home;
    this.geometry = geometry;
    this.steps = [];
    new ResizeObserver(() => {
      if (this.layout && this.narrow !== this.isNarrow()) this.draw();
    }).observe(home);
  }

  isNarrow() {
    return this.home.clientWidth < 560;
  }

  /** `active` is the layout that was switched on, if it was the wrong one. */
  show(layout, steps, active = null) {
    this.layout = layout;
    this.active = active;
    this.steps = steps;
    this.draw();
  }

  half(code) {
    if (code === "Space") return 3.125 - (0.5 - CAP);
    return code === "Backslash" ? 0.75 - (0.5 - CAP) : CAP;
  }

  draw() {
    const { geometry, layout, steps } = this;
    const narrow = (this.narrow = this.isNarrow());
    const codes = Object.keys(geometry.keys).filter(
      (c) => c === "Space" || layout.keys[c]?.some(Boolean),
    );
    // On a phone: only the letters, unless the digits are letters or were hit.
    const used = new Set(steps.flatMap((s) => [s.pressed, s.meant]));
    const lettered = (c) => c.startsWith("Digit") && /^\p{L}/u.test(layout.keys[c][0]);
    const digits =
      !narrow || codes.some((c) => geometry.keys[c].y === 0 && (used.has(c) || lettered(c)));
    const wide = (c) => geometry.keys[c].x > 12.6 && geometry.keys[c].y > 0;
    const right = narrow ? (codes.some((c) => wide(c) && used.has(c)) ? 14.5 : 13.05) : 14.5;
    const first = layout.keys.IntlBackslash || digits ? 0.45 : 0.95;
    const left = narrow && !used.has("Backquote") ? first : -0.5;
    const from = digits ? -0.5 : 0.5;
    const pad = 0.16;
    const box = [left - pad, from - pad, right - left + 2 * pad, 4.5 - from + 2 * pad].map(
      (v) => v * U,
    );

    const svg = el("svg", { viewBox: box.join(" "), class: narrow ? "narrow" : "", role: "img" });
    svg.setAttribute("aria-label", `Keyboard: ${layout.name}`);
    el("rect", { x: box[0], y: box[1], width: box[2], height: box[3], rx: 26, class: "case" }, svg);

    const cap = (x0, x1, y, parent) => {
      const at = { x: x0 * U + 3, width: (x1 - x0) * U - 6, rx: 13 };
      el("rect", { ...at, y: (y - 0.5) * U + 3, height: U - 6, class: "side" }, parent);
      el("rect", { ...at, y: (y - 0.5) * U + 3, height: U - 13, class: "cap" }, parent);
    };
    const inside = (x0, x1, y) => x1 > left && x0 < right && y >= from;
    for (const [x0, x1, y] of blanks((c) => codes.includes(c))) {
      const [a, b] = [Math.max(x0, left), Math.min(x1, right)];
      if (inside(a, b, y) && b - a > 0.3) cap(a, b, y, el("g", { class: "blank" }, svg));
    }
    this.keys = new Map();
    for (const code of codes) {
      const { x, y } = geometry.keys[code];
      const half = this.half(code) + (0.5 - CAP);
      const [a, b] = [Math.max(x - half, left), Math.min(x + half, right)];
      if (!inside(a, b, y) || b - a < 0.6) continue;
      const g = el("g", { class: "k" }, svg);
      cap(a, b, y, g);
      if (code !== "Space") {
        const text = el("text", { x: (a + 0.25) * U, y: (y - 0.05) * U }, g);
        text.textContent = legend(layout, code);
        if (this.active && legend(this.active, code) !== text.textContent) {
          const old = el("text", { x: (b - 0.22) * U, y: (y + 0.31) * U, class: "old" }, g);
          old.textContent = legend(this.active, code);
        }
      }
      this.keys.set(code, g);
    }

    const mark = (code, name) => this.keys.get(code)?.classList.add(name);
    const arrows = el("g", { class: "arrows" }, svg);
    this.arrows = new Map(); // "from>to" to its drawing
    steps.forEach((s, i) => {
      if (s.meant) mark(s.meant, s.kind === "skip" ? "skipped" : "aimed");
      if (s.pressed && s.kind !== "hit") mark(s.pressed, "landed");
      const name = this.arrowName(s);
      if (name && !this.arrows.has(name)) this.arrows.set(name, this.arrow(s, i, arrows));
    });
    this.home.replaceChildren(svg);
    this.svg = svg;
  }

  arrowName(s) {
    return s.pressed && s.meant && s.pressed !== s.meant ? `${s.pressed}>${s.meant}` : null;
  }

  arrow({ pressed, meant }, i, parent) {
    const at = (code, other) => {
      const k = this.geometry.keys[code];
      const reach = code === "Space" ? 2.6 : 0;
      const x = k.x + Math.max(-reach, Math.min(reach, this.geometry.keys[other].x - k.x));
      return [x, k.y + 0.15];
    };
    const [a, b] = [at(pressed, meant), at(meant, pressed)];
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    // Bent to one side, so that a swap shows as two arrows. Long ones go over
    // the top, clear of the keys in between.
    const far = Math.hypot(dx, dy) > 2.2;
    const bend = far ? -0.5 * Math.sign(dx || 1) : 0.16;
    const c = [(a[0] + b[0]) / 2 - dy * bend, (a[1] + b[1]) / 2 + dx * bend];
    const mix = (p, q, t) => [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
    // Stop a little inside the key that was meant.
    const k = this.geometry.keys[meant];
    const half = this.half(meant) - 0.1;
    let t = 0.3;
    for (; t < 1; t += 0.02) {
      const p = mix(mix(a, c, t), mix(c, b, t), t);
      if (Math.abs(p[0] - k.x) < half && Math.abs(p[1] - k.y) < CAP - 0.1) break;
    }
    const mid = mix(a, c, t);
    const end = mix(mid, mix(c, b, t), t);
    const len = Math.hypot(end[0] - mid[0], end[1] - mid[1]) || 1;
    const [ux, uy] = [(end[0] - mid[0]) / len, (end[1] - mid[1]) / len];
    const pt = (p) => p.map((v) => (v * U).toFixed(1)).join(" ");
    const size = 0.17;
    const back = [end[0] - ux * size, end[1] - uy * size];
    const wing = (s) => [back[0] - uy * size * 0.62 * s, back[1] + ux * size * 0.62 * s];
    const line = `M${pt(a)}Q${pt(mid)} ${pt(back)}`;
    const head = `M${pt(end)}L${pt(wing(1))}L${pt(wing(-1))}Z`;

    const g = el("g", { class: "arrow" }, parent);
    g.style.setProperty("--i", i);
    el("path", { d: line, class: "halo line", pathLength: 1 }, g);
    el("path", { d: head, class: "halo head" }, g);
    el("circle", { cx: a[0] * U, cy: a[1] * U, r: 11, class: "dot" }, g);
    el("path", { d: line, class: "line", pathLength: 1 }, g);
    el("path", { d: head, class: "head" }, g);
    return g;
  }

  /** Brings one step forward, or none. */
  point(i) {
    const s = this.steps[i];
    this.svg.classList.toggle("pointing", Boolean(s));
    for (const e of this.svg.querySelectorAll(".on")) e.classList.remove("on");
    if (!s) return;
    for (const code of [s.pressed, s.meant]) this.keys.get(code)?.classList.add("on");
    this.arrows.get(this.arrowName(s))?.classList.add("on");
  }

  /** Shows a key of the real keyboard going down or up. */
  press(code, down) {
    this.keys?.get(code)?.classList.toggle("down", down);
  }
}
