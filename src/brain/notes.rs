//! What she is told: notes wait their turn, and are shown in a bubble one after the other.

use super::*;

/// A note that waits its turn.
pub(super) struct Waiting {
    pub(super) note: Note,
    pub(super) since: f64,
}

impl Waiting {
    /// When it is too old to be told.
    pub(super) fn end(&self) -> f64 {
        match self.note.rank {
            Rank::Wanted => f64::INFINITY,
            _ if lasting(&self.note) => self.since + LASTING_WAIT,
            _ => self.since + NOTE_WAIT,
        }
    }
}

/// The note she shows, and when its bubble closes by itself.
pub(super) struct Bubble {
    pub(super) note: Note,
    pub(super) until: f64,
    read: bool,
}

impl Bubble {
    pub(super) fn new(note: Note, now: f64) -> Bubble {
        let time = match note.seconds {
            _ if lasting(&note) => f64::INFINITY,
            Some(seconds) => seconds.max(0.1),
            // As long as it takes to read.
            None => (4.0 + 0.06 * note.text.chars().count() as f64).clamp(6.0, 20.0),
        };
        Bubble { note, until: now + time, read: false }
    }

    /// A long spoken answer stays on screen until she finishes or the user dismisses it.
    pub(super) fn expires(&self, doing: Option<Doing>) -> f64 {
        if self.read && doing == Some(Doing::Speaks) { f64::INFINITY } else { self.until }
    }
}

/// Does it stay until it is clicked away?
pub(super) fn lasting(note: &Note) -> bool {
    note.seconds.is_some_and(|seconds| seconds <= 0.0)
}

impl Brain {
    /// Something to tell the user, as soon as nothing is in the way.
    pub fn say(&mut self, note: Note, now: f64) {
        let same = |old: &Note| note.key.is_some() && old.key == note.key;
        if self.held(&note) > now && self.bubble().is_some_and(same) {
            // It replaces what is shown, but has to wait itself.
            self.close(now);
        }
        if let Some(bubble) = self.bubble.as_mut().filter(|bubble| same(&bubble.note)) {
            *bubble = Bubble::new(note, now);
        } else if note.rank == Rank::Asked {
            self.waiting.retain(|old| !same(&old.note));
            // What is shown can be read again later.
            self.put_away(now);
            self.closed = f64::NEG_INFINITY;
            self.waiting.push_front(Waiting { note, since: now });
        } else if let Some(old) = self.waiting.iter_mut().find(|old| same(&old.note)) {
            *old = Waiting { note, since: now };
        } else {
            self.waiting.push_back(Waiting { note, since: now });
            if self.waiting.len() + usize::from(self.bubble.is_some()) > MAX_NOTES {
                let usual = |old: &Waiting| old.note.rank != Rank::Wanted;
                let oldest = self.waiting.iter().position(usual).unwrap_or(0);
                self.waiting.remove(oldest);
            }
        }
        self.react(now);
    }

    /// The user focuses, or not any more: meanwhile only wanted notes are told.
    pub fn focus(&mut self, on: bool, now: f64) {
        if self.focused == on {
            return;
        }
        self.focused = on;
        if on && self.bubble().is_some_and(|note| note.rank == Rank::Usual) {
            self.put_away(now);
        }
        self.noticed(now);
        self.react(now);
    }

    /// Until when such a note is held.
    fn held(&self, note: &Note) -> f64 {
        match note.rank {
            Rank::Usual if self.focused => f64::INFINITY,
            Rank::Asked => f64::NEG_INFINITY,
            _ => self.quiet_until,
        }
    }

    /// The next note that isn't held, and until when it has to wait.
    fn next_up(&self) -> Option<(usize, f64)> {
        let notes = self.waiting.iter().map(|waiting| &waiting.note);
        let waiting = notes.enumerate().map(|(at, note)| (at, self.held(note), note.rank));
        // Of those that can be told at the same time, what is wanted most, and then the oldest.
        let next = waiting.min_by(|a, b| a.1.total_cmp(&b.1).then(b.2.cmp(&a.2)));
        next.map(|(at, until, _)| (at, until)).filter(|(_, until)| *until < f64::INFINITY)
    }

