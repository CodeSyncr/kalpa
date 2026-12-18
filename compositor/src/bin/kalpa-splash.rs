//! kalpa-splash: the boot animation from early boot until the session starts
//! (ADR-0024). Kalpa's logo on black, exactly where the firmware and the
//! kernel drew it, with "first light" (dawn.rs) moving under it. It draws
//! with the CPU into a dumb buffer, so it needs no GPU driver beyond KMS.
//!
//! kalpa-splash.service conflicts with the session units, so starting the
//! session stops it first and the display is free for the compositor, whose
//! boot screen carries the animation on. It also leaves by itself after
//! `LIFETIME`, so a machine that never starts a session shows its console.

#[path = "../dawn.rs"]
mod dawn;

use smithay::reexports::drm::{
    buffer::DrmFourcc,
    control::{connector, ClipRect, Device as ControlDevice},
    Device,
};
use std::{
    os::fd::{AsFd, BorrowedFd},
    path::Path,
    time::{Duration, Instant},
};

/// Made by tools/brand/bootlogo.swift: "KA8\0", width, height, coverage.
static LOGO: &[u8] = include_bytes!("../../assets/boot-logo.a8");
/// Kalpa Dawn's paper colour, as in the splash and the compositor.
const INK: [f32; 3] = [244.0 / 255.0, 236.0 / 255.0, 225.0 / 255.0];
const LIFETIME: Duration = Duration::from_secs(30);
const FRAME: Duration = Duration::from_millis(16);

struct Card(std::fs::File);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl Device for Card {}
impl ControlDevice for Card {}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-splash {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        // Not worth failing a boot over: the kernel's logo stays up.
        eprintln!("kalpa-splash: {e}");
    }
}

/// The first card with a connected screen, waiting a little for udev.
fn open_card() -> Result<Card, String> {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        for n in 0..4 {
            let p = format!("/dev/dri/card{n}");
            if !Path::new(&p).exists() {
                continue;
            }
            if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(&p) {
                let card = Card(f);
                if card.resource_handles().is_ok_and(|r| !r.connectors().is_empty()) {
                    return Ok(card);
                }
            }
        }
        if Instant::now() > until {
            return Err("no display (no /dev/dri/card with connectors)".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn run() -> Result<(), String> {
    let (lw, lh) = match LOGO {
        [b'K', b'A', b'8', 0, rest @ ..] if rest.len() >= 8 => (
            u32::from_le_bytes(rest[0..4].try_into().unwrap()) as usize,
            u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize,
        ),
        _ => return Err("bad logo".into()),
    };
    let cover = LOGO.get(12..12 + lw * lh).ok_or("short logo")?;

    let card = open_card()?;
    let res = card.resource_handles().map_err(|e| format!("resources: {e}"))?;
    // The screen the console is on: a connected connector, its CRTC and the
    // mode it already runs (so nothing flickers), else its preferred mode.
    let (conn, crtc, mode) = res
        .connectors()
        .iter()
        .filter_map(|&c| card.get_connector(c, false).ok())
        .filter(|c| c.state() == connector::State::Connected && !c.modes().is_empty())
        .find_map(|c| {
            let enc = c.current_encoder().and_then(|e| card.get_encoder(e).ok());
            let crtc = enc.and_then(|e| e.crtc()).or_else(|| {
                c.encoders().iter().filter_map(|&e| card.get_encoder(e).ok()).find_map(|e| {
                    res.filter_crtcs(e.possible_crtcs()).first().copied()
                })
            })?;
            let mode = card
                .get_crtc(crtc)
                .ok()
                .and_then(|i| i.mode())
                .or_else(|| c.modes().iter().find(|m| m.mode_type().contains(smithay::reexports::drm::control::ModeTypeFlags::PREFERRED)).copied())
                .or_else(|| c.modes().first().copied())?;
            Some((c.handle(), crtc, mode))
        })
        .ok_or("no connected screen")?;
    let (w, h) = mode.size();
    let (w, h) = (w as usize, h as usize);

    let mut db = card
        .create_dumb_buffer((w as u32, h as u32), DrmFourcc::Xrgb8888, 32)
        .map_err(|e| format!("dumb buffer: {e}"))?;
    let fb = card.add_framebuffer(&db, 24, 32).map_err(|e| format!("framebuffer: {e}"))?;
    let stride = smithay::reexports::drm::buffer::Buffer::pitch(&db) as usize;

    let (lx, ly) = dawn::logo_at((w as i32, h as i32), (lw as i32, lh as i32));
    let (tx, ty, tw, th) = dawn::track((w as i32, h as i32), (lw as i32, lh as i32));
    let (tx, ty, tw, th) = (tx as usize, ty as usize, tw as usize, th as usize);
    let mut map = card.map_dumb_buffer(&mut db).map_err(|e| format!("map: {e}"))?;
    {
        let px = map.as_mut();
        px.fill(0);
        for y in 0..lh {
            for x in 0..lw {
                let a = cover[y * lw + x] as f32 / 255.0;
                let i = (ly as usize + y) * stride + (lx as usize + x) * 4;
                if let Some(p) = px.get_mut(i..i + 4) {
                    p[0] = (INK[2] * a * 255.0) as u8;
                    p[1] = (INK[1] * a * 255.0) as u8;
                    p[2] = (INK[0] * a * 255.0) as u8;
                }
            }
        }
    }
    card.set_crtc(crtc, Some(fb), (0, 0), &[conn], Some(mode)).map_err(|e| format!("set mode: {e}"))?;
    // virtio-gpu and other shadow-buffered drivers only show what is marked dirty.
    let _ = card.dirty_framebuffer(fb, &[ClipRect::new(0, 0, w as u16, h as u16)]);

    let started = Instant::now();
    let mut line = vec![0u8; tw * th * 4];
    let clip = [ClipRect::new(tx as u16, ty as u16, (tx + tw) as u16, (ty + th) as u16)];
    while started.elapsed() < LIFETIME {
        line.fill(0);
        dawn::draw(&mut line, tw, th, tw * 4, INK, dawn::now(), 0.0);
        {
            let px = map.as_mut();
            for y in 0..th {
                let dst = (ty + y) * stride + tx * 4;
                if let Some(row) = px.get_mut(dst..dst + tw * 4) {
                    row.copy_from_slice(&line[y * tw * 4..(y + 1) * tw * 4]);
                }
            }
        }
        let _ = card.dirty_framebuffer(fb, &clip);
        std::thread::sleep(FRAME);
    }
    // Leaving closes the card: the kernel removes our framebuffer and puts
    // the console (and its logo) back.
    Ok(())
}
