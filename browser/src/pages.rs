//! The browser's own pages, at kalpa:// addresses: New Tab, History,
//! Bookmarks, Downloads and Settings, plus the page for a site that can't be
//! reached. Each is HTML with its data inside; actions go back to the
//! browser through `window.webkit.messageHandlers.kalpa`, which the browser
//! only listens to on kalpa:// pages.

use crate::{
    omni::ENGINES,
    profile::{host, Profile},
};

pub const SCHEME: &str = "kalpa";

/// Addresses for the browser's pages.
pub const NEWTAB: &str = "kalpa://newtab";
pub const HISTORY: &str = "kalpa://history";
pub const BOOKMARKS: &str = "kalpa://bookmarks";
pub const DOWNLOADS: &str = "kalpa://downloads";
pub const SETTINGS: &str = "kalpa://settings";

pub fn is_internal(url: &str) -> bool {
    url.starts_with("kalpa:")
}

/// A page's title before it loads (for tabs restored without loading).
pub fn title_of(url: &str) -> Option<&'static str> {
    Some(match url.trim_end_matches('/') {
        NEWTAB => "New Tab",
        HISTORY => "History",
        BOOKMARKS => "Bookmarks",
        DOWNLOADS => "Downloads",
        SETTINGS => "Settings",
        _ => return None,
    })
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// JSON for a <script> block: "</" can't end the script early.
fn json(v: &serde_json::Value) -> String {
    v.to_string().replace("</", "<\\/")
}

