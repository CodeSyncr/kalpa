//! Kalpa Code: a small native code editor (ADR-0048).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod anim; mod buffer; mod cdp; mod claude; mod claude_view; mod comet; mod config; mod css; mod dap; mod debug; mod editor; mod eslint; mod extensions; mod find; mod fixes; mod format; mod git; mod history; mod host; mod hunks; mod icons; mod keys; mod library; mod kit; mod listen; mod lsp; mod markdown; mod menu; #[cfg_attr(not(unix), path = "node_none.rs")] mod node; mod output; mod palette; mod plugins; mod readme; mod recover; mod refactor; mod resume; mod rg; mod shortcuts; mod srcmap; mod side; mod talks; mod tailwind; mod tasks; mod terminal; mod theme; mod ticket; mod tools; mod update; mod voice; mod watch; mod views; mod when; mod workspace; mod zed;
use config::Settings;
use gpui::{prelude::*, *};
use std::{borrow::Cow, path::PathBuf, sync::Arc};
use workspace::*;

actions!(app, [Quit, Hide, HideOthers, ShowAll, Minimize, Zoom, FullScreen]);

/// Under a test script the window stays off the screen.
fn quiet() -> bool { cfg!(feature = "shot") && std::env::var_os("KALPA_CODE_SHOT").is_some() }

pub fn open_window(paths: Vec<PathBuf>, cx: &mut App) { open_with(paths, None, cx) }
fn open_with(paths: Vec<PathBuf>, lost: Option<recover::Lost>, cx: &mut App) {
    let n = cx.windows().len() as f32;
    let size = cx.primary_display().map(|d| d.bounds().size).unwrap_or(size(px(1440.), px(900.)));
    let (w, h) = (f32::from(size.width).min(1440.) * 0.9, f32::from(size.height).min(960.) * 0.88);
    let at = point(px((f32::from(size.width) - w) / 2. + n * 26.), px((f32::from(size.height) - h) / 2. + n * 26.));
    let o = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(at, gpui::size(px(w), px(h))))),
        titlebar: Some(TitlebarOptions { title: Some("Kalpa Code".into()), appears_transparent: cfg!(target_os = "macos"), traffic_light_position: Some(point(px(13.), px(12.))) }),
        window_min_size: Some(gpui::size(px(640.), px(420.))),
        show: !quiet(), focus: !quiet(),
        app_id: Some("kalpa-code".into()),
        ..Default::default()
    };
    cx.open_window(o, |window, cx| cx.new(|cx| { let mut w = Workspace::new(paths, window, cx); if let Some(l) = lost { w.bring_back(l, window, cx); } w })).detach_and_log_err(cx);
}
/// Opens what was asked for, and the windows of an app that didn't close as it should.
fn first_windows(paths: Vec<PathBuf>, cx: &mut App) {
    let (mut lost, aside) = recover::lost();
    let full = |p: &PathBuf| std::fs::canonicalize(p).unwrap_or(p.clone());
    let want: Vec<PathBuf> = paths.iter().map(full).collect();
    if !paths.is_empty() {
        // The folder that was asked for may be one of them. Others matter only if they hold unsaved work.
        let i = lost.iter().position(|l| !l.roots.is_empty() && l.roots.iter().all(|r| want.contains(&full(r))));
        let same = i.map(|i| lost.remove(i));
        let same = same.filter(|l| { if l.files.is_empty() { recover::forget(&l.dir); } !l.files.is_empty() });
        open_with(paths, same, cx);
        lost.retain(|l| { if l.files.is_empty() { recover::forget(&l.dir); } !l.files.is_empty() });
    } else if lost.is_empty() { open_window(vec![], cx); }
    for l in lost { open_with(l.roots.clone(), Some(l), cx); }
    if let Some(p) = aside {
        in_front(cx, move |w, _, cx| { w.toast(format!("Files that couldn't be opened again were set aside in {}", p.display()), true, cx); cx.reveal_path(&p); });
    }
}
fn with_window(cx: &mut App, paths: Vec<PathBuf>) {
    let (dirs, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_dir() || p.extension().is_some_and(|e| e == "code-workspace"));
    let front = cx.active_window().or_else(|| cx.windows().first().copied()).and_then(|w| w.downcast::<Workspace>());
    match front {
        Some(h) => { let _ = h.update(cx, |w, window, cx| { if !dirs.is_empty() { w.go_folder(dirs, window, cx); } for f in files { w.open(&f, None, false, window, cx); } window.activate_window(); }); }
        None => open_window(dirs.into_iter().chain(files).collect(), cx),
    }
}
/// `kalpacode://extension/kalpa.dart`, from a page of the library on the web.
fn page_of(url: &str) -> Option<String> { let id = url.strip_prefix("kalpacode://extension/")?.trim_end_matches('/'); (id.len() < 200 && id.contains('.') && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))).then(|| id.to_string()) }
fn show_page(cx: &mut App, id: String) { in_front(cx, |w, window, cx| w.find_and_show(id, window, cx)); }
/// Does something in the front window, once there is one: a new one takes a moment.
fn in_front(cx: &mut App, f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static) {
    cx.spawn(async move |cx| for _ in 0..200 {
        if let Some(h) = cx.update(|cx| cx.active_window().or_else(|| cx.windows().first().copied()).and_then(|w| w.downcast::<Workspace>())) { let _ = h.update(cx, f); return; }
        cx.background_executor().timer(std::time::Duration::from_millis(25)).await;
    }).detach();
}
fn path_of(url: &str) -> Option<PathBuf> { if url.starts_with("file://") { lsp::from_uri(url) } else { None } }

