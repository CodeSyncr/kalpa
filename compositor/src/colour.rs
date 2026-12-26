//! What an app's colours mean (docs/adr/0043): the colour-management protocol
//! (wp_color_manager_v1), through which games say their picture is HDR, and
//! the shader code that turns one kind of picture into another. The screen's
//! side is hdr.rs.
//!
//! Three kinds of picture: ordinary (SDR), HDR10 (the PQ curve, absolute
//! brightness) and Windows' scRGB (linear, floating point). Two kinds of
//! screen: ordinary, or HDR10. A picture that is already what the screen
//! shows is left alone, and may go straight to it.

use crate::state::Kalpa;
use smithay::{
    backend::renderer::{
        damage::OutputDamageTracker,
        element::{Element, Id, Kind, RenderElement, RenderElementStates, UnderlyingStorage},
        gles::{GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform, UniformName, UniformType},
        utils::{CommitCounter, DamageBag, DamageSet, OpaqueRegions},
        Bind, Offscreen,
    },
    output::Output,
    reexports::{
        wayland_protocols::wp::color_management::v1::server::{
            wp_color_management_output_v1::{self, WpColorManagementOutputV1},
            wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
            wp_color_management_surface_v1::{self, WpColorManagementSurfaceV1},
            wp_color_manager_v1::{self, Feature, Primaries, RenderIntent, TransferFunction, WpColorManagerV1},
            wp_image_description_creator_params_v1::{self, WpImageDescriptionCreatorParamsV1},
            wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
            wp_image_description_v1::{self, WpImageDescriptionV1},
        },
        wayland_server::{
            backend::ClientId, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            WEnum, Weak,
        },
    },
    utils::{Buffer, Physical, Rectangle, Scale, Size, Transform},
    wayland::compositor::{with_states, Cacheable, SurfaceData},
};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

/// How bright ordinary white is on an HDR screen, in cd/m² (ITU-R BT.2408).
pub const WHITE: u32 = 203;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Curve {
    /// What every ordinary app draws. Its named curves differ in the darkest
    /// shades only; screens show them all as a power of 2.2, and so do we.
    Sdr,
    /// SMPTE ST 2084: absolute, up to 10 000 cd/m²
    Pq,
    /// Linear, 1.0 being 80 cd/m²
    Scrgb,
}

/// Red, green, blue and white, x and y each, in millionths.
pub type Points = [i32; 8];
const BT709: Points = [640_000, 330_000, 300_000, 600_000, 150_000, 60_000, 312_700, 329_000];
const BT2020: Points = [708_000, 292_000, 170_000, 797_000, 131_000, 46_000, 312_700, 329_000];

/// An image description, as far as we use one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Description {
    pub curve: Curve,
    /// BT.2020's colours, not BT.709's
    pub wide: bool,
    /// The screen it was made on: its colours, and its darkest (in 0.0001
    /// cd/m²) and brightest
    pub made_on: Option<Points>,
    pub made_for: Option<(u32, u32)>,
    /// The brightest pixel, and the brightest frame on average; 0 if not said
    pub max_cll: u32,
    pub max_fall: u32,
}

impl Description {
    const fn new(curve: Curve, wide: bool) -> Description {
        Description { curve, wide, made_on: None, made_for: None, max_cll: 0, max_fall: 0 }
    }
    pub const SDR: Description = Description::new(Curve::Sdr, false);

    pub fn is_hdr(&self) -> bool {
        self.curve != Curve::Sdr
    }

    /// Two descriptions with the same number are the same.
    fn identity(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.hash(&mut h);
        // 0 isn't a valid one, and version 1 has 32 bits only.
        h.finish() | 1
    }

    /// The brightest it gets, as a multiple of ordinary white.
    fn peak(&self) -> f32 {
        let nits = [self.max_cll, self.made_for.map_or(0, |(_, max)| max), 1000].into_iter().find(|n| *n > 0).unwrap_or(1000);
        nits.clamp(WHITE + 1, 10_000) as f32 / WHITE as f32
    }
}

/// A screen that can show HDR.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    /// Its brightest, its brightest when all of it is (cd/m²), and its
    /// darkest (0.0001 cd/m²)
    pub max: u32,
    pub max_all: u32,
    pub min: u32,
    pub points: Points,
}

