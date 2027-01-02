//! What she does of her own accord: strolls, habits, dances, and asking for attention.

use super::*;

impl Brain {
    /// Sitting about: is it time for something?
    pub(super) fn lounge(&mut self, now: f64) {
        if self.react(now) {
            // A nap or a note comes first.
        } else if now >= self.rise_due() {
            self.rise(now);
        } else if now >= self.loop_end(self.small_at) && self.busy_hands(now) {
            // That takes a while.
        } else if now >= self.loop_end(self.small_at) {
            let sway = if self.night || self.menu { 0.0 } else { 1.5 };
            let clips = [(Clip::Sitblink, 6.0), (Clip::Sitlook, 2.5), (Clip::Sitsway, sway)];
            match self.pick(&clips, self.last_seated) {
                Some(clip) => {
                    // Blinks may follow each other.
                    if clip != Clip::Sitblink {
                        self.last_seated = Some(clip);
                    }
                    self.play(clip, now);
                }
                None => self.small_at = f64::INFINITY,
            }
        }
    }

    /// The user or a coding agent is at work, or not any more. She sits down and works along.
    pub fn work(&mut self, on: bool, now: f64) {
        if self.work == on {
            return;
        }
        self.work = on;
        self.noticed(now);
        let stays = now + self.rng.between(WORK_ENDS.0, WORK_ENDS.1);
        if !on {
            self.seated = stays;
            self.busy = self.busy.min(stays);
        }
        self.plan_big(now);
        self.react(now);
    }

    /// Does she work along? Only if she has pictures of it.
    pub(super) fn works(&self) -> bool {
        self.work && !self.settings.still && self.owns(Clip::Sitlaptop)
    }

    /// Takes her laptop, and now and then a cup of tea in between.
    fn take_work(&mut self, now: f64) {
        let tired = self.last_pastime == Some(Clip::Sitlaptop) && self.owns(Clip::Sittea);
        let (clip, (low, high)) = if tired && self.rng.chance(SIPS) {
            (Clip::Sittea, SIP)
        } else {
            (Clip::Sitlaptop, STINT)
        };
        self.last_pastime = Some(clip);
        self.play(clip, now);
        self.busy = now + self.rng.between(low, high);
    }

    /// Takes a book, a cup or a laptop, at most once each time she sits. True if she does.
    pub(super) fn busy_hands(&mut self, now: f64) -> bool {
        if self.works() && !self.menu {
            self.take_work(now);
            return true;
        }
        if self.menu || !std::mem::take(&mut self.idle_hands) {
            return false;
        }
        let (tea, laptop) = if self.night { (3.0, 0.5) } else { (2.0, 2.0) };
        let clips = [(Clip::Sitread, 2.0), (Clip::Sittea, tea), (Clip::Sitlaptop, laptop)];
        let Some(clip) = self.pick(&clips, self.last_pastime) else { return false };
        self.last_pastime = Some(clip);
        self.play(clip, now);
        self.busy = now + self.rng.between(PASTIME.0, PASTIME.1);
        self.seated = self.seated.max(self.busy + 5.0);
        true
    }

    /// One of these, more likely the greater its weight: neither the last one, nor one she has no
    /// pictures of.
    pub(super) fn pick(&mut self, clips: &[(Clip, f64)], last: Option<Clip>) -> Option<Clip> {
        let fits = |clip: Clip| self.owns(clip) && last != Some(clip);
        let left: Vec<_> = clips.iter().filter(|(clip, _)| fits(*clip)).collect();
        let mut at = self.rng.between(0.0, left.iter().map(|(_, weight)| weight).sum());
        let picked = left.iter().find(|(_, weight)| {
            at -= weight;
            at < 0.0
        });
        picked.map(|(clip, _)| *clip)
    }

    pub(super) fn plan_habit(&mut self, now: f64) {
        let (low, high) = match self.settings.activity {
            _ if self.night => (60.0, 200.0),
            Activity::Calm => (90.0, 240.0),
            Activity::Normal => (35.0, 110.0),
            Activity::Lively => (15.0, 45.0),
        };
        self.habit_at = now + self.rng.between(low, high);
    }

    pub(super) fn habit_due(&self) -> f64 {
        if self.settings.still || self.menu || self.bubble.is_some() {
            f64::INFINITY
        } else {
            self.loop_end(self.habit_at)
        }
    }

    /// Small things she does for herself. At night she is mostly tired.
    pub(super) fn indulge(&mut self, now: f64) {
        self.plan_habit(now);
        let (yawn, preen, stretch, rock) =
            if self.night { (5.0, 1.0, 1.0, 0.5) } else { (1.0, 3.0, 2.0, 2.0) };
        let clips = [
            (Clip::Yawn, yawn),
            (Clip::Preen, preen),
            (Clip::Stretch, stretch),
            (Clip::Rock, rock),
            (Clip::Sneeze, 0.4),
        ];
        let last = self.last_habit;
        let wanted = self.habit.take().filter(|clip| last != Some(*clip));
        if let Some(clip) = wanted.or_else(|| self.pick(&clips, last)) {
            self.last_habit = Some(clip);
            self.play(clip, now);
        } else {
            self.idle(now);
        }
    }

