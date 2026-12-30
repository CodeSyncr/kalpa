// The scene at the top: the sun, the moon and Kalpa the tree, drawn after the
// shell's (shell/ui/characters.slint), and a day you can drag.
import { calm, clamp, run, small, smooth, Spring, watch } from '/site/motion.js';
import { colours, css, inkOn, lab, mix, ridge } from '/site/sky.js';

const scene = document.querySelector('.scene'), $ = s => scene.querySelector(s), $$ = s => [...scene.querySelectorAll(s)];
const sky = $('.sky'), orb = $('.orb'), say = $('.orb .say'), stars = $('.stars'), tree = $('.tree'), hello = $('.tree .say'), grass = $('.grass');
const note = $('.hour span'), back = $('.hour button'), screen = document.querySelector('.screen'), theme = document.querySelector('meta[name=theme-color]');
const RISE = 6, SET = 18.5, NIGHT = 24 - SET + RISE;

let W, H, drop, size, arc;
let hour = 12, mode = 'travel', seen = true, touched = false;

const isNight = h => h < RISE || h >= SET;
const clock = h => { const d = new Date(2026, 0, 1, 0, Math.floor(h * 60 + 1e-6)); return d.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }); };
const now = () => { const d = new Date(); return d.getHours() + d.getMinutes() / 60; };

// ------------------------------------------------------------ the sky

const TREE = Object.entries({ leaf: '#57ab7d', 'leaf-back': '#2b7450', 'leaf-lit': '#86cb9b', sprout: '#a5d98c', hand: '#4f9e70', trunk: '#9a6846', 'trunk-shade': '#7a4e34', cheek: '#e39c7c' }).map(([k, c]) => [k, lab(c)]);
const DARK = lab('#12262e'), WARM = lab('#ffe9b8'), COOL = lab('#dfe5db');
const set = (k, v) => { scene.style.setProperty(k, v); screen.style.setProperty(k, v); };

function place(h) {
  const night = isNight(h), t = night ? ((h - SET + 24) % 24) / NIGHT : (h - RISE) / (SET - RISE);
  const x = W * (arc[0] + arc[1] * t), low = (ridge(0, x / W) + drop) * H + size * .5;
  return [x, low + (H * arc[2] - low) * Math.max(0, Math.sin(Math.PI * t)) ** .6];
}

function paint() {
  const c = colours(hour), night = isNight(hour), dark = 1 - smooth(5, 6.75, hour) * (1 - smooth(18, 19.75, hour));
  const top = css(c[0]), [x, y] = place(hour);
  orb.style.transform = `translate(${x.toFixed(1)}px, ${y.toFixed(1)}px)`;
  // The label goes to the side with room for it, and stays above the hills.
  const gap = size * .42 + 36, edge = W - 52 - gap, sx = clamp(x + gap * (1 - 2 * smooth(edge - size * .25, edge, x)), 52, W - 52), sy = Math.min(y - size * .24, (Math.min(ridge(0, (sx - 40) / W), ridge(0, (sx + 40) / W)) + drop) * H - 28);
  say.style.transform = `translate(${(sx - x + size / 2).toFixed(1)}px, ${(sy - y + size / 2).toFixed(1)}px) translate(-50%, -50%)`;
  set('--sky', top);
  for (let i = 0; i < 4; i++) set('--h' + i, css(c[i + 1]));
  for (const [k, v] of TREE) set('--' + k, css(mix(v, DARK, .42 * dark)));
  // Flat rings of light around the sun, faint ones around the moon.
  const far = night ? [.13, .08, .04] : [.62, .4, .2];
  far.forEach((v, i) => set('--r' + (i + 1), css(mix(c[0], night ? COOL : WARM, v))));
  scene.style.setProperty('--on-sky', inkOn(top));
  document.documentElement.style.setProperty('--bark', css(mix(lab('#8f5f40'), DARK, .25 * dark)));
  stars.style.opacity = clamp((dark - .35) / .5).toFixed(2);
  stars.style.transform = `rotate(${(hour * 15).toFixed(2)}deg)`;
  for (const el of [scene, screen]) el.classList.toggle('night', night);
  scene.classList.toggle('tired', hour > SET - 1.5 && !night);
  scene.classList.toggle('asleep', night && !greeting);
  orb.ariaValueNow = Math.round(hour * 60) % 1440;
  orb.ariaValueText = clock(hour);
  theme.content = top;
  blow();
}

const go = h => { hour = (h % 24 + 24) % 24; paint(); };
function tell() {
  back.hidden = mode !== 'own';
  note.hidden = !back.hidden;
  if (touched) say.textContent = mode === 'own' ? clock(hour) : '';
}