impl Screen {
    /// For tests: a good OLED.
    pub const PRETEND: Screen = Screen { max: 1000, max_all: 400, min: 1, points: BT2020 };

    /// What a game does best to draw for this screen.
    fn description(&self) -> Description {
        Description {
            made_on: Some(self.points),
            made_for: Some((self.min, self.max)),
            max_cll: self.max,
            max_fall: self.max_all,
            ..Description::new(Curve::Pq, true)
        }
    }
}

// ----------------------------------------------------------------- drawing

/// What the picture being put together is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Sdr,
    Hdr,
}

/// Turns a premultiplied colour of the texture into the target's. `colour` is
/// the curve (-1: leave it), whether it is BT.2020, whether the target is PQ,
/// and ordinary white in cd/m²; `peak` is the picture's brightest in whites.
pub const GLSL: &str = r#"
uniform vec4 colour;
uniform float peak;
vec3 pq_nits(vec3 e) {
    vec3 p = pow(clamp(e, 0.0, 1.0), vec3(1.0 / 78.84375));
    return 10000.0 * pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), vec3(1.0 / 0.1593017578125));
}
vec3 nits_pq(vec3 n) {
    vec3 y = pow(clamp(n / 10000.0, 0.0, 1.0), vec3(0.1593017578125));
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), vec3(78.84375));
}
vec4 mapped(vec4 c) {
#if defined(NO_ALPHA)
    c.a = 1.0;
#endif
    if (colour.x < -0.5 || c.a <= 0.0) return c;
    vec3 v = c.rgb / c.a;
    float white = colour.w;
    if (colour.x < 0.5) v = pow(max(v, 0.0), vec3(2.2)) * white;
    else if (colour.x < 1.5) v = pq_nits(v);
    else v *= 80.0;
    if (colour.z > 0.5) {
        if (colour.y < 0.5) v = mat3(0.6274, 0.0691, 0.0164, 0.3293, 0.9195, 0.0880, 0.0433, 0.0114, 0.8956) * v;
        v = nits_pq(max(v, 0.0));
    } else {
        v /= white;
        if (colour.y > 0.5) v = mat3(1.6605, -0.1246, -0.0182, -0.5876, 1.1329, -0.1006, -0.0728, -0.0083, 1.1187) * v;
        v = max(v, 0.0);
        // Ordinary brightness as it is; what is brighter shares the last quarter.
        float m = max(v.r, max(v.g, v.b));
        if (m > 0.75) {
            float x = (m - 0.75) / 0.25;
            float top = (max(peak, 1.01) - 0.75) / 0.25;
            v *= (0.75 + 0.25 * min(x * (1.0 + x / (top * top)) / (1.0 + x), 1.0)) / m;
        }
        v = pow(min(v, 1.0), vec3(1.0 / 2.2));
    }
    return vec4(v * c.a, c.a);
}
"#;

pub fn uniform_names() -> [UniformName<'static>; 2] {
    [UniformName::new("colour", UniformType::_4f), UniformName::new("peak", UniformType::_1f)]
}

/// How to draw one picture on one target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mapping([f32; 4], f32);

impl Mapping {
    pub const NONE: Mapping = Mapping([-1.0, 0.0, 0.0, WHITE as f32], 1.0);

    pub fn new(from: &Description, to: Target) -> Mapping {
        match (from.curve, from.wide, to) {
            (Curve::Sdr, false, Target::Sdr) | (Curve::Pq, true, Target::Hdr) => Mapping::NONE,
            (curve, wide, to) => Mapping([curve as u8 as f32, wide as u8 as f32, (to == Target::Hdr) as u8 as f32, WHITE as f32], from.peak()),
        }
    }

    pub fn uniforms(&self) -> [Uniform<'static>; 2] {
        [Uniform::new("colour", self.0), Uniform::new("peak", self.1)]
    }
}

/// The descriptions of a window's surfaces, but for the ordinary ones.
pub fn of_window(w: &smithay::desktop::Window) -> HashMap<Id, Description> {
    let mut all = HashMap::new();
    w.with_surfaces(|s, d| {
        if let Some(c) = of_surface(d) {
            all.insert(Id::from_wayland_resource(s), c);
        }
    });
    all
}

fn of_surface(d: &SurfaceData) -> Option<Description> {
    d.cached_state.get::<Colours>().current().0
}

