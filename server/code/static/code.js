// Ketu, drawn with the sums of the app itself (code/src/comet.rs), and the download for the computer at hand.
// Without this script the comet holds still and the button offers the first download.
const SVG = document.querySelector('.ketu.live'), calm = matchMedia('(prefers-reduced-motion: reduce)')

if (SVG) {
  const tails = SVG.querySelectorAll('.tail path'), eyes = SVG.querySelector('.eyes'), lids = SVG.querySelectorAll('.eye'), body = SVG.querySelector('.body'), smile = SVG.querySelector('.smile')
  const [ux, uy] = [0.735, -0.678], [nx, ny] = [-uy, ux], X = 38, Y = 62
  let look = [0, 0], to = [0, 0], rush = 0, until = 0, happy = 0, on = 0, last = 0, t = 0

  function draw(now) {
    const dt = Math.min(now - last, 50) / 1000
    last = now
    // It moves for a moment and then rests, when nothing is drawn.
    const amp = Math.min(1, Math.max(0, (until - now) / 600))
    rush *= Math.exp(-dt * 2.5)
    t += dt * (4 + 9 * rush)
    look = look.map((v, i) => v + (to[i] - v) * Math.min(1, dt * 10))
    ;[[24.5, 74], [17, 62], [9.5, 47]].forEach(([w, l], i) => {
      const sway = Math.sin(t + i * 1.1) * (4.2 - i) * amp, curl = Math.cos(t * 0.7 + i) * 3 * amp, long = l * (0.95 + rush * 0.12)
      const p = (a, c) => `${(X + ux * a + nx * c).toFixed(2)} ${(Y + uy * a + ny * c).toFixed(2)}`
      tails[i].setAttribute('d', `M${p(0, -w)}C${p(long * 0.45, -w * 1.02)} ${p(long * 0.68, -w * 0.3 + curl)} ${p(long, 7 + sway)}C${p(long * 0.8, w * 0.62 + curl)} ${p(long * 0.38, w * 1.12)} ${p(0, w)}Z`)
    })
    const age = (now - happy) / 1000, glad = happy && age < 1.6
    const hop = glad ? -Math.abs(Math.sin(age * 6.5)) * 11 * (1 - age / 1.6) : 0
    body.setAttribute('transform', `translate(0 ${(Math.sin(t * 0.55) * 1.3 * amp + hop).toFixed(2)})`)
    eyes.setAttribute('transform', `translate(${(look[0] * 4.5).toFixed(2)} ${(look[1] * 3.5).toFixed(2)})`)
    const shut = !glad && amp > 0 && now % 2900 < 130
    for (const e of lids) { e.setAttribute('height', shut ? 2.2 : glad ? 9 : 12.5); e.setAttribute('y', shut ? 59.9 : glad ? 56.5 : 54.75) }
    smile.setAttribute('d', glad ? 'M31 70Q36 78.8 41 70' : 'M32.6 70Q36 74.5 39.4 70')
    on = now < until ? requestAnimationFrame(draw) : 0
  }
  function stir(ms) {
    if (calm.matches) return
    until = Math.max(until, performance.now() + ms)
    if (!on) { last = performance.now(); on = requestAnimationFrame(draw) }
  }
  addEventListener('pointermove', e => {
    const b = SVG.getBoundingClientRect(), x = e.clientX - b.left - b.width * 0.36, y = e.clientY - b.top - b.height * 0.61, n = Math.max(1, Math.hypot(x, y)), k = Math.min(1, n / 160)
    to = [x / n * k, y / n * k]
    if (b.bottom > 0) stir(900)
  }, { passive: true })
  let at = scrollY
  addEventListener('scroll', () => { rush = Math.min(1, rush + Math.abs(scrollY - at) / 500); at = scrollY; if (SVG.getBoundingClientRect().bottom > 0) stir(900) }, { passive: true })
  SVG.parentElement.addEventListener('click', () => { happy = performance.now(); rush = 1; stir(2200) })
  stir(3500)
}

// The button is for this computer, if there is a download for it. All of them are in the list below.
const me = /Windows/.test(navigator.userAgent) ? 'windows' : /Android|iPhone|iPad/.test(navigator.userAgent) ? '' : /Linux|X11/.test(navigator.userAgent) ? 'linux' : 'mac'
const mine = me && document.querySelector(`[data-os="${me}"]`), get = document.querySelector('#get')
if (mine && get) {
  get.href = mine.querySelector('a').href
  get.textContent = `Download for ${mine.dataset.name}`
  document.querySelector('#about-get').textContent = mine.dataset.say
}
