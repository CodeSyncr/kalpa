//! Glass: blur behind translucent surfaces (Kalpa Dawn's materials).
//!
//! A client marks part of its surface as glass with ext-background-effect-v1
//! (a blur region). Behind that part the compositor draws what is under the
//! surface, blurred with dual Kawase (four halvings, then back up to half
//! size) and a little more saturated (vibrancy), clipped to a rounded
//! rectangle. The client draws its own translucent tint on top.
//!
//! The protocol has no corner radius, so Kalpa Dawn's apply (`corner`): the
//! dock's follows its height, the other panels have their own, never more than
//! half the rectangle's width or height, and square where a corner touches the
//! edge of the screen (the menu bar).
//! A region made of thin strips therefore keeps its own shape.
//!
//! The blur is redone only when something under it changed: each glass area
//! remembers the ids, commit counters and places of the elements it saw. It
//! also keeps the area it blurred while the glass moves or grows inside it, so
//! the dock can widen under the pointer without a new blur for every frame.

use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    render::{OutElem, CLEAR},
    state::Kalpa,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{Element, Id, Kind, RenderElement, UnderlyingStorage},
            gles::{GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform, UniformName, UniformType},
            utils::{CommitCounter, OpaqueRegions},
            Bind, Color32F, Frame, Offscreen, Renderer, Texture,
        },
    },
    output::Output,
    reexports::{
        wayland_protocols::ext::background_effect::v1::server::{
            ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
            ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
        },
        wayland_server::{
            backend::{ClientId, ObjectId},
            protocol::wl_surface::WlSurface,
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, Weak,
        },
    },
    utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::compositor::{get_region_attributes, with_states, Cacheable, RectangleKind},
};

/// Halvings before the way back up.
const PASSES: usize = 4;
/// How far apart the Kawase taps are, in source pixels.
const OFFSET: f32 = 1.6;
/// Extra pixels of what is behind, around the glass, so its edges blur
/// with what is really next to them.
const PAD: i32 = 64;
/// Room added around an area once its glass moved or grew out of it, so the
/// next few pixels cost nothing.
const SLACK: i32 = 96;
/// Saturation behind the glass (1 = unchanged).
const VIBRANCY: f32 = 1.2;

// ---------------------------------------------------------------- protocol

/// The blur region a surface asked for, in surface coordinates
/// (double-buffered: applied on commit).
#[derive(Default, Clone)]
pub struct BlurRegion(pub Vec<Rectangle<i32, Logical>>);

impl Cacheable for BlurRegion {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        self.clone()
    }
    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        *into = self;
    }
}

/// Set while a surface has a background effect object.
struct HasEffect(AtomicBool);

pub fn init(dh: &DisplayHandle) {
    dh.create_global::<Kalpa, ExtBackgroundEffectManagerV1, ()>(1, ());
}

fn set_pending(surface: &WlSurface, rects: Vec<Rectangle<i32, Logical>>) {
    with_states(surface, |s| s.cached_state.get::<BlurRegion>().pending().0 = rects);
}

fn forget(surface: &Weak<WlSurface>) {
    if let Ok(s) = surface.upgrade() {
        set_pending(&s, Vec::new());
        with_states(&s, |st| {
            if let Some(h) = st.data_map.get::<HasEffect>() {
                h.0.store(false, Ordering::Relaxed);
            }
        });
    }
}

