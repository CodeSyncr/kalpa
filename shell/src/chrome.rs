//! Window chrome for Kalpa's own apps (ADR-0019). They draw their own toolbar
//! with the window buttons in it, as the design does, instead of sitting under
//! the compositor's title bar: `no-frame` asks for client-side decorations and
//! these move, maximise and minimise the window through the compositor.

use slint::winit_030::WinitWindowAccessor;

/// Hand the window to the compositor to move, from a toolbar drag.
pub fn start_move(w: &slint::Window) {
    let _ = w.with_winit_window(|ww| ww.drag_window());
}

/// The compositor keeps the pointer until the button comes up, so the app
/// never sees that release and the toolbar stays pressed: the next click
/// would only end that press instead of reaching what is under it. End it
/// here, off the window, so it counts as no click.
pub fn end_press(w: &slint::Window) {
    use slint::platform::{PointerEventButton, WindowEvent};
    w.dispatch_event(WindowEvent::PointerReleased { position: slint::LogicalPosition::new(-1.0, -1.0), button: PointerEventButton::Left });
}

pub fn toggle_maximized(w: &slint::Window) {
    w.set_maximized(!w.is_maximized());
}

/// The window buttons' third one: full screen over the menu bar and dock.
pub fn toggle_fullscreen(w: &slint::Window) {
    w.set_fullscreen(!w.is_fullscreen());
}

pub fn minimize(w: &slint::Window) {
    w.set_minimized(true);
}

/// Wire a window's `win-move`, `win-maximize` (a toolbar double-click),
/// `win-fullscreen` and `win-minimize` callbacks.
/// Closing is each app's own business (Text saves first).
#[macro_export]
macro_rules! wire_chrome {
    ($ui:expr) => {{
        use slint::ComponentHandle as _;
        let h = $ui.as_weak();
        $ui.on_win_move(move || {
            if let Some(u) = h.upgrade() {
                $crate::chrome::start_move(u.window());
            }
            // After the pointer event that started the move is handled.
            let h = h.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                if let Some(u) = h.upgrade() {
                    $crate::chrome::end_press(u.window());
                }
            });
        });
        let h = $ui.as_weak();
        $ui.on_win_maximize(move || {
            if let Some(u) = h.upgrade() {
                $crate::chrome::toggle_maximized(u.window());
            }
        });
        let h = $ui.as_weak();
        $ui.on_win_fullscreen(move || {
            if let Some(u) = h.upgrade() {
                $crate::chrome::toggle_fullscreen(u.window());
            }
        });
        let h = $ui.as_weak();
        $ui.on_win_minimize(move || {
            if let Some(u) = h.upgrade() {
                $crate::chrome::minimize(u.window());
            }
        });
    }};
}
