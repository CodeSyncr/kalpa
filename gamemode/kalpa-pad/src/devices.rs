//! The devices: the handheld's own, which we take for ourselves, and the
//! gamepad, mouse and keyboard we make from them.

use crate::{
    engine::{Engine, Out},
    find::{self, Model},
    pad::{Button, Did, Layout, State},
    settings::Target,
    shared::Shared,
};
use evdev::{
    AbsInfo, AbsoluteAxisCode as Abs, AttributeSet, BusType, Device, EventSummary, FFEffect, FFEffectCode, FFEffectData, InputEvent, InputId,
    KeyCode, RelativeAxisCode as Rel, UInputCode, UinputAbsSetup,
    uinput::VirtualDevice,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{self, Read},
    os::fd::{AsRawFd, RawFd},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// While something moves
const TICK: Duration = Duration::from_millis(4);
/// How often to look for devices that came or went
const SCAN: Duration = Duration::from_secs(1);
/// The Ally's pad leaves the bus for a moment when it wakes; a game must not
/// see its gamepad go. After this long it is gone.
const GONE: Duration = Duration::from_secs(15);
const TRIGGER_MAX: i32 = 1023;

struct Source {
    path: PathBuf,
    layout: Layout,
    dev: Device,
    ranges: HashMap<u16, (i32, i32)>,
}

/// The Ally's gyro
struct Iio {
    dir: PathBuf,
    /// Degrees per second in one count
    scale: f32,
}

struct Devices {
    root: PathBuf,
    model: Model,
    sources: Vec<Source>,
    /// Nodes that aren't ours, so that each is looked at once
    others: HashSet<PathBuf>,
    legion: Option<(PathBuf, File)>,
    iio: Option<Iio>,
    /// Ally hidraw nodes already set up
    set_up: HashSet<PathBuf>,
    gyro_on: bool,
}

fn nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: plain fcntl calls on a descriptor the caller holds open.
    let done = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
    };
    if done { Ok(()) } else { Err(io::Error::last_os_error()) }
}