impl GlobalDispatch<ExtBackgroundEffectManagerV1, ()> for Kalpa {
    fn bind(
        _state: &mut Kalpa,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ExtBackgroundEffectManagerV1>,
        _data: &(),
        init: &mut DataInit<'_, Kalpa>,
    ) {
        let m = init.init(resource, ());
        m.capabilities(ext_background_effect_manager_v1::Capability::Blur);
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for Kalpa {
    fn request(
        _state: &mut Kalpa,
        _client: &Client,
        resource: &ExtBackgroundEffectManagerV1,
        request: ext_background_effect_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        init: &mut DataInit<'_, Kalpa>,
    ) {
        if let ext_background_effect_manager_v1::Request::GetBackgroundEffect { id, surface } = request {
            let existed = with_states(&surface, |s| {
                s.data_map.insert_if_missing_threadsafe(|| HasEffect(AtomicBool::new(false)));
                s.data_map.get::<HasEffect>().is_some_and(|h| h.0.swap(true, Ordering::Relaxed))
            });
            if existed {
                resource.post_error(
                    ext_background_effect_manager_v1::Error::BackgroundEffectExists,
                    "the surface already has a background effect object",
                );
                return;
            }
            init.init(id, surface.downgrade());
        }
    }
}

impl Dispatch<ExtBackgroundEffectSurfaceV1, Weak<WlSurface>> for Kalpa {
    fn request(
        _state: &mut Kalpa,
        _client: &Client,
        resource: &ExtBackgroundEffectSurfaceV1,
        request: ext_background_effect_surface_v1::Request,
        surface: &Weak<WlSurface>,
        _dh: &DisplayHandle,
        _init: &mut DataInit<'_, Kalpa>,
    ) {
        match request {
            ext_background_effect_surface_v1::Request::SetBlurRegion { region } => {
                let Ok(s) = surface.upgrade() else {
                    resource.post_error(ext_background_effect_surface_v1::Error::SurfaceDestroyed, "the surface is gone");
                    return;
                };
                let rects = region
                    .map(|r| {
                        get_region_attributes(&r)
                            .rects
                            .into_iter()
                            .filter(|(k, r)| matches!(k, RectangleKind::Add) && r.size.w > 0 && r.size.h > 0)
                            .map(|(_, r)| r)
                            // Each rectangle costs a set of textures.
                            .take(8)
                            .collect()
                    })
                    .unwrap_or_default();
                set_pending(&s, rects);
            }
            ext_background_effect_surface_v1::Request::Destroy => forget(surface),
            _ => {}
        }
    }

    fn destroyed(_state: &mut Kalpa, _client: ClientId, _resource: &ExtBackgroundEffectSurfaceV1, surface: &Weak<WlSurface>) {
        forget(surface);
    }
}

// ---------------------------------------------------------------- shaders

pub const HEADER: &str = r#"//_DEFINES_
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
"#;

/// Dual Kawase, going down: the centre and four diagonal taps.
const DOWN: &str = r#"
uniform vec2 halfpixel;
uniform float offset;
void main() {
    vec2 o = halfpixel * offset;
    vec4 sum = texture2D(tex, v_coords) * 4.0;
    sum += texture2D(tex, v_coords - o);
    sum += texture2D(tex, v_coords + o);
    sum += texture2D(tex, v_coords + vec2(o.x, -o.y));
    sum += texture2D(tex, v_coords - vec2(o.x, -o.y));
    gl_FragColor = sum / 8.0 * alpha;
}
"#;

/// Dual Kawase, going up: eight taps on a diamond.
const UP: &str = r#"
uniform vec2 halfpixel;
uniform float offset;
void main() {
    vec2 o = halfpixel * offset;
    vec4 sum = texture2D(tex, v_coords + vec2(-o.x * 2.0, 0.0));
    sum += texture2D(tex, v_coords + vec2(-o.x, o.y)) * 2.0;
    sum += texture2D(tex, v_coords + vec2(0.0, o.y * 2.0));
    sum += texture2D(tex, v_coords + vec2(o.x, o.y)) * 2.0;
    sum += texture2D(tex, v_coords + vec2(o.x * 2.0, 0.0));
    sum += texture2D(tex, v_coords + vec2(o.x, -o.y)) * 2.0;
    sum += texture2D(tex, v_coords + vec2(0.0, -o.y * 2.0));
    sum += texture2D(tex, v_coords + vec2(-o.x, -o.y)) * 2.0;
    gl_FragColor = sum / 12.0 * alpha;
}
"#;

/// The blurred picture, a little more saturated, clipped to a rounded
/// rectangle with a radius per corner.
const GLASS: &str = r#"
uniform vec4 uv_rect;
uniform vec2 size;
uniform vec4 radius;
uniform float vibrancy;
float sdRoundRect(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
void main() {
    vec4 color = vec4(texture2D(tex, v_coords).rgb, 1.0);
    float l = dot(color.rgb, vec3(0.2126, 0.7152, 0.0722));
    color.rgb = clamp(mix(vec3(l), color.rgb, vibrancy), 0.0, 1.0);
    vec2 p = (v_coords - uv_rect.xy) / uv_rect.zw * size - size * 0.5;
    float r = p.x < 0.0 ? (p.y < 0.0 ? radius.x : radius.w) : (p.y < 0.0 ? radius.y : radius.z);
    float d = sdRoundRect(p, size * 0.5, r);
    gl_FragColor = color * clamp(0.5 - d, 0.0, 1.0) * alpha;
}
"#;

#[derive(Clone)]
pub struct Programs {
    down: GlesTexProgram,
    up: GlesTexProgram,
    glass: GlesTexProgram,
    /// Each glass rectangle's textures, by output, surface and rectangle.
    cache: std::rc::Rc<std::cell::RefCell<HashMap<Key, Area>>>,
}

impl Programs {
    pub fn compile(r: &mut GlesRenderer) -> Result<Programs, GlesError> {
        let taps = [UniformName::new("halfpixel", UniformType::_2f), UniformName::new("offset", UniformType::_1f)];
        Ok(Programs {
            down: r.compile_custom_texture_shader(format!("{HEADER}{DOWN}"), &taps)?,
            up: r.compile_custom_texture_shader(format!("{HEADER}{UP}"), &taps)?,
            glass: r.compile_custom_texture_shader(
                format!("{HEADER}{GLASS}"),
                &[
                    UniformName::new("uv_rect", UniformType::_4f),
                    UniformName::new("size", UniformType::_2f),
                    UniformName::new("radius", UniformType::_4f),
                    UniformName::new("vibrancy", UniformType::_1f),
                ],
            )?,
            cache: Default::default(),
        })
    }
}

// ---------------------------------------------------------------- rendering

/// One rectangle of glass on an output, found while listing its elements.
pub struct Spot {
    /// Where in the element list the glass goes: right behind its surface.
    index: usize,
    surface: ObjectId,
    n: usize,
    /// On the output, in pixels.
    rect: Rectangle<i32, Physical>,
    /// Corner radius in pixels.
    radius: f64,
}

/// The corners of a panel's glass, the same as the shell draws them: a
/// different radius shows as a second edge at each end. The dock's comes from
/// its height as in shell/ui/main.slint: tiles of 1 with a pad of 0.15 above
/// and below, and a corner of 0.225 plus the pad.
fn corner(namespace: &str, height: i32) -> f64 {
    match namespace {
        "kalpa-dock" => {
            let tile = ((height - 1) as f64 / 1.3).round();
            (tile * 0.225 + (tile * 0.15).round()).round()
        }
        "kalpa-control" => 18.0,
        "kalpa-launcher" => 20.0,
        _ => 22.0,
    }
}

/// The glass rectangles of a layer surface at `geo` (logical, on the output),
/// kept inside it. `index` is the element list's length right after the
/// surface's elements.
pub fn layer_spots(
    surface: &WlSurface,
    namespace: &str,
    geo: Rectangle<i32, Logical>,
    scale: f64,
    index: usize,
    spots: &mut Vec<Spot>,
) {
    let rects = with_states(surface, |s| s.cached_state.get::<BlurRegion>().current().0.clone());
    if rects.is_empty() {
        return;
    }
    for (n, r) in rects.into_iter().enumerate() {
        let radius = corner(namespace, r.size.h);
        let Some(r) = Rectangle::<i32, Logical>::new(geo.loc + r.loc, r.size).intersection(geo) else { continue };
        let r = r.to_f64().to_physical(scale);
        let x0 = r.loc.x.floor() as i32;
        let y0 = r.loc.y.floor() as i32;
        let x1 = (r.loc.x + r.size.w).ceil() as i32;
        let y1 = (r.loc.y + r.size.h).ceil() as i32;
        spots.push(Spot {
            index,
            surface: surface.id(),
            n,
            rect: Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into()),
            radius: radius * scale,
        });
    }
}

type Key = (String, ObjectId, usize);

/// One glass rectangle's textures and what it last blurred.
struct Area {
    id: Id,
    commit: CommitCounter,
    size: Size<i32, Physical>,
    capture: GlesTexture,
    down: Vec<GlesTexture>,
    up: Vec<GlesTexture>,
    seen: Vec<(Id, CommitCounter, Rectangle<i32, Physical>)>,
    at: Rectangle<i32, Physical>,
}

/// The part of the screen to blur for glass that needs `need`: the last one
/// while it still covers that and isn't far too big, or else a new one. Glass
/// that never moves gets exactly what it needs.
fn area_for(last: Option<Rectangle<i32, Physical>>, need: Rectangle<i32, Physical>, screen: Rectangle<i32, Physical>) -> Rectangle<i32, Physical> {
    let pixels = |r: Rectangle<i32, Physical>| r.size.w as i64 * r.size.h as i64;
    let Some(last) = last else { return need };
    let fits = |r: Rectangle<i32, Physical>| pixels(r) <= 3 * pixels(need);
    if last.contains_rect(need) && screen.contains_rect(last) && fits(last) {
        return last;
    }
    if !last.overlaps(need) {
        return need;
    }
    // Only the sides it went past get more room.
    let (l, n) = (last, need);
    let less = |last: i32, need: i32| if need < last { need - SLACK } else { last };
    let more = |last: i32, need: i32| if need > last { need + SLACK } else { last };
    let x0 = less(l.loc.x, n.loc.x);
    let y0 = less(l.loc.y, n.loc.y);
    let x1 = more(l.loc.x + l.size.w, n.loc.x + n.size.w);
    let y1 = more(l.loc.y + l.size.h, n.loc.y + n.size.h);
    let grown = Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into());
    match grown.intersection(screen) {
        Some(g) if fits(g) => g,
        _ => need,
    }
}

fn texture(r: &mut GlesRenderer, s: Size<i32, Physical>) -> Result<GlesTexture, GlesError> {
    Offscreen::<GlesTexture>::create_buffer(r, Fourcc::Abgr8888, Size::<i32, Buffer>::from((s.w.max(1), s.h.max(1))))
}

impl Area {
    fn new(r: &mut GlesRenderer, size: Size<i32, Physical>) -> Result<Area, GlesError> {
        let half = |k: usize| Size::<i32, Physical>::from(((size.w >> k).max(1), (size.h >> k).max(1)));
        Ok(Area {
            id: Id::new(),
            commit: CommitCounter::default(),
            size,
            capture: texture(r, size)?,
            down: (1..=PASSES).map(|k| texture(r, half(k))).collect::<Result<_, _>>()?,
            // Back up to half size; the last draw stretches it the rest of the way.
            up: (1..PASSES).rev().map(|k| texture(r, half(k))).collect::<Result<_, _>>()?,
            seen: Vec::new(),
            at: Rectangle::default(),
        })
    }

