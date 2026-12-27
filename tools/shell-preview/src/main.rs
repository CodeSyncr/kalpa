//! kalpa-shell-preview: renders the shell's Slint UI with the software
//! renderer the shell uses, over the Dawn wallpaper, imitating the
//! compositor's glass (blur and vibrancy, ADR-0022). Writes PNGs.
//!
//!   cargo run --release -- [OUT_DIR] [--scale N] [--only NAME]
//!   cargo run --release -- --live
//!
//! Time is virtual, so animations are captured frame by frame ("strips").
//! With --live it follows the real clock, in a window you can use.

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType, TargetPixel};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, SharedString, VecModel};
use std::{cell::Cell, cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

slint::include_modules!();

pub mod platform {
    /// Premultiplied BGRA, as the shell's buffers.
    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug)]
    pub struct Bgra {
        pub b: u8,
        pub g: u8,
        pub r: u8,
        pub a: u8,
    }
}
use platform::Bgra;

#[path = "../../../shell/src/wallpaper.rs"]
mod wallpaper;

// Where the characters are, by the time of day.
#[allow(dead_code)]
#[path = "../../../shell/src/friends.rs"]
mod friends;
#[allow(dead_code)] // the shell uses it
#[path = "../../../shell/src/dockorder.rs"]
mod dockorder;

// The Kalpa Bar's sums, for the live window.
#[allow(dead_code)]
#[path = "../../../shell/src/calc.rs"]
mod calc;

impl TargetPixel for Bgra {
    fn blend(&mut self, c: PremultipliedRgbaColor) {
        let ia = (255 - c.alpha) as u16;
        self.r = (self.r as u16 * ia / 255) as u8 + c.red;
        self.g = (self.g as u16 * ia / 255) as u8 + c.green;
        self.b = (self.b as u16 * ia / 255) as u8 + c.blue;
        self.a = (self.a as u16 + c.alpha as u16 - (self.a as u16 * c.alpha as u16) / 255) as u8;
    }
    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Bgra { b, g, r, a: 255 }
    }
    fn background() -> Self {
        Bgra::default()
    }
}

// ------------------------------------------------------------------ platform

thread_local! {
    static NOW: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static CREATED: RefCell<Vec<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(Vec::new()) };
}

struct Preview;

impl Platform for Preview {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        CREATED.with(|c| c.borrow_mut().push(w.clone()));
        Ok(w)
    }
    fn duration_since_start(&self) -> Duration {
        NOW.with(|n| n.get())
    }
}

fn advance(ms: u64) {
    NOW.with(|n| n.set(n.get() + Duration::from_millis(ms)));
    slint::platform::update_timers_and_animations();
}

/// Lets time run, in 16 ms frames, so animations settle.
fn settle(ms: u64) {
    for _ in 0..(ms / 16).max(1) {
        advance(16);
    }
}

/// A component's window, at a logical size and scale.
struct Surface {
    win: Rc<MinimalSoftwareWindow>,
    w: u32,
    h: u32,
    scale: f32,
}

impl Surface {
    fn take(w: u32, h: u32, scale: f32) -> Surface {
        let win = CREATED.with(|c| c.borrow_mut().pop()).expect("a window was created");
        win.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        win.set_size(PhysicalSize::new((w as f32 * scale) as u32, (h as f32 * scale) as u32));
        Surface { win, w, h, scale }
    }
    fn pw(&self) -> u32 {
        (self.w as f32 * self.scale) as u32
    }
    fn ph(&self) -> u32 {
        (self.h as f32 * self.scale) as u32
    }
    fn render(&self) -> Vec<Bgra> {
        let (pw, ph) = (self.pw(), self.ph());
        let mut buf = vec![Bgra::default(); (pw * ph) as usize];
        self.win.request_redraw();
        self.win.draw_if_needed(|r| {
            r.render(&mut buf, pw as usize);
        });
        buf
    }
    fn hover(&self, x: f32, y: f32) {
        self.win.dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(x, y) });
    }
    fn press(&self, x: f32, y: f32) {
        self.hover(x, y);
        self.win.dispatch_event(WindowEvent::PointerPressed { position: LogicalPosition::new(x, y), button: PointerEventButton::Left });
    }
    fn release(&self, x: f32, y: f32) {
        self.win.dispatch_event(WindowEvent::PointerReleased { position: LogicalPosition::new(x, y), button: PointerEventButton::Left });
    }
    fn leave(&self) {
        self.win.dispatch_event(WindowEvent::PointerExited);
    }
}