fn entries(dir: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn read(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// Does the USB port it hangs on say a person can unplug it?
fn removable(event: &Path) -> bool {
    let Some(name) = event.file_name() else { return false };
    let Ok(dir) = std::fs::canonicalize(Path::new("/sys/class/input").join(name)) else { return false };
    dir.ancestors().find(|d| d.join("idVendor").exists()).and_then(|d| read(d.join("removable"))).as_deref() == Some("removable")
}

/// hidraw nodes of `vendor`: product, USB interface, /dev path
fn hidraws(vendor: u16) -> Vec<(u16, u8, PathBuf)> {
    let one = |d: PathBuf| {
        let uevent = read(d.join("device/uevent"))?;
        // HID_ID=0003:000017EF:00006182
        let mut id = uevent.lines().find_map(|l| l.strip_prefix("HID_ID="))?.split(':').skip(1).map(|n| u32::from_str_radix(n, 16).ok());
        if id.next()?? != vendor as u32 {
            return None;
        }
        let product = id.next()?? as u16;
        let device = std::fs::canonicalize(d.join("device")).ok()?;
        let interface = device.parent()?.file_name()?.to_str()?.rsplit('.').next()?.parse().ok()?;
        Some((product, interface, Path::new("/dev").join(d.file_name()?)))
    };
    entries("/sys/class/hidraw").into_iter().filter_map(one).collect()
}

impl Devices {
    fn scan(&mut self, gyro: bool) {
        if self.model == Model::Other {
            return;
        }
        let nodes: Vec<PathBuf> =
            entries("/dev/input").into_iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("event"))).collect();
        self.others.retain(|p| nodes.contains(p));
        for path in nodes {
            if self.others.contains(&path) || self.sources.iter().any(|s| s.path == path) {
                continue;
            }
            match self.open(&path, gyro) {
                Ok(Some(s)) => {
                    eprintln!("kalpa-pad: {} ({:?})", s.dev.name().unwrap_or("?"), s.layout);
                    self.sources.push(s);
                }
                Ok(None) => {
                    self.others.insert(path);
                }
                // udev may not be done with it: look again next time.
                Err(e) => eprintln!("kalpa-pad: {}: {e}", path.display()),
            }
        }
        match self.model {
            Model::RogAlly => {
                self.ally_setup();
                if self.iio.is_none() {
                    self.iio = self.find_iio();
                }
            }
            Model::LegionGo if self.legion.is_none() => {
                let node = hidraws(find::LENOVO).into_iter().find(|(p, i, _)| find::LEGION.contains(p) && *i == 2);
                if let Some((_, _, path)) = node {
                    self.legion_set("mode", "xinput");
                    match File::open(&path).and_then(|f| nonblocking(f.as_raw_fd()).map(|()| f)) {
                        Ok(f) => self.legion = Some((path, f)),
                        Err(e) => eprintln!("kalpa-pad: {}: {e}", path.display()),
                    }
                }
            }
            _ => {}
        }
        if gyro != self.gyro_on {
            self.gyro_on = gyro;
            if self.model == Model::LegionGo {
                self.legion_set("right_handle/imu_enabled", if gyro { "true" } else { "false" });
            }
            // The Deck's stays off until someone reads it.
            if !gyro {
                self.sources.retain(|s| s.layout != Layout::DeckMotion);
            }
            self.others.clear();
        }
    }

    fn open(&self, path: &Path, gyro: bool) -> io::Result<Option<Source>> {
        let mut dev = Device::open(path)?;
        let id = dev.input_id();
        let layout = {
            let keys = dev.supported_keys();
            find::layout(
                self.model,
                &find::Seen {
                    vendor: id.vendor(),
                    product: id.product(),
                    name: dev.name().unwrap_or(""),
                    removable: removable(path),
                    has_key: &|k| keys.is_some_and(|s| s.contains(KeyCode(k))),
                },
            )
        };
        let Some(layout) = layout.filter(|l| gyro || *l != Layout::DeckMotion) else { return Ok(None) };
        if layout == Layout::Deck {
            // Else it types and moves the mouse by itself, and reports nothing.
            if let Err(e) = std::fs::write("/sys/module/hid_steam/parameters/lizard_mode", "N") {
                eprintln!("kalpa-pad: lizard_mode: {e}");
            }
        }
        dev.set_nonblocking(true)?;
        dev.grab()?;
        let ranges = dev.get_absinfo()?.map(|(a, i)| (a.0, (i.minimum(), i.maximum()))).collect();
        Ok(Some(Source { path: path.into(), layout, dev, ranges }))
    }

    fn ally_setup(&mut self) {
        let nodes = hidraws(find::ASUS);
        self.set_up.retain(|p| nodes.iter().any(|(_, _, n)| n == p));
        for (product, interface, path) in nodes {
            if !find::ALLY.contains(&product) || interface != 2 || !self.set_up.insert(path.clone()) {
                continue;
            }
            let sent = File::options().read(true).write(true).open(&path).and_then(|f| {
                for mut r in find::ally_setup() {
                    // HIDIOCSFEATURE(64)
                    let request = 0xC000_4806u32 | (r.len() as u32) << 16;
                    // SAFETY: the request's length is the buffer's.
                    if unsafe { libc::ioctl(f.as_raw_fd(), request as _, r.as_mut_ptr()) } < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(())
            });
            if let Err(e) = sent {
                eprintln!("kalpa-pad: back buttons: {}: {e}", path.display());
            }
        }
    }

    fn find_iio(&self) -> Option<Iio> {
        let dir = entries(self.root.join("sys/bus/iio/devices")).into_iter().find(|d| read(d.join("name")).as_deref() == Some("bmi323-imu"))?;
        let _ = std::fs::write(dir.join("in_anglvel_sampling_frequency"), "200");
        let scale: f32 = read(dir.join("in_anglvel_scale"))?.parse().ok()?;
        Some(Iio { dir, scale: scale.to_degrees() })
    }

    /// A setting of hid-lenovo-go's, on whichever of its interfaces has it
    fn legion_set(&self, attribute: &str, value: &str) {
        for d in entries("/sys/bus/hid/drivers/hid-lenovo-go") {
            let p = d.join(attribute);
            if p.exists()
                && let Err(e) = std::fs::write(&p, value)
            {
                eprintln!("kalpa-pad: {}: {e}", p.display());
            }
        }
    }

    fn has_pad(&self) -> bool {
        self.sources.iter().any(|s| s.layout.is_pad())
    }

    /// Everything the devices have to say, one report at a time: a press and
    /// its release may both be waiting. Devices that are gone are dropped.
    fn read(&mut self, state: &mut State, each: &mut dyn FnMut(&State, &[(u16, bool)])) {
        let mut pass = Vec::new();
        let before = self.sources.len();
        self.sources.retain_mut(|s| {
            loop {
                match s.dev.fetch_events() {
                    Ok(events) => {
                        for e in events {
                            if e.event_type() == evdev::EventType::SYNCHRONIZATION {
                                each(state, &pass);
                                pass.clear();
                                continue;
                            }
                            let range = s.ranges.get(&e.code()).copied().unwrap_or((0, 1));
                            if let Did::Pass(code, down) = state.event(s.layout, e.event_type().0, e.code(), e.value(), range) {
                                pass.push((code, down));
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        eprintln!("kalpa-pad: {}: {e}", s.path.display());
                        return false;
                    }
                }
            }
        });
        let mut lost = self.sources.len() != before;
        if let Some((path, f)) = &mut self.legion {
            let mut report = [0; 64];
            loop {
                match f.read(&mut report) {
                    Ok(n) if n > 0 => {
                        if state.legion_report(&report[..n]) {
                            each(state, &[]);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    _ => {
                        eprintln!("kalpa-pad: {}: gone", path.display());
                        self.legion = None;
                        lost = true;
                        break;
                    }
                }
            }
        }
        // Nothing stays pressed on a device that is gone.
        if lost {
            *state = State::default();
        }
    }

    fn read_iio(&mut self, state: &mut State) {
        let Some(iio) = &self.iio else { return };
        let axis = |a: &str| read(iio.dir.join(format!("in_anglvel_{a}_raw"))).and_then(|v| v.parse::<f32>().ok()).map(|v| v * iio.scale);
        // As the chip lies in the Ally: its z points into the screen's bottom edge.
        match (axis("x"), axis("y"), axis("z")) {
            (Some(x), Some(y), Some(z)) => state.gyro = [x, -z, y],
            _ => {
                self.iio = None;
                state.gyro = [0.0; 3];
            }
        }
    }
}

/// The gamepad games see: an Xbox Elite 2, laid out as the xpad driver does,
/// because games know it and it has four back buttons.
struct Pad {
    dev: VirtualDevice,
    sent: HashMap<(u16, u16), i32>,
    effects: BTreeMap<u32, FFEffectData>,
    /// The same effects on the real pads, once uploaded
    playing: BTreeMap<u32, Vec<FFEffect>>,
}

const PAD_BUTTONS: &[(Button, KeyCode)] = &[
    (Button::A, KeyCode::BTN_SOUTH),
    (Button::B, KeyCode::BTN_EAST),
    (Button::X, KeyCode::BTN_NORTH),
    (Button::Y, KeyCode::BTN_WEST),
    (Button::Lb, KeyCode::BTN_TL),
    (Button::Rb, KeyCode::BTN_TR),
    (Button::View, KeyCode::BTN_SELECT),
    (Button::Menu, KeyCode::BTN_START),
    (Button::Guide, KeyCode::BTN_MODE),
    (Button::Ls, KeyCode::BTN_THUMBL),
    (Button::Rs, KeyCode::BTN_THUMBR),
    // BTN_GRIPL, BTN_GRIPR, BTN_GRIPL2, BTN_GRIPR2
    (Button::L4, KeyCode(0x224)),
    (Button::R4, KeyCode(0x225)),
    (Button::L5, KeyCode(0x226)),
    (Button::R5, KeyCode(0x227)),
];

impl Pad {
    fn new() -> io::Result<Pad> {
        let axis = |a, min, max, flat| UinputAbsSetup::new(a, AbsInfo::new(0, min, max, 0, flat, 0));
        let mut b = VirtualDevice::builder()?
            .name("Microsoft X-Box One Elite 2 pad")
            .input_id(InputId::new(BusType::BUS_USB, 0x045e, 0x0b00, 0x0511))
            .with_keys(&AttributeSet::from_iter(PAD_BUTTONS.iter().map(|(_, k)| *k)))?
            .with_ff(&AttributeSet::from_iter([FFEffectCode::FF_RUMBLE]))?
            .with_ff_effects_max(16);
        for a in [Abs::ABS_X, Abs::ABS_Y, Abs::ABS_RX, Abs::ABS_RY] {
            b = b.with_absolute_axis(&axis(a, -32768, 32767, 128))?;
        }
        for a in [Abs::ABS_Z, Abs::ABS_RZ] {
            b = b.with_absolute_axis(&axis(a, 0, TRIGGER_MAX, 0))?;
        }
        for a in [Abs::ABS_HAT0X, Abs::ABS_HAT0Y] {
            b = b.with_absolute_axis(&axis(a, -1, 1, 0))?;
        }
        let dev = b.build()?;
        nonblocking(dev.as_raw_fd())?;
        Ok(Pad { dev, sent: HashMap::new(), effects: BTreeMap::new(), playing: BTreeMap::new() })
    }

    fn send(&mut self, o: &Out) -> io::Result<()> {
        let stick = |v: f32| (v * 32767.0).round() as i32;
        let trigger = |v: f32| (v * TRIGGER_MAX as f32).round() as i32;
        let held = |b: Button| (o.buttons & b.bit() != 0) as i32;
        let mut now: Vec<(u16, u16, i32)> = PAD_BUTTONS.iter().map(|(b, k)| (evdev::EventType::KEY.0, k.0, held(*b))).collect();
        now.extend(
            [
                (Abs::ABS_X, stick(o.left.0)),
                (Abs::ABS_Y, stick(o.left.1)),
                (Abs::ABS_RX, stick(o.right.0)),
                (Abs::ABS_RY, stick(o.right.1)),
                (Abs::ABS_Z, trigger(o.lt)),
                (Abs::ABS_RZ, trigger(o.rt)),
                (Abs::ABS_HAT0X, held(Button::Right) - held(Button::Left)),
                (Abs::ABS_HAT0Y, held(Button::Down) - held(Button::Up)),
            ]
            .map(|(a, v)| (evdev::EventType::ABSOLUTE.0, a.0, v)),
        );
        let events: Vec<InputEvent> =
            now.into_iter().filter(|&(t, c, v)| self.sent.insert((t, c), v).unwrap_or(0) != v).map(|(t, c, v)| InputEvent::new(t, c, v)).collect();
        if events.is_empty() { Ok(()) } else { self.dev.emit(&events) }
    }

    /// Rumble from the game goes on to the real pads.
    fn rumble(&mut self, sources: &mut [Source]) -> io::Result<()> {
        let events: Vec<InputEvent> = match self.dev.fetch_events() {
            Ok(e) => e.collect(),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) => return Err(e),
        };
        for e in events {
            match e.destructure() {
                EventSummary::UInput(e, UInputCode::UI_FF_UPLOAD, ..) => {
                    let up = self.dev.process_ff_upload(e)?;
                    let id = up.effect_id() as u32;
                    let data = up.effect();
                    self.playing.remove(&id);
                    self.effects.insert(id, data);
                }
                EventSummary::UInput(e, UInputCode::UI_FF_ERASE, ..) => {
                    let id = self.dev.process_ff_erase(e)?.effect_id();
                    self.playing.remove(&id);
                    self.effects.remove(&id);
                }
                // The whole pad's strength is the game's business only through its effects.
                EventSummary::ForceFeedback(_, FFEffectCode::FF_GAIN | FFEffectCode::FF_AUTOCENTER, _) => {}
                EventSummary::ForceFeedback(_, id, count) => {
                    let id = id.0 as u32;
                    if count > 0 && !self.playing.contains_key(&id) {
                        let Some(data) = self.effects.get(&id) else { continue };
                        let on = sources.iter_mut().filter(|s| s.layout.is_pad() && s.dev.supported_ff().is_some());
                        self.playing.insert(id, on.filter_map(|s| s.dev.upload_ff_effect(*data).ok()).collect());
                    }
                    for effect in self.playing.get_mut(&id).into_iter().flatten() {
                        // The pad may just have gone; the next read notices.
                        let _ = if count > 0 { effect.play(count) } else { effect.stop() };
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// The mouse and keyboard
struct Desk {
    dev: VirtualDevice,
    held: std::collections::BTreeSet<u16>,
    notch: (i32, i32),
}

impl Desk {
    fn new() -> io::Result<Desk> {
        // Every ordinary key, for those the Ally's keyboard passes on
        let keys = (1..=247).chain(Target::all_keys()).map(KeyCode);
        let rel = [Rel::REL_X, Rel::REL_Y, Rel::REL_WHEEL, Rel::REL_HWHEEL, Rel::REL_WHEEL_HI_RES, Rel::REL_HWHEEL_HI_RES];
        let dev = VirtualDevice::builder()?
            .name("Kalpa controller mouse and keys")
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0, 0, 1))
            .with_keys(&AttributeSet::from_iter(keys))?
            .with_relative_axes(&AttributeSet::from_iter(rel))?
            .build()?;
        Ok(Desk { dev, held: Default::default(), notch: (0, 0) })
    }

    fn send(&mut self, o: &Out, pass: &[(u16, bool)]) -> io::Result<()> {
        let key = |c: u16, down: bool| InputEvent::new(evdev::EventType::KEY.0, c, down as i32);
        let rel = |a: Rel, v: i32| InputEvent::new(evdev::EventType::RELATIVE.0, a.0, v);
        let mut events: Vec<InputEvent> = self.held.difference(&o.keys).map(|c| key(*c, false)).collect();
        events.extend(o.keys.difference(&self.held).map(|c| key(*c, true)));
        events.extend(pass.iter().map(|(c, down)| key(*c, *down)));
        self.held.clone_from(&o.keys);
        for (a, v) in [(Rel::REL_X, o.motion.0), (Rel::REL_Y, o.motion.1), (Rel::REL_HWHEEL_HI_RES, o.wheel.0), (Rel::REL_WHEEL_HI_RES, o.wheel.1)] {
            if v != 0 {
                events.push(rel(a, v));
            }
        }
        for (a, sum, v) in [(Rel::REL_HWHEEL, &mut self.notch.0, o.wheel.0), (Rel::REL_WHEEL, &mut self.notch.1, o.wheel.1)] {
            *sum += v;
            if *sum / 120 != 0 {
                events.push(rel(a, *sum / 120));
                *sum %= 120;
            }
        }
        if events.is_empty() { Ok(()) } else { self.dev.emit(&events) }
    }
}

pub fn run(root: PathBuf, shared: Arc<Mutex<Shared>>) -> io::Result<()> {
    let model = shared.lock().unwrap_or_else(|e| e.into_inner()).model;
    let mut devices = Devices {
        root,
        model,
        sources: Vec::new(),
        others: HashSet::new(),
        legion: None,
        iio: None,
        set_up: HashSet::new(),
        gyro_on: false,
    };
    let mut out: Option<(Pad, Desk)> = None;
    let mut engine = Engine::default();
    let mut state = State::default();
    let (mut last, mut scanned, mut had_pad) = (Instant::now(), None::<Instant>, Instant::now());
    let mut wait = Duration::ZERO;
    loop {
        let mut fds: Vec<libc::pollfd> = devices
            .sources
            .iter()
            .map(|s| s.dev.as_raw_fd())
            .chain(devices.legion.iter().map(|(_, f)| f.as_raw_fd()))
            .chain(out.iter().map(|(p, _)| p.dev.as_raw_fd()))
            .map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })
            .collect();
        // SAFETY: the pointer and length are the vector's.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, wait.as_millis() as _) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }

        let (mode, active) = {
            let s = shared.lock().unwrap_or_else(|e| e.into_inner());
            (s.mode, s.in_force())
        };
        if scanned.is_none_or(|t| t.elapsed() >= SCAN) {
            scanned = Some(Instant::now());
            devices.scan(engine.uses_gyro(&active));
            let connected = devices.has_pad();
            shared.lock().unwrap_or_else(|e| e.into_inner()).connected = connected;
            if connected {
                had_pad = Instant::now();
                if out.is_none() {
                    out = Some((Pad::new()?, Desk::new()?));
                }
            } else if out.is_some() && had_pad.elapsed() > GONE {
                out = None;
            }
        }

        if engine.uses_gyro(&active) {
            devices.read_iio(&mut state);
        }
        let mut sent = Ok(());
        let mut step = |state: &State, pass: &[(u16, bool)]| {
            // After a rest the time since the last step says nothing about this one.
            let dt = last.elapsed().as_secs_f32().min(0.02);
            last = Instant::now();
            let o = engine.step(state, &active, mode, dt);
            if let Some((pad, desk)) = &mut out
                && sent.is_ok()
            {
                sent = pad.send(&o).and_then(|()| desk.send(&o, pass));
            }
        };
        devices.read(&mut state, &mut step);
        // Once more: sticks and the gyro go on, a device may be gone, the mode may be new.
        step(&state, &[]);
        sent?;
        if let Some((pad, _)) = &mut out {
            pad.rumble(&mut devices.sources)?;
        }
        wait = if engine.moving(&state, &active) || engine.uses_gyro(&active) && devices.iio.is_some() { TICK } else { SCAN };
    }
}
