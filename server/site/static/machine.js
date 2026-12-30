// A computer cut open. It follows the rules of the real one (docs/gates/phase2.md):
// an update goes to the copy that isn't running, that copy gets three tries to
// start and pass its health check, and if it can't, the old one comes back.
import { calm, clamp, run, Spring, watch } from '/site/motion.js';

const section = document.querySelector('#updates'), machine = section.querySelector('.machine'), svg = machine.querySelector('svg'), canvas = machine.querySelector('canvas'), pen = canvas.getContext('2d');
const all = s => [...section.querySelectorAll(s)], one = s => section.querySelector(s);
const [good, bad, plugButton] = ['good', 'bad', 'plug'].map(d => one(`[data-do=${d}]`)), steps = one('.steps'), chin = one('.chin'), states = all('.state'), crosses = all('.cross'), spark = one('.spark');

// ------------------------------------------------------- the two copies

// As many pieces as the PC's /usr had in the test: 4,605.
const PIECES = 4605, COLS = 105, ROWS = 44, TRAYS = [[44, 408], [412, 408]], CELL = 344 / COLS, RISE = 152 / ROWS;
const home = (c, i) => [TRAYS[c][0] + (i % COLS) * CELL, TRAYS[c][1] + Math.floor(i / COLS) * RISE];
const NONE = 0, FLYING = 1, WRITTEN = 2, CHECKED = 3;
const copies = [0, 1].map(() => ({ release: 0, bad: false, state: 'Empty', piece: new Uint8Array(PIECES), fresh: -1 }));
copies[0].release = 1; copies[0].state = 'In use'; copies[0].piece.fill(CHECKED);

const DELAY = Float32Array.from({ length: PIECES }, (_, i) => (i % COLS) / COLS * .5 + Math.floor(i / COLS) / ROWS * .28 + Math.random() * .22);
const ARCH = Float32Array.from({ length: PIECES }, () => 24 + Math.random() * 74);
let flight = null, falling = [], unit = 1, colours = {};

function draw() {
  const css = getComputedStyle(section), dark = section.classList.contains('out');
  colours = dark ? { none: '#202a25', written: '#3f4b43', checked: '#6d7a6f', fresh: '#e8ebe4' } : { none: '#abb6a7', written: '#7e8b7f', checked: '#26312a', fresh: css.getPropertyValue('--shell') };
  pen.setTransform(unit, 0, 0, unit, 0, 0);
  pen.clearRect(0, 0, 1000, 640);
  const w = CELL * .74, h = RISE * .74, batch = { none: new Path2D(), written: new Path2D(), checked: new Path2D() };
  copies.forEach((c, n) => {
    for (let i = 0; i < PIECES; i++) { const [x, y] = home(n, i), p = c.piece[i]; batch[p === CHECKED ? 'checked' : p === WRITTEN ? 'written' : 'none'].rect(x, y, w, h); }
  });
  if (flight) {
    const { from, to, t } = flight;
    for (let i = 0; i < PIECES; i++) {
      const q = (t - DELAY[i]) / .3;
      if (q <= 0 || q >= 1 || copies[to].piece[i] !== FLYING) continue;
      const e = q * q * (3 - 2 * q), [ax, ay] = home(from, i), [bx, by] = home(to, i);
      batch.checked.rect(ax + (bx - ax) * e, ay + (by - ay) * e - Math.sin(Math.PI * e) * ARCH[i], w * 1.25, h * 1.25);
    }
  }
  for (const f of falling) batch.checked.rect(f.x, f.y, w * 1.25, h * 1.25);
  for (const k in batch) { pen.fillStyle = colours[k]; pen.fill(batch[k]); }
  // The one new piece, from outside.
  copies.forEach((c, n) => {
    if (c.fresh < 0) return;
    const [x, y] = home(n, c.fresh), drop = flight?.to === n ? clamp((flight.t - .72) / .28) : 1, big = 1 + (1 - drop) * 4;
    if (flight?.to === n && flight.t < .72) return;
    pen.fillStyle = colours.fresh; pen.strokeStyle = dark ? '#8d998c' : '#161a17'; pen.lineWidth = 1.2;
    const at = [x - w * big / 2 + w / 2, y - h * big / 2 + h / 2 - (1 - drop ** 2) * 470, w * big + 1.5, h * big + 1.5];
    pen.fillRect(...at); if (drop < 1) pen.strokeRect(...at);
  });
}

