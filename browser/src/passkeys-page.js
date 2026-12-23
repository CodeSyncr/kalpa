// Kalpa Browser's passkeys, the page's side (ADR-0028). This runs in the
// page's own world, in the top frame, before the page's scripts. It gives
// the page WebAuthn: navigator.credentials.create() and .get() for public
// keys, and PublicKeyCredential with its responses. Requests go as text to
// passkeys-bridge.js, in a world the page can't reach, which hands them to
// the browser. The browser checks each one against this page's origin, so
// nothing here is trusted: a page that tampers with it only breaks its own
// passkeys.
(() => {
  if (window.top !== window || !window.isSecureContext || window.__kalpaPasskeys) return;
  Object.defineProperty(window, '__kalpaPasskeys', { value: true });

  const doc = document;
  const dispatch = EventTarget.prototype.dispatchEvent;
  const listen = EventTarget.prototype.addEventListener;
  const Custom = CustomEvent;
  const stringify = JSON.stringify;
  const parse = JSON.parse;
  const Exception = DOMException;

  // ------------------------------------------------------------ base64url

  const toB64 = (buffer) => {
    const bytes = new Uint8Array(buffer);
    let s = '';
    for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
    return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  };
  const fromB64 = (text) => {
    const s = atob(String(text).replace(/-/g, '+').replace(/_/g, '/'));
    const bytes = new Uint8Array(s.length);
    for (let i = 0; i < s.length; i++) bytes[i] = s.charCodeAt(i);
    return bytes.buffer;
  };
  // A BufferSource as base64url; anything else is the page's mistake.
  const source = (v, what) => {
    if (v instanceof ArrayBuffer) return toB64(v);
    if (ArrayBuffer.isView(v)) return toB64(new Uint8Array(v.buffer, v.byteOffset, v.byteLength));
    throw new TypeError(`${what} must be a BufferSource.`);
  };
  const ids = (list, what) => Array.from(list || [], (c) => ({ type: c.type, id: source(c.id, what) }));

  // ---------------------------------------------------- to the browser

  const waiting = new Map();
  let next = 0;
  listen.call(doc, 'kalpa-passkey-reply', (e) => {
    let m;
    try { m = parse(e.detail); } catch { return; }
    const settle = m && waiting.get(m.id);
    if (!settle) return;
    waiting.delete(m.id);
    let reply;
    try { reply = parse(m.reply); } catch { reply = { error: 'NotAllowedError', message: 'The operation either timed out or was not allowed.' }; }
    settle(reply);
  });

  const send = (msg) => dispatch.call(doc, new Custom('kalpa-passkey-request', { detail: stringify(msg) }));

  const ask = (op, options, signal) => new Promise((resolve, reject) => {
    const id = `${Date.now().toString(36)}-${(next++).toString(36)}-${Math.random().toString(36).slice(2)}`;
    const done = (reply) => {
      if (reply && 'ok' in reply) return resolve(reply.ok);
      const name = (reply && reply.error) || 'NotAllowedError';
      const message = (reply && reply.message) || '';
      reject(name === 'TypeError' ? new TypeError(message) : new Exception(message, name));
    };
    if (signal) {
      if (signal.aborted) return reject(signal.reason ?? new Exception('The operation was aborted.', 'AbortError'));
      signal.addEventListener('abort', () => {
        if (!waiting.delete(id)) return;
        send({ id: `${id}-cancel`, op: 'cancel', target: id });
        reject(signal.reason ?? new Exception('The operation was aborted.', 'AbortError'));
      }, { once: true });
    }
    waiting.set(id, done);
    send({ id, op, options });
  });

  // ------------------------------------------------- the credential types

  const token = Symbol('kalpa');
  const data = new WeakMap();
  const own = (o) => {
    const d = data.get(o);
    if (!d) throw new TypeError('Illegal invocation');
    return d;
  };
  const illegal = () => { throw new TypeError('Illegal constructor'); };
  const getters = (cls, names) => {
    for (const [name, get] of Object.entries(names)) {
      Object.defineProperty(cls.prototype, name, { get() { return get(own(this)); }, enumerable: true, configurable: true });
    }
  };
  const tag = (cls, name) => Object.defineProperty(cls.prototype, Symbol.toStringTag, { value: name, configurable: true });

  const BaseCredential = window.Credential || class Credential { constructor() { illegal(); } };

  class AuthenticatorResponse { constructor(t) { if (t !== token) illegal(); } }
  getters(AuthenticatorResponse, { clientDataJSON: (d) => d.clientDataJSON });
  tag(AuthenticatorResponse, 'AuthenticatorResponse');

  class AuthenticatorAttestationResponse extends AuthenticatorResponse {
    constructor(t) { super(t); }
    getTransports() { return own(this).transports.slice(); }
    getAuthenticatorData() { return own(this).authenticatorData; }
    getPublicKey() { return own(this).publicKey; }
    getPublicKeyAlgorithm() { return own(this).publicKeyAlgorithm; }
  }
  getters(AuthenticatorAttestationResponse, { attestationObject: (d) => d.attestationObject });
  tag(AuthenticatorAttestationResponse, 'AuthenticatorAttestationResponse');

  class AuthenticatorAssertionResponse extends AuthenticatorResponse {
    constructor(t) { super(t); }
  }
  getters(AuthenticatorAssertionResponse, {
    authenticatorData: (d) => d.authenticatorData,
    signature: (d) => d.signature,
    userHandle: (d) => d.userHandle,
  });
  tag(AuthenticatorAssertionResponse, 'AuthenticatorAssertionResponse');

  const unsupported = (name) => () => Promise.reject(new Exception(`${name} isn't supported.`, 'NotSupportedError'));

  class PublicKeyCredential {
    constructor(t) { if (t !== token) illegal(); }
    getClientExtensionResults() { return parse(stringify(own(this).extensions)); }
    toJSON() { return parse(stringify(own(this).json)); }

    static isUserVerifyingPlatformAuthenticatorAvailable() { return ask('available', null).then((v) => v === true, () => false); }
    static isConditionalMediationAvailable() { return Promise.resolve(false); }
    static getClientCapabilities() {
      return ask('available', null).then((v) => v === true, () => false).then((uv) => ({
        conditionalCreate: false,
        conditionalGet: false,
        hybridTransport: false,
        passkeyPlatformAuthenticator: uv,
        userVerifyingPlatformAuthenticator: uv,
        relatedOrigins: false,
        signalAllAcceptedCredentials: false,
        signalCurrentUserDetails: false,
        signalUnknownCredential: false,
        'extension:credProps': true,
      }));
    }
    static parseCreationOptionsFromJSON(o) {
      const out = { ...o, challenge: fromB64(o.challenge), user: { ...o.user, id: fromB64(o.user.id) } };
      if (o.excludeCredentials) out.excludeCredentials = o.excludeCredentials.map((c) => ({ ...c, id: fromB64(c.id) }));
      return out;
    }
    static parseRequestOptionsFromJSON(o) {
      const out = { ...o, challenge: fromB64(o.challenge) };
      if (o.allowCredentials) out.allowCredentials = o.allowCredentials.map((c) => ({ ...c, id: fromB64(c.id) }));
      return out;
    }
    static signalUnknownCredential() { return Promise.resolve(); }
    static signalAllAcceptedCredentials() { return Promise.resolve(); }
    static signalCurrentUserDetails() { return Promise.resolve(); }
  }
  getters(PublicKeyCredential, {
    id: (d) => d.json.id,
    rawId: (d) => d.rawId,
    type: () => 'public-key',
    response: (d) => d.response,
    authenticatorAttachment: (d) => d.json.authenticatorAttachment,
  });
  tag(PublicKeyCredential, 'PublicKeyCredential');
  Object.setPrototypeOf(PublicKeyCredential.prototype, BaseCredential.prototype);
  Object.setPrototypeOf(PublicKeyCredential, BaseCredential);

  // The browser's answer (JSON) as the objects WebAuthn gives the page.
  const credential = (json, made) => {
    const r = json.response;
    const response = made ? new AuthenticatorAttestationResponse(token) : new AuthenticatorAssertionResponse(token);
    const d = { clientDataJSON: fromB64(r.clientDataJSON), authenticatorData: fromB64(r.authenticatorData) };
    if (made) {
      Object.assign(d, {
        attestationObject: fromB64(r.attestationObject),
        transports: r.transports || [],
        publicKey: r.publicKey ? fromB64(r.publicKey) : null,
        publicKeyAlgorithm: r.publicKeyAlgorithm,
      });
    } else {
      Object.assign(d, { signature: fromB64(r.signature), userHandle: r.userHandle ? fromB64(r.userHandle) : null });
    }
    data.set(response, d);
    const c = new PublicKeyCredential(token);
    data.set(c, { json, rawId: fromB64(json.rawId), response, extensions: json.clientExtensionResults || {} });
    return c;
  };

  // ---------------------------------------------- navigator.credentials

  const create = (options) => {
    const o = options.publicKey;
    const ext = o.extensions || {};
    return ask('create', {
      challenge: source(o.challenge, 'challenge'),
      rp: o.rp && { id: o.rp.id, name: o.rp.name },
      user: o.user && { id: source(o.user.id, 'user.id'), name: o.user.name, displayName: o.user.displayName },
      pubKeyCredParams: Array.from(o.pubKeyCredParams || [], (p) => ({ type: p.type, alg: p.alg })),
      excludeCredentials: ids(o.excludeCredentials, 'excludeCredentials'),
      authenticatorSelection: o.authenticatorSelection && { ...o.authenticatorSelection },
      attestation: o.attestation,
      extensions: { credProps: ext.credProps === true },
    }, options.signal).then((json) => credential(json, true));
  };

  const get = (options) => {
    // Passkeys offered in the sign-in form's autofill aren't there yet
    // (isConditionalMediationAvailable says so): the request just waits.
    if (options.mediation === 'conditional') {
      return new Promise((_, reject) => {
        const s = options.signal;
        if (s) s.addEventListener('abort', () => reject(s.reason ?? new Exception('The operation was aborted.', 'AbortError')), { once: true });
      });
    }
    const o = options.publicKey;
    return ask('get', {
      challenge: source(o.challenge, 'challenge'),
      rpId: o.rpId,
      allowCredentials: ids(o.allowCredentials, 'allowCredentials'),
      userVerification: o.userVerification,
    }, options.signal).then((json) => credential(json, false));
  };

  const wrap = (fn) => function (options) {
    try {
      return fn(options || {});
    } catch (e) {
      return Promise.reject(e);
    }
  };

  const Container = window.CredentialsContainer;
  if (Container && navigator.credentials) {
    // The Mac's WebKit has its own, which can't reach passkeys without
    // Apple's say-so: public keys come here, the rest go there.
    const proto = Container.prototype;
    const theirs = { create: proto.create, get: proto.get };
    for (const name of ['create', 'get']) {
      const ours = wrap(name === 'create' ? create : get);
      Object.defineProperty(proto, name, {
        value: function (options) { return options && options.publicKey ? ours(options) : theirs[name].call(this, options); },
        writable: true, configurable: true,
      });
    }
  } else {
    class CredentialsContainer { constructor(t) { if (t !== token) illegal(); } }
    const unsupportedType = () => Promise.reject(new Exception('Only public-key credentials are supported.', 'NotSupportedError'));
    Object.assign(CredentialsContainer.prototype, {
      create: wrap((o) => (o.publicKey ? create(o) : unsupportedType())),
      get: wrap((o) => (o.publicKey ? get(o) : unsupportedType())),
      store: unsupported('Storing credentials'),
      preventSilentAccess: () => Promise.resolve(),
    });
    tag(CredentialsContainer, 'CredentialsContainer');
    const container = new CredentialsContainer(token);
    Object.defineProperty(Navigator.prototype, 'credentials', { get: () => container, enumerable: true, configurable: true });
    Object.defineProperty(window, 'CredentialsContainer', { value: CredentialsContainer, writable: true, configurable: true });
  }

  const expose = { PublicKeyCredential, AuthenticatorResponse, AuthenticatorAttestationResponse, AuthenticatorAssertionResponse };
  if (!window.Credential) expose.Credential = BaseCredential;
  for (const [name, value] of Object.entries(expose)) {
    Object.defineProperty(window, name, { value, writable: true, configurable: true });
  }
})();