// ------------------------------------------------------------------ canvas

/// An opaque picture, in linear 0..1 floats for the blur, premultiplied.
#[derive(Clone)]
struct Canvas {
    w: u32,
    h: u32,
    px: Vec<[f32; 3]>,
}

impl Canvas {
    fn new(w: u32, h: u32, fill: [f32; 3]) -> Canvas {
        Canvas { w, h, px: vec![fill; (w * h) as usize] }
    }
    fn wallpaper(w: u32, h: u32) -> Canvas {
        Canvas::sky(w, h, wallpaper::Sky::PLAIN)
    }
    fn sky(w: u32, h: u32, sky: wallpaper::Sky) -> Canvas {
        let mut buf = vec![Bgra::default(); (w * h) as usize];
        wallpaper::paint(&mut buf, w, h, sky);
        Canvas { w, h, px: buf.iter().map(|p| [p.r as f32 / 255.0, p.g as f32 / 255.0, p.b as f32 / 255.0]).collect() }
    }

    /// The compositor's glass: what is under the rounded rectangle, blurred
    /// and a little more saturated (vibrancy 1.2).
    fn glass(&mut self, x: i32, y: i32, w: i32, h: i32, radius: f32, scale: f32) {
        let pad = (64.0 * scale) as i32;
        let (x0, y0) = ((x - pad).max(0), (y - pad).max(0));
        let (x1, y1) = ((x + w + pad).min(self.w as i32), (y + h + pad).min(self.h as i32));
        let (rw, rh) = ((x1 - x0) as usize, (y1 - y0) as usize);
        if rw == 0 || rh == 0 {
            return;
        }
        let mut region: Vec<[f32; 3]> = Vec::with_capacity(rw * rh);
        for yy in y0..y1 {
            for xx in x0..x1 {
                region.push(self.px[(yy as u32 * self.w + xx as u32) as usize]);
            }
        }
        // Dual Kawase over four halvings is close to a wide Gaussian:
        // three box passes each way.
        let r = (20.0 * scale) as usize;
        for _ in 0..3 {
            box_blur_h(&mut region, rw, rh, r);
            box_blur_v(&mut region, rw, rh, r);
        }
        let rad = radius * scale;
        let rad = rad.min(w as f32 / 2.0).min(h as f32 / 2.0);
        // Corners that meet the screen's edge stay square, as in the compositor.
        let edge_top = y <= 0;
        for yy in y.max(0)..(y + h).min(self.h as i32) {
            for xx in x.max(0)..(x + w).min(self.w as i32) {
                let (px, py) = (xx as f32 + 0.5 - (x as f32 + w as f32 / 2.0), yy as f32 + 0.5 - (y as f32 + h as f32 / 2.0));
                let r = if edge_top && py < 0.0 { 0.0 } else { rad };
                let qx = px.abs() - w as f32 / 2.0 + r;
                let qy = py.abs() - h as f32 / 2.0 + r;
                let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let c = region[(yy - y0) as usize * rw + (xx - x0) as usize];
                let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                let v = [0, 1, 2].map(|i| (l + (c[i] - l) * 1.2).clamp(0.0, 1.0));
                let dst = &mut self.px[(yy as u32 * self.w + xx as u32) as usize];
                for i in 0..3 {
                    dst[i] = dst[i] * (1.0 - cov) + v[i] * cov;
                }
            }
        }
    }

    /// A layer surface's buffer on top, at (x, y).
    fn over(&mut self, buf: &[Bgra], bw: u32, bh: u32, x: i32, y: i32) {
        for yy in 0..bh as i32 {
            let ty = y + yy;
            if ty < 0 || ty >= self.h as i32 {
                continue;
            }
            for xx in 0..bw as i32 {
                let tx = x + xx;
                if tx < 0 || tx >= self.w as i32 {
                    continue;
                }
                let s = buf[(yy as u32 * bw + xx as u32) as usize];
                if s.a == 0 && s.r == 0 && s.g == 0 && s.b == 0 {
                    continue;
                }
                let ia = 1.0 - s.a as f32 / 255.0;
                let d = &mut self.px[(ty as u32 * self.w + tx as u32) as usize];
                d[0] = s.r as f32 / 255.0 + d[0] * ia;
                d[1] = s.g as f32 / 255.0 + d[1] * ia;
                d[2] = s.b as f32 / 255.0 + d[2] * ia;
            }
        }
    }