// -------------------------------------------------------- what it is doing

let power = true, busy = false, token = 0, use = 0, latest = 1, trial = null, half = -1, helped = false;
const STOP = Symbol('power cut');
const names = ['copy A', 'copy B'], cap = s => s[0].toUpperCase() + s.slice(1);
const wait = (ms, my) => new Promise((ok, no) => setTimeout(() => my === token ? ok() : no(STOP), calm.matches ? Math.min(ms, 500) : ms));
/** Calls each(0 to 1) for ms, and stops if the power goes. */
const over = (ms, my, each) => new Promise((ok, no) => {
  if (calm.matches) { each(1); draw(); ok(); return; }
  let t = 0;
  run(dt => {
    if (my !== token) { no(STOP); return false; }
    t = Math.min(1, t + dt * 1000 / ms); each(t); draw();
    if (t < 1) return true;
    ok(); return false;
  });
});
const show = what => { machine.dataset.screen = what; };
function say(text, again) {
  let li = again && steps.lastElementChild;
  if (!li) { li = document.createElement('li'); steps.append(li); }
  li.textContent = text;
  while (steps.children.length > 4) steps.firstElementChild.remove();
}
function refresh() {
  copies.forEach((c, i) => { states[i].textContent = c.state; crosses[i].classList.toggle('aside', c.state === 'Set aside'); });
  const c = copies[use];
  chin.textContent = !power ? 'No power' : machine.dataset.screen === 'desk' ? `${cap(names[use])}, release ${c.release}` : 'Starting';
  for (const b of [good, bad]) b.ariaDisabled = String(busy || !power);
  plugButton.textContent = power ? 'Pull the plug' : 'Plug it back in';
  section.classList.toggle('out', !power);
}

async function install(broken, my) {
  const to = 1 - use, c = copies[to];
  busy = true; half = to;
  Object.assign(c, { release: ++latest, bad: broken, state: 'Writing', fresh: Math.floor(Math.random() * PIECES) });
  c.piece.fill(NONE); steps.replaceChildren(); refresh();
  say(`Writing release ${c.release} to ${names[to]}. ${cap(names[use])} keeps running, and lends it every piece that hasn’t changed.`);
  flight = { from: use, to, t: 0 };
  await over(3000, my, t => {
    flight.t = t;
    for (let i = 0; i < PIECES; i++) { const q = (t - DELAY[i]) / .3; c.piece[i] = q >= 1 || t === 1 ? WRITTEN : q > 0 ? FLYING : NONE; }
  });
  flight = null; c.state = 'Checking'; refresh();
  say(broken ? 'Checking every piece. They are all as they were signed, but there is a fault inside.' : 'Checking every piece against its signed list.');
  await over(1000, my, t => { const cols = t * COLS; for (let i = 0; i < PIECES; i++) if (i % COLS < cols) c.piece[i] = CHECKED; });
  half = -1; trial = { copy: to, tries: 3 }; c.state = 'Ready'; refresh();
  await wait(500, my);
  await start(my);
}

async function start(my) {
  busy = true;
  let first = true;
  for (;;) {
    show('off'); refresh();
    await wait(380, my);
    show('logo');
    if (trial?.tries) {
      const c = copies[trial.copy], n = 4 - trial.tries--;
      c.state = `Try ${n} of 3`; refresh();
      say(`Starting ${names[trial.copy]}, try ${n} of 3.`, !first && c.bad); first = false;
      await wait(1000, my);
      if (c.bad) { say(`Try ${n} of 3: ${names[trial.copy]} fails its health check.`, true); await wait(650, my); continue; }
      copies[use].state = 'Kept'; use = trial.copy; copies[use].state = 'In use'; trial = null;
      show('desk'); busy = false; refresh();
      say(`It started and passed its health check. ${cap(names[use])} is in use now, and ${names[1 - use]} is kept.`);
      return;
    }
    const failed = trial;
    if (failed) { copies[failed.copy].state = 'Set aside'; trial = null; refresh(); }
    await wait(1000, my);
    copies[use].state = 'In use'; show('desk'); busy = false; refresh();
    if (failed) say(`Three tries were not enough, so ${names[failed.copy]} is set aside. ${cap(names[use])} came back by itself.`);
    return;
  }
}
const begin = job => { const my = ++token; job(my).catch(e => { if (e !== STOP) throw e; }); };

