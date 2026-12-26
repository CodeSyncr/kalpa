//! What one output shows, front to back: the cursor, the frame-timing
//! overlay, overlay and top layers (launcher, menu bar, dock), the snap
//! preview, windows with their decorations and shadows, then bottom and
//! background layers (widgets, wallpaper).
//!
//! While the session is locked: the lock screen and the cursor, nothing else
//! (black until the lock screen has drawn).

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
        shell::wlr_layer::Layer as WlrLayer,
    },
};
use crate::{
    colour::{self, Description, Mapping, Target},
    upscale::{Filter, Paint, Scaled},
    win,
};
use std::time::Instant;

/// Kalpa Dawn's accent (saffron), for the snap preview.
const ACCENT: [f32; 3] = [0.91, 0.52, 0.18];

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
    Ghost=crate::ghost::GhostElement,
    Glass=crate::blur::GlassElement,
    Scaled=crate::upscale::Scaled,
    Flat=crate::colour::Flat,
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

/// How long our title bar takes to come down over a full-screen window.
const PEEK_SECS: f64 = 0.18;

/// Our title bar and its title, front to back, at `at` (logical, relative to
/// the output) for a window `width` wide. `radius` rounds its top corners.
#[allow(clippy::too_many_arguments)]
fn titlebar_parts(
    renderer: &mut GlesRenderer,
    shaders: &Shaders,
    state: &Kalpa,
    w: &Window,
    at: Point<i32, Logical>,
    width: i32,
    scale: f64,
    focused: bool,
    alpha: f32,
    radius: f32,
) -> Vec<WinElem> {
    let tb = deco::TITLEBAR;
    let mut parts = Vec::new();
    // The title, centred as on a Mac, clear of the buttons on the left; on
    // a narrow window it starts after them.
    let title = win::title(w);
    let centred = width - 2 * deco::BUTTONS_W;
    let max_w = if centred >= 60 { centred } else { (width - deco::BUTTONS_W - 12).max(0) };
    if !title.is_empty() && max_w > 20 {
        let key = (title.clone(), (scale * 1000.0) as u32, max_w, focused);
        let needs = win_data(w, |d| d.title.as_ref().map(|t| t.key != key).unwrap_or(true));
        if needs {
            let tex = deco::title_texture(&state.fonts, &title, scale, max_w, focused);
            win_data(w, |d| d.title = tex);
        }
        let el = win_data(w, |d| {
            d.title.as_ref().and_then(|t| {
                let x = if centred >= 60 { at.x as f64 + (width - t.logical.w) as f64 / 2.0 } else { (at.x + deco::BUTTONS_W) as f64 };
                let y = at.y as f64 + (tb as f64 - t.logical.h as f64) / 2.0;
                let p = Point::<f64, Logical>::from((x.round(), y.round())).to_physical(scale);
                MemoryRenderBufferRenderElement::from_buffer(renderer, p, &t.buffer, Some(alpha), Some(Rectangle::from_size(t.px.to_f64())), Some(t.logical), Kind::Unspecified).ok()
            })
        });
        if let Some(el) = el {
            parts.push(WinElem::Memory(el));
        }
    }
    let area = Rectangle::new(at, (width, tb).into());
    let hover = win_data(w, |d| d.hover) as f32;
    let key = vec![hover, focused as u8 as f32, alpha, scale as f32, radius];
    let el = win_data(w, |d| {
        let uniforms = || {
            vec![
                Uniform::new("radius", radius * scale as f32),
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
    parts
}

/// Elements for one window, front to back, and whether it is animating.
pub(crate) fn window_elements(
    renderer: &mut GlesRenderer,
    shaders: &Shaders,
    state: &Kalpa,
    w: &Window,
    out_loc: Point<i32, Logical>,
    scale: f64,
    focused: bool,
    now: Instant,
    target: Target,
) -> (Vec<OutElem>, bool) {
    let Some(loc) = state.space.element_location(w) else { return (Vec::new(), false) };
    let geo = w.geometry();
    let ssd = deco::is_ssd(w);
    let tb = if ssd { deco::TITLEBAR } else { 0 };
    let opened = win_data(w, |d| d.opened);
    let t = opened.map(|o| crate::ghost::anim_secs(now, o)).unwrap_or(OPEN_SECS);
    let (anim_scale, alpha) = open_anim(t);
    let animating = t < OPEN_SECS;

    let render_loc = loc - geo.loc - out_loc;
    let phys = render_loc.to_physical_precise_round(scale);
    let mut parts: Vec<WinElem> = Vec::new();
    // The surfaces whose colours aren't the ordinary ones.
    let colours = colour::of_window(w);
    let mapping = |id: &Id| Mapping::new(colours.get(id).unwrap_or(&Description::SDR), target);

    // X11 menus and tooltips, and full-screen windows: just the surface, as
    // placed, at once (full screen can then go straight to the screen).
    if win::is_override_redirect(w) || crate::state::is_fullscreen(w) {
        let mut out = Vec::new();
        let mut animating = false;
        // Our title bar, sliding down over a full-screen window while the
        // pointer is at the top edge.
        if let (true, Some(t0)) = (crate::state::is_fullscreen(w) && deco::wants_ssd(w), win_data(w, |d| d.peek)) {
            let k = (crate::ghost::anim_secs(now, t0) / PEEK_SECS).min(1.0);
            animating = k < 1.0;
            let hidden = (1.0 - k).powi(3) * deco::TITLEBAR as f64;
            let at = Point::<i32, Logical>::from((loc.x - out_loc.x, loc.y - out_loc.y - hidden.round() as i32));
            for p in titlebar_parts(renderer, shaders, state, w, at, geo.size.w, scale, focused, 1.0, 0.0) {
                out.push(OutElem::Window(RescaleRenderElement::from_element(p, Point::default(), 1.0)));
            }
        }
        let v: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = w.render_elements(renderer, phys, Scale::from(scale), 1.0);
        // Colours to change need the shaders as well.
        let plain = (None, out_loc);
        let changes = v.iter().any(|e| mapping(e.id()) != Mapping::NONE);
        match state.scaling(w).or(changes.then_some(plain)) {
            Some((view, corner)) => {
                let main = win::surface(w);
                let id = main.as_ref().map(Id::from_wayland_resource);
                let px = main.as_ref().and_then(|s| smithay::backend::renderer::utils::with_renderer_surface_state(s, |s| Some(s.buffer_size()?.to_buffer(s.buffer_scale(), smithay::utils::Transform::Normal)))).flatten();
                // The window's place counts from its screen's corner.
                let corner = (corner - out_loc).to_physical_precise_round(scale);
                for e in v {
                    let mut to = e.geometry(Scale::from(scale));
                    if let Some(view) = view {
                        to.loc -= corner;
                        to = view.place(to, scale);
                        to.loc += corner;
                    }
                    let px = px.filter(|_| Some(e.id()) == id.as_ref());
                    let paint = Paint { map: mapping(e.id()), target };
                    let filter = if state.game.on { state.game.filter } else { Filter::Smooth };
                    out.push(OutElem::Scaled(Scaled::new(renderer, &shaders.upscale, e, to, filter, px, paint, shaders.colour.copy())));
                }
            }
            None => out.extend(v.into_iter().map(OutElem::Surface)),
        }
        return (out, animating);
    }

    let main_surface = win::surface(w);
    let main_id = main_surface.as_ref().map(Id::from_wayland_resource);
    // The main surface and its subsurfaces (a browser's page, a video), not
    // its pop-ups: those may reach outside the window.
    let mut tree: Vec<Id> = Vec::new();
    if let Some(s) = &main_surface {
        smithay::wayland::compositor::with_surface_tree_downward(
            s,
            (),
            |_, _, _| smithay::wayland::compositor::TraversalAction::DoChildren(()),
            |s, _, _| tree.push(Id::from_wayland_resource(s)),
            |_, _, _| true,
        );
    }
    let surface_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = w.render_elements(renderer, phys, Scale::from(scale), alpha);
    let main_px = surface_elems.iter().find(|e| Some(e.id()) == main_id.as_ref()).map(|e| e.geometry(Scale::from(scale)).loc);
    for e in surface_elems {
        let [colour, peak] = mapping(e.id()).uniforms();
        // Every window gets rounded corners: under our title bar only the
        // bottom ones; apps that draw their own (Files, Text, Settings) all four.
        if Some(e.id()) == main_id.as_ref() {
            let surf = w.bbox().size; // surface tree bbox ≈ the main surface
            let main_size = main_surface
                .as_ref()
                .and_then(|s| smithay::backend::renderer::utils::with_renderer_surface_state(s, |s| s.surface_size()))
                .flatten()
                .unwrap_or(surf);
            let uniforms = vec![
                Uniform::new("surf_size", [main_size.w as f32, main_size.h as f32]),
                Uniform::new("geo", [geo.loc.x as f32, geo.loc.y as f32, geo.size.w as f32, geo.size.h as f32]),
                Uniform::new("radius", RADIUS),
                Uniform::new("scale", scale as f32),
                Uniform::new("top_round", if ssd { 0.0f32 } else { 1.0 }),
                colour,
                peak,
            ];
            parts.push(WinElem::Clipped(ClippedSurface { inner: e, program: shaders.clip.clone(), uniforms }));
        } else if let (true, Some(main_px)) = (tree.contains(e.id()), main_px) {
            // A subsurface: the same rounded frame, seen from where it sits.
            let g = e.geometry(Scale::from(scale));
            let (ox, oy) = ((g.loc.x - main_px.x) as f64 / scale, (g.loc.y - main_px.y) as f64 / scale);
            let (sw, sh) = (g.size.w as f64 / scale, g.size.h as f64 / scale);
            let uniforms = vec![
                Uniform::new("surf_size", [sw as f32, sh as f32]),
                Uniform::new("geo", [(geo.loc.x as f64 - ox) as f32, (geo.loc.y as f64 - oy) as f32, geo.size.w as f32, geo.size.h as f32]),
                Uniform::new("radius", RADIUS),
                Uniform::new("scale", scale as f32),
                Uniform::new("top_round", if ssd { 0.0f32 } else { 1.0 }),
                colour,
                peak,
            ];
            parts.push(WinElem::Clipped(ClippedSurface { inner: e, program: shaders.clip.clone(), uniforms }));
        } else {
            parts.push(WinElem::Surface(e));
        }
    }

    let frame = Rectangle::<i32, Logical>::new((loc.x - out_loc.x, loc.y - tb - out_loc.y).into(), (geo.size.w, geo.size.h + tb).into());

    if ssd {
        parts.extend(titlebar_parts(renderer, shaders, state, w, frame.loc, frame.size.w, scale, focused, alpha, RADIUS));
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
        // Updating the uniforms marks the whole shadow damaged, window and
        // all, so only do it when they change: on every frame it had each
        // window redrawn whole whenever anything moved, even the dock.
        let key = vec![frame.size.w as f32, frame.size.h as f32, focused as u8 as f32, alpha, s];
        let el = win_data(w, |d| {
            match d.shadow.as_mut() {
                Some(e) => {
                    e.resize(area, None);
                    if d.shadow_key != key {
                        e.update_uniforms(uniforms);
                    }
                }
                None => {
                    d.shadow = Some(PixelShaderElement::new(shaders.shadow.clone(), area, None, 1.0, uniforms, Kind::Unspecified));
                }
            }
            d.shadow_key = key.clone();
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
/// `target` is Hdr only while `hdr_wanted` has a game for it.
pub fn output_elements(renderer: &mut GlesRenderer, shaders: &Shaders, cursor: &Cursor, state: &Kalpa, output: &Output, target: Target) -> (Vec<OutElem>, bool) {
    let scale = output.current_scale().fractional_scale();
    let out_geo = state.space.output_geometry(output).unwrap_or_default();
    let now = Instant::now();
    let mut elems: Vec<OutElem> = Vec::new();
    let mut animating = false;
    // The boot screen, before the layer map is locked below: it looks at the
    // map too, and the lock isn't reentrant.
    let app = state.game.on && crate::state::fullscreen_on(&state.space, output).is_some();
    let boot = state.boot.as_ref().map(|b| b.elements(renderer, output, app, scale, now)).unwrap_or_default();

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

    // Locked: the lock screen only.
    if !matches!(state.lock, crate::lock::Lock::Unlocked) {
        if let Some(ls) = state.lock_surface(output) {
            let v: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                render_elements_from_surface_tree(renderer, ls.wl_surface(), (0, 0), scale, 1.0, Kind::Unspecified);
            elems.extend(v.into_iter().map(OutElem::Surface));
        }
        let full = Rectangle::from_size(out_geo.size.to_physical_precise_round(scale));
        elems.push(OutElem::Solid(SolidColorRenderElement::new(Id::new(), full, CommitCounter::default(), [0.0, 0.0, 0.0, 1.0], Kind::Unspecified)));
        return (elems, false);
    }

    if state.timing.overlay {
        elems.extend(timing_overlay(renderer, state, output, scale));
    }

    let map = layer_map_for_output(output);
    // Glass (blur) goes right behind the layer surfaces that ask for it.
    let mut spots = Vec::new();
    let layer_elems = |layer: WlrLayer, elems: &mut Vec<OutElem>, renderer: &mut GlesRenderer, spots: &mut Vec<crate::blur::Spot>| {
        for l in map.layers_on(layer).rev() {
            let Some(geo) = map.layer_geometry(l) else { continue };
            let v: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                l.render_elements(renderer, geo.loc.to_physical_precise_round(scale), Scale::from(scale), 1.0);
            elems.extend(v.into_iter().map(OutElem::Surface));
            crate::blur::layer_spots(l.wl_surface(), l.namespace(), geo, scale, elems.len(), spots);
        }
    };
    layer_elems(WlrLayer::Overlay, &mut elems, renderer, &mut spots);
    // A full-screen window on top covers the menu bar and the dock.
    let fullscreen = crate::state::fullscreen_on(&state.space, output);
    let focused = state.focused_window();
    match &fullscreen {
        Some(w) => {
            let (v, a) = window_elements(renderer, shaders, state, w, out_geo.loc, scale, focused.as_ref() == Some(w), now, target);
            if target == Target::Hdr {
                return (hdr_elements(renderer, shaders, output, scale, elems, v), animating | a);
            }
            elems.extend(v);
            animating |= a;
            // Black around a game of another shape than the screen.
            if let Some((Some(_), _)) = state.scaling(w) {
                let full = Rectangle::from_size(out_geo.size.to_physical_precise_round(scale));
                let id = shaders.upscale.around.clone();
                elems.push(OutElem::Solid(SolidColorRenderElement::new(id, full, CommitCounter::default(), [0.0, 0.0, 0.0, 1.0], Kind::Unspecified)));
            }
            if !state.game.on || state.game.filter != crate::upscale::Filter::Sharp {
                shaders.upscale.forget();
            }
        }
        None if state.game.on => {}
        None => layer_elems(WlrLayer::Top, &mut elems, renderer, &mut spots),
    }

    // Where a dragged window will snap: a tinted panel above the windows.
    if let Some(r) = state.snap_preview.filter(|r| r.overlaps(out_geo)) {
        let local = Rectangle::new(r.loc - out_geo.loc, r.size);
        let phys = local.to_physical_precise_round(scale);
        let edge = (2.0 * scale).round() as i32;
        let [cr, cg, cb] = ACCENT;
        let fill = [cr * 0.16, cg * 0.16, cb * 0.16, 0.16];
        let line = [cr * 0.7, cg * 0.7, cb * 0.7, 0.7];
        let rects = [
            Rectangle::new(phys.loc, (phys.size.w, edge).into()),
            Rectangle::new((phys.loc.x, phys.loc.y + phys.size.h - edge).into(), (phys.size.w, edge).into()),
            Rectangle::new(phys.loc, (edge, phys.size.h).into()),
            Rectangle::new((phys.loc.x + phys.size.w - edge, phys.loc.y).into(), (edge, phys.size.h).into()),
        ];
        for r in rects {
            elems.push(OutElem::Solid(SolidColorRenderElement::new(Id::new(), r, CommitCounter::default(), line, Kind::Unspecified)));
        }
        elems.push(OutElem::Solid(SolidColorRenderElement::new(Id::new(), phys, CommitCounter::default(), fill, Kind::Unspecified)));
    }

    // Windows closing or minimising, above the rest.
    for g in state.ghosts.iter().filter(|g| g.area().overlaps(out_geo)) {
        if let Some(e) = g.element(out_geo.loc, scale, now) {
            elems.push(OutElem::Ghost(e));
            animating = true;
        }
    }

    for w in state.space.elements_for_output(output).rev().filter(|w| Some(*w) != fullscreen.as_ref()) {
        let (v, a) = window_elements(renderer, shaders, state, w, out_geo.loc, scale, focused.as_ref() == Some(w), now, target);
        elems.extend(v);
        animating |= a;
    }

    layer_elems(WlrLayer::Bottom, &mut elems, renderer, &mut spots);
    layer_elems(WlrLayer::Background, &mut elems, renderer, &mut spots);
    drop(map);
    crate::blur::insert(renderer, &shaders.blur, output, scale, &mut elems, spots);

    // X11 windows sit in the space but carry no layer: draw menus above.
    // (Already in stacking order: space elements, front to back.)

    // The boot screen covers it all, the pointer too, until the shell is up.
    if !boot.is_empty() {
        animating = true;
        elems.splice(0..0, boot);
    }
    (elems, animating)
}

/// An HDR picture: the game's own, what is in front of it as one converted
/// layer, and black behind. Glass has no blur here: it would be of a picture
/// in other colours than its own.
fn hdr_elements(renderer: &mut GlesRenderer, shaders: &Shaders, output: &Output, scale: f64, front: Vec<OutElem>, game: Vec<OutElem>) -> Vec<OutElem> {
    let Some(size) = output.current_mode().map(|m| output.current_transform().transform_size(m.size)) else { return game };
    let mut all = Vec::with_capacity(game.len() + 2);
    match shaders.colour.flatten(renderer, &output.name(), size, scale, &front) {
        Ok(flat) => all.extend(flat.map(OutElem::Flat)),
        Err(e) => tracing::warn!("hdr layer: {e}"),
    }
    all.extend(game);
    let id = shaders.upscale.around.clone();
    all.push(OutElem::Solid(SolidColorRenderElement::new(id, Rectangle::from_size(size), CommitCounter::default(), [0.0, 0.0, 0.0, 1.0], Kind::Unspecified)));
    all
}

/// Super+Shift+T: frame rate, frame time, slowest draw and dropped frames,
/// with the last two seconds of frame intervals as bars (green on time, red
/// late), in the top-right corner of the first output.
fn timing_overlay(renderer: &mut GlesRenderer, state: &Kalpa, output: &Output, scale: f64) -> Vec<OutElem> {
    if state.output().as_ref() != Some(output) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let geo = state.space.output_geometry(output).unwrap_or_default();
    let area = state.usable_area_on(output);
    let (w, h) = (280, 72);
    let panel = Rectangle::<i32, Logical>::new((area.loc.x - geo.loc.x + area.size.w - w - 12, area.loc.y - geo.loc.y + 12).into(), (w, h).into());

    let text = state.timing.summary();
    let tex = {
        let mut cache = state.timing.overlay_text.borrow_mut();
        let stale = cache.as_ref().is_none_or(|t| t.key.0 != text || t.key.1 != (scale * 1000.0) as u32);
        if stale {
            *cache = crate::deco::title_texture(&state.fonts, &text, scale, w - 20, true);
        }
        cache.as_ref().and_then(|t| {
            let p = Point::<f64, Logical>::from(((panel.loc.x + 10) as f64, (panel.loc.y + 8) as f64)).to_physical(scale);
            MemoryRenderBufferRenderElement::from_buffer(renderer, p, &t.buffer, None, Some(Rectangle::from_size(t.px.to_f64())), Some(t.logical), Kind::Unspecified).ok()
        })
    };
    if let Some(t) = tex {
        out.push(OutElem::Memory(t));
    }

    // Bars: one per frame, height = interval in refresh periods (one period at 16 px).
    let base_y = panel.loc.y + h - 8;
    let n = state.timing.recent.len();
    let bar_w = 2;
    let start_x = panel.loc.x + w - 10 - (n as i32) * bar_w;
    for (i, f) in state.timing.recent.iter().enumerate() {
        let periods = if f.refresh.is_zero() { 1.0 } else { f.interval.as_secs_f64() / f.refresh.as_secs_f64() };
        let bh = ((periods.min(2.5) * 16.0).round() as i32).max(1);
        let color = if f.missed > 0 { [0.78, 0.16, 0.12, 1.0] } else if f.animating { [0.16, 0.55, 0.28, 1.0] } else { [0.55, 0.55, 0.52, 1.0] };
        let r = Rectangle::<i32, Logical>::new((start_x + i as i32 * bar_w, base_y - bh).into(), (bar_w - 1, bh).into());
        out.push(OutElem::Solid(SolidColorRenderElement::new(
            Id::new(),
            r.to_physical_precise_round(scale),
            CommitCounter::default(),
            color,
            Kind::Unspecified,
        )));
    }
    // One refresh period: the line the bars should stay under.
    let line = Rectangle::<i32, Logical>::new((panel.loc.x + 10, base_y - 16).into(), (w - 20, 1).into());
    out.push(OutElem::Solid(SolidColorRenderElement::new(
        Id::new(),
        line.to_physical_precise_round(scale),
        CommitCounter::default(),
        [0.3, 0.3, 0.3, 0.5],
        Kind::Unspecified,
    )));
    out.push(OutElem::Solid(SolidColorRenderElement::new(
        Id::new(),
        panel.to_physical_precise_round(scale),
        CommitCounter::default(),
        [0.98 * 0.94, 0.96 * 0.94, 0.93 * 0.94, 0.94],
        Kind::Unspecified,
    )));
    out
}
