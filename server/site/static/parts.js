// The wall of parts. A lens follows the pointer over it; with no pointer, it
// reads along as you scroll. One stop for the Tab key, arrow keys inside.
import { calm, clamp, run, small, Spring, watch } from '/site/motion.js';

const wall = document.querySelector('.wall'), card = document.querySelector('.card'), $ = s => card.querySelector(s);
const items = [...wall.querySelectorAll('li')].map(li => ({ li, a: li.firstElementChild, x: 0, y: 0, w: 0 }));
const n = items.length, at = $('.at'), name = $('.name'), what = $('.what'), version = $('.version'), licence = $('.licence'), recipe = $('.recipe');
const GAP = 14;
let here = -1, lit = 0, near = false, pointer = null, radius = 200, power = .7, rows = [];
const lens = { x: new Spring(0, .16, .2), y: new Spring(0, .16, .2), on: new Spring(0, .3, .003) };

function pick(i) {
  if (i === here) return;
  if (here >= 0) { items[here].a.classList.remove('here'); items[here].a.tabIndex = -1; }
  here = i;
  const { a } = items[i], d = a.dataset;
  a.classList.add('here'); a.tabIndex = 0;
  at.textContent = i + 1; name.textContent = a.textContent; what.textContent = d.what; version.textContent = d.version; licence.textContent = d.licence; recipe.href = a.href;
}
function light(to) {
  for (let i = Math.min(lit, to); i < Math.max(lit, to); i++) items[i].a.classList.toggle('lit', i < to);
  lit = to;
}

// The dock's swell, in two directions: names grow by a raised cosine of their
// distance from the pointer. Every line is set again from the pointer outwards,
// so no two names can touch.
const hump = d => d >= 1 ? 0 : (1 + Math.cos(Math.PI * d)) / 2;
function bend() {
  const grow = power * lens.on.x, px = lens.x.x, py = lens.y.x, tall = radius * .7;
  const off = rows.map(r => r.y + r.h / 2 - py), high = rows.map((r, i) => r.h * (1 + grow * hump(Math.abs(off[i]) / tall))), tops = [];
  let c = rows.findIndex(r => py < r.y + r.h);
  if (c < 0) c = rows.length - 1;
  tops[c] = py - (py - rows[c].y) * high[c] / rows[c].h;
  for (let i = c + 1; i < rows.length; i++) tops[i] = tops[i - 1] + high[i - 1];
  for (let i = c - 1; i >= 0; i--) tops[i] = tops[i + 1] - high[i];
  rows.forEach((r, i) => {
    const flat = Math.abs(off[i]) >= tall || grow < .003, move = tops[i] - r.y;
    if (flat && r.flat && Math.abs(move - r.move) < .05) return;
    r.flat = flat; r.move = move;
    if (flat) { for (const it of r.items) it.li.style.transform = move ? `translateY(${move.toFixed(2)}px)` : ''; return; }
    const s = r.items.map(it => 1 + grow * hump(Math.hypot((it.x - px) / radius, off[i] / tall))), left = [];
    let m = r.items.findIndex(it => px < it.x + it.w / 2 + GAP);
    if (m < 0) m = r.items.length - 1;
    const l = r.items[m].x - r.items[m].w / 2, w = r.items[m].w;
    left[m] = px < l ? l : px - Math.min(px - l, w) * s[m] - Math.max(0, px - l - w);
    for (let j = m + 1; j < s.length; j++) left[j] = left[j - 1] + r.items[j - 1].w * s[j - 1] + GAP * (s[j - 1] + s[j]) / 2;
    for (let j = m - 1; j >= 0; j--) left[j] = left[j + 1] - GAP * (s[j] + s[j + 1]) / 2 - r.items[j].w * s[j];
    // Not off the side of the page.
    const edge = small.matches ? 14 : 72, keep = Math.max(0, -edge - left[0]);
    r.items.forEach((it, j) => {
      it.li.style.transform = `translate(${(left[j] + keep - it.x + it.w / 2).toFixed(1)}px, ${(tops[i] + (high[i] - r.h * s[j]) / 2 - r.y).toFixed(1)}px) scale(${s[j].toFixed(3)})`;
    });
  });
}
const step = dt => {
  let more = false;
  for (const k in lens) if (lens[k].step(dt)) more = true;
  bend();
  return more;
};
function aim(x, y, jump) {
  if (calm.matches) return;
  if (jump) { lens.x.jump(x); lens.y.jump(y); } else { lens.x.goal = x; lens.y.goal = y; }
  lens.on.goal = 1; run(step);
}
const closest = (x, y) => items.reduce((b, it, i) => { const d = Math.max(0, Math.abs(it.x - x) - it.w / 2) + Math.abs(it.y - y) * 1.6; return d < b[0] ? [d, i] : b; }, [1e9, 0])[1];

wall.addEventListener('pointermove', e => {
  if (e.pointerType === 'touch') return;
  const box = wall.getBoundingClientRect(), x = e.clientX - box.left, y = e.clientY - box.top;
  // What was closest where the pointer is, before the lens moved it.
  aim(x, y, !pointer && lens.on.x < .05);
  pointer = [x, y]; pick(closest(x, y));
});
wall.addEventListener('pointerleave', () => { pointer = null; lens.on.goal = 0; run(step); });

wall.addEventListener('focusin', e => {
  const i = items.findIndex(it => it.a === e.target);
  if (i < 0 || pointer) return;
  pick(i); aim(items[i].x, items[i].y, lens.on.x < .05);
});
wall.addEventListener('focusout', () => { if (!pointer) { lens.on.goal = 0; run(step); } });
wall.addEventListener('keydown', e => {
  const row = d => { const c = items[here]; let best = here, far = 1e9; items.forEach((it, i) => { const dy = (it.y - c.y) * d; if (dy > 4 && dy < c.h * 1.5 && Math.abs(it.x - c.x) < far) { far = Math.abs(it.x - c.x); best = i; } }); return best; };
  const to = { ArrowRight: () => here + 1, ArrowLeft: () => here - 1, ArrowDown: () => row(1), ArrowUp: () => row(-1), Home: () => 0, End: () => n - 1 }[e.key]?.();
  if (to === undefined) return;
  e.preventDefault();
  items[clamp(to, 0, n - 1)].a.focus();
});

let asked = 0;
function read() {
  asked = 0;
  if (!near) return;
  const box = wall.getBoundingClientRect(), line = innerHeight * (small.matches ? .62 : .58) - box.top, done = clamp(line / box.height);
  light(Math.round(done * n));
  if (pointer || wall.contains(document.activeElement)) return;
  const i = clamp(Math.floor(done * n), 0, n - 1);
  pick(i);
  if (done > 0 && done < 1) aim(items[i].x, items[i].y); else { lens.on.goal = 0; run(step); }
}
addEventListener('scroll', () => { if (!asked) asked = requestAnimationFrame(read); }, { passive: true });

function measure() {
  radius = small.matches ? 130 : 200; power = small.matches ? .5 : .7;
  rows = [];
  for (const it of items) {
    const { offsetLeft: x, offsetTop: y, offsetWidth: w, offsetHeight: h } = it.li;
    Object.assign(it, { x: x + w / 2, y: y + h / 2, w, h });
    if (rows.at(-1)?.y !== y) rows.push({ y, h, items: [], flat: false, move: 0 });
    rows.at(-1).items.push(it);
  }
  read();
}
for (const it of items) it.a.tabIndex = -1;
pick(0);
document.fonts.ready.then(measure);
new ResizeObserver(measure).observe(wall);
watch(wall, v => { near = v; read(); }, { rootMargin: '20%' });
