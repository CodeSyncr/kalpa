//! Passkeys on the Mac (ADR-0028). The page's scripts come in through a
//! message handler in an isolated world, whose messages say which view and
//! frame sent them; the prompt is a sheet on the page's window; and the
//! user is verified by Touch ID or their Mac password (LocalAuthentication).
//! WKWebView's own passkeys need an entitlement from Apple, so it doesn't
//! get these requests: the page's script answers them through here.

use super::engine::tab_of;
use super::{post, Ev};
use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use kalpa_browser::browser::{next_id, WebEvent};
use kalpa_browser::passkeys::{Answer, Prompt, PromptKind};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAlert, NSAlertStyle, NSImage, NSModalResponse, NSPopUpButton};
use objc2_foundation::{NSError, NSRect, NSSize, NSString};
use objc2_local_authentication::{LAContext, LAPolicy};
use objc2_web_kit::{WKScriptMessage, WKWebView};
use std::cell::RefCell;
use std::collections::HashMap;

const FIRST_BUTTON: NSModalResponse = 1000;

type Reply = RcBlock<dyn Fn(*mut AnyObject, *mut NSString)>;

thread_local! {
    /// How to answer each request's page.
    static REPLIES: RefCell<HashMap<u64, Reply>> = RefCell::new(HashMap::new());
    /// The prompts on screen.
    static SHOWING: RefCell<HashMap<u64, Retained<NSAlert>>> = RefCell::new(HashMap::new());
    /// Touch ID or the password, being asked for (kept alive until answered).
    static VERIFYING: RefCell<HashMap<u64, Retained<LAContext>>> = RefCell::new(HashMap::new());
}

/// A message from the bridge: only from a page's top frame, whose origin
/// WebKit tells us.
pub(crate) fn message(m: &WKScriptMessage, reply: &DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>) {
    let frame = unsafe { m.frameInfo() };
    let tab = unsafe { m.webView() }.as_deref().and_then(tab_of);
    let json = unsafe { m.body() }.downcast::<NSString>().ok().map(|s| s.to_string());
    let (Some(tab), Some(json), true) = (tab, json, unsafe { frame.isMainFrame() }) else {
        let no = NSString::from_str("Not allowed.");
        reply.call((std::ptr::null_mut(), Retained::as_ptr(&no) as *mut NSString));
        return;
    };
    let o = unsafe { frame.securityOrigin() };
    let (scheme, host, port) = unsafe { (o.protocol().to_string(), o.host().to_string(), o.port()) };
    let origin = if port == 0 { format!("{scheme}://{host}") } else { format!("{scheme}://{host}:{port}") };
    let req = next_id();
    REPLIES.with(|r| r.borrow_mut().insert(req, reply.copy()));
    post(Ev::Web(tab, WebEvent::Passkey { req, origin, json }));
}

pub(crate) fn reply(req: u64, json: &str) {
    if let Some(block) = REPLIES.with(|r| r.borrow_mut().remove(&req)) {
        let s = NSString::from_str(json);
        block.call((Retained::as_ptr(&s) as *mut AnyObject, std::ptr::null_mut()));
    }
}

/// Touch ID, or the Mac's password if there's no Touch ID.
pub(crate) fn can_verify() -> bool {
    let ctx = unsafe { LAContext::new() };
    unsafe { ctx.canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthentication) }.is_ok()
}

