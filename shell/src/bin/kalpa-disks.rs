//! kalpa-disks, Disks: each drive, a map of its partitions, what each is
//! for and how full it is. Read-only: erasing and formatting come later.

use kalpa_shell::{
    diskinfo::{self, Disk},
    platform::spawn,
    sysinfo::human_size,
    DiskItem, DisksWindow, PartCard, Span,
};
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc};

/// System, checks, data, startup, other: the Dawn palette.
const PALETTE: [u32; 5] = [0x2F6B4F, 0x8FBFA3, 0x5B8EC4, 0xD99A2B, 0x6B4E8C];

fn paint(i: usize) -> Color {
    Color::from_argb_encoded(0xFF000000 | PALETTE[i.min(PALETTE.len() - 1)])
}

struct State {
    disks: Vec<Disk>,
    current: usize,
    slot: Option<String>,
}

fn build(ui: &DisksWindow, st: &State) {
    ui.set_disks(ModelRc::new(VecModel::from(
        st.disks
            .iter()
            .map(|d| DiskItem { name: if d.model.is_empty() { format!("{} disk", human_size(d.size)) } else { d.model.clone() }.into(), detail: d.dev.clone().into() })
            .collect::<Vec<_>>(),
    )));
    let Some(d) = st.disks.get(st.current) else {
        ui.set_heading("No disks".into());
        ui.set_subheading("Kalpa didn't find any drives.".into());
        ui.set_spans(ModelRc::default());
        ui.set_parts(ModelRc::default());
        return;
    };
    ui.set_heading(if d.model.is_empty() { format!("{} {}", human_size(d.size), d.kind.to_lowercase()) } else { d.model.clone() }.into());
    ui.set_subheading(format!("{} · {} · {} · /dev/{}", human_size(d.size), d.kind, d.table, d.dev).into());

    let total = d.size.max(1) as f32;
    let mut spans = Vec::new();
    // Cards in disk order, free space between them.
    let mut cards: Vec<(u64, PartCard)> = Vec::new();
    for p in &d.parts {
        let role = diskinfo::role(p, st.slot.as_deref());
        spans.push(Span { x: p.start as f32 / total, w: p.size as f32 / total, paint: paint(role.colour), free: false });
        let mut facts = vec![format!("/dev/{}", p.dev)];
        if !p.fs.is_empty() {
            facts.push(diskinfo::fs_name(&p.fs));
        }
        if !p.label.is_empty() && p.label != p.name {
            facts.push(format!("label “{}”", p.label));
        }
        if !p.mount.is_empty() {
            facts.push(format!("at {}", p.mount));
        }
        let (used, used_text) = match p.used {
            Some((t, free)) if t > 0 => {
                let u = t.saturating_sub(free);
                (u as f32 / t as f32, format!("{} used · {} free", human_size(u), human_size(free)))
            }
            _ => (-1.0, String::new()),
        };
        cards.push((
            p.start,
            PartCard {
                title: role.title.into(),
                detail: role.detail.into(),
                facts: facts.join(" · ").into(),
                size: human_size(p.size).into(),
                paint: paint(role.colour),
                used,
                used_text: used_text.into(),
                // /usr is Kalpa's own and read-only; Files can still show it.
                mount: p.mount.clone().into(),
                free: false,
            },
        ));
    }
    for (start, size) in diskinfo::free_space(d) {
        spans.push(Span { x: start as f32 / total, w: size as f32 / total, paint: Color::default(), free: true });
        cards.push((
            start,
            PartCard {
                title: "Free space".into(),
                detail: "Not part of any partition".into(),
                facts: "".into(),
                size: human_size(size).into(),
                paint: Color::default(),
                used: -1.0,
                used_text: "".into(),
                mount: "".into(),
                free: true,
            },
        ));
    }
    cards.sort_by_key(|(s, _)| *s);
    ui.set_spans(ModelRc::new(VecModel::from(spans)));
    ui.set_parts(ModelRc::new(VecModel::from(cards.into_iter().map(|(_, c)| c).collect::<Vec<_>>())));
    ui.set_message(
        if d.parts.iter().any(|p| p.name.starts_with("kalpa-usr-")) {
            "This is Kalpa's own disk. Its system slots are signed and read-only, so Disks only shows them. Erasing and formatting other drives will come later."
        } else {
            "Disks shows what is on this drive. Erasing and formatting will come later."
        }
        .into(),
    );
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-disks {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-disks: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = DisksWindow::new()?;
    slint::set_xdg_app_id("org.kalpa.disks")?;
    let st = Rc::new(RefCell::new(State { disks: diskinfo::disks(), current: 0, slot: diskinfo::running_slot() }));
    build(&ui, &st.borrow());
    {
        let (h, st) = (ui.as_weak(), st.clone());
        ui.on_pick(move |i| {
            let Some(ui) = h.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.current = i.max(0) as usize;
            build(&ui, &s);
        });
    }
    {
        let (h, st) = (ui.as_weak(), st.clone());
        ui.on_reload(move || {
            let Some(ui) = h.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.disks = diskinfo::disks();
            s.current = s.current.min(s.disks.len().saturating_sub(1));
            ui.set_current(s.current as i32);
            build(&ui, &s);
        });
    }
    ui.on_open(|path| {
        let q = path.replace('\'', r"'\''");
        spawn(&format!("kalpa-files '{q}'"));
    });
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        let _ = slint::quit_event_loop();
    });
    ui.run()?;
    Ok(())
}