// Everything in front of an HDR game (pointer, overlays) is drawn as on any
// screen into a layer of its own, and that is converted once. No element has
// to know of HDR, and none can go to a plane of the screen unconverted.

struct Layer {
    id: Id,
    size: Size<i32, Physical>,
    scale: f64,
    texture: GlesTexture,
    tracker: OutputDamageTracker,
    changed: DamageBag<i32, Physical>,
    states: RenderElementStates,
}

#[derive(Clone)]
pub struct Programs {
    layer: GlesTexProgram,
    /// By screen
    layers: std::rc::Rc<std::cell::RefCell<HashMap<String, Layer>>>,
}

impl Programs {
    pub fn compile(r: &mut GlesRenderer) -> Result<Programs, GlesError> {
        let source = format!("{}{GLSL}void main() {{ gl_FragColor = mapped(texture2D(tex, v_coords)) * alpha; }}\n", crate::blur::HEADER);
        Ok(Programs { layer: r.compile_custom_texture_shader(source, &uniform_names())?, layers: Default::default() })
    }

    pub fn copy(&self) -> GlesTexProgram {
        self.layer.clone()
    }

    /// `screen` shows no HDR now: give the memory back.
    pub fn forget(&self, screen: &str) {
        self.layers.borrow_mut().remove(screen);
    }

    /// A frame's record of what was shown, with what the layer holds: those
    /// apps are visible too, and must be told when to draw again.
    pub fn with_layer(&self, screen: &str, mut frame: RenderElementStates) -> RenderElementStates {
        if let Some(l) = self.layers.borrow().get(screen) {
            frame.states.extend(l.states.states.iter().map(|(id, s)| (id.clone(), *s)));
        }
        frame
    }

    /// `elems`, front to back, as one element for an HDR picture.
    pub fn flatten<E: RenderElement<GlesRenderer>>(
        &self,
        r: &mut GlesRenderer,
        screen: &str,
        size: Size<i32, Physical>,
        scale: f64,
        elems: &[E],
    ) -> Result<Option<Flat>, GlesError> {
        let full = Rectangle::from_size(size);
        let Some(area) = elems.iter().map(|e| e.geometry(Scale::from(scale))).reduce(|a, b| a.merge(b)).and_then(|a| a.intersection(full)) else {
            self.forget(screen);
            return Ok(None);
        };
        let mut layers = self.layers.borrow_mut();
        let kept = layers.remove(screen).filter(|l| l.size == size && l.scale == scale);
        let age = if kept.is_some() { 1 } else { 0 };
        let mut l = match kept {
            Some(l) => l,
            None => Layer {
                id: Id::new(),
                size,
                scale,
                texture: Offscreen::<GlesTexture>::create_buffer(r, smithay::backend::allocator::Fourcc::Abgr8888, Size::<i32, Buffer>::from((size.w, size.h)))?,
                tracker: OutputDamageTracker::new(size, scale, Transform::Normal),
                changed: DamageBag::default(),
                states: Default::default(),
            },
        };
        {
            let mut fb = r.bind(&mut l.texture)?;
            match l.tracker.render_output(r, &mut fb, age, elems, [0.0; 4]) {
                Ok(done) => {
                    l.states = done.states;
                    if let Some(d) = done.damage {
                        l.changed.add(d.iter().copied());
                    }
                }
                Err(smithay::backend::renderer::damage::Error::Rendering(e)) => return Err(e),
                Err(e) => {
                    tracing::warn!("hdr layer: {e}");
                    return Ok(None);
                }
            }
        }
        let flat = Flat { id: l.id.clone(), area, texture: l.texture.clone(), changed: l.changed.snapshot(), program: self.layer.clone() };
        layers.insert(screen.to_string(), l);
        Ok(Some(flat))
    }
}

/// What is in front of an HDR game.
pub struct Flat {
    id: Id,
    area: Rectangle<i32, Physical>,
    texture: GlesTexture,
    changed: smithay::backend::renderer::utils::DamageSnapshot<i32, Physical>,
    program: GlesTexProgram,
}