/// The prompt, a sheet on the page's window.
pub(crate) fn prompt(mtm: MainThreadMarker, v: &WKWebView, req: u64, p: &Prompt) {
    let (heading, message, ok, cancel) = p.words();
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&heading));
    alert.setInformativeText(&NSString::from_str(&message));
    alert.setAlertStyle(NSAlertStyle::Informational);
    if let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str("person.badge.key.fill"), Some(&NSString::from_str("Passkey"))) {
        icon.setSize(NSSize::new(48.0, 48.0));
        unsafe { alert.setIcon(Some(&icon)) };
    }
    alert.addButtonWithTitle(&NSString::from_str(ok));
    if !cancel.is_empty() {
        alert.addButtonWithTitle(&NSString::from_str(cancel));
    }
    // Using a passkey on a phone: a third button, or (no passkey here) the
    // first.
    let phone_third = p.phone_button();
    if let Some(title) = phone_third {
        alert.addButtonWithTitle(&NSString::from_str(title));
    }
    let phone_first = p.phone && p.kind == PromptKind::NoPasskey;
    let choose = (p.kind == PromptKind::Get && p.accounts.len() > 1).then(|| {
        let pop = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::new(Default::default(), NSSize::new(280.0, 26.0)), false);
        for a in &p.accounts {
            pop.addItemWithTitle(&NSString::from_str(a));
        }
        alert.setAccessoryView(Some(&pop));
        pop
    });
    debug_show(req, p);
    let (verify, wants, reason) = (p.verify, matches!(p.kind, PromptKind::Create | PromptKind::Get), reason(p));
    let done = move |r: NSModalResponse| {
        // Dismissed (the page went away): nobody to answer.
        if SHOWING.with(|s| s.borrow_mut().remove(&req)).is_none() {
            return;
        }
        let account = choose.as_ref().map(|c| c.indexOfSelectedItem().max(0) as usize).unwrap_or(0);
        let ok = r == FIRST_BUTTON;
        if (phone_first && ok) || (phone_third.is_some() && r == FIRST_BUTTON + 2) {
            post(Ev::PasskeyAnswer(req, Answer { ok: true, account, verified: false, phone: true }));
        } else if ok && wants && verify {
            verify_user(req, account, &reason);
        } else {
            post(Ev::PasskeyAnswer(req, Answer { ok, account, verified: false, phone: false }));
        }
    };
    SHOWING.with(|s| s.borrow_mut().insert(req, alert.clone()));
    match v.window() {
        Some(w) => {
            let block = RcBlock::new(done);
            alert.beginSheetModalForWindow_completionHandler(&w, Some(&block));
        }
        None => done(alert.runModal()),
    }
}

/// What macOS shows under "Kalpa Browser is trying to …".
fn reason(p: &Prompt) -> String {
    match p.kind {
        PromptKind::Create => format!("save a passkey for {}", p.rp_id),
        _ => format!("sign in to {} with your passkey", p.rp_id),
    }
}

fn verify_user(req: u64, account: usize, reason: &str) {
    let ctx = unsafe { LAContext::new() };
    let block = RcBlock::new(move |ok: Bool, _err: *mut NSError| {
        let ok = ok.as_bool();
        DispatchQueue::main().exec_async(move || {
            if VERIFYING.with(|v| v.borrow_mut().remove(&req)).is_some() {
                post(Ev::PasskeyAnswer(req, Answer { ok, account, verified: ok, phone: false }));
            }
        });
    });
    VERIFYING.with(|v| v.borrow_mut().insert(req, ctx.clone()));
    unsafe { ctx.evaluatePolicy_localizedReason_reply(LAPolicy::DeviceOwnerAuthentication, &NSString::from_str(reason), &block) };
}

/// The page went away: the sheet, or Touch ID, goes too.
pub(crate) fn dismiss(req: u64) {
    if let Some(alert) = SHOWING.with(|s| s.borrow_mut().remove(&req)) {
        let sheet = alert.window();
        match sheet.sheetParent() {
            Some(parent) => parent.endSheet(&sheet),
            None => sheet.orderOut(None),
        }
    }
    if let Some(ctx) = VERIFYING.with(|v| v.borrow_mut().remove(&req)) {
        unsafe { ctx.invalidate() };
    }
}

// ------------------------------------------------------------- testing

/// With KALPA_BROWSER_DEBUG, the prompt is written to passkey.json there.
fn debug_show(req: u64, p: &Prompt) {
    let Some(dir) = super::debug::dir() else { return };
    let (heading, message, ..) = p.words();
    let j = serde_json::json!({ "req": req, "kind": format!("{:?}", p.kind), "rp": p.rp_id, "accounts": p.accounts, "verify": p.verify, "phone": p.phone, "heading": heading, "message": message });
    let _ = std::fs::write(dir.join("passkey.json"), j.to_string());
}

/// The prompt on screen, for the debug driver's screenshots.
pub(crate) fn debug_shot(base: &std::path::Path) {
    if let Some(alert) = SHOWING.with(|s| s.borrow().values().next().cloned()) {
        super::debug::capture_window(alert.window().windowNumber() as u32, &base.with_extension("passkey.png"));
    }
}

/// The debug driver answers the prompt on screen as the user would, with
/// verification standing in for Touch ID (the driver can run any script in
/// any page already, so this gives it nothing more); or chooses the phone.
pub(crate) fn debug_answer(ok: bool, account: usize, phone: bool) {
    let Some(req) = SHOWING.with(|s| s.borrow().keys().copied().max()) else { return };
    dismiss(req);
    post(Ev::PasskeyAnswer(req, Answer { ok, account, verified: ok && !phone, phone }));
}