function cut() {
  if (!power) return;
  power = false; token++; busy = false; helped = true;
  // What was in the air falls.
  if (flight) {
    const { from, to, t } = flight;
    for (let i = 0; i < PIECES; i++) if (copies[to].piece[i] === FLYING) {
      const q = (t - DELAY[i]) / .3, e = q * q * (3 - 2 * q), [ax, ay] = home(from, i), [bx, by] = home(to, i);
      copies[to].piece[i] = NONE;
      if (!calm.matches) falling.push({ x: ax + (bx - ax) * e, y: ay + (by - ay) * e - Math.sin(Math.PI * e) * ARCH[i], v: -60 * Math.random(), h: (Math.random() - .5) * 90 });
    }
    flight = null;
    run(dt => { for (const f of falling) { f.v += 1500 * dt; f.y += f.v * dt; f.x += f.h * dt; } falling = falling.filter(f => f.y < 600); draw(); return falling.length > 0; });
  }
  if (half >= 0) { copies[half].state = 'Half written'; copies[half].fresh = -1; say(`Power cut, with ${names[half]} half written.`); }
  else if (trial) say(`Power cut, in the middle of a try.`);
  else say('Power cut.');
  spark.classList.add('now'); setTimeout(() => spark.classList.remove('now'), 160);
  show('off'); refresh(); draw();
}
function restore() {
  if (power) return;
  power = true;
  const was = half; half = -1;
  begin(async my => {
    refresh(); draw();
    if (was >= 0) say(`Back on. ${cap(names[was])} was never finished, so Kalpa starts ${names[use]}, the one that worked.`);
    else if (!trial) say('Back on. Nothing was being written, so it starts as before.');
    await start(my);
  });
}

good.addEventListener('click', () => { if (busy || !power) return; helped = true; begin(my => install(false, my)); });
bad.addEventListener('click', () => { if (busy || !power) return; helped = true; begin(my => install(true, my)); });

// ----------------------------------------------------------- the plug

const cord = one('.cord'), plug = one('.plug'), N = 18, LENGTH = 236, SEG = LENGTH / (N - 1), ROOT = [780, 548], SOCKET = [862, 495], FLOOR = 600;
const rope = Array.from({ length: N }, (_, i) => { const t = i / (N - 1), x = ROOT[0] + (SOCKET[0] - ROOT[0]) * t, y = ROOT[1] + (SOCKET[1] - ROOT[1]) * t + Math.sin(Math.PI * t) * 60; return { x, y, px: x, py: y }; });
const tail = rope[N - 1], slide = [new Spring(0, .16, .05), new Spring(0, .16, .05)];
let hold = null, plugged = true, homing = false, angle = 0, calmFor = 0;

