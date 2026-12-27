//! Window decorations: a light title bar with the window lights on the left
//! (close in red, minimise in amber, full screen in green, 12 px, at the
//! same place as in Kalpa's own apps) and the title centred, rounded corners
//! and a soft shadow (ADR-0035). Drawn with GLES shaders; the title text is
//! rasterised with Geist (Inter if Geist is missing) into a texture.

use crate::{grabs::ResizeEdge, state::Kalpa};
use ab_glyph::{Font, FontVec, PxScale, ScaleFont, VariableFont};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::memory::MemoryRenderBuffer,
            gles::{GlesPixelProgram, GlesRenderer, GlesTexProgram, UniformName, UniformType},
        },
    },
    desktop::Window,
    reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
    utils::{Logical, Point, Rectangle, Size, Transform},
};

pub const TITLEBAR: i32 = 32;
pub const RADIUS: f32 = 12.0;
/// How far outside the frame the resize handles reach.
pub const GRAB_BORDER: i32 = 6;
// The lights: 12 px across, 20 px apart, the first centred 24 px in, as
// WindowControls in shell/ui/common.slint.
const BTN_R: f64 = 6.0;
const BTN_PITCH: f64 = 20.0;
const BTN_PAD: f64 = 18.0;

/// Do we draw this window's title bar and frame? Wayland windows that asked
/// for server-side decorations; X11 windows that don't draw their own (and
/// aren't menus or tooltips). Not in full screen: see [`peeking`].
pub fn is_ssd(w: &Window) -> bool {
    !crate::state::is_fullscreen(w) && wants_ssd(w)
}

/// Does this window take our title bar, full screen or not?
pub fn wants_ssd(w: &Window) -> bool {
    if let Some(x) = w.x11_surface() {
        return !x.is_override_redirect() && !x.is_decorated();
    }
    w.toplevel()
        .map(|t| t.current_state().decoration_mode == Some(DecorationMode::ServerSide))
        .unwrap_or(false)
}

pub fn titlebar_height(w: &Window) -> i32 {
    if is_ssd(w) {
        TITLEBAR
    } else {
        0
    }
}

/// A full-screen window with our title bar hides it; pointing at the top
/// edge of the screen brings it down over the window, as on a Mac. Not to
/// be called inside `win_data`.
pub fn peeking(w: &Window) -> bool {
    crate::state::is_fullscreen(w) && wants_ssd(w) && crate::state::win_data(w, |d| d.peek.is_some())
}

/// How far the buttons reach from the title bar's left edge, with a gap.
pub const BUTTONS_W: i32 = (BTN_PAD + 2.0 * BTN_PITCH + 2.0 * BTN_R + BTN_PAD) as i32;

