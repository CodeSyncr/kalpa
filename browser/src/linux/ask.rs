//! A page's questions on Kalpa (ADR-0021): alert, confirm and prompt,
//! "leave this page?", permissions and HTTP sign-in, each a sheet over the
//! top of the page (AskWindow, in the pop-up surface); and uploads, which
//! Files chooses (`kalpa-files --pick`), as a Mac app's open panel would.
//!
//! Passkey prompts (ADR-0028) are questions too, from the browser rather
//! than WebKit: save or use a passkey, choosing the account, with the
//! account password when the site wants the user verified (pam.rs).
//!
//! A question belongs to its tab: it waits while another tab is showing and
//! comes back with its tab, it blocks only its own page, and closing the tab
//! cancels it. A permission answered once is remembered for the session.

use super::engine::{Focus, PopKind, Popup, WpeEngine};
use super::{ffi, post, take_adapter, Ev};
use kalpa_browser::browser::{TabId, WinId};
use kalpa_browser::passkeys::{Answer, Prompt, PromptKind};
use kalpa_browser::AskWindow;
use slint::{ModelRc, SharedString, VecModel};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, PhysicalSize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::io::Read;
use std::os::fd::{AsRawFd, RawFd};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};

/// How wide a sheet is (logical pixels).
const ASK_W: u32 = 440;

/// A question from WebKit (kalpa-wpe.h's `ask` callback), or a passkey
/// prompt (ASK_PASSKEY).
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    pub id: u64,
    pub kind: c_int,
    /// The site asking ("example.com").
    pub origin: String,
    pub text: String,
    pub value: String,
    pub prompt: Option<Prompt>,
    /// A passkey prompt's password didn't work: it asks again.
    pub wrong: bool,
    /// Its password is being checked: off screen meanwhile.
    pub checking: bool,
}

/// A passkey prompt, beside WebKit's kinds.
pub(crate) const ASK_PASSKEY: c_int = 100;

/// A passkey prompt's question id: the request's, kept apart from WebKit's.
pub(crate) fn passkey_id(req: u64) -> u64 {
    req | 1 << 62
}

/// Files choosing a file for an upload.
struct Picker {
    ask: u64,
    tab: TabId,
    child: Child,
    out: ChildStdout,
    read: Vec<u8>,
    watch: u32,
}