    fn surface(&mut self, s: &Surface, x: i32, y: i32) {
        let buf = s.render();
        self.over(&buf, s.pw(), s.ph(), x, y);
    }

    fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Canvas {
        let mut c = Canvas::new(w, h, [0.0; 3]);
        for yy in 0..h {
            for xx in 0..w {
                let (sx, sy) = ((x + xx).min(self.w - 1), (y + yy).min(self.h - 1));
                c.px[(yy * w + xx) as usize] = self.px[(sy * self.w + sx) as usize];
            }
        }
        c
    }

    /// Canvases side by side (a strip of animation frames), with a gap.
    fn strip(frames: &[Canvas], gap: u32, bg: [f32; 3]) -> Canvas {
        let w = frames.iter().map(|f| f.w).sum::<u32>() + gap * (frames.len() as u32 + 1);
        let h = frames.iter().map(|f| f.h).max().unwrap_or(0) + 2 * gap;
        let mut c = Canvas::new(w, h, bg);
        let mut x = gap;
        for f in frames {
            for yy in 0..f.h {
                for xx in 0..f.w {
                    c.px[((yy + gap) * w + x + xx) as usize] = f.px[(yy * f.w + xx) as usize];
                }
            }
            x += f.w + gap;
        }
        c
    }

    fn stack(rows: &[Canvas], bg: [f32; 3]) -> Canvas {
        let w = rows.iter().map(|f| f.w).max().unwrap_or(0);
        let h = rows.iter().map(|f| f.h).sum::<u32>();
        let mut c = Canvas::new(w, h, bg);
        let mut y = 0;
        for f in rows {
            for yy in 0..f.h {
                for xx in 0..f.w {
                    c.px[((y + yy) * w + xx) as usize] = f.px[(yy * f.w + xx) as usize];
                }
            }
            y += f.h;
        }
        c
    }

    fn save(&self, path: &PathBuf) {
        let file = std::fs::File::create(path).expect("create png");
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), self.w, self.h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().expect("png header");
        let data: Vec<u8> = self.px.iter().flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)).collect();
        wr.write_image_data(&data).expect("png data");
        println!("wrote {}", path.display());
    }
}

fn box_blur_h(px: &mut [[f32; 3]], w: usize, h: usize, r: usize) {
    let mut line = vec![[0.0f32; 3]; w];
    let n = (2 * r + 1) as f32;
    for y in 0..h {
        let row = &px[y * w..(y + 1) * w];
        let mut acc = [0.0f32; 3];
        let at = |i: isize| row[i.clamp(0, w as isize - 1) as usize];
        for i in -(r as isize)..=(r as isize) {
            let c = at(i);
            for k in 0..3 {
                acc[k] += c[k];
            }
        }
        for x in 0..w {
            line[x] = acc.map(|v| v / n);
            let (add, sub) = (at(x as isize + r as isize + 1), at(x as isize - r as isize));
            for k in 0..3 {
                acc[k] += add[k] - sub[k];
            }
        }
        px[y * w..(y + 1) * w].copy_from_slice(&line);
    }
}

fn box_blur_v(px: &mut [[f32; 3]], w: usize, h: usize, r: usize) {
    let mut col = vec![[0.0f32; 3]; h];
    let n = (2 * r + 1) as f32;
    for x in 0..w {
        let at = |px: &[[f32; 3]], i: isize| px[i.clamp(0, h as isize - 1) as usize * w + x];
        let mut acc = [0.0f32; 3];
        for i in -(r as isize)..=(r as isize) {
            let c = at(px, i);
            for k in 0..3 {
                acc[k] += c[k];
            }
        }
        for y in 0..h {
            col[y] = acc.map(|v| v / n);
            let (add, sub) = (at(px, y as isize + r as isize + 1), at(px, y as isize - r as isize));
            for k in 0..3 {
                acc[k] += add[k] - sub[k];
            }
        }
        for y in 0..h {
            px[y * w + x] = col[y];
        }
    }
}

// ------------------------------------------------------------------ scenes