function tug(dt) {
  const sub = 1 / 240, count = Math.min(12, Math.max(1, Math.round(dt / sub)));
  let moved = 0;
  for (let c = 0; c < count; c++) {
    if (homing) { slide[0].step(sub); slide[1].step(sub); tail.x = slide[0].x; tail.y = slide[1].x; }
    for (let i = 1; i < N; i++) {
      const p = rope[i];
      if (i === N - 1 && (plugged || homing || hold)) { p.px = p.x; p.py = p.y; continue; }
      const vx = (p.x - p.px) * .994, vy = (p.y - p.py) * .994;
      p.px = p.x; p.py = p.y;
      p.x += vx; p.y += vy + 1700 * sub * sub;
      moved = Math.max(moved, Math.abs(vx) + Math.abs(vy));
    }
    for (let k = 0; k < 14; k++) {
      for (let i = 0; i < N - 1; i++) {
        const a = rope[i], b = rope[i + 1], dx = b.x - a.x, dy = b.y - a.y, l = Math.hypot(dx, dy) || 1, off = (l - SEG) / l;
        const wa = i === 0 ? 0 : 1, wb = i + 1 === N - 1 ? (plugged || homing || hold ? 0 : .25) : 1, w = wa + wb;
        if (!w) continue;
        a.x += dx * off * wa / w; a.y += dy * off * wa / w; b.x -= dx * off * wb / w; b.y -= dy * off * wb / w;
      }
      for (let i = 1; i < N; i++) { const p = rope[i], low = i === N - 1 ? FLOOR - 14 : FLOOR; if (p.y > low) { p.y = low; p.px += (p.x - p.px) * .4; } }
    }
  }
  const back = rope[N - 3], aim = plugged || homing ? 0 : clamp(Math.atan2(tail.y - back.y, tail.x - back.x), -1.7, 1.7);
  angle += (aim - angle) * (1 - Math.exp(-14 * dt));
  let d = `M${rope[0].x} ${rope[0].y}`;
  for (let i = 1; i < N - 1; i++) d += `Q${rope[i].x.toFixed(1)} ${rope[i].y.toFixed(1)} ${((rope[i].x + rope[i + 1].x) / 2).toFixed(1)} ${((rope[i].y + rope[i + 1].y) / 2).toFixed(1)}`;
  cord.setAttribute('d', d + `L${tail.x.toFixed(1)} ${tail.y.toFixed(1)}`);
  plug.setAttribute('transform', `translate(${tail.x.toFixed(1)} ${tail.y.toFixed(1)}) rotate(${(angle * 180 / Math.PI).toFixed(1)})`);
  if (homing && Math.hypot(tail.x - SOCKET[0], tail.y - SOCKET[1]) < .6) { homing = false; plugged = true; tail.x = SOCKET[0]; tail.y = SOCKET[1]; restore(); }
  calmFor = moved < .02 && !hold && !homing && Math.abs(aim - angle) < .01 ? calmFor + 1 : 0;
  return calmFor < 20;
}
const swing = () => { calmFor = 0; run(tug); };
function plugIn() { homing = true; slide[0].jump(tail.x); slide[1].jump(tail.y); slide[0].goal = SOCKET[0]; slide[1].goal = SOCKET[1]; swing(); }
function pull(kick) { plugged = false; if (kick) { tail.px = tail.x + 5.5; tail.py = tail.y + 3; } swing(); cut(); }

const where = e => { const m = svg.getScreenCTM(); return [(e.clientX - m.e) / m.a, (e.clientY - m.f) / m.d]; };
plug.addEventListener('pointerdown', e => {
  if (e.button || homing) return;
  const [x, y] = where(e);
  hold = [x - tail.x, y - tail.y];
  plug.setPointerCapture(e.pointerId); e.preventDefault();
});
plug.addEventListener('pointermove', e => {
  if (!hold) return;
  let [x, y] = where(e);
  x -= hold[0]; y = Math.min(y - hold[1], FLOOR - 14);
  // As far as the cord goes.
  const dx = x - ROOT[0], dy = y - ROOT[1], l = Math.hypot(dx, dy), most = LENGTH * .985;
  if (l > most) { x = ROOT[0] + dx / l * most; y = ROOT[1] + dy / l * most; }
  if (plugged) { if (Math.hypot(x - SOCKET[0], y - SOCKET[1]) < 16) return; pull(false); }
  tail.x = x; tail.y = y;
  swing();
});
const letGo = () => { if (!hold) return; hold = null; if (!plugged && Math.hypot(tail.x - SOCKET[0], tail.y - SOCKET[1]) < 64) plugIn(); else swing(); };
plug.addEventListener('pointerup', letGo);
plug.addEventListener('pointercancel', letGo);
plugButton.addEventListener('click', () => { if (homing) return; if (plugged) pull(true); else plugIn(); });

// ---------------------------------------------------------------- set up

function measure() {
  const w = machine.clientWidth, dpr = Math.min(2.5, devicePixelRatio || 1);
  canvas.width = Math.round(w * dpr); canvas.height = Math.round(w * .64 * dpr);
  unit = canvas.width / 1000;
  draw();
}
new ResizeObserver(measure).observe(machine);
show('desk'); refresh(); say('Copy A is running. Copy B is empty.');
measure();
// The cord hangs still before anyone sees it.
for (let i = 0; i < 400 && tug(1 / 60); i++);
// The first update runs by itself, so there is something to break.
watch(machine, v => { if (v && !helped && !calm.matches) setTimeout(() => { if (!helped && !busy && power) begin(my => install(false, my)); }, 700); }, { threshold: .55 });
