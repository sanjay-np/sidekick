//! What the pointer does to her: petting, poking, carrying and throwing.

use super::*;

impl Brain {
    /// When she was last petted.
    pub fn petted(&self) -> Option<f64> {
        self.petted
    }

    /// Any sign of the user ends a nap, except behind a locked screen.
    pub(super) fn touched(&mut self, now: f64) {
        if std::mem::take(&mut self.away) {
            self.noticed(now);
        }
        if matches!(self.state, State::Clip(Clip::Sleep | Clip::Nod)) && !self.locked {
            self.noticed(now);
            self.play(Clip::Wake, now);
        }
    }

    /// Lets a clip that lasts come to its end, after the round it is in.
    pub(super) fn let_go(&mut self, now: f64) {
        let timing = self.timing(self.clip());
        if let Some((first, end)) = timing.hold
            && self.leave == f64::INFINITY
        {
            let begin = self.since + f64::from(first) / timing.fps;
            let round = f64::from(end - first) / timing.fps;
            self.leave = begin + ((now - begin) / round - 1e-6).ceil().max(0.0) * round;
            self.until = self.leave + f64::from(timing.frames - end) / timing.fps;
        }
    }

    /// The pointer strokes her head, without a button.
    pub(super) fn stroked(&mut self, now: f64) {
        let State::Clip(clip) = self.state else { return };
        if self.locked || self.telling {
            return;
        }
        let pat = match clip {
            Clip::Pat | Clip::Sitpat => {
                (self.rubbed, self.seated) = (now, self.seated.max(now + 5.0));
                if self.petted.is_none_or(|petted| now - petted > MORE_HEARTS) {
                    self.petted = Some(now);
                }
                self.noticed(now);
                return;
            }
            // That is what she was waiting for.
            Clip::Sulk => Clip::Happy,
            Clip::Sit | Clip::Sitblink | Clip::Sitlook | Clip::Sitsway => Clip::Sitpat,
            Clip::Idle | Clip::Walk | Clip::Blink | Clip::Look => Clip::Pat,
            Clip::Stretch | Clip::Yawn | Clip::Preen | Clip::Rock => Clip::Pat,
            // She puts it away first.
            _ if clip.is_pastime() => {
                self.noticed(now);
                self.let_go(now);
                return;
            }
            _ => return,
        };
        if self.owns(pat) {
            (self.rubbed, self.petted) = (now, Some(now));
            self.noticed(now);
            self.play(pat, now);
        }
    }

    pub(super) fn clicked(&mut self, x: f64, on_head: bool, now: f64) {
        self.pokes.retain(|poke| now - poke < POKE_WINDOW);
        self.pokes.push(now);
        let State::Clip(clip) = self.state else { return };
        // Let these run: waking up, getting up from a fall, coming round, and being cross.
        if matches!(clip, Clip::Wake | Clip::Land | Clip::Annoyed | Clip::Dizzy | Clip::Trip) {
            return;
        }
        if self.pokes.len() >= POKES {
            self.pokes.clear();
            self.play(Clip::Annoyed, now);
        } else if clip.is_pastime() {
            // She puts it away, and is all ears.
            if on_head {
                self.petted = Some(now);
            }
            self.let_go(now);
        } else if on_head {
            if clip != Clip::Happy {
                self.petted = Some(now);
                self.play(Clip::Happy, now);
            }
        } else if clip != Clip::Happy {
            self.face(x);
            let sits = clip.is_seated() && clip != Clip::Sitdown && self.owns(Clip::Sitlook);
            self.play(if sits { Clip::Sitlook } else { Clip::Look }, now);
        }
    }

    pub(super) fn grab(&mut self, x: f64, y: f64, now: f64) {
        self.play(Clip::Held, now);
        self.shake = Default::default();
        (self.x, self.y) = self.hanging().clamp(x, y);
    }

    pub(super) fn fall(&mut self, speed: (f64, f64), now: f64) {
        self.settle();
        self.flight = Flight::new((self.x, self.y), speed);
        let thrown = speed.0.hypot(speed.1) > THROW_SPEED;
        self.dizzy |= speed.0.hypot(speed.1) > DIZZY_SPEED;
        if thrown && speed.0.abs() > 1.0 {
            self.face(self.x + speed.0);
        }
        let state = if thrown { State::Thrown } else { State::Clip(Clip::Fall) };
        self.enter(state, f64::INFINITY, now);
    }
}

/// How often the pointer turned round lately, in the direction in which it did so most.
pub(super) fn turns(
    strokes: &mut [Strokes; 2],
    at: (f64, f64),
    least: f64,
    now: f64,
    window: f64,
) -> usize {
    strokes[0].push(now, at.0, least);
    strokes[1].push(now, at.1, least);
    strokes[0].turns(now, window).max(strokes[1].turns(now, window))
}
