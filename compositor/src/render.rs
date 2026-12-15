//! What one output shows, front to back: the cursor, overlay and top layers
//! (launcher, menu bar, dock), windows with their decorations and shadows,
//! then bottom and background layers (widgets, wallpaper).

use crate::{
    cursor::Cursor,
    deco::{self, Shaders, RADIUS},
    state::{win_data, Kalpa},
};
use smithay::{
    backend::renderer::{
        element::{
            memory::MemoryRenderBufferRenderElement,
            solid::SolidColorRenderElement,
            surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            utils::RescaleRenderElement,
            AsRenderElements, Element, Id, Kind, RenderElement, UnderlyingStorage,
        },
        gles::{element::PixelShaderElement, GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    desktop::{layer_map_for_output, Window},
    input::pointer::CursorImageStatus,
    output::Output,
    utils::{Buffer, Logical, Physical, Point, Rectangle, Scale},
    wayland::{
        compositor::with_states,
        shell::{wlr_layer::Layer as WlrLayer, xdg::XdgToplevelSurfaceData},
    },
};
use std::time::Instant;

/// Base colour behind everything, in case the wallpaper isn't up yet.
pub const CLEAR: [f32; 4] = [0.957, 0.925, 0.882, 1.0];

smithay::backend::renderer::element::render_elements! {
    pub WinElem<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Clipped=ClippedSurface,
    Shader=PixelShaderElement,
    Memory=MemoryRenderBufferRenderElement<GlesRenderer>,
}

smithay::backend::renderer::element::render_elements! {
    pub OutElem<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Memory=MemoryRenderBufferRenderElement<GlesRenderer>,
    Solid=SolidColorRenderElement,
    Window=RescaleRenderElement<WinElem>,
}

/// A window's main surface, drawn through the corner-rounding shader.
pub struct ClippedSurface {
    inner: WaylandSurfaceRenderElement<GlesRenderer>,
    program: GlesTexProgram,
    uniforms: Vec<Uniform<'static>>,
}

impl Element for ClippedSurface {
    fn id(&self) -> &Id {
        self.inner.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }
    fn transform(&self) -> smithay::utils::Transform {
        self.inner.transform()
    }
    fn damage_since(&self, scale: Scale<f64>, commit: Option<CommitCounter>) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }
    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        // The rounded corners are see-through.
        OpaqueRegions::default()
    }
    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }
    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for ClippedSurface {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        frame.override_default_tex_program(self.program.clone(), self.uniforms.clone());
        let r = RenderElement::<GlesRenderer>::draw(&self.inner, frame, src, dst, damage, opaque_regions);
        frame.clear_tex_program_override();
        r
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        // Never scan out directly: the corners need the shader.
        None
    }
}

/// Damped spring (stiffness 380, damping 32, mass 1) from 0 to 1.
fn spring(t: f64) -> f64 {
    let (k, c) = (380.0f64, 32.0f64);
    let w0 = k.sqrt();
    let zeta = c / (2.0 * w0);
    let wd = w0 * (1.0 - zeta * zeta).sqrt();
    1.0 - (-zeta * w0 * t).exp() * ((wd * t).cos() + zeta * w0 / wd * (wd * t).sin())
}

const OPEN_SECS: f64 = 0.6;

/// Scale and opacity of a window `t` seconds after it opened.
fn open_anim(t: f64) -> (f64, f32) {
    if t >= OPEN_SECS {
        return (1.0, 1.0);
    }
    let s = 0.92 + 0.08 * spring(t);
    let a = 1.0 - (1.0 - (t / 0.2).min(1.0)).powi(3); // 200 ms ease-out
    (s, a as f32)
}

pub fn window_title(w: &Window) -> String {
    let Some(t) = w.toplevel() else { return String::new() };
    with_states(t.wl_surface(), |s| {
        s.data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|d| d.lock().ok().and_then(|d| d.title.clone()))
            .unwrap_or_default()
    })
}

pub fn window_app_id(w: &Window) -> String {
    let Some(t) = w.toplevel() else { return String::new() };
    with_states(t.wl_surface(), |s| {
        s.data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|d| d.lock().ok().and_then(|d| d.app_id.clone()))
            .unwrap_or_default()
    })
}

