//! kalpa-shortcuts, Shortcuts: build a shortcut from actions that run in
//! order, each handing its result to the next, and run it with a click or
//! from Kalpa Bar (`kalpa-shortcuts --run ID`). See src/shortcuts.rs.

use kalpa_shell::{
    shortcuts::{self, Field, Host, Library, Outcome, Shortcut, ACTIONS, CATEGORIES, ICONS},
    Icons, KDialog, ScAction, ScStep, ScTile, ShortcutsWindow,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, VecModel};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("kalpa-shortcuts {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let r = match args.iter().position(|a| a == "--run") {
        Some(i) => run_one(args.get(i + 1).map(String::as_str).unwrap_or("")),
        None => run_app(),
    };
    if let Err(e) = r {
        eprintln!("kalpa-shortcuts: {e}");
        std::process::exit(1);
    }
}

// ---- Dialogs (Ask for Input, Show Result), shown from the run's thread ----

thread_local! {
    static DIALOGS: RefCell<HashMap<usize, KDialog>> = RefCell::default();
}
static NEXT_DIALOG: AtomicUsize = AtomicUsize::new(1);

/// Shows a dialog on the UI thread; `tx` gets the answer (None: Stop).
fn dialog(heading: &str, body: &str, ask: Option<&str>, more: bool, tx: mpsc::Sender<Option<String>>) {
    let Ok(d) = KDialog::new() else {
        let _ = tx.send(None);
        return;
    };
    let id = NEXT_DIALOG.fetch_add(1, Ordering::Relaxed);
    d.set_heading(heading.into());
    d.set_body(body.into());
    d.set_ask(ask.is_some());
    d.set_answer(ask.unwrap_or("").into());
    d.set_ok_label(if ask.is_some() || more { "Continue".into() } else { "Done".into() });
    d.set_cancel_label("Stop".into());
    d.set_show_cancel(ask.is_some() || more);
    let tx = Rc::new(RefCell::new(Some(tx)));
    let close = move |answer: Option<String>| {
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(answer);
        }
        // Not from inside the dialog's own callback.
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(d) = DIALOGS.with(|m| m.borrow_mut().remove(&id)) {
                let _ = d.hide();
            }
        });
    };
    let c = close.clone();
    d.on_ok(move |a| c(Some(a.to_string())));
    let c = close.clone();
    d.on_cancel(move || c(None));
    let h = d.as_weak();
    d.on_win_move(move || {
        if let Some(d) = h.upgrade() {
            kalpa_shell::chrome::start_move(d.window());
        }
        let h = h.clone();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(d) = h.upgrade() {
                kalpa_shell::chrome::end_press(d.window());
            }
        });
    });
    let c = close;
    d.window().on_close_requested(move || {
        c(None);
        slint::CloseRequestResponse::KeepWindowShown
    });
    let _ = d.show();
    DIALOGS.with(|m| m.borrow_mut().insert(id, d));
}

/// Runs on the run's own thread; reaches the UI through the event loop.
struct ThreadHost {
    name: String,
    steps: usize,
    at: usize,
    stop: Arc<AtomicBool>,
    progress: Option<Box<dyn Fn(usize) + Send>>,
}

impl ThreadHost {
    fn ask_ui(&self, heading: &str, body: &str, ask: Option<&str>) -> Option<String> {
        let (tx, rx) = mpsc::channel();
        let (h, b, a) = (heading.to_string(), body.to_string(), ask.map(str::to_string));
        let more = self.at + 1 < self.steps;
        slint::invoke_from_event_loop(move || dialog(&h, &b, a.as_deref(), more, tx)).ok()?;
        rx.recv().ok().flatten()
    }
}