pub fn app_keys() -> Vec<KeyBinding> { vec![KeyBinding::new("cmd-q", Quit, None), KeyBinding::new("cmd-h", Hide, None), KeyBinding::new("alt-cmd-h", HideOthers, None), KeyBinding::new("cmd-m", Minimize, None), KeyBinding::new("ctrl-cmd-f", FullScreen, None)] }
pub fn menus() -> Vec<Menu> {
    fn m(n: &'static str, a: impl Action) -> MenuItem { MenuItem::action(n, a) }
    vec![
        Menu::new("Kalpa Code").items([m("About Kalpa Code", About), m("Check for Updates…", CheckUpdates), MenuItem::separator(), m("Settings…", OpenSettings), m("Keyboard Shortcuts…", OpenKeys), m("Color Theme…", PickTheme), m("Import from VS Code…", ImportVsCode), MenuItem::separator(), MenuItem::os_submenu("Services", SystemMenuType::Services), MenuItem::separator(), m("Hide Kalpa Code", Hide), m("Hide Others", HideOthers), m("Show All", ShowAll), MenuItem::separator(), m("Quit Kalpa Code", Quit)]),
        Menu::new("File").items([m("New File", NewFile), m("New Window", NewWindow), MenuItem::separator(), m("Open Folder…", OpenFolder), m("Open File…", OpenFile), m("Open Recent…", OpenRecent), m("Clone Repository…", GitClone), MenuItem::separator(), m("Add Folder to Workspace…", AddFolder), m("Save Workspace As…", SaveWorkspace), MenuItem::separator(), m("Save", Save), m("Save As…", SaveAs), m("Save All", SaveAll), MenuItem::separator(), m("Close Editor", CloseTab), m("Close Folder", CloseFolder), m("Close Window", CloseWindow)]),
        Menu::new("Edit").items([MenuItem::os_action("Undo", editor::Undo, OsAction::Undo), MenuItem::os_action("Redo", editor::Redo, OsAction::Redo), MenuItem::separator(), MenuItem::os_action("Cut", editor::Cut, OsAction::Cut), MenuItem::os_action("Copy", editor::Copy, OsAction::Copy), MenuItem::os_action("Paste", editor::Paste, OsAction::Paste), MenuItem::os_action("Select All", editor::SelectAll, OsAction::SelectAll), MenuItem::separator(), m("Find", editor::Find), m("Replace", editor::Replace), m("Find in Files", ShowSearch), MenuItem::separator(), m("Toggle Line Comment", editor::ToggleComment), m("Format Document", editor::FormatDoc)]),
        Menu::new("View").items([m("Command Palette…", Commands), MenuItem::separator(), m("Explorer", ShowExplorer), m("Search", ShowSearch), m("Source Control", ShowGit), m("Run and Debug", ShowRun), m("Extensions", ShowExtensions), m("Problems", ShowProblems), m("Output", ShowOutput), m("Debug Console", ShowDebug), MenuItem::separator(), m("Side Bar", ToggleSide), m("Panel", TogglePanel), m("Minimap", ToggleMap), m("Word Wrap", editor::WordWrap), m("Split Editor Right", SplitRight), MenuItem::separator(), m("Zoom In", ZoomIn), m("Zoom Out", ZoomOut), m("Reset Zoom", ZoomReset), m("Full Screen", FullScreen)]),
        Menu::new("Go").items([m("Go to File…", QuickOpen), m("Go to Symbol in Editor…", GoToSymbol), m("Go to Symbol in Workspace…", AllSymbols), m("Go to Line…", GoToLine), m("Go to Definition", editor::Definition), m("Find All References", editor::References), m("Next Problem", editor::NextProblem), MenuItem::separator(), m("Next Editor", NextTab), m("Previous Editor", PrevTab)]),
        Menu::new("Run").items([m("Start or Continue", DebugGo), m("Stop", DebugStop), m("Restart", DebugRestart), m("Pause", DebugPause), MenuItem::separator(), m("Step Over", StepOver), m("Step Into", StepInto), m("Step Out", StepOut), MenuItem::separator(), m("Toggle Breakpoint", ToggleBreak), m("Choose What to Debug…", PickLaunch), m("Edit launch.json", EditLaunch)]),
        Menu::new("Claude").items([m("Focus Claude", FocusClaude), m("Show or Hide", ToggleClaude), m("New Conversation", NewClaude), m("New Conversation in a Tab", ClaudeTab), m("Mention File or Selection", AskSelection)]),
        Menu::new("Terminal").items([m("Show or Hide", ToggleTerminal), m("New Terminal", NewTerminal), MenuItem::separator(), m("Run Task…", RunTask(None)), m("Run Build Task", BuildTask), m("Run Test Task", TestTask), m("Rerun Last Task", RerunTask), m("Stop Task", StopTask), m("Open tasks.json", EditTasks)]),
        Menu::new("Window").items([m("Minimize", Minimize), m("Zoom", Zoom)]),
        Menu::new("Help").items([m("Welcome", Welcome)]),
    ]
}

fn start(cx: &mut App) {
    let fonts = std::fs::read_dir(config::assets().join("fonts")).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "ttf")).filter_map(|e| std::fs::read(e.path()).ok()).map(Cow::Owned).collect();
    if let Err(e) = cx.text_system().add_fonts(fonts) { eprintln!("fonts: {e}"); }
    // A login shell can take a second to start; ask it before anything needs the answer.
    std::thread::spawn(|| {
        config::shell_env();
        // Holding a key repeats it, as an editor needs, rather than offering accents. Counts from the next start.
        if std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/")) { let _ = std::process::Command::new("/usr/bin/defaults").args(["write", "org.kalpa.code", "ApplePressAndHoldEnabled", "-bool", "false"]).status(); }
    });
    let hl = Arc::new(irosashi::Highlighter::new().expect("the built-in grammars load"));
    let set = extensions::scan();
    extensions::load_grammars(&set, &hl);
    let s = Settings::load();
    let (theme, icons) = (s.str("workbench.colorTheme", theme::DEFAULT).to_string(), s.str("workbench.iconTheme", "vs-seti").to_string());
    kit::user(&s.map);
    cx.set_global(s);
    cx.set_global(theme::Lang(hl));
    plugins::learn(&set);
    cx.set_global(set);
    cx.set_global(theme::RulesCache::default());
    theme::apply(cx, &theme);
    let f = icons::FileIcons::load(cx, &icons);
    cx.set_global(f);
    update::start(cx);
    keys::apply(cx);
    // Only a Mac keeps an app that has no window.
    #[cfg(not(target_os = "macos"))]
    cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit() }).detach();
    cx.on_action(|_: &NewWindow, cx| open_window(vec![], cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    // A shortcut arrives while its window is in use, when it can't be asked anything; wait until it is free.
    cx.on_action(|_: &Quit, cx| cx.defer(quit));
    // With no window open these still work.
    cx.on_action(|_: &OpenFolder, cx| { if cx.windows().is_empty() { open_window(vec![], cx) } });
    let front = |cx: &mut App, f: fn(&mut Window)| cx.defer(move |cx| if let Some(w) = cx.active_window() { let _ = w.update(cx, |_, w, _| f(w)); });
    cx.on_action(move |_: &Minimize, cx| front(cx, |w| w.minimize_window()));
    cx.on_action(move |_: &Zoom, cx| front(cx, |w| w.zoom_window()));
    cx.on_action(move |_: &FullScreen, cx| front(cx, |w| w.toggle_fullscreen()));
}
/// Closes every window in turn; one with unsaved files asks first, and the app stays if it says no.
fn quit(cx: &mut App) {
    let mut wait = false;
    for h in cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()) {
        // A window that can't answer is taken to have something to save.
        if h.update(cx, |w, window, cx| if w.may_close(window, cx) { window.remove_window() } else { wait = true }).is_err() { wait = true; }
    }
    if !wait { cx.quit(); } else { cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit() }).detach(); }
}