impl Element for Flat {
    fn id(&self) -> &Id {
        &self.id
    }
    fn current_commit(&self) -> CommitCounter {
        self.changed.current_commit()
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        let a = self.area.to_f64();
        Rectangle::new((a.loc.x, a.loc.y).into(), (a.size.w, a.size.h).into())
    }
    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.area
    }
    fn damage_since(&self, _scale: Scale<f64>, commit: Option<CommitCounter>) -> DamageSet<i32, Physical> {
        match self.changed.damage_since(commit) {
            Some(d) => d
                .into_iter()
                .filter_map(|r| r.intersection(self.area))
                .map(|mut r| {
                    r.loc -= self.area.loc;
                    r
                })
                .collect(),
            None => DamageSet::from_slice(&[Rectangle::from_size(self.area.size)]),
        }
    }
    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        OpaqueRegions::default()
    }
    fn kind(&self) -> Kind {
        Kind::Unspecified
    }
}

impl RenderElement<GlesRenderer> for Flat {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        let to_hdr = Mapping::new(&Description::SDR, Target::Hdr).uniforms();
        frame.render_texture_from_to(&self.texture, src, dst, damage, &[], Transform::Normal, 1.0, Some(&self.program), &to_hdr)
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        None
    }
}

// ---------------------------------------------------------------- protocol

/// The colours of a surface: set by the app, in force from its next commit.
#[derive(Debug, Clone, Copy, Default)]
struct Colours(Option<Description>);

impl Cacheable for Colours {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        *self
    }
    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        *into = self;
    }
}

/// A surface has at most one wp_color_management_surface_v1.
struct Managed(AtomicBool);

/// Data of a wp_image_description_v1
pub struct Image {
    /// None: it failed
    what: Option<Description>,
    /// The app may ask what is in it: we made it.
    ours: bool,
}

/// Data of a parametric creator
#[derive(Default)]
pub struct Params {
    curve: Option<Curve>,
    wide: Option<bool>,
    rest: Option<Points>,
    made_for: Option<(u32, u32)>,
    max_cll: Option<u32>,
    max_fall: Option<u32>,
}

#[derive(Default)]
pub struct Colour {
    /// The screens that can show HDR, by output name
    pub screens: HashMap<String, Screen>,
    /// The one that does now
    pub shown: Option<String>,
    feedback: Vec<WpColorManagementSurfaceFeedbackV1>,
    outputs: Vec<(WpColorManagementOutputV1, Output)>,
    /// What apps were last told to draw
    told: Option<Description>,
    told_shown: Option<String>,
}

pub fn init(dh: &DisplayHandle) {
    dh.create_global::<Kalpa, WpColorManagerV1, ()>(2, ());
}

fn announce(image: &WpImageDescriptionV1, what: &Description) {
    let id = what.identity();
    if image.version() >= 2 {
        image.ready2((id >> 32) as u32, id as u32);
    } else {
        image.ready(id as u32);
    }
}

fn make(new: New<WpImageDescriptionV1>, init: &mut DataInit<'_, Kalpa>, what: Option<Description>, ours: bool) {
    let image = init.init(new, Image { what, ours });
    match &what {
        Some(d) => announce(&image, d),
        None => image.failed(wp_image_description_v1::Cause::NoOutput, "the screen is gone".into()),
    }
}

impl Kalpa {
    /// HDR, if the player and the screen will have it.
    pub fn hdr_screen(&self) -> Option<(&String, &Screen)> {
        self.colour.screens.iter().next().filter(|_| self.game.on && !self.game.no_hdr)
    }

    /// What apps should draw now.
    fn preferred(&self) -> Description {
        self.hdr_screen().map_or(Description::SDR, |(_, s)| s.description())
    }

    /// What `output` must show in HDR: its game's description. None: SDR.
    pub fn hdr_wanted(&self, output: &Output) -> Option<Description> {
        self.hdr_screen()?;
        if !self.colour.screens.contains_key(&output.name()) || self.lock.is_locked() {
            return None;
        }
        if self.boot.as_ref().is_some_and(|b| !b.over(std::time::Instant::now())) {
            return None;
        }
        let w = crate::state::fullscreen_on(&self.space, output)?;
        of_window(&w).into_values().find(Description::is_hdr)
    }

