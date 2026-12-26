//! Game Mode's scaling (docs/adr/0042): a game that draws smaller than the
//! screen fills it, plainly, sharpened with FSR 1, or by whole pixels.
//!
//! `View` is the arithmetic, for drawing and for the pointer alike. `Scaled`
//! draws one of the game's surfaces at its new place.
//!
//! The two sharp passes (EASU and RCAS) are ported from AMD FidelityFX Super
//! Resolution 1.0, ffx_fsr1.h, to GLSL ES 1.00:
//!
//! Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
//!
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the "Software"),
//! to deal in the Software without restriction, including without limitation
//! the rights to use, copy, modify, merge, publish, distribute, sublicense,
//! and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions:
//! The above copyright notice and this permission notice shall be included in
//! all copies or substantial portions of the Software.
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
//! FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
//! DEALINGS IN THE SOFTWARE.

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{surface::WaylandSurfaceRenderElement, Element, Id, Kind, RenderElement, UnderlyingStorage},
            gles::{GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform, UniformName, UniformType},
            utils::{CommitCounter, DamageSet, OpaqueRegions},
            Bind, Color32F, Frame, Offscreen, Renderer,
        },
    },
    utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
};
use crate::colour::{Mapping, Target};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    /// The GPU's own; the screen may do it without us.
    #[default]
    Smooth,
    /// FSR 1
    Sharp,
    /// Each pixel becomes 2 × 2, 3 × 3, ...: old games stay crisp.
    Pixel,
}

impl Filter {
    pub fn parse(s: &str) -> Option<Filter> {
        [Filter::Smooth, Filter::Sharp, Filter::Pixel].into_iter().find(|f| f.name() == s)
    }
    pub fn name(self) -> &'static str {
        match self {
            Filter::Smooth => "smooth",
            Filter::Sharp => "sharp",
            Filter::Pixel => "pixel",
        }
    }
}

/// How a window smaller than its screen fills it: a factor and an offset
/// from the screen's corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    x: f64,
    y: f64,
    off: Point<f64, Logical>,
    screen: Size<i32, Logical>,
}

impl View {
    /// None if there is nothing to do.
    pub fn new(screen: Size<i32, Logical>, window: Size<i32, Logical>, filter: Filter) -> Option<View> {
        if window.w <= 0 || window.h <= 0 || screen.w <= 0 || screen.h <= 0 {
            return None;
        }
        let (sw, sh) = (screen.w as f64, screen.h as f64);
        let (w, h) = (window.w as f64, window.h as f64);
        let (x, y) = (sw / w, sh / h);
        let r = x.min(y);
        if r < 1.0 || x.max(y) < 1.005 {
            return None;
        }
        let (x, y) = match filter {
            Filter::Pixel => {
                let n = (r + 0.01).floor();
                (n, n)
            }
            // The same shape but for rounding: no line left at the edge.
            _ if (x / y - 1.0).abs() < 0.01 => (x, y),
            _ => (r, r),
        };
        Some(View { x, y, off: ((sw - w * x) / 2.0, (sh - h * y) / 2.0).into(), screen })
    }

    /// From the screen to the window, both from their corner.
    pub fn to_window(self, p: Point<f64, Logical>) -> Point<f64, Logical> {
        ((p.x - self.off.x) / self.x, (p.y - self.off.y) / self.y).into()
    }

    pub fn from_window(self, p: Point<f64, Logical>) -> Point<f64, Logical> {
        (p.x * self.x + self.off.x, p.y * self.y + self.off.y).into()
    }

    /// Where a rectangle of the window lands, in the screen's pixels.
    pub fn place(self, r: Rectangle<i32, Physical>, scale: f64) -> Rectangle<i32, Physical> {
        let x = |v: i32| (v as f64 * self.x + self.off.x * scale).round() as i32;
        let y = |v: i32| (v as f64 * self.y + self.off.y * scale).round() as i32;
        // The window's own size was rounded: end where the screen does.
        let end = |v: i32, screen: i32| {
            let edge = (screen as f64 * scale).round() as i32;
            if (v - edge).abs() <= 1 { edge } else { v }
        };
        let (x0, y0) = (x(r.loc.x), y(r.loc.y));
        let (x1, y1) = (end(x(r.loc.x + r.size.w), self.screen.w), end(y(r.loc.y + r.size.h), self.screen.h));
        Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into())
    }
}

