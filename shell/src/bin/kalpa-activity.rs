//! kalpa-activity, Activity: running processes and how busy the processor,
//! memory, disks and network are. Samples /proc every two seconds.

use kalpa_shell::{
    apps, kit,
    procs::{self, Proc, Totals},
    sysinfo, ActivityWindow, ProcRow, Stat,
};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(2);
const HISTORY: usize = 60;

/// A process with its share of the processor since the last sample.
struct Row {
    p: Proc,
    name: String,
    user: String,
    /// Percent of one core; can pass 100 with several threads busy.
    cpu: f64,
}

struct State {
    me: u32,
    users: HashMap<u32, String>,
    apps: Vec<apps::DesktopApp>,
    prev_ticks: HashMap<i32, u64>,
    prev_totals: Totals,
    prev_at: Instant,
    rows: Vec<Row>,
    cpu: VecDeque<f64>,
    mem: VecDeque<f64>,
    disk: VecDeque<f64>,
    net: VecDeque<f64>,
    last_cpu: f64,
    last_disk: (f64, f64),
    last_net: (f64, f64),
    sort: i32,
    desc: bool,
    scope: i32,
    query: String,
    selected: i32,
    note: String,
}

fn push(h: &mut VecDeque<f64>, v: f64) {
    if h.len() == HISTORY {
        h.pop_front();
    }
    h.push_back(v);
}

fn rate(b: f64) -> String {
    format!("{}/s", sysinfo::human_size(b.max(0.0) as u64))
}

impl State {
    fn sample(&mut self) {
        let now = Instant::now();
        let secs = now.duration_since(self.prev_at).as_secs_f64().max(0.001);
        let hz = procs::ticks_per_second();
        let t = procs::totals();
        let first = self.prev_totals.cpu_all == 0;

        let all = t.cpu_all.saturating_sub(self.prev_totals.cpu_all);
        self.last_cpu = if first || all == 0 { 0.0 } else { t.cpu_busy.saturating_sub(self.prev_totals.cpu_busy) as f64 / all as f64 * 100.0 };
        if !first {
            self.last_disk = (
                t.read_bytes.saturating_sub(self.prev_totals.read_bytes) as f64 / secs,
                t.written_bytes.saturating_sub(self.prev_totals.written_bytes) as f64 / secs,
            );
            self.last_net = (
                t.rx_bytes.saturating_sub(self.prev_totals.rx_bytes) as f64 / secs,
                t.tx_bytes.saturating_sub(self.prev_totals.tx_bytes) as f64 / secs,
            );
        }
        let (total, avail) = sysinfo::memory();
        push(&mut self.cpu, self.last_cpu);
        push(&mut self.mem, total.saturating_sub(avail) as f64);
        push(&mut self.disk, self.last_disk.0 + self.last_disk.1);
        push(&mut self.net, self.last_net.0 + self.last_net.1);

        let list = procs::list();
        let mut ticks = HashMap::with_capacity(list.len());
        self.rows = list
            .into_iter()
            .map(|p| {
                ticks.insert(p.pid, p.ticks);
                let cpu = match self.prev_ticks.get(&p.pid) {
                    Some(&before) if !first => p.ticks.saturating_sub(before) as f64 / hz / secs * 100.0,
                    _ => 0.0,
                };
                let name = procs::friendly(&p, &self.apps);
                let user = self.users.get(&p.uid).cloned().unwrap_or_else(|| p.uid.to_string());
                Row { p, name, user, cpu }
            })
            .collect();
        self.prev_ticks = ticks;
        self.prev_totals = t;
        self.prev_at = now;
        if self.selected > 0 && !self.rows.iter().any(|r| r.p.pid == self.selected) {
            self.selected = -1;
        }
    }

    /// The rows to show: filtered by scope and search, sorted.
    fn shown(&self) -> Vec<&Row> {
        let q = self.query.trim().to_lowercase();
        let mut v: Vec<&Row> = self
            .rows
            .iter()
            .filter(|r| !r.p.is_kernel())
            .filter(|r| self.scope == 1 || r.p.uid == self.me)
            .filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q) || r.p.cmd.to_lowercase().contains(&q) || r.p.pid.to_string() == q)
            .collect();
        v.sort_by(|a, b| {
            let o = match self.sort {
                0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                1 => a.cpu.total_cmp(&b.cpu),
                2 => a.p.rss.cmp(&b.p.rss),
                3 => a.p.threads.cmp(&b.p.threads),
                4 => a.p.pid.cmp(&b.p.pid),
                _ => a.user.cmp(&b.user),
            };
            let o = if self.desc { o.reverse() } else { o };
            o.then(a.p.pid.cmp(&b.p.pid))
        });
        v
    }
}

fn stat(values: &VecDeque<f64>, max: f64, value: String, detail: String) -> Stat {
    let v: Vec<f64> = values.iter().copied().collect();
    let (line, area) = kit::graph_path(&v, max);
    Stat { value: value.into(), detail: detail.into(), line: line.into(), area: area.into() }
}