fn main() {
    if rg::wanted() { rg::run() }
    if std::env::args_os().nth(1).is_some_and(|a| a == update::ARG) { update::run() }
    if std::env::args_os().nth(1).is_some_and(|a| a == host::ARG) { host::run() }
    if std::env::args_os().nth(1).is_some_and(|a| a == host::NODE) { host::script() }
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(|a| a.to_str().and_then(path_of).unwrap_or_else(|| a.into())).filter(|p| p.exists()).collect();
    // Linux and Windows hand over a link like this.
    let link: Vec<String> = std::env::args().skip(1).filter_map(|a| page_of(&a)).collect();
    output::listen();
    let app = gpui_platform::application();
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
    app.on_open_urls(move |u| { let _ = tx.unbounded_send(u); });
    app.on_reopen(|cx| if cx.windows().is_empty() { open_window(vec![], cx) });
    app.run(move |cx| {
        start(cx);
        cx.spawn(async move |cx| {
            use futures::StreamExt;
            // Finder sends the files just after launch; wait for them, so there is one window and not two.
            let (mut first, mut pages) = (paths, link);
            if first.is_empty() { cx.background_executor().timer(std::time::Duration::from_millis(60)).await; while let Ok(u) = rx.try_recv() { first.extend(u.iter().filter_map(|u| path_of(u))); pages.extend(u.iter().filter_map(|u| page_of(u))); } }
            cx.update(|cx| { first_windows(first, cx); for id in pages { show_page(cx, id); } });
            while let Some(u) = rx.next().await {
                let p: Vec<PathBuf> = u.iter().filter_map(|u| path_of(u)).collect();
                cx.update(|cx| { with_window(cx, p); for id in u.iter().filter_map(|u| page_of(u)) { show_page(cx, id); } });
            }
        }).detach();
        #[cfg(feature = "shot")] shot::run(cx);
        if !quiet() { cx.activate(true); }
    });
}