/// The size a game is asked to draw at for `height` lines, in logical
/// pixels: the screen's shape. None at the screen's own height or above it.
pub fn window_size(screen: Size<i32, Logical>, scale: f64, height: u32) -> Option<Size<i32, Logical>> {
    let px = (screen.w as f64 * scale, screen.h as f64 * scale);
    if height == 0 || height as f64 >= px.1 - 1.0 {
        return None;
    }
    // Even, as video modes are.
    let w = (px.0 * height as f64 / px.1 / 2.0).round() * 2.0;
    Some(((w / scale).round() as i32, (height as f64 / scale).round() as i32).into())
}

// ---------------------------------------------------------------- shaders

/// Edge-adaptive upsampling: 12 taps, shaped along the edge they are on.
const EASU: &str = r#"
uniform vec2 tex_size;
vec3 at(vec2 p) {
    return mapped(texture2D(tex, (clamp(p, vec2(0.0), tex_size - 1.0) + 0.5) / tex_size)).rgb;
}
float luma(vec3 c) { return c.b * 0.5 + (c.r * 0.5 + c.g); }
void edge(inout vec2 dir, inout float len, float w, float a, float b, float c, float d, float e) {
    float dc = d - c;
    float cb = c - b;
    float lx = max(abs(dc), abs(cb));
    float dx = d - b;
    dir.x += dx * w;
    lx = lx > 0.0 ? clamp(abs(dx) / lx, 0.0, 1.0) : 0.0;
    len += lx * lx * w;
    float ec = e - c;
    float ca = c - a;
    float ly = max(abs(ec), abs(ca));
    float dy = e - a;
    dir.y += dy * w;
    ly = ly > 0.0 ? clamp(abs(dy) / ly, 0.0, 1.0) : 0.0;
    len += ly * ly * w;
}
void tap(inout vec3 sum, inout float weight, vec2 off, vec2 dir, vec2 len, float lob, float clp, vec3 c) {
    vec2 v = vec2(dot(off, dir), dot(off, vec2(-dir.y, dir.x))) * len;
    float d2 = min(dot(v, v), clp);
    float wb = 0.4 * d2 - 1.0;
    float wa = lob * d2 - 1.0;
    wb *= wb;
    wa *= wa;
    wb = 1.5625 * wb - 0.5625;
    float w = wb * wa;
    sum += c * w;
    weight += w;
}
void main() {
    vec2 pp = v_coords * tex_size - 0.5;
    vec2 fp = floor(pp);
    pp -= fp;
    //     b c
    //   e f g h
    //   i j k l
    //     n o
    vec3 b = at(fp + vec2(0.0, -1.0));
    vec3 c = at(fp + vec2(1.0, -1.0));
    vec3 e = at(fp + vec2(-1.0, 0.0));
    vec3 f = at(fp);
    vec3 g = at(fp + vec2(1.0, 0.0));
    vec3 h = at(fp + vec2(2.0, 0.0));
    vec3 i = at(fp + vec2(-1.0, 1.0));
    vec3 j = at(fp + vec2(0.0, 1.0));
    vec3 k = at(fp + vec2(1.0, 1.0));
    vec3 l = at(fp + vec2(2.0, 1.0));
    vec3 n = at(fp + vec2(0.0, 2.0));
    vec3 o = at(fp + vec2(1.0, 2.0));
    float bl = luma(b), cl = luma(c), el = luma(e), fl = luma(f), gl = luma(g), hl = luma(h);
    float il = luma(i), jl = luma(j), kl = luma(k), ll = luma(l), nl = luma(n), ol = luma(o);
    vec2 dir = vec2(0.0);
    float len = 0.0;
    edge(dir, len, (1.0 - pp.x) * (1.0 - pp.y), bl, el, fl, gl, jl);
    edge(dir, len, pp.x * (1.0 - pp.y), cl, fl, gl, hl, kl);
    edge(dir, len, (1.0 - pp.x) * pp.y, fl, il, jl, kl, nl);
    edge(dir, len, pp.x * pp.y, gl, jl, kl, ll, ol);
    float r2 = dot(dir, dir);
    dir = r2 < 1.0 / 32768.0 ? vec2(1.0, 0.0) : dir * inversesqrt(r2);
    len = len * 0.5;
    len *= len;
    float stretch = 1.0 / max(abs(dir.x), abs(dir.y));
    vec2 len2 = vec2(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    float lob = 0.5 + (0.21 - 0.5) * len;
    float clp = 1.0 / lob;
    vec3 lo = min(min(f, g), min(j, k));
    vec3 hi = max(max(f, g), max(j, k));
    vec3 sum = vec3(0.0);
    float weight = 0.0;
    tap(sum, weight, vec2(0.0, -1.0) - pp, dir, len2, lob, clp, b);
    tap(sum, weight, vec2(1.0, -1.0) - pp, dir, len2, lob, clp, c);
    tap(sum, weight, vec2(-1.0, 1.0) - pp, dir, len2, lob, clp, i);
    tap(sum, weight, vec2(0.0, 1.0) - pp, dir, len2, lob, clp, j);
    tap(sum, weight, vec2(0.0, 0.0) - pp, dir, len2, lob, clp, f);
    tap(sum, weight, vec2(-1.0, 0.0) - pp, dir, len2, lob, clp, e);
    tap(sum, weight, vec2(1.0, 1.0) - pp, dir, len2, lob, clp, k);
    tap(sum, weight, vec2(2.0, 1.0) - pp, dir, len2, lob, clp, l);
    tap(sum, weight, vec2(2.0, 0.0) - pp, dir, len2, lob, clp, h);
    tap(sum, weight, vec2(1.0, 0.0) - pp, dir, len2, lob, clp, g);
    tap(sum, weight, vec2(1.0, 2.0) - pp, dir, len2, lob, clp, o);
    tap(sum, weight, vec2(0.0, 2.0) - pp, dir, len2, lob, clp, n);
    // No ringing beyond the four nearest.
    gl_FragColor = vec4(clamp(sum / weight, lo, hi), 1.0) * alpha;
}
"#;

/// Contrast-adaptive sharpening, as strong as it can be without clipping.
const RCAS: &str = r#"
uniform vec2 tex_size;
uniform float strength;
vec3 at(vec2 p) {
    return texture2D(tex, clamp(v_coords + p / tex_size, 0.5 / tex_size, 1.0 - 0.5 / tex_size)).rgb;
}
void main() {
    vec3 b = at(vec2(0.0, -1.0));
    vec3 d = at(vec2(-1.0, 0.0));
    vec3 e = at(vec2(0.0));
    vec3 f = at(vec2(1.0, 0.0));
    vec3 h = at(vec2(0.0, 1.0));
    vec3 lo = min(min(b, d), min(f, h));
    vec3 hi = max(max(b, d), max(f, h));
    vec3 hit_lo = min(lo, e) / max(4.0 * hi, vec3(1e-4));
    vec3 hit_hi = (1.0 - max(hi, e)) / min(4.0 * lo - 4.0, vec3(-1e-4));
    vec3 lobes = max(-hit_lo, hit_hi);
    float lobe = max(-0.1875, min(max(max(lobes.r, lobes.g), lobes.b), 0.0)) * strength;
    gl_FragColor = vec4((lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0), 1.0) * alpha;
}
"#;

/// The middle of the pixel each point falls in.
const PIXEL: &str = r#"
uniform vec2 tex_size;
void main() {
    gl_FragColor = mapped(texture2D(tex, (floor(v_coords * tex_size) + 0.5) / tex_size)) * alpha;
}
"#;

/// AMD's scale, in stops: 0 is the sharpest. This is its own samples' value.
const SHARPNESS: f32 = 0.2;

/// The colours a surface is drawn in: how they change, and for which target.
#[derive(Clone, Copy, PartialEq)]
pub struct Paint {
    pub map: Mapping,
    pub target: Target,
}

impl Paint {
    fn uniforms(&self, px: Size<i32, Buffer>) -> Vec<Uniform<'static>> {
        let [colour, peak] = self.map.uniforms();
        vec![Uniform::new("tex_size", [px.w as f32, px.h as f32]), colour, peak]
    }
}