impl Host for ThreadHost {
    fn ask(&mut self, question: &str, default: &str) -> Option<String> {
        self.ask_ui(question, "", Some(default))
    }
    fn show(&mut self, _title: &str, text: &str) -> bool {
        let name = self.name.clone();
        self.ask_ui(&name, text, None).is_some()
    }
    fn spawn(&mut self, cmd: &str) {
        kalpa_shell::platform::spawn(cmd);
    }
    fn step(&mut self, i: usize) {
        self.at = i;
        if let Some(p) = &self.progress {
            p(i);
        }
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// `kalpa-shortcuts --run ID`: runs one shortcut with no window of its own.
fn run_one(key: &str) -> Result<(), Box<dyn std::error::Error>> {
    slint::set_xdg_app_id("org.kalpa.shortcuts")?;
    let lib = shortcuts::load();
    let Some(sc) = shortcuts::find(&lib, key).cloned() else {
        let (tx, rx) = mpsc::channel();
        dialog("No such shortcut", &format!("There's no shortcut called “{key}”."), None, false, tx);
        std::thread::spawn(move || {
            let _ = rx.recv();
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        });
        slint::run_event_loop_until_quit()?;
        return Ok(());
    };
    std::thread::spawn(move || {
        let mut host = ThreadHost { name: sc.name.clone(), steps: sc.steps.len(), at: 0, stop: Arc::default(), progress: None };
        if let Err(e) = shortcuts::run(&sc, &mut host) {
            host.ask_ui(&format!("“{}” stopped", sc.name), &e, None);
        }
        let _ = slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        });
    });
    slint::run_event_loop_until_quit()?;
    Ok(())
}

// ---- The app ----

struct Running {
    index: usize,
    step: usize,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    lib: Library,
    page: i32,
    query: String,
    filter: String,
    /// Shortcut index of each tile shown.
    shown: Vec<usize>,
    editing: Option<usize>,
    running: Option<Running>,
}

