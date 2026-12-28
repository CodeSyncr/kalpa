//! Ketu, Kalpa Code's character: a small comet whose eyes are two text cursors, and whose tail
//! streams when you type. Kin to Kalpa the tree, Surya and Chandra (ADR-0041).
use gpui::{prelude::*, *};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood { Rest, Typing, Thinking, Happy, Asleep }

pub struct Comet { pub mood: Mood, size: f32, born: Instant, since: Instant, moving_until: Instant, look: Point<f32>, center: Point<f32>, live: bool, _tick: Task<()>, _next: Option<Task<()>> }

const EMBER: u32 = 0xe8743b;
const AMBER: u32 = 0xf0a35e;
const GOLD: u32 = 0xffd48a;
const LIGHT: u32 = 0xfff3d6;
const INK: u32 = 0x3a1d0c;

impl Comet {
    pub fn new(size: f32, cx: &mut Context<Self>) -> Self {
        // Moves in gestures of a second or two and rests in between, when nothing is drawn.
        let tick = cx.spawn(async move |this, cx| {
            let mut n = 0u32;
            loop {
                let nap = 7000 + (n * 1373) % 5000;
                n += 1;
                cx.background_executor().timer(Duration::from_millis(nap as u64)).await;
                if this.update(cx, |c: &mut Self, cx| if c.live && c.mood != Mood::Asleep { c.gesture(1.5); cx.notify(); }).is_err() { return; }
            }
        });
        let now = Instant::now();
        Comet { mood: Mood::Rest, size, born: now, since: now, moving_until: now + Duration::from_secs(3), look: point(0., 0.), center: point(0., 0.), live: true, _tick: tick, _next: None }
    }
    fn gesture(&mut self, secs: f32) { self.moving_until = self.moving_until.max(Instant::now() + Duration::from_secs_f32(secs)); }
    pub fn feel(&mut self, mood: Mood, cx: &mut Context<Self>) {
        if self.mood == mood { if mood == Mood::Typing { self.gesture(1.); } return; }
        self.mood = mood;
        self.since = Instant::now();
        self.gesture(if mood == Mood::Asleep { 1. } else { 1.6 });
        cx.notify();
    }
    pub fn look_at(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let d = point(f32::from(p.x) - self.center.x, f32::from(p.y) - self.center.y);
        let n = (d.x * d.x + d.y * d.y).sqrt().max(1.);
        let k = (n / 160.).min(1.);
        let to = point(d.x / n * k, d.y / n * k);
        if (to.x - self.look.x).abs() + (to.y - self.look.y).abs() > 0.06 { self.look = to; cx.notify(); }
    }
}

impl Render for Comet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { crate::drawn("ketu");
        let motion = crate::config::Settings::get(cx).motion();
        self.live = motion && window.is_window_active();
        let now = Instant::now();
        if self.mood == Mood::Happy && now.duration_since(self.since).as_secs_f32() > 1.6 { self.mood = Mood::Rest; self.since = now; }
        let busy = self.mood == Mood::Thinking || now < self.moving_until;
        if self.live && busy {
            // Each frame draws the whole window, so at rest it moves at half the pace.
            if self.mood == Mood::Rest { self._next = Some(cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(33)).await; let _ = this.update(cx, |_, cx| cx.notify()); })); }
            else { window.request_animation_frame(); }
        }
        let (t, age, mood, look, me) = (if motion { now.duration_since(self.born).as_secs_f32() } else { 0. }, now.duration_since(self.since).as_secs_f32(), self.mood, self.look, cx.entity());
        // Eases in and out of each gesture, so it never stops with a jerk.
        let left = self.moving_until.saturating_duration_since(now).as_secs_f32();
        let amp = if mood == Mood::Thinking { 1. } else if motion { (left / 0.6).min(1.) } else { 0. };
        let shut = motion && busy && mood != Mood::Asleep && (t % 2.9) < 0.13;
        div().id("ketu").size(px(self.size)).flex_none().on_click(cx.listener(|c, _, _, cx| { c.mood = Mood::Rest; c.feel(Mood::Happy, cx); }))
            .child(canvas(|_, _, _| (), move |b, _, w, cx| {
                me.update(cx, |c, _| c.center = point(f32::from(b.center().x), f32::from(b.center().y)));
                draw(b, t, age, amp, mood, look, shut, w);
            }).size_full())
    }
}