thread_local! {
    static PICKERS: RefCell<HashMap<RawFd, Picker>> = RefCell::new(HashMap::new());
    /// Where the last upload came from: the next one starts there.
    static LAST_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn answer(id: u64, ok: bool, text: &str, password: &str) {
    let t = CString::new(text.replace('\0', "")).unwrap_or_default();
    let p = CString::new(password.replace('\0', "")).unwrap_or_default();
    unsafe { ffi::kalpa_ask_answer(id, ok as c_int, t.as_ptr(), p.as_ptr()) };
}

/// The sheet's heading, message and buttons for a question.
fn words(a: &Ask) -> (String, String, &'static str, &'static str) {
    let site = if a.origin.is_empty() { "This page" } else { a.origin.as_str() };
    if let Some(p) = &a.prompt {
        let (heading, message, ok, cancel) = p.words();
        let message = if p.verify { format!("{message} Enter your account password to continue.") } else { message };
        return (heading, message, ok, cancel);
    }
    match a.kind {
        ffi::ASK_ALERT => (format!("{site} says"), a.text.clone(), "OK", ""),
        ffi::ASK_CONFIRM | ffi::ASK_PROMPT => (format!("{site} says"), a.text.clone(), "OK", "Cancel"),
        ffi::ASK_LEAVE => {
            let on = if a.origin.is_empty() { String::new() } else { format!(" on {}", a.origin) };
            ("Leave this page?".into(), format!("Changes you made{on} may not be saved."), "Leave", "Stay")
        }
        ffi::ASK_PERMISSION => (format!("Allow {site} to {}?", a.text), String::new(), "Allow", "Don't Allow"),
        _ => {
            let asks = if a.text.is_empty() {
                "This site asks for a user name and password.".to_string()
            } else {
                format!("“{}” asks for a user name and password.", a.text)
            };
            let again = if a.kind == ffi::ASK_SIGN_IN_AGAIN { "That user name or password didn't work. " } else { "" };
            (format!("Sign in to {site}"), format!("{again}{asks}"), "Sign In", "Cancel")
        }
    }
}

impl WpeEngine {
    /// A page asked something.
    pub fn ask(&mut self, tab: TabId, a: Ask) {
        if a.kind == ffi::ASK_FILES {
            pick_file(tab, a.id);
            return;
        }
        if a.kind == ffi::ASK_PERMISSION {
            if let Some(&allow) = self.decided.get(&(a.origin.clone(), a.text.clone())) {
                answer(a.id, allow, "", "");
                return;
            }
        }
        self.asks.push((tab, a));
        if let Some(i) = self.showing(tab) {
            self.show_ask(i);
        }
    }

    /// A passkey prompt for the tab's page (Engine::passkey_prompt).
    pub fn passkey_ask(&mut self, tab: TabId, req: u64, p: &Prompt) {
        let a = Ask { id: passkey_id(req), kind: ASK_PASSKEY, origin: p.rp_id.clone(), text: String::new(), value: String::new(), prompt: Some(p.clone()), wrong: false, checking: false };
        self.ask(tab, a);
    }

    /// The password for passkey request `req` was checked.
    pub fn password_checked(&mut self, req: u64, account: usize, ok: bool) {
        let id = passkey_id(req);
        let Some(pos) = self.asks.iter().position(|(_, a)| a.id == id) else { return };
        if ok {
            self.asks.remove(pos);
            post(Ev::PasskeyAnswer(req, Answer { ok: true, account, verified: true, phone: false }));
            return;
        }
        let tab = self.asks[pos].0;
        let a = &mut self.asks[pos].1;
        a.checking = false;
        a.wrong = true;
        a.value = account.to_string();
        if let Some(i) = self.showing(tab) {
            self.show_ask(i);
        }
    }

    /// WebKit dropped a question (its page went away).
    pub fn ask_gone(&mut self, id: u64) {
        self.asks.retain(|(_, a)| a.id != id);
        for i in 0..self.wins.len() {
            if matches!(&self.wins[i].popup, Some(Popup { kind: PopKind::Ask(_, shown), .. }) if *shown == id) {
                self.hide_popup(i);
            }
        }
    }

    pub fn ask_open(&self, i: usize) -> bool {
        matches!(self.wins[i].popup, Some(Popup { kind: PopKind::Ask(..), .. }))
    }

    /// Shows the first question of the window's page, unless a pop-up is
    /// up already (a menu first: the question comes back when it closes).
    pub fn show_ask(&mut self, i: usize) {
        if self.wins[i].popup.is_some() || !self.wins[i].configured {
            return;
        }
        let Some(tab) = self.wins[i].active.map(|v| v.tab) else { return };
        let Some(a) = self.asks.iter().find(|(t, a)| *t == tab && !a.checking).map(|(_, a)| a.clone()) else { return };
        let win = self.wins[i].id;
        let Ok(ui) = AskWindow::new() else { return };
        let Some(slint) = take_adapter() else { return };
        ui.set_private(self.wins[i].ui.upgrade().is_some_and(|u| u.get_private()));
        let (heading, message, ok, cancel) = words(&a);
        ui.set_heading(heading.into());
        ui.set_message(message.into());
        ui.set_ok_label(ok.into());
        ui.set_cancel_label(cancel.into());
        match a.kind {
            ffi::ASK_PROMPT => {
                ui.set_has_text(true);
                ui.set_text(a.value.clone().into());
            }
            ffi::ASK_SIGN_IN | ffi::ASK_SIGN_IN_AGAIN => {
                ui.set_has_text(true);
                ui.set_text_label("User name".into());
                ui.set_text(a.value.clone().into());
                ui.set_has_password(true);
            }
            ASK_PASSKEY => {
                let p = a.prompt.as_ref().expect("a passkey prompt");
                if p.kind == PromptKind::Get && p.accounts.len() > 1 {
                    let names: Vec<SharedString> = p.accounts.iter().map(SharedString::from).collect();
                    ui.set_choices(ModelRc::new(VecModel::from(names)));
                    ui.set_choice(a.value.parse().unwrap_or(0));
                }
                if p.verify {
                    ui.set_has_password(true);
                    ui.set_password_label("Your account password".into());
                }
                if a.wrong {
                    ui.set_warning("That password didn't work. Try again.".into());
                }
                eprintln!("kalpa-browser: passkey sheet: {:?} for {}{}", p.kind, p.rp_id, if a.wrong { ", the password again" } else { "" });
            }
            _ => {}
        }
        ui.on_answer(move |ok| post(Ev::AskAnswer(win, ok)));
        let _ = ui.show();
        // The height follows the text: measured at the sheet's width.
        let w = &self.wins[i];
        let (ww, _) = w.size;
        let width = ASK_W.min(ww.saturating_sub(24)).max(200);
        slint.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: w.scale as f32 });
        slint.set_size(PhysicalSize::new(w.px(width), w.px(900)));
        let height = (ui.get_natural_height().ceil() as u32).clamp(80, 900);
        let x = (ww as i32 - width as i32) / 2;
        let y = w.page_top() as i32 + 10;
        ui.invoke_focus_first();
        self.show_popup(i, PopKind::Ask(ui, a.id), slint, x, y, width, height);
        // Keys go to the sheet until the toolbar is clicked.
        self.wins[i].focus = Focus::Page;
    }

    /// The sheet was answered.
    pub fn answer_ask(&mut self, win: WinId, ok: bool) {
        let Some(i) = self.win_index(win) else { return };
        let Some(Popup { kind: PopKind::Ask(ui, id), .. }) = &self.wins[i].popup else { return };
        let (id, text, password) = (*id, ui.get_text().to_string(), ui.get_password().to_string());
        let choice = ui.get_choice().max(0) as usize;
        if let Some(pos) = self.asks.iter().position(|(_, a)| a.id == id && a.kind == ASK_PASSKEY) {
            let req = id & !(1 << 62);
            let verify = self.asks[pos].1.prompt.as_ref().is_some_and(|p| p.verify && matches!(p.kind, PromptKind::Create | PromptKind::Get));
            if ok && verify {
                // Off screen while the password is checked; back if it's wrong.
                self.asks[pos].1.checking = true;
                super::pam::check_async(req, choice, &password);
            } else {
                self.asks.remove(pos);
                post(Ev::PasskeyAnswer(req, Answer { ok, account: choice, verified: false, phone: false }));
            }
            self.hide_popup(i);
            if !self.ask_open(i) {
                self.focus_page_of(i);
            }
            return;
        }
        if let Some(pos) = self.asks.iter().position(|(_, a)| a.id == id) {
            let (_, a) = self.asks.remove(pos);
            if a.kind == ffi::ASK_PERMISSION {
                self.decided.insert((a.origin, a.text), ok);
            }
            answer(id, ok, &text, &password);
        }
        self.hide_popup(i);
        if !self.ask_open(i) {
            self.focus_page_of(i);
        }
    }

    /// A key for the sheet (it has the keyboard).
    pub fn ask_key(&mut self, i: usize, ev: WindowEvent) {
        if let Some(p) = &self.wins[i].popup {
            p.slint.dispatch_event(ev);
        }
    }

    /// A tab is closing: its questions are cancelled.
    pub fn drop_asks(&mut self, tab: TabId) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.asks).into_iter().partition(|(t, _)| *t == tab);
        self.asks = kept;
        let ids: Vec<u64> = gone.iter().map(|(_, a)| a.id).collect();
        for (_, a) in gone {
            // A passkey prompt's request is the browser's to end.
            if a.kind != ASK_PASSKEY {
                answer(a.id, false, "", "");
            }
        }
        for i in 0..self.wins.len() {
            if matches!(&self.wins[i].popup, Some(Popup { kind: PopKind::Ask(_, shown), .. }) if ids.contains(shown)) {
                self.hide_popup(i);
            }
        }
        // An upload Files is still choosing for: cancelled now; what Files
        // picks later finds no question and is dropped.
        let picking: Vec<u64> = PICKERS.with(|p| p.borrow().values().filter(|k| k.tab == tab).map(|k| k.ask).collect());
        for id in picking {
            answer(id, false, "", "");
        }
    }
}

