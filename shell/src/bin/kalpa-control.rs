//! kalpa-control, the control centre: network, Bluetooth, sound, and
//! Restart / Shut down. The menu bar's toggles button starts it; a click
//! outside or Esc closes it. Only one runs at a time.

use kalpa_shell::{
    platform::{spawn, App, LayerSpec},
    popup, sysinfo, ControlCentre, ControlMetrics,
};
use slint::{ComponentHandle, Timer, TimerMode};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use std::time::Duration;

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-control {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let Some(_guard) = popup::start("kalpa-control") else { return };
    if let Err(e) = run() {
        eprintln!("kalpa-control: {e}");
    }
}

fn refresh(ui: &ControlCentre) {
    let ifaces = sysinfo::interfaces();
    match ifaces.iter().find(|i| i.up && !i.addrs.is_empty()).or(ifaces.first()) {
        Some(i) => {
            ui.set_network_kind(if i.wifi { "wifi" } else { "wired" }.into());
            ui.set_network_title(if i.wifi { "Wi-Fi" } else { "Ethernet" }.into());
            let connected = i.up && !i.addrs.is_empty();
            ui.set_network_on(connected);
            ui.set_network_detail(
                if connected {
                    "Connected".to_string()
                } else if i.up {
                    "Connecting…".into()
                } else {
                    "Not connected".into()
                }
                .into(),
            );
        }
        None => {
            ui.set_network_kind("wired".into());
            ui.set_network_title("Network".into());
            ui.set_network_on(false);
            ui.set_network_detail("No network hardware".into());
        }
    }
    let bt = sysinfo::bluetooth_adapters();
    ui.set_bluetooth_on(bt > 0);
    ui.set_bluetooth_detail(if bt > 0 { "On" } else { "No adapter" }.into());
    ui.set_host(sysinfo::hostname().into());
    ui.set_uptime(format!("on for {}", sysinfo::human_duration(sysinfo::uptime())).into());
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new()?;
    let quit = app.quit_flag();
    let ui = ControlCentre::new()?;
    ui.global::<kalpa_shell::Motion>().set_reduced(kalpa_shell::prefs::load().desktop.reduce_motion);
    let m = ui.global::<ControlMetrics>();
    let (w, h, margin) = (m.get_width() as u32, m.get_height() as u32, m.get_margin() as i32);
    app.add_slint_layer(LayerSpec {
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::RIGHT,
        size: (w, h),
        exclusive_zone: 0,
        margin: (6, 0, 0, 0),
        keyboard: KeyboardInteractivity::OnDemand,
        namespace: "kalpa-control",
        input: Some((margin, 0, w as i32 - 2 * margin, h as i32 - margin)),
        glass: {
            let ui = ui.as_weak();
            Some(Box::new(move |(w, _)| {
                let ph = ui.upgrade().map(|u| u.get_panel_height().ceil() as i32).unwrap_or(0);
                vec![(margin, 0, w as i32 - 2 * margin, ph)]
            }))
        },
    });
    ui.show()?;

    refresh(&ui);
    match sysinfo::volume() {
        Some(v) => {
            ui.set_has_sound(true);
            ui.set_volume(v.min(1.0));
        }
        None => {
            ui.set_has_sound(false);
            ui.set_sound_detail(if sysinfo::sound_cards() == 0 { "No sound card" } else { "No sound output" }.into());
        }
    }
    let tick = Timer::default();
    {
        let ui = ui.as_weak();
        tick.start(TimerMode::Repeated, Duration::from_secs(2), move || {
            if let Some(ui) = ui.upgrade() {
                refresh(&ui);
            }
        });
    }

    ui.on_volume_changed(|v| sysinfo::set_volume(v));
    {
        let quit = quit.clone();
        ui.on_settings(move |section| {
            if section.is_empty() {
                spawn("kalpa-settings");
            } else {
                spawn(&format!("kalpa-settings --section {section}"));
            }
            quit.set(true);
        });
    }
    // The first click arms Restart or Shut down; the second, within a few
    // seconds, does it.
    let disarm = Timer::default();
    {
        let weak = ui.as_weak();
        ui.on_arm(move |what| {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_armed(what.clone());
            ui.set_note(if what == "reboot" { "Click Restart again to restart." } else { "Click Shut down again to shut down." }.into());
            let weak = weak.clone();
            disarm.start(TimerMode::SingleShot, Duration::from_secs(4), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_armed("".into());
                    ui.set_note("".into());
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_power(move |what| {
            let Some(ui) = weak.upgrade() else { return };
            match sysinfo::power(&what) {
                Ok(()) => ui.set_note(if what == "reboot" { "Restarting…" } else { "Shutting down…" }.into()),
                Err(e) => {
                    ui.set_armed("".into());
                    ui.set_note(format!("Couldn't: {e}").into());
                }
            }
        });
    }
    ui.on_dismiss(move || quit.set(true));
    app.run()
}