fn refresh(ui: &ActivityWindow, s: &State) {
    let t = s.prev_totals;
    ui.set_cpu(stat(&s.cpu, 100.0, format!("{:.0}%", s.last_cpu), format!("{} core{}", t.cpus, if t.cpus == 1 { "" } else { "s" })));
    let (total, avail) = sysinfo::memory();
    let used = total.saturating_sub(avail);
    ui.set_mem(stat(&s.mem, total as f64, sysinfo::human_size(used), format!("of {} · {} free", sysinfo::human_size(total), sysinfo::human_size(avail))));
    let disk_max = s.disk.iter().copied().fold(1.0e6, f64::max);
    ui.set_disk(stat(&s.disk, disk_max, rate(s.last_disk.0 + s.last_disk.1), format!("Read {} · Write {}", rate(s.last_disk.0), rate(s.last_disk.1))));
    let net_max = s.net.iter().copied().fold(1.0e5, f64::max);
    ui.set_net(stat(&s.net, net_max, rate(s.last_net.0 + s.last_net.1), format!("In {} · Out {}", rate(s.last_net.0), rate(s.last_net.1))));

    let shown = s.shown();
    let rows: Vec<ProcRow> = shown
        .iter()
        .map(|r| ProcRow {
            pid: r.p.pid,
            name: r.name.clone().into(),
            detail: if r.name != r.p.program() { r.p.program().into() } else { "".into() },
            cpu: format!("{:.1}", r.cpu).into(),
            load: (r.cpu / 100.0) as f32,
            mem: sysinfo::human_size(r.p.rss).into(),
            threads: r.p.threads.to_string().into(),
            user: r.user.clone().into(),
        })
        .collect();
    let count = s.rows.iter().filter(|r| !r.p.is_kernel()).count();
    ui.set_summary(format!("{count} processes · up {}", sysinfo::human_duration(sysinfo::uptime())).into());
    ui.set_rows(ModelRc::new(VecModel::from(rows)));
    ui.set_selected(s.selected);
    ui.set_selected_name(s.rows.iter().find(|r| r.p.pid == s.selected).map(|r| r.name.clone()).unwrap_or_default().into());
    ui.set_sort_col(s.sort);
    ui.set_sort_desc(s.desc);
    ui.set_note(
        if !s.note.is_empty() {
            s.note.clone()
        } else if s.query.trim().is_empty() {
            format!("Showing {} of {}", shown.len(), count)
        } else {
            format!("{} found", shown.len())
        }
        .into(),
    );
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-activity {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-activity: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = ActivityWindow::new()?;
    slint::set_xdg_app_id("org.kalpa.activity")?;
    let st = Rc::new(RefCell::new(State {
        me: unsafe { libc::getuid() },
        users: procs::users(),
        apps: apps::load(),
        prev_ticks: HashMap::new(),
        prev_totals: Totals::default(),
        prev_at: Instant::now(),
        rows: Vec::new(),
        cpu: VecDeque::new(),
        mem: VecDeque::new(),
        disk: VecDeque::new(),
        net: VecDeque::new(),
        last_cpu: 0.0,
        last_disk: (0.0, 0.0),
        last_net: (0.0, 0.0),
        sort: 1,
        desc: true,
        scope: 0,
        query: String::new(),
        selected: -1,
        note: String::new(),
    }));
    // A first sample now and a second soon, so CPU shares appear at once.
    st.borrow_mut().sample();
    refresh(&ui, &st.borrow());
    {
        let (h, st) = (ui.as_weak(), st.clone());
        Timer::single_shot(Duration::from_millis(500), move || {
            if let Some(ui) = h.upgrade() {
                st.borrow_mut().sample();
                refresh(&ui, &st.borrow());
            }
        });
    }
    let tick = Timer::default();
    {
        let (h, st) = (ui.as_weak(), st.clone());
        tick.start(TimerMode::Repeated, EVERY, move || {
            if let Some(ui) = h.upgrade() {
                let mut s = st.borrow_mut();
                s.sample();
                s.note.clear();
                refresh(&ui, &s);
            }
        });
    }

    macro_rules! on {
        ($cb:ident, |$s:ident $(, $a:ident)*| $body:block) => {{
            let (h, st) = (ui.as_weak(), st.clone());
            ui.$cb(move |$($a),*| {
                let Some(u) = h.upgrade() else { return };
                {
                    let mut $s = st.borrow_mut();
                    $body
                }
                refresh(&u, &st.borrow());
            });
        }};
    }
    on!(on_scope_changed, |s, i| {
        s.scope = i;
    });
    on!(on_search, |s, q| {
        s.query = q.to_string();
    });
    on!(on_sort, |s, col| {
        if s.sort == col {
            s.desc = !s.desc;
        } else {
            s.sort = col;
            // Names and users read best A to Z; numbers biggest first.
            s.desc = !matches!(col, 0 | 5);
        }
    });
    on!(on_select, |s, pid| {
        s.selected = pid;
        s.note.clear();
    });
    on!(on_end_process, |s, force| {
        let pid = s.selected;
        let name = s.rows.iter().find(|r| r.p.pid == pid).map(|r| r.name.clone()).unwrap_or_default();
        if pid > 1 {
            let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
            if unsafe { libc::kill(pid, sig) } == 0 {
                s.note = format!("{} “{name}”.", if force { "Force ended" } else { "Asked to end" });
            } else {
                let e = std::io::Error::last_os_error();
                s.note = if e.raw_os_error() == Some(libc::EPERM) {
                    format!("“{name}” belongs to another user, so Activity can't end it.")
                } else {
                    format!("Couldn't end “{name}”: {e}")
                };
            }
        }
    });
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        let _ = slint::quit_event_loop();
    });
    ui.run()?;
    Ok(())
}
