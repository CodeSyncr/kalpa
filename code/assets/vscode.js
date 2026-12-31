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
  const blame = (ext, e) => much(e) && host.full() ? end(e, MUCH) : send('log', { id: ext?.id, text: much(e) ? MUCH : words(e) });
  const call = (ext, f, ...args) => {
    running = ext;
    try { const r = f(...args); if (typeof r?.then === 'function') r.then(undefined, e => blame(ext, e)); } catch (e) { blame(ext, e); }
  };
  const timers = new Map(), queue = [];
  let ids = 0;
  const later = (ext, every, f, ms, args) => { timers.set(++ids, { ext, f, args, at: host.now() + Math.max(+ms || 0, 0), every: every ? Math.max(+ms || 0, 1) : 0 }); return ids; };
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
    get fsPath() { return this.path; }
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
  let editors = new Map(), active, folders = [], defaults = {}, settings = {}, dark = true, langs = {};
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
    #id; #doc; #sent = new Map();
    constructor(m) { this.#id = m.id; this.#doc = docs.get(m.uri); this.selections = [new Selection(0, 0, 0, 0)]; this.set(m); }
    set(m) { this.options = { tabSize: m.tab, insertSpaces: m.spaces }; this.viewColumn = m.column; }
    get document() { return this.#doc; }
    get selection() { return this.selections[0]; }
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

  // ---- the module ----

  function module(ext) {
    const on = k => (f, self, keep) => events[k].add(ext, f, self, keep);
    return {
      Position, Range, Selection, Uri, Disposable,
      EventEmitter: class { #e = new Emitter(); event = (f, self, keep) => this.#e.add(ext, f, self, keep); fire(x) { this.#e.fire(x); } dispose() { this.#e.dispose(); } },
      ThemeColor: class { constructor(id) { this.id = id; } },
      OverviewRulerLane: { Left: 1, Center: 2, Right: 4, Full: 7 }, StatusBarAlignment: { Left: 1, Right: 2 }, ConfigurationTarget: { Global: 1, Workspace: 2, WorkspaceFolder: 3 }, EndOfLine: { LF: 1, CRLF: 2 },
      commands: {
        registerCommand(id, f, self) {
          if (commands.has(id)) throw new Error(`The command ${id} is there already`);
          commands.set(id, { ext, f: self ? f.bind(self) : f });
          return new Disposable(() => commands.delete(id));
        },
        async executeCommand(id, ...args) { const c = commands.get(id); return c ? c.f(...args) : ask('run', { id, args }); },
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
        createStatusBarItem: (a, b, c) => typeof a === 'string' ? statusItem(ext, a, b ?? 1, c) : statusItem(ext, undefined, a ?? 1, b),
        createOutputChannel: channel,
        showInformationMessage: message(ext, 'info'), showWarningMessage: message(ext, 'warning'), showErrorMessage: message(ext, 'error'),
        async showQuickPick(items, o = {}) {
          if (o.canPickMany) throw new Error('Choosing several things at once isn\'t possible here');
          items = await items;
          return items[await ask('pick', { hint: o.placeHolder ?? o.title ?? '', items: items.map(i => typeof i === 'string' ? { label: i } : { label: i.label, detail: i.description ?? i.detail }) })];
        },
      },
      workspace: {
        get workspaceFolders() { return folders.length ? folders : undefined; },
        get rootPath() { return folders[0]?.uri.fsPath; },
        get name() { return folders[0]?.name; },
        get textDocuments() { return [...docs.values()]; },
        onDidChangeTextDocument: on('change'), onDidOpenTextDocument: on('open'), onDidCloseTextDocument: on('close'), onDidSaveTextDocument: on('save'), onDidChangeConfiguration: on('settings'), onDidChangeWorkspaceFolders: on('folders'),
        getConfiguration: configuration,
        findFiles: (include, exclude, most) => soon(() => {
          const base = include.baseUri?.fsPath ?? include.base, hidden = configuration('files').get('exclude', {});
          const not = exclude === null ? [] : Object.keys(hidden).filter(k => hidden[k] === true);
          if (exclude) not.push(exclude.pattern ?? exclude);
          return host.find(base ? [base] : folders.map(f => f.uri.fsPath), include.pattern ?? include, not, most ?? 1e9).map(Uri.file);
        }),
        openTextDocument: what => soon(() => {
          const uri = typeof what === 'string' ? Uri.file(what) : what, open = docs.get(uri.toString());
          if (open) return open;
          const name = uri.path.slice(uri.path.lastIndexOf('/') + 1).toLowerCase();
          return new TextDocument({ uri: uri.toString(), text: host.read(uri.fsPath).replace(/\r\n/g, '\n'), lang: langs[name] ?? langs[name.slice(name.lastIndexOf('.'))] ?? 'plaintext', version: 1, dirty: false });
        }),
      },
    };
  }

  // ---- extensions ----

  const joined = p => { const o = []; for (const x of p.split('/')) if (x === '..') o.pop(); else if (x && x !== '.') o.push(x); return '/' + o.join('/'); };
  const built = { os: { EOL: '\n', platform: () => 'darwin' } };
  // Finds and runs a file the way `require` does in Node.
  function load(ext, path) {
    const file = [path, path + '.js', path + '.cjs', path + '.json', path + '/index.js'].find(p => host.kind(p) === 'file');
    if (!file) throw new Error(`${path} isn't there`);
    const had = ext.modules.get(file);
    if (had) return had.exports;
    const m = { exports: {}, id: file, filename: file }, dir = file.slice(0, file.lastIndexOf('/'));
    ext.modules.set(file, m);
    const require = name => {
      if (name === 'vscode') return ext.api ??= module(ext);
      if (/^\.\.?(\/|$)/.test(name)) return load(ext, joined(`${dir}/${name}`));
      const b = built[name.replace(/^node:/, '')];
      if (!b) throw new Error(`It needs “${name}”, which isn't here`);
      return b;
    };
    if (file.endsWith('.json')) m.exports = JSON.parse(host.read(file));
    else host.compile(file, host.read(file))(...ext.own).call(m.exports, m.exports, require, m, file, dir);
    return m.exports;
  }
  const memento = () => { const m = new Map(); return { keys: () => [...m.keys()], get: (k, or) => m.has(k) ? m.get(k) : or, update: async (k, v) => { if (v === undefined) m.delete(k); else m.set(k, v); } }; };
  // What a file finds without asking for it, made for each extension so that it's clear whose it is.
  const own = ext => [
    Object.fromEntries(['log', 'info', 'warn', 'error', 'debug', 'trace'].map(k => [k, (...a) => send('log', { id: ext.id, text: a.map(words).join(' ') })])),
    (f, ms, ...a) => later(ext, false, f, ms, a), (f, ms, ...a) => later(ext, true, f, ms, a), (f, ...a) => later(ext, false, f, 0, a),
  ];
  // Runs the main file and lets the extension get ready. It happens once, whoever asks first.
  const wake = ext => ext.ready ??= (async () => {
    running = ext;
    const main = ext.exports = load(ext, joined(`${ext.dir}/${ext.manifest.main ?? ext.manifest.browser}`));
    await main.activate?.({ subscriptions: [], extensionPath: ext.dir, extensionUri: Uri.file(ext.dir), asAbsolutePath: p => joined(`${ext.dir}/${p}`), workspaceState: memento(), globalState: memento() });
    send('up', { id: ext.id });
  })();

  const from = {
    start(m) {
      ({ defaults, settings, dark, langs } = m);
      for (const e of m.extensions) { const ext = { ...e, modules: new Map() }; ext.own = own(ext); exts.set(e.id, ext); }
      from.folders(m, true);
    },
    folders(m, first) {
      host.allow([...m.folders, ...[...exts.values()].map(e => e.dir)]);
      folders = m.folders.map((p, index) => ({ uri: Uri.file(p), name: p.slice(p.lastIndexOf('/') + 1), index }));
      if (!first) events.folders.fire({ added: folders, removed: [] });
    },
    wake(m) { const ext = exts.get(m.id); wake(ext).catch(e => { blame(ext, e); send('failed', { id: m.id, text: words(e?.message ?? e) }); }); },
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
      e.selections = Array.from({ length: m.at.length / 2 }, (_, i) => new Selection(e.document.positionAt(m.at[2 * i]), e.document.positionAt(m.at[2 * i + 1])));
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
    // Someone chose a command. An extension that is only waking up now gets to finish that first.
    async run(m) {
      const ext = exts.get(m.ext);
      let error;
      try {
        await wake(ext);
        const c = commands.get(m.id);
        if (!c) throw new Error('The extension doesn\'t have this command');
        running = c.ext;
        await c.f(...m.args);
      } catch (e) { blame(ext, e); error = much(e) ? MUCH : words(e?.message ?? e); }
      send('done', { n: m.n, id: ext?.id, error });
    },
    answer(m) { const a = asked.get(m.n); asked.delete(m.n); if (m.error) a?.no(new Error(m.error)); else a?.yes(m.value ?? undefined); },
  };

  const forget = n => { timers.delete(n); };
  Object.assign(globalThis, { global: globalThis, clearTimeout: forget, clearInterval: forget, clearImmediate: forget });

  let told = '', shown = 0;
  return {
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
      const want = { texts: ['active', 'editors', 'selection', 'change', 'open', 'close', 'save'].some(k => events[k].heard), selections: events.selection.heard };
      if (told !== (told = JSON.stringify(want))) send('want', want);
      if (queue.length) return 0;
      let wait = status.size ? shown + 60 - now : Infinity;
      for (const t of timers.values()) wait = Math.min(wait, t.at - now);
      return wait === Infinity ? -1 : Math.max(0, Math.ceil(wait));
    },
    lost(e) { blame(whose(e), e); },
    stopped(e) { end(e, 'It kept running without a break'); },
    stop() { for (const ext of exts.values()) if (ext.exports?.deactivate) call(ext, () => ext.exports.deactivate()); },
  };
})
