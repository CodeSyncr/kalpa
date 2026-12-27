//! The daemon with real kernel input devices: fake handheld controls made
//! with uinput, and what a game and the compositor would read. It needs
//! Linux, root, /dev/uinput and a bus to stand in for the system bus:
//!
//!     dbus-run-session -- sh -c 'DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS \
//!         cargo test --test uinput -- --ignored --test-threads 1 --nocapture'
#![cfg(target_os = "linux")]

use evdev::{
    AbsInfo, AbsoluteAxisCode as Abs, AttributeSet, BusType, Device, EventSummary, FFEffectCode, FFEffectData, FFEffectKind, FFReplay, FFTrigger,
    InputEvent, InputId, KeyCode, UInputCode, UinputAbsSetup,
    uinput::VirtualDevice,
};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};

const KEY: u16 = 1;
const REL: u16 = 2;
const ABS: u16 = 3;
const PAD: &str = "Microsoft X-Box One Elite 2 pad";
const DESK: &str = "Kalpa controller mouse and keys";

struct Daemon(Child, PathBuf);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

fn daemon(files: &[(&str, &str)]) -> Daemon {
    let root = std::env::temp_dir().join(format!("kalpa-pad-root-{}", std::process::id()));
    for (f, text) in files {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let child = Command::new(env!("CARGO_BIN_EXE_kalpa-pad"))
        .args(["daemon", "--root"])
        .arg(&root)
        .arg("--settings")
        .arg(root.join("settings.toml"))
        .spawn()
        .unwrap();
    Daemon(child, root)
}

fn call(method: &str, args: &(impl serde::Serialize + zbus::zvariant::DynamicType)) -> zbus::Result<()> {
    const NAME: &str = "in.kalpa.Controller1";
    let done = zbus::block_on(async {
        zbus::Connection::system().await?.call_method(Some(NAME), "/in/kalpa/Controller1", Some(NAME), method, args).await.map(|_| ())
    });
    // Until the daemon takes another look
    std::thread::sleep(Duration::from_millis(1100));
    done
}

fn mode(m: &str) {
    assert!(Command::new(env!("CARGO_BIN_EXE_kalpa-pad")).args(["mode", m]).status().unwrap().success());
    std::thread::sleep(Duration::from_millis(1100));
}

fn fake(name: &str, vendor: u16, product: u16, keys: &[u16], axes: &[(u16, i32, i32)], rumble: bool) -> VirtualDevice {
    let mut b = VirtualDevice::builder().unwrap().name(name).input_id(InputId::new(BusType::BUS_USB, vendor, product, 1));
    if !keys.is_empty() {
        b = b.with_keys(&AttributeSet::from_iter(keys.iter().map(|k| KeyCode(*k)))).unwrap();
    }
    for (a, min, max) in axes {
        b = b.with_absolute_axis(&UinputAbsSetup::new(Abs(*a), AbsInfo::new(0, *min, *max, 0, 0, 0))).unwrap();
    }
    if rumble {
        b = b.with_ff(&AttributeSet::from_iter([FFEffectCode::FF_RUMBLE])).unwrap().with_ff_effects_max(4);
    }
    b.build().unwrap()
}

fn deck() -> VirtualDevice {
    let keys: Vec<u16> = (0x130..=0x13e).chain(0x220..=0x227).chain([0x121, 0x122, 0x126]).collect();
    let axes: Vec<(u16, i32, i32)> = [0, 1, 3, 4, 0x10, 0x11, 0x12, 0x13].map(|a| (a, -32767, 32767)).into_iter().chain([(0x14, 0, 32767), (0x15, 0, 32767)]).collect();
    fake("Steam Deck", 0x28de, 0x1205, &keys, &axes, true)
}

fn event(d: &mut VirtualDevice, kind: u16, code: u16, value: i32) {
    d.emit(&[InputEvent::new(kind, code, value)]).unwrap();
}

fn find(name: &str) -> Option<(PathBuf, Device)> {
    evdev::enumerate().find(|(_, d)| d.name() == Some(name)).map(|(p, d)| {
        d.set_nonblocking(true).unwrap();
        (p, d)
    })
}

fn wait_for(name: &str) -> (PathBuf, Device) {
    let start = Instant::now();
    loop {
        if let Some(d) = find(name) {
            return d;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "no {name:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Everything read in `time`, but for the syncs
fn read(d: &mut Device, time: Duration) -> Vec<(u16, u16, i32)> {
    let start = Instant::now();
    let mut out = Vec::new();
    while start.elapsed() < time {
        if let Ok(events) = d.fetch_events() {
            out.extend(events.filter(|e| e.event_type().0 != 0).map(|e| (e.event_type().0, e.code(), e.value())));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    out
}

fn soon(d: &mut Device) -> Vec<(u16, u16, i32)> {
    read(d, Duration::from_millis(60))
}

fn sum(events: &[(u16, u16, i32)], kind: u16, code: u16) -> i32 {
    events.iter().filter(|e| (e.0, e.1) == (kind, code)).map(|e| e.2).sum()
}

fn wakeups(pid: u32) -> u64 {
    // The loop is the main thread; zbus has its own.
    let s = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/status")).unwrap();
    s.lines().find_map(|l| l.strip_prefix("voluntary_ctxt_switches:")).unwrap().trim().parse().unwrap()
}

fn steam_deck_dmi() -> [(&'static str, &'static str); 2] {
    [("sys/class/dmi/id/sys_vendor", "Valve\n"), ("sys/class/dmi/id/product_name", "Jupiter\n")]
}

#[test]
#[ignore = "needs root and /dev/uinput"]
fn steam_deck() {
    let mut own = deck();
    let mut motion = fake("Steam Deck Motion Sensors", 0x28de, 0x1205, &[], &[(3, -32768, 32767), (4, -32768, 32767), (5, -32768, 32767)], false);
    // Someone else's pad, plugged in
    let mut other = fake("Microsoft X-Box 360 pad", 0x045e, 0x028e, &[0x130], &[(0, -32768, 32767)], false);
    std::thread::sleep(Duration::from_millis(300));
    let (_, mut raw) = wait_for("Steam Deck");
    let d = daemon(&steam_deck_dmi());
    let (pad_path, mut pad) = wait_for(PAD);
    let (_, mut desk) = wait_for(DESK);
    let id = pad.input_id();
    assert_eq!((id.vendor(), id.product()), (0x045e, 0x0b00));

    // On the desktop: a mouse, and a quiet gamepad
    std::thread::sleep(Duration::from_millis(200));
    event(&mut own, ABS, 3, 32767);
    let e = read(&mut desk, Duration::from_secs(1));
    let moved = sum(&e, REL, 0);
    println!("desktop: the stick moved the pointer {moved} counts in a second");
    assert!((950..=1150).contains(&moved), "{moved}");
    event(&mut own, ABS, 3, 0);
    event(&mut own, KEY, 0x130, 1);
    event(&mut own, KEY, 0x130, 0);
    assert_eq!(soon(&mut desk).iter().filter(|e| e.0 == KEY).copied().collect::<Vec<_>>(), [(KEY, 28, 1), (KEY, 28, 0)]);
    assert_eq!(soon(&mut pad), []);

    // In a game: a gamepad, and only one
    call("SetGame", &("steam:620",)).unwrap();
    mode("game");
    soon(&mut desk);
    soon(&mut raw);
    event(&mut own, KEY, 0x133, 1);
    event(&mut own, KEY, 0x224, 1);
    event(&mut own, KEY, 0x220, 1);
    event(&mut own, ABS, 1, -32767);
    event(&mut own, ABS, 0x15, 32767);
    let e = soon(&mut pad);
    for want in [(KEY, 0x133, 1), (KEY, 0x224, 1), (ABS, 0x11, -1), (ABS, 1, -32767), (ABS, 2, 1023)] {
        assert!(e.contains(&want), "{want:?} in {e:?}");
    }
    assert_eq!(soon(&mut raw), [], "the real one is ours alone");
    assert_eq!(soon(&mut desk), []);
    // Kalpa's buttons go to Kalpa.
    event(&mut own, KEY, 0x13c, 1);
    event(&mut own, KEY, 0x126, 1);
    assert_eq!(soon(&mut desk), [(KEY, 184, 1), (KEY, 185, 1)]);
    assert_eq!(soon(&mut pad), []);
    let mut theirs = wait_for("Microsoft X-Box 360 pad").1;
    event(&mut other, KEY, 0x130, 1);
    assert_eq!(soon(&mut theirs), [(KEY, 0x130, 1)], "a pad on a cable is left alone");

    // Unplugged with buttons down: they come up, and the gamepad stays.
    drop(own);
    let e = read(&mut pad, Duration::from_millis(300));
    for want in [(KEY, 0x133, 0), (KEY, 0x224, 0), (ABS, 0x11, 0), (ABS, 2, 0)] {
        assert!(e.contains(&want), "{want:?} in {e:?}");
    }
    assert_eq!(soon(&mut desk), [(KEY, 184, 0), (KEY, 185, 0)]);
    let mut own = deck();
    std::thread::sleep(Duration::from_millis(1300));
    event(&mut own, KEY, 0x131, 1);
    event(&mut own, KEY, 0x131, 0);
    assert_eq!(soon(&mut pad), [(KEY, 0x131, 1), (KEY, 0x131, 0)], "the same gamepad, after it came back");
    assert_eq!(wait_for(PAD).0, pad_path);

    // A back button as a key
    call("SetButton", &("r5", "key-e")).unwrap();
    event(&mut own, KEY, 0x227, 1);
    event(&mut own, KEY, 0x227, 0);
    assert_eq!(soon(&mut desk), [(KEY, 18, 1), (KEY, 18, 0)]);
    assert_eq!(soon(&mut pad), []);
    assert!(call("SetButton", &("home", "a")).is_err());

    // Turning right at 45°/s for a second, holding L2
    call("SetGyro", &("mouse", "lt", 1.0f64, false, false)).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    soon(&mut desk);
    event(&mut motion, ABS, 4, -45 * 16);
    assert_eq!(soon(&mut desk), [], "L2 isn't held");
    event(&mut own, ABS, 0x15, 32767);
    let moved = sum(&read(&mut desk, Duration::from_secs(1)), REL, 0);
    println!("gyro: 45 degrees to the right moved the pointer {moved} counts");
    assert!((580..=680).contains(&moved), "{moved}");
    call("SetGyro", &("stick", "lt", 1.0f64, false, false)).unwrap();
    let e = read(&mut pad, Duration::from_millis(100));
    drop(e);
    assert_eq!(pad.get_abs_state().unwrap()[3].value, (45.0f32 / 120.0 * 32767.0).round() as i32);
    call("SetGyro", &("off", "", 1.0f64, false, false)).unwrap();
    event(&mut own, ABS, 0x15, 0);

    // How long from a press to the game's gamepad
    soon(&mut pad);
    let mut times: Vec<Duration> = (0..400)
        .map(|i| {
            let start = Instant::now();
            event(&mut own, KEY, 0x130, (i + 1) % 2);
            while pad.fetch_events().is_err() {
                assert!(start.elapsed() < Duration::from_secs(1));
                std::hint::spin_loop();
            }
            let t = start.elapsed();
            std::thread::sleep(Duration::from_millis(2));
            t
        })
        .collect();
    times.sort();
    println!("latency: median {:?}, 99th percentile {:?}", times[200], times[396]);
    assert!(times[200] < Duration::from_millis(1));

    // Nothing to do, nothing done
    std::thread::sleep(Duration::from_millis(1100));
    let before = wakeups(d.0.id());
    std::thread::sleep(Duration::from_secs(5));
    let woken = wakeups(d.0.id()) - before;
    println!("idle: woke {woken} times in 5 s");
    assert!(woken <= 15, "{woken}");
}

#[test]
#[ignore = "needs root and /dev/uinput"]
fn rumble() {
    let mut own = deck();
    std::thread::sleep(Duration::from_millis(300));
    let _d = daemon(&steam_deck_dmi());
    let (_, mut pad) = wait_for(PAD);
    // The kernel side of the fake pad: note what it is asked to play.
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        loop {
            let events: Vec<InputEvent> = own.fetch_events().unwrap().collect();
            for e in events {
                match e.destructure() {
                    EventSummary::UInput(e, UInputCode::UI_FF_UPLOAD, ..) => {
                        let _ = tell.send(format!("{:?}", own.process_ff_upload(e).unwrap().effect().kind));
                    }
                    EventSummary::UInput(e, UInputCode::UI_FF_ERASE, ..) => {
                        own.process_ff_erase(e).unwrap();
                        let _ = tell.send("erase".into());
                    }
                    EventSummary::ForceFeedback(_, _, v) => {
                        let _ = tell.send(format!("play {v}"));
                    }
                    _ => {}
                }
            }
        }
    });
    let next = || told.recv_timeout(Duration::from_secs(2)).unwrap();
    let data = FFEffectData {
        direction: 0,
        trigger: FFTrigger::default(),
        replay: FFReplay { length: 500, delay: 0 },
        kind: FFEffectKind::Rumble { strong_magnitude: 0x8000, weak_magnitude: 0x4000 },
    };
    let mut effect = pad.upload_ff_effect(data).unwrap();
    effect.play(1).unwrap();
    let asked = next();
    assert!(asked.contains("32768") && asked.contains("16384"), "{asked}");
    assert_eq!(next(), "play 1");
    effect.stop().unwrap();
    assert_eq!(next(), "play 0");
    drop(effect);
    // The kernel stops an effect before it erases it, on both pads.
    assert!((0..4).any(|_| next() == "erase"));
    println!("rumble: reached the real pad, and stopped");
}

#[test]
#[ignore = "needs root and /dev/uinput"]
fn rog_ally() {
    let mut own = fake("Microsoft X-Box 360 pad", 0x045e, 0x028e, &[0x130, 0x131], &[(0, -32768, 32767), (2, 0, 255)], false);
    let mut keys = fake("Asus Keyboard", 0x0b05, 0x1abe, &[148, 184, 185, 186, 187, 115], &[], false);
    std::thread::sleep(Duration::from_millis(300));
    let iio = "sys/bus/iio/devices/iio:device0/";
    let file = |f: &str| format!("{iio}{f}");
    let files = [
        ("sys/class/dmi/id/sys_vendor".to_string(), "ASUSTeK COMPUTER INC."),
        ("sys/class/dmi/id/board_name".to_string(), "RC71L"),
        (file("name"), "bmi323-imu"),
        // 2000°/s in 16 bits, in radians, as the driver has it
        (file("in_anglvel_scale"), "0.001065"),
        (file("in_anglvel_x_raw"), "0"),
        (file("in_anglvel_y_raw"), "0"),
        (file("in_anglvel_z_raw"), "737"),
    ];
    let d = daemon(&files.iter().map(|(f, t)| (f.as_str(), *t)).collect::<Vec<_>>());
    let (_, mut pad) = wait_for(PAD);
    let (_, mut desk) = wait_for(DESK);
    call("SetGame", &("steam:620",)).unwrap();
    mode("game");
    event(&mut keys, KEY, 184, 1);
    event(&mut own, ABS, 2, 255);
    let e = soon(&mut pad);
    assert!(e.contains(&(KEY, 0x224, 1)) && e.contains(&(ABS, 2, 1023)), "{e:?}");
    // Armoury Crate, and volume up, which only passes through
    soon(&mut desk);
    event(&mut keys, KEY, 148, 1);
    event(&mut keys, KEY, 115, 1);
    let e = soon(&mut desk);
    assert!(e.contains(&(KEY, 185, 1)) && e.contains(&(KEY, 115, 1)), "{e:?}");
    // 737 counts are 45°/s about the chip's z, which is right on the screen.
    call("SetGyro", &("mouse", "", 1.0f64, false, false)).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    soon(&mut desk);
    let moved = sum(&read(&mut desk, Duration::from_secs(1)), REL, 0);
    println!("ally gyro: 45 degrees moved the pointer {moved} counts");
    assert!((580..=680).contains(&moved), "{moved}");
    assert_eq!(std::fs::read_to_string(Path::new(&d.1).join(file("in_anglvel_sampling_frequency"))).unwrap(), "200");
}