struct App {
    ui: ShortcutsWindow,
    st: RefCell<State>,
    toast: Timer,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn with_app(f: impl FnOnce(&App)) {
    if let Some(a) = APP.with(|a| a.borrow().clone()) {
        f(&a);
    }
}

fn hex(c: u32) -> slint::Color {
    slint::Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

impl App {
    fn icons(&self) -> Icons<'_> {
        self.ui.global::<Icons>()
    }

    fn save(&self) {
        let _ = shortcuts::save(&self.st.borrow().lib);
    }

    fn say(&self, text: impl Into<SharedString>) {
        self.ui.set_toast(text.into());
        let h = self.ui.as_weak();
        self.toast.start(slint::TimerMode::SingleShot, Duration::from_millis(2800), move || {
            if let Some(u) = h.upgrade() {
                u.set_toast(SharedString::new());
            }
        });
    }

    fn tile(&self, s: &Shortcut, note: &str, run: Option<&Running>) -> ScTile {
        ScTile {
            name: s.name.clone().into(),
            icon: shortcuts::icon_path(&self.icons(), &s.icon),
            color: shortcuts::color(s.color),
            detail: shortcuts::count_text(s.steps.len()).into(),
            note: note.into(),
            running: run.is_some(),
            status: run.map(|r| format!("Step {} of {}", r.step + 1, s.steps.len().max(1))).unwrap_or_default().into(),
        }
    }

    fn show_tiles(&self) {
        let mut st = self.st.borrow_mut();
        let q = st.query.trim().to_lowercase();
        st.shown = (0..st.lib.shortcuts.len()).filter(|&i| q.is_empty() || st.lib.shortcuts[i].name.to_lowercase().contains(&q)).collect();
        let tiles: Vec<ScTile> = st
            .shown
            .iter()
            .map(|&i| self.tile(&st.lib.shortcuts[i], "", st.running.as_ref().filter(|r| r.index == i)))
            .collect();
        self.ui.set_tiles(ModelRc::new(VecModel::from(tiles)));
        self.ui.set_page(st.page);
    }

    fn show_starters(&self) {
        let tiles: Vec<ScTile> = shortcuts::starters().iter().map(|(s, note)| self.tile(s, note, None)).collect();
        self.ui.set_starters(ModelRc::new(VecModel::from(tiles)));
    }

    fn show_editor(&self) {
        let st = self.st.borrow();
        let Some(s) = st.editing.and_then(|i| st.lib.shortcuts.get(i)) else { return };
        self.ui.set_name(s.name.clone().into());
        self.ui.set_color_index(s.color as i32);
        self.ui.set_icon_index(ICONS.iter().position(|i| *i == s.icon).map(|i| i as i32).unwrap_or(0));
        self.ui.set_tint(shortcuts::color(s.color));
        self.ui.set_glyph(shortcuts::icon_path(&self.icons(), &s.icon));
        self.ui.set_in_bar(s.in_bar);
        let running = st.running.as_ref().filter(|r| Some(r.index) == st.editing);
        self.ui.set_running(running.is_some());
        self.ui.set_running_step(running.map(|r| r.step as i32).unwrap_or(-1));
        drop(st);
        self.show_steps();
    }

    fn show_steps(&self) {
        let st = self.st.borrow();
        let Some(s) = st.editing.and_then(|i| st.lib.shortcuts.get(i)) else { return };
        let icons = self.icons();
        let rows: Vec<ScStep> = s
            .steps
            .iter()
            .map(|step| {
                let def = shortcuts::action(&step.kind);
                let mut row = ScStep {
                    title: def.map(|d| d.title).unwrap_or("Unknown action").into(),
                    icon: shortcuts::icon_path(&icons, def.map(|d| d.icon).unwrap_or("")),
                    tint: hex(shortcuts::category_color(def.map(|d| d.category).unwrap_or(""))),
                    ..Default::default()
                };
                let field = |f: Field, value: &str| -> (SharedString, SharedString, SharedString, ModelRc<SharedString>, i32) {
                    match f {
                        Field::None => Default::default(),
                        Field::Text(label, hint) => (label.into(), value.into(), hint.into(), ModelRc::default(), 0),
                        Field::Choice(label, items) => (
                            label.into(),
                            value.into(),
                            SharedString::new(),
                            ModelRc::new(VecModel::from(items.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>())),
                            items.iter().position(|x| *x == value).unwrap_or(0) as i32,
                        ),
                    }
                };
                if let Some(d) = def {
                    (row.a_label, row.a, row.a_hint, row.a_choices, row.a_choice) = field(d.a, &step.a);
                    (row.b_label, row.b, row.b_hint, row.b_choices, row.b_choice) = field(d.b, &step.b);
                }
                row
            })
            .collect();
        self.ui.set_steps(ModelRc::new(VecModel::from(rows)));
    }

    fn show_actions(&self) {
        let q = self.st.borrow().filter.trim().to_lowercase();
        let icons = self.icons();
        let mut rows = Vec::new();
        for (cat, tint) in CATEGORIES {
            let hits: Vec<_> = ACTIONS
                .iter()
                .filter(|a| a.category == *cat)
                .filter(|a| q.is_empty() || a.title.to_lowercase().contains(&q) || a.summary.to_lowercase().contains(&q) || cat.to_lowercase().contains(&q))
                .collect();
            if hits.is_empty() {
                continue;
            }
            rows.push(ScAction { title: cat.to_uppercase().into(), header: true, ..Default::default() });
            for a in hits {
                rows.push(ScAction {
                    kind: a.kind.into(),
                    title: a.title.into(),
                    summary: a.summary.into(),
                    icon: shortcuts::icon_path(&icons, a.icon),
                    tint: hex(*tint),
                    header: false,
                });
            }
        }
        self.ui.set_actions(ModelRc::new(VecModel::from(rows)));
    }

    /// Changes the shortcut being edited, then saves.
    fn edit(&self, f: impl FnOnce(&mut Shortcut)) {
        {
            let mut st = self.st.borrow_mut();
            let Some(i) = st.editing else { return };
            let Some(s) = st.lib.shortcuts.get_mut(i) else { return };
            f(s);
        }
        self.save();
    }

    fn open_editor(&self, index: usize) {
        {
            let mut st = self.st.borrow_mut();
            st.editing = Some(index);
            st.page = 2;
        }
        self.show_editor();
        self.ui.set_page(2);
    }

    fn start(&self, index: usize) {
        let sc = {
            let st = self.st.borrow();
            if let Some(r) = &st.running {
                let name = st.lib.shortcuts.get(r.index).map(|s| s.name.clone()).unwrap_or_default();
                drop(st);
                self.say(format!("“{name}” is still running: stop it first."));
                return;
            }
            match st.lib.shortcuts.get(index) {
                Some(s) => s.clone(),
                None => return,
            }
        };
        if sc.steps.is_empty() {
            self.say(format!("“{}” has no actions yet: click ⋯ to add some.", sc.name));
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.st.borrow_mut().running = Some(Running { index, step: 0, stop: stop.clone() });
        self.refresh();
        let progress = Box::new(move |i: usize| {
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| {
                    if let Some(r) = app.st.borrow_mut().running.as_mut() {
                        r.step = i;
                    }
                    app.refresh();
                });
            });
        });
        std::thread::spawn(move || {
            let mut host = ThreadHost { name: sc.name.clone(), steps: sc.steps.len(), at: 0, stop, progress: Some(progress) };
            let res = shortcuts::run(&sc, &mut host);
            let name = sc.name.clone();
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| {
                    app.st.borrow_mut().running = None;
                    app.refresh();
                    match res {
                        Ok(Outcome::Done(_)) => app.say(format!("“{name}” finished.")),
                        Ok(Outcome::Stopped) => app.say(format!("“{name}” stopped.")),
                        Err(e) => app.say(format!("“{name}” stopped. {e}")),
                    }
                });
            });
        });
    }

    fn refresh(&self) {
        let page = self.st.borrow().page;
        if page == 2 {
            let st = self.st.borrow();
            let running = st.running.as_ref().filter(|r| Some(r.index) == st.editing);
            self.ui.set_running(running.is_some());
            self.ui.set_running_step(running.map(|r| r.step as i32).unwrap_or(-1));
        } else {
            self.show_tiles();
        }
    }
}

