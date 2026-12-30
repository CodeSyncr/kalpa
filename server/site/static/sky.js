// The hills and the colours of the sky through the day. The hills are the
// wallpaper's (shell/src/wallpaper.rs), a little higher up.

const HILLS = [
  [.49, [.035, .75, 1.9], [.012, 1.9, .4], [.006, 3.7, 2.2]],
  [.57, [.030, .85, 2.9], [.010, 2.1, 1.1], [.005, 4.3, .2]],
  [.65, [.024, 1.05, .2], [.009, 2.4, 2.6], [.004, 5.1, 1.3]],
  [.735, [.018, 1.2, 1.4], [.008, 2.8, .3], [.003, 5.9, 2.0]],
];
/** The top of hill i (0 is the furthest) at x, both 0 to 1 of the scene. */
export const ridge = (i, x) => HILLS[i].slice(1).reduce((y, [a, f, p]) => y + a * Math.sin(2 * Math.PI * f * x + p), HILLS[i][0]);

const linear = v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4;
export const lab = hex => {
  const [r, g, b] = [1, 3, 5].map(i => linear(parseInt(hex.slice(i, i + 2), 16) / 255));
  const l = Math.cbrt(.4122214708 * r + .5363325363 * g + .0514459929 * b);
  const m = Math.cbrt(.2119034982 * r + .6806995451 * g + .1073969566 * b);
  const s = Math.cbrt(.0883024619 * r + .2817188376 * g + .6299787005 * b);
  return [.2104542553 * l + .793617785 * m - .0040720468 * s, 1.9779984951 * l - 2.428592205 * m + .4505937099 * s, .0259040371 * l + .7827717662 * m - .808675766 * s];
};
export const mix = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
export const css = ([l, a, b]) => {
  const rgb = [l + .3963377774 * a + .2158037573 * b, l - .1055613458 * a - .0638541728 * b, l - .0894841775 * a - 1.291485548 * b].map(v => v ** 3);
  const out = [4.0767416621 * rgb[0] - 3.3077115913 * rgb[1] + .2309699292 * rgb[2], -1.2684380046 * rgb[0] + 2.6097574011 * rgb[1] - .3413193965 * rgb[2], -.0041960863 * rgb[0] - .7034186147 * rgb[1] + 1.707614701 * rgb[2]];
  return '#' + out.map(v => Math.round(255 * Math.min(1, Math.max(0, v <= .0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - .055))).toString(16).padStart(2, '0')).join('');
};
export const light = hex => { const [r, g, b] = [1, 3, 5].map(i => linear(parseInt(hex.slice(i, i + 2), 16) / 255)); return .2126 * r + .7152 * g + .0722 * b; };
const contrast = (a, b) => (Math.max(a, b) + .05) / (Math.min(a, b) + .05);

// Hour, sky, and the hills from the far one to the near one.
const DAY = [
  [0, '#10242b', '#35525f', '#27414d', '#1b323c', '#12262e'],
  [5, '#10242b', '#35525f', '#27414d', '#1b323c', '#12262e'],
  [5.7, '#544540', '#5f534f', '#46403e', '#303836', '#1b2d2c'],
  [6.2, '#d98a68', '#b56f52', '#875442', '#4a5c4d', '#234538'],
  [7, '#f3c191', '#d6936c', '#aa694b', '#5f7a60', '#2a5341'],
  [8.4, '#ecdcb6', '#dca582', '#c07a57', '#6f8c6b', '#2f5d46'],
  [10, '#cbe1d8', '#dca582', '#c07a57', '#6f8c6b', '#2f5d46'],
  [15.5, '#cbe1d8', '#dca582', '#c07a57', '#6f8c6b', '#2f5d46'],
  [17, '#f1d196', '#dc9a6c', '#b96f4a', '#6b8258', '#2d563f'],
  [18.1, '#ef934b', '#cb6c41', '#994d33', '#586945', '#284839'],
  [18.8, '#c34f2d', '#8f3f2b', '#693427', '#3e4936', '#1f3a31'],
  [19.4, '#6c342b', '#573730', '#43302c', '#2b3734', '#182e2c'],
  [20.2, '#1f2d31', '#36494f', '#273a40', '#1c2e34', '#13272c'],
  [21, '#10242b', '#35525f', '#27414d', '#1b323c', '#12262e'],
  [24, '#10242b', '#35525f', '#27414d', '#1b323c', '#12262e'],
].map(([h, ...c]) => [h, ...c.map(lab)]);

/** Sky and four hills at an hour, 0 to 24. */
export const colours = hour => {
  const i = DAY.findIndex(k => k[0] > hour), a = DAY[i - 1], b = DAY[i];
  return a.slice(1).map((c, n) => mix(c, b[n + 1], (hour - a[0]) / (b[0] - a[0])));
};
/** The first ink that can be read on it. */
export const inkOn = hex => ['#161a17', '#f4f1e6', '#000000', '#ffffff'].find(c => contrast(light(c), light(hex)) >= 4.5);