/// Centre x of title-bar button `i` (1 minimize, 2 full screen, 3 close),
/// measured from the title bar's left edge. They sit on the left, close
/// first, then minimize, then full screen.
pub fn button_x(i: u8) -> f64 {
    let slot = match i {
        3 => 0.0,
        1 => 1.0,
        _ => 2.0,
    };
    BTN_PAD + BTN_R + slot * BTN_PITCH
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hit {
    Titlebar,
    Button(u8),
    Edge(ResizeEdge),
}

/// Is `pos` on `w`'s title bar, one of its buttons, or a resize edge?
pub fn frame_hit(state: &Kalpa, w: &Window, pos: Point<f64, Logical>) -> Option<Hit> {
    if crate::win::is_override_redirect(w) {
        return None;
    }
    let loc = state.space.element_location(w)?;
    let size = w.geometry().size;
    let peek = peeking(w);
    let tb = if peek { TITLEBAR } else { titlebar_height(w) };
    // The peeking bar lies over the top of the full-screen window.
    let top = if peek { 0 } else { tb };
    let frame = Rectangle::<i32, Logical>::new((loc.x, loc.y - top).into(), (size.w, size.h + top).into()).to_f64();
    if tb > 0 {
        let bar = Rectangle::<f64, Logical>::new(frame.loc, (frame.size.w, tb as f64).into());
        if bar.contains(pos) {
            let local = pos - bar.loc;
            for i in 1..=3u8 {
                let dx = local.x - button_x(i);
                let dy = local.y - tb as f64 / 2.0;
                if dx * dx + dy * dy <= (BTN_R + 4.0) * (BTN_R + 4.0) {
                    return Some(Hit::Button(i));
                }
            }
            if local.y < 4.0 && !peek && state_allows_resize(w) {
                return Some(Hit::Edge(edges_at(frame, pos)));
            }
            return Some(Hit::Titlebar);
        }
    }
    if crate::state::is_fullscreen(w) || !state_allows_resize(w) {
        return None;
    }
    let b = GRAB_BORDER as f64;
    let outer = Rectangle::<f64, Logical>::new(frame.loc - Point::from((b, b)), (frame.size.w + 2.0 * b, frame.size.h + 2.0 * b).into());
    if outer.contains(pos) && !frame.contains(pos) {
        return Some(Hit::Edge(edges_at(frame, pos)));
    }
    None
}

fn state_allows_resize(w: &Window) -> bool {
    crate::state::win_data(w, |d| d.restore.is_none())
}

fn edges_at(frame: Rectangle<f64, Logical>, pos: Point<f64, Logical>) -> ResizeEdge {
    let corner = 18.0;
    let mut e = ResizeEdge::empty();
    if pos.x < frame.loc.x + corner {
        e |= ResizeEdge::LEFT;
    } else if pos.x > frame.loc.x + frame.size.w - corner {
        e |= ResizeEdge::RIGHT;
    }
    if pos.y < frame.loc.y + corner {
        e |= ResizeEdge::TOP;
    } else if pos.y > frame.loc.y + frame.size.h - corner {
        e |= ResizeEdge::BOTTOM;
    }
    if e.is_empty() {
        e = ResizeEdge::BOTTOM_RIGHT;
    }
    e
}

// ---------------------------------------------------------------- shaders

const SD_ROUND_RECT: &str = r#"
float sdRoundRect(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
"#;

const PRECISION: &str = r#"
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
"#;

/// Soft shadow plus a hairline edge around a rounded rectangle. `rect` is the
/// window frame inside the element, in physical pixels.
const SHADOW_FRAG: &str = r#"
uniform vec2 size;
uniform float alpha;
varying vec2 v_coords;
uniform vec4 rect;
uniform float radius;
uniform float sigma;
uniform float strength;
uniform float scale;
uniform float fade;
void main() {
    // Smithay sets `size` to the element's logical size; work in physical pixels.
    vec2 p = v_coords * size * scale;
    vec2 c = rect.xy + rect.zw * 0.5;
    float inside = sdRoundRect(p - c, rect.zw * 0.5, radius);
    if (inside < -1.0) {
        discard;
    }
    float d = sdRoundRect(p - c - vec2(0.0, sigma * 0.35), rect.zw * 0.5, radius);
    float a = strength * (1.0 - smoothstep(-sigma * 0.5, sigma, d));
    // A close, darker contact shadow so the edge reads on a light wallpaper.
    a += 0.10 * (1.0 - smoothstep(0.0, 3.0 * scale, inside));
    // Hairline: rgba(28,27,25,0.10), one pixel just outside the frame.
    float line = (1.0 - smoothstep(0.0, scale, inside)) * clamp(inside + 1.0, 0.0, 1.0);
    a = max(a, 0.10 * line);
    a *= clamp(inside + 1.0, 0.0, 1.0);
    gl_FragColor = vec4(0.110, 0.106, 0.098, 1.0) * a * alpha * fade;
}
"#;

/// The title bar: base colour with rounded top corners, a bottom hairline,
/// and the three lights on the left: close (red), minimise (amber) and full
/// screen (green), grey in a window in the background. Their marks (a
/// cross, a minus and two corner wedges) show while the pointer is on any of
/// them, as on a Mac.
const TITLEBAR_FRAG: &str = r#"
uniform vec2 size;
uniform float alpha;
varying vec2 v_coords;
uniform float radius;
uniform float scale;
uniform float hover;
uniform float active;
uniform float fade;
float sdSeg(vec2 p, vec2 a, vec2 b) {
    vec2 pa = p - a;
    vec2 ba = b - a;
    float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}
vec4 over(vec4 top, vec4 bottom) {
    return top + bottom * (1.0 - top.a);
}
void main() {
    // Smithay sets `size` to the element's logical size; work in physical pixels.
    vec2 size_px = size * scale;
    vec2 p = v_coords * size_px;
    vec2 half_size = vec2(size_px.x * 0.5, (size_px.y + radius) * 0.5);
    float d = sdRoundRect(p - half_size, half_size, radius);
    float bg_a = clamp(0.5 - d, 0.0, 1.0);
    // #F2F2F1 in the background, #F7F7F6 in front.
    vec3 bg = mix(vec3(0.949, 0.949, 0.945), vec3(0.969, 0.969, 0.965), active);
    vec4 col = vec4(bg, 1.0) * bg_a;
    float hl = step(size_px.y - scale, p.y);
    col = over(vec4(0.114, 0.114, 0.122, 1.0) * 0.08 * hl * bg_a, col);
    float r = 6.0 * scale;
    float cy = size_px.y * 0.5;
    bool marks = hover > 0.5;
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        // Close first, then minimise, then full screen: see button_x.
        float slot = (i == 2) ? 0.0 : fi + 1.0;
        float cx = (18.0 + 6.0 + slot * 20.0) * scale;
        vec2 q = p - vec2(cx, cy);
        float dist = length(q) - r;
        float a = clamp(0.5 - dist, 0.0, 1.0);
        // #F45F58, #F7BD3F, #33C25A; #D9D8D6 in a window in the background.
        vec3 fill = (i == 2) ? vec3(0.957, 0.373, 0.345) : (i == 0) ? vec3(0.969, 0.741, 0.247) : vec3(0.200, 0.761, 0.353);
        if (active < 0.5 && !marks) {
            fill = vec3(0.851, 0.847, 0.839);
        }
        col = over(vec4(fill, 1.0) * a, col);
        // A fine darker edge keeps each light crisp on the pale bar.
        float ring = clamp(0.5 - abs(dist + 0.5 * scale), 0.0, 1.0) * a;
        col = over(vec4(0.0, 0.0, 0.0, 1.0) * 0.14 * ring, col);
        if (marks) {
            float s = 2.4 * scale;
            float w = 0.55 * scale;
            float g;
            if (i == 0) {
                g = sdSeg(q, vec2(-s * 1.1, 0.0), vec2(s * 1.1, 0.0)) - w;
            } else if (i == 1) {
                // Two wedges in opposite corners, pointing out.
                float k = s * 1.05;
                float l = k * 1.35;
                vec2 u1 = q + vec2(k);
                vec2 u2 = vec2(k) - q;
                float t1 = max(max(-u1.x, -u1.y), (u1.x + u1.y - l) * 0.7071);
                float t2 = max(max(-u2.x, -u2.y), (u2.x + u2.y - l) * 0.7071);
                g = min(t1, t2);
            } else {
                g = min(sdSeg(q, vec2(-s, -s), vec2(s, s)), sdSeg(q, vec2(-s, s), vec2(s, -s))) - w;
            }
            float ga = clamp(0.5 - g, 0.0, 1.0) * a;
            col = over(vec4(0.0, 0.0, 0.0, 1.0) * 0.55 * ga, col);
        }
    }
    gl_FragColor = col * alpha * fade;
}
"#;

/// Texture shader that rounds a window's corners. Coordinates are logical,
/// relative to the surface; `geo` is the window geometry inside it.
const CLIP_FRAG: &str = r#"
//_DEFINES_
#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
varying vec2 v_coords;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif
uniform vec2 surf_size;
uniform vec4 geo;
uniform float radius;
uniform float scale;
uniform float top_round;
float sdRoundRect(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
void main() {
    vec4 color = mapped(texture2D(tex, v_coords));
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif
    vec2 p = v_coords * surf_size;
    float ext = (1.0 - top_round) * radius;
    vec2 half_size = geo.zw * 0.5 + vec2(0.0, ext * 0.5);
    vec2 c = geo.xy + geo.zw * 0.5 - vec2(0.0, ext * 0.5);
    float d = sdRoundRect(p - c, half_size, radius);
    color = color * clamp(0.5 - d * scale, 0.0, 1.0) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif
    gl_FragColor = color;
}
"#;

#[derive(Clone)]
pub struct Shaders {
    pub shadow: GlesPixelProgram,
    pub titlebar: GlesPixelProgram,
    pub clip: GlesTexProgram,
    pub blur: crate::blur::Programs,
    pub upscale: crate::upscale::Programs,
    pub colour: crate::colour::Programs,
}

impl Shaders {
    pub fn compile(r: &mut GlesRenderer) -> Result<Shaders, smithay::backend::renderer::gles::GlesError> {
        let shadow = r.compile_custom_pixel_shader(
            format!("{PRECISION}{SD_ROUND_RECT}{SHADOW_FRAG}"),
            &[
                UniformName::new("rect", UniformType::_4f),
                UniformName::new("radius", UniformType::_1f),
                UniformName::new("sigma", UniformType::_1f),
                UniformName::new("strength", UniformType::_1f),
                UniformName::new("scale", UniformType::_1f),
                UniformName::new("fade", UniformType::_1f),
            ],
        )?;
        let titlebar = r.compile_custom_pixel_shader(
            format!("{PRECISION}{SD_ROUND_RECT}{TITLEBAR_FRAG}"),
            &[
                UniformName::new("radius", UniformType::_1f),
                UniformName::new("scale", UniformType::_1f),
                UniformName::new("hover", UniformType::_1f),
                UniformName::new("active", UniformType::_1f),
                UniformName::new("fade", UniformType::_1f),
            ],
        )?;
        let [colour, peak] = crate::colour::uniform_names();
        let clip = r.compile_custom_texture_shader(
            CLIP_FRAG.replacen("void main", &format!("{}void main", crate::colour::GLSL), 1),
            &[
                colour,
                peak,
                UniformName::new("surf_size", UniformType::_2f),
                UniformName::new("geo", UniformType::_4f),
                UniformName::new("radius", UniformType::_1f),
                UniformName::new("scale", UniformType::_1f),
                UniformName::new("top_round", UniformType::_1f),
            ],
        )?;
        let blur = crate::blur::Programs::compile(r)?;
        let upscale = crate::upscale::Programs::compile(r)?;
        let colour = crate::colour::Programs::compile(r)?;
        Ok(Shaders { shadow, titlebar, clip, blur, upscale, colour })
    }
}

// ---------------------------------------------------------------- title text

pub struct Fonts {
    pub title: Option<FontVec>,
}

impl Fonts {
    pub fn load() -> Fonts {
        // Geist, the system's typeface (ADR-0035); Inter if it is missing.
        let mut found = None;
        let mut inter = None;
        let mut stack = vec![std::path::PathBuf::from("/usr/share/fonts")];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Some(n) = p.file_name().and_then(|n| n.to_str()) {
                    let font = !n.contains("Italic") && (n.ends_with(".ttf") || n.ends_with(".otf"));
                    if font && n.starts_with("Geist") && !n.starts_with("GeistMono") {
                        found = Some(p);
                    } else if font && n.starts_with("Inter") {
                        inter = Some(p);
                    }
                }
            }
        }
        let title = found.or(inter).and_then(|p| std::fs::read(&p).ok()).and_then(|d| FontVec::try_from_vec(d).ok()).map(|mut f| {
            f.set_variation(b"wght", 600.0);
            f
        });
        if title.is_none() {
            tracing::warn!("neither Geist nor Inter found under /usr/share/fonts: window titles are not drawn");
        }
        Fonts { title }
    }
}