/// Opens Files to choose a file for question `ask`.
fn pick_file(tab: TabId, ask: u64) {
    let mut cmd = Command::new("kalpa-files");
    cmd.args(["--pick", "--title", "Choose a File to Upload", "--button", "Upload"]);
    if let Some(dir) = LAST_DIR.with(|d| d.borrow().clone()).filter(|d| d.is_dir()) {
        cmd.arg(dir);
    }
    let started = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).spawn();
    let Ok(mut child) = started else {
        unsafe { ffi::kalpa_ask_files(ask, std::ptr::null(), 0) };
        return;
    };
    let Some(out) = child.stdout.take() else {
        let _ = child.kill();
        unsafe { ffi::kalpa_ask_files(ask, std::ptr::null(), 0) };
        return;
    };
    let fd = out.as_raw_fd();
    let watch = unsafe { ffi::kalpa_loop_watch_fd(fd, on_picker, fd as usize as *mut c_void) };
    PICKERS.with(|p| p.borrow_mut().insert(fd, Picker { ask, tab, child, out, read: Vec::new(), watch }));
}

/// Files wrote something or exited: once it has, its answer goes to WebKit.
extern "C" fn on_picker(data: *mut c_void) {
    let fd = data as usize as RawFd;
    let done = PICKERS.with(|p| {
        let mut p = p.borrow_mut();
        let k = p.get_mut(&fd)?;
        let mut buf = [0u8; 4096];
        match k.out.read(&mut buf) {
            Ok(n) if n > 0 => {
                k.read.extend_from_slice(&buf[..n]);
                None
            }
            _ => p.remove(&fd),
        }
    });
    let Some(mut k) = done else { return };
    unsafe { ffi::kalpa_loop_cancel(k.watch) };
    let ok = k.child.wait().is_ok_and(|s| s.success());
    let text = String::from_utf8_lossy(&k.read).into_owned();
    let paths: Vec<CString> = if ok {
        text.lines().filter(|l| l.starts_with('/')).filter_map(|l| CString::new(l).ok()).collect()
    } else {
        Vec::new()
    };
    if let Some(dir) = text.lines().next().and_then(|l| PathBuf::from(l).parent().map(PathBuf::from)) {
        LAST_DIR.with(|d| *d.borrow_mut() = Some(dir));
    }
    let ptrs: Vec<*const c_char> = paths.iter().map(|c| c.as_ptr()).collect();
    unsafe { ffi::kalpa_ask_files(k.ask, ptrs.as_ptr(), ptrs.len() as u32) };
    super::wake();
}