/// The first pass's picture, and what it was made from.
struct Upsampled {
    of: Id,
    commit: CommitCounter,
    size: Size<i32, Physical>,
    paint: Paint,
    texture: GlesTexture,
}

#[derive(Clone)]
pub struct Programs {
    easu: GlesTexProgram,
    rcas: GlesTexProgram,
    pixel: GlesTexProgram,
    last: Rc<RefCell<Option<Upsampled>>>,
    /// The black around a game of another shape
    pub around: Id,
}

impl Programs {
    pub fn compile(r: &mut GlesRenderer) -> Result<Programs, GlesError> {
        let size = UniformName::new("tex_size", UniformType::_2f);
        let header = crate::blur::HEADER;
        let colours = crate::colour::GLSL;
        let [colour, peak] = crate::colour::uniform_names();
        let all = [size.clone(), colour, peak];
        Ok(Programs {
            easu: r.compile_custom_texture_shader(format!("{header}{colours}{EASU}"), &all)?,
            rcas: r.compile_custom_texture_shader(format!("{header}{RCAS}"), &[size, UniformName::new("strength", UniformType::_1f)])?,
            pixel: r.compile_custom_texture_shader(format!("{header}{colours}{PIXEL}"), &all)?,
            last: Default::default(),
            around: Id::new(),
        })
    }

