//! The frame limit for games. An app that waits for its turn (Vulkan FIFO,
//! vsynced OpenGL, anything through Xwayland's Present) draws its next frame
//! when we send its frame callback or clear its barrier (pacing.rs), so
//! holding those back slows the game itself: the GPU rests, instead of drawing frames nobody sees.

use std::{collections::HashMap, time::Duration};

#[derive(Default)]
pub struct Limiter {
    /// Frames per second; 0 is no limit.
    fps: u32,
    /// Per output: when the next callback is due.
    next: HashMap<String, Duration>,
    /// A timer is set for a callback held back.
    pub waiting: bool,
}

impl Limiter {
    pub fn fps(&self) -> u32 {
        self.fps
    }

    pub fn set(&mut self, fps: u32) {
        self.fps = fps;
        self.next.clear();
    }

    /// May the window on `output` have its frame callback at `now`? If not,
    /// how long until it may. Ask only when it is waiting for one: a yes
    /// uses up the turn.
    pub fn ask(&mut self, output: &str, now: Duration, refresh: Duration) -> Result<(), Duration> {
        if self.fps == 0 {
            return Ok(());
        }
        let period = Duration::from_secs(1) / self.fps;
        if period <= refresh {
            return Ok(());
        }
        // Callbacks go out on refreshes: take the nearest one, or a limit
        // that divides the refresh rate would miss every other turn.
        let near = refresh.min(period) / 2;
        let due = self.next.get(output).copied().unwrap_or(now);
        if now + near < due {
            return Err(due - near - now);
        }
        // Keep to the schedule, so the rate averages out exactly; after a
        // stall start a new one, so the game doesn't race to catch up.
        let next = if now > due + period { now + period } else { due + period };
        self.next.insert(output.to_string(), next);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames in ten seconds, for a game that asks on every refresh.
    fn frames(fps: u32, hz: u32) -> u32 {
        let mut l = Limiter::default();
        l.set(fps);
        let refresh = Duration::from_secs(1) / hz;
        (0..hz * 10).filter(|i| l.ask("eDP-1", refresh * *i, refresh).is_ok()).count() as u32
    }

    #[test]
    fn the_rate_averages_to_the_limit() {
        for (fps, hz) in [(30, 60), (40, 60), (40, 120), (60, 120), (45, 90), (24, 60), (50, 144)] {
            assert!(frames(fps, hz).abs_diff(fps * 10) <= 1, "{fps} at {hz} Hz: {}", frames(fps, hz));
        }
    }

    #[test]
    fn no_limit_or_one_the_screen_cant_reach() {
        assert_eq!(frames(0, 60), 600);
        assert_eq!(frames(60, 60), 600);
        assert_eq!(frames(90, 60), 600);
    }

    #[test]
    fn thirty_at_sixty_is_every_other_refresh() {
        let mut l = Limiter::default();
        l.set(30);
        let r = Duration::from_micros(16_667);
        let got: Vec<bool> = (0..8).map(|i| l.ask("a", r * i, r).is_ok()).collect();
        assert_eq!(got, [true, false, true, false, true, false, true, false]);
    }

    #[test]
    fn waiting_as_told_is_enough() {
        let mut l = Limiter::default();
        l.set(40);
        let r = Duration::from_micros(8_333);
        assert!(l.ask("a", Duration::ZERO, r).is_ok());
        let wait = l.ask("a", r, r).unwrap_err();
        assert!(l.ask("a", r + wait, r).is_ok());
    }

    #[test]
    fn no_burst_after_a_stall() {
        let mut l = Limiter::default();
        l.set(30);
        let r = Duration::from_micros(16_667);
        assert!(l.ask("a", Duration::ZERO, r).is_ok());
        let late = Duration::from_secs(2);
        assert!(l.ask("a", late, r).is_ok());
        assert!(l.ask("a", late + r, r).is_err());
    }

    #[test]
    fn screens_take_turns_apart() {
        let mut l = Limiter::default();
        l.set(30);
        let r = Duration::from_micros(16_667);
        assert!(l.ask("a", Duration::ZERO, r).is_ok());
        assert!(l.ask("b", Duration::ZERO, r).is_ok());
    }
}
