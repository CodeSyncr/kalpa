use crate::{
    engine::{Engine, KEY_HOME, KEY_QUICK, Mode, Out},
    find::{ALLY, LEGION, Model, Seen, ally_setup, layout},
    pad::*,
    settings::*,
    shared::Shared,
};

const DT: f32 = 0.004;

fn held(buttons: &[Button]) -> State {
    let mut s = State::default();
    buttons.iter().for_each(|b| s.set(*b, true));
    s
}

fn bits(buttons: &[Button]) -> u32 {
    buttons.iter().map(|b| b.bit()).sum()
}

fn gyro(mode: GyroAs, hold: Option<Button>) -> Active {
    Active { gyro: Gyro { mode, hold, ..Gyro::default() }, ..Active::default() }
}

/// `n` steps of the same thing: total motion, and the last step.
fn run(e: &mut Engine, s: &State, a: &Active, mode: Mode, n: usize) -> ((i32, i32), Out) {
    let mut sum = (0, 0);
    let mut out = Out::default();
    for _ in 0..n {
        out = e.step(s, a, mode, DT);
        sum = (sum.0 + out.motion.0, sum.1 + out.motion.1);
    }
    (sum, out)
}

#[test]
fn deck_events() {
    let mut s = State::default();
    let stick = (-32767, 32767);
    for (code, b) in [(0x130, Button::A), (0x133, Button::X), (0x134, Button::Y), (0x126, Button::Quick), (0x13c, Button::Home), (0x226, Button::L5), (0x225, Button::R4)] {
        assert_eq!(s.event(Layout::Deck, EV_KEY, code, 1, (0, 1)), Did::Changed);
        assert!(s.held(b), "{b:?}");
        s.event(Layout::Deck, EV_KEY, code, 0, (0, 1));
        assert_eq!(s.buttons, 0);
    }
    s.event(Layout::Deck, EV_ABS, abs::X, 32767, stick);
    s.event(Layout::Deck, EV_ABS, abs::RY, -32767, stick);
    assert_eq!((s.left, s.right), ((1.0, 0.0), (0.0, -1.0)));
    // Left is HAT2Y and right HAT2X, not the other way round.
    s.event(Layout::Deck, EV_ABS, abs::HAT2Y, 32767, (0, 32767));
    assert!(s.lt == 1.0 && s.rt == 0.0 && s.held(Button::Lt));
    s.event(Layout::Deck, EV_ABS, abs::HAT1X, 100, stick);
    assert!(s.rpad.is_some());
    s.event(Layout::Deck, EV_ABS, abs::HAT1X, 0, stick);
    assert!(s.rpad.is_none());
    s.event(Layout::DeckMotion, EV_ABS, abs::RY, 1600, (-32768, 32768));
    assert_eq!(s.gyro, [0.0, 100.0, 0.0]);
}

#[test]
fn ally_events() {
    // The Ally X counts its buttons: X is the third, and sticks start at 0.
    let mut s = State::default();
    s.event(Layout::AllyX, EV_KEY, 0x132, 1, (0, 1));
    s.event(Layout::AllyX, EV_KEY, 0x134, 1, (0, 1));
    s.event(Layout::AllyX, EV_ABS, abs::X, 65535, (0, 65535));
    s.event(Layout::AllyX, EV_ABS, abs::HAT0Y, -1, (-1, 1));
    assert_eq!(s.buttons, bits(&[Button::X, Button::Lb, Button::Up]));
    assert_eq!(s.left.0, 1.0);

    let mut s = State::default();
    s.event(Layout::AllyKeys, EV_KEY, KEY_F14, 1, (0, 1));
    s.event(Layout::AllyKeys, EV_KEY, KEY_PROG1, 1, (0, 1));
    assert_eq!(s.buttons, bits(&[Button::L4, Button::Quick]));
    // Volume up isn't ours; a long press is nobody's.
    assert_eq!(s.event(Layout::AllyKeys, EV_KEY, 115, 1, (0, 1)), Did::Pass(115, true));
    assert_eq!(s.event(Layout::AllyKeys, EV_KEY, KEY_F17, 1, (0, 1)), Did::Nothing);

    let [mode, back, end] = ally_setup().try_into().unwrap();
    assert_eq!(mode[..5], [0x5a, 0xd1, 1, 1, 1]);
    assert_eq!((back[4], back[5], back[7], back[27], back[29]), (44, 2, 0x18, 2, 0x10));
    assert_eq!(end[..4], [0x5a, 0xd1, 0x0f, 0x20]);
}