    /// Game Mode, the setting or the screen has changed: tell the apps.
    pub fn colour_changed(&mut self) {
        self.colour.feedback.retain(Resource::is_alive);
        self.colour.outputs.retain(|(o, _)| o.is_alive());
        let now = self.preferred();
        if self.colour.told.replace(now).is_some_and(|t| t != now) {
            let id = now.identity();
            for f in &self.colour.feedback {
                if f.version() >= 2 {
                    f.preferred_changed2((id >> 32) as u32, id as u32);
                } else {
                    f.preferred_changed(id as u32);
                }
            }
        }
        if self.colour.told_shown != self.colour.shown {
            self.colour.told_shown = self.colour.shown.clone();
            for (o, output) in &self.colour.outputs {
                o.image_description_changed();
                // Followed by wl_output.done, as the protocol has it.
                if let Some(c) = o.client() {
                    for wl in output.client_outputs(&c).into_iter().filter(|wl| wl.version() >= 2) {
                        wl.done();
                    }
                }
            }
        }
    }
}

impl GlobalDispatch<WpColorManagerV1, ()> for Kalpa {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<WpColorManagerV1>, _: &(), init: &mut DataInit<'_, Self>) {
        let m = init.init(new, ());
        m.supported_intent(RenderIntent::Perceptual);
        for f in [Feature::Parametric, Feature::SetMasteringDisplayPrimaries, Feature::WindowsScrgb] {
            m.supported_feature(f);
        }
        let srgb = if m.version() >= 2 { TransferFunction::CompoundPower24 } else { TransferFunction::Srgb };
        for t in [TransferFunction::Gamma22, srgb, TransferFunction::St2084Pq] {
            m.supported_tf_named(t);
        }
        for p in [Primaries::Srgb, Primaries::Bt2020] {
            m.supported_primaries_named(p);
        }
        m.done();
    }
}

impl Dispatch<WpColorManagerV1, ()> for Kalpa {
    fn request(state: &mut Self, _: &Client, m: &WpColorManagerV1, request: wp_color_manager_v1::Request, _: &(), _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        use wp_color_manager_v1::Request;
        match request {
            Request::GetOutput { id, output } => {
                let output = Output::from_resource(&output);
                let o = init.init(id, output.as_ref().map(Output::downgrade));
                if let Some(output) = output {
                    state.colour.outputs.push((o, output));
                }
            }
            Request::GetSurface { id, surface } => {
                let taken = with_states(&surface, |s| {
                    s.data_map.insert_if_missing_threadsafe(|| Managed(AtomicBool::new(false)));
                    s.data_map.get::<Managed>().is_some_and(|m| m.0.swap(true, Ordering::AcqRel))
                });
                init.init(id, surface.downgrade());
                if taken {
                    m.post_error(wp_color_manager_v1::Error::SurfaceExists, "the surface has a colour object already");
                }
            }
            Request::GetSurfaceFeedback { id, surface } => {
                let f = init.init(id, surface.downgrade());
                state.colour.feedback.push(f);
            }
            Request::CreateParametricCreator { obj } => {
                init.init(obj, Mutex::<Params>::default());
            }
            Request::CreateWindowsScrgb { image_description } => make(image_description, init, Some(Description::new(Curve::Scrgb, false)), false),
            Request::CreateIccCreator { .. } => m.post_error(wp_color_manager_v1::Error::UnsupportedFeature, "no ICC profiles"),
            _ => {}
        }
    }
}

impl Dispatch<WpColorManagementOutputV1, Option<smithay::output::WeakOutput>> for Kalpa {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WpColorManagementOutputV1,
        request: wp_color_management_output_v1::Request,
        output: &Option<smithay::output::WeakOutput>,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_color_management_output_v1::Request::GetImageDescription { image_description } = request {
            let name = output.as_ref().and_then(|o| o.upgrade()).filter(|o| state.space.outputs().any(|x| x == o)).map(|o| o.name());
            let what = name.map(|n| match state.colour.screens.get(&n) {
                Some(s) if state.colour.shown.as_ref() == Some(&n) => s.description(),
                _ => Description::SDR,
            });
            make(image_description, init, what, true);
        }
    }
}