    /// Nothing is upscaled with FSR now: give the memory back.
    pub fn forget(&self) {
        self.last.borrow_mut().take();
    }

    /// The first pass over `e`, whose buffer is `px`: done again when it has drawn.
    fn upsample(&self, r: &mut GlesRenderer, e: &WaylandSurfaceRenderElement<GlesRenderer>, px: Size<i32, Buffer>, size: Size<i32, Physical>, paint: Paint) -> Result<GlesTexture, GlesError> {
        let mut last = self.last.borrow_mut();
        let texture = match last.take() {
            Some(u) if u.size == size && u.paint == paint && u.of == *e.id() && u.commit == e.current_commit() => {
                let t = u.texture.clone();
                *last = Some(u);
                return Ok(t);
            }
            Some(u) if u.size == size && u.paint.target == paint.target => Some(u.texture),
            _ => None,
        };
        let mut texture = match texture {
            Some(t) => t,
            // Eight bits show as bands in an HDR sky.
            None => Offscreen::<GlesTexture>::create_buffer(r, if paint.target == Target::Hdr { Fourcc::Abgr2101010 } else { Fourcc::Abgr8888 }, Size::<i32, Buffer>::from((size.w, size.h)))?,
        };
        {
            let full = Rectangle::from_size(size);
            let mut fb = r.bind(&mut texture)?;
            let mut f = r.render(&mut fb, size, Transform::Normal)?;
            f.clear(Color32F::BLACK, &[full])?;
            f.override_default_tex_program(self.easu.clone(), paint.uniforms(px));
            let drawn = RenderElement::<GlesRenderer>::draw(e, &mut f, e.src(), full, &[full], &[]);
            f.clear_tex_program_override();
            drawn?;
            // The same GL context draws it next: no fence needed.
            let _ = f.finish()?;
        }
        *last = Some(Upsampled { of: e.id().clone(), commit: e.current_commit(), size, paint, texture: texture.clone() });
        Ok(texture)
    }
}

// --------------------------------------------------------------- elements

