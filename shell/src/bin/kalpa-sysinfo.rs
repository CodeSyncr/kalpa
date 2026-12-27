//! kalpa-sysinfo, System Info: everything about this machine's hardware and
//! software, section by section, and a plain-text report to save or share.
//! It shows the Settings window under its own name. `kalpa-sysinfo
//! [--section ID]`, `kalpa-sysinfo --report` prints the report.

use kalpa_shell::{
    hwinfo::{self, Group},
    platform::spawn,
    store, sysinfo, Icons, Section, SettingAction, SettingGroup, SettingRow, SettingsWindow,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

type Reader = fn() -> Vec<Group>;

fn overview() -> Vec<Group> {
    let first = |groups: Vec<Group>| groups.into_iter().flat_map(|g| g.rows).next().map(|(_, v)| v).unwrap_or_default();
    let storage = hwinfo::storage().into_iter().next().and_then(|g| g.rows.into_iter().next()).map(|(_, v)| v).unwrap_or_default();
    let screen = sysinfo::screens().into_iter().next().map(|(c, m)| format!("{} · {m}", sysinfo::screen_name(&c))).unwrap_or_else(|| "None connected".into());
    let (kernel, _) = sysinfo::uname();
    vec![
        Group {
            title: "THIS COMPUTER".into(),
            rows: vec![
                ("Processor".into(), sysinfo::processor()),
                ("Memory".into(), sysinfo::memory_size()),
                ("Graphics".into(), first(hwinfo::graphics())),
                ("Screen".into(), screen),
                ("Storage".into(), storage),
            ],
            note: String::new(),
        },
        Group {
            title: "SOFTWARE".into(),
            rows: vec![
                ("Kernel".into(), format!("Linux {kernel}")),
                ("Up for".into(), sysinfo::human_duration(sysinfo::uptime())),
            ],
            note: String::new(),
        },
    ]
}

const SECTIONS: [(&str, &str, Reader); 12] = [
    ("overview", "Overview", overview),
    ("processor", "Processor", hwinfo::processor),
    ("memory", "Memory", hwinfo::memory),
    ("graphics", "Graphics & Screens", hwinfo::graphics),
    ("storage", "Storage", hwinfo::storage),
    ("network", "Network", hwinfo::network),
    ("usb", "USB", hwinfo::usb),
    ("pci", "PCI", hwinfo::pci),
    ("sound", "Sound", hwinfo::audio),
    ("input", "Input", hwinfo::input),
    ("firmware", "Firmware & Security", hwinfo::firmware),
    ("software", "Software", hwinfo::software),
];

/// Each section's tile in the sidebar, in the order of SECTIONS.
const TILES: [u32; 12] = [
    0x8E8E93,
    0x5E6AD8,
    0x2FA36B,
    0x3D8BF5,
    0x8E8E93,
    0x3D8BF5,
    0xF59E3B,
    0x22AFA3,
    0xEB5B8C,
    0x8E8E93,
    0xEE5852,
    0x9A6BE0,
];

fn rgb(c: u32) -> slint::Color {
    slint::Color::from_argb_u8(255, (c >> 16) as u8, (c >> 8) as u8, c as u8)
}

struct State {
    section: usize,
    message: String,
    saved: Option<PathBuf>,
}

fn report_text() -> String {
    let list: Vec<(&str, Reader)> = SECTIONS.iter().skip(1).map(|(_, n, f)| (*n, *f)).collect();
    hwinfo::report(&list)
}

fn build(ui: &SettingsWindow, st: &State) {
    let icons = ui.global::<Icons>();
    let (id, name, read) = SECTIONS[st.section];
    ui.set_heading(name.into());
    ui.set_hero(id == "overview");
    if id == "overview" {
        ui.set_hero_title(hwinfo::model().into());
        let os = sysinfo::os_release();
        let build = os.get("IMAGE_VERSION").cloned().unwrap_or_default();
        let built = chrono::NaiveDate::parse_from_str(build.get(..8).unwrap_or(""), "%Y%m%d").ok();
        let name = os.get("NAME").cloned().unwrap_or_else(|| "Kalpa OS".into());
        ui.set_hero_subtitle(match built {
            Some(d) => format!("{name} · Preview {}", d.format("%-d %B %Y")).into(),
            None => format!("{name} · Preview").into(),
        });
    }
    let mut groups: Vec<SettingGroup> = read()
        .into_iter()
        .map(|g| SettingGroup {
            title: sysinfo::sentence_case(&g.title).into(),
            note: g.note.into(),
            rows: ModelRc::new(VecModel::from(
                g.rows
                    .into_iter()
                    .map(|(l, v)| SettingRow { label: l.into(), value: v.into(), ..Default::default() })
                    .collect::<Vec<_>>(),
            )),
            actions: ModelRc::default(),
        })
        .collect();
    // The report, from any section.
    let mut actions = vec![SettingAction { id: "save".into(), label: "Save report".into(), icon: icons.get_save(), primary: true, danger: false }];
    if st.saved.is_some() {
        actions.push(SettingAction { id: "open".into(), label: "Open report".into(), icon: icons.get_doc_text(), primary: false, danger: false });
    }
    groups.push(SettingGroup {
        title: "REPORT".into(),
        note: "A text file with every section, to keep or send to someone helping you".into(),
        rows: ModelRc::default(),
        actions: ModelRc::new(VecModel::from(actions)),
    });
    ui.set_groups(ModelRc::new(VecModel::from(groups)));
    ui.set_message(st.message.clone().into());
}

fn save_report() -> std::io::Result<PathBuf> {
    let dir = store::home().join("Documents");
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(format!("System report {}.txt", chrono::Local::now().format("%Y-%m-%d %H.%M")));
    store::write_atomic(&p, report_text().as_bytes())?;
    Ok(p)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("kalpa-sysinfo {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--report") {
        print!("{}", report_text());
        return;
    }
    if let Err(e) = run(&args) {
        eprintln!("kalpa-sysinfo: {e}");
        std::process::exit(1);
    }
}

fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let ui = SettingsWindow::new()?;
    slint::set_xdg_app_id("org.kalpa.sysinfo")?;
    ui.set_app_title("System Info".into());
    let icons = ui.global::<Icons>();
    let section_icons: [SharedString; 12] = [
        icons.get_info(),
        icons.get_chip(),
        icons.get_grid(),
        icons.get_display(),
        icons.get_drive(),
        icons.get_wifi(),
        icons.get_wired(),
        icons.get_list(),
        icons.get_volume(),
        icons.get_keyboard(),
        icons.get_power(),
        icons.get_gear(),
    ];
    let sections = Rc::new(VecModel::from(
        SECTIONS
            .iter()
            .zip(section_icons)
            .enumerate()
            .map(|(k, ((_, n, _), i))| Section { name: (*n).into(), icon: i, tile: rgb(TILES[k % TILES.len()]), hidden: false })
            .collect::<Vec<_>>(),
    ));
    ui.set_sections(sections.clone().into());
    ui.on_search(move |q| {
        let q = q.trim().to_lowercase();
        for (k, (_, name, _)) in SECTIONS.iter().enumerate() {
            if let Some(mut s) = sections.row_data(k) {
                let hidden = !q.is_empty() && !name.to_lowercase().contains(&q);
                if s.hidden != hidden {
                    s.hidden = hidden;
                    sections.set_row_data(k, s);
                }
            }
        }
    });
    let start = args
        .iter()
        .position(|a| a == "--section")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| SECTIONS.iter().position(|(id, _, _)| id == s))
        .unwrap_or(0);
    let st = Rc::new(RefCell::new(State { section: start, message: String::new(), saved: None }));
    ui.set_current(start as i32);
    build(&ui, &st.borrow());
    {
        let (h, st) = (ui.as_weak(), st.clone());
        ui.on_pick(move |i| {
            let Some(ui) = h.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.section = (i.max(0) as usize).min(SECTIONS.len() - 1);
            s.message.clear();
            build(&ui, &s);
        });
    }
    {
        let (h, st) = (ui.as_weak(), st.clone());
        ui.on_action(move |id| {
            let Some(ui) = h.upgrade() else { return };
            let mut s = st.borrow_mut();
            match id.as_str() {
                "save" => match save_report() {
                    Ok(p) => {
                        s.message = format!("Saved to Documents as “{}”.", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                        s.saved = Some(p);
                    }
                    Err(e) => s.message = format!("Couldn't save the report: {e}"),
                },
                "open" => {
                    if let Some(p) = &s.saved {
                        let q = p.to_string_lossy().replace('\'', r"'\''");
                        spawn(&format!("kalpa-text '{q}'"));
                    }
                }
                _ => {}
            }
            build(&ui, &s);
        });
    }
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        let _ = slint::quit_event_loop();
    });
    ui.run()?;
    Ok(())
}
