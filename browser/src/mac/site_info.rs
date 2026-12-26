//! The site-info pop-up on the Mac: an NSPopover hung under the lock in the
//! address field, with what browser.rs says about the site (SiteInfo).

use super::{post, Ev};
use kalpa_browser::browser::{SiteAction, SiteInfo, UiEvent, WinId};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBezelStyle, NSBox, NSBoxType, NSButton, NSCellImagePosition, NSColor, NSFont, NSFontWeightSemibold, NSImage, NSImageSymbolConfiguration, NSImageView, NSLayoutAttribute,
    NSPopover, NSPopoverBehavior, NSPopoverDelegate, NSStackView, NSSwitch, NSTextAlignment, NSTextField, NSUserInterfaceLayoutOrientation, NSView, NSViewController,
};
use objc2_foundation::{NSEdgeInsets, NSNotification, NSRect, NSRectEdge, NSString};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

/// The card's width, less its margins.
const WIDTH: f64 = 284.0;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "KalpaSiteInfoTarget"]
    #[ivars = WinId]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSPopoverDelegate for Target {
        #[unsafe(method(popoverDidClose:))]
        fn did_close(&self, _n: &NSNotification) {
            CLOSED.with(|c| c.set(Some(Instant::now())));
            OPEN.with(|o| o.borrow_mut().take());
            SWITCH.with(|s| s.borrow_mut().take());
        }
    }

    impl Target {
        #[unsafe(method(clear:))]
        fn clear(&self, _sender: &AnyObject) {
            self.pick(SiteAction::ClearData);
        }

        #[unsafe(method(settings:))]
        fn settings(&self, _sender: &AnyObject) {
            self.pick(SiteAction::Settings);
        }

        #[unsafe(method(blocking:))]
        fn blocking(&self, _sender: &AnyObject) {
            self.pick(SiteAction::ToggleBlocking);
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker, win: WinId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(win);
        unsafe { msg_send![super(this), init] }
    }

    fn pick(&self, a: SiteAction) {
        let win = *self.ivars();
        close();
        post(Ev::Ui(win, UiEvent::SiteAction(a)));
    }
}

thread_local! {
    static OPEN: RefCell<Option<(Retained<NSPopover>, Retained<Target>)>> = const { RefCell::new(None) };
    /// The blocking switch, for the debug driver.
    static SWITCH: RefCell<Option<Retained<NSSwitch>>> = const { RefCell::new(None) };
    /// When it last closed: the click on the lock that closed it (the
    /// popover goes on the press) must not open it again on the release.
    static CLOSED: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn close() {
    if let Some((p, _)) = OPEN.with(|o| o.borrow().clone()) {
        unsafe { p.performClose(None) };
    }
}


fn symbol(name: &str, size: f64, tint: &NSColor, mtm: MainThreadMarker) -> Retained<NSImageView> {
    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None).unwrap_or_else(NSImage::new);
    let v = NSImageView::imageViewWithImage(&img, mtm);
    v.setSymbolConfiguration(Some(&NSImageSymbolConfiguration::configurationWithPointSize_weight(size, unsafe { NSFontWeightSemibold })));
    v.setContentTintColor(Some(tint));
    v
}

fn stack(vertical: bool, spacing: f64, views: &[&NSView], mtm: MainThreadMarker) -> Retained<NSStackView> {
    let s = NSStackView::new(mtm);
    if vertical {
        s.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        s.setAlignment(NSLayoutAttribute::Leading);
    } else {
        s.setOrientation(NSUserInterfaceLayoutOrientation::Horizontal);
        s.setAlignment(NSLayoutAttribute::CenterY);
    }
    s.setSpacing(spacing);
    for v in views {
        s.addArrangedSubview(v);
    }
    s
}

fn label(text: &str, size: f64, bold: bool, color: &NSColor, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let l = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    let font = if bold { NSFont::boldSystemFontOfSize(size) } else { NSFont::systemFontOfSize(size) };
    l.setFont(Some(&font));
    l.setTextColor(Some(color));
    l.setSelectable(false);
    l.setPreferredMaxLayoutWidth(WIDTH);
    l
}

fn row(title: &str, icon: &str, target: &Target, action: objc2::runtime::Sel, mtm: MainThreadMarker) -> Retained<NSButton> {
    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(icon), None).unwrap_or_else(NSImage::new);
    let b = unsafe { NSButton::buttonWithTitle_image_target_action(&NSString::from_str(title), &img, Some(target), Some(action), mtm) };
    b.setBezelStyle(NSBezelStyle::AccessoryBarAction);
    b.setShowsBorderOnlyWhileMouseInside(true);
    b.setImagePosition(NSCellImagePosition::ImageLeading);
    b.setAlignment(NSTextAlignment::Left);
    b.setFont(Some(&NSFont::systemFontOfSize(13.0)));
    b.widthAnchor().constraintEqualToConstant(WIDTH + 8.0).setActive(true);
    b
}