/** Time flies to the present, always forwards. */
function travel(then) {
  const from = hour, hours = (now() - hour + 24) % 24, length = 1.3 + hours * .13;
  mode = 'travel';
  tell();
  if (calm.matches) { go(now()); mode = 'live'; tell(); then?.(); return; }
  let t = 0;
  run(dt => {
    if (mode !== 'travel') return false;
    t = Math.min(1, t + dt / length);
    go(from + hours * (t < .5 ? 2 * t * t : 1 - 2 * (1 - t) ** 2));
    if (t < 1) return true;
    mode = 'live'; tell(); then?.();
    return false;
  });
}

// ------------------------------------------------------- dragging the day

const flow = new Spring(0, .5, .002);
const rate = () => (isNight(hour) ? NIGHT : SET - RISE) / (W * arc[1]);
let held = null, speed = 0, stamp = 0;

const own = () => { mode = 'own'; touched = true; tell(); };
sky.addEventListener('pointerdown', e => {
  if (e.button) return;
  held = e.clientX; speed = 0; stamp = e.timeStamp;
  sky.setPointerCapture(e.pointerId);
  sky.classList.add('held');
});
sky.addEventListener('pointermove', e => {
  if (held === null) return;
  const dx = e.clientX - held, dt = Math.max(1, e.timeStamp - stamp) / 1000;
  if (!dx) return;
  const by = dx * rate();
  speed = speed * .6 + .4 * by / dt;
  held = e.clientX; stamp = e.timeStamp;
  hour = (hour + by + 24) % 24;
  own(); paint();
});
const drop_ = e => {
  if (held === null) return;
  held = null;
  sky.classList.remove('held');
  // Let go while moving, it carries on a little.
  if (mode !== 'own' || calm.matches || e.type === 'pointercancel' || e.timeStamp - stamp > 80 || Math.abs(speed) < .5) return;
  const from = hour;
  flow.jump(0); flow.goal = clamp(speed * .22, -4, 4); flow.v = speed;
  run(dt => {
    if (held !== null || mode !== 'own') return false;
    const more = flow.step(dt);
    go(from + flow.x); tell();
    return more;
  });
};
sky.addEventListener('pointerup', drop_);
sky.addEventListener('pointercancel', drop_);
orb.addEventListener('keydown', e => {
  const by = { ArrowRight: .25, ArrowUp: .25, ArrowLeft: -.25, ArrowDown: -.25, PageUp: 1, PageDown: -1 }[e.key];
  const to = by ? hour + by : { Home: 0, End: 1439 / 60 }[e.key];
  if (to === undefined) return;
  e.preventDefault();
  mode = 'own'; go(to); own();
});
back.addEventListener('click', () => { orb.focus({ preventScroll: true }); travel(); });

// ------------------------------------------------------------- the tree

const pt = (x, y, r, a) => `${(x + r * Math.cos(a * Math.PI / 180)).toFixed(1)} ${(y + r * Math.sin(a * Math.PI / 180)).toFixed(1)}`;
const body = $('.body'), crown = $('.crown'), gaze = $('.gaze'), pupils = $('.pupils'), mouth = $('.mouth'), arm = $('#arm'), hand = $('#hand');
const s = { breath: new Spring(0, 1.2), arm: new Spring(0, .2), hop: new Spring(0, .24, .01), lift: new Spring(0, .24), x: new Spring(0, .2), y: new Spring(0, .2), sx: new Spring(0, .2), sy: new Spring(0, .2), pan: new Spring(0, .9, .0005) };
const face = $('.surya .face'), peek = $('.peek');
let greeting = false;

function pose() {
  const b = s.breath.x, a = s.arm.x, up = s.lift.x, hx = 75 + a * 13, hy = 99 - a * 25, turn = 80 - a * 135;
  body.setAttribute('transform', `translate(0 ${(-s.hop.x).toFixed(2)})`);
  crown.setAttribute('transform', `translate(${(b * 1.2).toFixed(2)} ${(-b * 1.6).toFixed(2)}) rotate(${(b * -1.4).toFixed(2)} 50 80)`);
  gaze.setAttribute('transform', `translate(${(s.x.x * 2.4).toFixed(2)} ${(s.y.x * 1.6).toFixed(2)})`);
  pupils.setAttribute('transform', `translate(${(s.x.x * 1.6).toFixed(2)} ${(s.y.x * 1.5).toFixed(2)})`);
  arm.setAttribute('d', `M57 90Q${(68 + a * 8).toFixed(1)} ${(93 - a).toFixed(1)} ${hx.toFixed(1)} ${hy.toFixed(1)}`);
  hand.setAttribute('d', `M${hx.toFixed(1)} ${hy.toFixed(1)}Q${pt(hx, hy, 9, turn - 55)} ${pt(hx, hy, 12, turn)}Q${pt(hx, hy, 9, turn + 55)} ${hx.toFixed(1)} ${hy.toFixed(1)}Z`);
  mouth.setAttribute('d', `M44 58Q50 ${(65 + up * 6).toFixed(1)} 56 58${up > .3 ? 'Z' : ''}`);
  mouth.setAttribute('fill', up > .3 ? '#8e3b3b' : 'none');
  face.setAttribute('transform', `translate(${(s.sx.x * 3).toFixed(2)} ${(s.sy.x * 2.4).toFixed(2)})`);
  peek.setAttribute('transform', `translate(${(s.sx.x * 1.2).toFixed(2)} ${(s.sy.x * 1.2).toFixed(2)})`);
  scene.style.setProperty('--pan', s.pan.x.toFixed(4));
}
const live = dt => {
  let more = false;
  for (const k in s) if (s[k].step(dt)) more = true;
  pose();
  return more;
};
const stir = goals => { for (const k in goals) s[k].goal = goals[k]; run(live); };