    pub(super) fn plan_big(&mut self, now: f64) {
        // With work to do she soon sits down.
        if self.works() {
            self.big_at = now + 1.0;
            return;
        }
        let (low, high) = match self.settings.activity {
            _ if self.night => (60.0, 180.0),
            Activity::Calm => (45.0, 120.0),
            Activity::Normal => (15.0, 50.0),
            Activity::Lively => (5.0, 18.0),
        };
        self.big_at = now + self.rng.between(low, high);
    }

    pub(super) fn plan_dance(&mut self, now: f64) {
        let (low, high) = match self.settings.activity {
            Activity::Calm => (90.0, 240.0),
            Activity::Normal => (30.0, 90.0),
            Activity::Lively => (15.0, 45.0),
        };
        self.dance_at = now + self.rng.between(low, high);
    }

    /// From now on she is calmer or livelier.
    pub fn set_activity(&mut self, activity: Activity, now: f64) {
        self.settings.activity = activity;
        self.plan_habit(now);
        self.plan_big(now);
        self.plan_dance(now);
    }

    /// From now on she does without attention for this long. Infinite: she never asks.
    pub fn set_attention(&mut self, seconds: f64, now: f64) {
        self.settings.attention_seconds = seconds;
        self.noticed(now);
    }

    /// The user paid attention to her, or couldn't: all is well again.
    pub(super) fn noticed(&mut self, now: f64) {
        self.ask_at = self.quiet_until.max(now) + self.settings.attention_seconds;
        self.asked = 0;
        self.sulks = false;
    }

    /// When to ask for attention, or to sulk on.
    pub(super) fn attention_due(&self) -> f64 {
        let not_now = self.settings.still
            || self.night
            || self.menu
            || self.away
            || self.locked
            || self.music.playing
            || self.works()
            || self.press.is_some()
            || self.bubble.is_some();
        if not_now {
            return f64::INFINITY;
        }
        // There may be more to tell, so nothing begins right after a bubble.
        let due = if self.sulks { f64::NEG_INFINITY } else { self.ask_at };
        let due = due.max(self.closed + NOTE_HERE);
        match self.state {
            State::Clip(Clip::Idle) => self.loop_end(due),
            State::Clip(Clip::Sit) => due,
            State::Clip(clip) if clip.is_pastime() => due,
            _ => f64::INFINITY,
        }
    }

    pub(super) fn ask(&mut self, now: f64) {
        self.ask_at = now + self.settings.attention_seconds * ASK_AGAIN;
        if self.sulks {
            self.play(Clip::Sulk, now);
        } else if self.asked < ASKS {
            self.asked += 1;
            self.waved = now;
            self.play(Clip::Wave, now);
        } else {
            self.sulks = true;
            self.play(Clip::Annoyed, now);
        }
    }

    /// When to stroll or sit, if she may.
    pub(super) fn big_due(&self) -> f64 {
        if self.settings.still || self.menu || self.bubble.is_some() {
            f64::INFINITY
        } else {
            self.loop_end(self.big_at)
        }
    }

    /// Standing about: is it time for something?
    pub(super) fn bored(&mut self, now: f64) {
        if self.react(now) {
            // A nap or a note comes first.
        } else if self.greets && now >= self.small_at && self.may_greet() {
            self.greets = false;
            self.waved = now;
            let stretches = self.owns(Clip::Stretch);
            self.play(if stretches { Clip::Stretch } else { Clip::Wave }, now);
            self.then = stretches.then_some(Clip::Wave);
        } else if now >= self.big_due() {
            self.plan_big(now);
            let sits = if self.night { 0.8 } else { 0.25 };
            if self.works() || self.rng.chance(sits) || !self.stroll(now) {
                self.sit(now);
            }
        } else if now >= self.habit_due() {
            self.indulge(now);
        } else if now >= self.small_at {
            let clip = if self.rng.chance(0.75) { Clip::Blink } else { Clip::Look };
            self.play(clip, now);
        }
    }

    /// Picks a place to walk to. False if there is no room.
    pub(super) fn stroll(&mut self, now: f64) -> bool {
        let limits = self.ground();
        let shortest = self.body.height * 0.5;
        let far = self.body.height * self.rng.between(1.0, 5.0);
        let first = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
        for side in [first, -first] {
            let target = (self.x + side * far).clamp(limits.left, limits.right);
            if (target - self.x).abs() >= shortest {
                self.walk(target, false, now);
                let trips = self.owns(Clip::Trip) && !self.night && self.rng.chance(TRIPS);
                self.trip_at = if trips { now + self.rng.between(1.0, 4.0) } else { f64::INFINITY };
                return true;
            }
        }
        false
    }

    /// Walks there, after turning round if need be. `telling`: to tell the next note.
    pub(super) fn walk(&mut self, target: f64, telling: bool, now: f64) {
        self.walk_to = target;
        let before = self.facing;
        self.face(target);
        if self.facing != before && self.owns(Clip::Turn) {
            // Its last picture is the mirror image of the first.
            self.facing = before;
            self.play(Clip::Turn, now);
            self.turned = telling;
        } else {
            self.play(Clip::Walk, now);
            self.telling = telling;
        }
    }
}
