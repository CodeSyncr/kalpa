// Two roots grow from Kalpa's feet down through every layer as you scroll, and
// join the line that the letters of कल्प hang from at the bottom.
import { calm, clamp, run, small, Spring } from '/site/motion.js';

const NS = 'http://www.w3.org/2000/svg', STEP = 9;
const scene = document.querySelector('.scene'), layers = [...document.querySelectorAll('.layer')], tree = document.querySelector('.tree'), end = document.querySelector('.end'), fill = end.querySelector('.fill');
const parts = [scene, ...layers].map(el => {
  const svg = document.createElementNS(NS, 'svg');
  svg.classList.add('roots'); svg.setAttribute('aria-hidden', 'true');
  if (el === scene) el.insertBefore(svg, tree); else el.querySelector('.edge').after(svg);
  return { el, svg, paths: [] };
});

let strands = [], word = null, seed = 5;
const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
const top = el => el.getBoundingClientRect().top + scrollY;

/** A smooth line through the points, as evenly spaced samples. */
function trace(points, wobble) {
  const out = [], n = points.length - 1;
  // Which way the line runs at a point: from the one before it to the one after.
  const way = i => {
    const a = points[Math.max(0, i - 1)], b = points[Math.min(n, i + 1)], l = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
    return [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
  };
  let s = 0;
  for (let i = 0; i < n; i++) {
    // Each stretch bends by its own length only. With one strength for all of
    // them, a long stretch throws the short one before it into a hook.
    const a = points[i], b = points[i + 1], u = way(i), v = way(i + 1), len = Math.hypot(b[0] - a[0], b[1] - a[1]), steps = Math.max(2, Math.ceil(len / STEP));
    for (let k = i ? 1 : 0; k <= steps; k++) {
      const t = k / steps, q = t * t, c = q * t, at = j => (2 * c - 3 * q + 1) * a[j] + (c - 2 * q + t) * len * u[j] + (3 * q - 2 * c) * b[j] + (c - q) * len * v[j];
      const x = at(0), y = at(1), last = out[out.length - 1];
      if (last) s += Math.hypot(x - last.x, y - last.y);
      out.push({ x, y, s });
    }
  }
  const p = rnd() * 9, q = rnd() * 9;
  out.forEach((o, i) => {
    const a = out[Math.max(0, i - 1)], b = out[Math.min(out.length - 1, i + 1)], l = Math.hypot(b.x - a.x, b.y - a.y) || 1;
    o.nx = -(b.y - a.y) / l; o.ny = (b.x - a.x) / l;
    o.w = wobble * (Math.sin(o.s / 61 + p) + .6 * Math.sin(o.s / 27 + q)) * Math.min(1, o.s / 120);
  });
  for (const o of out) { o.x += o.nx * o.w; o.y += o.ny * o.w; }
  // How far down the root has got by each sample, for finding the tip.
  let low = -1e9;
  for (const o of out) o.low = low = Math.max(low, o.y);
  return out;
}

/** The outline of samples a to b, thinning to a point at `tip`. */
function outline(line, a, b, tip, wide, point, oy) {
  let l = '', r = '';
  for (let i = a; i <= b; i++) {
    const o = line[i], w = Math.max(.2, wide(o.s) * Math.min(1, Math.max(0, (tip - o.s) / point)) ** .6) / 2;
    l += `${i === a ? 'M' : 'L'}${(o.x + o.nx * w).toFixed(1)} ${(o.y + o.ny * w - oy).toFixed(1)}`;
    r = `L${(o.x - o.nx * w).toFixed(1)} ${(o.y - o.ny * w - oy).toFixed(1)}` + r;
  }
  return l + r + 'Z';
}

function build() {
  seed = 5;
  const W = document.documentElement.clientWidth, g = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--g')) || 0, thin = small.matches;
  const margin = thin ? 24 : Math.min(80, W * .0556), L = thin ? 9 : margin * .5, R = W - L, big = thin ? 11 : 22, fine = thin ? 3.5 : 7;
  const t = tree.getBoundingClientRect(), foot = { x: t.left + t.width / 2, y: t.top + scrollY + t.height * .975 }, u = t.width / 100;
  const tops = layers.map(top), pad = thin ? 70 : 118, box = end.getBoundingClientRect(), bar = { y: box.top + scrollY + box.height * 56 / 645, l: box.left, r: box.right, h: box.height * 112 / 645 };
  // From lane to lane, crossing where a layer begins, above its words.
  const lanes = right => {
    // Off to its own side at once, then down. On a phone both go down the right
    // edge, where there are no words.
    const d = right ? 1 : -1, p = thin
      ? [[foot.x + (right ? 6 : 1) * u, foot.y - 5 * u], [foot.x + (right ? 27 : 16) * u, foot.y + (right ? 7 : 13) * u], [W - (right ? 12 : 26), foot.y + (right ? 20 : 27)], [W - (right ? 6 : 17), foot.y + 80], [W - (right ? 9 : 18), tops[0] - (right ? 60 : 110)]]
      : [[foot.x + d * 6 * u, foot.y - 5 * u], [foot.x + d * 27 * u, foot.y + 9 * u], [foot.x + d * (right ? 47 : 40) * u, foot.y + 34 * u], [foot.x + d * (right ? 52 : 38) * u, foot.y + 66 * u]];
    let side = right;
    if (!thin && tops[0] - p[3][1] > 160) p.push([foot.x + d * (right ? 66 : 62) * u, tops[0] - 90]);
    tops.forEach((y, i) => {
      if (i) { const from = side ? R : L, d = side ? -1 : 1; side = !side; p.push([from, y - 260], [from + d * W * .02, y - 110], [from + d * W * .11, y - 30], [W * .5, y + pad * .42]); }
      const x = side ? R : L;
      const d = side ? -1 : 1;
      if (!thin || i || !right) p.push([x + d * W * .13, y + pad - 14], [x + d * W * .035, y + pad + (thin ? 14 : 30)]);
      p.push([x, y + pad + (thin ? 80 : 150)]);
      if (i === tops.length - 1) p.push([x, bar.y - (thin ? 70 : 130)]);
    });
    // Into the bar of the word, from its own side.
    p.push(side ? [bar.r + (thin ? 2 : 14), bar.y - (thin ? 22 : 44)] : [bar.l - (thin ? 2 : 14), bar.y - (thin ? 22 : 44)], [side ? bar.r - bar.h * .8 : bar.l + bar.h * .8, bar.y]);
    return p;
  };
  // Small roots stop short of words.
  const words = [...document.querySelectorAll('h2, .intro, .note, .lede > p, .row, .meaning, .small, .stage-dock, .bench, .quarry, table')].map(el => el.getBoundingClientRect()).map(b => [b.left - 14, b.top + scrollY - 14, b.right + 14, b.bottom + scrollY + 14]);
  const free = (x, y) => x > 3 && x < W - 3 && !words.some(b => x > b[0] && x < b[2] && y > b[1] && y < b[3]);
  strands = [];
  [false, true].forEach((right, n) => {
    const line = trace(lanes(right), thin ? 1.6 : 4), total = line[line.length - 1].s;
    const wide = s => { const e = total - s; return fine + (big - fine) * (1 - s / total) ** 1.6 + Math.max(0, 1 - s / (60 * u)) ** 2 * 13 * u + (e < 110 ? (1 - e / 110) ** 2 * bar.h * .8 : 0); };
    strands.push({ line, total, wide, point: thin ? 90 : 190, back: !n, from: 0, side: 0 });
    // Short ones straight from the foot.
    if (n) for (const [x, len] of thin ? [[-3, 17]] : [[-3, 62], [3.5, 40]]) {
      const tap = trace(thin ? [[foot.x - 5 * u, foot.y - 5 * u], [foot.x - 26 * u, foot.y + 6 * u], [foot.x - 48 * u, foot.y + len * u]] : [[foot.x + x * u, foot.y - 4 * u], [foot.x + x * 1.6 * u, foot.y + len * .35 * u], [foot.x + x * .4 * u, foot.y + len * .7 * u], [foot.x + x * 2.4 * u, foot.y + len * u]], 1), all = tap[tap.length - 1].s;
      strands.push({ line: tap, total: all, wide: q => 9 * u * (1 - q / all) ** .9 + .6, point: 30, back: x < 0, from: 0, side: 'b' });
    }
    // Small roots to either side, shorter where there are words beside them.
    for (let s = 120 + rnd() * 120; s < total - 300; s += (thin ? 130 : 150) + rnd() * 190) {
      const i = line.findIndex(o => o.s >= s), o = line[i], next = line[Math.min(i + 4, line.length - 1)], along = Math.atan2(next.y - o.y, next.x - o.x), steep = Math.abs(Math.sin(along));
      const turn = rnd() < .5 ? -1 : 1, len = (thin ? 26 : 60) + rnd() * (steep > .8 ? (thin ? 10 : 40) : (thin ? 60 : 170));
      let a = along + turn * (.5 + rnd() * .7), x = o.x, y = o.y;
      const pts = [[x, y]];
      for (let k = 0; k < 5; k++) { a += (Math.PI / 2 - a) * .3 + (rnd() - .5) * .6; x += Math.cos(a) * len / 5; y += Math.sin(a) * len / 5; if (!free(x, y)) break; pts.push([x, y]); }
      if (pts.length < 3) continue;
      const twig = trace(pts, thin ? .6 : 1.4), all = twig[twig.length - 1].s, root = wide(s) * .55;
      strands.push({ line: twig, total: all, wide: q => root * (1 - q / all) ** .8 + .6, point: 50, back: !n, from: s, side: n ? 'b' : 'a' });
    }
  });
  const mains = strands.filter(q => !q.side);
  for (const q of strands) if (q.side) q.main = q.side === 'a' ? mains[0] : mains[1];
  // One path for each layer a root passes through.
  for (const p of parts) { p.y = top(p.el); p.bottom = p.y + p.el.offsetHeight; p.svg.replaceChildren(); p.paths = []; }
  for (const q of [...strands].sort((a, b) => b.back - a.back)) {
    parts.forEach((p, i) => {
      const lo = p.y - (i ? 110 : 0), hi = p.bottom + 12, a = q.line.findIndex(o => o.y >= lo);
      let b = q.line.length - 1;
      while (b > 0 && q.line[b].y > hi) b--;
      if (a < 0 || b <= a + 1) return;
      const el = document.createElementNS(NS, 'path');
      if (q.back) el.classList.add('back');
      p.svg.append(el);
      p.paths.push({ el, q, a: Math.max(0, a - 1), b, done: -1 });
    });
  }
  word = { from: bar.y - innerHeight * .1, bar };
  if (tips.length !== 2) tips = mains.map(() => new Spring(0, .9, .5));
  mains.forEach((m, i) => { m.tip = tips[i]; });
  grow(true);
}

let tips = [];
const written = new Spring(0, .7, .002);
function reach() {
  const y = scrollY + innerHeight * .84;
  for (const q of strands) if (!q.side) {
    let i = q.line.findIndex(o => o.low >= y);
    if (i < 0) i = q.line.length - 1;
    // It grows and never shrinks. The last bit comes with the end of the page.
    q.tip.goal = Math.max(q.tip.goal, i === q.line.length - 1 ? q.total + q.point : q.line[i].s);
  }
  const left = document.documentElement.scrollHeight - innerHeight - scrollY, room = Math.min(innerHeight * .5, end.getBoundingClientRect().height);
  written.goal = Math.max(written.goal, clamp(1 - left / room));
  if (calm.matches) { for (const q of strands) if (!q.side) q.tip.jump(q.total + q.point); written.jump(1); }
}
function grow(all) {
  for (const p of parts) for (const c of p.paths) {
    const q = c.q, tip = q.side ? clamp((q.main.tip.x - q.from) / 2.2, 0, q.total + q.point) : q.tip.x;
    if (!all && c.done === tip) continue;
    const first = q.line[c.a].s;
    // Already past, or not here yet: nothing to draw again.
    if (!all && c.done > q.line[c.b].s + q.point && tip > c.done) { c.done = tip; continue; }
    let b = c.b;
    if (tip < q.line[b].s) while (b > c.a && q.line[b].s > tip) b--;
    c.el.setAttribute('d', tip <= first || b <= c.a ? '' : outline(q.line, c.a, b, tip, q.wide, q.point, p.y));
    c.done = tip;
  }
  // The word: its bar from both ends, then the letters down from it.
  const w = written.x, bar = clamp(w / .4) * 50, low = 17.4 + clamp((w - .3) / .7) * 82.6;
  fill.style.clipPath = bar >= 50 ? `polygon(0 -5%, 100% -5%, 100% ${low}%, 0 ${low}%)` : `polygon(0 -5%, ${bar}% -5%, ${bar}% 17.4%, 0 17.4%, 0 -5%, 100% -5%, 100% 17.4%, ${100 - bar}% 17.4%, ${100 - bar}% -5%, 100% -5%)`;
}
const step = dt => {
  let more = written.step(dt);
  for (const s of tips) if (s.step(dt)) more = true;
  grow(false);
  return more;
};

let asked = 0;
addEventListener('scroll', () => { if (!asked) asked = requestAnimationFrame(() => { asked = 0; reach(); run(step); }); }, { passive: true });
let last = '';
const again = () => {
  const now = [document.documentElement.clientWidth, document.documentElement.scrollHeight].join();
  if (now === last) return;
  last = now; build(); reach(); run(step);
};
document.fonts.ready.then(() => { again(); new ResizeObserver(again).observe(document.body); });