#[test]
fn legion_report() {
    let mut r = [0u8; 64];
    (r[0], r[2], r[18], r[20]) = (0x04, 0x74, 0x40, 0x80 | 0x04);
    // Half of full scale, turning
    r[58..60].copy_from_slice(&(-16384i16).to_be_bytes());
    let mut s = held(&[Button::A, Button::R4]);
    assert!(s.legion_report(&r));
    // A comes from the Xbox pad: the report must leave it be.
    assert_eq!(s.buttons, bits(&[Button::A, Button::Quick, Button::L4, Button::R5]));
    assert_eq!(s.gyro[1], 1000.0);
    assert!(!s.legion_report(&r[..20]));
    r[0] = 5;
    assert!(!s.legion_report(&r));
}

#[test]
fn only_the_handhelds_own() {
    let seen = |model, vendor, product, name: &str, removable, keys: &[u16]| layout(model, &Seen { vendor, product, name, removable, has_key: &|k| keys.contains(&k) });
    let pad = [BTN_SOUTH];
    assert_eq!(seen(Model::SteamDeck, 0x28de, 0x1205, "Steam Deck", false, &pad), Some(Layout::Deck));
    assert_eq!(seen(Model::SteamDeck, 0x28de, 0x1205, "Steam Deck Motion Sensors", false, &[]), Some(Layout::DeckMotion));
    // The mouse and keyboard it also has
    assert_eq!(seen(Model::SteamDeck, 0x28de, 0x1205, "Valve Software Steam Controller", false, &[30]), None);
    // An Ally's own pad, the same pad on a cable, and our own
    assert_eq!(seen(Model::RogAlly, 0x045e, 0x028e, "Microsoft X-Box 360 pad", false, &pad), Some(Layout::Xbox));
    assert_eq!(seen(Model::RogAlly, 0x045e, 0x028e, "Microsoft X-Box 360 pad", true, &pad), None);
    assert_eq!(seen(Model::RogAlly, 0x045e, 0x0b00, "Microsoft X-Box One Elite 2 pad", false, &pad), None);
    assert_eq!(seen(Model::RogAlly, 0x0b05, ALLY[1], "", false, &pad), Some(Layout::AllyX));
    assert_eq!(seen(Model::RogAlly, 0x0b05, ALLY[0], "", false, &[KEY_PROG1]), Some(Layout::AllyKeys));
    assert_eq!(seen(Model::LegionGo, 0x17ef, LEGION[0], "", false, &pad), Some(Layout::Xbox));
    assert_eq!(seen(Model::Other, 0x28de, 0x1205, "Steam Deck", false, &pad), None);
}

#[test]
fn buttons_and_remaps() {
    let mut e = Engine::default();
    let mut a = Active::default();
    let s = held(&[Button::A, Button::L4, Button::R6]);
    e.step(&State::default(), &a, Mode::Game, DT);
    // Unmapped, L4 is the pad's own back button, and R6 nothing.
    assert_eq!(e.step(&s, &a, Mode::Game, DT).buttons, bits(&[Button::A, Button::L4]));
    a.buttons.insert(Button::L4, Target::Pad(Button::B));
    a.buttons.insert(Button::R6, Target::parse("key-e").unwrap());
    let o = e.step(&s, &a, Mode::Game, DT);
    assert_eq!(o.buttons, bits(&[Button::A, Button::B]));
    assert_eq!(o.keys.into_iter().collect::<Vec<_>>(), [18]);
    a.buttons.insert(Button::L4, Target::Pad(Button::Rt));
    assert_eq!(e.step(&s, &a, Mode::Game, DT).rt, 1.0);
    // Kalpa's own two never reach the game.
    let o = e.step(&held(&[Button::Home, Button::Quick]), &a, Mode::Game, DT);
    assert_eq!((o.buttons, o.keys.into_iter().collect::<Vec<_>>()), (0, vec![KEY_HOME, KEY_QUICK]));
}

