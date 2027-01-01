// Both pages of the second design. Without it every picture, part and word is still there.
const calm = matchMedia('(prefers-reduced-motion: reduce)'), wide = matchMedia('(min-width: 900px)')
const make = (tag, set = {}, ...inside) => { const e = Object.assign(document.createElement(tag), set); e.append(...inside); return e }

// A list that picks the picture, as tabs. On a narrow screen they stay one under the other.
for (const box of document.querySelectorAll('.pick')) {
  const panels = [...box.querySelectorAll('article')]
  const tabs = panels.map((p, i) => {
    p.id ||= `pick-${i}`
    const name = make('strong', { id: `${p.id}-name` }, p.querySelector('h3').textContent), say = make('span', { id: `${p.id}-say` }, p.querySelector('p').textContent)
    const b = make('button', { type: 'button', id: `${p.id}-tab` }, name, say)
    for (const [k, v] of Object.entries({ role: 'tab', 'aria-controls': p.id, 'aria-labelledby': name.id, 'aria-describedby': say.id })) b.setAttribute(k, v)
    b.addEventListener('click', () => show(i))
    b.addEventListener('keydown', e => {
      const to = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: panels.length - 1 }[e.key]
      if (to === undefined) return
      e.preventDefault()
      show((to + panels.length) % panels.length).focus()
    })
    return b
  })
  const list = make('div', { className: 'tabs' }, ...tabs)
  for (const [k, v] of Object.entries({ role: 'tablist', 'aria-orientation': 'vertical', 'aria-label': box.dataset.label })) list.setAttribute(k, v)
  let at = 0
  const show = i => {
    at = i
    tabs.forEach((t, n) => { t.setAttribute('aria-selected', n === i); t.tabIndex = n === i ? 0 : -1; panels[n].hidden = n !== i })
    return tabs[i]
  }
  const fit = () => {
    box.classList.toggle('on', wide.matches)
    for (const p of panels) {
      if (wide.matches) { p.setAttribute('role', 'tabpanel'); p.setAttribute('aria-labelledby', `${p.id}-name`) } else { p.removeAttribute('role'); p.removeAttribute('aria-labelledby'); p.hidden = false }
    }
    if (wide.matches) { box.prepend(list); show(at) } else list.remove()
  }
  wide.addEventListener('change', fit)
  fit()
}

// Two copies of the system. What happens here is what the test record says happened.
const bench = document.querySelector('.bench')
if (bench) {
  const copies = [...bench.querySelectorAll('.copy')], says = bench.querySelector('.says'), buttons = [...bench.querySelectorAll('button')]
  const sys = [{ v: 1, full: 1 }, { v: 0, full: 0 }]
  let runs = 0, next = 2, cut = null
  const draw = (words = {}) => copies.forEach((c, i) => {
    c.classList.toggle('runs', i === runs)
    c.querySelector('.meter').style.setProperty('--full', sys[i].full)
    c.querySelector('.version').textContent = sys[i].v ? `Version ${sys[i].v}` : 'Empty'
    c.querySelector('.state').textContent = words[i] ?? (i === runs ? 'Running' : sys[i].full === 1 ? 'Kept, and able to start' : sys[i].full ? 'Half written, so it can’t start' : 'Waiting for an update')
  })
  const wait = ms => new Promise(r => setTimeout(r, calm.matches ? Math.min(ms, 600) : ms))
  const name = i => 'AB'[i]
  async function write(to, v, stop) {
    sys[to] = { v, full: 0 }
    const end = stop ? 0.55 : 1, from = performance.now()
    for (let done = 0; done < 1;) {
      done = calm.matches ? 1 : Math.min(1, (performance.now() - from) / 1200)
      sys[to].full = end * done
      draw({ [to]: 'Being written' })
      await wait(30)
    }
  }
  const acts = {
    async good(to) {
      says.textContent = `Version ${next} is being written to copy ${name(to)}. You could go on working in copy ${name(runs)}.`
      await write(to, next++)
      says.textContent = `It’s all there, and its check passed. Restarting into copy ${name(to)}.`
      await wait(1300)
      runs = to
      says.textContent = `Copy ${name(to)} is running. Copy ${name(1 - to)} keeps the version before, in case you want it back.`
    },
    async bad(to) {
      says.textContent = `A version ${next} that can’t start is being written to copy ${name(to)}.`
      await write(to, next)
      for (const t of ['First', 'Second', 'Third']) { says.textContent = `${t} try to start copy ${name(to)}. It fails.`; draw({ [to]: 'Trying to start', [runs]: 'Waiting' }); await wait(1100) }
      sys[to].full = 0; sys[to].v = 0
      says.textContent = `Three failed tries are enough. Kalpa went back to copy ${name(runs)} by itself, with version ${sys[runs].v}.`
    },
    async plug(to) {
      says.textContent = `Version ${next} is being written to copy ${name(to)}, and then the power goes.`
      await write(to, next, true)
      draw({ [to]: 'No power', [runs]: 'No power' })
      await wait(1300)
      says.textContent = `The power is back. Copy ${name(to)} is only half written, so copy ${name(runs)} starts, as it was.`
    },
  }
  for (const b of buttons) b.addEventListener('click', async () => {
    for (const x of buttons) x.disabled = true
    await acts[b.dataset.do](1 - runs)
    draw()
    for (const x of buttons) x.disabled = false
    b.focus({ preventScroll: true })
  })
  bench.querySelector('.buttons').hidden = false
  says.textContent = 'Copy A is running. Pick what should happen to it.'
  draw()
}

// Find a part by its name or by what it does.
const find = document.querySelector('.find')
if (find) {
  const box = find.querySelector('input'), count = find.querySelector('output'), wall = document.querySelector('.wall'), parts = [...wall.querySelectorAll('li')]
  const none = make('li', { className: 'none', hidden: true })
  wall.firstElementChild.append(none)
  find.hidden = false
  const look = () => {
    const q = box.value.trim().toLowerCase()
    let n = 0
    for (const p of parts) n += !(p.hidden = !`${p.textContent} ${p.firstElementChild.title}`.toLowerCase().includes(q))
    count.textContent = n === parts.length ? `${n} parts` : `${n} of ${parts.length}`
    none.hidden = n > 0
    none.textContent = `Kalpa has no part that matches “${box.value.trim()}”.`
    wall.scrollTop = 0
  }
  box.addEventListener('input', look)
  look()
}

// The tree looks at the pointer, and hops when you say hello.
const tree = document.querySelector('.tree')
if (tree) {
  const gaze = tree.querySelector('.gaze')
  addEventListener('pointermove', e => {
    if (calm.matches) return
    const b = tree.getBoundingClientRect(), x = e.clientX - b.left - b.width / 2, y = e.clientY - b.top - b.height * .45, n = Math.max(120, Math.hypot(x, y))
    gaze.setAttribute('transform', `translate(${(x / n * 4).toFixed(1)} ${(y / n * 3).toFixed(1)})`)
  }, { passive: true })
  tree.addEventListener('click', () => { tree.classList.remove('hop'); void tree.offsetWidth; tree.classList.add('hop') })
}
