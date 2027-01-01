// The `vscode` module that extensions ask for, written for QuickJS. The helper process of Kalpa Code (src/host.rs) runs this file
// once. There is no Node: an extension reaches the editor only through what is here, and the Mac only through the few functions
// of `host`. The helper calls what comes back: `tell` with each message from the app, `turn` for the next thing that is due, `rest`
// when all is quiet, which says how long it may stay so, `lost` with an error in a promise that nobody looks after, `stopped` when
// something ran for too long, and `stop` before the end.
(function (host) {
  'use strict';
  // Half of a pair of code units, as a cut through an emoji leaves, can't be sent.
  const whole = (_, v) => typeof v === 'string' && !v.isWellFormed() ? v.toWellFormed() : v;
  const send = (t, m) => host.send(JSON.stringify({ t, ...m }, whole));
  const copy = v => v && typeof v === 'object' ? JSON.parse(JSON.stringify(v)) : v;
  const words = v => { if (typeof v === 'string') return v; if (v instanceof Error) return `${v}\n${v.stack ?? ''}`.trimEnd(); try { return JSON.stringify(v) ?? String(v); } catch { return String(v); } };

  // ---- whose code runs ----
  // An error that nobody catches is told with the name of its extension. One that takes too much time or memory ends the helper,
  // and the app starts it again for the others.

  const exts = new Map();
  let running;
  const whose = e => {
    const s = String(e?.stack ?? '');
    let at = Infinity, who = running;
    for (const x of exts.values()) { const i = s.indexOf(x.dir + '/'); if (i >= 0 && i < at) { at = i; who = x; } }
    return who;
  };
  const end = (e, text) => { send('failed', { id: whose(e)?.id, text }); host.end(); };
  // Without room for even an error, `null` is thrown. If the memory is free again by now, the extension can go on.
  const MUCH = 'It needed too much memory';
  const much = e => e === null || e?.message === 'out of memory';
  const blame = (ext, e) => host.script ? gone('uncaughtException', e) : much(e) && host.full() ? end(e, MUCH) : send('log', { id: ext?.id, text: much(e) ? MUCH : words(e) });
  const call = (ext, f, ...args) => {
    running = ext;
    try { const r = f(...args); if (typeof r?.then === 'function') r.then(undefined, e => blame(ext, e)); } catch (e) { blame(ext, e); }
  };
  const timers = new Map(), queue = [];
  let ids = 0;
  // What `setTimeout` gives back in Node: a thing, which also works as a number.
  class Timer { constructor(id) { this._id = id; } ref() { const t = timers.get(this._id); if (t) t.idle = false; return this; } unref() { const t = timers.get(this._id); if (t) t.idle = true; return this; } hasRef() { return timers.get(this._id)?.idle === false; } refresh() { const t = timers.get(this._id); if (t) t.at = host.now() + t.ms; return this; } close() { timers.delete(this._id); return this; } [Symbol.toPrimitive]() { return this._id; } [Symbol.dispose ?? Symbol('dispose')]() { this.close(); } }
  const later = (ext, every, f, ms, args) => { if (typeof f !== 'function') throw new TypeError('The "callback" argument must be of type function'); ms = Math.max(+ms || 0, every ? 1 : 0); timers.set(++ids, { ext, f, args, ms, idle: false, at: host.now() + ms, every: every ? ms : 0 }); return new Timer(ids); };
  const forget = n => { if (n !== undefined && n !== null) timers.delete(+n); };
  // Slow work takes its turn between messages, a piece at a time.
  const soon = f => new Promise((yes, no) => queue.push(() => { try { yes(f()); } catch (e) { no(e); } }));

  // ---- places in a text ----

  class Position {
    constructor(line, character) { if (line < 0 || character < 0) throw new Error('A position can\'t be below 0'); this.line = line; this.character = character; }
    compareTo(o) { return this.line - o.line || this.character - o.character; }
    isBefore(o) { return this.compareTo(o) < 0; }
    isBeforeOrEqual(o) { return this.compareTo(o) <= 0; }
    isAfter(o) { return this.compareTo(o) > 0; }
    isAfterOrEqual(o) { return this.compareTo(o) >= 0; }
    isEqual(o) { return this.compareTo(o) === 0; }
    with(line = this.line, character = this.character) { return typeof line === 'object' ? this.with(line.line, line.character) : new Position(line, character); }
    translate(lines = 0, characters = 0) { return typeof lines === 'object' ? this.translate(lines.lineDelta, lines.characterDelta) : new Position(this.line + lines, this.character + characters); }
  }
  class Range {
    constructor(a, b, c, d) {
      if (typeof a === 'number') { a = new Position(a, b); b = new Position(c, d); }
      if (a.isAfter(b)) [a, b] = [b, a];
      this.start = a; this.end = b;
    }
    get isEmpty() { return this.start.isEqual(this.end); }
    get isSingleLine() { return this.start.line === this.end.line; }
    isEqual(o) { return this.start.isEqual(o.start) && this.end.isEqual(o.end); }
    contains(o) { return this.start.isBeforeOrEqual(o.start ?? o) && this.end.isAfterOrEqual(o.end ?? o); }
    with(start = this.start, end = this.end) { return start instanceof Position ? new Range(start, end) : this.with(start.start, start.end); }
  }
  class Selection extends Range {
    constructor(a, b, c, d) { super(a, b, c, d); [this.anchor, this.active] = typeof a === 'number' ? [new Position(a, b), new Position(c, d)] : [a, b]; }
    get isReversed() { return this.anchor.isAfter(this.active); }
  }
  const coded = (s, but) => encodeURIComponent(s).replace(/[!'()*]/g, c => '%' + c.charCodeAt(0).toString(16).toUpperCase()).replace(/%2F/g, but);
  class Uri {
    constructor(scheme, authority, path, query, fragment) { Object.assign(this, { scheme, authority, path, query, fragment }); }
    static file(p) { return new Uri('file', '', p.startsWith('/') ? p : '/' + p, '', ''); }
    static parse(s) { const m = /^(?:([^:/?#]+):)?(?:\/\/([^/?#]*))?([^?#]*)(?:\?([^#]*))?(?:#(.*))?/s.exec(s); return new Uri(m[1] ?? 'file', ...m.slice(2, 6).map(x => { try { return decodeURIComponent(x ?? ''); } catch { return x; } })); }
    static from(o) { return new Uri(o.scheme, o.authority ?? '', o.path ?? '', o.query ?? '', o.fragment ?? ''); }
    static joinPath(u, ...all) { return u.with({ path: joined([u.path, ...all].join('/')) }); }
    with(o) { return new Uri(o.scheme ?? this.scheme, o.authority ?? this.authority, o.path ?? this.path, o.query ?? this.query, o.fragment ?? this.fragment); }
    get fsPath() { return this.path; }
    toJSON() { return { $mid: 1, scheme: this.scheme, authority: this.authority, path: this.path, query: this.query, fragment: this.fragment, fsPath: this.fsPath }; }
    toString() { return `${this.scheme}:${this.authority || this.scheme === 'file' ? '//' + coded(this.authority, '%2F') : ''}${coded(this.path, '/')}${this.query && '?' + coded(this.query, '%2F')}${this.fragment && '#' + coded(this.fragment, '%2F')}`; }
  }

  // ---- texts ----

  class TextLine {
    #doc;
    constructor(doc, n) { this.#doc = doc; this.lineNumber = n; }
    get text() { return this.#doc.getText(this.range); }
    get range() { return new Range(new Position(this.lineNumber, 0), this.#doc.validatePosition(new Position(this.lineNumber, Infinity))); }
    get firstNonWhitespaceCharacterIndex() { const t = this.text; return t.length - t.trimStart().length; }
    get isEmptyOrWhitespace() { return this.text.trim() === ''; }
  }
  class TextDocument {
    #text; #starts = null; #near = 0;
    constructor(m) { this.uri = Uri.parse(m.uri); this.fileName = this.uri.fsPath; this.isUntitled = this.uri.scheme === 'untitled'; this.isClosed = false; this.eol = 1; this.#text = m.text; this.set(m); }
    set(m) { this.languageId = m.lang; this.version = m.version; this.isDirty = m.dirty; }
    // Part of the text was replaced. Gives back what `onDidChangeTextDocument` says about it.
    edit(m) {
      const range = new Range(this.positionAt(m.at), this.positionAt(m.at + m.del));
      this.#text = this.#text.slice(0, m.at) + m.text + this.#text.slice(m.at + m.del);
      this.#starts = null; this.#near = 0;
      this.set(m);
      return { range, rangeOffset: m.at, rangeLength: m.del, text: m.text };
    }
    get #lines() {
      if (!this.#starts) { const t = this.#text, s = [0]; for (let i = t.indexOf('\n'); i >= 0; i = t.indexOf('\n', i + 1)) s.push(i + 1); this.#starts = s; }
      return this.#starts;
    }
    #end(line) { const s = this.#lines; return line + 1 < s.length ? s[line + 1] - 1 : this.#text.length; }
    get lineCount() { return this.#lines.length; }
    getText(r) { return r ? this.#text.slice(this.offsetAt(r.start), this.offsetAt(r.end)) : this.#text; }
    lineAt(l) { l = l.line ?? l; if (!Number.isInteger(l) || l < 0 || l >= this.lineCount) throw new Error('There is no such line'); return new TextLine(this, l); }
    offsetAt(p) { const s = this.#lines; return p.line >= s.length ? this.#text.length : Math.min(s[p.line] + p.character, this.#end(p.line)); }
    positionAt(at) {
      const s = this.#lines;
      at = Math.max(0, Math.min(Math.floor(at), this.#text.length));
      // Most often it is on the line of the one before, or on the next.
      let a = this.#near, z = s.length - 1;
      if (s[a] <= at && (a === z || at < s[a + 1])) return new Position(a, at - s[a]);
      if (s[a] <= at && (a + 1 === z || at < s[a + 2])) { this.#near = ++a; return new Position(a, at - s[a]); }
      a = 0;
      while (a < z) { const k = (a + z + 1) >> 1; if (s[k] <= at) a = k; else z = k - 1; }
      this.#near = a;
      return new Position(a, at - s[a]);
    }
    validatePosition(p) { return this.positionAt(this.offsetAt(p)); }
    // The word at a place, by the letters that VS Code counts as one, or by the pattern that is given.
    getWordRangeAtPosition(p, re = /(-?\d*\.\d\w*)|([^`~!@#%^&*()\-=+[{\]}\\|;:'",.<>/?\s]+)/g) {
      const t = this.lineAt(p.line).text, all = new RegExp(re.source, re.flags.replace(/[gy]/g, '') + 'g');
      for (const m of t.matchAll(all)) if (m[0] && m.index <= p.character && p.character <= m.index + m[0].length) return new Range(p.line, m.index, p.line, m.index + m[0].length);
    }
    save() { return Promise.reject(new Error('Extensions can\'t save files here yet')); }
    validateRange(r) { return new Range(this.validatePosition(r.start), this.validatePosition(r.end)); }
  }

  // ---- what happens in the app ----

  class Emitter {
    #on = new Set();
    add(ext, f, self, keep) {
      const l = { ext, f: self ? f.bind(self) : f };
      this.#on.add(l);
      const d = new Disposable(() => this.#on.delete(l));
      if (Array.isArray(keep)) keep.push(d);
      return d;
    }
    get heard() { return this.#on.size > 0; }
    fire(x) { for (const l of [...this.#on]) call(l.ext, l.f, x); }
    dispose() { this.#on.clear(); }
  }
  class Disposable {
    #f;
    constructor(f) { this.#f = f; }
    dispose() { const f = this.#f; this.#f = null; f?.(); }
    static from(...all) { return new Disposable(() => { for (const d of all) d?.dispose?.(); }); }
  }
  const events = {};
  for (const k of ['active', 'editors', 'selection', 'change', 'open', 'close', 'save', 'settings', 'folders', 'theme']) events[k] = new Emitter();

  const docs = new Map(), commands = new Map(), asked = new Map();
  let editors = new Map(), active, root = '/', folders = [], defaults = {}, settings = {}, dark = true, langs = {};
  const ask = (what, m) => new Promise((yes, no) => { asked.set(++ids, { yes, no }); send('ask', { n: ids, what, ...m }); });

  // ---- settings ----

  const plain = v => v !== null && typeof v === 'object' && !Array.isArray(v);
  const merge = (a, b) => { if (!plain(a) || !plain(b)) return b; const o = { ...a }; for (const k in b) o[k] = k in o ? merge(o[k], b[k]) : b[k]; return o; };
  // `a.b.c` in the file is c in b in a.
  const tree = flat => { const o = {}; for (const k in flat) { const p = k.split('.'), end = p.pop(); let at = o; for (const x of p) at = plain(at[x]) ? at[x] : at[x] = {}; at[end] = plain(at[end]) ? merge(at[end], flat[k]) : flat[k]; } return o; };
  const inside = (o, key) => { for (const k of key ? key.split('.') : []) o = o?.[k]; return o; };
  let trees = new Map();
  function configuration(section, scope) {
    const lang = scope?.languageId ?? scope?.document?.languageId ?? '';
    if (!trees.has(lang)) trees.set(lang, merge(merge(tree(defaults), tree(settings)), tree(plain(settings[`[${lang}]`]) ? settings[`[${lang}]`] : {})));
    const at = inside(trees.get(lang), section), full = k => section ? `${section}.${k}` : k;
    const c = {
      get: (k, or) => copy(inside(at, k)) ?? or,
      has: k => inside(at, k) !== undefined,
      inspect: k => ({ key: full(k), defaultValue: copy(inside(tree(defaults), full(k))), globalValue: copy(inside(tree(settings), full(k))) }),
      update: (k, value) => ask('set', { key: full(k), value }),
    };
    if (plain(at)) for (const k in at) if (!(k in c)) c[k] = copy(at[k]);
    return c;
  }

  // ---- what extensions show ----

  const marks = new Map(), status = new Map(), said = [];
  class TextEditor {
    #id; #doc; #sent = new Map(); #sels = [new Selection(0, 0, 0, 0)];
    constructor(m) { this.#id = m.id; this.#doc = docs.get(m.uri); this.set(m); }
    get id() { return this.#id; }
    get selections() { return this.#sels; }
    // An extension moves the cursors. What the app says about them comes by `moved`.
    set selections(v) { this.#sels = [...v]; send('select', { editor: this.#id, version: this.#doc.version, at: v.flatMap(x => [this.#doc.offsetAt(x.anchor), this.#doc.offsetAt(x.active)]) }); }
    moved(v) { this.#sels = v; }
    get visibleRanges() { return [new Range(0, 0, this.#doc.lineCount - 1, 0)]; }
    revealRange(r) { send('reveal', { editor: this.#id, version: this.#doc.version, at: this.#doc.offsetAt(r.start) }); }
    set(m) { this.options = { tabSize: m.tab, insertSpaces: m.spaces }; this.viewColumn = m.column; }
    get document() { return this.#doc; }
    get selection() { return this.#sels[0]; }
    set selection(v) { this.selections = [v]; }
    // All changes of a call belong together, and are made only if the text is still the one they are for.
    async edit(f, o) {
      const d = this.#doc, edits = [], add = (r, t) => { edits.push([d.offsetAt(r.start), d.offsetAt(r.end), words(t).replace(/\r\n?/g, '\n')]); }, version = d.version;
      f({ replace: (r, t) => add(r instanceof Position ? new Range(r, r) : r, t), insert: (at, t) => add(new Range(at, at), t), delete: r => add(r, ''), setEndOfLine() {} });
      return await ask('edit', { editor: this.#id, version, edits, joined: o?.undoStopBefore === false }) === true;
    }
    setDecorations(type, list) {
      if (editors.get(this.#id) !== this || type.gone) return;
      const at = [];
      let from = 0;
      for (const x of list) { const r = x.range ?? x, a = this.#doc.offsetAt(r.start); at.push(a - from, this.#doc.offsetAt(r.end) - a); from = a; }
      // Most kinds of marks aren't there most of the time.
      if (!at.length && this.#sent.get(type) === 0) return;
      this.#sent.set(type, at.length);
      marks.set(`${this.#id} ${type.key}`, { t: 'marks', editor: this.#id, style: type.key, version: this.#doc.version, at });
    }
  }
  const statusItem = (ext, id, side, priority) => {
    const n = ++ids, it = {};
    let on = false;
    const touch = () => status.set(n, on ? { n, id: ext.id, left: side === 1, priority: priority ?? 0, text: words(it.text ?? ''), tip: words(it.tooltip?.value ?? it.tooltip ?? ''), command: it.command?.command ?? it.command, args: it.command?.arguments, color: it.color } : { n });
    const o = { id: id ?? ext.id, alignment: side, priority, show() { on = true; touch(); }, hide() { on = false; touch(); }, dispose() { on = false; touch(); } };
    for (const k of ['text', 'tooltip', 'command', 'color', 'backgroundColor', 'name']) Object.defineProperty(o, k, { enumerable: true, get: () => it[k], set: v => { it[k] = v; if (on) touch(); } });
    return o;
  };
  const channel = name => {
    const say = (op, text = '') => { const l = said.at(-1); if (op === 'add' && l?.op === 'add' && l.name === name) l.text += text; else said.push({ name, op, text }); };
    return { name, append: t => say('add', words(t)), appendLine: t => say('add', words(t) + '\n'), clear: () => say('clear'), replace: t => { say('clear'); say('add', words(t)); }, show: () => say('show'), hide() {}, dispose: () => say('drop') };
  };
  const message = (ext, kind) => (text, ...rest) => {
    const o = plain(rest[0]) && !('title' in rest[0]) ? rest.shift() : {};
    return ask('say', { id: ext.id, kind, text: o.detail ? `${text}\n${o.detail}` : words(text), items: rest.map(i => i.title ?? i) }).then(i => rest[i]);
  };

  // ---- trees in the side bar ----

  // A picture: one of the editor's own by its name, or a file, perhaps one for dark themes and one for light ones.
  const picture = i => {
    if (!i) return;
    if (i.id) return { id: i.id, color: i.color?.id };
    const file = x => typeof x === 'string' ? x : x?.scheme === 'file' ? x.fsPath : undefined, f = file(i.dark || i.light ? (dark ? i.dark ?? i.light : i.light ?? i.dark) : i);
    return f?.[0] === '/' ? { file: f } : undefined;
  };
  const views = new Map();
  class Tree {
    #ext; #data; #rows = new Map(); #folds = new Map(); #path = new Set(); #due; #turn = 0; #stale = true; #face = {}; #goal;
    seen = false; picked = [];
    grown = new Emitter(); shut = new Emitter(); shown = new Emitter(); chosen = new Emitter();
    constructor(ext, id, data) { this.#ext = ext; this.id = id; this.#data = data; data.onDidChangeTreeData?.(() => this.touch()); }
    // Several changes in a row are drawn as one, and none while nobody looks.
    touch() { this.#stale = true; if (this.seen) this.#due ??= later(this.#ext, false, () => { this.#due = undefined; this.build(); }, 30, []); }
    async build() {
      const turn = ++this.#turn, rows = new Map(), out = [], old = () => turn !== this.#turn;
      this.#stale = false;
      let goal;
      const level = async (el, up, depth) => {
        const kids = await this.#data.getChildren(el) ?? [], names = new Map();
        for (const kid of kids) {
          let it = this.#data.getTreeItem(kid);
          if (typeof it?.then === 'function') it = await it;
          if (old()) return;
          const label = it.label?.label ?? it.label ?? (it.resourceUri ? it.resourceUri.path.split('/').pop() : ''), said = it.collapsibleState ?? 0;
          // Without a name of its own, a row is known by where it is.
          let key = it.id !== undefined ? `#${it.id}` : `${up}/${label}`;
          if (it.id === undefined) { const n = names.get(key) ?? 0; names.set(key, n + 1); if (n) key += ` ${n}`; }
          const was = this.#folds.get(key);
          let open = said === 2;
          // What someone opened or closed stays so, until the extension says something else than before.
          if (was && was.said === said) open = was.open;
          if (this.#path.has(kid) && said) open = true;
          if (said) this.#folds.set(key, { said, open });
          rows.set(key, { kid, it });
          if (this.#goal?.el === kid) goal = key;
          const tip = it.tooltip?.value ?? it.tooltip;
          out.push({ key, depth, label: words(label), desc: it.description === true ? '' : words(it.description ?? ''), tip: words(tip ?? ''), fold: said && (open ? 2 : 1), icon: picture(it.iconPath), res: it.resourceUri?.fsPath, ctx: it.contextValue, act: !!it.command });
          if (said && open) { await level(kid, key, depth + 1); if (old()) return; }
        }
      };
      running = this.#ext;
      try { await level(undefined, '', 0); } catch (e) { return blame(this.#ext, e); }
      if (old()) return;
      const o = this.#goal;
      this.#rows = rows; this.#goal = undefined; this.#path.clear();
      for (const k of this.#folds.keys()) if (!rows.has(k) && this.#folds.size > 5000) this.#folds.delete(k);
      send('tree', { view: this.id, rows: out, pick: o?.select && goal !== undefined ? goal : undefined, show: goal, focus: !!o?.focus });
      o?.done();
    }
    look(on) { if (this.seen === on) return; this.seen = on; this.shown.fire({ visible: on }); if (on && this.#stale) this.build(); }
    of(key) { return this.#rows.get(key)?.kid; }
    fold(key, open) {
      const r = this.#rows.get(key), f = this.#folds.get(key);
      if (!r || !f || f.open === open) return;
      f.open = open;
      (open ? this.grown : this.shut).fire({ element: r.kid });
      this.build();
    }
    foldAll() { for (const [k, f] of this.#folds) if (f.open) { f.open = false; const r = this.#rows.get(k); if (r) this.shut.fire({ element: r.kid }); } this.build(); }
    pick(key) { const k = this.of(key); this.picked = k === undefined ? [] : [k]; this.chosen.fire({ selection: this.picked }); }
    async act(key) { const c = this.#rows.get(key)?.it.command; if (c) await perform(c.command, c.arguments ?? []); }
    face(k, v) { this.#face[k] = v; send('view', { id: this.id, title: this.#face.title, desc: this.#face.description, message: this.#face.message === undefined ? undefined : words(this.#face.message?.value ?? this.#face.message), badge: this.#face.badge && { value: this.#face.badge.value, tip: this.#face.badge.tooltip } }); }
    told(k) { return this.#face[k]; }
    // Looks for an element from the top, for extensions that don't know what is above it. Not without end.
    async #way(el) {
      const todo = [[undefined, null]];
      for (let n = 0; n < todo.length && n < 3000; n++) for (const kid of await this.#data.getChildren(todo[n][0]) ?? []) {
        const at = [kid, todo[n]];
        if (kid === el) { for (let up = at[1]; up[1]; up = up[1]) this.#path.add(up[0]); return; }
        todo.push(at);
      }
    }
    // Opens all that is above the element.
    async reveal(el, o = {}) {
      let depth = 0;
      for (let at = el; this.#data.getParent && depth < 100; depth++) { at = await this.#data.getParent(at); if (at === undefined || at === null) break; this.#path.add(at); }
      if (!this.#path.size && ![...this.#rows.values()].some(r => r.kid === el)) await this.#way(el);
      if (o.expand) this.#path.add(el);
      this.#goal?.done();
      const wait = new Promise(done => { this.#goal = { el, select: o.select !== false, focus: o.focus, done }; });
      if (!this.seen) { this.#stale = true; ask('run', { id: `${this.id}.focus`, args: [] }).catch(() => this.#goal?.done()); } else this.build();
      return wait;
    }
    end() { this.#turn++; views.delete(this.id); send('tree', { view: this.id, rows: [] }); }
  }
  const treeView = (ext, id, o) => {
    if (!o?.treeDataProvider) throw new Error('A tree needs something that gives it its rows');
    views.get(id)?.end();
    const t = new Tree(ext, id, o.treeDataProvider), on = e => (f, self, keep) => e.add(ext, f, self, keep), quiet = () => new Disposable(() => {});
    views.set(id, t);
    send('grown', { view: id, collapse: o.showCollapseAll === true });
    const v = { onDidExpandElement: on(t.grown), onDidCollapseElement: on(t.shut), onDidChangeSelection: on(t.chosen), onDidChangeVisibility: on(t.shown), onDidChangeCheckboxState: quiet, onDidChangeActiveItem: quiet, get visible() { return t.seen; }, get selection() { return t.picked; }, get activeItem() { return t.picked[0]; }, reveal: (el, o) => t.reveal(el, o), dispose: () => t.end() };
    for (const k of ['title', 'description', 'message', 'badge']) Object.defineProperty(v, k, { enumerable: true, get: () => t.told(k), set: x => t.face(k, x) });
    return v;
  };
  // Commands of extensions first, then the few of VS Code's that are answered here, then those of the app.
  const perform = async (id, args) => {
    const c = commands.get(id);
    if (c) { running = c.ext; return c.f(...args); }
    if (id === 'setContext') return send('context', { key: words(args[0]), value: args[1] ?? null });
    if (id === 'vscode.open') { const u = args[0], uri = typeof u === 'string' ? Uri.parse(u) : u, o = plain(args[1]) ? args[1] : { viewColumn: args[1] }; if (/^https?$|^mailto$/.test(uri.scheme)) return ask('open', { url: uri.toString() }); await showText(uri, o); return; }
    return ask('run', { id, args });
  };

  // ---- texts that extensions make up or show ----

  const makers = new Map();
  const made = (uri, text, lang) => { const name = uri.path.slice(uri.path.lastIndexOf('/') + 1).toLowerCase(); return new TextDocument({ uri: uri.toString(), text: text.replace(/\r\n?/g, '\n'), lang: lang ?? langs[name] ?? langs[name.slice(name.lastIndexOf('.'))] ?? 'plaintext', version: 1, dirty: false }); };
  const openText = async what => {
    if (what === undefined || plain(what) && !what.scheme) { const n = ++ids; return made(new Uri('untitled', '', `Untitled-${n}`, '', ''), what?.content ?? '', what?.language); }
    const uri = typeof what === 'string' ? Uri.file(what) : what, open = docs.get(uri.toString());
    if (open) return open;
    const maker = makers.get(uri.scheme);
    if (maker) { running = maker.ext; return made(uri, words(await maker.f.provideTextDocumentContent(uri, never) ?? '')); }
    if (uri.scheme !== 'file') throw new Error(`${uri} can't be opened here`);
    return made(uri, await soon(() => host.read(uri.fsPath)));
  };
  // Files are opened by the app itself. Anything else goes along with its text, to look at.
  const showText = async (what, o, keep) => {
    const doc = what.getText ? what : what.scheme === 'file' ? undefined : await openText(what), uri = doc?.uri ?? what;
    o = plain(o) ? o : { viewColumn: o, preserveFocus: keep };
    const s = o.selection, at = s && [s.start.line, s.start.character, s.end.line, s.end.character];
    const id = await ask('show', { uri: uri.toString(), path: uri.scheme === 'file' ? uri.fsPath : undefined, text: uri.scheme === 'file' ? undefined : doc.getText(), lang: doc?.languageId, name: uri.path.slice(uri.path.lastIndexOf('/') + 1), at, keep: o.preserveFocus === true, preview: o.preview !== false, beside: o.viewColumn === -2 });
    const e = editors.get(id);
    if (!e) throw new Error(`${uri} couldn't be shown`);
    return e;
  };

  // ---- things that are only data ----

  const numbered = names => { const o = {}; names.split(' ').forEach((n, i) => { const [k, v = i] = n.split('='); o[k] = +v; o[+v] = k; }); return Object.freeze(o); };
  // A class that keeps what it is made with, under these names.
  const plainly = (names, more) => { const all = names.split(' '); return class { constructor(...a) { all.forEach((k, i) => { if (a[i] !== undefined) this[k] = a[i]; }); more?.call(this, ...a); } }; };
  const never = Object.freeze({ isCancellationRequested: false, onCancellationRequested: () => new Disposable() }), late = Object.freeze({ isCancellationRequested: true, onCancellationRequested: f => { const t = later(running, false, f, 0, []); return new Disposable(() => t.close()); } });
  class CancellationTokenSource {
    #on = new Emitter(); #is = false; token;
    constructor(parent) { const me = this; this.token = { get isCancellationRequested() { return me.#is; }, onCancellationRequested: (f, self, keep) => me.#is ? late.onCancellationRequested(f) : me.#on.add(running, f, self, keep) }; parent?.onCancellationRequested(() => this.cancel()); }
    cancel() { if (!this.#is) { this.#is = true; this.#on.fire(); } }
    dispose() { this.#on.dispose(); }
  }
  class CancellationError extends Error { constructor() { super('Canceled'); this.name = 'Canceled'; } }
  class FileSystemError extends Error { constructor(what, code = 'Unknown') { super(String(what ?? '')); this.name = `${code} (FileSystemError)`; this.code = code; } static { for (const k of ['FileExists', 'FileNotFound', 'FileNotADirectory', 'FileIsADirectory', 'NoPermissions', 'Unavailable']) FileSystemError[k] = x => new FileSystemError(x, k); } }
  class MarkdownString {
    constructor(value = '', supportThemeIcons = false) { this.value = value; this.supportThemeIcons = supportThemeIcons; }
    appendText(t) { this.value += t.replace(/[\\`*_{}[\]()#+\-!~]/g, '\\$&').replace(/\n/g, '\n\n'); return this; } appendMarkdown(t) { this.value += t; return this; } appendCodeblock(t, l = '') { this.value += `\n\`\`\`${l}\n${t}\n\`\`\`\n`; return this; }
  }
  class SnippetString {
    #n = 1;
    constructor(value = '') { this.value = value; }
    static #safe(t) { return t.replace(/[$}\\]/g, '\\$&'); }
    appendText(t) { this.value += SnippetString.#safe(t); return this; } appendTabstop(n = this.#n++) { this.value += '$' + n; return this; }
    appendPlaceholder(v, n = this.#n++) { if (typeof v === 'function') { const s = new SnippetString(); v(s); v = s.value; } else v = SnippetString.#safe(v); this.value += `\${${n}:${v}}`; return this; }
    appendChoice(v, n = this.#n++) { this.value += `\${${n}|${v.map(x => x.replace(/[|\\,]/g, '\\$&')).join(',')}|}`; return this; } appendVariable(name, or) { this.value += or === undefined ? `\${${name}}` : `\${${name}:${or}}`; return this; }
  }
  class TextEdit { constructor(range, newText) { this.range = range; this.newText = newText ?? ''; } static replace(r, t) { return new TextEdit(r, t); } static insert(p, t) { return new TextEdit(new Range(p, p), t); } static delete(r) { return new TextEdit(r, ''); } static setEndOfLine(e) { const t = new TextEdit(new Range(0, 0, 0, 0), ''); t.newEol = e; return t; } }
  class WorkspaceEdit {
    #all = new Map();
    set(u, edits) { if (edits) this.#all.set(u.toString(), [u, [...edits]]); else this.#all.delete(u.toString()); } get(u) { return this.#all.get(u.toString())?.[1] ?? []; } has(u) { return this.#all.has(u.toString()); } get size() { return this.#all.size; } entries() { return [...this.#all.values()]; }
    replace(u, r, t) { this.set(u, [...this.get(u), new TextEdit(r, t)]); } insert(u, p, t) { this.replace(u, new Range(p, p), t); } delete(u, r) { this.replace(u, r, ''); }
  }
  const kinds = class CodeActionKind { constructor(value) { this.value = value; } append(p) { return new this.constructor(this.value ? `${this.value}.${p}` : p); } contains(o) { return this.value === '' || o.value === this.value || o.value.startsWith(this.value + '.'); } intersects(o) { return this.contains(o) || o.contains(this); } };
  for (const [k, v] of Object.entries({ Empty: '', QuickFix: 'quickfix', Refactor: 'refactor', RefactorExtract: 'refactor.extract', RefactorInline: 'refactor.inline', RefactorMove: 'refactor.move', RefactorRewrite: 'refactor.rewrite', Source: 'source', SourceOrganizeImports: 'source.organizeImports', SourceFixAll: 'source.fixAll', Notebook: 'notebook' })) kinds[k] = new kinds(v);
  const symbols = numbered('File Module Namespace Package Class Method Property Field Constructor Enum Interface Function Variable Constant String Number Boolean Array Object Key Null EnumMember Struct Event Operator TypeParameter');
  const data = {
    CancellationTokenSource, CancellationError, FileSystemError, MarkdownString, SnippetString, TextEdit, WorkspaceEdit, CodeActionKind: kinds,
    Location: class { constructor(uri, r) { this.uri = uri; this.range = r instanceof Position ? new Range(r, r) : r; } }, Diagnostic: plainly('range message severity', function () { this.severity ??= 0; }), DiagnosticRelatedInformation: plainly('location message'),
    CompletionItem: plainly('label kind'), CompletionList: plainly('items isIncomplete', function () { this.items ??= []; }), CodeAction: plainly('title kind'), CodeLens: class { constructor(range, command) { this.range = range; this.command = command; } get isResolved() { return !!this.command; } }, DocumentLink: plainly('range target'),
    SymbolInformation: class { constructor(name, kind, c, d, e) { this.name = name; this.kind = kind; if (typeof c === 'string' || c === undefined) { this.containerName = c ?? ''; this.location = d; } else { this.location = new data.Location(d, c); this.containerName = e ?? ''; } } }, DocumentSymbol: plainly('name detail kind range selectionRange', function () { this.children = []; }),
    Hover: class { constructor(c, range) { this.contents = Array.isArray(c) ? c : [c]; this.range = range; } }, SignatureHelp: class { signatures = []; activeSignature = 0; activeParameter = 0; }, SignatureInformation: plainly('label documentation', function () { this.parameters = []; }), ParameterInformation: plainly('label documentation'),
    FoldingRange: plainly('start end kind'), SelectionRange: plainly('range parent'), Color: plainly('red green blue alpha'), ColorInformation: plainly('range color'), ColorPresentation: plainly('label'), DocumentHighlight: plainly('range kind'), LinkedEditingRanges: plainly('ranges wordPattern'), InlayHint: plainly('position label kind'), InlayHintLabelPart: plainly('value'),
    SemanticTokens: plainly('data resultId'), SemanticTokensEdits: plainly('edits resultId'), SemanticTokensEdit: plainly('start deleteCount data'), SemanticTokensLegend: plainly('tokenTypes tokenModifiers'), CallHierarchyItem: plainly('kind name detail uri range selectionRange'), CallHierarchyIncomingCall: plainly('from fromRanges'), CallHierarchyOutgoingCall: plainly('to fromRanges'), TypeHierarchyItem: plainly('kind name detail uri range selectionRange'),
    InlineValueText: plainly('range text'), InlineValueVariableLookup: plainly('range variableName caseSensitiveLookup'), InlineValueEvaluatableExpression: plainly('range expression'), EvaluatableExpression: plainly('range expression'), InlineCompletionItem: plainly('insertText range command'), InlineCompletionList: plainly('items'), DocumentDropEdit: plainly('insertText'),
    TreeItem: class { constructor(l, collapsibleState = 0) { if (l instanceof Uri) this.resourceUri = l; else this.label = l; this.collapsibleState = collapsibleState; } }, TreeItemCheckboxState: { Unchecked: 0, Checked: 1 }, DataTransferItem: plainly('value'),
    ThemeIcon: class { constructor(id, color) { this.id = id; this.color = color; } static File = { id: 'file' }; static Folder = { id: 'folder' }; }, RelativePattern: class { constructor(base, pattern) { this.baseUri = base.uri ?? (typeof base === 'string' ? Uri.file(base) : base); this.base = this.baseUri.fsPath; this.pattern = pattern; } },
    TabInputText: plainly('uri'), TabInputTextDiff: plainly('original modified'), TabInputCustom: plainly('uri viewType'), TabInputWebview: plainly('viewType'), TabInputNotebook: plainly('uri notebookType'), TabInputNotebookDiff: plainly('original modified notebookType'), TabInputTerminal: plainly(''), NotebookCellOutputItem: plainly('data mime'),
    DiagnosticSeverity: numbered('Error Warning Information Hint'), DiagnosticTag: numbered('Unnecessary=1 Deprecated=2'), CompletionItemKind: numbered('Text Method Function Constructor Field Variable Class Interface Module Property Unit Value Enum Keyword Snippet Color File Reference Folder EnumMember Constant Struct Event Operator TypeParameter User Issue'), CompletionItemTag: numbered('Deprecated=1'), CompletionTriggerKind: numbered('Invoke TriggerCharacter TriggerForIncompleteCompletions'),
    CodeActionTriggerKind: numbered('Invoke=1 Automatic=2'), SymbolKind: symbols, SymbolTag: numbered('Deprecated=1'), DocumentHighlightKind: numbered('Text Read Write'), FoldingRangeKind: numbered('Comment=1 Imports=2 Region=3'), InlayHintKind: numbered('Type=1 Parameter=2'), SignatureHelpTriggerKind: numbered('Invoke=1 TriggerCharacter=2 ContentChange=3'), InlineCompletionTriggerKind: numbered('Invoke Automatic'),
    TextDocumentSaveReason: numbered('Manual=1 AfterDelay=2 FocusOut=3'), TextDocumentChangeReason: numbered('Undo=1 Redo=2'), TextEditorRevealType: numbered('Default InCenter InCenterIfOutsideViewport AtTop'), TextEditorSelectionChangeKind: numbered('Keyboard=1 Mouse=2 Command=3'), TextEditorCursorStyle: numbered('Line=1 Block=2 Underline=3 LineThin=4 BlockOutline=5 UnderlineThin=6'), TextEditorLineNumbersStyle: numbered('Off On Relative Interval'), DecorationRangeBehavior: numbered('OpenOpen ClosedClosed OpenClosed ClosedOpen'), IndentAction: numbered('None Indent IndentOutdent Outdent'), LanguageStatusSeverity: numbered('Information Warning Error'),
    ViewColumn: numbered('Active=-1 Beside=-2 One=1 Two=2 Three=3 Four=4 Five=5 Six=6 Seven=7 Eight=8 Nine=9'), ColorThemeKind: numbered('Light=1 Dark=2 HighContrast=3 HighContrastLight=4'), ProgressLocation: numbered('SourceControl=1 Window=10 Notification=15'), ExtensionKind: numbered('UI=1 Workspace=2'), ExtensionMode: numbered('Production=1 Development=2 Test=3'), UIKind: numbered('Desktop=1 Web=2'), LogLevel: numbered('Off Trace Debug Info Warning Error'), FileType: numbered('Unknown File Directory SymbolicLink=64'), FilePermission: numbered('Readonly=1'), FileChangeType: numbered('Changed=1 Created=2 Deleted=3'),
    TreeItemCollapsibleState: numbered('None Collapsed Expanded'), QuickPickItemKind: numbered('Separator=-1 Default=0'), NotebookCellKind: numbered('Markup=1 Code=2'), NotebookEditorRevealType: numbered('Default InCenter InCenterIfOutsideViewport AtTop'), QuickInputButtons: { Back: { iconPath: { id: 'arrow-left' } } }, InputBoxValidationSeverity: numbered('Info=1 Warning=2 Error=3'), EnvironmentVariableMutatorType: numbered('Replace=1 Append=2 Prepend=3'),
  };

  // How well a text fits what an extension is for: 0 is not at all.
  const fits = (sel, doc) => {
    if (Array.isArray(sel)) return Math.max(0, ...sel.map(s => fits(s, doc)));
    if (typeof sel === 'string') return sel === '*' ? 5 : sel === doc.languageId ? 10 : 0;
    if (!sel) return 0;
    let n = 0;
    if (sel.scheme) { if (sel.scheme === doc.uri.scheme) n = 10; else if (sel.scheme === '*') n = 5; else return 0; }
    if (sel.language) { if (sel.language === doc.languageId) n = 10; else if (sel.language === '*') n = Math.max(n, 5); else return 0; }
    if (sel.pattern) { const p = sel.pattern, base = p.baseUri?.fsPath ?? p.base; if (!host.fits(base ? `${base}/${p.pattern}` : p, doc.uri.fsPath)) return 0; n = 10; }
    return n;
  };
  // What an extension offers that isn't shown here yet is said once, so that nobody looks for it in vain.
  const missing = new Set();
  const unseen = (ext, what) => { const k = `${ext.id} ${what}`; if (!missing.has(k)) { missing.add(k); send('log', { id: ext.id, text: `It offers ${what}, which aren't shown here yet` }); } return new Disposable(() => {}); };

  // ---- the module ----

  // Extensions that can tidy a text, and patterns of files that they watch.
  const tidiers = new Set(), watches = new Set();
  const tidier = (ext, part) => (sel, f) => { const t = { ext, part, sel, f }; tidiers.add(t); return new Disposable(() => tidiers.delete(t)); };
  function module(ext) {
    const on = k => (f, self, keep) => events[k].add(ext, f, self, keep);
    return {
      ...data, version: '1.105.0', Position, Range, Selection, Uri, Disposable,
      EventEmitter: class { #e = new Emitter(); event = (f, self, keep) => this.#e.add(ext, f, self, keep); fire(x) { this.#e.fire(x); } dispose() { this.#e.dispose(); } },
      ThemeColor: class { constructor(id) { this.id = id; } },
      OverviewRulerLane: { Left: 1, Center: 2, Right: 4, Full: 7 }, StatusBarAlignment: { Left: 1, Right: 2 }, ConfigurationTarget: { Global: 1, Workspace: 2, WorkspaceFolder: 3 }, EndOfLine: { LF: 1, CRLF: 2 },
      commands: {
        registerCommand(id, f, self) {
          if (commands.has(id)) throw new Error(`The command ${id} is there already`);
          commands.set(id, { ext, f: self ? f.bind(self) : f });
          return new Disposable(() => commands.delete(id));
        },
        registerTextEditorCommand(id, f, self) { return this.registerCommand(id, async (...a) => { if (active) await active.edit(e => { f.call(self, active, e, ...a); }); }); },
        getCommands: async () => [...commands.keys()],
        executeCommand: (id, ...args) => perform(id, args),
      },
      window: {
        get activeTextEditor() { return active; },
        get visibleTextEditors() { return [...editors.values()]; },
        get activeColorTheme() { return { kind: dark ? 2 : 1 }; },
        onDidChangeActiveTextEditor: on('active'), onDidChangeVisibleTextEditors: on('editors'), onDidChangeTextEditorSelection: on('selection'), onDidChangeActiveColorTheme: on('theme'),
        createTextEditorDecorationType(css) {
          const t = { key: ++ids, gone: false, dispose() { if (t.gone) return; t.gone = true; for (const k of marks.keys()) if (k.endsWith(` ${t.key}`)) marks.delete(k); send('style', { n: t.key }); } };
          send('style', { n: t.key, css });
          return t;
        },
        onDidChangeWindowState: () => new Disposable(() => {}), state: { focused: true, active: true }, visibleNotebookEditors: [], terminals: [], tabGroups: { all: [], onDidChangeTabs: () => new Disposable(() => {}), onDidChangeTabGroups: () => new Disposable(() => {}), activeTabGroup: { tabs: [] } },
        onDidChangeVisibleNotebookEditors: () => new Disposable(() => {}), onDidChangeActiveNotebookEditor: () => new Disposable(() => {}),
        setStatusBarMessage(text, until) { const s = statusItem(ext, 'message', 1, 0); s.text = text; s.show(); if (typeof until === 'number') later(ext, false, () => s.dispose(), until, []); else until?.then?.(() => s.dispose(), () => s.dispose()); return new Disposable(() => s.dispose()); },
        // While the work goes on, the status bar says so.
        async withProgress(o, f) {
          const s = statusItem(ext, 'progress', 1, 0), stop = new CancellationTokenSource();
          let done = 0;
          const say = m => { s.text = `$(sync~spin) ${[o.title, m].filter(Boolean).join(': ')}`; };
          say(); if (o.title) s.show();
          try { return await f({ report(p) { done += p.increment ?? 0; say(p.message ?? (done ? `${Math.round(done)}%` : '')); s.show(); } }, stop.token); } finally { s.dispose(); }
        },
        createStatusBarItem: (a, b, c) => typeof a === 'string' ? statusItem(ext, a, b ?? 1, c) : statusItem(ext, undefined, a ?? 1, b),
        createOutputChannel: channel,
        showInformationMessage: message(ext, 'info'), showWarningMessage: message(ext, 'warning'), showErrorMessage: message(ext, 'error'),
        async showQuickPick(items, o = {}) {
          items = await items;
          const got = await ask('pick', { hint: o.placeHolder ?? o.title ?? '', many: o.canPickMany === true, items: items.map(i => typeof i === 'string' ? { label: i } : { label: i.label, detail: i.description ?? i.detail, on: i.picked === true }) });
          return o.canPickMany ? got?.map(i => items[i]) : items[got];
        },
        // It asks again for as long as the extension isn't content with the answer.
        async showInputBox(o = {}) {
          for (let value = o.value ?? '', bad; ;) {
            const got = await ask('input', { hint: bad ?? o.prompt ?? o.placeHolder ?? o.title ?? '', value });
            if (got === undefined) return;
            bad = await o.validateInput?.(got); bad = bad?.message ?? bad;
            if (!bad) return got;
            value = got;
          }
        },
        createTreeView: (id, o) => treeView(ext, id, o),
        registerTreeDataProvider: (id, treeDataProvider) => treeView(ext, id, { treeDataProvider }),
        showTextDocument: showText,
      },
      workspace: {
        get workspaceFolders() { return folders.length ? folders : undefined; },
        get rootPath() { return folders[0]?.uri.fsPath; },
        get name() { return folders[0]?.name; },
        get textDocuments() { return [...docs.values()]; },
        onDidChangeTextDocument: on('change'), onDidOpenTextDocument: on('open'), onDidCloseTextDocument: on('close'), onDidSaveTextDocument: on('save'), onDidChangeConfiguration: on('settings'), onDidChangeWorkspaceFolders: on('folders'),
        getConfiguration: configuration,
        getWorkspaceFolder: u => folders.filter(f => u.scheme === 'file' && (u.fsPath + '/').startsWith(f.uri.fsPath + '/')).sort((a, b) => b.uri.fsPath.length - a.uri.fsPath.length)[0],
        asRelativePath: (p, name) => { const u = typeof p === 'string' ? Uri.file(p) : p, f = folders.find(f => u.fsPath.startsWith(f.uri.fsPath + '/')); return f ? (name ?? folders.length > 1 ? f.name + '/' : '') + u.fsPath.slice(f.uri.fsPath.length + 1) : u.fsPath; },
        workspaceFile: undefined, isTrusted: true, onDidGrantWorkspaceTrust: () => new Disposable(() => {}), notebookDocuments: [],
        // Texts are only changed in an open editor so far.
        async applyEdit(all) {
          const jobs = all.entries().map(([u, edits]) => [[...editors.values()].find(e => e.document.uri.toString() === u.toString()), edits]);
          if (jobs.some(([e]) => !e)) { send('log', { id: ext.id, text: 'It wanted to change a file that isn\'t open, which isn\'t possible here yet' }); return false; }
          for (const [e, edits] of jobs) if (!await e.edit(b => { for (const x of edits) b.replace(x.range, x.newText); })) return false;
          return true;
        },
        // Nothing here tells of these yet, so whoever listens hears nothing.
        ...Object.fromEntries(['onWillSaveTextDocument', 'onWillCreateFiles', 'onWillRenameFiles', 'onWillDeleteFiles', 'onDidCreateFiles', 'onDidRenameFiles', 'onDidDeleteFiles', 'onDidOpenNotebookDocument', 'onDidCloseNotebookDocument', 'onDidChangeNotebookDocument', 'onDidSaveNotebookDocument'].map(k => [k, () => new Disposable(() => {})])),
        findFiles: (include, exclude, most) => soon(() => {
          const base = include.baseUri?.fsPath ?? include.base, hidden = configuration('files').get('exclude', {});
          const not = exclude === null ? [] : Object.keys(hidden).filter(k => hidden[k] === true);
          if (exclude) not.push(exclude.pattern ?? exclude);
          return host.find(base ? [base] : folders.map(f => f.uri.fsPath), include.pattern ?? include, not, most ?? 1e9).map(Uri.file);
        }),
        openTextDocument: openText,
        registerTextDocumentContentProvider(scheme, f) { const m = { ext, f }; makers.set(scheme, m); return new Disposable(() => { if (makers.get(scheme) === m) makers.delete(scheme); }); },
        createFileSystemWatcher(glob, noNew = false, noChange = false, noGone = false) {
          const base = glob.baseUri?.fsPath ?? glob.base, w = { glob: base ? `${base}/${glob.pattern}` : glob, on: [undefined, noNew, noChange, noGone].map(no => no ? undefined : new Emitter()) };
          watches.add(w);
          const on = i => (f, self, keep) => w.on[i]?.add(ext, f, self, keep) ?? new Disposable(() => {});
          return { ignoreCreateEvents: noNew, ignoreChangeEvents: noChange, ignoreDeleteEvents: noGone, onDidCreate: on(1), onDidChange: on(2), onDidDelete: on(3), dispose() { watches.delete(w); } };
        },
      },
      languages: {
        match: fits, getLanguages: async () => [...new Set(Object.values(langs))], setLanguageConfiguration: () => new Disposable(() => {}), onDidChangeDiagnostics: () => new Disposable(() => {}), getDiagnostics: u => u ? [] : [],
        createDiagnosticCollection(name = '') {
          const all = new Map(), key = u => u.toString();
          return { name, set(u, v) { if (Array.isArray(u)) { for (const [a, b] of u) this.set(a, b); return; } if (v?.length) { all.set(key(u), [u, v]); unseen(ext, 'problems it finds'); } else all.delete(key(u)); }, delete(u) { all.delete(key(u)); }, clear() { all.clear(); }, get: u => all.get(key(u))?.[1], has: u => all.has(key(u)), forEach(f) { for (const [u, v] of all.values()) f(u, v, this); }, *[Symbol.iterator]() { yield* all.values(); }, dispose() { all.clear(); } };
        },
        ...Object.fromEntries(Object.entries({ CompletionItemProvider: 'suggestions', HoverProvider: 'hover texts', SignatureHelpProvider: 'hints on parameters', DefinitionProvider: 'definitions', DeclarationProvider: 'declarations', TypeDefinitionProvider: 'type definitions', ImplementationProvider: 'implementations', ReferenceProvider: 'references', DocumentHighlightProvider: 'highlights', DocumentSymbolProvider: 'symbols', WorkspaceSymbolProvider: 'symbols of the project', CodeActionsProvider: 'quick fixes', CodeLensProvider: 'code lenses', OnTypeFormattingEditProvider: 'formatting while typing', RenameProvider: 'renaming', DocumentLinkProvider: 'links', ColorProvider: 'colours', FoldingRangeProvider: 'folding', SelectionRangeProvider: 'selections', CallHierarchyProvider: 'call hierarchies', TypeHierarchyProvider: 'type hierarchies', LinkedEditingRangeProvider: 'linked editing', DocumentSemanticTokensProvider: 'semantic colours', DocumentRangeSemanticTokensProvider: 'semantic colours', InlayHintsProvider: 'inlay hints', InlineValuesProvider: 'inline values', InlineCompletionItemProvider: 'inline suggestions', EvaluatableExpressionProvider: 'expressions' }).map(([k, what]) => [`register${k}`, () => unseen(ext, what)])),
        registerDocumentFormattingEditProvider: tidier(ext, false), registerDocumentRangeFormattingEditProvider: tidier(ext, true),
        createLanguageStatusItem: (id, selector) => ({ id, selector, text: '', severity: 0, busy: false, dispose() {} }),
      },
      env: { appName: 'Kalpa Code', appHost: 'desktop', appRoot: root, uriScheme: 'vscode', language: 'en', machineId: 'kalpa', sessionId: 'kalpa', isNewAppInstall: false, isTelemetryEnabled: false, onDidChangeTelemetryEnabled: () => new Disposable(() => {}), createTelemetryLogger: () => ({ logUsage() {}, logError() {}, dispose() {}, onDidChangeEnableStates: () => new Disposable(() => {}), isUsageEnabled: false, isErrorsEnabled: false }), remoteName: undefined, shell: '/bin/zsh', uiKind: 1, logLevel: 3, onDidChangeLogLevel: () => new Disposable(() => {}), openExternal: u => ask('open', { url: u.toString() }), asExternalUri: async u => u },
      extensions: { get all() { return [...exts.values()].map(about); }, getExtension: id => { const e = [...exts.values()].find(e => e.id.toLowerCase() === id.toLowerCase()); return e && about(e); }, onDidChange: () => new Disposable(() => {}) },
      l10n: { t: (m, ...a) => { const o = typeof m === 'object' ? m : { message: m, args: a.length === 1 && plain(a[0]) ? a[0] : a }; return o.message.replace(/\{(\w+)\}/g, (x, k) => o.args?.[k] ?? x); }, bundle: undefined, uri: undefined },
    };
  }
  const about = e => ({ id: e.id, extensionPath: e.dir, extensionUri: Uri.file(e.dir), packageJSON: e.manifest, extensionKind: 1, get isActive() { return !!e.up; }, get exports() { return e.result; }, activate: async () => { await wake(e); return e.result; } });

  // ---- extensions ----

  // What Node has, if these extensions may use it. In the other helper only a few harmless questions are answered.
  const node = host.node?.(host.sys, { later, forget, call, who: () => running, script: host.script, said: text => send('log', { id: running?.id, text: text.trimEnd() }), get module() { return modules; } });
  const joined = p => { const o = []; for (const x of p.split('/')) if (x === '..') o.pop(); else if (x && x !== '.') o.push(x); return '/' + o.join('/'); };
  const built = { os: { EOL: '\n', platform: () => 'darwin' } };
  const builtin = name => node ? node.has(name) ? node.need(name) : undefined : built[name.replace(/^node:/, '')];
  const json = new Map();
  const packed = dir => { if (!json.has(dir)) json.set(dir, host.kind(dir + '/package.json') === 'file' ? JSON.parse(host.source(dir + '/package.json')) : null); return json.get(dir); };
  const isFile = p => [p, p + '.js', p + '.json', p + '.cjs', p + '.node'].find(p => host.kind(p) === 'file');
  const isFolder = p => { if (host.kind(p) !== 'folder') return; const m = packed(p)?.main; return m && (isFile(joined(`${p}/${m}`)) ?? isFile(joined(`${p}/${m}/index`))) || isFile(p + '/index'); };
  // What a package lets others have, by the first condition that fits.
  const offered = (x, star, how) => typeof x === 'string' ? x.replaceAll('*', star) : Array.isArray(x) ? x.map(y => offered(y, star, how)).find(Boolean) : x ? Object.keys(x).filter(k => ['node', how, 'module-sync', 'default'].includes(k)).map(k => offered(x[k], star, how)).find(Boolean) : undefined;
  const exported = (all, name, how) => {
    if (typeof all === 'string' || Array.isArray(all) || !Object.keys(all).some(k => k[0] === '.' || k[0] === '#')) all = { '.': all };
    if (name in all) return offered(all[name], '', how);
    let best, star;
    for (const k of Object.keys(all)) { const i = k.indexOf('*'); if (i >= 0 && name.startsWith(k.slice(0, i)) && name.endsWith(k.slice(i + 1)) && name.length >= k.length && (!best || i > best.indexOf('*'))) { best = k; star = name.slice(i, name.length - (k.length - i - 1)); } }
    return best && offered(all[best], star, how);
  };
  // Finds a file the way `require` does in Node, or `import`.
  function resolve(name, dir, how = 'require') {
    if (name.startsWith('file:')) name = Uri.parse(name).fsPath;
    if (/^(\.\.?)?(\/|$)/.test(name)) { const p = name[0] === '/' ? name : joined(`${dir}/${name}`), f = (name.endsWith('/') ? undefined : isFile(p)) ?? isFolder(p); if (f) return f; }
    else if (name[0] === '#') { for (let d = dir; d; d = d.slice(0, d.lastIndexOf('/'))) if (packed(d)?.imports) { const to = exported(packed(d).imports, name, how); if (to) return to[0] === '.' ? resolve(to, d) : resolve(to, dir, how); break; } }
    else {
      const cut = name.split('/'), base = cut.splice(0, name[0] === '@' ? 2 : 1).join('/'), rest = cut.join('/');
      for (let d = dir; ; d = d.slice(0, d.lastIndexOf('/'))) {
        const p = `${d}/node_modules/${base}`, own = packed(d)?.name === base && packed(d).exports ? d : host.kind(p) === 'folder' ? p : undefined, all = own && packed(own)?.exports;
        if (all) { const to = exported(all, rest ? './' + rest : '.', how), f = to && isFile(joined(`${own}/${to}`)); if (f) return f; throw Object.assign(new Error(`Package subpath './${rest}' is not defined by "exports" in ${own}/package.json`), { code: 'ERR_PACKAGE_PATH_NOT_EXPORTED' }); } else if (own) { const f = rest ? isFile(`${own}/${rest}`) ?? isFolder(`${own}/${rest}`) : isFolder(own); if (f) return f; }
        if (!d) break;
      }
    }
    throw Object.assign(new Error(node ? `Cannot find module '${name}'` : name[0] === '.' ? `${joined(`${dir}/${name}`)} isn't there` : `It needs “${name}”, which isn't here`), { code: 'MODULE_NOT_FOUND' });
  }
  const folder = f => f.slice(0, f.lastIndexOf('/'));
  // Whether a file is a module of the new kind, with `import` and `export`.
  const isNew = f => { if (!node) return false; if (f.endsWith('.mjs')) return true; if (!f.endsWith('.js')) return false; for (let d = folder(f); d; d = folder(d)) { const p = packed(d); if (p) return p.type === 'module'; } return false; };
  // What such a module gives to `require`.
  const asOld = f => { const m = host.module(f); return 'module.exports' in m ? m['module.exports'] : 'default' in m && !('__esModule' in m) ? Object.assign(Object.create(null), m, { __esModule: true }) : m; };
  function asks(ext, from, m) {
    const require = name => {
      if (typeof name !== 'string') throw new TypeError('The "id" argument must be of type string');
      if (name === 'vscode' && !host.script) return ext.api ??= module(ext);
      return builtin(name) ?? run(ext, resolve(name, folder(from)), m).exports;
    };
    require.resolve = name => builtin(name) ? name : resolve(name, folder(from));
    require.resolve.paths = () => [];
    require.cache = ext.cache ??= Object.create(null); require.main = ext.main; require.extensions = endings;
    return require;
  }
  const endings = Object.assign(Object.create(null), { '.js'(m, f) { m._compile(host.source(f).replace(/^\uFEFF/, ''), f); }, '.json'(m, f) { m.exports = JSON.parse(host.source(f)); }, '.node'(m, f) { host.source(f); } }), usual = new Set(Object.values(endings));
  function run(ext, file, parent) {
    const had = ext.modules.get(file);
    if (had) return had;
    const m = { exports: {}, id: parent ? file : '.', filename: file, path: folder(file), loaded: false, children: [], paths: [], parent };
    if (!parent) ext.main ??= m;
    ext.modules.set(file, m);
    parent?.children.push(m);
    const require = m.require = asks(ext, file, m);
    require.cache[file] = m;
    try {
      // A script can say how files with some ending are read.
      const kind = endings[/\.[^./]*$/.exec(file)?.[0]], other = kind && !usual.has(kind);
      if (other) m._compile = (code, f) => modules.prototype._compile.call(m, code, f);
      const code = other ? '' : host.source(file).replace(/^\uFEFF/, '');
      if (other) kind(m, file);
      else if (file.endsWith('.json')) m.exports = JSON.parse(code);
      else if (isNew(file)) m.exports = asOld(file);
      else host.compile(file, code.replace(/^#!/, '//'))(...ext.own).call(m.exports, m.exports, require, m, file, folder(file));
    } catch (e) { ext.modules.delete(file); delete require.cache[file]; throw e; }
    m.loaded = true;
    return m;
  }
  const above = d => { const v = []; for (; ; d = folder(d)) { if (!d.endsWith('/node_modules')) v.push(d + '/node_modules'); if (!d) return v; } };
  function modules(id = '', parent) { Object.assign(this, { id, path: folder(id), exports: {}, filename: null, loaded: false, children: [], paths: [], parent }); }
  modules.prototype.require = function (n) { return createRequire(this.filename ?? '/')(n); };
  modules.prototype._compile = function (code, file) { host.compile(file, code.replace(/^#!/, '//'))(...running.own).call(this.exports, this.exports, createRequire(file), this, file, folder(file)); };
  const createRequire = from => { from = String(from?.href ?? from); return asks(running, from.startsWith('file:') ? Uri.parse(from).fsPath : from); };
  Object.assign(modules, { Module: modules, createRequire, builtinModules: node?.names ?? [], isBuiltin: n => !!node?.has(n), _resolveFilename: (n, m) => node?.has(n) ? n : resolve(n, folder(m?.filename ?? '/')), _load: (n, m) => createRequire(m?.filename ?? '/')(n), _extensions: endings, _cache: Object.create(null), _pathCache: Object.create(null), _nodeModulePaths: d => above(d === '/' ? '' : d), wrapper: ['(function (exports, require, module, __filename, __dirname) { ', '\n});'], wrap: c => modules.wrapper[0] + c + modules.wrapper[1], findPackageJSON: () => undefined, register() {}, syncBuiltinESMExports() {}, enableCompileCache() {} });
  // What `import` finds. A file of the new kind is read as it is, and for any other there is a small one that hands on what it exports.
  if (node) {
    const bare = n => n.startsWith('node:') ? n.slice(5) : n;
    const parts = n => { const i = /^(file:|\.|\/)/.test(n) ? n.indexOf('?') : -1; return i < 0 ? [n, ''] : [n.slice(0, i), n.slice(i)]; };
    const plain = n => { if (n.startsWith('vscode:')) { const e = exts.get(n.slice(7)); return e.api ??= module(e); } const [f] = parts(n); return asks(main ?? running, '/')(f); };
    // Each extension has a `vscode` of its own.
    const mine = file => [...exts.values()].find(e => file.startsWith(e.dir + '/')) ?? running;
    Object.defineProperty(globalThis, '__import', { value: {
      resolve(base, name) { if (name === 'vscode' && !host.script) return `vscode:${mine(base).id}`; const [n, q] = parts(name); try { return node.has(n) ? `node:${bare(n)}` : resolve(n, folder(parts(base)[0]), 'import') + q; } catch (e) { if (e.code === 'MODULE_NOT_FOUND') e.code = 'ERR_MODULE_NOT_FOUND'; throw e; } },
      get: plain,
      code(name) {
        const [f] = parts(name);
        if (!node.has(name) && isNew(f)) return host.source(f).replace(/^\uFEFF/, '').replace(/^#!/, '//');
        const m = plain(name), names = m !== null && (typeof m === 'object' || typeof m === 'function') ? Object.keys(m).filter(k => k !== 'default' && /^[A-Za-z_$][\w$]*$/.test(k)) : [];
        return `const m = __import.get(${JSON.stringify(name)}); export default m;${names.map((k, i) => `const v${i} = m.${k}; export { v${i} as ${k} };`).join('')}`;
      },
    } });
  }
  // What an extension wants to find again the next time. The app writes it down.
  const memento = (ext, where) => { const m = new Map(Object.entries(ext.kept?.[where] ?? {})); return { setKeysForSync() {}, keys: () => [...m.keys()], get: (k, or) => m.has(k) ? copy(m.get(k)) : or, update: async (k, v) => { if (v === undefined) m.delete(k); else m.set(k, copy(v)); send('keep', { id: ext.id, where, key: k, value: v }); } }; };
  // What a file finds without asking for it, made for each extension so that it's clear whose it is.
  const fresh = ext => [
    host.script ? { ...node.console } : Object.fromEntries(['log', 'info', 'warn', 'error', 'debug', 'trace'].map(k => [k, (...a) => send('log', { id: ext.id, text: node ? node.format(...a) : a.map(words).join(' ') })])),
    (f, ms, ...a) => later(ext, false, f, ms, a), (f, ms, ...a) => later(ext, true, f, ms, a), (f, ...a) => later(ext, false, f, 0, a),
  ];
  const own = ext => { const v = fresh(ext); if (node) for (const i of [1, 3]) Object.defineProperty(v[i], Symbol.for('nodejs.util.promisify.custom'), { value: node.need('timers/promises')[i === 1 ? 'setTimeout' : 'setImmediate'] }); return v; };
  const more = c => { const t = new Map(), n = new Map(), say = (k, m) => c.log(`${k}: ${m}`); return Object.assign(c, { dir: c.log, dirxml: c.log, table: c.log, group: c.log, groupCollapsed: c.log, groupEnd() {}, assert: (v, ...a) => { if (!v) c.error('Assertion failed', ...a); }, time: (k = 'default') => { t.set(k, host.now()); }, timeLog: (k = 'default') => say(k, `${(host.now() - t.get(k)).toFixed(1)}ms`), timeEnd: (k = 'default') => { say(k, `${(host.now() - t.get(k)).toFixed(1)}ms`); t.delete(k); }, count: (k = 'default') => { n.set(k, (n.get(k) ?? 0) + 1); say(k, n.get(k)); }, countReset: k => n.delete(k) }); };
  // Runs the main file and lets the extension get ready. It happens once, whoever asks first.
  let waking;
  const unwoken = (ext, e) => { blame(ext, e); send('failed', { id: ext.id, text: much(e) ? MUCH : words(e?.message ?? e) }); };
  const wake = ext => ext.ready ??= (async () => {
    running = ext;
    const main = ext.exports = run(ext, resolve(joined(`${ext.dir}/${ext.manifest.main ?? ext.manifest.browser}`), '')).exports;
    ext.result = await main.activate?.({ subscriptions: [], extensionPath: ext.dir, extensionUri: Uri.file(ext.dir), asAbsolutePath: p => joined(`${ext.dir}/${p}`), workspaceState: memento(ext, 'here'), globalState: memento(ext, 'all'), ...(ext.store ? Object.fromEntries(Object.entries({ storage: folders.length ? 'here' : undefined, globalStorage: 'all', log: 'log' }).flatMap(([k, d]) => { const p = d && `${ext.store}/${d === 'here' ? ext.here : d}`; return [[`${k}Uri`, p && Uri.file(p)], [`${k}Path`, p]]; })) : {}), extension: about(ext), extensionMode: 1 });
    ext.up = true;
    send('up', { id: ext.id });
  })();

  const from = {
    start(m) {
      ({ defaults, settings, dark, langs } = m);
      root = m.root ?? '/';
      // The app tells the things of two helpers apart by their numbers.
      ids = m.from ?? 0;
      for (const e of m.extensions) { const ext = { ...e, modules: new Map() }; ext.own = own(ext); more(ext.own[0]); exts.set(e.id, ext); }
      // Files of the new kind find these where everything else is, so they are for whoever runs.
      if (node) { const any = [0, 1, 2, 3].map(i => i ? (...a) => running.own[i](...a) : new Proxy({}, { get: (_, k) => running.own[0][k] })); [globalThis.console, globalThis.setTimeout, globalThis.setInterval, globalThis.setImmediate] = any; }
      from.folders(m, true);
    },
    folders(m, first) {
      host.allow([...m.folders, ...[...exts.values()].map(e => e.dir)]);
      folders = m.folders.map((p, index) => ({ uri: Uri.file(p), name: p.slice(p.lastIndexOf('/') + 1), index }));
      if (!first) events.folders.fire({ added: folders, removed: [] });
    },
    wake(m) { const ext = waking = exts.get(m.id); wake(ext).then(() => { if (waking === ext) waking = undefined; }, e => { if (waking === ext) waking = undefined; unwoken(ext, e); }); },
    open(m) { const d = new TextDocument(m); docs.set(m.uri, d); events.open.fire(d); },
    edit(m) { const d = docs.get(m.uri), c = d?.edit(m); if (c) events.change.fire({ document: d, contentChanges: [c], reason: undefined }); },
    saved(m) { const d = docs.get(m.uri); if (d) { d.isDirty = false; events.save.fire(d); } },
    close(m) { const d = docs.get(m.uri); if (d) { docs.delete(m.uri); d.isClosed = true; events.close.fire(d); } },
    editors(m) {
      const was = editors, old = active;
      editors = new Map();
      for (const e of m.all) { const had = was.get(e.id); if (had && had.document === docs.get(e.uri)) { had.set(e); editors.set(e.id, had); } else editors.set(e.id, new TextEditor(e)); }
      active = editors.get(m.on);
      if (editors.size !== was.size || [...editors].some(([k, e]) => was.get(k) !== e)) events.editors.fire([...editors.values()]);
      if (active !== old) events.active.fire(active);
    },
    selection(m) {
      const e = editors.get(m.editor);
      if (!e) return;
      e.moved(Array.from({ length: m.at.length / 2 }, (_, i) => new Selection(e.document.positionAt(m.at[2 * i]), e.document.positionAt(m.at[2 * i + 1]))));
      events.selection.fire({ textEditor: e, selections: e.selections, kind: undefined });
    },
    settings(m) {
      const all = { ...defaults, ...settings }, now = { ...defaults, ...m.settings };
      const changed = [...new Set([...Object.keys(all), ...Object.keys(now)])].filter(k => JSON.stringify(all[k]) !== JSON.stringify(now[k]));
      settings = m.settings;
      trees = new Map();
      if (changed.length) events.settings.fire({ affectsConfiguration: s => changed.some(k => k === s || k.startsWith(s + '.') || s.startsWith(k + '.')) });
    },
    theme(m) { if (dark !== m.dark) { dark = m.dark; events.theme.fire({ kind: dark ? 2 : 1 }); } },
    // What became of files: 1 is new, 2 is changed and 3 is gone. One that is new may have replaced another.
    files(m) {
      const all = m.all.map(f => f[0]);
      for (const w of [...watches]) host.sift(w.glob, all).forEach((yes, i) => { if (yes) for (const k of m.all[i][1] === 1 ? [2, 1] : [m.all[i][1]]) w.on[k]?.fire(Uri.file(all[i])); });
    },
    // Tidies a text, or a part of it, with whatever fits it best.
    async format(m) {
      // One that is still starting may be the one for it.
      await Promise.allSettled([...exts.values()].map(e => e.ready));
      const d = docs.get(m.uri), by = m.by?.toLowerCase(), version = d?.version;
      const best = part => [...tidiers].filter(t => t.part === part && (!by || t.ext.id.toLowerCase() === by)).map(t => [fits(t.sel, d), t]).filter(([n]) => n).sort((a, b) => b[0] - a[0])[0]?.[1];
      const t = d && (m.at ? best(true) : best(false) ?? best(true));
      if (!t) return send('formatted', { n: m.n, fits: false });
      let edits = [], error;
      try {
        running = t.ext;
        const o = { tabSize: m.tab, insertSpaces: m.spaces }, r = m.at ? new Range(d.positionAt(m.at[0]), d.positionAt(m.at[1])) : new Range(d.positionAt(0), d.positionAt(d.getText().length));
        const list = await (t.part ? t.f.provideDocumentRangeFormattingEdits(d, r, o, never) : t.f.provideDocumentFormattingEdits(d, o, never));
        if (d.version === version) edits = (list ?? []).map(e => [d.offsetAt(e.range.start), d.offsetAt(e.range.end), words(e.newText).replace(/\r\n?/g, '\n')]);
      } catch (e) { blame(t.ext, e); error = much(e) ? MUCH : words(e?.message ?? e); }
      send('formatted', { n: m.n, id: t.ext.id, fits: true, edits, error });
    },
    // Someone chose a command. An extension that is only waking up now gets to finish that first.
    async run(m) {
      const ext = exts.get(m.ext);
      let error;
      try {
        await wake(ext);
        const c = commands.get(m.id);
        if (!c) throw new Error('The extension doesn\'t have this command');
        running = c.ext;
        // From a tree it goes to what the row stands for, which only this side knows.
        await c.f(...(m.view ? [views.get(m.view)?.of(m.key)] : m.args));
      } catch (e) { blame(ext, e); error = much(e) ? MUCH : words(e?.message ?? e); }
      send('done', { n: m.n, id: ext?.id, error });
    },
    seen(m) { const v = views.get(m.view); if (v) v.look(m.on); },
    fold(m) { views.get(m.view)?.fold(m.key, m.on); },
    collapse(m) { views.get(m.view)?.foldAll(); },
    picked(m) { views.get(m.view)?.pick(m.key); },
    async act(m) { const v = views.get(m.view); if (v) try { await v.act(m.key); } catch (e) { blame(running, e); send('done', { n: 0, id: m.ext, error: words(e?.message ?? e) }); } },
    answer(m) { const a = asked.get(m.n); asked.delete(m.n); if (m.error) a?.no(new Error(m.error)); else a?.yes(m.value ?? undefined); },
  };

  // ---- a script, in the place of Node ----

  let main;
  const gone = (name, e) => {
    if (node.proc.emit(name, e, name === 'uncaughtException' ? 'uncaughtException' : Promise.resolve())) return;
    if (name === 'unhandledRejection' && node.proc.listenerCount('uncaughtException')) return gone('uncaughtException', e);
    node.proc.exitCode = 1;
    try { node.proc.stderr.write(`Uncaught ${node.inspect(e)}\n`); } finally { node.leave(); }
  };
  const script = argv => {
    main = running = { id: '', dir: '/', manifest: {}, modules: new Map() };
    main.own = own(main);
    globalThis.console = more(main.own[0]);
    [, globalThis.setTimeout, globalThis.setInterval, globalThis.setImmediate] = main.own;
    if (argv[0] === '-e' || argv[0] === '-p') {
      node.proc.argv.splice(1, 2);
      const at = node.proc.cwd() + '/[eval]', m = { exports: {}, filename: at }, v = (0, eval)(`(function (exports, require, module, __filename, __dirname) { ${argv[0] === '-p' ? `return (${argv[1]})` : argv[1]}\n})`).call(m.exports, m.exports, asks(main, at), m, '[eval]', '.');
      if (argv[0] === '-p') console.log(v);
      return;
    }
    if (!argv.length) throw new Error('There is no script to run');
    const file = resolve(argv[0][0] === '/' ? argv[0] : `${node.proc.cwd()}/${argv[0]}`, '');
    node.proc.argv[1] = file;
    run(main, file);
  };

  Object.assign(globalThis, { global: globalThis, clearTimeout: forget, clearInterval: forget, clearImmediate: forget });

  let told = '', shown = 0;
  return {
    script(argv) { call(main, script, argv); },
    leave() { node.proc.emit('beforeExit', node.proc.exitCode ?? 0); node.leave(); },
    event(n, kind, v) { node.event(n, kind, v); },
    tell(text) { const m = JSON.parse(text); from[m.t]?.(m); },
    // One thing at a time, so that promises are kept in between, as they are elsewhere.
    turn() {
      if (queue.length) return queue.shift()();
      const now = host.now();
      let n;
      for (const [k, t] of timers) if (t.at <= now && (n === undefined || t.at < timers.get(n).at)) n = k;
      const t = timers.get(n);
      if (!t) return;
      if (t.every) t.at = now + t.every; else timers.delete(n);
      call(t.ext, t.f, ...t.args);
    },
    // Sends on what piled up. Gives the milliseconds until something is due, or -1 if nothing is.
    rest() {
      for (const m of marks.values()) host.send(JSON.stringify(m));
      marks.clear();
      for (const m of said.splice(0)) send('out', m);
      const now = host.now();
      // A count that goes up with every file needn't be shown with every file.
      if (status.size && now - shown >= 60) { for (const item of status.values()) send('status', item); status.clear(); shown = now; }
      const want = { texts: ['active', 'editors', 'selection', 'change', 'open', 'close', 'save'].some(k => events[k].heard), selections: events.selection.heard, files: watches.size > 0 };
      if (!host.script && told !== (told = JSON.stringify(want))) send('want', want);
      if (queue.length) return 0;
      let wait = status.size ? shown + 60 - now : Infinity;
      for (const t of timers.values()) wait = Math.min(wait, t.at - now);
      if (host.script && !node.alive() && [...timers.values()].every(t => t.idle)) return -2;
      return wait === Infinity ? -1 : Math.max(0, Math.ceil(wait));
    },
    // With the memory full, the start of an extension can't even be caught above, and its error comes here.
    lost(e) { const ext = waking; if (host.script) gone('unhandledRejection', e); else if (much(e) && ext && !ext.up) { waking = undefined; unwoken(ext, e); } else blame(whose(e), e); },
    stopped(e) { if (host.script) { host.sys.writeFd(2, node.need("buffer").Buffer.from("It kept running without a break\n"), -1); return host.sys.exit(3); } end(e, 'It kept running without a break'); },
    stop() { for (const ext of exts.values()) if (ext.exports?.deactivate) call(ext, () => ext.exports.deactivate()); },
  };
})