#[test]
fn gyro_as_mouse() {
    let mut e = Engine::default();
    let a = gyro(GyroAs::Mouse, Some(Button::Lt));
    e.step(&State::default(), &a, Mode::Game, DT);
    let mut s = held(&[]);
    // Turning right and tipping the top away, a quarter of a second at 40°/s
    s.gyro = [-40.0, -40.0, 0.0];
    assert_eq!(run(&mut e, &s, &a, Mode::Game, 62).0, (0, 0), "not held");
    assert!(!e.moving(&s, &a));
    s.set(Button::Lt, true);
    let ((x, y), o) = run(&mut e, &s, &a, Mode::Game, 62);
    assert!((135..=142).contains(&x) && y == x, "{x} {y}");
    assert!(e.moving(&s, &a) && o.right == (0.0, 0.0));
    let mut flipped = a.clone();
    flipped.gyro.invert_y = true;
    flipped.gyro.sensitivity = 2.0;
    let ((x, y), _) = run(&mut e, &s, &flipped, Mode::Game, 62);
    assert!((270..=284).contains(&x) && (y + x).abs() <= 2, "{x} {y}");
}

#[test]
fn gyro_as_stick() {
    let mut e = Engine::default();
    let a = gyro(GyroAs::Stick, None);
    let mut s = State { right: (0.5, 0.0), gyro: [0.0, -30.0, 0.0], ..State::default() };
    let (motion, o) = run(&mut e, &s, &a, Mode::Game, 3);
    assert!((o.right.0 - 0.75).abs() < 0.01 && motion == (0, 0), "{o:?}");
    s.gyro[1] = -500.0;
    assert_eq!(run(&mut e, &s, &a, Mode::Game, 1).1.right.0, 1.0);
}

#[test]
fn gyro_drift_goes_when_still() {
    let mut e = Engine::default();
    let a = gyro(GyroAs::Mouse, None);
    let drift = State { gyro: [0.0, 1.2, 0.0], ..State::default() };
    let first = run(&mut e, &drift, &a, Mode::Game, 250).0.0;
    assert!(first < -10, "{first}");
    run(&mut e, &drift, &a, Mode::Game, 250);
    let later = run(&mut e, &drift, &a, Mode::Game, 250).0.0;
    assert!(later.abs() <= 1, "{later}");
    // A slow, steady turn by hand isn't drift.
    let mut e = Engine::default();
    let slow = State { gyro: [0.0, 8.0, 0.0], ..State::default() };
    run(&mut e, &slow, &a, Mode::Game, 750);
    let still_turns = run(&mut e, &slow, &a, Mode::Game, 250).0.0;
    assert!(still_turns < -100, "{still_turns}");
}

#[test]
fn desktop_mouse() {
    let mut e = Engine::default();
    let a = Active::default();
    let mut s = State { right: (1.0, 0.0), ..State::default() };
    let ((x, y), o) = run(&mut e, &s, &a, Mode::Desktop, 250);
    assert!((1095..=1105).contains(&x) && y == 0, "{x}");
    assert_eq!((o.buttons, o.right), (0, (0.0, 0.0)), "the pad is quiet");
    assert!(e.moving(&s, &a));
    // Inside the dead zone nothing moves, and the daemon may sleep.
    s.right = (0.1, -0.1);
    assert_eq!(run(&mut e, &s, &a, Mode::Desktop, 250).0, (0, 0));
    assert!(!e.moving(&s, &a));
    // Stick down scrolls down.
    s.left = (0.0, 1.0);
    assert!(run(&mut e, &s, &a, Mode::Desktop, 5).1.wheel.1 < 0);
    let o = e.step(&held(&[Button::Rt, Button::Up, Button::B]), &a, Mode::Desktop, DT);
    assert_eq!(o.keys.into_iter().collect::<Vec<_>>(), [1, 103, 0x110]);
}