/// Elements for one window, front to back, and whether it is animating.
fn window_elements(
    renderer: &mut GlesRenderer,
    shaders: &Shaders,
    state: &Kalpa,
    w: &Window,
    out_loc: Point<i32, Logical>,
    scale: f64,
    focused: bool,
    now: Instant,
) -> (Vec<OutElem>, bool) {
    let Some(loc) = state.space.element_location(w) else { return (Vec::new(), false) };
    let geo = w.geometry();
    let ssd = deco::is_ssd(w);
    let tb = if ssd { deco::TITLEBAR } else { 0 };
    let opened = win_data(w, |d| d.opened);
    let t = opened.map(|o| now.duration_since(o).as_secs_f64()).unwrap_or(OPEN_SECS);
    let (anim_scale, alpha) = open_anim(t);
    let animating = t < OPEN_SECS;

    let render_loc = loc - geo.loc - out_loc;
    let phys = render_loc.to_physical_precise_round(scale);
    let mut parts: Vec<WinElem> = Vec::new();

    let main_id = w.toplevel().map(|t| Id::from_wayland_resource(t.wl_surface()));
    let surface_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = w.render_elements(renderer, phys, Scale::from(scale), alpha);
    for e in surface_elems {
        // Every window gets rounded corners: under our title bar only the
        // bottom ones; apps that draw their own (Files, Text, Settings) all four.
        if Some(e.id()) == main_id.as_ref() {
            let surf = w.bbox().size; // surface tree bbox ≈ the main surface
            let main_size = w
                .toplevel()
                .and_then(|t| smithay::backend::renderer::utils::with_renderer_surface_state(t.wl_surface(), |s| s.surface_size()))
                .flatten()
                .unwrap_or(surf);
            let uniforms = vec![
                Uniform::new("surf_size", [main_size.w as f32, main_size.h as f32]),
                Uniform::new("geo", [geo.loc.x as f32, geo.loc.y as f32, geo.size.w as f32, geo.size.h as f32]),
                Uniform::new("radius", RADIUS),
                Uniform::new("scale", scale as f32),
                Uniform::new("top_round", if ssd { 0.0f32 } else { 1.0 }),
            ];
            parts.push(WinElem::Clipped(ClippedSurface { inner: e, program: shaders.clip.clone(), uniforms }));
        } else {
            parts.push(WinElem::Surface(e));
        }
    }

    let frame = Rectangle::<i32, Logical>::new((loc.x - out_loc.x, loc.y - tb - out_loc.y).into(), (geo.size.w, geo.size.h + tb).into());

    if ssd {
        // Title text, left-aligned like the Files window in the design.
        let title = window_title(w);
        let max_w = (geo.size.w - 16 - 3 * 30 - 24).max(0);
        if !title.is_empty() && max_w > 20 {
            let key = (title.clone(), (scale * 1000.0) as u32, max_w, focused);
            let needs = win_data(w, |d| d.title.as_ref().map(|t| t.key != key).unwrap_or(true));
            if needs {
                let tex = deco::title_texture(&state.fonts, &title, scale, max_w, focused);
                win_data(w, |d| d.title = tex);
            }
            let el = win_data(w, |d| {
                d.title.as_ref().and_then(|t| {
                    let y = frame.loc.y as f64 + (tb as f64 - t.logical.h as f64) / 2.0;
                    let p = Point::<f64, Logical>::from((frame.loc.x as f64 + 16.0, y.round())).to_physical(scale);
                    MemoryRenderBufferRenderElement::from_buffer(renderer, p, &t.buffer, Some(alpha), None, Some(t.logical), Kind::Unspecified).ok()
                })
            });
            if let Some(el) = el {
                parts.push(WinElem::Memory(el));
            }
        }
        let area = Rectangle::new(frame.loc, (frame.size.w, tb).into());
        let hover = win_data(w, |d| d.hover) as f32;
        let key = vec![hover, focused as u8 as f32, alpha, scale as f32];
        let el = win_data(w, |d| {
            let uniforms = || {
                vec![
                    Uniform::new("radius", RADIUS * scale as f32),
                    Uniform::new("scale", scale as f32),
                    Uniform::new("hover", hover),
                    Uniform::new("active", if focused { 1.0f32 } else { 0.0 }),
                    Uniform::new("fade", alpha),
                ]
            };
            match d.titlebar.as_mut() {
                Some(e) => {
                    e.resize(area, None);
                    if d.titlebar_key != key {
                        e.update_uniforms(uniforms());
                    }
                }
                None => {
                    d.titlebar = Some(PixelShaderElement::new(shaders.titlebar.clone(), area, None, 1.0, uniforms(), Kind::Unspecified));
                }
            }
            d.titlebar_key = key.clone();
            d.titlebar.clone()
        });
        if let Some(el) = el {
            parts.push(WinElem::Shader(el));
        }
    }

    {
        // Shadow, behind everything else of this window.
        let sigma = if focused { 28.0 } else { 16.0 };
        let strength = if focused { 0.22f32 } else { 0.12 };
        let spread = (sigma * 1.6) as i32;
        let area = Rectangle::<i32, Logical>::new(
            (frame.loc.x - spread, frame.loc.y - spread).into(),
            (frame.size.w + 2 * spread, frame.size.h + 2 * spread + (sigma * 0.35) as i32).into(),
        );
        let s = scale as f32;
        let uniforms = vec![
            Uniform::new("rect", [spread as f32 * s, spread as f32 * s, frame.size.w as f32 * s, frame.size.h as f32 * s]),
            Uniform::new("radius", RADIUS * s),
            Uniform::new("sigma", sigma as f32 * s),
            Uniform::new("strength", strength),
            Uniform::new("scale", s),
            Uniform::new("fade", alpha),
        ];
        let el = win_data(w, |d| {
            match d.shadow.as_mut() {
                Some(e) => {
                    e.resize(area, None);
                    e.update_uniforms(uniforms);
                }
                None => {
                    d.shadow = Some(PixelShaderElement::new(shaders.shadow.clone(), area, None, 1.0, uniforms, Kind::Unspecified));
                }
            }
            d.shadow.clone()
        });
        if let Some(el) = el {
            parts.push(WinElem::Shader(el));
        }
    }

    let center = Point::<i32, Logical>::from((frame.loc.x + frame.size.w / 2, frame.loc.y + frame.size.h / 2)).to_physical_precise_round(scale);
    let out = parts
        .into_iter()
        .map(|p| OutElem::Window(RescaleRenderElement::from_element(p, center, anim_scale)))
        .collect();
    (out, animating)
}

