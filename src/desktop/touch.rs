//! A finger on a touchscreen, told as a mouse: a tap is a click, holding still is a right click, and
//! anything else a drag. Only the first finger counts. Knows no window system.

use std::time::{Duration, Instant};

use super::{Button, Event};

/// How long a finger has to stay still to open her menu, and how far it may tremble meanwhile.
const HOLD: Duration = Duration::from_millis(500);
const STILL: f64 = 10.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Finger(Option<Down>);

#[derive(Clone, Copy, Debug)]
struct Down {
    id: i32,
    start: (f64, f64),
    at: (f64, f64),
    /// When it has been still for long enough. None: it drags, or is done.
    due: Option<Instant>,
    drags: bool,
}

fn down(button: Button, (x, y): (f64, f64)) -> Event {
    Event::Down { button, x, y }
}

fn up(button: Button, (x, y): (f64, f64)) -> Event {
    Event::Up { button, x, y }
}

impl Finger {
    pub fn down(&mut self, id: i32, at: (f64, f64), now: Instant) {
        if self.0.is_none() {
            self.0 = Some(Down { id, start: at, at, due: Some(now + HOLD), drags: false });
        }
    }

    pub fn moved(&mut self, id: i32, at: (f64, f64)) -> Vec<Event> {
        let Some(finger) = self.0.as_mut().filter(|finger| finger.id == id) else {
            return Vec::new();
        };
        finger.at = at;
        let (x, y) = at;
        let far = (x - finger.start.0).hypot(y - finger.start.1) > STILL;
        if finger.drags {
            vec![Event::Move { x, y }]
        } else if far && finger.due.take().is_some() {
            finger.drags = true;
            vec![down(Button::Left, finger.start), Event::Move { x, y }]
        } else {
            Vec::new()
        }
    }

    pub fn up(&mut self, id: i32) -> Vec<Event> {
        let Some(finger) = self.0.take_if(|finger| finger.id == id) else { return Vec::new() };
        if finger.drags {
            vec![up(Button::Left, finger.at)]
        } else if finger.due.is_some() {
            vec![down(Button::Left, finger.start), up(Button::Left, finger.start)]
        } else {
            Vec::new()
        }
    }

    /// The desktop took the finger for a gesture of its own, or the screen went away.
    pub fn cancel(&mut self) -> Vec<Event> {
        let finger = self.0.take().filter(|finger| finger.drags);
        finger.map(|finger| up(Button::Left, finger.at)).into_iter().collect()
    }

    /// When to call `take`.
    pub fn due(&self) -> Option<Instant> {
        self.0?.due
    }

    pub fn take(&mut self, now: Instant) -> Vec<Event> {
        match &mut self.0 {
            Some(finger) if finger.due.is_some_and(|due| due <= now) => {
                finger.due = None;
                vec![down(Button::Right, finger.start), up(Button::Right, finger.start)]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: (f64, f64) = (50.0, 60.0);

    fn finger(now: Instant) -> Finger {
        let mut finger = Finger::default();
        finger.down(7, AT, now);
        finger
    }

    #[test]
    fn a_tap_is_a_click() {
        let now = Instant::now();
        let mut finger = finger(now);
        assert_eq!(finger.moved(7, (53.0, 61.0)), [], "fingers tremble");
        assert_eq!(finger.up(7), [down(Button::Left, AT), up(Button::Left, AT)]);
        assert_eq!((finger.up(7), finger.due()), (vec![], None));
    }

    #[test]
    fn a_moving_finger_drags() {
        let now = Instant::now();
        let mut finger = finger(now);
        let first = finger.moved(7, (90.0, 60.0));
        assert_eq!(first, [down(Button::Left, AT), Event::Move { x: 90.0, y: 60.0 }]);
        assert_eq!(finger.take(now + 2 * HOLD), [], "no menu in the middle of a drag");
        assert_eq!(finger.moved(7, AT), [Event::Move { x: 50.0, y: 60.0 }]);
        assert_eq!(finger.up(7), [up(Button::Left, AT)]);
    }

    #[test]
    fn holding_still_is_a_right_click() {
        let now = Instant::now();
        let mut finger = finger(now);
        assert_eq!(finger.due(), Some(now + HOLD));
        assert_eq!(finger.take(now), []);
        assert_eq!(finger.take(now + HOLD), [down(Button::Right, AT), up(Button::Right, AT)]);
        assert_eq!((finger.take(now + 2 * HOLD), finger.moved(7, (99.0, 9.0))), (vec![], vec![]));
        assert_eq!(finger.up(7), []);
    }

    #[test]
    fn other_fingers_and_gestures_leave_no_button_down() {
        let now = Instant::now();
        let mut one = finger(now);
        one.down(8, (0.0, 0.0), now);
        assert_eq!((one.moved(8, (99.0, 9.0)), one.up(8)), (vec![], vec![]));
        assert_eq!(one.cancel(), [], "it had done nothing yet");
        let mut one = finger(now);
        one.moved(7, (90.0, 60.0));
        assert_eq!(one.cancel(), [up(Button::Left, (90.0, 60.0))]);
        assert_eq!(one.up(7), []);
    }
}