enum How {
    Plain,
    /// The GPU's own filter, in other colours
    Colours(GlesTexProgram, Mapping),
    Pixel(GlesTexProgram, Vec<Uniform<'static>>),
    Sharp(GlesTexProgram, GlesTexture),
}

/// A surface drawn at another size than its own.
pub struct Scaled {
    inner: WaylandSurfaceRenderElement<GlesRenderer>,
    to: Rectangle<i32, Physical>,
    how: How,
}

impl Scaled {
    /// `px`: the buffer's size, for the game's own picture; its menus and
    /// the like are only stretched.
    pub fn new(
        r: &mut GlesRenderer,
        p: &Programs,
        inner: WaylandSurfaceRenderElement<GlesRenderer>,
        to: Rectangle<i32, Physical>,
        filter: Filter,
        px: Option<Size<i32, Buffer>>,
        paint: Paint,
        copy: GlesTexProgram,
    ) -> Scaled {
        let bigger = px.filter(|px| to.size.w > px.w || to.size.h > px.h);
        let how = match (filter, bigger) {
            (Filter::Pixel, Some(px)) => How::Pixel(p.pixel.clone(), paint.uniforms(px)),
            (Filter::Sharp, Some(px)) => match p.upsample(r, &inner, px, to.size, paint) {
                Ok(t) => How::Sharp(p.rcas.clone(), t),
                Err(e) => {
                    tracing::warn!("fsr: {e}");
                    How::Plain
                }
            },
            _ if paint.map != Mapping::NONE => How::Colours(copy, paint.map),
            _ => How::Plain,
        };
        Scaled { inner, to, how }
    }

    fn factor(&self, scale: Scale<f64>) -> (f64, f64) {
        let s = self.inner.geometry(scale).size;
        (self.to.size.w as f64 / s.w.max(1) as f64, self.to.size.h as f64 / s.h.max(1) as f64)
    }
}

/// `r` made larger by `f`: every pixel it may touch, and `more` around it, within `size`.
fn outward(r: Rectangle<i32, Physical>, f: (f64, f64), more: i32, size: Size<i32, Physical>) -> Option<Rectangle<i32, Physical>> {
    let (x0, y0) = ((r.loc.x as f64 * f.0).floor() as i32 - more, (r.loc.y as f64 * f.1).floor() as i32 - more);
    let x1 = ((r.loc.x + r.size.w) as f64 * f.0).ceil() as i32 + more;
    let y1 = ((r.loc.y + r.size.h) as f64 * f.1).ceil() as i32 + more;
    Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into()).intersection(Rectangle::from_size(size))
}