impl Dispatch<WpColorManagementSurfaceV1, Weak<WlSurface>> for Kalpa {
    fn request(
        _: &mut Self,
        _: &Client,
        o: &WpColorManagementSurfaceV1,
        request: wp_color_management_surface_v1::Request,
        surface: &Weak<WlSurface>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use wp_color_management_surface_v1::{Error, Request};
        let set = |to: Option<Description>| {
            let there = surface.upgrade().map(|s| with_states(&s, |d| d.cached_state.get::<Colours>().pending().0 = to));
            if there.is_err() {
                o.post_error(Error::Inert, "the surface is gone");
            }
        };
        match request {
            Request::SetImageDescription { image_description, render_intent } => {
                if render_intent != WEnum::Value(RenderIntent::Perceptual) {
                    return o.post_error(Error::RenderIntent, "only the perceptual intent");
                }
                match image_description.data::<Image>().and_then(|i| i.what) {
                    Some(d) => set(Some(d)),
                    None => o.post_error(Error::ImageDescription, "that image description isn't ready"),
                }
            }
            Request::UnsetImageDescription => set(None),
            _ => {}
        }
    }

    fn destroyed(_: &mut Self, _: ClientId, _: &WpColorManagementSurfaceV1, surface: &Weak<WlSurface>) {
        if let Ok(s) = surface.upgrade() {
            with_states(&s, |d| {
                d.cached_state.get::<Colours>().pending().0 = None;
                if let Some(m) = d.data_map.get::<Managed>() {
                    m.0.store(false, Ordering::Release);
                }
            });
        }
    }
}

