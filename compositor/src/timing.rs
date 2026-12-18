//! Frame timing: how long frames take to draw, how far apart they reach the
//! screen, and how many were dropped while something was animating.
//!
//! - `KALPA_FRAME_LOG=/path` logs every presented frame, one line each:
//!   `<ms since start> <output> <interval µs> <render µs> <animating 0|1> <missed>`.
//!   Gate 4 turns that into its histogram.
//! - Super+Shift+T shows an overlay: frames per second, frame times, dropped
//!   frames and a bar per recent frame (red when it came late).
//!
//! A frame is dropped when the compositor was animating (it wanted a new
//! frame every refresh) but the screen went more than one refresh without one.

use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{BufWriter, Write},
    time::{Duration, Instant},
};

/// Frames kept for the overlay.
const KEEP: usize = 120;

#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub interval: Duration,
    pub render: Duration,
    pub refresh: Duration,
    pub animating: bool,
    pub missed: u32,
}

pub struct FrameTiming {
    pub overlay: bool,
    /// The overlay's text, drawn once per change.
    pub overlay_text: std::cell::RefCell<Option<crate::deco::TitleTexture>>,
    log: Option<BufWriter<File>>,
    started: Instant,
    pub recent: VecDeque<Frame>,
    last: HashMap<String, Duration>,
    /// Render time of the frame now queued on each output.
    queued: HashMap<String, (Duration, bool)>,
    pub dropped: u64,
    pub presented: u64,
}

impl FrameTiming {
    pub fn new() -> FrameTiming {
        let log = std::env::var_os("KALPA_FRAME_LOG").and_then(|p| match File::create(&p) {
            Ok(f) => {
                tracing::info!("frame log: {}", p.to_string_lossy());
                Some(BufWriter::new(f))
            }
            Err(e) => {
                tracing::warn!("frame log {}: {e}", p.to_string_lossy());
                None
            }
        });
        FrameTiming {
            overlay_text: Default::default(),
            overlay: false,
            log,
            started: Instant::now(),
            recent: VecDeque::new(),
            last: HashMap::new(),
            queued: HashMap::new(),
            dropped: 0,
            presented: 0,
        }
    }

    /// An output went away.
    pub fn forget(&mut self, output: &str) {
        self.last.remove(output);
        self.queued.remove(output);
    }

    /// A frame for `output` took `render` to draw and is queued; `animating`
    /// says the compositor wants the next refresh too.
    pub fn queued(&mut self, output: &str, render: Duration, animating: bool) {
        self.queued.insert(output.to_string(), (render, animating));
    }

    /// The queued frame reached the screen at `at` (monotonic clock).
    pub fn presented(&mut self, output: &str, at: Duration, refresh: Duration) {
        let Some((render, animating)) = self.queued.remove(output) else { return };
        let prev = self.last.insert(output.to_string(), at);
        let interval = prev.map(|p| at.saturating_sub(p)).unwrap_or_default();
        // Late only counts while animating: an idle desktop draws nothing, on purpose.
        let missed = match prev {
            Some(_) if animating && !refresh.is_zero() => {
                let periods = (interval.as_secs_f64() / refresh.as_secs_f64()).round() as u32;
                periods.saturating_sub(1)
            }
            _ => 0,
        };
        self.presented += 1;
        self.dropped += missed as u64;
        let f = Frame { interval, render, refresh, animating, missed };
        self.recent.push_back(f);
        while self.recent.len() > KEEP {
            self.recent.pop_front();
        }
        if let Some(log) = self.log.as_mut() {
            let ms = self.started.elapsed().as_millis();
            let _ = writeln!(
                log,
                "{ms} {output} {} {} {} {missed}",
                interval.as_micros(),
                render.as_micros(),
                animating as u8
            );
            let _ = log.flush();
        }
    }

    /// One line for the overlay.
    pub fn summary(&self) -> String {
        let anim: Vec<&Frame> = self.recent.iter().filter(|f| f.animating && !f.interval.is_zero()).collect();
        let source: Vec<&Frame> = if anim.is_empty() { self.recent.iter().collect() } else { anim };
        if source.is_empty() {
            return "no frames yet".into();
        }
        let n = source.len() as f64;
        let avg = source.iter().map(|f| f.interval.as_secs_f64()).sum::<f64>() / n;
        let render_max = source.iter().map(|f| f.render).max().unwrap_or_default();
        let fps = if avg > 0.0 { 1.0 / avg } else { 0.0 };
        format!(
            "{fps:.0} fps · {:.1} ms · draw ≤ {:.1} ms · {} dropped",
            avg * 1000.0,
            render_max.as_secs_f64() * 1000.0,
            self.dropped
        )
    }
}
