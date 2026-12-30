// The dock swells by the shell's own sums (shell/ui/main.slint, Dock): each
// tile by a raised cosine of its distance from the pointer, two tiles to each
// side, while the point under the pointer stays where it is. On a phone it is a
// list, and what swells follows the scroll.
import { calm, clamp, run, small, Spring, watch } from '/site/motion.js';

const GROW = 76 / 52 - 1, GAP = .135, PAD = .15;
const list = document.querySelector('.apps'), items = [...list.querySelectorAll('li')].map(li => ({ li, tile: li.querySelector('.tile'), name: li.querySelector('strong'), line: li.querySelector('p'), hop: new Spring(0, .7, .002) }));
const n = items.length, pill = document.createElement('li');
pill.className = 'pill'; pill.role = 'none'; pill.ariaHidden = 'true';
list.prepend(pill);

let tile = 0, reel = 0, u = 0, k = 0, rolled = false, shown = false;
const swell = new Spring(0, .26, .002), roll = new Spring(0, .42, .002), glide = new Spring(0, .2, .2);
const pitch = () => tile * (1 + GAP), at = j => tile * PAD + j * pitch(), width = () => n * tile * (1 + GAP) - tile * GAP + 2 * tile * PAD;
const hump = d => d >= 1 ? 0 : (1 + Math.cos(Math.PI * d)) / 2;

function layout() {
  const extra = items.map((_, j) => tile * GROW * clamp(swell.x) * hump(Math.abs(u - at(j) - tile / 2) / (2 * pitch())));
  const on = clamp(Math.floor((u - tile * PAD + tile * GAP / 2) / pitch()), 0, n - 1);
  let before = 0, shift = 0;
  const lefts = extra.map((e, j) => { if (j < on) shift += e; const x = at(j) + before; before += e; return x; });
  shift += clamp((u - at(on)) / tile) * extra[on];
  items.forEach((it, j) => {
    const s = (tile + extra[j]) / (tile * (1 + GROW));
    it.tile.style.transform = `translate(${(lefts[j] - shift).toFixed(2)}px, ${(-tile * PAD - Math.max(0, it.hop.x) * tile * .3).toFixed(2)}px) scale(${s.toFixed(4)})`;
    const o = (j - roll.x) * reel * 1.08;
    it.name.style.visibility = Math.abs(j - roll.x) < 1 ? 'visible' : 'hidden';
    it.name.style.transform = `translateY(${o.toFixed(1)}px)`;
    it.name.style.clipPath = `inset(${Math.max(0, -o).toFixed(1)}px -9999px ${Math.max(0, o).toFixed(1)}px)`;
    it.line.style.opacity = clamp(1 - Math.abs(j - roll.x) * 2.5).toFixed(2);
  });
  pill.style.width = (width() + before).toFixed(2) + 'px';
  pill.style.transform = `translateX(${(-shift).toFixed(2)}px)`;
}
const step = dt => {
  let more = swell.step(dt);
  if (roll.step(dt)) more = true;
  if (sweeping) more = true; else if (glide.step(dt)) { u = glide.x; more = true; }
  for (const it of items) if (it.hop.step(dt)) more = true;
  if (!small.matches) layout();
  return more;
};
const wake = () => run(step);

function pick(j) {
  if (j === k && rolled) return;
  rolled = true;
  items[k].li.classList.remove('on'); items[k].tile.tabIndex = -1;
  k = j; roll.goal = j;
  items[j].li.classList.toggle('on', !calm.matches); items[j].tile.tabIndex = 0;
  if (calm.matches) roll.jump(j);
}
const nearest = x => clamp(Math.floor((x - tile * PAD + tile * GAP / 2) / pitch()), 0, n - 1);

// ----------------------------------------------------------- the pointer

let over = false, sweeping = false;
function follow(e) {
  if (small.matches) return;
  sweeping = false;
  const box = list.getBoundingClientRect(), y = e.clientY - box.bottom, x = e.clientX - box.left, inside = y > -tile * (1 + 2 * PAD + (over ? GROW : 0)) && y < 12 && x > -tile * (over ? .7 : 0) && x < width() + tile * (over ? .7 : 0);
  if (inside) { u = x; glide.jump(u); pick(nearest(u)); }
  if (inside !== over) { over = inside; swell.response = over ? .26 : .34; swell.goal = over && !calm.matches ? 1 : 0; }
  if (inside || over) wake();
}
const off = () => { over = false; swell.response = .34; swell.goal = 0; wake(); };
list.addEventListener('pointermove', follow);
list.addEventListener('pointerdown', follow);
list.addEventListener('pointerleave', off);
list.addEventListener('pointercancel', off);