/// Shows the pop-up under `lock` (in `host`'s coordinates, as Slint has them).
pub fn show(mtm: MainThreadMarker, win: WinId, host: &NSView, lock: NSRect, info: &SiteInfo) {
    if CLOSED.with(|c| c.get()).is_some_and(|t| t.elapsed() < Duration::from_millis(300)) {
        return;
    }
    close();
    let target = Target::new(mtm, win);
    let (status, detail) = info.words();
    // The system's green and orange: right in light and dark.
    let tone = if info.secure { NSColor::systemGreenColor() } else { NSColor::systemOrangeColor() };
    let icon = symbol(if info.secure { "lock.fill" } else { "exclamationmark.triangle.fill" }, 17.0, &tone, mtm);
    let host_name = label(&info.host, 13.5, true, &NSColor::labelColor(), mtm);
    host_name.setPreferredMaxLayoutWidth(WIDTH - 32.0);
    let status = label(status, 12.0, true, &tone, mtm);
    let names = stack(true, 1.0, &[&host_name, &status], mtm);
    let head = stack(false, 10.0, &[&icon, &names], mtm);
    let detail = label(detail, 12.0, false, &NSColor::secondaryLabelColor(), mtm);

    let mut views: Vec<Retained<NSView>> = vec![head.into_super(), detail.clone().into_super().into_super()];
    if let Some(p) = info.passkey_words() {
        let key = symbol("key.fill", 11.0, &NSColor::secondaryLabelColor(), mtm);
        let l = label(&p, 12.0, false, &NSColor::labelColor(), mtm);
        views.push(stack(false, 6.0, &[&key, &l], mtm).into_super());
    }
    if let Some(on) = info.blocking {
        let tint = if on { NSColor::systemGreenColor() } else { NSColor::secondaryLabelColor() };
        let shield = symbol(if on { "checkmark.shield.fill" } else { "shield.slash" }, 13.0, &tint, mtm);
        let l = label(info.blocks, 13.0, false, &NSColor::labelColor(), mtm);
        l.setContentHuggingPriority_forOrientation(1.0, objc2_app_kit::NSLayoutConstraintOrientation::Horizontal);
        let switch = NSSwitch::new(mtm);
        switch.setState(if on { objc2_app_kit::NSControlStateValueOn } else { objc2_app_kit::NSControlStateValueOff });
        switch.setControlSize(objc2_app_kit::NSControlSize::Small);
        unsafe {
            switch.setTarget(Some(&target));
            switch.setAction(Some(sel!(blocking:)));
        }
        let r = stack(false, 8.0, &[&shield, &l, &switch], mtm);
        r.widthAnchor().constraintEqualToConstant(WIDTH).setActive(true);
        SWITCH.with(|s| *s.borrow_mut() = Some(switch));
        views.push(r.into_super());
    }
    let line = NSBox::new(mtm);
    line.setBoxType(NSBoxType::Separator);
    line.widthAnchor().constraintEqualToConstant(WIDTH).setActive(true);
    views.push(line.into_super());
    views.push(row("Clear Cookies and Site Data", "trash", &target, sel!(clear:), mtm).into_super().into_super());
    views.push(row("Settings", "slider.horizontal.3", &target, sel!(settings:), mtm).into_super().into_super());

    let refs: Vec<&NSView> = views.iter().map(|v| &**v).collect();
    let body = stack(true, 10.0, &refs, mtm);
    body.setEdgeInsets(NSEdgeInsets { top: 14.0, left: 14.0, bottom: 10.0, right: 14.0 });
    body.setCustomSpacing_afterView(12.0, &views[views.len() - 3]);
    body.setCustomSpacing_afterView(2.0, &views[views.len() - 2]);
    let size = body.fittingSize();

    let vc = NSViewController::new(mtm);
    vc.setView(&body);
    let p = NSPopover::new(mtm);
    p.setBehavior(NSPopoverBehavior::Transient);
    p.setAnimates(true);
    p.setContentViewController(Some(&vc));
    p.setContentSize(size);
    p.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*target)));
    // Slint's y runs down the window; so does the host's if it's flipped.
    let (rect, edge) = if host.isFlipped() {
        (lock, NSRectEdge::MaxY)
    } else {
        let mut r = lock;
        r.origin.y = host.frame().size.height - lock.origin.y - lock.size.height;
        (r, NSRectEdge::MinY)
    };
    p.showRelativeToRect_ofView_preferredEdge(rect, host, edge);
    OPEN.with(|o| *o.borrow_mut() = Some((p, target)));
}

/// The debug driver presses the pop-up's button `n` (0: clear, 1: settings,
/// 2: the blocking switch), as a click would.
pub(crate) fn debug_press(n: usize) {
    let Some((p, _)) = OPEN.with(|o| o.borrow().clone()) else { return };
    if n == 2 {
        if let Some(s) = SWITCH.with(|s| s.borrow().clone()) {
            unsafe { s.performClick(None) };
        }
        return;
    }
    let Some(body) = p.contentViewController().map(|vc| vc.view()) else { return };
    let buttons: Vec<_> = body.subviews().iter().filter_map(|v| v.downcast::<NSButton>().ok()).collect();
    if let Some(b) = buttons.get(n) {
        unsafe { b.performClick(None) };
    }
}

/// The debug driver's shot: the pop-up's own window, if it's up.
pub(crate) fn debug_shot(base: &std::path::Path) {
    let Some((p, _)) = OPEN.with(|o| o.borrow().clone()) else { return };
    if let Some(w) = p.contentViewController().and_then(|vc| vc.view().window()) {
        super::debug::capture_window(w.windowNumber() as u32, &base.with_extension("siteinfo.png"));
        // And where it hangs: the browser window with what's above it.
        if let Some(main) = w.parentWindow() {
            super::debug::capture_above(&main, &base.with_extension("siteinfo-window.png"));
        }
    }
}
