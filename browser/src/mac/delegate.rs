//! What WebKit tells the browser, and asks it: one object for every page.
//! Everything goes to the browser through the queue (`post`); the questions
//! WebKit needs answered at once (open a window? download this?) are
//! answered here.

use super::engine::{self, open_elsewhere, ptr, tab_of, url_string, DOWNLOADS, STOPPED};
use super::{post, Ev};
use kalpa_browser::browser::{next_id, DownloadEvent, WebEvent};
use block2::DynBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{NSAlert, NSAlertStyle, NSEventModifierFlags, NSModalResponse, NSModalResponseOK, NSOpenPanel, NSTextField};
use objc2_foundation::{ns_string, NSArray, NSError, NSHTTPURLResponse, NSRect, NSSize, NSString, NSURLResponse, NSURL};
use objc2_web_kit::*;

const MODAL_FIRST_BUTTON: NSModalResponse = 1000;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "KalpaWebDelegate"]
    pub struct WebDelegate;

    unsafe impl NSObjectProtocol for WebDelegate {}

    unsafe impl WKNavigationDelegate for WebDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(&self, wv: &WKWebView, action: &WKNavigationAction, handler: &DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            // A page is about to load: its progress is worth watching.
            super::wake();
            let request = unsafe { action.request() };
            let Some(url) = request.URL() else {
                handler.call((WKNavigationActionPolicy::Allow,));
                return;
            };
            let scheme = url.scheme().map(|s| s.to_string().to_ascii_lowercase()).unwrap_or_default();
            let link = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
            let flags = unsafe { action.modifierFlags() };
            let middle = unsafe { action.buttonNumber() } == 2;
            if link && (flags.contains(NSEventModifierFlags::Command) || middle) {
                if let Some(tab) = tab_of(wv) {
                    let background = !flags.contains(NSEventModifierFlags::Shift);
                    post(Ev::Web(tab, WebEvent::OpenTab { url: url_string(Some(url)), background }));
                }
                handler.call((WKNavigationActionPolicy::Cancel,));
                return;
            }
            if unsafe { action.shouldPerformDownload() } {
                handler.call((WKNavigationActionPolicy::Download,));
                return;
            }
            // A window a page just opened, sent on to an ad: closed.
            let main = unsafe { action.targetFrame() }.is_some_and(|f| unsafe { f.isMainFrame() });
            if main && engine::turned_into_ad(wv, &url_string(Some(url.clone())), link) {
                handler.call((WKNavigationActionPolicy::Cancel,));
                if let Some(tab) = tab_of(wv) {
                    post(Ev::Web(tab, WebEvent::CloseRequest));
                }
                return;
            }
            let web = ["http", "https", "file", "about", "data", "blob", "kalpa", "javascript", ""];
            if !web.contains(&scheme.as_str()) {
                open_elsewhere(&url);
                handler.call((WKNavigationActionPolicy::Cancel,));
                return;
            }
            handler.call((WKNavigationActionPolicy::Allow,));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(&self, _wv: &WKWebView, resp: &WKNavigationResponse, handler: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>) {
            let r = unsafe { resp.response() };
            let attachment = r
                .downcast_ref::<NSHTTPURLResponse>()
                .and_then(|h| h.valueForHTTPHeaderField(ns_string!("Content-Disposition")))
                .is_some_and(|v| v.to_string().trim_start().to_ascii_lowercase().starts_with("attachment"));
            let main = unsafe { resp.isForMainFrame() };
            if main && (attachment || !unsafe { resp.canShowMIMEType() }) {
                handler.call((WKNavigationResponsePolicy::Download,));
            } else {
                handler.call((WKNavigationResponsePolicy::Allow,));
            }
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_download(&self, _wv: &WKWebView, _a: &WKNavigationAction, d: &WKDownload) {
            self.adopt_download(d);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_download(&self, _wv: &WKWebView, _r: &WKNavigationResponse, d: &WKDownload) {
            self.adopt_download(d);
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, wv: &WKWebView, _n: Option<&WKNavigation>) {
            if let Some(tab) = tab_of(wv) {
                post(Ev::Web(tab, WebEvent::Finished));
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn failed(&self, wv: &WKWebView, _n: Option<&WKNavigation>, err: &NSError) {
            let domain = err.domain().to_string();
            let code = err.code();
            // Stopped, replaced by another page, or turned into a download.
            if (domain == "NSURLErrorDomain" && code == -999) || (domain == "WebKitErrorDomain" && (code == 102 || code == 204)) {
                return;
            }
            let Some(tab) = tab_of(wv) else { return };
            let info = err.userInfo();
            let failing = info
                .objectForKey(ns_string!("NSErrorFailingURLStringKey"))
                .and_then(|o| o.downcast::<NSString>().ok())
                .map(|s| s.to_string())
                .unwrap_or_else(|| url_string(unsafe { wv.URL() }));
            post(Ev::Web(tab, WebEvent::Failed { url: failing, message: err.localizedDescription().to_string() }));
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn crashed(&self, wv: &WKWebView) {
            if let Some(tab) = tab_of(wv) {
                post(Ev::Web(tab, WebEvent::Crashed));
            }
        }
    }

    unsafe impl WKUIDelegate for WebDelegate {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create(&self, wv: &WKWebView, cfg: &WKWebViewConfiguration, a: &WKNavigationAction, _f: &WKWindowFeatures) -> Option<Retained<WKWebView>> {
            self.opened_by(wv, cfg, a)
        }

        #[unsafe(method(webViewDidClose:))]
        fn did_close(&self, wv: &WKWebView) {
            if let Some(tab) = tab_of(wv) {
                post(Ev::Web(tab, WebEvent::CloseRequest));
            }
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(&self, wv: &WKWebView, message: &NSString, frame: &WKFrameInfo, done: &DynBlock<dyn Fn()>) {
            let alert = self.alert_for(frame, message);
            alert.addButtonWithTitle(ns_string!("OK"));
            let done = done.copy();
            self.sheet(wv, &alert, move |_| done.call(()));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(&self, wv: &WKWebView, message: &NSString, frame: &WKFrameInfo, done: &DynBlock<dyn Fn(Bool)>) {
            let alert = self.alert_for(frame, message);
            alert.addButtonWithTitle(ns_string!("OK"));
            alert.addButtonWithTitle(ns_string!("Cancel"));
            let done = done.copy();
            self.sheet(wv, &alert, move |r| done.call((Bool::new(r == MODAL_FIRST_BUTTON),)));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(&self, wv: &WKWebView, prompt: &NSString, text: Option<&NSString>, frame: &WKFrameInfo, done: &DynBlock<dyn Fn(*mut NSString)>) {
            let mtm = self.mtm();
            let alert = self.alert_for(frame, prompt);
            alert.addButtonWithTitle(ns_string!("OK"));
            alert.addButtonWithTitle(ns_string!("Cancel"));
            let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), NSRect::new(Default::default(), NSSize::new(300.0, 24.0)));
            field.setStringValue(text.unwrap_or(ns_string!("")));
            alert.setAccessoryView(Some(&field));
            let done = done.copy();
            self.sheet(wv, &alert, move |r| {
                if r == MODAL_FIRST_BUTTON {
                    let s = field.stringValue();
                    done.call((Retained::as_ptr(&s) as *mut NSString,));
                } else {
                    done.call((std::ptr::null_mut(),));
                }
            });
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn open_panel(&self, wv: &WKWebView, params: &WKOpenPanelParameters, _frame: &WKFrameInfo, done: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>) {
            let mtm = self.mtm();
            let panel = NSOpenPanel::openPanel(mtm);
            unsafe {
                panel.setAllowsMultipleSelection(params.allowsMultipleSelection());
                panel.setCanChooseDirectories(params.allowsDirectories());
            }
            panel.setCanChooseFiles(true);
            let done = done.copy();
            let p2 = panel.clone();
            let handler = block2::RcBlock::new(move |r: NSModalResponse| {
                if r == NSModalResponseOK {
                    let urls = p2.URLs();
                    done.call((Retained::as_ptr(&urls) as *mut NSArray<NSURL>,));
                } else {
                    done.call((std::ptr::null_mut(),));
                }
            });
            match wv.window() {
                Some(w) => panel.beginSheetModalForWindow_completionHandler(&w, &handler),
                None => {
                    let r = panel.runModal();
                    handler.call((r,));
                }
            }
        }
    }

    unsafe impl WKURLSchemeHandler for WebDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start_task(&self, wv: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            post(Ev::Scheme(wv.retain(), task.retain()));
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop_task(&self, _wv: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            STOPPED.with(|s| s.borrow_mut().insert(ptr(task)));
        }
    }

    unsafe impl WKScriptMessageHandler for WebDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _c: &WKUserContentController, m: &WKScriptMessage) {
            // Only the browser's own pages, in their top frame.
            let frame = unsafe { m.frameInfo() };
            let ours = unsafe { frame.isMainFrame() && frame.securityOrigin().protocol().to_string() == "kalpa" };
            if !ours {
                return;
            }
            let Some(wv) = (unsafe { m.webView() }) else { return };
            let Some(tab) = tab_of(&wv) else { return };
            let body = unsafe { m.body() };
            if let Ok(s) = body.downcast::<NSString>() {
                post(Ev::Web(tab, WebEvent::Message(s.to_string())));
            }
        }
    }

    unsafe impl WKScriptMessageHandlerWithReply for WebDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        fn message_with_reply(&self, _c: &WKUserContentController, m: &WKScriptMessage, reply: &DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>) {
            super::passkeys::message(m, reply);
        }
    }

    unsafe impl WKDownloadDelegate for WebDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn destination(&self, d: &WKDownload, resp: &NSURLResponse, name: &NSString, done: &DynBlock<dyn Fn(*mut NSURL)>) {
            let Some(id) = DOWNLOADS.with(|m| m.borrow().get(&ptr(d)).map(|e| e.0)) else {
                done.call((std::ptr::null_mut(),));
                return;
            };
            let dir = kalpa_browser::profile::downloads_dir();
            let _ = std::fs::create_dir_all(&dir);
            let path = kalpa_browser::profile::unique_path(&dir, &name.to_string());
            let u = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            done.call((Retained::as_ptr(&u) as *mut NSURL,));
            let url = unsafe { d.originalRequest() }.and_then(|r| r.URL()).map(|u| url_string(Some(u))).unwrap_or_default();
            let size = resp.expectedContentLength().max(0) as u64;
            post(Ev::Download(DownloadEvent::Started { id, url, path: path.to_string_lossy().into(), size }));
        }

        #[unsafe(method(downloadDidFinish:))]
        fn download_done(&self, d: &WKDownload) {
            self.end_download(d, true, false);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn download_failed(&self, d: &WKDownload, err: &objc2_foundation::NSError, _resume: Option<&objc2_foundation::NSData>) {
            let cancelled = err.code() == -999;
            self.end_download(d, false, cancelled);
        }
    }
);

impl WebDelegate {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }

    /// A page wants a window: it gets one unless it's for an ad, and where
    /// that goes next is watched (ADR-0039).
    fn opened_by(&self, wv: &WKWebView, cfg: &WKWebViewConfiguration, a: &WKNavigationAction) -> Option<Retained<WKWebView>> {
        let opener = url_string(unsafe { wv.URL() });
        let url = url_string(unsafe { a.request() }.URL());
        let link = unsafe { a.navigationType() } == WKNavigationType::LinkActivated;
        if engine::is_ad_popup(&opener, &url, link) {
            return None;
        }
        let v = self.new_page_for(wv, cfg)?;
        engine::watch_opened(&v, opener);
        Some(v)
    }

    /// A page opening a window: a new tab next to it, which keeps the
    /// opener (sign-in pop-ups talk back to the page that opened them).
    fn new_page_for(&self, wv: &WKWebView, cfg: &WKWebViewConfiguration) -> Option<Retained<WKWebView>> {
        let opener = tab_of(wv)?;
        let mtm = self.mtm();
        let v = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::ZERO, cfg) };
        engine::setup_view(&v, self);
        let id = next_id();
        engine::register(&v, id);
        post(Ev::Adopt { opener, id, view: v.clone() });
        Some(v)
    }

    fn adopt_download(&self, d: &WKDownload) {
        let id = next_id();
        DOWNLOADS.with(|m| m.borrow_mut().insert(ptr(d), (id, d.retain(), -1, -1)));
        unsafe { d.setDelegate(Some(ProtocolObject::from_ref(self))) };
    }

    fn end_download(&self, d: &WKDownload, ok: bool, cancelled: bool) {
        let Some((id, d, _, _)) = DOWNLOADS.with(|m| m.borrow_mut().remove(&ptr(d))) else { return };
        if ok {
            use objc2_foundation::NSProgressReporting;
            let p = d.progress();
            let (c, t) = (p.completedUnitCount(), p.totalUnitCount());
            post(Ev::Download(DownloadEvent::Progress { id, received: c.max(0) as u64, size: t.max(c).max(0) as u64 }));
        }
        post(Ev::Download(DownloadEvent::Finished { id, ok, cancelled }));
    }

    fn alert_for(&self, frame: &WKFrameInfo, message: &NSString) -> Retained<NSAlert> {
        let alert = NSAlert::new(self.mtm());
        let host = unsafe { frame.securityOrigin().host() }.to_string();
        let title = if host.is_empty() { "This page says".to_string() } else { format!("{host} says") };
        alert.setMessageText(&NSString::from_str(&title));
        alert.setInformativeText(message);
        alert.setAlertStyle(NSAlertStyle::Informational);
        alert
    }

    /// Shows `alert` on the page's window, or by itself if it has none.
    fn sheet(&self, wv: &WKWebView, alert: &NSAlert, done: impl Fn(NSModalResponse) + 'static) {
        match wv.window() {
            Some(w) => {
                let block = block2::RcBlock::new(done);
                alert.beginSheetModalForWindow_completionHandler(&w, Some(&block));
            }
            None => done(alert.runModal()),
        }
    }
}

#[allow(dead_code)]
fn _unused(_: &AnyObject) {}