/// Draws Ketu on a 100-unit grid.
#[allow(clippy::too_many_arguments)]
fn draw(b: Bounds<Pixels>, t: f32, age: f32, amp: f32, mood: Mood, look: Point<f32>, shut: bool, window: &mut Window) {
    let k = f32::from(b.size.width) / 100.;
    let hop = if mood == Mood::Happy { -(age * 6.5).sin().abs() * 11. * (1. - age / 1.6).max(0.) } else { 0. };
    let speed = match mood { Mood::Typing => 13., Mood::Thinking => 8., Mood::Happy => 11., Mood::Asleep => 0., Mood::Rest => 4. };
    let bob = (t * 2.2).sin() * 1.3 * amp + hop;
    let at = |x: f32, y: f32| point(b.left() + px(x * k), b.top() + px((y + bob) * k));
    let (cx, cy, r) = (38., 62., 25.);
    let long = match mood { Mood::Typing => 1.06, Mood::Asleep => 0.72, _ => 0.95 };
    // The tail: three flames, each inside the last, streaming up and to the right.
    let (ux, uy) = (0.735f32, -0.678f32);
    let (nx, ny) = (-uy, ux);
    for (i, (w, l, c0, c1, a)) in [(24.5, 74., EMBER, AMBER, 0.55), (17., 62., AMBER, GOLD, 0.9), (9.5, 47., GOLD, LIGHT, 1.)].into_iter().enumerate() {
        let sway = (t * speed + i as f32 * 1.1).sin() * (4.2 - i as f32) * amp;
        let curl = (t * speed * 0.7 + i as f32).cos() * 3. * amp;
        let l = l * long;
        let p = |along: f32, across: f32| at(cx + ux * along + nx * across, cy + uy * along + ny * across);
        let mut path = PathBuilder::fill();
        path.move_to(p(0., -w));
        path.cubic_bezier_to(p(l, 7. + sway), p(l * 0.45, -w * 1.02), p(l * 0.68, -w * 0.30 + curl));
        path.cubic_bezier_to(p(0., w), p(l * 0.80, w * 0.62 + curl), p(l * 0.38, w * 1.12));
        path.close();
        if let Ok(path) = path.build() { window.paint_path(path, linear_gradient(47., linear_color_stop(rgb(c1), 0.25), linear_color_stop(Hsla::from(rgb(c0)).opacity(a * 0.75), 1.))); }
    }
    // Sparks that drift off the tail while it works.
    if amp > 0. && matches!(mood, Mood::Typing | Mood::Thinking | Mood::Happy) {
        for i in 0..4 {
            let f = (t * 0.9 + i as f32 * 0.27).fract();
            let s = (1. - f) * 2.6;
            let c = at(cx + ux * (34. + f * 40.) + nx * ((i as f32 - 1.5) * 9.), cy + uy * (34. + f * 40.) + ny * ((i as f32 - 1.5) * 9.));
            window.paint_quad(fill(Bounds::centered_at(c, size(px(s * 2. * k), px(s * 2. * k))), Hsla::from(rgb(GOLD)).opacity(1. - f)).corner_radii(px(s * k)));
        }
    }
    // The head.
    let ball = |x: f32, y: f32, r: f32| Bounds::centered_at(at(x, y), size(px(r * 2. * k), px(r * 2. * k)));
    window.paint_quad(fill(ball(cx, cy, r), linear_gradient(200., linear_color_stop(rgb(0xffc56f), 0.), linear_color_stop(rgb(0xee8344), 1.))).corner_radii(px(r * k)));
    window.paint_quad(fill(ball(cx - 1.5, cy + 2., r - 4.5), linear_gradient(200., linear_color_stop(rgb(0xffdf9e), 0.), linear_color_stop(rgb(0xf9ae62), 1.))).corner_radii(px((r - 4.5) * k)));
    // Eyes: two cursors. They blink as a cursor does.
    let look = if mood == Mood::Thinking { point((t * 1.6).cos() * 0.8, -0.7 + (t * 1.6).sin() * 0.25) } else { look };
    let (ex, ey) = (cx - 2. + look.x * 4.5, cy - 1. + look.y * 3.5);
    let ink = rgb(INK);
    for s in [-1., 1.] {
        let x = ex + s * 7.6;
        let (w, h) = if mood == Mood::Asleep || shut { (7., 2.2) } else if mood == Mood::Happy { (4.2, 9.) } else { (4.2, 12.5) };
        let q = Bounds::centered_at(at(x, ey), size(px(w * k), px(h * k)));
        window.paint_quad(fill(q, ink).corner_radii(px((w.min(h) / 2.) * k)));
        if h > 5. && k > 0.4 { window.paint_quad(fill(Bounds::centered_at(at(x + 0.5, ey - h * 0.24), size(px(1.7 * k), px(2.6 * k))), rgb(LIGHT)).corner_radii(px(0.8 * k))); }
    }
    if k > 0.25 {
        for s in [-1., 1.] { window.paint_quad(fill(Bounds::centered_at(at(ex + s * 14., ey + 8.), size(px(5.5 * k), px(3.4 * k))), Hsla::from(rgb(0xe8602f)).opacity(0.38)).corner_radii(px(1.7 * k))); }
        let mut m = PathBuilder::stroke(px(1.9 * k));
        let (w, d) = match mood { Mood::Happy => (5., 5.5), Mood::Asleep => (1.8, 0.8), Mood::Thinking => (2., -0.6), _ => (3.4, 2.8) };
        m.move_to(at(ex - w, ey + 9.));
        m.curve_to(at(ex + w, ey + 9.), at(ex, ey + 9. + d * 1.6));
        if let Ok(m) = m.build() { window.paint_path(m, ink); }
    }
}