impl Element for Scaled {
    fn id(&self) -> &Id {
        self.inner.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }
    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.to
    }
    fn transform(&self) -> Transform {
        self.inner.transform()
    }
    fn damage_since(&self, scale: Scale<f64>, commit: Option<CommitCounter>) -> DamageSet<i32, Physical> {
        let f = self.factor(scale);
        // A changed pixel reaches as far as the filters look.
        let more = match self.how {
            How::Plain | How::Colours(..) | How::Pixel(..) => f.0.max(f.1).ceil() as i32,
            How::Sharp(..) => (f.0.max(f.1) * 2.0).ceil() as i32 + 1,
        };
        self.inner.damage_since(scale, commit).into_iter().filter_map(|r| outward(r, f, more, self.to.size)).collect()
    }
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let whole = Rectangle::from_size(self.inner.geometry(scale).size);
        // A game's picture is all of it or not worth the arithmetic.
        if self.inner.opaque_regions(scale).iter().any(|r| r.contains_rect(whole)) {
            OpaqueRegions::from_slice(&[Rectangle::from_size(self.to.size)])
        } else {
            OpaqueRegions::default()
        }
    }
    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }
    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for Scaled {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        match &self.how {
            How::Plain => RenderElement::<GlesRenderer>::draw(&self.inner, frame, src, dst, damage, opaque_regions),
            How::Colours(program, map) => {
                frame.override_default_tex_program(program.clone(), map.uniforms().to_vec());
                let r = RenderElement::<GlesRenderer>::draw(&self.inner, frame, src, dst, damage, opaque_regions);
                frame.clear_tex_program_override();
                r
            }
            How::Pixel(program, uniforms) => {
                frame.override_default_tex_program(program.clone(), uniforms.clone());
                let r = RenderElement::<GlesRenderer>::draw(&self.inner, frame, src, dst, damage, opaque_regions);
                frame.clear_tex_program_override();
                r
            }
            How::Sharp(program, texture) => {
                let s = self.to.size;
                frame.render_texture_from_to(
                    texture,
                    Rectangle::from_size((s.w as f64, s.h as f64).into()),
                    dst,
                    damage,
                    opaque_regions,
                    Transform::Normal,
                    1.0,
                    Some(program),
                    &[Uniform::new("tex_size", [s.w as f32, s.h as f32]), Uniform::new("strength", (-SHARPNESS).exp2())],
                )
            }
        }
    }

    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        match self.how {
            // The screen's own scaler may do it.
            How::Plain => self.inner.underlying_storage(renderer),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(s: (i32, i32), w: (i32, i32), f: Filter) -> Option<View> {
        View::new(s.into(), w.into(), f)
    }
    fn placed(s: (i32, i32), w: (i32, i32), f: Filter, scale: f64) -> (i32, i32, i32, i32) {
        let px = |v: i32| (v as f64 * scale).round() as i32;
        let r = view(s, w, f).unwrap().place(Rectangle::from_size((px(w.0), px(w.1)).into()), scale);
        (r.loc.x, r.loc.y, r.size.w, r.size.h)
    }

    #[test]
    fn fills_the_screen_and_keeps_the_shape() {
        assert_eq!(view((1280, 800), (1280, 800), Filter::Smooth), None);
        assert_eq!(view((1280, 800), (1920, 1080), Filter::Smooth), None, "never smaller");
        assert_eq!(placed((1280, 800), (960, 600), Filter::Sharp, 1.0), (0, 0, 1280, 800));
        assert_eq!(placed((1280, 800), (640, 480), Filter::Smooth, 1.0), (107, 0, 1066, 800));
        // As wide as the screen but not as tall: the middle.
        assert_eq!(placed((1280, 800), (1280, 720), Filter::Smooth, 1.0), (0, 40, 1280, 720));
        // 1080p at 150%, asked for 720 lines: rounding leaves no line at the edge.
        let w = window_size((1280, 720).into(), 1.5, 720).unwrap();
        assert_eq!((w.w, w.h), (853, 480));
        let r = placed((1280, 720), (853, 480), Filter::Smooth, 1.5);
        assert_eq!((r.0, r.1, r.2, r.3), (0, 0, 1920, 1080));
    }

    #[test]
    fn whole_pixels() {
        assert_eq!(placed((1280, 800), (320, 240), Filter::Pixel, 1.0), (160, 40, 960, 720));
        assert_eq!(placed((1920, 1080), (960, 540), Filter::Pixel, 1.0), (0, 0, 1920, 1080));
        // Not enough room for two: as it is, in the middle.
        assert_eq!(placed((1280, 800), (960, 600), Filter::Pixel, 1.0), (160, 100, 960, 600));
    }

    #[test]
    fn the_pointer_goes_where_the_picture_is() {
        let v = view((1280, 800), (640, 480), Filter::Smooth).unwrap();
        let p = v.to_window((640.0, 400.0).into());
        assert!((p.x - 320.0).abs() < 1e-9 && (p.y - 240.0).abs() < 1e-9);
        let back = v.from_window(v.to_window((200.0, 33.0).into()));
        assert!((back.x - 200.0).abs() < 1e-9 && (back.y - 33.0).abs() < 1e-9);
        assert!(v.to_window((50.0, 400.0).into()).x < 0.0, "the black beside it");
    }

    #[test]
    fn sizes_a_game_may_draw_at() {
        assert_eq!(window_size((1280, 800).into(), 1.0, 0), None);
        assert_eq!(window_size((1280, 800).into(), 1.0, 800), None);
        assert_eq!(window_size((1280, 800).into(), 1.0, 1080), None);
        assert_eq!(window_size((1280, 800).into(), 1.0, 600).map(|s| (s.w, s.h)), Some((960, 600)));
    }

    #[test]
    fn damage_covers_what_a_pixel_reaches() {
        let r = outward(Rectangle::new((10, 10).into(), (1, 1).into()), (1.5, 1.5), 4, (1920, 1080).into()).unwrap();
        assert_eq!((r.loc.x, r.loc.y, r.size.w, r.size.h), (11, 11, 10, 10));
        let r = outward(Rectangle::from_size((1280, 720).into()), (1.5, 1.5), 4, (1920, 1080).into()).unwrap();
        assert_eq!((r.loc.x, r.loc.y, r.size.w, r.size.h), (0, 0, 1920, 1080), "not beyond the edge");
    }
}
