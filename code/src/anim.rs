//! Springs for movement: critically damped, so nothing bounces and an interrupted move carries on (ADR-0047).
use std::time::Instant;

#[derive(Clone)]
pub struct Spring { pub value: f32, pub target: f32, vel: f32, last: Option<Instant>, omega: f32 }

impl Spring {
    pub fn new(v: f32, omega: f32) -> Self { Spring { value: v, target: v, vel: 0., last: None, omega } }
    pub fn to(&mut self, target: f32) { if self.target != target { self.target = target; self.last.get_or_insert_with(Instant::now); } }
    pub fn jump(&mut self, v: f32) { self.value = v; self.target = v; self.vel = 0.; self.last = None; }
    pub fn moving(&self) -> bool { self.last.is_some() }
    /// Moves on to now. True while there is more to do, so the caller asks for another frame.
    pub fn step(&mut self) -> bool {
        let Some(last) = self.last else { return false };
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f32().min(0.05);
        self.advance(dt);
        if (self.value - self.target).abs() < 0.3 / 60. * self.scale() && self.vel.abs() < self.scale() { self.jump(self.target); return false; }
        self.last = Some(now);
        true
    }
    fn scale(&self) -> f32 { if self.target.abs() > 2. || self.value.abs() > 2. { 30. } else { 0.1 } }
    fn advance(&mut self, dt: f32) {
        let x = self.value - self.target;
        let b = self.vel + self.omega * x;
        let e = (-self.omega * dt).exp();
        self.value = self.target + (x + b * dt) * e;
        self.vel = (self.vel - self.omega * b * dt) * e;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settles_without_overshoot() {
        let mut s = Spring::new(0., 20.);
        s.target = 100.;
        let mut max: f32 = 0.;
        for _ in 0..120 { s.advance(1. / 60.); max = max.max(s.value); }
        assert!((s.value - 100.).abs() < 0.1 && max <= 100.01);
    }
}
