// Kalpa Browser's passkeys, the browser's side in the page (ADR-0028). This
// runs in an isolated world the page's scripts can't reach, in the top
// frame only. It carries the page's requests (from passkeys-page.js) to the
// browser, with this frame's origin, and the browser's answers back.
(() => {
  if (window.top !== window) return;
  const handlers = window.webkit && window.webkit.messageHandlers;
  const handler = handlers && handlers.kalpaPasskey;
  if (!handler) return;

  const reply = (id, text) => {
    document.dispatchEvent(new CustomEvent('kalpa-passkey-reply', { detail: JSON.stringify({ id, reply: text }) }));
  };

  document.addEventListener('kalpa-passkey-request', (e) => {
    const text = e.detail;
    if (typeof text !== 'string' || text.length > 256 * 1024) return;
    let msg;
    try { msg = JSON.parse(text); } catch { return; }
    if (!msg || typeof msg !== 'object' || typeof msg.id !== 'string') return;
    // The origin is this world's to say, not the page's.
    msg.origin = location.origin;
    handler.postMessage(JSON.stringify(msg)).then(
      (answer) => reply(msg.id, typeof answer === 'string' ? answer : JSON.stringify({ error: 'NotAllowedError', message: 'No answer.' })),
      (err) => reply(msg.id, JSON.stringify({ error: 'NotAllowedError', message: String((err && err.message) || err) })),
    );
  });
})();
