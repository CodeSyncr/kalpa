// Loaded by the Node that runs the program being debugged, never by Kalpa Code itself.
// It says where to connect, waits for that, and stops before a module that was made from a file with breakpoints, so they can be set in time.
try {
  const w = require('worker_threads'), i = require('inspector'), fs = require('fs'), path = require('path'), url = require('url'), dir = process.env.KALPA_DEBUG_DIR;
  if (w.isMainThread && dir && fs.existsSync(dir) && !i.url() && !/[\\/](npm|npx|yarn|pnpm|pnpx|corepack)(-cli)?(\.c?js)?$/.test(process.argv[1] || '')) {
    i.open(0, '127.0.0.1');
    const p = dir + '/' + process.pid;
    fs.writeFileSync(p + '.tmp', JSON.stringify({ url: i.url(), pid: process.pid, argv: process.argv }));
    fs.renameSync(p + '.tmp', p + '.json');
    i.waitForDebugger();
    const M = require('module').prototype, compile = M._compile, { readFileSync, statSync } = fs, list = dir + '/breaks';
    const kalpaMapped = (file, map) => { debugger; };
    let at = 0, want = [];
    M._compile = function (text, file) {
      try {
        const now = statSync(list).mtimeMs;
        if (now !== at) { want = JSON.parse(readFileSync(list, 'utf8')); at = now; }
        // One that goes by the name of such a file is stopped at another way.
        if (want.length && typeof text === 'string' && !want.includes(file) && !/[\\/]node_modules[\\/]/.test(file)) {
          const k = text.lastIndexOf('sourceMappingURL=');
          // Bundlers can keep modules as strings, each with a map of its own in it.
          const map = k < 0 || text.slice(k - 6, k - 4) === '\\n' ? '' : text.slice(k + 17).split(/\s/, 1)[0], c = map.indexOf(',');
          const about = k < 0 ? '' : !map ? text : !map.startsWith('data:') ? readFileSync(map.startsWith('file:') ? url.fileURLToPath(map) : path.resolve(path.dirname(file), decodeURIComponent(map)), 'utf8')
            : /base64$/.test(map.slice(0, c)) ? Buffer.from(map.slice(c + 1), 'base64').toString() : decodeURIComponent(map.slice(c + 1));
          // Maps can write "[id].ts" as "%5Bid%5D.ts".
          if (want.some(f => about.includes(path.basename(f)) || about.includes(url.pathToFileURL(f).href.split('/').pop()))) kalpaMapped(file, map);
        }
      } catch {}
      return compile.apply(this, arguments);
    };
  }
} catch {}
