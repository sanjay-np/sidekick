//! Falling, throwing and staying inside: plain arithmetic, no clock and no randomness.

use std::collections::VecDeque;

const GRAVITY: f64 = 2200.0;
const MAX_SPEED: f64 = 2600.0;
/// Share of sideways speed lost to the air each second.
const DRAG: f64 = 0.5;
/// Share of speed kept when bouncing off a side or the top.
const BOUNCE: f64 = 0.45;
const STEP: f64 = 1.0 / 240.0;
/// Only this much of the pointer's past counts for a throw.
const RECENT: f64 = 0.1;
/// After a pause this long a stroke is not the same one any more.
const STROKE_PAUSE: f64 = 0.5;

/// Where her position may be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub floor: f64,
}

impl Limits {
    /// Room for a body reaching `side`, `up` and `down` from its position. If the area is too
    /// small for her she stays in the middle, on the floor.
    pub fn new(area: (f64, f64), side: f64, up: f64, down: f64) -> Limits {
        let (left, right) =
            if area.0 >= 2.0 * side { (side, area.0 - side) } else { (area.0 / 2.0, area.0 / 2.0) };
        let floor = (area.1 - down).max(0.0);
        Limits { left, right, top: up.min(floor), floor }
    }

    pub fn clamp(&self, x: f64, y: f64) -> (f64, f64) {
        (x.clamp(self.left, self.right), y.clamp(self.top, self.floor))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Flight {
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
}

impl Flight {
    pub fn new((x, y): (f64, f64), (vx, vy): (f64, f64)) -> Flight {
        let speed = vx.hypot(vy);
        let keep = if speed > MAX_SPEED { MAX_SPEED / speed } else { 1.0 };
        Flight { x, y, vx: vx * keep, vy: vy * keep }
    }

    /// Moves on by `time` seconds. True once she has landed.
    pub fn advance(&mut self, time: f64, limits: &Limits) -> bool {
        let mut left = time;
        while left > 0.0 {
            let dt = left.min(STEP);
            left -= dt;
            self.vy = (self.vy + GRAVITY * dt).min(MAX_SPEED);
            self.vx *= 1.0 - DRAG * dt;
            self.x += self.vx * dt;
            self.y += self.vy * dt;
            if self.x < limits.left {
                self.vx = self.vx.abs() * BOUNCE;
            } else if self.x > limits.right {
                self.vx = -self.vx.abs() * BOUNCE;
            }
            if self.y < limits.top {
                self.vy = self.vy.abs() * BOUNCE;
            }
            let landed = self.y >= limits.floor;
            (self.x, self.y) = limits.clamp(self.x, self.y);
            if landed {
                return true;
            }
        }
        false
    }
}

/// The pointer's last few places, to know how fast it moved when she was let go.
#[derive(Debug, Default)]
pub struct Trail {
    points: VecDeque<(f64, f64, f64)>,
}

impl Trail {
    pub fn push(&mut self, now: f64, x: f64, y: f64) {
        // Events that arrive together share a time: the last one counts.
        if self.points.back().is_some_and(|last| now - last.0 < 0.001) {
            self.points.pop_back();
        }
        self.points.push_back((now, x, y));
        while self.points.front().is_some_and(|first| now - first.0 > RECENT) {
            self.points.pop_front();
        }
    }

    pub fn velocity(&self, now: f64) -> (f64, f64) {
        let mut recent = self.points.iter().filter(|point| now - point.0 <= RECENT);
        let (Some(first), Some(last)) = (recent.next(), recent.next_back()) else {
            return (0.0, 0.0);
        };
        // Measured up to now: a pointer that stopped before letting go drops her.
        let time = (now - first.0).max(0.015);
        ((last.1 - first.1) / time, (last.2 - first.2) / time)
    }
}

/// Strokes to and fro along one direction: how often the pointer turned round lately.
#[derive(Debug, Default)]
pub struct Strokes {
    /// How far it came, and which way it went: 0 at first.
    end: Option<f64>,
    way: f64,
    /// When it last moved.
    seen: f64,
    turns: VecDeque<f64>,
}

impl Strokes {
    /// The pointer is at `at` now. Moves shorter than `least` are no strokes.
    pub fn push(&mut self, now: f64, at: f64, least: f64) {
        // It may have been anywhere since then: that is no stroke.
        if now - self.seen > STROKE_PAUSE {
            *self = Strokes::default();
        }
        self.seen = now;
        let gone = at - *self.end.get_or_insert(at);
        if self.way != 0.0 && gone * self.way >= 0.0 {
            self.end = Some(at);
        } else if gone.abs() >= least {
            if self.way != 0.0 {
                self.turns.push_back(now);
            }
            (self.end, self.way) = (Some(at), gone.signum());
        }
    }

    /// How often it turned round in the last `window` seconds.
    pub fn turns(&mut self, now: f64, window: f64) -> usize {
        while self.turns.front().is_some_and(|first| now - first > window) {
            self.turns.pop_front();
        }
        self.turns.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::Rng;

    fn inside(flight: &Flight, limits: &Limits) -> bool {
        limits.clamp(flight.x, flight.y) == (flight.x, flight.y)
    }

    #[test]
    fn random_throws_stay_inside_and_land() {
        for seed in 0..3000 {
            let mut rng = Rng::new(seed);
            let area = (rng.between(50.0, 4000.0), rng.between(50.0, 2500.0));
            let limits = Limits::new(area, 70.0, 170.0, 0.0);
            let start = limits.clamp(rng.between(0.0, area.0), rng.between(0.0, area.1));
            let speed = (rng.between(-9000.0, 9000.0), rng.between(-9000.0, 9000.0));
            let mut flight = Flight::new(start, speed);
            let mut time = 0.0;
            loop {
                let dt = rng.between(0.001, 0.2);
                time += dt;
                let landed = flight.advance(dt, &limits);
                assert!(inside(&flight, &limits), "seed {seed}: {flight:?} outside {limits:?}");
                if landed {
                    break;
                }
                assert!(time < 12.0, "seed {seed}: still flying after {time} s");
            }
            assert_eq!(flight.y, limits.floor);
        }
    }

    #[test]
    fn lands_when_the_area_shrinks_in_flight() {
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            let limits = Limits::new((1920.0, 1080.0), 70.0, 170.0, 0.0);
            let mut flight = Flight::new((900.0, 400.0), (rng.between(-2e3, 2e3), -1500.0));
            flight.advance(rng.between(0.0, 0.5), &limits);
            let area = (rng.between(1.0, 900.0), rng.between(1.0, 600.0));
            let limits = Limits::new(area, 70.0, 170.0, 0.0);
            (flight.x, flight.y) = limits.clamp(flight.x, flight.y);
            let landed = (0..1000).any(|_| {
                let landed = flight.advance(0.016, &limits);
                assert!(inside(&flight, &limits));
                landed
            });
            assert!(landed, "seed {seed}");
        }
    }

    #[test]
    fn bounces_softly_off_the_side() {
        let limits = Limits::new((1000.0, 1000.0), 50.0, 100.0, 0.0);
        let mut flight = Flight::new((940.0, 200.0), (1000.0, 0.0));
        flight.advance(0.05, &limits);
        assert!(flight.vx < 0.0 && flight.vx > -500.0, "{flight:?}");
    }

    #[test]
    fn a_throw_takes_the_recent_speed() {
        let mut trail = Trail::default();
        for i in 0..20 {
            trail.push(f64::from(i) * 0.01, f64::from(i) * 5.0, 0.0);
        }
        let (vx, vy) = trail.velocity(0.19);
        assert!((vx - 500.0).abs() < 1.0, "{vx}");
        assert_eq!(vy, 0.0);
        assert_eq!(trail.velocity(0.5), (0.0, 0.0), "a rest before letting go");
        assert_eq!(Trail::default().velocity(1.0), (0.0, 0.0));
    }

    #[test]
    fn strokes_are_counted_where_they_turn() {
        let mut strokes = Strokes::default();
        for (i, at) in [0.0, 10.0, 20.0, 9.0, 11.0, 0.0, 12.0].into_iter().enumerate() {
            strokes.push(i as f64 * 0.1, at, 8.0);
        }
        assert_eq!(strokes.turns(0.6, 1.0), 2, "at 20 and at 0, not at 9");
        assert_eq!(strokes.turns(1.45, 1.0), 1);
        assert_eq!(strokes.turns(9.0, 1.0), 0);
        // Gone for a while, and then straight across.
        for (now, at) in [(9.0, 12.0), (9.1, 0.0), (9.9, 30.0), (10.0, 0.0), (10.1, -30.0)] {
            strokes.push(now, at, 8.0);
        }
        assert_eq!(strokes.turns(10.1, 1.5), 0);
    }
}
