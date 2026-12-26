//! The traffic lights, centred on the tab strip (ADR-0037). AppKit puts them
//! in its 28-point title bar; the strip is 40 points tall, its tabs centred
//! 23 points down. As in Electron's trafficLightPosition, the title bar's
//! container grows to twice that, the buttons in its middle.
//!
//! AppKit lays the title bar out again when the window resizes, comes back
//! from full screen or changes its title: the frame-changed notifications of
//! the close button and its container put them back at once, in the same
//! layout pass, and each tick looks again (AppKit may make new ones).

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{
    NSView, NSViewFrameDidChangeNotification, NSWindow, NSWindowButton, NSWindowDidExitFullScreenNotification,
    NSWindowDidResizeNotification, NSWindowStyleMask,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSPoint};
use std::ptr::NonNull;

/// The lights' middle, from the top of the window, and the first one's
/// left edge.
const MIDDLE_Y: f64 = 23.0;
const LEFT_X: f64 = 14.0;

pub type Observers = Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>;

/// Places `win`'s lights, and keeps them there until `forget`.
pub fn keep(win: &Retained<NSWindow>) -> Observers {
    place(win);
    let weak = Weak::from_retained(win);
    let block = block2::RcBlock::new(move |_: NonNull<NSNotification>| {
        if let Some(w) = weak.load() {
            place(&w);
        }
    });
    let center = NSNotificationCenter::defaultCenter();
    let any = |o: Retained<objc2_foundation::NSObject>| -> Retained<AnyObject> { o.into() };
    let window = || any(Retained::into_super(Retained::into_super(win.clone())));
    let mut watch = unsafe { vec![(NSWindowDidResizeNotification, window()), (NSWindowDidExitFullScreenNotification, window())] };
    if let Some((close, bar)) = views(win) {
        for v in [close, bar] {
            v.setPostsFrameChangedNotifications(true);
            watch.push((unsafe { NSViewFrameDidChangeNotification }, any(Retained::into_super(Retained::into_super(v)))));
        }
    }
    watch
        .into_iter()
        .map(|(name, obj)| unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), Some(&obj), None, &block) })
        .collect()
}

/// The close button, and the title bar's container.
fn views(win: &NSWindow) -> Option<(Retained<NSView>, Retained<NSView>)> {
    let close = win.standardWindowButton(NSWindowButton::CloseButton)?;
    let bar = unsafe { close.superview().and_then(|v| v.superview()) }?;
    Some((Retained::into_super(Retained::into_super(close)), bar))
}

pub fn forget(observers: &mut Observers) {
    let center = NSNotificationCenter::defaultCenter();
    for o in observers.drain(..) {
        let o: &AnyObject = o.as_ref();
        unsafe { center.removeObserver(o) };
    }
}

/// Moves the lights, if AppKit has put them back where it keeps them.
pub fn place(win: &NSWindow) {
    if win.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    let buttons = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton].map(|b| win.standardWindowButton(b));
    let [Some(close), Some(mini), _] = &buttons else { return };
    // The button's title bar view, and the container AppKit sizes it with.
    let Some(bar) = (unsafe { close.superview().and_then(|v| v.superview()) }) else { return };
    let height = MIDDLE_Y * 2.0;
    let button = close.frame();
    let y = ((height - button.size.height) / 2.0).round();
    let mut frame = bar.frame();
    let top = win.frame().size.height - height;
    if frame.size.height == height && frame.origin.y == top && button.origin.x == LEFT_X && button.origin.y == y {
        return;
    }
    frame.size.height = height;
    frame.origin.y = top;
    bar.setFrame(frame);
    let gap = mini.frame().origin.x - button.origin.x;
    for (i, b) in buttons.iter().enumerate() {
        if let Some(b) = b {
            b.setFrameOrigin(NSPoint::new(LEFT_X + i as f64 * gap, y));
        }
    }
}

/// For testing (debug.rs): the close button's middle, from the window's
/// top left.
pub fn middle(win: &NSWindow) -> Option<(f64, f64)> {
    let close = win.standardWindowButton(NSWindowButton::CloseButton)?;
    let r = close.convertRect_toView(close.bounds(), None);
    let h = win.contentView()?.frame().size.height;
    Some((r.origin.x + r.size.width / 2.0, h - (r.origin.y + r.size.height / 2.0)))
}