pub struct TitleTexture {
    pub key: (String, u32, i32, bool),
    pub buffer: MemoryRenderBuffer,
    /// The buffer's size in pixels: the source rectangle to draw it from.
    /// (Smithay takes the source from `size` when none is given, which crops
    /// a buffer rasterised at more than scale 1.)
    pub px: Size<i32, Logical>,
    pub logical: Size<i32, Logical>,
}

/// Rasterise `text` at 13 px (logical) × `scale`, at most `max_w` logical
/// pixels wide (ellipsised), into a premultiplied ARGB buffer.
pub fn title_texture(fonts: &Fonts, text: &str, scale: f64, max_w: i32, active: bool) -> Option<TitleTexture> {
    let font = fonts.title.as_ref()?;
    let px = (13.0 * scale) as f32;
    let sf = font.as_scaled(PxScale::from(px));
    let max_px = (max_w as f64 * scale) as f32;
    let mut glyphs: Vec<(ab_glyph::GlyphId, f32)> = Vec::new();
    let mut x = 0.0f32;
    let mut prev = None;
    let ell = sf.glyph_id('…');
    let ell_w = sf.h_advance(ell);
    let chars: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
    for (i, c) in chars.iter().enumerate() {
        let id = sf.glyph_id(*c);
        if let Some(p) = prev {
            x += sf.kern(p, id);
        }
        let adv = sf.h_advance(id);
        let rest_fits = i + 1 == chars.len() && x + adv <= max_px;
        if x + adv + ell_w > max_px && !rest_fits {
            glyphs.push((ell, x));
            x += ell_w;
            break;
        }
        glyphs.push((id, x));
        x += adv;
        prev = Some(id);
    }
    if glyphs.is_empty() {
        return None;
    }
    let w = x.ceil() as usize + 2;
    let h = (sf.ascent() - sf.descent()).ceil() as usize + 2;
    let mut cov = vec![0f32; w * h];
    for (id, gx) in &glyphs {
        let g = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(*gx + 1.0, sf.ascent() + 1.0));
        if let Some(o) = font.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|ox, oy, c| {
                let xx = b.min.x as i32 + ox as i32;
                let yy = b.min.y as i32 + oy as i32;
                if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h {
                    let i = yy as usize * w + xx as usize;
                    cov[i] = (cov[i] + c).min(1.0);
                }
            });
        }
    }
    // #1D1D1F, dimmed for inactive windows.
    let (r, g, b) = (29.0f32, 29.0f32, 31.0f32);
    let op = if active { 0.86 } else { 0.45 };
    let mut px_data = vec![0u8; w * h * 4];
    for (i, c) in cov.iter().enumerate() {
        let a = c * op;
        px_data[i * 4] = (b * a) as u8;
        px_data[i * 4 + 1] = (g * a) as u8;
        px_data[i * 4 + 2] = (r * a) as u8;
        px_data[i * 4 + 3] = (255.0 * a) as u8;
    }
    let buffer = MemoryRenderBuffer::from_slice(&px_data, Fourcc::Argb8888, (w as i32, h as i32), 1, Transform::Normal, None);
    let logical = Size::from(((w as f64 / scale).ceil() as i32, (h as f64 / scale).ceil() as i32));
    Some(TitleTexture { key: (text.to_string(), (scale * 1000.0) as u32, max_w, active), buffer, px: Size::from((w as i32, h as i32)), logical })
}
