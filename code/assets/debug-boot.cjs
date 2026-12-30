// Loaded by the Node that runs the program being debugged, never by Kalpa Code itself.
// It says where to connect, waits for that, and stops at each module that has a source map so breakpoints in it can be set in time.
try {
  const w = require('worker_threads'), i = require('inspector'), fs = require('fs'), dir = process.env.KALPA_DEBUG_DIR;
  if (w.isMainThread && dir && fs.existsSync(dir) && !i.url() && !/[\\/](npm|npx|yarn|pnpm|pnpx|corepack)(-cli)?(\.c?js)?$/.test(process.argv[1] || '')) {
    i.open(0, '127.0.0.1');
    const p = dir + '/' + process.pid;
    fs.writeFileSync(p + '.tmp', JSON.stringify({ url: i.url(), pid: process.pid, argv: process.argv }));
    fs.renameSync(p + '.tmp', p + '.json');
    i.waitForDebugger();
    const M = require('module').prototype, compile = M._compile;
    const kalpaMapped = (file, map) => { debugger; };
    M._compile = function (text, file) {
      try {
        if (typeof text === 'string' && !/[\\/]node_modules[\\/]/.test(file)) {
          const k = text.lastIndexOf('sourceMappingURL=');
          if (k >= 0) kalpaMapped(file, text.slice(k + 17).split(/\s/, 1)[0]);
        }
      } catch {}
      return compile.apply(this, arguments);
    };
  }
} catch {}