/// Everything on `output`, front to back, and whether anything is animating.
pub fn output_elements(renderer: &mut GlesRenderer, shaders: &Shaders, cursor: &Cursor, state: &Kalpa, output: &Output) -> (Vec<OutElem>, bool) {
    let scale = output.current_scale().fractional_scale();
    let out_geo = state.space.output_geometry(output).unwrap_or_default();
    let now = Instant::now();
    let mut elems: Vec<OutElem> = Vec::new();
    let mut animating = false;
    // The boot screen, before the layer map is locked below: it looks at the
    // map too, and the lock isn't reentrant.
    let boot = state.boot.as_ref().map(|b| b.elements(renderer, output, scale, now)).unwrap_or_default();

    // Pointer.
    let ptr = state.pointer.current_location() - out_geo.loc.to_f64();
    if out_geo.to_f64().contains(state.pointer.current_location()) {
        match &state.cursor_status {
            CursorImageStatus::Hidden => {}
            CursorImageStatus::Surface(surface) => {
                let hotspot = with_states(surface, |s| {
                    s.data_map
                        .get::<std::sync::Mutex<smithay::input::pointer::CursorImageAttributes>>()
                        .map(|a| a.lock().unwrap().hotspot)
                        .unwrap_or_default()
                });
                let p = (ptr - hotspot.to_f64()).to_physical(scale).to_i32_round();
                let v: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    render_elements_from_surface_tree(renderer, surface, p, scale, 1.0, Kind::Cursor);
                elems.extend(v.into_iter().map(OutElem::Surface));
            }
            CursorImageStatus::Named(_) => {
                let p = (ptr - cursor.hotspot()).to_physical(scale);
                if let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(renderer, p, &cursor.buffer, None, None, None, Kind::Cursor) {
                    elems.push(OutElem::Memory(e));
                }
            }
        }
    }

    let map = layer_map_for_output(output);
    let layer_elems = |layer: WlrLayer, elems: &mut Vec<OutElem>, renderer: &mut GlesRenderer| {
        for l in map.layers_on(layer).rev() {
            let Some(geo) = map.layer_geometry(l) else { continue };
            let v: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                l.render_elements(renderer, geo.loc.to_physical_precise_round(scale), Scale::from(scale), 1.0);
            elems.extend(v.into_iter().map(OutElem::Surface));
        }
    };
    layer_elems(WlrLayer::Overlay, &mut elems, renderer);
    layer_elems(WlrLayer::Top, &mut elems, renderer);

    let focused = state.focused_window();
    for w in state.space.elements_for_output(output).rev() {
        let (v, a) = window_elements(renderer, shaders, state, w, out_geo.loc, scale, focused.as_ref() == Some(w), now);
        elems.extend(v);
        animating |= a;
    }

    layer_elems(WlrLayer::Bottom, &mut elems, renderer);
    layer_elems(WlrLayer::Background, &mut elems, renderer);

    // The boot screen covers it all, the pointer too, until the shell is up.
    if !boot.is_empty() {
        animating = true;
        elems.splice(0..0, boot);
    }
    (elems, animating)
}