const STYLE: &str = r##"
:root { color-scheme: light dark;
  --base:#FFFFFF; --card:#FFFFFF; --field:#F0F0EE; --sidebar:#F5F5F3; --control:#EDEDEA; --control-hover:#E3E3DF;
  --text:#1D1D1F; --secondary:#6E6E73; --tertiary:#A1A1A6; --hair:#0000000F; --hair-strong:#0000001C; --hover:#0000000B;
  --accent:#1F7A55; --accent-hover:#17603F; --accent-soft:#1F7A551F; --on-accent:#FFFFFF; --warning:#C2552D;
  --switch-off:#D5D5D1; --shadow:0 1px 2px #0000000D, 0 4px 14px #0000000A; }
@media (prefers-color-scheme: dark) { :root {
  --base:#2A2A2D; --card:#303034; --field:#1E1E20; --sidebar:#222225; --control:#FFFFFF14; --control-hover:#FFFFFF1F;
  --text:#F2F2F4; --secondary:#ADADB3; --tertiary:#7C7C82; --hair:#FFFFFF12; --hair-strong:#FFFFFF21; --hover:#FFFFFF14;
  --accent:#47C58A; --accent-hover:#5DD39B; --accent-soft:#47C58A33; --on-accent:#101712; --warning:#F2905F;
  --switch-off:#FFFFFF2E; --shadow:0 1px 2px #00000040, 0 6px 18px #00000030; } }
* { box-sizing: border-box; }
html { background: var(--base); }
body { margin: 0; color: var(--text); font: 14px/1.45 Geist, "Inter Variable", Inter, system-ui, -apple-system, "Segoe UI", sans-serif; -webkit-font-smoothing: antialiased; }
main { max-width: 820px; margin: 0 auto; padding: 44px 28px 80px; }
h1 { font-size: 26px; line-height: 1.2; font-weight: 650; margin: 0 0 6px; letter-spacing: -0.02em; }
h2 { font-size: 13px; color: var(--secondary); margin: 28px 0 8px; font-weight: 600; }
p.lead { color: var(--secondary); margin: 0 0 22px; }
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }
.card { background: var(--card); border: 1px solid var(--hair-strong); border-radius: 14px; overflow: hidden; box-shadow: var(--shadow); }
.row { display: flex; align-items: center; gap: 12px; padding: 10px 14px; border-top: 1px solid var(--hair); min-height: 48px; }
.row:first-child { border-top: 0; }
.row:hover { background: var(--hover); }
.grow { flex: 1; min-width: 0; }
.title { font-weight: 550; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.sub { color: var(--tertiary); font-size: 12.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.time { color: var(--tertiary); font-size: 12.5px; width: 64px; flex: none; font-variant-numeric: tabular-nums; }
.av { width: 26px; height: 26px; border-radius: 8px; flex: none; color: #fff; font-weight: 700; font-size: 13px; display: grid; place-items: center; }
button, select { font: inherit; font-size: 13px; border: 0; border-radius: 9px; padding: 7px 14px; background: var(--control); color: var(--text); cursor: pointer; white-space: nowrap; }
button:hover, select:hover { background: var(--control-hover); }
button.primary { background: var(--accent); color: var(--on-accent); font-weight: 600; }
button.primary:hover { background: var(--accent-hover); }
button.danger { color: var(--warning); }
button.icon { background: transparent; width: 30px; height: 30px; padding: 0; border-radius: 8px; color: var(--tertiary); font-size: 16px; line-height: 30px; }
button.icon:hover { background: var(--control); color: var(--text); }
input[type=search], input[type=text] { font: inherit; color: var(--text); border: 1px solid transparent; background: var(--field); border-radius: 12px; padding: 10px 14px; width: 100%; outline: none; }
input::placeholder { color: var(--tertiary); }
input:focus { background: var(--base); border-color: var(--accent); box-shadow: 0 0 0 3px var(--accent-soft); }
.toolbar { display: flex; gap: 10px; align-items: center; margin-bottom: 18px; }
.empty { color: var(--tertiary); padding: 28px 16px; text-align: center; }
.bar { height: 6px; border-radius: 3px; background: var(--control); overflow: hidden; margin-top: 6px; }
.bar > i { display: block; height: 100%; background: var(--accent); }
"##;


const BRIDGE: &str = r##"
function post(m) { try { window.webkit.messageHandlers.kalpa.postMessage(JSON.stringify(m)); } catch (e) { console.log(e); } }
const TINTS = ["#2F6B4F","#5B8EC4","#B9603D","#D99A2B","#6B4E8C","#3F8F8A","#C2577A","#5F6B73"];
function hostOf(u) { try { return new URL(u).host.replace(/^www\./, ""); } catch (e) { return u; } }
function tint(h) { let x = 0; for (const c of h) x = (x * 31 + c.charCodeAt(0)) >>> 0; return TINTS[x % TINTS.length]; }
function avatar(u) { const h = hostOf(u); const d = document.createElement("span"); d.className = "av"; d.style.background = tint(h); d.textContent = (h[0] || "?").toUpperCase(); return d; }
function el(tag, cls, text) { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; }
"##;

fn page(title: &str, body: &str, data: serde_json::Value, script: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">\
         <title>{}</title><style>{STYLE}</style></head><body>{body}\
         <script>const DATA = {};{BRIDGE}{script}</script></body></html>",
        esc(title),
        json(&data)
    )
}

/// The HTML for a kalpa:// address, or None if there is no such page.
pub fn render(url: &str, p: &Profile, version: &str) -> Option<String> {
    let path = url.trim_start_matches("kalpa://").trim_start_matches("kalpa:").split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    Some(match path {
        "newtab" | "" => newtab(p),
        "history" => history(p),
        "bookmarks" => bookmarks(p),
        "downloads" => downloads(p),
        "settings" => settings(p, version),
        _ => return None,
    })
}

fn newtab(p: &Profile) -> String {
    let top: Vec<serde_json::Value> = p
        .history
        .top_sites(8)
        .into_iter()
        .map(|v| serde_json::json!({"url": v.url, "title": if v.title.is_empty() { host(&v.url).to_string() } else { v.title.clone() }}))
        .collect();
    let marks: Vec<serde_json::Value> = p.bookmarks.iter().rev().take(8).map(|b| serde_json::json!({"url": b.url, "title": b.title})).collect();
    let engine = crate::omni::engine(&p.settings.search).name;
    let body = format!(
        r##"<style>
main {{ padding-top: 14vh; }}
.mark {{ text-align: center; font-size: 54px; line-height: 1; font-weight: 650; color: var(--accent); margin-bottom: 6px; letter-spacing: -0.01em; }}
.greet {{ text-align: center; color: var(--secondary); margin-bottom: 26px; }}
form {{ max-width: 620px; margin: 0 auto 38px; }}
form input {{ font-size: 16px; padding: 14px 22px; border-radius: 26px; border-color: var(--hair-strong); background: var(--card); box-shadow: var(--shadow); }}
.tiles {{ display: grid; grid-template-columns: repeat(4, 1fr); gap: 12px; max-width: 620px; margin: 0 auto; }}
.tile {{ display: flex; flex-direction: column; align-items: center; gap: 8px; padding: 16px 8px 12px; border-radius: 14px; color: var(--text); }}
.tile:hover {{ background: var(--hover); text-decoration: none; }}
.tile .av {{ width: 44px; height: 44px; font-size: 18px; border-radius: 13px; }}
.tile span.t {{ font-size: 12.5px; max-width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
h2 {{ max-width: 620px; margin: 30px auto 8px; }}
</style>
<main>
  <div class="mark">कल्प</div>
  <div class="greet" id="greet"></div>
  <form id="f"><input id="q" type="search" placeholder="Search {engine} or type an address" autocomplete="off"></form>
  <h2 id="th">Your sites</h2><div class="tiles" id="top"></div>
  <h2 id="bh">Bookmarks</h2><div class="tiles" id="marks"></div>
</main>"##,
        engine = esc(engine)
    );
    let script = r##"
const h = new Date().getHours();
document.getElementById("greet").textContent = h < 5 ? "Good night" : h < 12 ? "Good morning" : h < 17 ? "Good afternoon" : "Good evening";
document.getElementById("f").onsubmit = (e) => { e.preventDefault(); const t = document.getElementById("q").value.trim(); if (t) post({cmd: "navigate", text: t}); };
function tiles(id, head, list) {
  const box = document.getElementById(id);
  if (!list.length) { box.remove(); document.getElementById(head).remove(); return; }
  for (const s of list) {
    const a = el("a", "tile"); a.href = s.url; a.title = s.url;
    // A plain click goes through the browser, which opens the site in a
    // fresh page rather than keeping this one (and its process) for Back.
    a.onclick = (e) => { if (e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return; e.preventDefault(); post({cmd: "navigate", text: s.url}); };
    a.append(avatar(s.url), el("span", "t", s.title || hostOf(s.url)));
    box.append(a);
  }
}
tiles("top", "th", DATA.top); tiles("marks", "bh", DATA.marks);
"##;
    page("New Tab", &body, serde_json::json!({"top": top, "marks": marks}), script)
}

fn history(p: &Profile) -> String {
    let list: Vec<serde_json::Value> =
        p.history.recent(3000).into_iter().map(|v| serde_json::json!({"url": v.url, "title": v.title, "last": v.last, "count": v.count})).collect();
    let body = r##"<main>
  <h1>History</h1><p class="lead">Pages you visited, newest first. Private windows aren't kept.</p>
  <div class="toolbar"><input id="q" type="search" placeholder="Search history" autofocus><button class="danger" id="clear">Clear history</button></div>
  <div id="list"></div>
</main>"##;
    let script = r##"
const list = document.getElementById("list");
function dayName(d) {
  const t = new Date(); t.setHours(0,0,0,0);
  const x = new Date(d); x.setHours(0,0,0,0);
  const days = Math.round((t - x) / 86400000);
  if (days === 0) return "Today"; if (days === 1) return "Yesterday";
  return x.toLocaleDateString(undefined, {weekday: "long", day: "numeric", month: "long", year: x.getFullYear() === t.getFullYear() ? undefined : "numeric"});
}
function draw() {
  const q = document.getElementById("q").value.trim().toLowerCase();
  list.textContent = "";
  let day = null, card = null, n = 0;
  for (const v of DATA.list) {
    if (q && !(v.title.toLowerCase().includes(q) || v.url.toLowerCase().includes(q))) continue;
    const d = dayName(v.last * 1000);
    if (d !== day) { day = d; list.append(el("h2", "", d)); card = el("div", "card"); list.append(card); }
    const r = el("div", "row");
    const t = el("span", "time", new Date(v.last * 1000).toLocaleTimeString(undefined, {hour: "numeric", minute: "2-digit"}));
    const g = el("a", "grow"); g.href = v.url; g.title = v.url;
    g.append(el("div", "title", v.title || hostOf(v.url)), el("div", "sub", hostOf(v.url)));
    const x = el("button", "icon", "×"); x.title = "Remove from history";
    x.onclick = () => { post({cmd: "history.remove", url: v.url}); DATA.list = DATA.list.filter(e => e.url !== v.url); draw(); };
    r.append(t, avatar(v.url), g, x); card.append(r);
    if (++n >= 600) break;
  }
  if (!n) list.append(el("div", "empty", q ? "Nothing in your history matches." : "No history yet."));
}
document.getElementById("q").oninput = draw;
let armed = false;
document.getElementById("clear").onclick = (e) => {
  if (!armed) { armed = true; e.target.textContent = "Click again to clear all"; setTimeout(() => { armed = false; e.target.textContent = "Clear history"; }, 4000); return; }
  post({cmd: "history.clear"}); DATA.list = []; draw(); e.target.textContent = "Cleared";
};
draw();
"##;
    page("History", body, serde_json::json!({"list": list}), script)
}

fn bookmarks(p: &Profile) -> String {
    let list: Vec<serde_json::Value> = p.bookmarks.iter().rev().map(|b| serde_json::json!({"url": b.url, "title": b.title, "added": b.added})).collect();
    let body = r##"<main>
  <h1>Bookmarks</h1><p class="lead">Add one with the star in the address field. The newest show on the bookmarks bar.</p>
  <div class="toolbar"><input id="q" type="search" placeholder="Search bookmarks" autofocus></div>
  <div class="card" id="list"></div>
</main>"##;
    let script = r##"
const list = document.getElementById("list");
function draw() {
  const q = document.getElementById("q").value.trim().toLowerCase();
  list.textContent = ""; let n = 0;
  for (const b of DATA.list) {
    if (q && !(b.title.toLowerCase().includes(q) || b.url.toLowerCase().includes(q))) continue;
    const r = el("div", "row");
    const g = el("div", "grow");
    const name = el("input", "title"); name.type = "text"; name.value = b.title;
    name.style.cssText = "border:0;padding:2px 0;background:transparent;box-shadow:none;font-weight:600";
    name.onchange = () => { b.title = name.value; post({cmd: "bookmark.rename", url: b.url, title: name.value}); };
    const link = el("a", "sub", b.url); link.href = b.url; link.style.display = "block";
    g.append(name, link);
    const x = el("button", "icon", "×"); x.title = "Delete bookmark";
    x.onclick = () => { post({cmd: "bookmark.remove", url: b.url}); DATA.list = DATA.list.filter(e => e.url !== b.url); draw(); };
    r.append(avatar(b.url), g, x); list.append(r); n++;
  }
  if (!n) list.append(el("div", "empty", q ? "No bookmarks match." : "No bookmarks yet."));
}
document.getElementById("q").oninput = draw;
draw();
"##;
    page("Bookmarks", body, serde_json::json!({"list": list}), script)
}

pub fn downloads_json(p: &Profile) -> serde_json::Value {
    serde_json::Value::Array(
        p.downloads
            .iter()
            .rev()
            .map(|d| {
                serde_json::json!({"id": d.id, "url": d.url, "path": d.path, "size": d.size, "received": d.received, "state": d.state, "started": d.started})
            })
            .collect(),
    )
}

fn downloads(p: &Profile) -> String {
    let body = r##"<main>
  <h1>Downloads</h1><p class="lead">Files are saved to your Downloads folder.</p>
  <div class="toolbar"><span class="grow"></span><button id="clear">Clear list</button></div>
  <div class="card" id="list"></div>
</main>"##;
    let script = r##"
const list = document.getElementById("list");
function size(b) { if (!b) return ""; const u = ["bytes","KB","MB","GB"]; let i = 0; while (b >= 1000 && i < 3) { b /= 1000; i++; } return (i ? b.toFixed(b < 10 ? 1 : 0) : b) + " " + u[i]; }
function draw(items) {
  list.textContent = "";
  for (const d of items) {
    const r = el("div", "row");
    const g = el("div", "grow");
    const name = d.path.split("/").pop() || d.url;
    g.append(el("div", "title", name));
    let status = d.state === "running" ? (d.size ? size(d.received) + " of " + size(d.size) : size(d.received)) :
                 d.state === "done" ? size(d.size || d.received) + " · " + hostOf(d.url) :
                 d.state === "cancelled" ? "Cancelled" : "Failed";
    g.append(el("div", "sub", status));
    if (d.state === "running") { const b = el("div", "bar"); const i = el("i"); i.style.width = (d.size ? 100 * d.received / d.size : 30) + "%"; b.append(i); g.append(b); }
    r.append(avatar(d.url), g);
    if (d.state === "done") {
      const o = el("button", "", "Open"); o.onclick = () => post({cmd: "download.open", id: d.id});
      const s = el("button", "", "Show in folder"); s.onclick = () => post({cmd: "download.reveal", id: d.id});
      r.append(o, s);
    } else if (d.state === "running") {
      const c = el("button", "danger", "Cancel"); c.onclick = () => post({cmd: "download.cancel", id: d.id}); r.append(c);
    }
    list.append(r);
  }
  if (!items.length) list.append(el("div", "empty", "No downloads yet."));
}
window.kalpaUpdate = (items) => draw(items);
document.getElementById("clear").onclick = () => { post({cmd: "downloads.clear"}); };
draw(DATA.list);
"##;
    page("Downloads", body, serde_json::json!({"list": downloads_json(p)}), script)
}

fn settings(p: &Profile, version: &str) -> String {
    let engines: Vec<serde_json::Value> = ENGINES.iter().map(|e| serde_json::json!({"id": e.id, "name": e.name})).collect();
    let body = r##"<style>
.set { display: flex; align-items: center; gap: 16px; padding: 14px 18px; border-top: 1px solid var(--hair); }
.set:first-child { border-top: 0; }
.set .grow .sub { white-space: normal; }
.switch { position: relative; width: 40px; height: 24px; flex: none; }
.switch input { opacity: 0; width: 0; height: 0; }
.switch i { position: absolute; inset: 0; border-radius: 12px; background: var(--switch-off); transition: .15s; cursor: pointer; }
.switch i::after { content: ""; position: absolute; left: 3px; top: 3px; width: 18px; height: 18px; border-radius: 50%; background: #fff; transition: .15s; box-shadow: 0 1px 2px #0003; }
.switch input:checked + i { background: var(--accent); }
.switch input:checked + i::after { left: 19px; }
label.check { display: flex; gap: 8px; align-items: center; margin: 4px 0; }
.site { display: flex; align-items: center; gap: 10px; margin-top: 8px; }
.site button { padding: 5px 12px; }
</style>
<main>
  <h1>Settings</h1><p class="lead">Changes apply at once.</p>
  <h2>Search and start</h2>
  <div class="card">
    <div class="set"><div class="grow"><div class="title">Search engine</div><div class="sub">Used by the address field and the New Tab page</div></div><select id="search"></select></div>
    <div class="set"><div class="grow"><div class="title">When the browser starts</div><div class="sub">Open the tabs from last time, or start fresh</div></div>
      <select id="startup"><option value="restore">Continue where you left off</option><option value="new">Open a new tab</option></select></div>
  </div>
  <h2>Appearance</h2>
  <div class="card">
    <div class="set"><div class="grow"><div class="title">Bookmarks bar</div><div class="sub">Under the address field</div></div><label class="switch"><input type="checkbox" id="bookmarks_bar"><i></i></label></div>
    <div class="set"><div class="grow"><div class="title">Page zoom</div><div class="sub">For pages you haven't zoomed yourself</div></div>
      <select id="zoom"><option>75</option><option>90</option><option>100</option><option>110</option><option>125</option><option>150</option><option>175</option></select></div>
  </div>
  <h2>Privacy</h2>
  <div class="card">
    <div class="set"><div class="grow"><div class="title">Block ads</div><div class="sub">Hides ads and stops the requests that bring them. WebKit applies the rules itself, so pages don't get slower.</div></div><label class="switch"><input type="checkbox" id="block_ads"><i></i></label></div>
    <div class="set"><div class="grow"><div class="title">Block trackers</div><div class="sub">Stops common advertising and analytics services from following you between sites</div></div><label class="switch"><input type="checkbox" id="block_trackers"><i></i></label></div>
    <div class="set" id="unblocked-set"><div class="grow"><div class="title">Sites where nothing is blocked</div><div class="sub">You turned blocking off for them, with the lock in the address field</div><div id="unblocked"></div></div></div>
    <div class="set"><div class="grow"><div class="title">Clear browsing data</div>
      <label class="check"><input type="checkbox" id="c-history" checked> History</label>
      <label class="check"><input type="checkbox" id="c-cookies" checked> Cookies and site data (signs you out of sites)</label>
      <label class="check"><input type="checkbox" id="c-cache" checked> Cached pages and images</label></div>
      <button class="danger" id="clear">Clear</button></div>
  </div>
  <h2>Performance</h2>
  <div class="card">
    <div class="set"><div class="grow"><div class="title">Memory saver</div><div class="sub">Frees the memory of tabs you haven't looked at for a while, and sooner when your computer is short of memory. They load again, as they were, when you go back to them.</div></div><label class="switch"><input type="checkbox" id="memory_saver"><i></i></label></div>
  </div>
  <h2>Downloads</h2>
  <div class="card">
    <div class="set"><div class="grow"><div class="title">Ask where to save each file</div><div class="sub" id="dl-dir"></div></div><label class="switch"><input type="checkbox" id="ask_where_to_save"><i></i></label></div>
  </div>
  <h2>About</h2>
  <div class="card"><div class="set"><div class="grow"><div class="title" id="ver"></div><div class="sub" id="prof"></div></div></div></div>
</main>"##;
    let script = r##"
const s = DATA.settings;
const sel = document.getElementById("search");
for (const e of DATA.engines) { const o = el("option", "", e.name); o.value = e.id; sel.append(o); }
sel.value = s.search; document.getElementById("startup").value = s.startup; document.getElementById("zoom").value = String(s.zoom);
for (const k of ["bookmarks_bar", "block_ads", "block_trackers", "ask_where_to_save", "memory_saver"]) {
  const c = document.getElementById(k); c.checked = !!s[k];
  c.onchange = () => post({cmd: "setting", key: k, value: c.checked});
}
for (const k of ["search", "startup"]) { const c = document.getElementById(k); c.onchange = () => post({cmd: "setting", key: k, value: c.value}); }
document.getElementById("zoom").onchange = (e) => post({cmd: "setting", key: "zoom", value: Number(e.target.value)});
const off = document.getElementById("unblocked");
function unblocked(list) {
  off.replaceChildren();
  document.getElementById("unblocked-set").hidden = !list.length;
  for (const site of list) {
    const r = el("div", "site"); const b = el("button", "", "Block again");
    b.onclick = () => { post({cmd: "setting", key: "unblock_remove", value: site}); unblocked(list.filter(x => x !== site)); };
    r.append(el("span", "grow", site), b); off.append(r);
  }
}
unblocked(s.unblocked_sites || []);
document.getElementById("dl-dir").textContent = "Otherwise files go to " + DATA.downloads;
document.getElementById("ver").textContent = "Kalpa Browser " + DATA.version;
document.getElementById("prof").textContent = DATA.engine + " · profile in " + DATA.profile;
document.getElementById("clear").onclick = (e) => {
  const what = ["history", "cookies", "cache"].filter(w => document.getElementById("c-" + w).checked);
  if (!what.length) return;
  post({cmd: "data.clear", what}); e.target.textContent = "Cleared"; setTimeout(() => e.target.textContent = "Clear", 2500);
};
"##;
    let engine = if cfg!(target_os = "macos") { "Apple WebKit (macOS)" } else { "WPE WebKit" };
    page(
        "Settings",
        body,
        serde_json::json!({
            "settings": p.settings, "engines": engines, "version": version, "engine": engine,
            "profile": p.dir.display().to_string(), "downloads": crate::profile::downloads_dir().display().to_string(),
        }),
        script,
    )
}

/// The page for an address that could not be loaded.
pub fn error_page(url: &str, message: &str) -> String {
    let h = host(url);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{h}</title><style>{STYLE}\
         main {{ padding-top: 18vh; max-width: 620px; }} .code {{ color: var(--tertiary); font-size: 12.5px; margin-top: 18px; }}</style></head>\
         <body><main><h1>Can't reach {h}</h1><p class=\"lead\">{msg}</p>\
         <p>Check the address and your connection, then <a href=\"{u}\">try again</a>.</p>\
         <div class=\"code\">{u}</div></main></body></html>",
        h = esc(if h.is_empty() { url } else { h }),
        msg = esc(message),
        u = esc(url)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_render_and_escape() {
        let mut p = Profile::open(std::env::temp_dir().join("kalpa-pages-test-none"));
        p.history.visit("https://x.test/</script><b>", "</script>");
        for u in [NEWTAB, HISTORY, BOOKMARKS, DOWNLOADS, SETTINGS] {
            let h = render(u, &p, "0.1").unwrap();
            assert!(h.contains("DATA ="), "{u}");
        }
        let h = render(HISTORY, &p, "0.1").unwrap();
        assert!(!h.contains("</script><b>"));
        assert!(render("kalpa://nope", &p, "0.1").is_none());
        assert!(error_page("https://a.test/<x>", "No such host").contains("&lt;x&gt;"));
    }
}