    /// Draw `behind` (front to back) over `at`, then blur it.
    fn blur(&mut self, r: &mut GlesRenderer, p: &Programs, behind: &[OutElem], at: Rectangle<i32, Physical>, scale: f64) -> Result<(), GlesError> {
        {
            let mut fb = r.bind(&mut self.capture)?;
            let mut f = r.render(&mut fb, at.size, Transform::Normal)?;
            let full = Rectangle::from_size(at.size);
            f.clear(Color32F::from(CLEAR), &[full])?;
            for e in behind.iter().rev() {
                let g = e.geometry(Scale::from(scale));
                let Some(vis) = g.intersection(at) else { continue };
                let dst = Rectangle::new(g.loc - at.loc, g.size);
                let damage = [Rectangle::new(vis.loc - g.loc, vis.size)];
                RenderElement::<GlesRenderer>::draw(e, &mut f, e.src(), dst, &damage, &[])?;
            }
            // Same GL context as the passes and the frame: no fence needed.
            let _ = f.finish()?;
        }
        let mut src = self.capture.clone();
        for t in self.down.iter_mut() {
            pass(r, &p.down, &src, t)?;
            src = t.clone();
        }
        for t in self.up.iter_mut() {
            pass(r, &p.up, &src, t)?;
            src = t.clone();
        }
        Ok(())
    }