const words = h => h < 5 ? 'Up late?' : h < 12 ? 'Good morning!' : h < 17 ? 'Namaste!' : h < 21 ? 'Good evening!' : 'Sleepy time';
let quiet = 0;
tree.addEventListener('click', () => {
  clearTimeout(quiet);
  const first = !greeting;
  greeting = true;
  hello.textContent = words(hour);
  paint();
  quiet = setTimeout(() => { greeting = false; hello.textContent = ''; paint(); }, 3200);
  if (calm.matches) return;
  s.hop.nudge(9); s.lift.goal = 1; s.arm.goal = 1; run(live);
  if (first) {
    let n = 0;
    const beat = setInterval(() => { stir({ arm: ++n % 2 ? .5 : 1 }); if (n > 7) { clearInterval(beat); stir({ arm: 0, lift: 0 }); } }, 190);
  }
  shed(); gust(1.6);
});

// Leaves come down and settle on the hill.
function shed() {
  const box = tree.getBoundingClientRect(), at = scene.getBoundingClientRect(), u = box.width / 100;
  for (let i = 0; i < 9; i++) {
    const leaf = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), r = Math.random;
    leaf.setAttribute('viewBox', '-11 -11 22 22'); leaf.classList.add('fall');
    leaf.innerHTML = `<path d="M0 11C-9 5 -8 -5 0 -11C8 -5 9 5 0 11Z" fill="var(--${['leaf', 'leaf-back', 'leaf-lit', 'sprout'][i % 4]})"/>`;
    const x = box.left - at.left + u * (18 + r() * 64), y = box.top - at.top + u * (22 + r() * 40), end = (ridge(3, clamp((x + 60 * (r() - .5)) / W)) + drop) * H - 8, sway = 14 + r() * 26, side = r() < .5 ? -1 : 1, turns = 1.5 + r() * 1.5, spin = r() * 360;
    const steps = Array.from({ length: 25 }, (_, k) => { const t = k / 24; return { transform: `translate(${(x + side * Math.sin(t * turns * 2 * Math.PI) * sway * (.4 + t)).toFixed(1)}px, ${(y + (end - y) * t ** 1.25).toFixed(1)}px) rotate(${(spin + side * Math.cos(t * turns * 2 * Math.PI) * 60 + t * 90).toFixed(0)}deg)` }; });
    scene.append(leaf);
    leaf.animate(steps, { duration: 1900 + r() * 1700, delay: i * 45, fill: 'both' }).finished.then(() => leaf.animate({ opacity: [1, 0] }, { duration: 500, delay: 1800, fill: 'forwards' }).finished).then(() => leaf.remove());
  }
}

// ------------------------------------------------------------ the grass