items.forEach((it, j) => {
  it.tile.tabIndex = j ? -1 : 0;
  it.tile.addEventListener('click', () => {
    pick(j);
    if (calm.matches || it.hop.x > .05) return;
    if (small.matches) { it.tile.animate({ translate: ['0 0', '0 -16px', '0 0'] }, { duration: 620, easing: 'cubic-bezier(.3,0,.3,1)' }); return; }
    it.hop.nudge(1); wake();
  });
  it.tile.addEventListener('focus', () => {
    if (!it.tile.matches(':focus-visible')) return;
    sweeping = false; pick(j);
    glide.goal = at(j) + tile / 2; swell.goal = calm.matches ? 0 : 1; wake();
  });
  it.tile.addEventListener('blur', () => { if (!over) off(); });
});
list.addEventListener('keydown', e => {
  const j = items.findIndex(it => it.tile === e.target), to = { ArrowRight: j + 1, ArrowDown: j + 1, ArrowLeft: j - 1, ArrowUp: j - 1, Home: 0, End: n - 1 }[e.key];
  if (j < 0 || to === undefined) return;
  e.preventDefault();
  items[(to + n) % n].tile.focus();
});

// ------------------------------------------------- the first look, by itself

function sweep() {
  if (over || small.matches || calm.matches || list.contains(document.activeElement)) return;
  let t = 0;
  sweeping = true; swell.goal = 1;
  run(dt => {
    if (!sweeping) return false;
    t = Math.min(1, t + dt / 3.4);
    const e = t < .5 ? 4 * t ** 3 : 1 - 4 * (1 - t) ** 3;
    u = at(0) + tile / 2 + (at(n - 1) - at(0)) * e; glide.jump(u);
    pick(nearest(u)); wake();
    if (t < 1) return true;
    sweeping = false; off();
    return false;
  });
  wake();
}

// ---------------------------------------------------------------- phones

let asked = 0;
function lens() {
  asked = 0;
  if (!small.matches || !shown) return;
  const mid = innerHeight * .5;
  let best = 0, most = -1;
  items.forEach((it, j) => {
    const b = it.li.getBoundingClientRect(), e = hump(Math.abs(b.top + b.height / 2 - mid) / (b.height * 1.6));
    it.li.style.setProperty('--e', calm.matches ? 0 : e.toFixed(3));
    if (e > most) { most = e; best = j; }
  });
  if (most > 0) pick(best);
}
addEventListener('scroll', () => { if (!asked) asked = requestAnimationFrame(lens); }, { passive: true });

// ---------------------------------------------------------------- set up

function measure() {
  for (const it of items) for (const el of [it.tile, it.name, it.line]) if (small.matches) el.removeAttribute('style');
  if (small.matches) { lens(); return; }
  const old = tile;
  tile = items[0].tile.offsetWidth / (1 + GROW); reel = parseFloat(getComputedStyle(items[0].name).fontSize);
  if (!old) u = at(0) + tile / 2; else u *= tile / old;
  glide.jump(u);
  pill.style.height = tile * (1 + 2 * PAD) + 'px'; pill.style.borderRadius = tile * (.225 + PAD) + 'px';
  layout();
}
measure();
pick(0);
new ResizeObserver(measure).observe(list);
document.fonts.ready.then(measure);
watch(list, v => { if (v && !shown) setTimeout(sweep, 350); shown ||= v; lens(); }, { threshold: .5 });

// The clock tells the time and the calendar the day, as they do on the desktop.
const hands = document.querySelector('.hands'), [h, m, s] = ['.h', '.m', '.s'].map(q => hands.querySelector(q));
function tick() {
  const d = new Date(), turn = (el, a) => el.setAttribute('transform', `rotate(${a} 50 50)`);
  turn(h, (d.getHours() % 12) * 30 + d.getMinutes() / 2); turn(m, d.getMinutes() * 6 + d.getSeconds() / 10); turn(s, d.getSeconds() * 6);
  document.querySelector('.day').textContent = d.getDate();
  document.querySelector('.weekday').textContent = d.toLocaleDateString('en', { weekday: 'short' });
}
tick();
setInterval(() => { if (shown && !document.hidden) tick(); }, 1000);