#[test]
fn trackpad_moves_by_the_way_it_went() {
    let mut e = Engine::default();
    let a = Active::default();
    let at = |x, y| State { rpad: Some((x, y)), ..State::default() };
    // Touching down far from the middle must not jump.
    assert_eq!(e.step(&at(0.8, 0.8), &a, Mode::Game, DT).motion, (0, 0));
    // A tenth of the pad left, a twentieth up; a fraction may wait for the next step.
    let (x, y) = e.step(&at(0.6, 0.9), &a, Mode::Game, DT).motion;
    assert!((-90..=-89).contains(&x) && (-45..=-44).contains(&y), "{x} {y}");
    e.step(&State::default(), &a, Mode::Game, DT);
    assert_eq!(e.step(&at(-0.5, 0.0), &a, Mode::Game, DT).motion, (0, 0));
}

#[test]
fn menu_on_the_desktop() {
    let mut e = Engine::default();
    let a = Active::default();
    let menu = held(&[Button::Menu]);
    // A tap: Super+Space, let go by itself
    run(&mut e, &menu, &a, Mode::Desktop, 20);
    let o = e.step(&State::default(), &a, Mode::Desktop, DT);
    assert_eq!(o.keys.into_iter().collect::<Vec<_>>(), [57, 125]);
    assert!(e.moving(&State::default(), &a));
    assert!(run(&mut e, &State::default(), &a, Mode::Desktop, 20).1.keys.is_empty());
    // A long press: a gamepad, which must not see the Menu that did it.
    let (_, o) = run(&mut e, &menu, &a, Mode::Desktop, 200);
    assert_eq!((o.buttons, o.keys.len()), (0, 0));
    run(&mut e, &State::default(), &a, Mode::Desktop, 1);
    assert_eq!(e.step(&held(&[Button::A, Button::Menu]), &a, Mode::Desktop, DT).buttons, bits(&[Button::A, Button::Menu]));
    run(&mut e, &State::default(), &a, Mode::Desktop, 1);
    // And back; the next switch of session starts over.
    run(&mut e, &menu, &a, Mode::Desktop, 200);
    run(&mut e, &State::default(), &a, Mode::Desktop, 1);
    assert_eq!(e.step(&held(&[Button::A]), &a, Mode::Desktop, DT).buttons, 0);
}

#[test]
fn a_held_button_does_not_cross_modes() {
    let mut e = Engine::default();
    let a = Active::default();
    let s = held(&[Button::A]);
    assert!(e.step(&s, &a, Mode::Desktop, DT).keys.contains(&28));
    let o = e.step(&s, &a, Mode::Game, DT);
    assert_eq!((o.buttons, o.keys.len()), (0, 0));
    e.step(&State::default(), &a, Mode::Game, DT);
    assert_eq!(e.step(&s, &a, Mode::Game, DT).buttons, Button::A.bit());
}