const pen = grass.getContext('2d');
let blades = [], from = 0, tall = 0, wind = 0, front = 0, inks = '';
function sow() {
  const step = small.matches ? 6 : 7, scale = Math.min(2, devicePixelRatio || 1);
  let seed = 11;
  const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  const line = x => (ridge(3, x / W) + drop) * H;
  let top = 1e9, low = 0;
  for (let x = 0; x <= W; x += 20) { top = Math.min(top, line(x)); low = Math.max(low, line(x)); }
  from = Math.floor(top - 44); tall = Math.ceil(low - from + 10);
  grass.style.top = from + 'px'; grass.style.width = W + 'px'; grass.style.height = tall + 'px';
  grass.width = W * scale; grass.height = tall * scale;
  pen.setTransform(scale, 0, 0, scale, 0, 0);
  blades = [];
  for (let x = -4; x < W + 8; x += step * (.45 + rnd() * 1.1)) blades.push({ x, y: line(x) - from + 3, h: (small.matches ? 6 : 8) + rnd() ** 2 * (small.matches ? 13 : 22), lean: (rnd() - .5) * .8, a: 0, v: 0, push: 0 });
  inks = ''; blow();
}
function draw() {
  pen.clearRect(0, 0, W, tall);
  pen.beginPath();
  for (const b of blades) {
    const a = b.lean + b.a, tx = b.x + Math.sin(a) * b.h, ty = b.y - Math.cos(a) * b.h, mx = b.x + Math.sin(a * .35) * b.h * .55, my = b.y - b.h * .55;
    pen.moveTo(b.x - 1.9, b.y + 2); pen.quadraticCurveTo(mx - 1.2, my, tx, ty); pen.quadraticCurveTo(mx + 1.2, my, b.x + 1.9, b.y + 2);
  }
  pen.fillStyle = inks; pen.fill();
}
function blow() {
  const c = scene.style.getPropertyValue('--h3');
  if (c === inks || !blades.length) return;
  inks = c; draw();
}
const sway = dt => {
  let more = wind > 0;
  if (wind) { front += dt * W * .75; if (front > W * 1.5) wind = 0; }
  for (const b of blades) {
    const d = (front - b.x) / 190, aim = b.push + (wind ? wind * .42 * Math.exp(-d * d) : 0);
    b.v += (110 * (aim - b.a) - 7 * b.v) * dt; b.a += b.v * dt; b.push *= Math.exp(-5 * dt);
    if (Math.abs(b.v) > .01 || Math.abs(b.a) > .004) more = true;
  }
  draw();
  return more;
};
const gust = by => { if (calm.matches || !seen) return; wind = by; front = -300; run(sway); };

// ------------------------------------------------------------ the pointer

addEventListener('pointermove', e => {
  if (!seen || !W) return;
  const at = scene.getBoundingClientRect(), x = e.clientX - at.left, y = e.clientY - at.top, look = (ox, oy) => [clamp((x - ox) / 260, -1, 1), clamp((y - oy) / 260, -1, 1)];
  const t = tree.getBoundingClientRect(), o = orb.getBoundingClientRect();
  const [ax, ay] = look(t.left - at.left + t.width / 2, t.top - at.top + t.height * .45), [bx, by] = look(o.left - at.left + o.width / 2, o.top - at.top + o.height / 2);
  if (calm.matches) return;
  stir({ x: ax, y: ay, sx: bx, sy: by, pan: e.pointerType === 'mouse' ? (e.clientX / innerWidth - .5) * 2 : 0 });
  const over = y - (ridge(3, clamp(x / W)) + drop) * H;
  if (Math.abs(over + 8) < 60 && e.movementX) {
    const kick = clamp(e.movementX / 14, -1.1, 1.1);
    for (const b of blades) { const d = Math.abs(b.x - x) / 70; if (d < 1) b.push = clamp(b.push + kick * (1 - d * d), -1.25, 1.25); }
    run(sway);
  }
}, { passive: true });

// ---------------------------------------------------------------- set up

function measure() {
  W = scene.clientWidth; H = sky.clientHeight; size = orb.offsetWidth;
  drop = parseFloat(getComputedStyle(scene).getPropertyValue('--drop')) || 0;
  // Where the sun rises, how far it goes, and how high. In step with site.css.
  arc = small.matches ? [.1, .82, .43] : [.62, .34, .27];
  sow(); paint();
}

// Stars, on a disc that turns with the hours.
{
  let seed = 7;
  const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647, d = ['', '', ''];
  for (let i = 0; i < 620; i++) { const r = Math.sqrt(rnd()) * 990, a = rnd() * 2 * Math.PI, k = rnd() < .08 ? 2 : rnd() < .3 ? 1 : 0; d[k] += `M${(r * Math.cos(a)).toFixed(0)} ${(r * Math.sin(a)).toFixed(0)}h0`; }
  $$('.stars path').forEach((p, i) => { p.setAttribute('d', d[i]); p.setAttribute('stroke-width', [1.1, 1.7, 2.6][i]); });
}

measure();
new ResizeObserver(() => { if (scene.clientWidth !== W || sky.clientHeight !== H) measure(); }).observe(scene);
document.fonts.ready.then(measure);
watch(scene, v => { seen = v; scene.classList.toggle('still', !v); });
travel(() => { if (!touched) say.textContent = 'Drag me'; });
if (!calm.matches) say.textContent = '';
setInterval(() => { if (mode === 'live' && seen) go(now()); }, 20000);
setInterval(() => { if (!seen || calm.matches || document.hidden) return; stir({ breath: 1 }); setTimeout(() => stir({ breath: 0 }), 1500); }, 6500);
setInterval(() => { if (!document.hidden) gust(.6 + Math.random() * .7); }, 7000);
setTimeout(() => gust(1), 1800);