fn hex(c: u32) -> slint::Color {
    slint::Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

include!("scenes.rs");
include!("live.rs");

fn main() {
    let mut out = PathBuf::from("out");
    let mut scale = 1.0f32;
    let mut only: Option<String> = None;
    let mut live = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--scale" => scale = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0),
            "--only" => only = args.next(),
            "--live" => live = true,
            _ => out = PathBuf::from(a),
        }
    }
    let fonts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts");
    if !fonts.join("Geist[wght].ttf").exists() {
        eprintln!("No fonts: run tools/shell-preview/fetch-fonts.sh first.");
        std::process::exit(1);
    }
    // Safety: single-threaded, before Slint reads it.
    std::env::set_var("SLINT_FONT_PATH", &fonts);
    slint::platform::set_platform(Box::new(Preview)).expect("platform");
    settle(16);
    if live {
        run_live();
        return;
    }
    std::fs::create_dir_all(&out).expect("output folder");
    run_scenes(&out, scale, only.as_deref());
}

#[cfg(test)]
mod dock_feel {
    use super::*;

    /// docs/design/dock-feel.md: a swell turned round half way carries on from
    /// where it is, at the speed it had, and Reduce motion takes it away. One
    /// test, because Slint has one platform a thread.
    #[test]
    fn the_swell_turns_round_smoothly() {
        slint::platform::set_platform(Box::new(Preview)).unwrap();
        settle(16);
        let dock = Dock::new().unwrap();
        let item = DockItem { installed: true, ..Default::default() };
        dock.set_items(std::rc::Rc::new(slint::VecModel::from(vec![item; 9])).into());
        dock.show().unwrap();
        let s = Surface::take(dock.get_wanted_width().ceil() as u32, dock.get_wanted_height().ceil() as u32, 1.0);
        settle(400);
        let rest = dock.get_pill_w();
        let at = (dock.get_wanted_width() / 2.0, dock.get_pill_y() + 30.0);
        let mut widths = vec![rest];
        let mut run = |frames: usize| {
            for _ in 0..frames {
                advance(4);
                widths.push(dock.get_pill_w());
            }
        };
        s.hover(at.0, at.1);
        run(20);
        s.leave();
        run(15);
        s.hover(at.0, at.1);
        run(300);
        let full = *widths.last().unwrap();
        assert!(full > rest + 20.0, "{rest} to {full}");
        // No jump in place, and none in speed.
        let step: Vec<f32> = widths.windows(2).map(|w| w[1] - w[0]).collect();
        let range = full - rest;
        assert!(step.iter().all(|d| d.abs() < range * 0.05), "a jump: {step:?}");
        assert!(step.windows(2).all(|d| (d[1] - d[0]).abs() < range * 0.02), "a jerk: {step:?}");
        assert!(widths.iter().all(|w| *w <= full + 0.1), "it went past");
        // It turned round before it was full.
        assert!(step[20..35].iter().any(|d| *d < 0.0));

        s.leave();
        settle(1000);
        assert!((dock.get_pill_w() - rest).abs() < 0.01);
        dock.global::<Motion>().set_reduced(true);
        s.hover(at.0, at.1);
        settle(400);
        assert!((dock.get_pill_w() - rest).abs() < 0.01, "Reduce motion still swells");
    }

    /// A dock of six pinned tiles, and three open apps after the divider,
    /// which writes down what it was asked to do.
    struct Bench {
        dock: Dock,
        s: Surface,
        moves: Rc<RefCell<Vec<(i32, i32)>>>,
        clicks: Rc<RefCell<Vec<i32>>>,
        /// Where the middle of each tile is at rest.
        at: Vec<f32>,
        y: f32,
    }

    fn bench() -> Bench {
        slint::platform::set_platform(Box::new(Preview)).unwrap();
        settle(16);
        let dock = Dock::new().unwrap();
        let item = |n: usize| DockItem { installed: true, running: true, name: format!("{n}").into(), ..Default::default() };
        let model = Rc::new(slint::VecModel::from((0..9).map(item).collect::<Vec<_>>()));
        dock.set_items(model.clone().into());
        dock.set_split(6);
        let (moves, clicks) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
        let (m, c) = (moves.clone(), clicks.clone());
        dock.on_reordered(move |a, b| {
            let it = model.remove(a as usize);
            model.insert(b as usize, it);
            m.borrow_mut().push((a, b));
        });
        dock.on_activate(move |i| c.borrow_mut().push(i));
        dock.show().unwrap();
        let s = Surface::take(dock.get_wanted_width().ceil() as u32, dock.get_wanted_height().ceil() as u32, 1.0);
        settle(400);
        let (t, g) = (dock.get_tile(), dock.get_gap());
        let at = (0..9).map(|i| dock.get_base_x() + dock.get_pad() + i as f32 * (t + g) + t / 2.0 + if i >= 6 { dock.get_sep() } else { 0.0 }).collect();
        let y = dock.get_pill_y() + dock.get_pad() + t / 2.0;
        Bench { dock, s, moves, clicks, at, y }
    }