impl Dispatch<WpColorManagementSurfaceFeedbackV1, Weak<WlSurface>> for Kalpa {
    fn request(
        state: &mut Self,
        _: &Client,
        f: &WpColorManagementSurfaceFeedbackV1,
        request: wp_color_management_surface_feedback_v1::Request,
        surface: &Weak<WlSurface>,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use wp_color_management_surface_feedback_v1::{Error, Request};
        match request {
            Request::GetPreferred { image_description } | Request::GetPreferredParametric { image_description } => {
                make(image_description, init, Some(state.preferred()), true);
                if surface.upgrade().is_err() {
                    f.post_error(Error::Inert, "the surface is gone");
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionCreatorParamsV1, Mutex<Params>> for Kalpa {
    fn request(
        _: &mut Self,
        _: &Client,
        o: &WpImageDescriptionCreatorParamsV1,
        request: wp_image_description_creator_params_v1::Request,
        params: &Mutex<Params>,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use wp_image_description_creator_params_v1::{Error, Request};
        let mut p = params.lock().unwrap();
        fn once<T>(o: &WpImageDescriptionCreatorParamsV1, slot: &mut Option<T>, to: T) {
            if slot.replace(to).is_some() {
                o.post_error(Error::AlreadySet, "that is set already");
            }
        }
        match request {
            Request::Create { image_description } => {
                let what = Description {
                    made_on: p.rest,
                    made_for: p.made_for,
                    max_cll: p.max_cll.unwrap_or(0),
                    max_fall: p.max_fall.unwrap_or(0),
                    ..Description::new(p.curve.unwrap_or(Curve::Sdr), p.wide.unwrap_or(false))
                };
                make(image_description, init, Some(what), false);
                if p.curve.is_none() || p.wide.is_none() {
                    o.post_error(Error::IncompleteSet, "a transfer function and primaries are needed");
                } else if p.max_cll.zip(p.max_fall).is_some_and(|(cll, fall)| fall > cll) {
                    o.post_error(Error::InvalidLuminance, "max_fall is above max_cll");
                }
            }
            Request::SetTfNamed { tf } => match tf {
                WEnum::Value(TransferFunction::Gamma22 | TransferFunction::Srgb | TransferFunction::CompoundPower24) => once(o, &mut p.curve, Curve::Sdr),
                WEnum::Value(TransferFunction::St2084Pq) => once(o, &mut p.curve, Curve::Pq),
                _ => o.post_error(Error::InvalidTf, "that transfer function isn't supported"),
            },
            Request::SetPrimariesNamed { primaries } => match primaries {
                WEnum::Value(Primaries::Srgb) => once(o, &mut p.wide, false),
                WEnum::Value(Primaries::Bt2020) => once(o, &mut p.wide, true),
                _ => o.post_error(Error::InvalidPrimariesNamed, "those primaries aren't supported"),
            },
            Request::SetMasteringDisplayPrimaries { r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y } => {
                once(o, &mut p.rest, [r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y])
            }
            Request::SetMasteringLuminance { min_lum, max_lum } => {
                if max_lum as u64 * 10_000 <= min_lum as u64 {
                    return o.post_error(Error::InvalidLuminance, "the brightest is below the darkest");
                }
                once(o, &mut p.made_for, (min_lum, max_lum))
            }
            Request::SetMaxCll { max_cll } => once(o, &mut p.max_cll, max_cll),
            Request::SetMaxFall { max_fall } => once(o, &mut p.max_fall, max_fall),
            Request::SetTfPower { .. } | Request::SetPrimaries { .. } | Request::SetLuminances { .. } => {
                o.post_error(Error::UnsupportedFeature, "not one of the supported features")
            }
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionV1, Image> for Kalpa {
    fn request(state: &mut Self, _: &Client, o: &WpImageDescriptionV1, request: wp_image_description_v1::Request, image: &Image, _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        use wp_image_description_v1::{Error, Request};
        if let Request::GetInformation { information } = request {
            let i = init.init(information, ());
            match (image.what, image.ours) {
                (Some(d), true) => {
                    describe(&i, &d);
                    // `done` destroys the object, which wayland-server is
                    // still creating here: it would panic.
                    state.lh.insert_idle(move |_| i.done());
                }
                (None, _) => o.post_error(Error::NotReady, "it isn't ready"),
                _ => o.post_error(Error::NoInformation, "the app made this one itself"),
            }
        }
    }
}

fn describe(i: &WpImageDescriptionInfoV1, d: &Description) {
    let p = if d.wide { BT2020 } else { BT709 };
    i.primaries(p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]);
    i.primaries_named(if d.wide { Primaries::Bt2020 } else { Primaries::Srgb });
    let (tf, min, max, white) = match d.curve {
        Curve::Sdr => (TransferFunction::Gamma22, 2000, 80, 80),
        Curve::Pq => (TransferFunction::St2084Pq, 50, 10_000, WHITE),
        Curve::Scrgb => (TransferFunction::ExtLinear, 0, 80, WHITE),
    };
    i.tf_named(tf);
    i.luminances(min, max, white);
    let t = d.made_on.unwrap_or(p);
    i.target_primaries(t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7]);
    let (min, max) = d.made_for.unwrap_or((min, max));
    i.target_luminance(min, max);
    if d.max_cll > 0 {
        i.target_max_cll(d.max_cll);
    }
    if d.max_fall > 0 {
        i.target_max_fall(d.max_fall);
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for Kalpa {
    fn request(_: &mut Self, _: &Client, _: &WpImageDescriptionInfoV1, _: wp_image_description_info_v1::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_needs_converting() {
        let hdr10 = Description::new(Curve::Pq, true);
        let scrgb = Description::new(Curve::Scrgb, false);
        assert_eq!(Mapping::new(&Description::SDR, Target::Sdr), Mapping::NONE);
        assert_eq!(Mapping::new(&hdr10, Target::Hdr), Mapping::NONE, "it may go straight to the screen");
        assert_ne!(Mapping::new(&hdr10, Target::Sdr), Mapping::NONE);
        assert_ne!(Mapping::new(&Description::SDR, Target::Hdr), Mapping::NONE);
        assert_ne!(Mapping::new(&scrgb, Target::Hdr), Mapping::NONE);
        assert_ne!(Mapping::new(&Description::new(Curve::Pq, false), Target::Hdr), Mapping::NONE, "PQ with ordinary colours");
        assert_eq!(Mapping::new(&scrgb, Target::Hdr).0, [2.0, 0.0, 1.0, 203.0]);
    }

    #[test]
    fn how_bright_a_picture_gets() {
        let d = Description::new(Curve::Pq, true);
        assert_eq!(d.peak(), 1000.0 / 203.0, "nothing said");
        assert_eq!(Description { made_for: Some((1, 4000)), ..d }.peak(), 4000.0 / 203.0);
        assert_eq!(Description { made_for: Some((1, 4000)), max_cll: 600, ..d }.peak(), 600.0 / 203.0);
        assert!(Description { max_cll: 5, ..d }.peak() > 1.0, "a game that says nonsense");
        assert_eq!(Description { max_cll: 65535, ..d }.peak(), 10_000.0 / 203.0);
    }

    #[test]
    fn the_same_description_has_the_same_number() {
        let d = Description::new(Curve::Pq, true);
        assert_eq!(d.identity(), Description::new(Curve::Pq, true).identity());
        assert_ne!(d.identity(), Description { max_cll: 600, ..d }.identity());
        assert_ne!(Description::SDR.identity() as u32, 0);
    }
}