#[test]
fn the_button_that_closes_the_overlay() {
    let mut e = Engine::default();
    let game = Active { buttons: [(Button::B, Target::Pad(Button::X))].into(), ..Active::default() };
    let menu = Active { menu: true, ..Active::default() };
    let b = held(&[Button::B]);
    assert_eq!(run(&mut e, &State::default(), &menu, Mode::Game, 1).1.buttons, 0);
    assert_eq!(run(&mut e, &b, &menu, Mode::Game, 2).1.buttons, bits(&[Button::B]));
    assert_eq!(run(&mut e, &b, &game, Mode::Game, 2).1.buttons, 0, "not X, until pressed again");
    run(&mut e, &State::default(), &game, Mode::Game, 1);
    assert_eq!(run(&mut e, &b, &game, Mode::Game, 1).1.buttons, bits(&[Button::X]));
    // Nothing happens between closing it and the next press: that one counts.
    run(&mut e, &State::default(), &menu, Mode::Game, 1);
    assert_eq!(run(&mut e, &b, &game, Mode::Game, 1).1.buttons, bits(&[Button::X]), "a new press");
    run(&mut e, &State::default(), &game, Mode::Game, 1);
    assert_eq!(run(&mut e, &b, &game, Mode::Desktop, 1).1.keys, [1].into(), "nor when the mode changes");
}

#[test]
fn settings_per_game() {
    let dir = std::env::temp_dir().join(format!("kalpa-pad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.toml");
    let mut s = Shared {
        model: Model::SteamDeck,
        mode: Mode::Game,
        game: String::new(),
        settings: Settings::load(&path),
        path: path.clone(),
        connected: true,
        menu: None,
    };
    s.set_button("l4", "a").unwrap();
    s.set_gyro("mouse", "lt", 1.5, false, true).unwrap();
    assert!(s.own_profile(true).is_err(), "no game yet");
    s.set_game("steam:620").unwrap();
    s.own_profile(true).unwrap();
    s.set_button("l4", "l4").unwrap();
    s.set_button("r4", "key-e").unwrap();
    assert_eq!(s.active().target(Button::L4), Target::Pad(Button::L4), "undoes the default's");
    assert_eq!(s.active().gyro.mode, GyroAs::Mouse, "from the default");
    s.set_game("").unwrap();
    assert_eq!(s.active().target(Button::L4), Target::Pad(Button::A));
    assert_eq!(s.active().target(Button::R4), Target::Pad(Button::R4));
    assert_eq!(Settings::load(&path), s.settings);

    // In the library and under the overlay A is A.
    s.set_button("a", "key-x").unwrap();
    s.set_gyro("mouse", "", 1.0, false, false).unwrap();
    let plain = Active { menu: true, ..Active::default() };
    assert_eq!(s.in_force(), plain, "no game: the library");
    s.set_game("app:tv").unwrap();
    assert_eq!(s.in_force().target(Button::A), Target::Key(45));
    s.menu(true);
    assert_eq!(s.in_force(), plain);
    let all = serde_json::to_value(s.everything()).unwrap();
    assert_eq!((&all["buttons"]["a"], &all["gyro"]["as"], &all["extra"][0]), (&"key-x".into(), &"mouse".into(), &"l4".into()), "but it shows what is set");
    s.menu = Some(std::time::Instant::now());
    assert_eq!(s.in_force(), s.active(), "whoever opened it is gone");
    s.menu(true);
    s.menu(false);
    assert_eq!(s.in_force(), s.active());
    (s.mode, s.game) = (Mode::Desktop, String::new());
    assert_eq!(s.in_force(), s.active(), "a game in a window on the desktop");

    for (b, t) in [("home", "a"), ("lt", "a"), ("l4", "home"), ("l4", "rm -rf"), ("l9", "a")] {
        assert!(s.set_button(b, t).is_err(), "{b} {t}");
    }
    for (m, h, v) in [("on", "", 1.0), ("mouse", "home", 1.0), ("mouse", "", 0.0), ("mouse", "", f64::NAN)] {
        assert!(s.set_gyro(m, h, v, false, false).is_err(), "{m} {h} {v}");
    }
    assert!(s.set_mode("tv").is_err() && s.set_game("a\nb").is_err());
    assert_eq!(Settings::load(&path), s.settings, "what is refused changes nothing");

    std::fs::write(&path, "default = 3").unwrap();
    assert_eq!(Settings::load(&path), Settings::default());
    assert!(path.with_extension("toml.bad").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}