    /// Takes a note back, shown or waiting.
    pub fn unsay(&mut self, key: &str, now: f64) {
        self.waiting.retain(|old| old.note.key.as_deref() != Some(key));
        if self.bubble().is_some_and(|note| note.key.as_deref() == Some(key)) {
            self.close(now);
        }
    }

    /// The note whose bubble is open.
    pub fn bubble(&self) -> Option<&Note> {
        self.bubble.as_ref().map(|bubble| &bubble.note)
    }

    /// Only a direct answer can be read aloud, once per showing, even if it replaces
    /// identical text. Ordinary notifications and reminders stay silent.
    pub fn unread_reply(&mut self) -> Option<&str> {
        let bubble = self.bubble.as_mut()?;
        if bubble.note.rank != Rank::Asked || bubble.read {
            return None;
        }
        bubble.read = true;
        Some(&bubble.note.text)
    }

    /// How many notes wait behind it.
    pub fn more(&self) -> usize {
        self.waiting.len()
    }

    /// The user clicked the bubble away.
    pub fn dismiss(&mut self, now: f64) {
        if self.bubble.is_some() {
            self.noticed(now);
            self.close(now);
        }
    }

    /// Holds notes for so many seconds. None: no longer.
    pub fn quiet(&mut self, seconds: Option<f64>, now: f64) {
        self.quiet_until = seconds.map_or(f64::NEG_INFINITY, |seconds| now + seconds);
        if self.is_quiet(now) {
            self.put_away(now);
        }
        self.noticed(now);
        self.react(now);
    }

    pub fn is_quiet(&self, now: f64) -> bool {
        now < self.quiet_until
    }

    /// When the next note may be told. None if there is none, or something other than time is in
    /// the way. What she is doing herself is not looked at.
    pub(super) fn tell_at(&self) -> Option<f64> {
        let blocked =
            self.bubble.is_some() || self.away || self.locked || self.menu || self.press.is_some();
        let (_, until) = self.next_up().filter(|_| !blocked)?;
        Some(until.max(self.closed + NOTE_PAUSE))
    }

    /// Opens the next bubble, or walks to a better place first. False if it can't be told now.
    pub(super) fn tell(&mut self, arrived: bool, now: f64) -> bool {
        self.drop_old(now);
        if self.tell_at().is_none_or(|at| now < at) {
            return false;
        }
        let middle = self.x.clamp(self.area.0 * 0.25, self.area.0 * 0.75);
        let far = self.body.walk_speed * NOTE_WALK;
        let place = self.x + (middle - self.x).clamp(-far, far);
        let here = arrived || self.settings.still || now - self.closed < NOTE_HERE;
        if here || place == self.x {
            let next = self.next_up().and_then(|(next, _)| self.waiting.remove(next));
            let mood = next.as_ref().map_or(Mood::Plain, |next| next.note.mood);
            self.bubble = next.map(|next| Bubble::new(next.note, now));
            let clip = match mood {
                Mood::Glad if self.owns(Clip::Cheer) => Clip::Cheer,
                Mood::Sad if self.owns(Clip::Slump) => Clip::Slump,
                _ => Clip::Wave,
            };
            self.play(clip, now);
        } else {
            self.walk(place, true, now);
        }
        true
    }

    pub(super) fn close(&mut self, now: f64) {
        self.bubble = None;
        self.closed = now;
        self.plan_big(now);
        self.habit_at = self.habit_at.max(now + NOTE_HERE);
    }

    /// Closes the bubble but keeps its note: it will be shown again, for its full time. The answer to
    /// a question of a moment ago is of no use later.
    pub(super) fn put_away(&mut self, now: f64) {
        if let Some(Bubble { note, .. }) = self.bubble.take() {
            if note.rank != Rank::Asked {
                self.waiting.push_front(Waiting { note, since: now });
            }
            self.close(now);
        }
    }

    pub(super) fn drop_old(&mut self, now: f64) {
        self.waiting.retain(|waiting| now < waiting.end());
    }
}