    /// The blurred texture: the last one up (half size).
    fn result(&self) -> &GlesTexture {
        self.up.last().unwrap_or(&self.capture)
    }
}

fn pass(r: &mut GlesRenderer, program: &GlesTexProgram, src: &GlesTexture, dst: &mut GlesTexture) -> Result<(), GlesError> {
    let ss = src.size();
    let ds = dst.size();
    let size = Size::<i32, Physical>::from((ds.w, ds.h));
    let full = Rectangle::from_size(size);
    let mut fb = r.bind(dst)?;
    let mut f = r.render(&mut fb, size, Transform::Normal)?;
    f.clear(Color32F::TRANSPARENT, &[full])?;
    f.render_texture_from_to(
        src,
        Rectangle::from_size((ss.w as f64, ss.h as f64).into()),
        full,
        &[full],
        &[],
        Transform::Normal,
        1.0,
        Some(program),
        &[
            Uniform::new("halfpixel", [0.5 / ss.w as f32, 0.5 / ss.h as f32]),
            Uniform::new("offset", OFFSET),
        ],
    )?;
    let _ = f.finish()?;
    Ok(())
}

/// Put glass behind every spot in `elems` (front to back), blurring what is
/// behind each one again where that changed.
pub fn insert(r: &mut GlesRenderer, p: &Programs, output: &Output, scale: f64, elems: &mut Vec<OutElem>, mut spots: Vec<Spot>) {
    let name = output.name();
    let mut cache = p.cache.borrow_mut();
    let mut used = HashSet::new();
    let screen = output
        .current_mode()
        .map(|m| Rectangle::<i32, Physical>::from_size(output.current_transform().transform_size(m.size)))
        .unwrap_or_default();
    // Back to front, so a glass further back is already in place for one in front.
    spots.sort_by_key(|s| std::cmp::Reverse(s.index));
    for spot in spots {
        let Some(rect) = spot.rect.intersection(screen) else { continue };
        let grown = Rectangle::new(rect.loc - Point::from((PAD, PAD)), rect.size + Size::from((2 * PAD, 2 * PAD)));
        let Some(need) = grown.intersection(screen) else { continue };
        let key: Key = (name.clone(), spot.surface.clone(), spot.n);
        used.insert(key.clone());
        let at = area_for(cache.get(&key).map(|a| a.at), need, screen);
        let behind = &elems[spot.index..];
        let seen: Vec<_> = behind
            .iter()
            .filter_map(|e| {
                let g = e.geometry(Scale::from(scale));
                g.overlaps(at).then(|| (e.id().clone(), e.current_commit(), g))
            })
            .collect();
        if cache.get(&key).is_some_and(|a| a.size != at.size) {
            cache.remove(&key);
        }
        if !cache.contains_key(&key) {
            match Area::new(r, at.size) {
                Ok(a) => {
                    cache.insert(key.clone(), a);
                }
                Err(e) => {
                    tracing::warn!("glass: {e}");
                    continue;
                }
            }
        }
        let area = cache.get_mut(&key).expect("just inserted");
        if area.seen != seen || area.at != at {
            if let Err(e) = area.blur(r, p, behind, at, scale) {
                tracing::warn!("glass: {e}");
                continue;
            }
            area.seen = seen;
            area.at = at;
            area.commit.increment();
        }
        // The glass's place in the half-size result.
        let uv = |v: i32, total: i32| v as f64 / total as f64;
        let src = Rectangle::<f64, Buffer>::new(
            (uv(rect.loc.x - at.loc.x, at.size.w), uv(rect.loc.y - at.loc.y, at.size.h)).into(),
            (uv(rect.size.w, at.size.w), uv(rect.size.h, at.size.h)).into(),
        );
        let tex = area.result().clone();
        let ts = tex.size();
        let src_px = Rectangle::<f64, Buffer>::new(
            (src.loc.x * ts.w as f64, src.loc.y * ts.h as f64).into(),
            (src.size.w * ts.w as f64, src.size.h * ts.h as f64).into(),
        );
        // Square where the glass meets the screen's edge.
        let max_r = (rect.size.w.min(rect.size.h) as f64 / 2.0).min(spot.radius) as f32;
        let left = rect.loc.x <= screen.loc.x;
        let top = rect.loc.y <= screen.loc.y;
        let right = rect.loc.x + rect.size.w >= screen.loc.x + screen.size.w;
        let bottom = rect.loc.y + rect.size.h >= screen.loc.y + screen.size.h;
        let corner = |square: bool| if square { 0.0 } else { max_r };
        let radius = [corner(top || left), corner(top || right), corner(bottom || right), corner(bottom || left)];
        let uniforms = vec![
            Uniform::new("uv_rect", [src.loc.x as f32, src.loc.y as f32, src.size.w as f32, src.size.h as f32]),
            Uniform::new("size", [rect.size.w as f32, rect.size.h as f32]),
            Uniform::new("radius", radius),
            Uniform::new("vibrancy", VIBRANCY),
        ];
        let el = GlassElement {
            id: area.id.clone(),
            commit: area.commit,
            rect,
            src: src_px,
            texture: tex,
            program: p.glass.clone(),
            uniforms,
        };
        elems.insert(spot.index, OutElem::Glass(el));
    }
    cache.retain(|k, _| k.0 != name || used.contains(k));
}

pub struct GlassElement {
    id: Id,
    commit: CommitCounter,
    rect: Rectangle<i32, Physical>,
    src: Rectangle<f64, Buffer>,
    texture: GlesTexture,
    program: GlesTexProgram,
    uniforms: Vec<Uniform<'static>>,
}

impl Element for GlassElement {
    fn id(&self) -> &Id {
        &self.id
    }
    fn current_commit(&self) -> CommitCounter {
        self.commit
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        self.src
    }
    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.rect
    }
    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        // The rounded corners are see-through.
        OpaqueRegions::default()
    }
    fn kind(&self) -> Kind {
        Kind::Unspecified
    }
}