fn run_app() -> Result<(), Box<dyn std::error::Error>> {
    let ui = ShortcutsWindow::new()?;
    slint::set_xdg_app_id("org.kalpa.shortcuts")?;
    let app = Rc::new(App { ui, st: RefCell::new(State { lib: shortcuts::load(), ..Default::default() }), toast: Timer::default() });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    let ui = &app.ui;
    ui.set_colors(ModelRc::new(VecModel::from((0..shortcuts::COLORS.len()).map(shortcuts::color).collect::<Vec<_>>())));
    ui.set_icons(ModelRc::new(VecModel::from(ICONS.iter().map(|n| shortcuts::icon_path(&app.icons(), n)).collect::<Vec<_>>())));
    app.show_tiles();
    app.show_starters();
    app.show_actions();

    ui.on_view(|p| {
        with_app(|app| {
            app.st.borrow_mut().page = p;
            app.ui.set_page(p);
            app.show_tiles();
        })
    });
    ui.on_search(|q| {
        with_app(|app| {
            app.st.borrow_mut().query = q.to_string();
            app.show_tiles();
        })
    });
    ui.on_run(|t| {
        with_app(|app| {
            let i = app.st.borrow().shown.get(t as usize).copied();
            if let Some(i) = i {
                app.start(i);
            }
        })
    });
    ui.on_stop(|| {
        with_app(|app| {
            if let Some(r) = &app.st.borrow().running {
                r.stop.store(true, Ordering::Relaxed);
            }
        })
    });
    ui.on_edit(|t| {
        with_app(|app| {
            let i = app.st.borrow().shown.get(t as usize).copied();
            if let Some(i) = i {
                app.open_editor(i);
            }
        })
    });
    ui.on_add_starter(|k| {
        with_app(|app| {
            let mut s = shortcuts::starter(k as usize);
            {
                let mut st = app.st.borrow_mut();
                if st.lib.shortcuts.iter().any(|x| x.id == s.id) {
                    s.id = shortcuts::new_id();
                }
                if st.lib.shortcuts.iter().any(|x| x.name == s.name) {
                    let base = s.name.clone();
                    let mut n = 2;
                    while st.lib.shortcuts.iter().any(|x| x.name == s.name) {
                        s.name = format!("{base} {n}");
                        n += 1;
                    }
                }
                st.lib.shortcuts.push(s.clone());
            }
            app.save();
            app.show_tiles();
            app.say(format!("Added “{}” to your shortcuts.", s.name));
        })
    });
    ui.on_new_shortcut(|| {
        with_app(|app| {
            let i = {
                let mut st = app.st.borrow_mut();
                let mut name = "New Shortcut".to_string();
                let mut n = 2;
                while st.lib.shortcuts.iter().any(|x| x.name == name) {
                    name = format!("New Shortcut {n}");
                    n += 1;
                }
                let color = st.lib.shortcuts.len() % shortcuts::COLORS.len();
                st.lib.shortcuts.push(Shortcut { id: shortcuts::new_id(), name, color, icon: "sparkle".into(), in_bar: true, steps: Vec::new() });
                st.lib.shortcuts.len() - 1
            };
            app.save();
            app.open_editor(i);
        })
    });
    ui.on_back(|| {
        with_app(|app| {
            {
                let mut st = app.st.borrow_mut();
                st.page = 0;
                st.editing = None;
            }
            app.show_tiles();
        })
    });
    ui.on_rename(|name| {
        with_app(|app| {
            let name = name.trim().to_string();
            if !name.is_empty() {
                app.edit(|s| s.name = name);
            }
        })
    });
    ui.on_pick_color(|c| {
        with_app(|app| {
            app.edit(|s| s.color = c as usize);
            app.ui.set_color_index(c);
            app.ui.set_tint(shortcuts::color(c as usize));
        })
    });
    ui.on_pick_icon(|k| {
        with_app(|app| {
            let name = ICONS.get(k as usize).copied().unwrap_or("sparkle");
            app.edit(|s| s.icon = name.into());
            app.ui.set_icon_index(k);
            app.ui.set_glyph(shortcuts::icon_path(&app.icons(), name));
        })
    });
    ui.on_set_in_bar(|v| with_app(|app| app.edit(|s| s.in_bar = v)));
    ui.on_delete_current(|| {
        with_app(|app| {
            {
                let mut st = app.st.borrow_mut();
                if let Some(i) = st.editing.take() {
                    if st.running.as_ref().is_some_and(|r| r.index == i) {
                        drop(st);
                        app.say("Stop the shortcut before deleting it.");
                        app.st.borrow_mut().editing = Some(i);
                        return;
                    }
                    let gone = st.lib.shortcuts.remove(i);
                    // A run's index points past the removed one.
                    if let Some(r) = st.running.as_mut() {
                        if r.index > i {
                            r.index -= 1;
                        }
                    }
                    st.page = 0;
                    drop(st);
                    app.say(format!("Deleted “{}”.", gone.name));
                }
            }
            app.save();
            app.show_tiles();
        })
    });
    ui.on_run_current(|| {
        with_app(|app| {
            let i = app.st.borrow().editing;
            if let Some(i) = i {
                app.start(i);
            }
        })
    });
    ui.on_add_action(|kind| {
        with_app(|app| {
            app.edit(|s| s.steps.push(shortcuts::new_step(&kind)));
            app.show_steps();
        })
    });
    ui.on_filter_actions(|q| {
        with_app(|app| {
            app.st.borrow_mut().filter = q.to_string();
            app.show_actions();
        })
    });
    ui.on_step_edited(|i, f, text| {
        // The field keeps its own text: no model rebuild, so it keeps focus.
        with_app(|app| {
            app.edit(|s| {
                if let Some(st) = s.steps.get_mut(i as usize) {
                    if f == 0 {
                        st.a = text.to_string();
                    } else {
                        st.b = text.to_string();
                    }
                }
            })
        })
    });
    ui.on_step_picked(|i, f, k| {
        with_app(|app| {
            app.edit(|s| {
                let Some(st) = s.steps.get_mut(i as usize) else { return };
                let Some(def) = shortcuts::action(&st.kind) else { return };
                let field = if f == 0 { def.a } else { def.b };
                if let Field::Choice(_, items) = field {
                    if let Some(v) = items.get(k as usize) {
                        if f == 0 {
                            st.a = (*v).into();
                        } else {
                            st.b = (*v).into();
                        }
                    }
                }
            })
        })
    });
    ui.on_step_move(|i, d| {
        with_app(|app| {
            app.edit(|s| {
                let (i, j) = (i as usize, (i + d) as usize);
                if i < s.steps.len() && j < s.steps.len() {
                    s.steps.swap(i, j);
                }
            });
            app.show_steps();
        })
    });
    ui.on_step_remove(|i| {
        with_app(|app| {
            app.edit(|s| {
                if (i as usize) < s.steps.len() {
                    s.steps.remove(i as usize);
                }
            });
            app.show_steps();
        })
    });
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        with_app(|app| {
            if let Some(r) = &app.st.borrow().running {
                r.stop.store(true, Ordering::Relaxed);
            }
            app.save();
        });
        let _ = slint::quit_event_loop();
    });
    ui.run()?;
    app.save();
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}