/// Counts how often a view is drawn, when KALPA_CODE_FRAMES is set in a test build.
pub fn drawn(_what: &'static str) {
    #[cfg(feature = "shot")]
    {
        use std::{collections::BTreeMap, sync::{LazyLock, Mutex}, time::Instant};
        static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("KALPA_CODE_FRAMES").is_some());
        static SEEN: LazyLock<Mutex<(Instant, BTreeMap<&'static str, u32>)>> = LazyLock::new(|| Mutex::new((Instant::now(), BTreeMap::new())));
        if !*ON { return; }
        let mut g = SEEN.lock().unwrap();
        *g.1.entry(_what).or_insert(0) += 1;
        if g.0.elapsed().as_secs_f32() >= 2. { eprintln!("drawn in {:.1} s: {:?}", g.0.elapsed().as_secs_f32(), g.1); *g = (Instant::now(), BTreeMap::new()); }
    }
}

/// Lets a test drive the window and save pictures of it, without the screen or the keyboard.
/// KALPA_CODE_SHOT is a list such as `wait 800; keys cmd-b; type hello; shot /tmp/a.png; quit`.
#[cfg(feature = "shot")]
mod shot {
    use gpui::*;
    use std::time::Duration;
    pub fn run(cx: &mut App) {
        let Ok(script) = std::env::var("KALPA_CODE_SHOT") else { return };
        let script: &'static str = script.leak();
        // Questions show inside the window, where the script can answer them.
        cx.set_prompt_builder(gpui::fallback_prompt_renderer);
        let mut at = 0;
        cx.spawn(async move |cx| for s in script.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (c, a) = s.split_once(' ').unwrap_or((s, ""));
            // macOS draws no frames for a window that isn't on the screen, so draw them here.
            let frame = |cx: &mut AsyncApp| cx.update(|cx| for w in cx.windows() { let _ = w.update(cx, |_, w, cx| { w.refresh(); w.draw(cx).clear(cx); }); });
            if c == "wait" { for _ in 0..a.parse::<u64>().unwrap_or(500) / 25 { cx.background_executor().timer(Duration::from_millis(25)).await; frame(cx); } continue; }
            // Other windows: "open" makes one for a folder, "window" picks the one the next steps are for.
            if c == "window" { at = a.parse().unwrap_or(0); continue; }
            if c == "open" { cx.update(|cx| super::open_window(vec![a.into()], cx)); continue; }
            frame(cx);
            let _ = cx.update(|cx| {
                if c == "quit" { return cx.quit(); }
                let Some(w) = cx.windows().get(at).copied() else { return eprintln!("no window for {s}") };
                let _ = w.update(cx, |_, w, cx| match c {
                    "keys" => for k in a.split(' ') { match Keystroke::parse(k) { Ok(k) => { w.dispatch_keystroke(k, cx); } Err(e) => eprintln!("{e}") } },
                    "type" => for ch in a.chars() { let key = if ch == ' ' { "space".into() } else { ch.to_string() }; w.dispatch_keystroke(Keystroke { modifiers: Modifiers::default(), key, key_char: Some(ch.to_string()) }, cx); },
                    "click" | "rclick" | "dclick" | "cclick" | "move" => { let mut n = a.split(' ').filter_map(|x| x.parse::<f32>().ok()); let p = point(px(n.next().unwrap_or(0.)), px(n.next().unwrap_or(0.))); let b = if c == "rclick" { MouseButton::Right } else { MouseButton::Left }; let modifiers = Modifiers { platform: c == "cclick", ..Default::default() };
                        w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: p, ..Default::default() }), cx);
                        if c != "move" { for k in 1..=if c == "dclick" { 2 } else { 1 } { w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button: b, position: p, click_count: k, modifiers, ..Default::default() }), cx); w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: b, position: p, click_count: k, modifiers, ..Default::default() }), cx); } } }
                    "scroll" => { let mut n = a.split(' ').filter_map(|x| x.parse::<f32>().ok()); let p = point(px(n.next().unwrap_or(0.)), px(n.next().unwrap_or(0.)));
                        w.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: p, delta: ScrollDelta::Pixels(point(px(0.), px(n.next().unwrap_or(0.)))), ..Default::default() }), cx); }
                    "drag" | "drop" => { let mut n = a.splitn(3, ' '); let p = point(px(n.next().and_then(|x| x.parse().ok()).unwrap_or(0.)), px(n.next().and_then(|x| x.parse().ok()).unwrap_or(0.)));
                        w.dispatch_event(PlatformInput::FileDrop(match n.next() { Some(f) => FileDropEvent::Entered { position: p, paths: ExternalPaths([std::path::PathBuf::from(f)].into_iter().collect()) }, None => FileDropEvent::Submit { position: p } }), cx); }
                    "shot" => match w.render_to_image() { Ok(i) => { if let Err(e) = i.save(a) { eprintln!("{e}"); } } Err(e) => eprintln!("shot: {e}") },
                    _ => eprintln!("unknown step {c}"),
                });
            });
        }).detach();
    }
}
