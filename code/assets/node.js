// The parts of Node that extensions build on, written for QuickJS. The helper (src/host.rs) loads this only for extensions that
// someone allowed to change files, start programs and use the network, and for the programs those start. `sys` is src/node.rs, which
// does the work outside. `loop` is what vscode.js has for timers, errors and output.
(function (sys, loop) {
  'use strict';
  const { later, forget, call, who } = loop;
  const tick = (f, ...a) => { const x = who(); queueMicrotask(() => call(x, f, ...a)); };
  const need = name => { if (!(name in made)) { if (!(name in make)) return undefined; made[name] = make[name](); } return made[name]; };
  const make = {}, made = {};
  const fault = (code, text, Kind = Error) => Object.assign(new Kind(text), { code });

  // ---- events ----

  function EventEmitter(o) { this._events ??= Object.create(null); if (o?.captureRejections) this._catches = true; }
  const kept = e => Object.hasOwn(e, '_events') && e._events ? e._events : e._events = Object.create(null);
  const put = (e, k, f, first, once) => {
    if (typeof f !== 'function') throw fault('ERR_INVALID_ARG_TYPE', 'The "listener" argument must be of type function', TypeError);
    const all = kept(e);
    if (all.newListener) e.emit('newListener', k, f);
    const l = { f, once };
    all[k] = first ? [l, ...all[k] ?? []] : [...all[k] ?? [], l];
    return e;
  };
  const verbs = {
    on(k, f) { return put(this, k, f); }, once(k, f) { return put(this, k, f, false, true); },
    prependListener(k, f) { return put(this, k, f, true); }, prependOnceListener(k, f) { return put(this, k, f, true, true); },
    removeListener(k, f) {
      const all = kept(this), v = all[k], i = v ? v.findLastIndex(l => l.f === f) : -1;
      if (i < 0) return this;
      if (v.length === 1) delete all[k]; else all[k] = v.toSpliced(i, 1);
      if (all.removeListener) this.emit('removeListener', k, f);
      return this;
    },
    removeAllListeners(k) { if (k === undefined) this._events = Object.create(null); else delete kept(this)[k]; return this; },
    emit(k, ...a) {
      const v = kept(this)[k];
      if (!v) { if (k === 'error') throw a[0] instanceof Error ? a[0] : fault('ERR_UNHANDLED_ERROR', `Unhandled error. (${inspect(a[0])})`); return false; }
      for (const l of v) { if (l.once) EventEmitter.prototype.removeListener.call(this, k, l.f); l.f.apply(this, a); }
      return true;
    },
    listeners(k) { return (kept(this)[k] ?? []).map(l => l.f); }, rawListeners(k) { return this.listeners(k); },
    listenerCount(k) { return kept(this)[k]?.length ?? 0; }, eventNames() { return Reflect.ownKeys(kept(this)); },
    setMaxListeners() { return this; }, getMaxListeners() { return 10; },
  };
  for (const k in verbs) Object.defineProperty(EventEmitter.prototype, k, { value: verbs[k], writable: true, configurable: true, enumerable: true });
  EventEmitter.prototype.addListener = EventEmitter.prototype.on;
  EventEmitter.prototype.off = EventEmitter.prototype.removeListener;
  Object.assign(EventEmitter, {
    EventEmitter, defaultMaxListeners: 10, errorMonitor: Symbol('events.errorMonitor'), captureRejectionSymbol: Symbol.for('nodejs.rejection'), setMaxListeners() {}, listenerCount: (e, k) => e.listenerCount(k),
    once: (e, k, o) => new Promise((yes, no) => {
      if (e.addEventListener) return e.addEventListener(k, x => yes([x]), { once: true });
      const bad = x => { e.removeListener(k, good); no(x); }, good = (...a) => { e.removeListener('error', bad); yes(a); };
      e.once(k, good); if (k !== 'error') e.once('error', bad);
      o?.signal?.addEventListener('abort', () => { e.removeListener(k, good); e.removeListener('error', bad); no(o.signal.reason); }, { once: true });
    }),
    async *on(e, k) { const q = []; let wake; e.on(k, (...a) => { q.push(a); wake?.(); }); for (;;) { while (q.length) yield q.shift(); await new Promise(r => { wake = r; }); } },
  });
  make.events = () => EventEmitter;
  const inherits = (a, b) => { Object.defineProperty(a, 'super_', { value: b, writable: true, configurable: true }); Object.setPrototypeOf(a.prototype, b.prototype); };

  // ---- what a browser has too ----

  class Event { constructor(type, o = {}) { this.type = type; this.cancelable = !!o.cancelable; this.defaultPrevented = false; this.timeStamp = sys.now(); } preventDefault() { if (this.cancelable) this.defaultPrevented = true; } stopPropagation() {} stopImmediatePropagation() { this.halt = true; } }
  class EventTarget {
    #on = new Map();
    addEventListener(k, f, o) { if (!f) return; const v = this.#on.get(k) ?? []; if (!v.some(l => l.f === f)) this.#on.set(k, [...v, { f, once: o?.once }]); }
    removeEventListener(k, f) { this.#on.set(k, (this.#on.get(k) ?? []).filter(l => l.f !== f)); }
    dispatchEvent(e) {
      e.target = e.currentTarget = this;
      const f = this['on' + e.type]; if (typeof f === 'function') call(who(), f.bind(this), e);
      for (const l of this.#on.get(e.type) ?? []) { if (l.once) this.removeEventListener(e.type, l.f); call(who(), typeof l.f === 'function' ? l.f.bind(this) : x => l.f.handleEvent(x), e); if (e.halt) break; }
      return !e.defaultPrevented;
    }
  }
  class AbortSignal extends EventTarget {
    aborted = false; reason = undefined;
    throwIfAborted() { if (this.aborted) throw this.reason; }
    static abort(why) { const c = new AbortController(); c.abort(why); return c.signal; }
    static timeout(ms) { const c = new AbortController(); later(who(), false, () => c.abort(new DOMException('The operation was aborted due to timeout', 'TimeoutError')), ms, []).unref(); return c.signal; }
    static any(all) { const c = new AbortController(); for (const s of all) { if (s.aborted) { c.abort(s.reason); break; } s.addEventListener('abort', () => c.abort(s.reason), { once: true }); } return c.signal; }
  }
  class AbortController { signal = new AbortSignal(); abort(why = new DOMException('This operation was aborted', 'AbortError')) { const s = this.signal; if (s.aborted) return; s.aborted = true; s.reason = why; s.dispatchEvent(new Event('abort')); } }
  const bytes = x => x instanceof Uint8Array ? x : ArrayBuffer.isView(x) ? new Uint8Array(x.buffer, x.byteOffset, x.byteLength) : new Uint8Array(x);
  class TextEncoder { encoding = 'utf-8'; encode(s = '') { return sys.encode(String(s).toWellFormed(), 'utf8'); } encodeInto(s, to) { const b = this.encode(s); let n = Math.min(b.length, to.length); while (n < b.length && n > 0 && (b[n] & 0xc0) === 0x80) n--; to.set(b.subarray(0, n)); return { read: sys.decode(b.subarray(0, n), 'utf8').length, written: n }; } }
  class TextDecoder {
    #kind; #fatal; #bom; #rest;
    constructor(k = 'utf-8', o = {}) { this.encoding = k.toLowerCase(); this.#kind = { 'utf-8': 'utf8', utf8: 'utf8', 'utf-16le': 'utf16le', 'utf-16': 'utf16le', latin1: 'latin1', 'iso-8859-1': 'latin1', 'windows-1252': 'latin1', ascii: 'latin1', 'us-ascii': 'latin1' }[this.encoding]; if (!this.#kind) throw new RangeError(`The "${k}" encoding is not supported`); this.#fatal = !!o.fatal; this.#bom = !!o.ignoreBOM; }
    decode(x = new Uint8Array(0), o) {
      this.#rest ??= new StringDecoder(this.#kind);
      const b = bytes(x);
      if (this.#fatal && this.#kind === 'utf8' && !sys.valid(b)) throw fault('ERR_ENCODING_INVALID_ENCODED_DATA', 'The encoded data was not valid for encoding utf-8', TypeError);
      let s = this.#rest.write(b);
      if (!o?.stream) { s += this.#rest.end(); this.#rest = undefined; }
      return !this.#bom && s.charCodeAt(0) === 0xfeff ? s.slice(1) : s;
    }
  }
  class URLSearchParams {
    #all = []; _changed;
    constructor(x) {
      if (x === undefined || x === null) return;
      if (typeof x === 'string') { for (const p of x.replace(/^\?/, '').split('&')) if (p) { const i = p.indexOf('='), un = s => { s = s.replace(/\+/g, ' '); try { return decodeURIComponent(s); } catch { return s; } }; this.#all.push(i < 0 ? [un(p), ''] : [un(p.slice(0, i)), un(p.slice(i + 1))]); } }
      else for (const [k, v] of x[Symbol.iterator] ? x : Object.entries(x)) this.#all.push([String(k), String(v)]);
    }
    get size() { return this.#all.length; }
    #did() { this._changed?.(this.toString()); }
    append(k, v) { this.#all.push([String(k), String(v)]); this.#did(); }
    delete(k) { this.#all = this.#all.filter(p => p[0] !== k); this.#did(); }
    get(k) { return this.#all.find(p => p[0] === k)?.[1] ?? null; }
    getAll(k) { return this.#all.filter(p => p[0] === k).map(p => p[1]); }
    has(k) { return this.#all.some(p => p[0] === k); }
    set(k, v) { const i = this.#all.findIndex(p => p[0] === k); if (i < 0) return this.append(k, v); this.#all = this.#all.filter((p, n) => n <= i || p[0] !== k); this.#all[i] = [String(k), String(v)]; this.#did(); }
    sort() { this.#all.sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0); this.#did(); }
    forEach(f, self) { for (const [k, v] of this.#all) f.call(self, v, k, this); }
    *entries() { yield* this.#all.map(p => [...p]); } *keys() { for (const p of this.#all) yield p[0]; } *values() { for (const p of this.#all) yield p[1]; }
    [Symbol.iterator]() { return this.entries(); }
    toString() { const c = s => encodeURIComponent(s.toWellFormed()).replace(/%20/g, '+').replace(/[!'()~]/g, x => '%' + x.charCodeAt(0).toString(16).toUpperCase()); return this.#all.map(p => `${c(p[0])}=${c(p[1])}`).join('&'); }
  }
  const PARTS = ['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'];
  class URL {
    #p; #q;
    constructor(s, base) { this.#p = sys.url(String(s).toWellFormed(), base === undefined ? undefined : String(base), undefined, undefined); if (!this.#p) throw Object.assign(fault('ERR_INVALID_URL', 'Invalid URL', TypeError), { input: String(s) }); }
    static canParse(s, base) { return !!sys.url(String(s), base === undefined ? undefined : String(base), undefined, undefined); }
    static { PARTS.forEach((k, i) => Object.defineProperty(URL.prototype, k, { enumerable: true, configurable: true, get() { return this.#p[i]; }, set: k === 'origin' ? undefined : function (v) { const p = sys.url(this.#p[0], undefined, k, String(v)); if (p) this.#p = p; if (k === 'href' || k === 'search') this.#q = undefined; } })); }
    get searchParams() { if (!this.#q) { this.#q = new URLSearchParams(this.search); this.#q._changed = s => { this.#p = sys.url(this.#p[0], undefined, 'search', s); }; } return this.#q; }
    toString() { return this.href; } toJSON() { return this.href; }
  }
  // A copy that keeps kinds and circles.
  const clone = (x, seen = new Map()) => {
    if (typeof x === 'function' || typeof x === 'symbol') throw new DOMException(`${String(x)} could not be cloned.`, 'DataCloneError');
    if (x === null || typeof x !== 'object') return x;
    if (seen.has(x)) return seen.get(x);
    const keep = c => { seen.set(x, c); return c; };
    if (x instanceof Date) return keep(new Date(x)); if (x instanceof RegExp) return keep(new RegExp(x)); if (x instanceof ArrayBuffer) return keep(x.slice(0));
    if (ArrayBuffer.isView(x)) return keep(x instanceof DataView ? new DataView(x.buffer.slice(x.byteOffset, x.byteOffset + x.byteLength)) : Uint8Array.prototype.isPrototypeOf(x) ? Uint8Array.from(x) : x.slice());
    if (x instanceof Map) { const c = keep(new Map()); for (const [k, v] of x) c.set(clone(k, seen), clone(v, seen)); return c; }
    if (x instanceof Set) { const c = keep(new Set()); for (const v of x) c.add(clone(v, seen)); return c; }
    if (x instanceof Error) { const c = keep(Object.create(Object.getPrototypeOf(x))); for (const k of ['message', 'stack', 'cause']) if (k in x) Object.defineProperty(c, k, { value: x[k], writable: true, configurable: true }); return c; }
    const c = keep(Array.isArray(x) ? new Array(x.length) : {});
    for (const k of Object.keys(x)) c[k] = clone(x[k], seen);
    return c;
  };

  // ---- bytes ----

  const ENC = { utf8: 'utf8', 'utf-8': 'utf8', hex: 'hex', base64: 'base64', base64url: 'base64url', latin1: 'latin1', binary: 'latin1', ascii: 'ascii', ucs2: 'utf16le', 'ucs-2': 'utf16le', utf16le: 'utf16le', 'utf-16le': 'utf16le' };
  const enc = e => { const k = ENC[String(e ?? 'utf8').toLowerCase()]; if (!k) throw fault('ERR_UNKNOWN_ENCODING', `Unknown encoding: ${e}`, TypeError); return k; };
  class Bytes extends Uint8Array {
    toString(e, a = 0, z = this.length) { a = Math.max(0, a | 0); z = Math.min(this.length, z); return z <= a ? '' : sys.decode(this.subarray(a, z), enc(e)); }
    toLocaleString(e, a, z) { return this.toString(e, a, z); }
    toJSON() { return { type: 'Buffer', data: Array.from(this) }; }
    get parent() { return this.buffer; } get offset() { return this.byteOffset; }
    slice(a, z) { return this.subarray(a, z); }
    equals(o) { return Buffer.compare(this, o) === 0; }
    compare(o, a = 0, z = o.length, c = 0, d = this.length) { return Buffer.compare(this.subarray(c, d), o.subarray(a, z)); }
    write(s, at, n, e) { if (typeof at === 'string') { e = at; at = n = undefined; } else if (typeof n === 'string') { e = n; n = undefined; } at ??= 0; const b = Buffer.from(s, e), m = Math.min(b.length, n ?? Infinity, this.length - at); this.set(b.subarray(0, m), at); return m; }
    copy(to, at = 0, a = 0, z = this.length) { const n = Math.max(0, Math.min(z - a, to.length - at, this.length - a)); to.set(this.subarray(a, a + n), at); return n; }
    fill(v, a = 0, z = this.length, e) { if (typeof a === 'string') { e = a; a = 0; z = this.length; } if (typeof v === 'number' || typeof v === 'boolean') return super.fill(+v, a, z); const b = Buffer.from(v, typeof z === 'string' ? z : e); if (typeof z === 'string') z = this.length; if (!b.length) return super.fill(0, a, z); for (let i = a; i < z; i++) this[i] = b[(i - a) % b.length]; return this; }
    _find(v, at, e, back) {
      if (typeof at === 'string') { e = at; at = undefined; }
      if (typeof v === 'number') return back ? super.lastIndexOf(v & 255, at ?? this.length - 1) : super.indexOf(v & 255, at);
      const b = Buffer.from(v, e), fits = i => { for (let k = 0; k < b.length; k++) if (this[i + k] !== b[k]) return false; return true; }, last = this.length - b.length;
      if (at < 0) at += this.length;
      if (back) { for (let i = Math.min(at ?? last, last); i >= 0; i--) if (fits(i)) return i; return -1; }
      if (!b.length) return Math.min(at ?? 0, this.length);
      for (let i = super.indexOf(b[0], at ?? 0); i >= 0 && i <= last; i = super.indexOf(b[0], i + 1)) if (fits(i)) return i;
      return -1;
    }
    indexOf(v, at, e) { return this._find(v, at, e, false); } lastIndexOf(v, at, e) { return this._find(v, at, e, true); } includes(v, at, e) { return this.indexOf(v, at, e) >= 0; }
    _swap(n) { if (this.length % n) throw new RangeError(`Buffer size must be a multiple of ${8 * n}-bits`); for (let i = 0; i < this.length; i += n) this.subarray(i, i + n).reverse(); return this; }
    swap16() { return this._swap(2); } swap32() { return this._swap(4); } swap64() { return this._swap(8); }
    readUIntBE(at, n) { this._in(at, n); let v = 0; for (let i = 0; i < n; i++) v = v * 256 + this[at + i]; return v; } readUIntLE(at, n) { this._in(at, n); let v = 0; for (let i = n - 1; i >= 0; i--) v = v * 256 + this[at + i]; return v; }
    readIntBE(at, n) { const v = this.readUIntBE(at, n), h = 2 ** (8 * n - 1); return v >= h ? v - 2 * h : v; } readIntLE(at, n) { const v = this.readUIntLE(at, n), h = 2 ** (8 * n - 1); return v >= h ? v - 2 * h : v; }
    writeUIntBE(v, at, n) { this._in(at, n); for (let i = n - 1; i >= 0; i--) { this[at + i] = v % 256; v = Math.floor(v / 256); } return at + n; } writeUIntLE(v, at, n) { this._in(at, n); for (let i = 0; i < n; i++) { this[at + i] = v % 256; v = Math.floor(v / 256); } return at + n; }
    writeIntBE(v, at, n) { return this.writeUIntBE(v < 0 ? v + 2 ** (8 * n) : v, at, n); } writeIntLE(v, at, n) { return this.writeUIntLE(v < 0 ? v + 2 ** (8 * n) : v, at, n); }
    _in(at, n) { if (!Number.isInteger(at) || at < 0 || at + n > this.length) throw fault('ERR_OUT_OF_RANGE', `The value of "offset" is out of range. Received ${at}`, RangeError); }
    static {
      for (const k of ['_find', '_swap', '_in']) Object.defineProperty(Bytes.prototype, k, { enumerable: false });
      const P = Bytes.prototype, set = (k, f) => { Object.defineProperty(P, k, { value: f, writable: true, configurable: true }); if (k.includes('UInt')) Object.defineProperty(P, k.replace('UInt', 'Uint'), { value: f, writable: true, configurable: true }); };
      for (const [k, n, view] of [['Int8', 1, 'Int8'], ['UInt8', 1, 'Uint8'], ['Int16', 2, 'Int16'], ['UInt16', 2, 'Uint16'], ['Int32', 4, 'Int32'], ['UInt32', 4, 'Uint32'], ['Float', 4, 'Float32'], ['Double', 8, 'Float64'], ['BigInt64', 8, 'BigInt64'], ['BigUInt64', 8, 'BigUint64']]) for (const e of n === 1 ? [''] : ['LE', 'BE']) {
        set(`read${k}${e}`, function (at = 0) { this._in(at, n); return new DataView(this.buffer, this.byteOffset)[`get${view}`](at, e === 'LE'); });
        set(`write${k}${e}`, function (v, at = 0) { this._in(at, n); new DataView(this.buffer, this.byteOffset)[`set${view}`](at, v, e === 'LE'); return at + n; });
      }
    }
  }
  const asBuffer = u => Object.setPrototypeOf(u, Bytes.prototype);
  function Buffer(x, e, n) { return typeof x === 'number' ? Buffer.alloc(x) : Buffer.from(x, e, n); }
  Buffer.prototype = Bytes.prototype;
  Object.setPrototypeOf(Buffer, Uint8Array);
  Object.defineProperty(Bytes.prototype, 'constructor', { value: Buffer, writable: true, configurable: true });
  Object.defineProperty(Buffer, Symbol.species, { get: () => Bytes });
  Object.assign(Buffer, {
    poolSize: 8192,
    from(x, e, n) {
      if (typeof x === 'string') { const k = enc(e); return asBuffer(sys.encode(k === 'utf8' ? x.toWellFormed() : x, k)); }
      if (x instanceof ArrayBuffer || typeof SharedArrayBuffer !== 'undefined' && x instanceof SharedArrayBuffer) return new Bytes(x, e, n);
      if (x?.type === 'Buffer' && Array.isArray(x.data)) return new Bytes(x.data);
      if (x === null || typeof x !== 'object') throw fault('ERR_INVALID_ARG_TYPE', `The first argument must be of type string or an instance of Buffer, ArrayBuffer, or Array or an Array-like Object. Received ${inspect(x)}`, TypeError);
      const v = x.valueOf?.(); if (v !== undefined && v !== x) return Buffer.from(v, e, n);
      return new Bytes(ArrayBuffer.isView(x) && !(x instanceof DataView) ? x : Array.from(x));
    },
    alloc(n, v, e) { if (typeof n !== 'number' || !(n >= 0)) throw fault('ERR_INVALID_ARG_TYPE', 'The "size" argument must be of type number', TypeError); const b = new Bytes(n); return v === undefined || v === 0 ? b : b.fill(v, 0, n, e); },
    allocUnsafe: n => Buffer.alloc(n), allocUnsafeSlow: n => Buffer.alloc(n),
    isBuffer: x => x instanceof Bytes, isEncoding: e => typeof e === 'string' && e.toLowerCase() in ENC,
    byteLength: (x, e) => typeof x === 'string' ? sys.encode(x.toWellFormed(), enc(e)).length : x.byteLength,
    compare(a, b) { const n = Math.min(a.length, b.length); for (let i = 0; i < n; i++) if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1; return Math.sign(a.length - b.length); },
    concat(all, n = all.reduce((s, b) => s + b.length, 0)) { const o = new Bytes(n); let at = 0; for (const b of all) { if (at >= n) break; o.set(b.subarray(0, n - at), at); at += b.length; } return o; },
  });
  make.buffer = () => ({ Buffer, SlowBuffer: Buffer, kMaxLength: 2 ** 31, constants: { MAX_LENGTH: 2 ** 31, MAX_STRING_LENGTH: 2 ** 29 }, Blob: globalThis.Blob, atob, btoa, isUtf8: b => sys.valid(bytes(b)), INSPECT_MAX_BYTES: 50 });

  // Keeps the start of a letter that a cut went through until the rest is there.
  function StringDecoder(e) { this.encoding = enc(e); this._rest = Buffer.alloc(0); }
  StringDecoder.prototype.write = function (b) {
    if (typeof b === 'string') return b;
    b = this._rest.length ? Buffer.concat([this._rest, bytes(b)]) : asBuffer(bytes(b).subarray());
    let n = b.length;
    if (this.encoding === 'utf8') { let i = n - 1, back = 0; while (i >= 0 && back < 3 && (b[i] & 0xc0) === 0x80) { i--; back++; } if (i >= 0) { const c = b[i], want = c >= 0xf0 ? 4 : c >= 0xe0 ? 3 : c >= 0xc0 ? 2 : 1; if (want > back + 1) n = i; } }
    else if (this.encoding === 'utf16le') { n -= n % 2; if (n >= 2 && (b[n - 1] & 0xfc) === 0xd8) n -= 2; }
    else if (this.encoding === 'base64' || this.encoding === 'base64url') n -= n % 3;
    this._rest = Buffer.from(b.subarray(n));
    return b.toString(this.encoding, 0, n);
  };
  StringDecoder.prototype.end = function (b) { const s = b ? this.write(b) : '', r = this._rest.toString(this.encoding); this._rest = Buffer.alloc(0); return s + r; };
  make.string_decoder = () => ({ StringDecoder });

  // ---- util ----

  const INSPECT = Symbol.for('nodejs.util.inspect.custom');
  const kindOf = x => Object.prototype.toString.call(x).slice(8, -1);
  function inspect(x, o = {}, old) {
    if (typeof o !== 'object' || o === null) o = { depth: old };
    const most = o.depth === null ? Infinity : o.depth ?? 2, seen = [];
    const quote = s => { const q = !s.includes("'") ? "'" : !s.includes('"') ? '"' : !s.includes('`') ? '`' : "'"; return q + s.replace(/[\\\n\r\t\b\f\v]/g, c => ({ '\\': '\\\\', '\n': '\\n', '\r': '\\r', '\t': '\\t', '\b': '\\b', '\f': '\\f', '\v': '\\v' })[c]).replace(q === "'" ? /'/g : /$^/, "\\'") + q; };
    const show = (v, d) => {
      if (typeof v === 'string') return quote(v);
      if (typeof v === 'bigint') return `${v}n`;
      if (Object.is(v, -0)) return '-0';
      if (v === null || typeof v !== 'object' && typeof v !== 'function') return String(v);
      if (typeof v[INSPECT] === 'function' && v[INSPECT] !== inspect) { const r = v[INSPECT](most - d, o, inspect); if (r !== v) return typeof r === 'string' ? r : show(r, d); }
      if (seen.includes(v)) return '[Circular *1]';
      const name = Object.getPrototypeOf(v) === null ? '[Object: null prototype]' : v.constructor?.name ?? '';
      const keys = Object.keys(v), sym = Object.getOwnPropertySymbols(v).filter(s => Object.prototype.propertyIsEnumerable.call(v, s));
      let head = '', body = [], open = '{', shut = '}', skip = 0;
      if (typeof v === 'function') { head = /^class\b/.test(Function.prototype.toString.call(v)) ? `[class ${v.name || '(anonymous)'}]` : `[${kindOf(v)}${v.name ? ': ' + v.name : ' (anonymous)'}]`; if (!keys.length) return head; }
      else if (v instanceof Error) { const s = String(v.stack ?? ''), t = `${v.name}: ${v.message}`; head = s.includes(v.message) && s.includes(v.name) ? s.trimEnd() : `${v.message ? t : v.name}${s ? '\n' + s.trimEnd() : ''}`; if (v.cause !== undefined && !keys.includes('cause')) body.push(`[cause]: ${show(v.cause, d + 1)}`); if (!keys.length && !body.length) return s ? head : `[${head}]`; }
      else if (v instanceof RegExp) return String(v); else if (v instanceof Date) return isNaN(v) ? 'Invalid Date' : v.toISOString();
      else if (v instanceof Promise) return 'Promise { ... }';
      else if (v instanceof Bytes) return `<Buffer${Array.from(v.subarray(0, 50), b => ' ' + b.toString(16).padStart(2, '0')).join('')}${v.length > 50 ? ` ... ${v.length - 50} more bytes` : ''}>`;
      if (d > most) return Array.isArray(v) ? '[Array]' : `[${name || 'Object'}]`;
      seen.push(v);
      if (Array.isArray(v) || ArrayBuffer.isView(v) && !(v instanceof DataView)) { [open, shut] = '[]'; if (name !== 'Array') head = `${name}(${v.length})`; const n = Math.min(v.length, o.maxArrayLength ?? 100); for (let i = 0; i < n; i++) body.push(i in v ? show(v[i], d + 1) : '<1 empty item>'); if (v.length > n) body.push(`... ${v.length - n} more items`); skip = v.length; }
      else if (v instanceof Map) { head = `Map(${v.size})`; for (const [k, x] of v) body.push(`${show(k, d + 1)} => ${show(x, d + 1)}`); }
      else if (v instanceof Set) { head = `Set(${v.size})`; for (const x of v) body.push(show(x, d + 1)); }
      else if (!head && name !== 'Object') head = name;
      for (const k of [...keys.slice(skip), ...sym]) { const p = Object.getOwnPropertyDescriptor(v, k); body.push(`${typeof k === 'symbol' ? `[${String(k)}]` : /^[\w$]+$/.test(k) ? k : quote(k)}: ${p.get ? p.set ? '[Getter/Setter]' : '[Getter]' : show(p.value, d + 1)}`); }
      seen.pop();
      const up = head ? head + ' ' : '', one = body.join(', ');
      if (!body.length) return `${up}${open}${shut}`;
      return body.reduce((n, b) => n + b.length + 2, 11 + head.length) <= 80 && !one.includes('\n') ? open === '[' ? `${up}[ ${one} ]` : `${up}{ ${one} }` : `${up}${open}\n${body.map(b => '  ' + b.replace(/\n/g, '\n  ')).join(',\n')}\n${shut}`;
    };
    return show(x, 0);
  }
  Object.assign(inspect, { custom: INSPECT, defaultOptions: {}, colors: {}, styles: {} });
  const format = (f, ...a) => {
    if (typeof f === 'string' && a.length) f = f.replace(/%[sdifjoOc%]/g, m => { if (m === '%%') return '%'; if (!a.length) return m; const x = a.shift(); switch (m) { case '%s': return typeof x === 'object' && x !== null ? inspect(x, { depth: 0 }) : typeof x === 'bigint' ? `${x}n` : String(x); case '%d': return typeof x === 'object' ? 'NaN' : String(Number(x)); case '%i': return String(parseInt(x)); case '%f': return String(parseFloat(x)); case '%j': try { return JSON.stringify(x); } catch { return '[Circular]'; } case '%c': return ''; default: return inspect(x, { depth: 4 }); } });
    return [f, ...a].map(x => typeof x === 'string' ? x : inspect(x)).join(' ');
  };
  const same = (a, b, strict = true, seen = new Map()) => {
    if (Object.is(a, b) || !strict && (a == b || a !== a && b !== b)) return true;
    if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return false;
    if (strict && Object.getPrototypeOf(a) !== Object.getPrototypeOf(b) || kindOf(a) !== kindOf(b)) return false;
    if (seen.get(a) === b) return true;
    seen.set(a, b);
    if (a instanceof Date && +a !== +b || a instanceof RegExp && String(a) !== String(b) || a instanceof Error && (a.message !== b.message || a.name !== b.name)) return false;
    if (a instanceof Map) { if (a.size !== b.size) return false; for (const [k, v] of a) if (!b.has(k) || !same(v, b.get(k), strict, seen)) return false; }
    if (a instanceof Set) { if (a.size !== b.size) return false; for (const v of a) if (!b.has(v) && ![...b].some(w => same(v, w, strict, new Map(seen)))) return false; }
    if (Array.isArray(a) && a.length !== b.length || ArrayBuffer.isView(a) && a.byteLength !== b.byteLength) return false;
    const k = Object.keys(a);
    return k.length === Object.keys(b).length && k.every(x => Object.hasOwn(b, x) && same(a[x], b[x], strict, seen));
  };
  const PROMISED = Symbol.for('nodejs.util.promisify.custom');
  const promisify = f => { if (f[PROMISED]) return f[PROMISED]; const g = function (...a) { return new Promise((yes, no) => f.call(this, ...a, (e, v) => e ? no(e) : yes(v))); }; return Object.setPrototypeOf(Object.defineProperties(g, Object.getOwnPropertyDescriptors(f)), Object.getPrototypeOf(f)); };
  promisify.custom = PROMISED;
  const view = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), Symbol.toStringTag).get;
  const types = { isPromise: x => x instanceof Promise, isRegExp: x => kindOf(x) === 'RegExp', isDate: x => kindOf(x) === 'Date', isNativeError: x => x instanceof Error, isMap: x => x instanceof Map, isSet: x => x instanceof Set, isWeakMap: x => x instanceof WeakMap, isWeakSet: x => x instanceof WeakSet, isArrayBuffer: x => x instanceof ArrayBuffer, isAnyArrayBuffer: x => ['ArrayBuffer', 'SharedArrayBuffer'].includes(kindOf(x)), isSharedArrayBuffer: x => kindOf(x) === 'SharedArrayBuffer', isArrayBufferView: ArrayBuffer.isView, isDataView: x => x instanceof DataView, isTypedArray: x => view.call(x) !== undefined, isUint8Array: x => view.call(x) === 'Uint8Array', isAsyncFunction: x => kindOf(x) === 'AsyncFunction', isGeneratorFunction: x => /GeneratorFunction$/.test(kindOf(x)), isGeneratorObject: x => kindOf(x) === 'Generator', isProxy: () => false, isBoxedPrimitive: x => typeof x === 'object' && x !== null && ['Number', 'String', 'Boolean', 'Symbol', 'BigInt'].includes(kindOf(x)), isSymbolObject: x => typeof x === 'object' && kindOf(x) === 'Symbol', isNumberObject: x => typeof x === 'object' && kindOf(x) === 'Number', isStringObject: x => typeof x === 'object' && kindOf(x) === 'String', isBooleanObject: x => typeof x === 'object' && kindOf(x) === 'Boolean' };
  make.util = () => ({
    inspect, format, formatWithOptions: (_, ...a) => format(...a), inherits, promisify, types, TextEncoder, TextDecoder, isDeepStrictEqual: (a, b) => same(a, b),
    callbackify: f => function (...a) { const cb = a.pop(); f.apply(this, a).then(v => tick(cb, null, v), e => tick(cb, e ?? new Error('Rejected without a reason'))); },
    deprecate: f => f, debuglog: () => Object.assign(() => {}, { enabled: false }), debug: () => Object.assign(() => {}, { enabled: false }), stripVTControlCharacters: s => s.replace(/\u001b\[[0-9;?]*[ -/]*[@-~]|\u001b\][^\u0007]*\u0007/g, ''), toUSVString: s => String(s).toWellFormed(), styleText: (_, s) => s, aborted: s => new Promise(r => s.aborted ? r() : s.addEventListener('abort', () => r(), { once: true })),
    isArray: Array.isArray, isRegExp: types.isRegExp, isDate: types.isDate, isError: x => x instanceof Error, isFunction: x => typeof x === 'function', isObject: x => typeof x === 'object' && x !== null, isString: x => typeof x === 'string', isNumber: x => typeof x === 'number', isBoolean: x => typeof x === 'boolean', isUndefined: x => x === undefined, isNull: x => x === null, isNullOrUndefined: x => x == null, isBuffer: Buffer.isBuffer, isPrimitive: x => x === null || typeof x !== 'object' && typeof x !== 'function', _extend: Object.assign, getSystemErrorName: n => NUMBERS[-n],
  });

  // ---- assert ----

  make.assert = () => {
    class AssertionError extends Error { constructor(o) { super(o.message ?? `${inspect(o.actual)} ${o.operator} ${inspect(o.expected)}`); Object.assign(this, { name: 'AssertionError', code: 'ERR_ASSERTION', actual: o.actual, expected: o.expected, operator: o.operator, generatedMessage: !o.message }); } }
    const say = (ok, actual, expected, operator, message) => { if (!ok) throw message instanceof Error ? message : new AssertionError({ actual, expected, operator, message }); };
    const assert = (v, m) => say(v, v, true, '==', m ?? 'The expression evaluated to a falsy value');
    const fits = (e, want) => { if (!want) return true; if (want instanceof RegExp) return want.test(String(e)); if (typeof want === 'function') return want.prototype !== undefined && e instanceof want || !Error.isPrototypeOf(want) && want.call({}, e) === true; return Object.keys(want).every(k => want[k] instanceof RegExp && typeof e[k] === 'string' ? want[k].test(e[k]) : same(e[k], want[k])); };
    Object.assign(assert, {
      AssertionError, ok: assert, equal: (a, b, m) => say(a == b || a !== a && b !== b, a, b, '==', m), notEqual: (a, b, m) => say(a != b, a, b, '!=', m), strictEqual: (a, b, m) => say(Object.is(a, b), a, b, 'strictEqual', m), notStrictEqual: (a, b, m) => say(!Object.is(a, b), a, b, 'notStrictEqual', m),
      deepEqual: (a, b, m) => say(same(a, b, false), a, b, 'deepEqual', m), deepStrictEqual: (a, b, m) => say(same(a, b), a, b, 'deepStrictEqual', m), notDeepEqual: (a, b, m) => say(!same(a, b, false), a, b, 'notDeepEqual', m), notDeepStrictEqual: (a, b, m) => say(!same(a, b), a, b, 'notDeepStrictEqual', m),
      fail: (m = 'Failed') => say(false, undefined, undefined, 'fail', m), ifError(e) { if (e != null) throw e; }, match: (s, r, m) => say(r.test(s), s, r, 'match', m), doesNotMatch: (s, r, m) => say(!r.test(s), s, r, 'doesNotMatch', m),
      throws(f, want, m) { let e, bad = false; try { f(); } catch (x) { e = x; bad = true; } say(bad, undefined, want, 'throws', typeof want === 'string' ? want : m ?? 'Missing expected exception.'); if (typeof want !== 'string' && !fits(e, want)) throw e; }, doesNotThrow: f => f(),
      async rejects(p, want) { let e, bad = false; try { await (typeof p === 'function' ? p() : p); } catch (x) { e = x; bad = true; } say(bad, undefined, want, 'rejects', 'Missing expected rejection.'); if (!fits(e, want)) throw e; }, async doesNotReject(p) { await (typeof p === 'function' ? p() : p); },
    });
    assert.strict = Object.assign((v, m) => assert(v, m), assert, { equal: assert.strictEqual, notEqual: assert.notStrictEqual, deepEqual: assert.deepStrictEqual, notDeepEqual: assert.notDeepStrictEqual });
    assert.strict.strict = assert.strict;
    return assert;
  };
  make['assert/strict'] = () => need('assert').strict;

  // ---- path ----

  const text = (x, name = 'path') => { if (typeof x !== 'string') throw fault('ERR_INVALID_ARG_TYPE', `The "${name}" argument must be of type string. Received ${inspect(x)}`, TypeError); return x; };
  // Drive letters and backslashes only matter for the Windows kind, which programs also use here to look at such paths.
  const paths = win => {
    const sep = win ? '\\' : '/', cut = win ? /[\\/]/ : /\//, isSep = c => c === '/' || win && c === '\\';
    const split = p => { const m = win ? /^([a-zA-Z]:|[\\/]{2}[^\\/]+[\\/]+[^\\/]+)?([\\/])?/.exec(p) : /^()?(\/)?/.exec(p); return [m[1] ?? '', m[2] ?? '', p.slice(m[0].length)]; };
    const tidy = (s, abs) => { const o = []; for (const x of s.split(cut)) if (x === '..') { if (o.length && o.at(-1) !== '..') o.pop(); else if (!abs) o.push(x); } else if (x && x !== '.') o.push(x); return o.join(sep); };
    const P = {
      sep, delimiter: win ? ';' : ':',
      isAbsolute: p => { text(p); return win ? /^([a-zA-Z]:)?[\\/]/.test(p) : p[0] === '/'; },
      normalize(p) { text(p); if (!p) return '.'; const [d, r, s] = split(p); let t = tidy(s, !!r); if (!t && !r) t = '.'; if (t && isSep(p.at(-1)) && s) t += sep; return d.replace(/\//g, sep) + (r && sep) + t; },
      join: (...a) => { a.forEach(x => text(x)); const s = a.filter(Boolean).join(sep); return s ? P.normalize(s) : '.'; },
      resolve(...a) { let d = '', r = '', t = ''; for (let i = a.length - 1; i >= -1 && !(r && (d || !win)); i--) { const p = i < 0 ? win ? 'C:\\' : proc.cwd() : text(a[i], `paths[${i}]`); if (!p) continue; const [x, y, s] = split(p); if (x && d && x.toLowerCase() !== d.toLowerCase()) continue; d ||= x; if (!r) { t = s + sep + t; r = y && sep; } } return d + r + tidy(t, !!r) || '.'; },
      dirname(p) { text(p); const [d, r, s] = split(p); const t = s.replace(win ? /[\\/]+$/ : /\/+$/, ''), i = Math.max(t.lastIndexOf('/'), win ? t.lastIndexOf('\\') : -1); return i < 0 ? d + r || '.' : i === 0 && r ? d + r + (win ? '' : r) : d + r + t.slice(0, i); },
      basename(p, x) { text(p); let t = split(p)[2].replace(win ? /[\\/]+$/ : /\/+$/, ''); t = t.slice(Math.max(t.lastIndexOf('/'), win ? t.lastIndexOf('\\') : -1) + 1); return x && t !== x && t.endsWith(x) ? t.slice(0, -x.length) : t; },
      extname(p) { const b = P.basename(p), i = b.lastIndexOf('.'); return i <= 0 || /^\.+$/.test(b) && b.length < 3 ? '' : b.slice(i); },
      relative(a, b) { a = P.resolve(a); b = P.resolve(b); const k = s => win ? s.toLowerCase() : s; if (k(a) === k(b)) return ''; if (win && k(split(a)[0]) !== k(split(b)[0])) return b; const x = split(a)[2].split(sep).filter(Boolean), y = split(b)[2].split(sep).filter(Boolean); let i = 0; while (i < x.length && i < y.length && k(x[i]) === k(y[i])) i++; return [...x.slice(i).map(() => '..'), ...y.slice(i)].join(sep); },
      parse(p) { const [d, r] = split(p), base = P.basename(p), ext = P.extname(p), dir = P.dirname(p); return { root: d + r, dir: dir === '.' && !/^\.[\\/]/.test(p) ? '' : dir === '//' ? '/' : dir, base, ext, name: ext ? base.slice(0, -ext.length) : base }; },
      format: o => { const dir = o.dir || o.root || '', base = o.base ?? `${o.name ?? ''}${o.ext && o.ext[0] !== '.' ? '.' : ''}${o.ext ?? ''}`; return !dir ? base : dir === o.root ? dir + base : dir + sep + base; },
      toNamespacedPath: p => p, matchesGlob: (p, g) => sys.glob(p, g),
    };
    return P;
  };
  make.path = () => { const p = paths(false); p.posix = p; p.win32 = paths(true); p.win32.win32 = p.win32; p.win32.posix = p; return p; };
  make['path/posix'] = () => need('path').posix; make['path/win32'] = () => need('path').win32;

  // ---- url ----

  make.url = () => {
    const path = u => { u = typeof u === 'string' ? new URL(u) : u; if (u.protocol !== 'file:') throw fault('ERR_INVALID_URL_SCHEME', 'The URL must be of scheme file', TypeError); return decodeURIComponent(u.pathname); };
    const O = ['protocol', 'slashes', 'auth', 'host', 'port', 'hostname', 'hash', 'search', 'query', 'pathname', 'path', 'href'];
    class Url { constructor() { for (const k of O) this[k] = null; } }
    const parse = (s, query) => {
      if (typeof s !== 'string') return s;
      const u = new Url(), m = /^([a-zA-Z][\w+.-]*:)?(\/\/)?(?:([^/?#@]*)@)?([^/?#]*)?([^?#]*)(\?[^#]*)?(#.*)?$/s.exec(s.trim());
      if (m[1]) u.protocol = m[1].toLowerCase();
      let rest = m[5] ?? '';
      if (m[2]) { u.slashes = true; if (m[3]) u.auth = decodeURIComponent(m[3]); const h = /^(.*?)(?::(\d*))?$/.exec(m[4] ?? ''); u.hostname = h[1].replace(/^\[(.*)\]$/, '$1').toLowerCase(); u.port = h[2] || null; u.host = (m[4] ?? '').toLowerCase(); if (!rest && /^(https?|ftp|wss?):$/.test(u.protocol ?? '')) rest = '/'; } else rest = (m[3] ? m[3] + '@' : '') + (m[4] ?? '') + rest;
      u.pathname = rest || null; u.search = m[6] ?? (query ? '' : null); u.query = query ? { ...need('querystring').parse((m[6] ?? '').slice(1)) } : m[6]?.slice(1) ?? null; u.hash = m[7] ?? null; u.path = u.pathname || u.search ? (u.pathname ?? '') + (u.search ?? '') : null; u.href = form(u);
      return u;
    };
    const form = u => { if (typeof u === 'string') return u; if (u instanceof URL) return u.href; const p = u.protocol ? u.protocol.replace(/:?$/, ':') : '', host = u.host ?? (u.hostname ? (u.hostname.includes(':') ? `[${u.hostname}]` : u.hostname) + (u.port ? ':' + u.port : '') : ''), q = u.search ?? (u.query && typeof u.query === 'object' ? need('querystring').stringify(u.query) : u.query ?? ''); return p + (u.slashes || /^(https?|ftp|file|wss?):$/.test(p) ? '//' : '') + (u.auth ? encodeURIComponent(u.auth).replace('%3A', ':') + '@' : '') + host + (u.pathname ?? '') + (q ? q.replace(/^\??/, '?') : '') + (u.hash ? u.hash.replace(/^#?/, '#') : ''); };
    return { URL, URLSearchParams, Url, parse, format: form, resolve: (a, b) => { const u = new URL(b, new URL(a, 'resolve://')); return u.protocol === 'resolve:' ? u.pathname + u.search + u.hash : u.href; }, fileURLToPath: path, pathToFileURL: p => { const u = new URL('file:///'); u.pathname = need('path').resolve(p).replace(/%/g, '%25').replace(/\\/g, '%5C').replace(/\n/g, '%0A').replace(/\?/g, '%3F').replace(/#/g, '%23'); return u; }, domainToASCII: d => new URL('http://' + d).hostname, urlToHttpOptions: u => ({ protocol: u.protocol, hostname: u.hostname.replace(/^\[(.*)\]$/, '$1'), port: u.port ? +u.port : undefined, path: u.pathname + u.search, href: u.href, hash: u.hash, search: u.search, pathname: u.pathname, auth: u.username ? `${decodeURIComponent(u.username)}:${decodeURIComponent(u.password)}` : undefined }) };
  };
  make.querystring = () => {
    const un = s => { try { return decodeURIComponent(s.replace(/\+/g, ' ')); } catch { return s; } }, esc = s => encodeURIComponent(s);
    const parse = (s, a = '&', b = '=') => { const o = Object.create(null); for (const p of (s ?? '').split(a)) if (p) { const i = p.indexOf(b), k = un(i < 0 ? p : p.slice(0, i)), v = i < 0 ? '' : un(p.slice(i + b.length)); o[k] = k in o ? [o[k], v].flat() : v; } return o; };
    const stringify = (o, a = '&', b = '=') => Object.entries(o ?? {}).flatMap(([k, v]) => [v].flat().map(x => esc(k) + b + esc(x === null || typeof x === 'object' || x === undefined ? '' : String(x)))).join(a);
    return { parse, stringify, decode: parse, encode: stringify, escape: esc, unescape: un };
  };

  // ---- streams ----

  function Stream(o) { EventEmitter.call(this, o); }
  inherits(Stream, EventEmitter);
  const size = (s, c) => s.objectMode ? 1 : c.length;
  const destroy = function (e, cb) {
    const r = this._readableState, w = this._writableState;
    if (this.destroyed) { cb?.(e); return this; }
    this.destroyed = true;
    if (r) r.destroyed = true; if (w) w.destroyed = true;
    if (e) this.errored = e;
    this._destroy(e ?? null, x => { x = x ?? e; tick(() => { cb?.(x); if (x) this.emit('error', x); if (!this._closed) { this._closed = this.closed = true; this.emit('close'); } }); });
    return this;
  };
  function Readable(o = {}) {
    if (!(this instanceof Readable)) return new Readable(o);
    Stream.call(this, o);
    readable(this, o);
  }
  const readable = (s, o) => {
    s._readableState = { buffer: [], length: 0, flowing: null, ended: false, endEmitted: false, reading: false, asked: false, told: false, objectMode: !!(o.objectMode || o.readableObjectMode), highWaterMark: o.readableHighWaterMark ?? o.highWaterMark ?? (o.objectMode || o.readableObjectMode ? 16 : 65536), decoder: null, encoding: null, pipes: [], destroyed: false };
    s.readable = true; s.destroyed ??= false;
    if (o.encoding) s.setEncoding(o.encoding);
    if (typeof o.read === 'function') s._read = o.read;
    if (typeof o.destroy === 'function') s._destroy = o.destroy;
    s._auto = o.autoDestroy !== false;
    if (o.signal) o.signal.addEventListener('abort', () => s.destroy(o.signal.reason), { once: true });
  };
  inherits(Readable, Stream);
  const more = s => { const r = s._readableState; if (r.reading || r.ended || s.destroyed || r.length >= r.highWaterMark && r.length) return; r.reading = true; try { s._read(r.highWaterMark); } catch (e) { s.destroy(e); } };
  const flow = s => { const r = s._readableState; if (r.asked) return; r.asked = true; tick(() => { r.asked = false; pour(s); }); };
  const pour = s => {
    const r = s._readableState;
    for (;;) {
      if (s.destroyed) return;
      if (!r.flowing) { if ((r.length || r.ended) && !r.told && s.listenerCount('readable')) { r.told = true; s.emit('readable'); } if (r.ended && !r.length) finish(s); else if (s.listenerCount('readable')) more(s); return; }
      if (r.length) { const c = take(r); more(s); s.emit('data', c); continue; }
      if (r.ended) return finish(s);
      more(s);
      if (!r.length) return;
    }
  };
  const take = r => { r.told = false; const c = r.buffer.shift(); r.length -= size(r, c); return c; };
  const finish = s => { const r = s._readableState; if (r.endEmitted || !r.flowing && !r.drained && !s.listenerCount('readable') && r.flowing !== null) return; if (!r.flowing && !s.listenerCount('readable')) return; r.endEmitted = true; s.readable = false; s.readableEnded = true; s.emit('end'); if (s._auto && (!s._writableState || s._writableState.finished)) s.destroy(); else if (s._writableState && s.allowHalfOpen === false) s.end(); };
  Object.assign(Readable.prototype, {
    destroy, _destroy(e, cb) { cb(e); }, _read() {},
    push(c, e) {
      const r = this._readableState;
      r.reading = false;
      if (c === null) { if (!r.ended) { r.ended = true; const t = r.decoder?.end(); if (t) { r.buffer.push(t); r.length += t.length; } flow(this); } return false; }
      if (r.ended) { this.destroy(fault('ERR_STREAM_PUSH_AFTER_EOF', 'stream.push() after EOF')); return false; }
      if (!r.objectMode) { if (typeof c === 'string') c = r.decoder ? c : Buffer.from(c, e); else if (!(c instanceof Bytes)) c = Buffer.from(c); if (r.decoder) c = r.decoder.write(c); if (!c.length) { flow(this); return true; } }
      r.buffer.push(c); r.length += size(r, c); r.told = false;
      flow(this);
      return r.length < r.highWaterMark;
    },
    unshift(c, e) { const r = this._readableState; if (!r.objectMode && typeof c === 'string' && !r.decoder) c = Buffer.from(c, e); r.buffer.unshift(c); r.length += size(r, c); r.told = false; flow(this); },
    read(n) {
      const r = this._readableState;
      if (n === 0) { more(this); return null; }
      if (!r.length) { if (r.ended) { r.drained = true; if (this.listenerCount('readable')) tick(() => finish(this)); } else more(this); return null; }
      let c;
      if (r.objectMode) c = take(r);
      else {
        if (n !== undefined && n > r.length && !r.ended) { r.told = false; more(this); return null; }
        const all = r.decoder ? r.buffer.join('') : r.buffer.length === 1 ? r.buffer[0] : Buffer.concat(r.buffer);
        c = n === undefined || n >= all.length ? all : all.slice(0, n);
        const left = all.slice(c.length);
        r.buffer = left.length ? [left] : []; r.length = left.length; r.told = false;
      }
      flow(this);
      if (!r.flowing && this.listenerCount('data')) this.emit('data', c);
      return c;
    },
    setEncoding(e) { const r = this._readableState; r.decoder = new StringDecoder(e); r.encoding = enc(e); if (r.length) { const s = r.decoder.write(Buffer.concat(r.buffer)); r.buffer = s ? [s] : []; r.length = s.length; } return this; },
    on(k, f) { EventEmitter.prototype.on.call(this, k, f); return this._heard(k); }, once(k, f) { EventEmitter.prototype.once.call(this, k, f); return this._heard(k); },
    _heard(k) { const r = this._readableState; if (k === 'data') { if (r.flowing !== false && !this.listenerCount('readable')) this.resume(); } else if (k === 'readable') { r.flowing = false; r.told = false; flow(this); } return this; },
    resume() { const r = this._readableState; if (!this.listenerCount('readable')) { r.flowing = true; } flow(this); return this; },
    pause() { this._readableState.flowing = false; return this; }, isPaused() { return this._readableState.flowing === false; },
    pipe(to, o) {
      const r = this._readableState, data = c => { if (to.write(c) === false) { this.pause(); to.once('drain', wake); } }, wake = () => this.resume(), done = () => to.end(), shut = () => this.unpipe(to);
      r.pipes.push({ to, data, wake, done, shut });
      this.on('data', data); if (o?.end !== false && to !== proc.stdout && to !== proc.stderr) this.once('end', done); to.once('close', shut);
      to.emit('pipe', this);
      this.resume();
      return to;
    },
    unpipe(to) { const r = this._readableState; for (const p of r.pipes.filter(p => !to || p.to === to)) { this.removeListener('data', p.data); this.removeListener('end', p.done); p.to.removeListener('drain', p.wake); p.to.removeListener('close', p.shut); p.to.emit('unpipe', this); } r.pipes = to ? r.pipes.filter(p => p.to !== to) : []; if (!r.pipes.length && !this.listenerCount('data')) r.flowing = false; return this; },
    async *[Symbol.asyncIterator]() {
      let wake; const go = () => wake?.(), bad = e => { this._bad = e; go(); };
      this.on('readable', go); this.on('end', go); this.on('close', go); this.on('error', bad);
      try { for (;;) { const c = this.read(); if (c !== null) { yield c; continue; } if (this._bad ?? this.errored) throw this._bad ?? this.errored; if (this._readableState.endEmitted || this.destroyed) return; await new Promise(r => { wake = r; }); } }
      finally { this.removeListener('readable', go); this.removeListener('end', go); this.removeListener('close', go); this.removeListener('error', bad); this.destroy(); }
    },
    async toArray() { const v = []; for await (const x of this) v.push(x); return v; },
  });
  Readable.prototype.addListener = Readable.prototype.on;
  Object.defineProperties(Readable.prototype, { readableFlowing: { get() { return this._readableState.flowing; } }, readableLength: { get() { return this._readableState.length; } }, readableObjectMode: { get() { return this._readableState.objectMode; } }, readableHighWaterMark: { get() { return this._readableState.highWaterMark; } }, readableEncoding: { get() { return this._readableState.encoding; } } });
  Readable.from = (x, o) => {
    if (typeof x === 'string' || x instanceof Uint8Array) x = [x];
    const it = x[Symbol.asyncIterator]?.() ?? x[Symbol.iterator]();
    const s = new Readable({ objectMode: true, ...o, async read() { try { const { value, done } = await it.next(); this.push(done ? null : await value); } catch (e) { this.destroy(e); } } });
    return s;
  };
  function Writable(o = {}) {
    if (!(this instanceof Writable)) return new Writable(o);
    Stream.call(this, o);
    writable(this, o);
  }
  const writable = (s, o) => {
    s._writableState = { queue: [], length: 0, busy: false, ending: false, ended: false, finished: false, needDrain: false, corked: 0, objectMode: !!(o.objectMode || o.writableObjectMode), highWaterMark: o.writableHighWaterMark ?? o.highWaterMark ?? (o.objectMode || o.writableObjectMode ? 16 : 65536), decodeStrings: o.decodeStrings !== false, defaultEncoding: 'utf8', destroyed: false };
    s.writable = true; s.destroyed ??= false; s._auto ??= o.autoDestroy !== false;
    for (const k of ['write', 'writev', 'final', 'destroy']) if (typeof o[k] === 'function') s['_' + k] = o[k];
  };
  inherits(Writable, Stream);
  const drain = s => {
    const w = s._writableState;
    if (w.busy || w.corked || s.destroyed) return;
    if (!w.queue.length) {
      if (w.needDrain && !w.ending) { w.needDrain = false; s.emit('drain'); }
      if (w.ending && !w.closing && !w.queue.length) { w.closing = true; const done = e => { if (e) return s.destroy(e); w.finished = true; s.writableFinished = true; tick(() => { for (const f of w.after ?? []) f(); s.emit('finish'); if (s._auto && (!s._readableState || s._readableState.endEmitted)) s.destroy(); }); }; if (s._final) { try { s._final(done); } catch (e) { s.destroy(e); } } else done(); }
      return;
    }
    w.busy = true;
    const all = s._writev && w.queue.length > 1 ? w.queue.splice(0) : [w.queue.shift()];
    let now = true;
    const did = e => { w.busy = false; for (const x of all) w.length -= size(w, x.chunk); const tell = () => { for (const x of all) x.cb?.(e ?? null); }; if (e) { now ? tick(tell) : tell(); return s.destroy(e); } if (now) tick(() => { tell(); drain(s); }); else { tell(); drain(s); } };
    try { if (all.length > 1) s._writev(all.map(x => ({ chunk: x.chunk, encoding: x.encoding })), did); else s._write(all[0].chunk, all[0].encoding, did); } catch (e) { did(e); }
    now = false;
  };
  const writes = {
    destroy, _destroy(e, cb) { cb(e); }, _write(c, e, cb) { if (this._writev) this._writev([{ chunk: c, encoding: e }], cb); else cb(fault('ERR_METHOD_NOT_IMPLEMENTED', 'The _write() method is not implemented')); },
    write(c, e, cb) {
      const w = this._writableState;
      if (typeof e === 'function') { cb = e; e = undefined; }
      if (c === null) throw fault('ERR_STREAM_NULL_VALUES', 'May not write null values to stream', TypeError);
      if (w.ending || this.destroyed) { const x = w.ending ? fault('ERR_STREAM_WRITE_AFTER_END', 'write after end') : fault('ERR_STREAM_DESTROYED', 'Cannot call write after a stream was destroyed'); tick(() => { cb?.(x); if (w.ending) this.destroy(x); }); return false; }
      e ||= w.defaultEncoding;
      if (!w.objectMode) { if (typeof c === 'string') { if (w.decodeStrings) { c = Buffer.from(c, e); e = 'buffer'; } } else if (c instanceof Uint8Array) { if (!(c instanceof Bytes)) c = Buffer.from(c); e = 'buffer'; } else throw fault('ERR_INVALID_ARG_TYPE', `The "chunk" argument must be of type string or an instance of Buffer. Received ${inspect(c)}`, TypeError); }
      w.queue.push({ chunk: c, encoding: e, cb }); w.length += size(w, c);
      const ok = w.length < w.highWaterMark;
      if (!ok) w.needDrain = true;
      drain(this);
      return ok;
    },
    end(c, e, cb) {
      const w = this._writableState;
      if (typeof c === 'function') { cb = c; c = undefined; } else if (typeof e === 'function') { cb = e; e = undefined; }
      if (c !== undefined && c !== null) this.write(c, e);
      if (cb) { if (w.finished) tick(cb); else (w.after ??= []).push(cb); }
      if (!w.ending) { w.ending = w.ended = true; this.writable = false; this.writableEnded = true; w.corked = 0; tick(() => drain(this)); }
      return this;
    },
    cork() { this._writableState.corked++; }, uncork() { const w = this._writableState; if (w.corked && !--w.corked) drain(this); }, setDefaultEncoding(e) { this._writableState.defaultEncoding = enc(e); return this; },
  };
  Object.assign(Writable.prototype, writes);
  const has = { writableLength: { get() { return this._writableState.length; } }, writableObjectMode: { get() { return this._writableState.objectMode; } }, writableHighWaterMark: { get() { return this._writableState.highWaterMark; } }, writableNeedDrain: { get() { return this._writableState.needDrain; } }, writableCorked: { get() { return this._writableState.corked; } } };
  Object.defineProperties(Writable.prototype, has);
  Object.defineProperty(Writable, Symbol.hasInstance, { value(x) { return Function.prototype[Symbol.hasInstance].call(this, x) || this === Writable && !!x?._writableState && x instanceof Stream; } });
  function Duplex(o = {}) { if (!(this instanceof Duplex)) return new Duplex(o); Stream.call(this, o); this.allowHalfOpen = o.allowHalfOpen !== false; readable(this, o); writable(this, o); }
  inherits(Duplex, Readable);
  for (const k in writes) if (k !== '_destroy' && k !== 'destroy') Duplex.prototype[k] = writes[k];
  Object.defineProperties(Duplex.prototype, has);
  Duplex.from = x => Readable.from(x);
  function Transform(o = {}) { if (!(this instanceof Transform)) return new Transform(o); Duplex.call(this, o); if (typeof o.transform === 'function') this._transform = o.transform; if (typeof o.flush === 'function') this._flush = o.flush; }
  inherits(Transform, Duplex);
  Object.assign(Transform.prototype, {
    _transform() { throw fault('ERR_METHOD_NOT_IMPLEMENTED', 'The _transform() method is not implemented'); },
    _write(c, e, cb) { this._transform(c, e, (x, d) => { if (x) return cb(x); if (d !== undefined && d !== null) this.push(d); const r = this._readableState; if (r.length < r.highWaterMark || !r.length) cb(); else this._go = cb; }); },
    _read() { const f = this._go; this._go = null; f?.(); this._readableState.reading = false; },
    _final(cb) { if (!this._flush) { this.push(null); return cb(); } this._flush((e, d) => { if (e) return cb(e); if (d !== undefined && d !== null) this.push(d); this.push(null); cb(); }); },
  });
  function PassThrough(o) { if (!(this instanceof PassThrough)) return new PassThrough(o); Transform.call(this, o); }
  inherits(PassThrough, Transform);
  PassThrough.prototype._transform = (c, e, cb) => cb(null, c);
  const finished = (s, o, cb) => {
    if (typeof o === 'function') { cb = o; o = {}; }
    const r = s._readableState && o?.readable !== false, w = s._writableState && o?.writable !== false;
    let over = false;
    const end = e => { if (over) return; over = true; off(); cb.call(s, e ?? undefined); }, look = () => { if ((!r || s._readableState.endEmitted) && (!w || s._writableState.finished)) end(); };
    const shut = () => { look(); if (!over) end(s.errored ?? fault('ERR_STREAM_PREMATURE_CLOSE', 'Premature close')); };
    const off = () => { s.removeListener('end', look); s.removeListener('finish', look); s.removeListener('close', shut); s.removeListener('error', end); };
    s.on('end', look); s.on('finish', look); s.on('close', shut); s.on('error', end);
    if (s._closed) tick(shut); else tick(look);
    return off;
  };
  const pipeline = (...all) => {
    const cb = typeof all.at(-1) === 'function' && all.length > 1 && all.at(-1).length <= 2 && !all.at(-1)[Symbol.asyncIterator] ? all.pop() : () => {};
    const list = all.flat();
    if (list.at(-1)?.end === false && !list.at(-1).write) list.pop();
    let last = list[0], left, over = false;
    if (typeof last === 'function') last = last();
    if (!(last instanceof Stream)) last = Readable.from(last);
    const v = [last];
    for (const x of list.slice(1)) { if (typeof x === 'function') { const r = x(last); if (r?.[Symbol.asyncIterator]) { last = Readable.from(r); if (x === list.at(-1)) last.resume(); } else { left = r; last = null; break; } } else { last.pipe(x); last = x; } v.push(last); }
    let n = v.length + (left ? 1 : 0);
    const did = e => { if (over) return; if (e) { over = true; for (const s of v) s.destroy(); return cb(e); } if (!--n) { over = true; cb(null); } };
    v.forEach((s, i) => finished(s, { readable: i < v.length - 1 || !!left, writable: i > 0 }, did));
    left?.then(() => did(), did);
    return last;
  };
  make.stream = () => Object.assign(Stream, { Stream, Readable, Writable, Duplex, Transform, PassThrough, finished, pipeline, addAbortSignal: (g, s) => { g.addEventListener('abort', () => s.destroy(g.reason), { once: true }); return s; }, isReadable: s => !!s?.readable, isWritable: s => !!s?.writable, promises: { finished: (s, o) => new Promise((yes, no) => finished(s, o ?? {}, e => e ? no(e) : yes())), pipeline: (...a) => new Promise((yes, no) => pipeline(...a, e => e ? no(e) : yes())) } });
  make['stream/promises'] = () => need('stream').promises;
  Stream.prototype.pipe = Readable.prototype.pipe;

  // ---- what goes on outside ----
  // A child, a socket or anything else that src/node.rs looks after has a number, and `event` brings what happens to it.

  const live = new Map();
  let numbers = 0;
  const hold = (f, ref = true) => { const n = ++numbers; live.set(n, { ext: who(), f, ref }); return n; };
  const refs = (o, n) => { o.ref = () => { const l = live.get(n); if (l) l.ref = true; return o; }; o.unref = () => { const l = live.get(n); if (l) l.ref = false; return o; }; };
  // Bytes that come in, as a stream, and one that takes them.
  const incoming = o => new Readable({ ...o, read() {} });
  const outgoing = n => new Writable({ decodeStrings: true, write(c, _, cb) { const id = hold(k => { live.delete(id); cb(k === 'bad' ? fault('EPIPE', 'write EPIPE') : null); }); sys.write(n, c, id); }, final(cb) { sys.shut(n); cb(); }, destroy(e, cb) { sys.shut(n); cb(e); } });

  // ---- child_process ----

  make.child_process = () => {
    const kinds = (s, ipc) => { let v = s ?? 'pipe'; if (typeof v === 'string') v = [v, v, v]; v = Array.from({ length: Math.max(3, v.length) }, (_, i) => v[i] ?? (i < 3 ? 'pipe' : 'ignore')); if (ipc && !v.includes('ipc')) v.push('ipc'); return v.map(x => typeof x === 'object' ? x.fd ?? 'pipe' : x === 'overlapped' ? 'pipe' : x); };
    const plan = (file, args, o) => {
      text(file, 'file');
      if (o.shell) { args = ['-c', [file, ...args].join(' ')]; file = typeof o.shell === 'string' ? o.shell : '/bin/sh'; }
      const env = {}; for (const [k, v] of Object.entries(o.env ?? proc.env)) if (v !== undefined) env[k] = String(v);
      return { file, args: args.map(String), cwd: o.cwd ? o.cwd instanceof URL ? need('url').fileURLToPath(o.cwd) : String(o.cwd) : undefined, env, detached: !!o.detached, argv0: o.argv0 };
    };
    const split = (args, o) => Array.isArray(args) ? [args, o ?? {}] : [[], args ?? o ?? {}];
    function ChildProcess() { EventEmitter.call(this); }
    inherits(ChildProcess, EventEmitter);
    Object.assign(ChildProcess.prototype, {
      kill(sig = 'SIGTERM') { const s = typeof sig === 'number' ? sig : need('os').constants.signals[sig]; if (s === undefined) throw fault('ERR_UNKNOWN_SIGNAL', `Unknown signal: ${sig}`, TypeError); if (!this.pid || this.exitCode !== null || this.signalCode !== null) return false; const ok = sys.kill(this.pid, s); if (ok && s) this.killed = true; return ok; },
      send(m, h, o, cb) { cb = [h, o, cb].find(x => typeof x === 'function'); if (!this.connected) { const e = fault('ERR_IPC_CHANNEL_CLOSED', 'Channel closed'); if (cb) tick(cb, e); else tick(() => this.emit('error', e)); return false; } sys.ipc(this._n, JSON.stringify(m)); if (cb) tick(cb, null); return true; },
      disconnect() { if (this.connected) { this.connected = false; sys.unipc(this._n); tick(() => this.emit('disconnect')); } },
      [Symbol.dispose]() { this.kill(); },
    });
    const spawn = (file, args, o) => {
      [args, o] = split(args, o);
      const c = new ChildProcess(), p = plan(file, args, o), stdio = kinds(o.stdio, o._ipc);
      Object.assign(c, { exitCode: null, signalCode: null, killed: false, connected: false, spawnfile: p.file, spawnargs: [o.argv0 ?? p.file, ...p.args] });
      let open = 1, clock;
      const over = () => { if (!--open) { live.delete(n); c.emit('close', c.exitCode, c.signalCode); } };
      const outs = {};
      const n = c._n = hold((k, v) => {
        switch (k) {
          case 'out': case 'err': if (v === null) { outs[k].push(null); outs[k].once('close', over); outs[k].destroyed && over(); if (outs[k]._readableState.flowing === null) outs[k].resume(); } else if (!outs[k].destroyed) outs[k].push(asBuffer(v)); break;
          case 'ipc': if (v === null) { if (c.connected) { c.connected = false; c.emit('disconnect'); } over(); } else c.emit('message', JSON.parse(v), undefined); break;
          case 'exit': { v = +v; if (clock) forget(clock); const s = v >= 256 ? v - 256 : 0; if (s) c.signalCode = Object.entries(need('os').constants.signals).find(x => x[1] === s)?.[0] ?? 'SIGKILL'; else c.exitCode = v; c.stdin?.destroy(); c.emit('exit', c.exitCode, c.signalCode); over(); }
        }
      });
      refs(c, n);
      let pid;
      try { pid = sys.spawn(n, JSON.stringify({ ...p, stdio: stdio.map(x => x === 'pipe' ? 'pipe' : x === 'ignore' ? 'ignore' : x === 'ipc' ? 'ipc' : x === 'inherit' ? 'inherit' : `${x}`), node: p.file === proc.execPath })); }
      catch (e) { live.delete(n); e.syscall = `spawn ${file}`; e.path = file; e.spawnargs = p.args; e.message = `spawn ${file} ${e.code}`; c.stdin = stdio[0] === 'pipe' ? new Writable({ write(_, __, cb) { cb(); } }) : null; c.stdout = stdio[1] === 'pipe' ? incoming() : null; c.stderr = stdio[2] === 'pipe' ? incoming() : null; c.stdio = [c.stdin, c.stdout, c.stderr]; tick(() => { c.exitCode = e.errno ?? -2; c.emit('error', e); c.stdout?.push(null); c.stderr?.push(null); c.emit('close', c.exitCode, null); }); return c; }
      c.pid = pid;
      c.stdin = stdio[0] === 'pipe' ? outgoing(n) : null;
      for (const [i, k, name] of [[1, 'out', 'stdout'], [2, 'err', 'stderr']]) c[name] = stdio[i] === 'pipe' ? (open++, outs[k] = incoming()) : null;
      c.stdio = [c.stdin, c.stdout, c.stderr];
      if (stdio.includes('ipc')) { open++; c.connected = true; c.channel = { ref() {}, unref() {} }; }
      if (o.timeout) clock = later(who(), false, () => c.kill(o.killSignal), o.timeout, []);
      o.signal?.addEventListener('abort', () => { c.kill(o.killSignal); c.emit('error', o.signal.reason); }, { once: true });
      tick(() => c.emit('spawn'));
      return c;
    };
    const gather = (c, o, name, cb) => {
      const out = [], err = [], most = o.maxBuffer ?? 1 << 20, dec = o.encoding === 'buffer' || o.encoding === null ? b => b : b => b.toString(o.encoding ?? 'utf8');
      let n = 0, bad;
      for (const [s, v] of [[c.stdout, out], [c.stderr, err]]) s?.on('data', b => { n += b.length; if (n > most) { bad ??= fault('ERR_CHILD_PROCESS_STDIO_MAXBUFFER', 'stdout maxBuffer length exceeded', RangeError); c.kill(); } else v.push(b); });
      c.once('error', e => { bad = e; });
      c.once('close', (code, signal) => { const a = dec(Buffer.concat(out)), b = dec(Buffer.concat(err)); if (!bad && (code || signal)) bad = Object.assign(new Error(`Command failed: ${name}\n${b}`), { code, killed: c.killed, signal, cmd: name }); if (bad) Object.assign(bad, { stdout: a, stderr: b }); cb?.(bad ?? null, a, b); });
      return c;
    };
    const execFile = (file, args, o, cb) => { if (typeof args === 'function') { cb = args; args = []; o = {}; } else if (typeof o === 'function') { cb = o; o = undefined; } [args, o] = split(args, o); return gather(spawn(file, args, o), o, [file, ...args].join(' '), cb); };
    const exec = (cmd, o, cb) => { if (typeof o === 'function') { cb = o; o = {}; } o ??= {}; return gather(spawn(cmd, [], { ...o, shell: o.shell || true }), o, cmd, cb); };
    const both = f => { Object.defineProperty(f, PROMISED, { value: (...a) => { let c; const p = new Promise((yes, no) => { c = f(...a, (e, stdout, stderr) => e ? no(e) : yes({ stdout, stderr })); }); p.child = c; return p; } }); return f; };
    const spawnSync = (file, args, o) => {
      [args, o] = split(args, o);
      const p = plan(file, args, o), io = kinds(o.stdio), dec = b => b === null ? null : o.encoding && o.encoding !== 'buffer' ? asBuffer(b).toString(o.encoding) : asBuffer(b);
      try {
        const [pid, code, out, err] = sys.spawnSync(JSON.stringify({ ...p, stdio: io, node: p.file === proc.execPath, timeout: o.timeout ?? 0 }), o.input === undefined ? undefined : typeof o.input === 'string' ? Buffer.from(o.input) : bytes(o.input));
        const signal = code >= 256 ? Object.entries(need('os').constants.signals).find(x => x[1] === code - 256)?.[0] ?? 'SIGKILL' : null, a = dec(io[1] === 'pipe' ? out : null), b = dec(io[2] === 'pipe' ? err : null);
        return { pid, output: [null, a, b], stdout: a, stderr: b, status: signal ? null : code, signal };
      } catch (error) { error.syscall = `spawnSync ${file}`; error.path = file; error.message = `spawnSync ${file} ${error.code}`; return { error, status: null, signal: null, output: null, pid: 0, stdout: null, stderr: null }; }
    };
    const check = (r, name) => { if (r.error) throw r.error; if (r.status || r.signal) throw Object.assign(new Error(`Command failed: ${name}${r.stderr?.length ? '\n' + r.stderr : ''}`), r); return r.stdout; };
    return {
      ChildProcess, spawn, exec: both(exec), execFile: both(execFile), spawnSync,
      execFileSync: (file, args, o) => { [args, o] = split(args, o); return check(spawnSync(file, args, o), [file, ...args].join(' ')); }, execSync: (cmd, o = {}) => check(spawnSync(cmd, [], { ...o, shell: o.shell || true }), cmd),
      fork: (file, args, o) => { [args, o] = split(args, o); return spawn(o.execPath ?? proc.execPath, [...o.execArgv ?? proc.execArgv, file instanceof URL ? need('url').fileURLToPath(file) : file, ...args], { ...o, shell: false, stdio: o.stdio ?? (o.silent ? 'pipe' : ['inherit', 'inherit', 'inherit']), _ipc: true }); },
    };
  };

  // ---- net ----

  make.net = () => {
    function Socket(o = {}) {
      if (!(this instanceof Socket)) return new Socket(o);
      Duplex.call(this, { ...o, allowHalfOpen: o.allowHalfOpen ?? false, decodeStrings: true });
      this.connecting = false; this.bytesRead = this.bytesWritten = 0;
    }
    inherits(Socket, Duplex);
    const take = (s, n) => { s._n = n; refs(s, n); };
    const news = s => (k, v) => {
      switch (k) {
        case 'open': s.connecting = false; [s.remoteAddress, s.remotePort, s.localPort] = JSON.parse(v); s.emit('connect'); s.emit('ready'); { const q = s._wait; s._wait = null; q?.(); } break;
        case 'out': if (v === null) { s.push(null); if (s._readableState.flowing === null && !s.listenerCount('readable')) s.resume(); } else { s.bytesRead += v.length; s._fresh?.(); if (!s.destroyed) s.push(asBuffer(v)); } break;
        case 'bad': { const [code, m] = JSON.parse(v); s.destroy(Object.assign(fault(code, s._to?.path ? `${m} ${s._to.path}` : code === 'ENOTFOUND' ? `getaddrinfo ENOTFOUND ${s._to?.host}` : `${m} ${s._to?.host ?? '127.0.0.1'}:${s._to?.port}`), { syscall: 'connect', address: s._to?.host ?? s._to?.path, port: s._to?.port })); }
      }
    };
    Object.assign(Socket.prototype, {
      connect(...a) {
        const cb = typeof a.at(-1) === 'function' ? a.pop() : undefined;
        if (Array.isArray(a[0])) a = a[0];
        const o = this._to = typeof a[0] === 'object' ? a[0] : typeof a[0] === 'string' && isNaN(a[0]) ? { path: a[0] } : { port: +a[0], host: a[1] };
        if (cb) this.once('connect', cb);
        this.connecting = true;
        take(this, hold(news(this)));
        sys.connect(this._n, o.path, o.host ?? 'localhost', o.port ?? 0);
        return this;
      },
      _write(c, _, cb) { if (this.connecting) { this._wait = () => this._write(c, _, cb); return; } this.bytesWritten += c.length; this._fresh?.(); const id = hold(k => { live.delete(id); cb(k === 'bad' ? fault('EPIPE', 'write EPIPE') : null); }); sys.write(this._n, c, id); },
      _final(cb) { if (this.connecting) { this._wait = () => this._final(cb); return; } if (this._n) sys.shut(this._n); cb(); },
      _destroy(e, cb) { if (this._clock) forget(this._clock); if (this._n) { sys.close(this._n); live.delete(this._n); } this._wait = null; cb(e); },
      setTimeout(ms, cb) { if (this._clock) forget(this._clock); this._fresh = undefined; if (cb) this.once('timeout', cb); if (ms) (this._fresh = () => { if (this._clock) forget(this._clock); this._clock = later(who(), false, () => this.emit('timeout'), ms, []); this._clock.unref(); })(); return this; },
      setNoDelay() { return this; }, setKeepAlive() { return this; }, address() { return { port: this.localPort, address: '127.0.0.1', family: 'IPv4' }; }, ref() { return this; }, unref() { return this; },
    });
    Object.defineProperty(Socket.prototype, 'readyState', { get() { return this.connecting ? 'opening' : this.destroyed ? 'closed' : 'open'; } });
    function Server(o, f) { if (!(this instanceof Server)) return new Server(o, f); EventEmitter.call(this); if (typeof o === 'function') f = o; if (f) this.on('connection', f); this.listening = false; this._all = new Set(); }
    inherits(Server, EventEmitter);
    Object.assign(Server.prototype, {
      listen(...a) {
        const cb = typeof a.at(-1) === 'function' ? a.pop() : undefined, o = typeof a[0] === 'object' && a[0] ? a[0] : typeof a[0] === 'string' && isNaN(a[0]) ? { path: a[0] } : { port: +a[0] || 0, host: typeof a[1] === 'string' ? a[1] : undefined };
        if (cb) this.once('listening', cb);
        const n = this._n = hold((k, v) => { if (k !== 'peer') return; const s = new Socket(), id = hold(news(s)); take(s, id); sys.accept(id, +v); this._all.add(s); s.once('close', () => { this._all.delete(s); this._over?.(); }); this.emit('connection', s); });
        refs(this, n);
        try { this._at = sys.listen(n, o.path, o.host ?? '127.0.0.1', o.port ?? 0); } catch (e) { live.delete(n); tick(() => this.emit('error', e)); return this; }
        this.listening = true;
        tick(() => this.emit('listening'));
        return this;
      },
      address() { return this._at === undefined ? null : typeof this._at === 'string' ? this._at : { port: this._at, address: '127.0.0.1', family: 'IPv4' }; },
      close(cb) { if (cb) this.once('close', cb); if (this._n) { sys.close(this._n); live.delete(this._n); } this.listening = false; this._over = () => { if (!this._all.size) { this._over = null; tick(() => this.emit('close')); } }; this._over(); return this; },
      getConnections(cb) { tick(cb, null, this._all.size); },
    });
    const isIP = s => /^(\d{1,3}\.){3}\d{1,3}$/.test(s) && s.split('.').every(x => x < 256) ? 4 : /^[\da-f:.]+$/i.test(s) && s.includes(':') && URL.canParse(`http://[${s}]`) ? 6 : 0;
    const connect = (...a) => new Socket(typeof a[0] === 'object' ? a[0] : {}).connect(...a);
    return { Socket, Stream: Socket, Server, connect, createConnection: connect, createServer: (o, f) => new Server(o, f), isIP, isIPv4: s => isIP(s) === 4, isIPv6: s => isIP(s) === 6 };
  };
  make.dns = () => { const lookup = (h, o, cb) => { if (typeof o === 'function') { cb = o; o = {}; } const n = hold((k, v) => { live.delete(n); if (k === 'bad') return cb(Object.assign(fault('ENOTFOUND', `getaddrinfo ENOTFOUND ${h}`), { hostname: h, syscall: 'getaddrinfo' })); const all = JSON.parse(v).map(address => ({ address, family: address.includes(':') ? 6 : 4 })).filter(a => !o?.family || a.family === o.family); o?.all ? cb(null, all) : cb(null, all[0]?.address, all[0]?.family); }); sys.lookup(n, h); }; return { lookup, promises: { lookup: (h, o) => new Promise((yes, no) => lookup(h, o ?? {}, (e, a, f) => e ? no(e) : yes(o?.all ? a : { address: a, family: f }))) }, setDefaultResultOrder() {} }; };
  make['dns/promises'] = () => need('dns').promises;

  // ---- http, for asking other computers. There is no server here. ----

  const http = scheme => {
    const { Agent, IncomingMessage, ClientRequest } = need('_http');
    const request = (u, o, cb) => { if (typeof u === 'string') u = new URL(u); if (typeof o === 'function') { cb = o; o = {}; } const q = u instanceof URL ? { ...need('url').urlToHttpOptions(u), ...o } : { ...u, ...typeof o === 'object' ? o : {} }; return new ClientRequest(scheme, q, cb); };
    return { request, get: (...a) => { const r = request(...a); r.end(); return r; }, Agent, globalAgent: new Agent(), IncomingMessage, ClientRequest, METHODS: ['DELETE', 'GET', 'HEAD', 'OPTIONS', 'PATCH', 'POST', 'PUT'], STATUS_CODES: { 200: 'OK', 201: 'Created', 204: 'No Content', 301: 'Moved Permanently', 302: 'Found', 304: 'Not Modified', 400: 'Bad Request', 401: 'Unauthorized', 403: 'Forbidden', 404: 'Not Found', 429: 'Too Many Requests', 500: 'Internal Server Error', 502: 'Bad Gateway', 503: 'Service Unavailable' }, createServer() { throw fault('ERR_NOT_HERE', 'Extensions can\'t run a web server here'); } };
  };
  make._http = () => {
    function Agent(o) { EventEmitter.call(this); this.options = o ?? {}; }
    inherits(Agent, EventEmitter); Agent.prototype.destroy = () => {};
    function IncomingMessage() { Readable.call(this, { read() {} }); }
    inherits(IncomingMessage, Readable);
    function ClientRequest(scheme, o, cb) {
      Writable.call(this, { write: (c, _, done) => { this._body.push(c); done(); }, final: done => { this._go(); done(); }, autoDestroy: false });
      this._body = []; this._o = o; this._heads = {};
      const port = o.port && +o.port !== (scheme === 'https' ? 443 : 80) ? ':' + o.port : '';
      this.method = (o.method ?? 'GET').toUpperCase(); this.path = o.path ?? '/'; this.host = o.hostname ?? (o.host ?? 'localhost').replace(/:\d+$/, ''); this.protocol = scheme + ':';
      this._url = `${scheme}://${this.host.includes(':') ? `[${this.host}]` : this.host}${port}${this.path}`;
      for (const [k, v] of Object.entries(o.headers ?? {})) if (v !== undefined) this.setHeader(k, v);
      if (o.auth) this.setHeader('authorization', 'Basic ' + Buffer.from(o.auth).toString('base64'));
      if (cb) this.once('response', cb);
      if (o.timeout) this.setTimeout(o.timeout);
      o.signal?.addEventListener('abort', () => this.destroy(o.signal.reason), { once: true });
    }
    inherits(ClientRequest, Writable);
    Object.assign(ClientRequest.prototype, {
      setHeader(k, v) { this._heads[k.toLowerCase()] = [v].flat().map(String); return this; }, getHeader(k) { const v = this._heads[k.toLowerCase()]; return v?.length === 1 ? v[0] : v; }, removeHeader(k) { delete this._heads[k.toLowerCase()]; }, hasHeader(k) { return k.toLowerCase() in this._heads; }, getHeaders() { return Object.fromEntries(Object.keys(this._heads).map(k => [k, this.getHeader(k)])); }, flushHeaders() {}, setNoDelay() {}, setSocketKeepAlive() {},
      setTimeout(ms, cb) { if (cb) this.once('timeout', cb); if (this._clock) forget(this._clock); if (ms) this._clock = later(who(), false, () => this.emit('timeout'), ms, []); return this; },
      abort() { this.destroy(); }, _destroy(e, cb) { if (this._clock) forget(this._clock); if (this._n) { live.delete(this._n); sys.close(this._n); } if (!e && !this.res) e = fault('ECONNRESET', 'socket hang up'); this.res?.destroy(e); cb(this.res ? null : e); },
      _go() {
        const n = this._n = hold((k, v) => {
          if (k === 'bad') { live.delete(n); this._n = 0; const [code, m] = JSON.parse(v); return this.destroy(fault(code, m)); }
          if (k === 'open') {
            if (this._clock) forget(this._clock);
            const r = this.res = new IncomingMessage(), h = JSON.parse(v);
            Object.assign(r, { statusCode: h.status, statusMessage: h.reason, httpVersion: '1.1', headers: {}, rawHeaders: h.heads.flat(), req: this, url: '', socket: { encrypted: this.protocol === 'https:', remoteAddress: this.host }, trailers: {}, complete: false, setTimeout() {} });
            for (const [a, b] of h.heads) { const i = a.toLowerCase(); if (i === 'set-cookie') (r.headers[i] ??= []).push(b); else r.headers[i] = i in r.headers ? `${r.headers[i]}, ${b}` : b; }
            if (!this.emit('response', r)) r.resume();
          } else if (v === null) { live.delete(n); this._n = 0; this.res.complete = true; this.res.push(null); this.destroy(); } else if (!this.res.destroyed) this.res.push(asBuffer(v));
        });
        sys.http(n, JSON.stringify({ url: this._url, method: this.method, heads: Object.entries(this._heads).flatMap(([k, v]) => v.map(x => [k, x])), loose: this._o.rejectUnauthorized === false }), Buffer.concat(this._body));
      },
    });
    ClientRequest.prototype.destroy = function (e) { if (this.res && !e) { this.destroyed = true; this.res.once('close', () => this.emit('close')); return this; } return destroy.call(this, e); };
    return { Agent, IncomingMessage, ClientRequest };
  };
  make.http = () => http('http'); make.https = () => http('https');
  class Headers {
    #m = new Map();
    constructor(x) { if (x) for (const [k, v] of x[Symbol.iterator] ? x : Object.entries(x)) this.append(k, v); }
    append(k, v) { k = k.toLowerCase(); this.#m.set(k, this.#m.has(k) ? `${this.#m.get(k)}, ${v}` : String(v)); } set(k, v) { this.#m.set(k.toLowerCase(), String(v)); } get(k) { return this.#m.get(k.toLowerCase()) ?? null; } has(k) { return this.#m.has(k.toLowerCase()); } delete(k) { this.#m.delete(k.toLowerCase()); } forEach(f) { this.#m.forEach((v, k) => f(v, k, this)); } entries() { return this.#m.entries(); } keys() { return this.#m.keys(); } values() { return this.#m.values(); } [Symbol.iterator]() { return this.#m.entries(); }
  }
  class Response {
    constructor(body, o = {}) { this._b = body ?? ''; this.status = o.status ?? 200; this.statusText = o.statusText ?? ''; this.headers = new Headers(o.headers); this.url = o.url ?? ''; this.redirected = !!o.redirected; this.bodyUsed = false; }
    get ok() { return this.status >= 200 && this.status < 300; }
    get body() { return this._b instanceof Readable ? this._b : Readable.from([Buffer.from(this._b)]); }
    async _all() { this.bodyUsed = true; if (!(this._b instanceof Readable)) return Buffer.from(this._b); const v = []; for await (const c of this._b) v.push(c); return Buffer.concat(v); }
    async text() { return (await this._all()).toString(); } async json() { return JSON.parse(await this.text()); } async arrayBuffer() { const b = await this._all(); return b.buffer.slice(b.byteOffset, b.byteOffset + b.length); } async bytes() { return new Uint8Array(await this.arrayBuffer()); }
  }
  const fetch = async (u, o = {}) => {
    let url = new URL(String(u?.url ?? u)), method = (o.method ?? 'GET').toUpperCase(), body = o.body;
    const heads = new Headers(o.headers);
    if (body instanceof URLSearchParams) { body = body.toString(); if (!heads.has('content-type')) heads.set('content-type', 'application/x-www-form-urlencoded;charset=UTF-8'); } else if (typeof body === 'string' && !heads.has('content-type')) heads.set('content-type', 'text/plain;charset=UTF-8');
    for (let n = 0; ; n++) {
      o.signal?.throwIfAborted();
      const r = await new Promise((yes, no) => { const q = need(url.protocol.slice(0, -1)).request(url, { method, headers: Object.fromEntries(heads), signal: o.signal }, yes); q.on('error', e => no(o.signal?.aborted ? o.signal.reason : Object.assign(new TypeError('fetch failed'), { cause: e }))); if (body != null) q.write(typeof body === 'string' ? body : Buffer.from(body)); q.end(); });
      if (![301, 302, 303, 307, 308].includes(r.statusCode) || !r.headers.location || o.redirect === 'manual') return new Response(r, { status: r.statusCode, statusText: r.statusMessage, headers: r.headers, url: url.href, redirected: n > 0 });
      r.resume();
      if (o.redirect === 'error' || n >= 20) throw new TypeError('fetch failed');
      const next = new URL(r.headers.location, url);
      // What proves who someone is stays with the site it is for.
      if (next.origin !== url.origin) { heads.delete('authorization'); heads.delete('cookie'); }
      if (r.statusCode === 303 || r.statusCode < 303 && method === 'POST') { method = 'GET'; body = undefined; heads.delete('content-type'); heads.delete('content-length'); }
      url = next;
    }
  };

  // ---- files ----

  const C = { F_OK: 0, X_OK: 1, W_OK: 2, R_OK: 4, O_RDONLY: 0, O_WRONLY: 1, O_RDWR: 2, O_APPEND: 8, O_CREAT: 512, O_TRUNC: 1024, O_EXCL: 2048, S_IFMT: 61440, S_IFREG: 32768, S_IFDIR: 16384, S_IFLNK: 40960, COPYFILE_EXCL: 1, COPYFILE_FICLONE: 2, UV_FS_COPYFILE_EXCL: 1 };
  make.fs = () => {
    const at = p => { if (p instanceof URL) p = need('url').fileURLToPath(p); else if (p instanceof Uint8Array) p = asBuffer(p).toString(); text(p); if (p.includes('\0')) throw fault('ERR_INVALID_ARG_VALUE', 'The argument \'path\' must be a string without null bytes', TypeError); return p; };
    const opt = o => typeof o === 'string' ? { encoding: o } : o ?? {}, dec = (b, e) => e && e !== 'buffer' ? asBuffer(b).toString(e) : asBuffer(b), raw = (d, e) => typeof d === 'string' ? Buffer.from(d, e) : ArrayBuffer.isView(d) || d instanceof ArrayBuffer ? bytes(d) : Buffer.from(String(d));
    const FL = { r: 0, 'r+': 2, rs: 0, w: 1537, wx: 3585, 'w+': 1538, 'wx+': 3586, a: 521, ax: 2569, 'a+': 522, as: 521 }, flag = f => typeof f === 'number' ? f : FL[f ?? 'r'] ?? (() => { throw fault('ERR_INVALID_ARG_VALUE', `The argument 'flags' is invalid. Received '${f}'`, TypeError); })();
    const mode = (m, or) => m === undefined || m === null ? or : typeof m === 'string' ? parseInt(m, 8) : m;
    class Kind { constructor(m) { Object.defineProperty(this, '_k', { value: m & C.S_IFMT }); } isFile() { return this._k === C.S_IFREG; } isDirectory() { return this._k === C.S_IFDIR; } isSymbolicLink() { return this._k === C.S_IFLNK; } isFIFO() { return this._k === 4096; } isSocket() { return this._k === 49152; } isCharacterDevice() { return this._k === 8192; } isBlockDevice() { return this._k === 24576; } }
    class Stats extends Kind { constructor(v, big) { super(v[2]); ['dev', 'ino', 'mode', 'nlink', 'uid', 'gid', 'size', 'blksize', 'blocks'].forEach((k, i) => { this[k] = big ? BigInt(v[i]) : v[i]; }); ['atime', 'mtime', 'ctime', 'birthtime'].forEach((k, i) => { const ms = v[9 + i]; this[k + 'Ms'] = big ? BigInt(Math.floor(ms)) : ms; if (big) this[k + 'Ns'] = BigInt(Math.floor(ms * 1e6)); this[k] = new Date(ms); }); } }
    class Dirent extends Kind { constructor(name, m, dir) { super(m); this.name = name; this.parentPath = this.path = dir; } }
    const stat = link => (p, o) => { try { return new Stats(sys.stat(at(p), link), o?.bigint); } catch (e) { if (o?.throwIfNoEntry === false && e.code === 'ENOENT') return undefined; throw e; } };
    const list = (d, o, base = d) => { o = opt(o); const v = []; for (const [n, m] of sys.readdir(d)) { v.push(o.withFileTypes ? new Dirent(n, m, d) : d === base ? n : need('path').relative(base, `${d}/${n}`)); if (o.recursive && (m & C.S_IFMT) === C.S_IFDIR) v.push(...list(`${d}/${n}`, o, base)); } return v; };
    const S = {
      readFile: (p, o) => { o = opt(o); return dec(typeof p === 'number' ? all(p) : sys.readFile(at(p)), o.encoding); },
      writeFile: (p, d, o) => { o = opt(o); const b = raw(d, o.encoding); if (typeof p === 'number') { put(p, b); return; } const fd = sys.open(at(p), flag(o.flag ?? 'w'), mode(o.mode, 0o666)); try { put(fd, b); } finally { sys.closeFd(fd); } },
      appendFile: (p, d, o) => S.writeFile(p, d, { ...opt(o), flag: opt(o).flag ?? 'a' }),
      stat: stat(false), lstat: stat(true), fstat: (fd, o) => new Stats(sys.fstat(fd), o?.bigint), access: (p, m = 0) => sys.access(at(p), m),
      readdir: (p, o) => list(at(p), o), mkdir: (p, o) => sys.mkdir(at(p), !!o?.recursive, mode(typeof o === 'object' ? o?.mode : o, 0o777)) ?? undefined, mkdtemp: p => sys.mkdtemp(p),
      rm: (p, o) => { try { sys.rm(at(p), !!o?.recursive, !!o?.force); } catch (e) { if (e.code === 'EISDIR') e.code = 'ERR_FS_EISDIR'; throw e; } }, unlink: p => sys.unlink(at(p)), rmdir: (p, o) => o?.recursive ? sys.rm(at(p), true, false) : sys.rmdir(at(p)), rename: (a, b) => sys.rename(at(a), at(b)),
      copyFile: (a, b, m = 0) => sys.copy(at(a), at(b), !!(m & 1)), cp: (a, b, o) => { const go = (x, y) => { const s = S.lstat(x); if (o?.filter && !o.filter(x, y)) return; if (s.isDirectory()) { if (!o?.recursive) throw fault('ERR_FS_EISDIR', `Recursive option not enabled, cannot copy a directory: ${x}`); S.mkdir(y, { recursive: true }); for (const n of S.readdir(x)) go(`${x}/${n}`, `${y}/${n}`); } else if (s.isSymbolicLink()) S.symlink(S.readlink(x), y); else if (o?.force !== false || !S.exists(y)) S.copyFile(x, y); }; go(at(a), at(b)); },
      realpath: p => sys.realpath(at(p)), readlink: p => sys.readlink(at(p)), symlink: (a, b) => sys.symlink(at(a), at(b)), link: (a, b) => sys.link(at(a), at(b)), chmod: (p, m) => sys.chmod(at(p), mode(m)), chown() {}, lchown() {}, fchmod() {},
      utimes: (p, a, m) => { const s = x => x instanceof Date ? +x / 1000 : +x; sys.utimes(at(p), s(a), s(m)); }, truncate: (p, n = 0) => { const fd = sys.open(at(p), C.O_RDWR, 0); try { sys.truncate(fd, n); } finally { sys.closeFd(fd); } }, ftruncate: (fd, n = 0) => sys.truncate(fd, n),
      open: (p, f, m) => sys.open(at(p), flag(f), mode(m, 0o666)), close: fd => sys.closeFd(fd), fsync: fd => sys.sync(fd), fdatasync: fd => sys.sync(fd),
      read: (fd, b, o, n, pos) => { if (o !== null && typeof o === 'object') ({ offset: o, length: n, position: pos } = o); o ??= 0; n ??= b.byteLength - o; const got = sys.read(fd, n, pos === null || pos === undefined ? -1 : Number(pos)); bytes(b).set(got, o); return got.length; },
      write: (fd, d, a, n, pos) => { let b; if (typeof d === 'string') { b = Buffer.from(d, n); pos = a; } else { if (a !== null && typeof a === 'object') ({ offset: a, length: n, position: pos } = a); a ??= 0; b = bytes(d).subarray(a, a + (n ?? d.byteLength - a)); } return sys.writeFd(fd, b, pos === null || pos === undefined ? -1 : Number(pos)); },
      exists: p => { try { sys.access(at(p), 0); return true; } catch { return false; } },
    };
    const all = fd => { const v = []; for (;;) { const b = sys.read(fd, 65536, -1); if (!b.length) return Buffer.concat(v); v.push(asBuffer(b)); } };
    const put = (fd, b) => { for (let n = 0; n < b.length;) n += sys.writeFd(fd, b.subarray(n), -1); };
    const fs = { constants: C, ...C, Stats, Dirent, promises: { constants: C } };
    for (const k in S) {
      fs[k + 'Sync'] = S[k];
      if (k === 'exists') { fs.exists = (p, cb) => { const r = S.exists(p); later(who(), false, cb, 0, [r]); }; Object.defineProperty(fs.exists, PROMISED, { value: async p => S.exists(p) }); continue; }
      // The work is short, so it is done at once and told about later.
      fs[k] = (...a) => { const cb = a.pop(); if (typeof cb !== 'function') throw fault('ERR_INVALID_ARG_TYPE', 'The "cb" argument must be of type function', TypeError); let r; try { r = [null, S[k](...a)]; if (k === 'read' || k === 'write') r.push(a[1]); } catch (e) { if (String(e.code).startsWith('ERR_')) throw e; r = [e]; } later(who(), false, cb, 0, r); };
      if (!['open', 'close', 'read', 'write', 'fstat', 'ftruncate', 'fsync', 'fdatasync', 'fchmod'].includes(k)) fs.promises[k] = (...a) => new Promise((yes, no) => { try { const r = S[k](...a); later(who(), false, yes, 0, [r]); } catch (e) { later(who(), false, no, 0, [e]); } });
    }
    fs.realpathSync.native = fs.realpathSync; fs.realpath.native = fs.realpath;
    fs.promises.writeFile = async (p, d, o) => { if (d?.[Symbol.asyncIterator]) { const v = []; for await (const c of d) v.push(raw(c)); d = Buffer.concat(v); } S.writeFile(p?.fd ?? p, d, o); };
    fs.promises.open = async (p, f, m) => { const fd = S.open(p, f, m); return { fd, close: async () => S.close(fd), read: async (b, ...a) => ({ bytesRead: S.read(fd, b, ...a), buffer: b }), write: async (d, ...a) => ({ bytesWritten: S.write(fd, d, ...a), buffer: d }), readFile: async o => S.readFile(fd, o), writeFile: async (d, o) => S.writeFile(fd, d, o), appendFile: async (d, o) => S.writeFile(fd, d, o), stat: async o => S.fstat(fd, o), truncate: async n => S.ftruncate(fd, n), sync: async () => S.fsync(fd), async [Symbol.asyncDispose]() { S.close(fd); } }; };
    fs.readv = undefined; fs.rmdirSync = S.rmdir;
    fs.opendirSync = p => { const v = list(at(p), { withFileTypes: true }); return { path: p, readSync: () => v.shift() ?? null, read: async () => v.shift() ?? null, closeSync() {}, close: async () => {}, async *[Symbol.asyncIterator]() { yield* v; } }; };
    fs.promises.opendir = async p => fs.opendirSync(p);
    fs.createReadStream = (p, o) => {
      o = opt(o); let fd = o.fd ?? null, pos = o.start ?? -1, left = (o.end ?? Infinity) - (o.start ?? 0) + 1;
      const shut = () => { if (fd !== null && o.autoClose !== false) { sys.closeFd(fd); } fd = null; };
      const open = s => { if (fd === null) { fd = S.open(p, o.flags ?? 'r'); s.fd = fd; s.emit('open', fd); s.emit('ready'); } }, early = s => later(who(), false, () => { try { if (!s.destroyed) open(s); } catch (e) { s.destroy(e); } }, 0, []);
      const s = new Readable({ highWaterMark: o.highWaterMark ?? 65536, encoding: o.encoding, read(n) { try { open(this); const b = left > 0 ? sys.read(fd, Math.min(n, left), pos) : []; if (pos >= 0) pos += b.length; left -= b.length; this.bytesRead += b.length; later(null, false, () => { if (!this.destroyed) this.push(b.length ? asBuffer(b) : null); }, 0, []); } catch (e) { this.destroy(e); } }, destroy(e, cb) { shut(); cb(e); } });
      early(s); s.path = p; s.bytesRead = 0; s.close = cb => s.destroy(null, cb); return s;
    };
    fs.createWriteStream = (p, o) => {
      o = opt(o); let fd = o.fd ?? null, pos = o.start ?? -1;
      const open = s => { if (fd === null) { fd = S.open(p, o.flags ?? 'w', o.mode); s.fd = fd; s.emit('open', fd); s.emit('ready'); } };
      const s = new Writable({ highWaterMark: o.highWaterMark ?? 65536, write(c, _, cb) { try { open(this); for (let n = 0; n < c.length;) { const k = sys.writeFd(fd, c.subarray(n), pos); n += k; if (pos >= 0) pos += k; } this.bytesWritten += c.length; cb(); } catch (e) { cb(e); } }, final(cb) { try { open(this); cb(); } catch (e) { cb(e); } }, destroy(e, cb) { if (fd !== null && o.autoClose !== false) sys.closeFd(fd); fd = null; cb(e); } });
      later(who(), false, () => { try { if (!s.destroyed) open(s); } catch (e) { s.destroy(e); } }, 0, []); s.path = p; s.bytesWritten = 0; s.close = cb => { if (cb) s.once('close', cb); s.end(); }; if (o.defaultEncoding || o.encoding) s.setDefaultEncoding(o.defaultEncoding ?? o.encoding);
      return s;
    };
    fs.watch = (p, o, f) => {
      if (typeof o === 'function') { f = o; o = {}; } o = opt(o);
      const w = new EventEmitter(), root = at(p), n = hold((_, v) => { const [kind, file] = JSON.parse(v); w.emit('change', kind, need('path').relative(root, file) || need('path').basename(root)); }, o.persistent !== false);
      refs(w, n); w.close = () => { if (live.delete(n)) { sys.close(n); tick(() => w.emit('close')); } };
      if (f) w.on('change', f);
      try { sys.watch(n, root, !!o.recursive); } catch (e) { live.delete(n); throw e; }
      return w;
    };
    const looks = new Map();
    fs.watchFile = (p, o, f) => { if (typeof o === 'function') { f = o; o = {}; } const get = () => { try { return S.stat(p); } catch { return new Stats(new Array(13).fill(0)); } }; let was = get(); const t = later(who(), true, () => { const now = get(); if (+now.mtime !== +was.mtime || now.size !== was.size) { const old = was; was = now; f(now, old); } }, o.interval ?? 5007, []); if (o.persistent === false) t.unref(); looks.set(p, [...looks.get(p) ?? [], t]); };
    fs.unwatchFile = p => { for (const t of looks.get(p) ?? []) forget(t); looks.delete(p); };
    return fs;
  };
  make['fs/promises'] = () => need('fs').promises;

  // ---- the rest ----

  const NUMBERS = { 1: 'EPERM', 2: 'ENOENT', 3: 'ESRCH', 13: 'EACCES', 17: 'EEXIST', 20: 'ENOTDIR', 21: 'EISDIR', 22: 'EINVAL', 32: 'EPIPE', 48: 'EADDRINUSE', 61: 'ECONNREFUSED', 66: 'ENOTEMPTY' };
  make.os = () => {
    const i = JSON.parse(sys.os());
    return { EOL: '\n', devNull: '/dev/null', platform: () => i.platform, type: () => i.type, arch: () => i.arch, machine: () => i.machine, release: () => i.release, version: () => i.version, hostname: () => i.host, homedir: () => proc.env.HOME ?? i.home, tmpdir: () => (proc.env.TMPDIR ?? '/tmp').replace(/(.)\/$/, '$1'), endianness: () => 'LE', uptime: () => i.uptime, loadavg: () => [0, 0, 0], totalmem: () => i.memory, freemem: () => Math.floor(i.memory / 4), availableParallelism: () => i.cpus, cpus: () => Array.from({ length: i.cpus }, () => ({ model: i.cpu, speed: 0, times: { user: 0, nice: 0, sys: 0, idle: 0, irq: 0 } })), networkInterfaces: () => ({}), userInfo: () => ({ username: proc.env.USER ?? '', uid: i.uid, gid: i.gid, shell: proc.env.SHELL ?? null, homedir: i.home }), constants: { signals: { SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGABRT: 6, SIGKILL: 9, SIGPIPE: 13, SIGALRM: 14, SIGTERM: 15, SIGUSR1: 30, SIGUSR2: 31, SIGSTOP: 17, SIGCONT: 19 }, errno: Object.fromEntries(Object.entries(NUMBERS).map(([n, k]) => [k, +n])) } };
  };
  make.constants = () => ({ ...C, ...need('os').constants.signals });
  make.crypto = () => {
    const alg = a => { const k = String(a).toLowerCase().replace(/^rsa-/, '').replace(/^sha-/, 'sha'); if (!['md5', 'sha1', 'sha224', 'sha256', 'sha384', 'sha512'].includes(k)) throw fault('ERR_OSSL_EVP_UNSUPPORTED', 'Digest method not supported'); return k; };
    const out = (b, e) => e && e !== 'buffer' ? asBuffer(b).toString(e) : asBuffer(b);
    function Hash(a, key) { Transform.call(this); this._a = alg(a); this._key = key; this._v = []; }
    inherits(Hash, Transform);
    Object.assign(Hash.prototype, { update(d, e) { this._v.push(typeof d === 'string' ? Buffer.from(d, e) : Buffer.from(bytes(d))); return this; }, digest(e) { if (this._over) throw fault('ERR_CRYPTO_HASH_FINALIZED', 'Digest already called'); this._over = true; return out(sys.hash(this._a, this._key, Buffer.concat(this._v)), e); }, copy() { const h = new Hash(this._a, this._key); h._v = [...this._v]; return h; }, _transform(c, _, cb) { this.update(c); cb(); }, _flush(cb) { this.push(this.digest()); cb(); } });
    const fill = b => { bytes(b).set(sys.random(b.byteLength)); return b; };
    const randomInt = (a, b, cb) => { if (b === undefined || typeof b === 'function') { cb = b; b = a; a = 0; } const n = b - a, most = 2 ** 48 - 2 ** 48 % n; let v; do v = asBuffer(sys.random(6)).readUIntBE(0, 6); while (v >= most); v = a + v % n; if (cb) tick(cb, null, v); return v; };
    const c = { createHash: a => new Hash(a), createHmac: (a, k) => new Hash(a, typeof k === 'string' ? Buffer.from(k) : bytes(k)), hash: (a, d, e = 'hex') => new Hash(a).update(d).digest(e), Hash, getHashes: () => ['md5', 'sha1', 'sha224', 'sha256', 'sha384', 'sha512'], getCiphers: () => [], randomBytes: (n, cb) => { const b = asBuffer(sys.random(n)); if (cb) tick(cb, null, b); return b; }, randomFillSync: fill, randomFill: (b, cb) => tick(cb, null, fill(b)), randomInt, getRandomValues: fill, timingSafeEqual: (a, b) => { a = bytes(a); b = bytes(b); if (a.length !== b.length) throw fault('ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH', 'Input buffers must have the same byte length', RangeError); let d = 0; for (let i = 0; i < a.length; i++) d |= a[i] ^ b[i]; return d === 0; }, randomUUID: () => { const b = asBuffer(sys.random(16)); b[6] = b[6] & 15 | 64; b[8] = b[8] & 63 | 128; const h = b.toString('hex'); return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`; }, constants: {} };
    c.pseudoRandomBytes = c.randomBytes;
    c.webcrypto = { getRandomValues: fill, randomUUID: c.randomUUID, subtle: { digest: async (a, d) => { const b = sys.hash(alg(a.name ?? a), undefined, bytes(d)); return b.buffer.slice(b.byteOffset, b.byteOffset + b.length); } } };
    return c;
  };
  make.zlib = () => {
    const Z = {}, kinds = { gzip: 'Gzip', gunzip: 'Gunzip', deflate: 'Deflate', inflate: 'Inflate', deflateRaw: 'DeflateRaw', inflateRaw: 'InflateRaw', unzip: 'Unzip' };
    const run = (k, d, o) => asBuffer(sys.zlib(k, typeof d === 'string' ? Buffer.from(d) : bytes(d), o?.level ?? -1));
    for (const [k, name] of Object.entries(kinds)) {
      Z[k + 'Sync'] = (d, o) => run(k, d, o);
      Z[k] = (d, o, cb) => { if (typeof o === 'function') { cb = o; o = {}; } let r; try { r = [null, run(k, d, o)]; } catch (e) { r = [e]; } later(who(), false, cb, 0, r); };
      // The whole is put together first, and then done in one go.
      Z['create' + name] = o => { const v = []; return new Transform({ transform(c, _, cb) { v.push(c); cb(); }, flush(cb) { try { cb(null, run(k, Buffer.concat(v), o)); } catch (e) { cb(e); } } }); };
    }
    Z.constants = { Z_NO_COMPRESSION: 0, Z_BEST_SPEED: 1, Z_BEST_COMPRESSION: 9, Z_DEFAULT_COMPRESSION: -1, Z_SYNC_FLUSH: 2, Z_FINISH: 4 };
    return Object.assign(Z, Z.constants);
  };
  make.readline = () => {
    function Interface(o) {
      EventEmitter.call(this);
      this.input = o.input; this.output = o.output; this.closed = false; this._prompt = o.prompt ?? '> ';
      const d = new StringDecoder('utf8'); let left = '', cr = false;
      const line = l => { const q = this._ask; if (q) { this._ask = null; q(l); } else this.emit('line', l); };
      const eat = s => { if (cr && s[0] === '\n') s = s.slice(1); if (s) cr = s.endsWith('\r'); const v = (left + s).split(/\r\n|\n|\r/); left = v.pop(); for (const l of v) { if (this.closed) return; line(l); } };
      this._data = c => eat(typeof c === 'string' ? c : d.write(c)); this._end = () => { eat(d.end()); if (left) { const l = left; left = ''; line(l); } this.close(); };
      this.input.on('data', this._data); this.input.on('end', this._end);
    }
    inherits(Interface, EventEmitter);
    Object.assign(Interface.prototype, { close() { if (this.closed) return; this.closed = true; this.input.removeListener('data', this._data); this.input.removeListener('end', this._end); this.input.pause?.(); this.emit('close'); }, pause() { this.input.pause(); return this; }, resume() { this.input.resume(); return this; }, setPrompt(p) { this._prompt = p; }, prompt() { this.output?.write(this._prompt); }, write() {}, question(q, o, cb) { if (typeof o === 'function') cb = o; this.output?.write(q); this._ask = cb; }, async *[Symbol.asyncIterator]() { const q = []; let wake; const l = x => { q.push(x); wake?.(); }, c = () => wake?.(); this.on('line', l); this.on('close', c); try { for (;;) { while (q.length) yield q.shift(); if (this.closed) return; await new Promise(r => { wake = r; }); } } finally { this.removeListener('line', l); this.close(); } } });
    return { Interface, createInterface: (i, out) => new Interface(i.input ? i : { input: i, output: out }), clearLine: () => true, cursorTo: () => true, moveCursor: () => true, emitKeypressEvents() {}, promises: { createInterface: o => { const r = new Interface(o), q = r.question; r.question = s => new Promise(yes => q.call(r, s, yes)); return r; } } };
  };
  make['readline/promises'] = () => need('readline').promises;
  make.timers = () => ({ setTimeout: (f, ms, ...a) => later(who(), false, f, ms, a), setInterval: (f, ms, ...a) => later(who(), true, f, ms, a), setImmediate: (f, ...a) => later(who(), false, f, 0, a), clearTimeout: forget, clearInterval: forget, clearImmediate: forget, promises: need('timers/promises') });
  make['timers/promises'] = () => { const wait = (ms, v, o) => new Promise((yes, no) => { const t = later(who(), false, yes, ms, [v]); o?.signal?.addEventListener('abort', () => { forget(t); no(o.signal.reason); }, { once: true }); }); return { setTimeout: wait, setImmediate: v => wait(0, v), async *setInterval(ms, v) { for (;;) yield await wait(ms, v); }, scheduler: { wait, yield: () => wait(0) } }; };
  make.tty = () => ({ isatty: () => false, ReadStream: Readable, WriteStream: Writable });
  make.perf_hooks = () => ({ performance: globalThis.performance, PerformanceObserver: class { observe() {} disconnect() {} }, monitorEventLoopDelay: () => ({ enable() {}, disable() {}, min: 0, max: 0, mean: 0, percentile: () => 0 }), constants: {} });
  make.async_hooks = () => {
    // It holds within a call and what that calls. After an `await` it is only right as long as nothing else ran in between.
    class AsyncLocalStorage { #v; run(v, f, ...a) { const old = this.#v; this.#v = v; let r; try { r = f(...a); } catch (e) { this.#v = old; throw e; } if (typeof r?.then === 'function') return r.finally(() => { this.#v = old; }); this.#v = old; return r; } exit(f, ...a) { return this.run(undefined, f, ...a); } getStore() { return this.#v; } enterWith(v) { this.#v = v; } disable() { this.#v = undefined; } static bind(f) { return f; } static snapshot() { return (f, ...a) => f(...a); } }
    class AsyncResource { constructor(t) { this.type = t; } runInAsyncScope(f, self, ...a) { return f.apply(self, a); } emitDestroy() { return this; } asyncId() { return 1; } triggerAsyncId() { return 0; } bind(f) { return f.bind(this); } static bind(f) { return f; } }
    return { AsyncLocalStorage, AsyncResource, createHook: () => ({ enable() { return this; }, disable() { return this; } }), executionAsyncId: () => 1, triggerAsyncId: () => 0, executionAsyncResource: () => ({}) };
  };
  make.diagnostics_channel = () => { const all = new Map(), channel = name => { if (!all.has(name)) { const v = new Set(); all.set(name, { name, get hasSubscribers() { return v.size > 0; }, publish(m) { for (const f of v) f(m, name); }, subscribe: f => { v.add(f); }, unsubscribe: f => v.delete(f), runStores: (_, f, self, ...a) => f.apply(self, a), bindStore() {}, unbindStore() {} }); } return all.get(name); }; return { channel, hasSubscribers: n => channel(n).hasSubscribers, subscribe: (n, f) => channel(n).subscribe(f), unsubscribe: (n, f) => channel(n).unsubscribe(f), tracingChannel: n => { const p = k => channel(`tracing:${n}:${k}`); return { start: p('start'), end: p('end'), asyncStart: p('asyncStart'), asyncEnd: p('asyncEnd'), error: p('error'), subscribe() {}, unsubscribe() {}, traceSync: (f, _, self, ...a) => f.apply(self, a), tracePromise: (f, _, self, ...a) => f.apply(self, a) }; } }; };
  make.vm = () => { const run = code => (0, eval)(code); class Script { constructor(c) { this._c = c; } runInThisContext() { return run(this._c); } } return { Script, runInThisContext: run, isContext: () => false, compileFunction: (c, p = []) => new Function(...p, c) }; };
  make.v8 = () => ({ getHeapStatistics: () => ({ heap_size_limit: 512 << 20, total_heap_size: 0, used_heap_size: 0 }), setFlagsFromString() {}, cachedDataVersionTag: () => 0 });
  make.worker_threads = () => ({ isMainThread: true, parentPort: null, workerData: null, threadId: 0, Worker: class { constructor() { throw fault('ERR_NOT_HERE', 'Extensions can\'t start worker threads here'); } } });
  make.inspector = () => ({ url: () => undefined, open() {}, close() {} });
  make.module = () => loop.module;

  // ---- process ----

  const proc = new EventEmitter(), info = JSON.parse(sys.about()), born = sys.now();
  const hrtime = was => { const n = Math.round(sys.now() * 1e6); let s = Math.floor(n / 1e9), k = n % 1e9; if (was) { s -= was[0]; k -= was[1]; if (k < 0) { s--; k += 1e9; } } return [s, k]; };
  hrtime.bigint = () => BigInt(Math.round(sys.now() * 1e6));
  const write = fd => { const s = new Writable({ autoDestroy: false, write(c, _, cb) { if (loop.script) { for (let n = 0; n < c.length;) n += sys.writeFd(fd, c.subarray(n), -1); } else loop.said(c.toString()); cb(); } }); s.fd = fd; s.isTTY = false; s._destroy = (_, cb) => cb(null); return s; };
  let out, err, inn;
  Object.assign(proc, {
    title: 'kalpa-code', argv: info.argv, argv0: info.exe, execArgv: [], execPath: info.exe, env: { ...info.env }, pid: info.pid, ppid: info.ppid, platform: info.platform, arch: info.arch, version: 'v22.0.0', versions: { node: '22.0.0', modules: '127', uv: '1.48.0', v8: '12.4.254' }, release: { name: 'node' }, config: { variables: {} }, features: {}, exitCode: undefined, connected: false,
    cwd: () => sys.cwd(), chdir: d => sys.chdir(d), umask: () => 0o022, uptime: () => (sys.now() - born) / 1000, hrtime, getuid: () => info.uid, geteuid: () => info.uid, getgid: () => info.gid, getegid: () => info.gid, memoryUsage: Object.assign(() => ({ rss: sys.memory(), heapTotal: sys.memory(), heapUsed: sys.memory(), external: 0, arrayBuffers: 0 }), { rss: () => sys.memory() }), cpuUsage: () => ({ user: 0, system: 0 }), resourceUsage: () => ({ userCPUTime: 0, systemCPUTime: 0, maxRSS: 0 }),
    nextTick: (f, ...a) => tick(f, ...a), emitWarning: w => loop.said(`Warning: ${w?.message ?? w}\n`), binding() { throw new Error('No such module'); }, setUncaughtExceptionCaptureCallback() {}, getActiveResourcesInfo: () => [],
    kill(pid, sig = 'SIGTERM') { const s = typeof sig === 'number' ? sig : need('os').constants.signals[sig]; if (!sys.kill(pid, s)) throw Object.assign(fault('ESRCH', 'kill ESRCH'), { errno: -3, syscall: 'kill' }); return true; },
    exit(code) { if (code !== undefined) proc.exitCode = code; if (!loop.script) throw fault('ERR_NOT_HERE', 'An extension can\'t end the process it shares'); leave(); }, abort() { proc.exit(134); }, reallyExit: c => proc.exit(c),
  });
  let left = false;
  const leave = () => { if (!left) { left = true; proc.emit('exit', +(proc.exitCode ?? 0)); } sys.exit(+(proc.exitCode ?? 0)); };
  Object.defineProperties(proc, {
    stdout: { enumerable: true, get: () => out ??= write(1) }, stderr: { enumerable: true, get: () => err ??= write(2) },
    stdin: { enumerable: true, get: () => { if (!inn) { inn = incoming(); inn.fd = 0; inn.isTTY = false; if (loop.script) { let n = 0; inn._read = () => { if (!n) { n = hold((_, v) => { if (v === null) { live.delete(n); inn.push(null); } else inn.push(asBuffer(v)); }); refs(inn, n); sys.stdin(n); } }; const p = inn.pause; inn.pause = function () { inn.unref?.(); return p.call(this); }; const r = inn.resume; inn.resume = function () { inn.ref?.(); return r.call(this); }; } else inn.push(null); } return inn; } },
  });
  // Started with `fork`, there is a line to the one that did it. It keeps the program going only while someone listens.
  let ipc = 0;
  if (info.ipc) {
    ipc = hold((_, v) => { if (v === null) { live.delete(ipc); if (proc.connected) { proc.connected = false; proc.emit('disconnect'); } } else proc.emit('message', JSON.parse(v), undefined); });
    sys.joinIpc(ipc);
    proc.connected = true;
    proc.channel = { ref() {}, unref() {} };
    proc.send = (m, h, o, cb) => { cb = [h, o, cb].find(x => typeof x === 'function'); const ok = proc.connected && sys.sendIpc(JSON.stringify(m)); if (cb) tick(cb, ok ? null : fault('ERR_IPC_CHANNEL_CLOSED', 'Channel closed')); return ok; };
    proc.disconnect = () => { if (!proc.connected) return; proc.connected = false; live.delete(ipc); sys.leaveIpc(); tick(() => proc.emit('disconnect')); };
  }
  make.process = () => proc;

  const names = Object.keys(make).filter(n => n[0] !== '_');
  const say = (to, f) => (...a) => { const s = format(...a) + '\n'; if (loop.script) proc[to].write(s); else f(s); };
  Object.defineProperties(globalThis, Object.fromEntries(Object.entries({ process: proc, Buffer, URL, URLSearchParams, TextEncoder, TextDecoder, Event, EventTarget, AbortController, AbortSignal, Headers, Response, fetch, structuredClone: x => clone(x) }).map(([k, value]) => [k, { value, writable: true, configurable: true, enumerable: false }])));
  Object.defineProperty(globalThis, 'crypto', { configurable: true, get: () => need('crypto').webcrypto });
  return {
    need: name => need(name.replace(/^node:/, '')), has: name => names.includes(name.replace(/^node:/, '')), names, inspect, format, proc, leave,
    console: { log: say('stdout'), info: say('stdout'), debug: say('stdout'), warn: say('stderr'), error: say('stderr'), trace: say('stderr') },
    event(n, kind, v) { const l = live.get(n); if (l) call(l.ext, l.f, kind, v); },
    // Whether anything still goes on that the program waits for.
    alive: () => { for (const [n, l] of live) if (l.ref && (n !== ipc || proc.listenerCount('message') || proc.listenerCount('disconnect'))) return true; return false; },
  };
})