    impl Bench {
        /// Presses at `from`, moves to `to` in `ms`, waits, and lets go.
        fn drag(&self, from: f32, to: f32, ms: u64, wait: u64) {
            self.s.press(from, self.y);
            let n = ms / 8;
            for i in 1..=n {
                advance(8);
                self.s.hover(from + (to - from) * i as f32 / n as f32, self.y);
            }
            settle(wait);
            self.s.release(to, self.y);
            assert!(self.moves.borrow().is_empty(), "the items move once it has landed");
            settle(700);
            assert!(!self.dock.get_dragging());
        }
        fn took(&self) -> (Vec<(i32, i32)>, Vec<i32>) {
            (self.moves.take(), self.clicks.take())
        }
    }

    #[test]
    fn a_dragged_tile_lands_where_it_is_let_go() {
        let b = bench();
        // Slowly, with a pause: right there.
        b.drag(b.at[1], b.at[3], 400, 200);
        assert_eq!(b.took(), (vec![(1, 3)], vec![]));
        b.drag(b.at[4], b.at[0], 400, 200);
        assert_eq!(b.took(), (vec![(4, 0)], vec![]));
        // Past an end, and across the divider: the last place on its side.
        b.drag(b.at[2], b.at[8] + 60.0, 500, 200);
        assert_eq!(b.took(), (vec![(2, 5)], vec![]));
        b.drag(b.at[8], b.at[0], 500, 200);
        assert_eq!(b.took(), (vec![(8, 6)], vec![]));
        // Flicked: it goes on past where it was let go.
        b.drag(b.at[0], b.at[1], 64, 0);
        let (m, c) = b.took();
        assert!(m.len() == 1 && m[0].0 == 0 && m[0].1 > 1, "{m:?}");
        assert!(c.is_empty());
        // A wobble is still a click, on that tile.
        b.drag(b.at[3], b.at[3] + 6.0, 80, 0);
        assert_eq!(b.took(), (vec![], vec![3]));
        // And with less motion it still works.
        b.dock.global::<Motion>().set_reduced(true);
        b.drag(b.at[1], b.at[3], 400, 200);
        assert_eq!(b.took(), (vec![(1, 3)], vec![]));
    }

    /// Nothing on the screen jumps when the items move at the end: the frame
    /// before looks like the frame after.
    #[test]
    fn the_drop_is_seamless() {
        let b = bench();
        // Give the tiles colours, to tell them apart.
        let m = b.dock.get_items();
        for i in 0..9 {
            let mut it = slint::Model::row_data(&m, i).unwrap();
            it.tile = slint::Color::from_rgb_u8(28 * i as u8, 90, 255 - 28 * i as u8);
            slint::Model::set_row_data(&m, i, it);
        }
        b.s.press(b.at[1], b.y);
        for i in 1..=40 {
            advance(8);
            b.s.hover(b.at[1] + (b.at[3] - b.at[1]) * i as f32 / 40.0, b.y);
        }
        settle(200);
        b.s.release(b.at[3], b.y);
        b.s.leave();
        let mut before = b.s.render();
        for _ in 0..100 {
            advance(8);
            let now = b.s.render();
            if !b.moves.borrow().is_empty() {
                // The dots fade in and the shadow settles; the tiles stay.
                let far = |a: &Bgra, b: &Bgra| (a.r as i32 - b.r as i32).abs().max((a.g as i32 - b.g as i32).abs()).max((a.b as i32 - b.b as i32).abs()) > 24;
                let n = before.iter().zip(&now).filter(|(a, b)| far(a, b)).count();
                assert!(n < 40, "{n} pixels changed as it dropped");
                return;
            }
            before = now;
        }
        panic!("it never landed");
    }
}