impl RenderElement<GlesRenderer> for GlassElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        frame.render_texture_from_to(&self.texture, src, dst, damage, &[], Transform::Normal, 1.0, Some(&self.program), &self.uniforms)
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    const SCREEN: (i32, i32) = (1920, 1200);

    fn screen() -> Rectangle<i32, Physical> {
        rect(0, 0, SCREEN.0, SCREEN.1)
    }

    #[test]
    fn still_glass_blurs_only_what_it_needs() {
        let need = rect(500, 1000, 800, 200);
        assert_eq!(area_for(None, need, screen()), need);
        assert_eq!(area_for(Some(need), need, screen()), need);
    }

    /// The dock widening under the pointer and settling again.
    #[test]
    fn a_growing_dock_blurs_again_once() {
        let mut at = rect(500, 1000, 800, 200);
        let mut changes = 0;
        for grow in (0..=60).chain((0..=60).rev()).chain(0..=60) {
            let need = rect(500 - grow, 1000, 800 + 2 * grow, 200);
            let next = area_for(Some(at), need, screen());
            assert!(next.contains_rect(need) && screen().contains_rect(next));
            changes += (next != at) as i32;
            at = next;
        }
        assert_eq!(changes, 1);
    }

    #[test]
    fn a_far_too_big_or_distant_area_is_dropped() {
        let need = rect(100, 100, 200, 200);
        assert_eq!(area_for(Some(rect(0, 0, 1900, 1100)), need, screen()), need);
        assert_eq!(area_for(Some(rect(1500, 900, 200, 200)), need, screen()), need);
    }

    /// Every dock size Settings offers, against the shell's own sums.
    #[test]
    fn the_dock_s_corners_match_the_shell_s() {
        for tile in 36..=80 {
            let pad = (tile as f64 * 0.15).round();
            let drawn = (tile as f64 * 0.225 + pad).round();
            let got = corner("kalpa-dock", tile + 2 * pad as i32 + 1);
            assert!((got - drawn).abs() <= 1.0, "{tile}: {got} for {drawn}");
        }
        assert_eq!(corner("kalpa-dock", 69), 20.0);
    }

    /// After the output got smaller, an area past its edge can't be kept.
    #[test]
    fn the_area_stays_on_the_screen() {
        let need = rect(1000, 100, 200, 200);
        let small = rect(0, 0, 1280, 800);
        let at = area_for(Some(rect(1000, 100, 400, 200)), need, small);
        assert!(small.contains_rect(at) && at.contains_rect(need));
    }
}
