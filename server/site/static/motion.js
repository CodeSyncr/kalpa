// Everything on the page moves on one clock, which stops when nothing does,
// and on the shell's own spring (shell/ui/motion.slint): it never overshoots,
// and a new goal carries on from the place and the speed it has.

export const calm = matchMedia('(prefers-reduced-motion: reduce)');
export const small = matchMedia('(max-width: 899px)');
export const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
export const smooth = (a, b, v) => { const t = clamp((v - a) / (b - a)); return t * t * (3 - 2 * t); };

const jobs = new Set();
let asked = 0, last = 0;

const frame = t => {
  const dt = clamp((t - last) / 1000, .001, .05);
  last = t;
  // `asked` stays set until every job has run: one that starts another must not
  // ask for a second frame, or there are twice as many each time.
  for (const job of jobs) if (job(dt) === false) jobs.delete(job);
  asked = jobs.size ? requestAnimationFrame(frame) : 0;
};

/** Calls job(seconds) every frame until it returns false. */
export const run = job => {
  jobs.add(job);
  if (!asked) { last = performance.now(); asked = requestAnimationFrame(frame); }
};

export class Spring {
  /** response: about how many seconds it takes to settle. */
  constructor(x = 0, response = .3, rest = .001) {
    this.x = this.goal = x;
    this.v = 0;
    this.response = response;
    this.rest = rest;
  }
  jump(x) { this.x = this.goal = x; this.v = 0; }
  /** One push away from rest and back: `by` at its highest. */
  nudge(by) { this.v += by * Math.E * 2 * Math.PI / this.response; }
  /** Moves on by dt seconds. False once it is there. */
  step(dt) {
    const w = 2 * Math.PI / this.response, d = this.x - this.goal, k = (this.v + w * d) * dt, e = Math.exp(-w * dt);
    this.x = this.goal + (d + k) * e;
    this.v = (this.v - w * k) * e;
    if (Math.abs(this.x - this.goal) > this.rest || Math.abs(this.v) > this.rest * 20) return true;
    this.jump(this.goal);
    return false;
  }
}

/** Calls seen(true or false) as el comes onto the screen and leaves it. */
export const watch = (el, seen, options) =>
  new IntersectionObserver(all => seen(all[all.length - 1].isIntersecting, all[all.length - 1]), options).observe(el);
