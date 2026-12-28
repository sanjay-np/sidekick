//! What she does and when: pure logic. Time (in seconds) and randomness are passed in.

use std::collections::VecDeque;

use crate::config::Activity;
use crate::desktop::{Button, Event};
use crate::message::{Mood, Note};
use crate::pack::{Body, Clip, Facing, Timing};
use crate::physics::{Flight, Limits, Strokes, Trail};

/// Pointer travel that turns a press into a drag.
const DRAG_START: f64 = 6.0;
/// This many clicks within `POKE_WINDOW` seconds annoy her.
const POKES: usize = 4;
const POKE_WINDOW: f64 = 3.0;
const WAVE_REST: f64 = 180.0;
/// Seconds between moves while walking or flying.
const TICK: f64 = 1.0 / 60.0;
/// Slower than this when let go, she drops rather than being thrown.
const THROW_SPEED: f64 = 60.0;
/// Thrown faster than this, or shaken to and fro so often in so many seconds, she is dizzy once she
/// stands again. A shake is at least this share of her height long.
const DIZZY_SPEED: f64 = 1800.0;
const SHAKES: usize = 5;
const SHAKE_WINDOW: f64 = 1.8;
const SHAKE: f64 = 0.3;
/// The pointer strokes her head if it turns round on it so often in so many seconds, each time after
/// this share of her height. Without another stroke for `PAT_REST` it is over.
const RUBS: usize = 2;
const RUB_WINDOW: f64 = 1.2;
const RUB: f64 = 0.04;
const PAT_REST: f64 = 0.6;
/// More hearts so many seconds after the last ones, while it goes on.
const MORE_HEARTS: f64 = 2.0;
/// After sitting so long she may want to stretch.
const LONG_SIT: f64 = 25.0;
/// Most notes she remembers, the one she shows included.
const MAX_NOTES: usize = 20;
/// How long a note waits. A little over an hour: what was put away when an hour of hiding or quiet
/// began has to be there at its end.
const NOTE_WAIT: f64 = 3660.0;
/// The same for a note that stays until it is clicked.
const LASTING_WAIT: f64 = 8.0 * 3600.0;
/// Pause between two bubbles.
const NOTE_PAUSE: f64 = 0.8;
/// How long she walks at most to a better place for telling something.
const NOTE_WALK: f64 = 2.5;
/// This soon after a bubble she tells the next note where she is. No stroll begins that early.
const NOTE_HERE: f64 = 5.0;
/// Music has to play this long before she listens, and to be silent this long before she stops:
/// the next track or a skipped video changes nothing.
const MUSIC_STARTS: f64 = 2.0;
const MUSIC_ENDS: f64 = 4.0;
/// She asks for attention twice, and sulks the next time. In between passes this share of the time
/// after which she first asks.
const ASKS: u32 = 2;
const ASK_AGAIN: f64 = 1.0 / 12.0;
/// How likely she stumbles on a stroll, and takes something in her hands when she sits down.
const TRIPS: f64 = 0.04;
const PASTIMES: f64 = 0.4;
/// How long she stays with it.
const PASTIME: (f64, f64) = (15.0, 45.0);
/// The shortest and longest dance.
const DANCE: (f64, f64) = (8.0, 20.0);

/// A small seeded generator (SplitMix64).
#[derive(Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn chance(&mut self, share: f64) -> bool {
        self.between(0.0, 1.0) < share
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Clip(Clip),
    Thrown,
    Hidden,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Clip(clip) => clip.name(),
            State::Thrown => "thrown",
            State::Hidden => "hidden",
        }
    }
}

/// What she does in a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Listens,
    Thinks,
    Speaks,
}

impl Doing {
    /// How that looks standing, and seated.
    fn clips(self) -> [Clip; 2] {
        match self {
            Doing::Listens => [Clip::Hark, Clip::Sithark],
            Doing::Thinks => [Clip::Think, Clip::Sitthink],
            Doing::Speaks => [Clip::Talk, Clip::Sittalk],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub activity: Activity,
    /// Never start walking, sitting or napping unasked.
    pub still: bool,
    pub may_nap: bool,
    pub hide_seconds: f64,
    /// How long she does without attention before she asks for it. Infinite: she never asks.
    pub attention_seconds: f64,
}

/// What to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub clip: Clip,
    pub frame: u32,
    pub facing: Facing,
    pub x: f64,
    pub y: f64,
}

struct Press {
    x: f64,
    y: f64,
    on_head: bool,
}

/// A note that waits its turn.
struct Waiting {
    note: Note,
    since: f64,
}

impl Waiting {
    /// When it is too old to be told.
    fn end(&self) -> f64 {
        self.since + if lasting(&self.note) { LASTING_WAIT } else { NOTE_WAIT }
    }
}

/// The note she shows, and when its bubble closes by itself.
struct Bubble {
    note: Note,
    until: f64,
}

impl Bubble {
    fn new(note: Note, now: f64) -> Bubble {
        let time = match note.seconds {
            _ if lasting(&note) => f64::INFINITY,
            Some(seconds) => seconds.max(0.1),
            // As long as it takes to read.
            None => (4.0 + 0.06 * note.text.chars().count() as f64).clamp(6.0, 20.0),
        };
        Bubble { note, until: now + time }
    }
}

/// Does it stay until it is clicked away?
fn lasting(note: &Note) -> bool {
    note.seconds.is_some_and(|seconds| seconds <= 0.0)
}

/// Whether music plays, and since when, as far as it matters: a pause too short to be noticed
/// leaves no trace.
struct Music {
    playing: bool,
    since: f64,
}

impl Music {
    fn tell(&mut self, playing: bool, now: f64) {
        if self.playing != playing {
            let noticed = now >= self.noticed();
            *self = Music { playing, since: if noticed { now } else { f64::NEG_INFINITY } };
        }
    }

    /// When she notices that it began or ended.
    fn noticed(&self) -> f64 {
        self.since + if self.playing { MUSIC_STARTS } else { MUSIC_ENDS }
    }

    /// Does it play, for all she has noticed?
    fn is_on(&self, now: f64) -> bool {
        self.playing == (now >= self.noticed())
    }
}

pub struct Brain {
    settings: Settings,
    body: Body,
    area: (f64, f64),
    rng: Rng,
    state: State,
    /// When the state began, and when it ends by itself.
    since: f64,
    until: f64,
    /// The clip runs from its end to its start.
    backwards: bool,
    /// When the last move was worked out.
    moved: f64,
    x: f64,
    y: f64,
    facing: Facing,
    flight: Flight,
    walk_to: f64,
    /// When to blink or look around, and when to stroll or sit.
    small_at: f64,
    big_at: f64,
    /// When she next stretches, yawns or sees to her hair, and what she would like to do then.
    habit_at: f64,
    habit: Option<Clip>,
    /// What she did last, standing and sitting: never the same twice in a row.
    last_habit: Option<Clip>,
    last_seated: Option<Clip>,
    /// When she sat down, and until when she would like to stay.
    sat: f64,
    seated: f64,
    /// When she leaves the part of a clip that repeats.
    leave: f64,
    /// The pointer's strokes across and along her head, and when it last stroked it.
    rub: [Strokes; 2],
    rubbed: f64,
    /// How she is shaken while held, and whether it was too much for her.
    shake: [Strokes; 2],
    dizzy: bool,
    /// Her part in the conversation.
    doing: Option<Doing>,
    /// What follows the clip that runs, if nothing comes between.
    then: Option<Clip>,
    /// She turns round to walk, or to walk somewhere to tell a note.
    turned: bool,
    /// When she stumbles on this stroll.
    trip_at: f64,
    /// She may still take something in her hands while she sits, until when she keeps it, and what
    /// it was the last time.
    idle_hands: bool,
    busy: f64,
    last_pastime: Option<Clip>,
    /// She hasn't said good morning yet.
    greets: bool,
    away: bool,
    locked: bool,
    night: bool,
    /// The menu or the chat box is open.
    menu: bool,
    waved: f64,
    petted: Option<f64>,
    press: Option<Press>,
    trail: Trail,
    pokes: Vec<f64>,
    bubble: Option<Bubble>,
    /// Oldest first.
    waiting: VecDeque<Waiting>,
    /// She walks to where she tells the next note.
    telling: bool,
    /// When the last bubble closed, and until when notes are held.
    closed: f64,
    quiet_until: f64,
    music: Music,
    /// When she put her headphones on.
    tuned: f64,
    /// When she next dances, and when the dance ends.
    dance_at: f64,
    dance_until: f64,
    /// When she next asks for attention, how often she has, and whether she has given up.
    ask_at: f64,
    asked: u32,
    sulks: bool,
}

impl Brain {
    pub fn new(settings: Settings, body: Body, area: (f64, f64), seed: u64, now: f64) -> Brain {
        let mut rng = Rng::new(seed);
        let limits = Limits::new(area, body.half_width, body.height, 0.0);
        let share = if settings.still { 0.5 } else { rng.between(0.2, 0.8) };
        let x = limits.left + (limits.right - limits.left) * share;
        let mut brain = Brain {
            settings,
            body,
            area,
            rng,
            state: State::Clip(Clip::Idle),
            since: now,
            until: f64::INFINITY,
            backwards: false,
            moved: now,
            x,
            y: limits.floor,
            facing: Facing::Right,
            flight: Flight::new((0.0, 0.0), (0.0, 0.0)),
            walk_to: x,
            small_at: 0.0,
            big_at: 0.0,
            habit_at: f64::INFINITY,
            habit: None,
            last_habit: None,
            last_seated: None,
            sat: now,
            seated: now,
            leave: f64::INFINITY,
            rub: Default::default(),
            rubbed: f64::NEG_INFINITY,
            shake: Default::default(),
            dizzy: false,
            doing: None,
            then: None,
            turned: false,
            trip_at: f64::INFINITY,
            idle_hands: false,
            busy: now,
            last_pastime: None,
            greets: false,
            away: false,
            locked: false,
            night: false,
            menu: false,
            waved: f64::NEG_INFINITY,
            petted: None,
            press: None,
            trail: Trail::default(),
            pokes: Vec::new(),
            bubble: None,
            waiting: VecDeque::new(),
            telling: false,
            closed: f64::NEG_INFINITY,
            quiet_until: f64::NEG_INFINITY,
            music: Music { playing: false, since: f64::NEG_INFINITY },
            tuned: now,
            dance_at: f64::INFINITY,
            dance_until: now,
            ask_at: f64::INFINITY,
            asked: 0,
            sulks: false,
        };
        brain.noticed(now);
        brain.plan_big(now);
        brain.idle(now);
        brain.plan_habit(now);
        brain
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn pose(&self, now: f64) -> Pose {
        let clip = self.clip();
        Pose { clip, frame: self.frame(now), facing: self.facing, x: self.x, y: self.y }
    }

    /// The area or her size changed.
    pub fn resize(&mut self, area: (f64, f64), body: Body, now: f64) {
        self.area = area;
        self.body = body;
        let below = self.y;
        self.settle();
        match self.state {
            State::Hidden | State::Thrown | State::Clip(Clip::Held | Clip::Fall) => {}
            // The floor sank away under her.
            _ if self.ground().floor > below + 1.0 => self.fall((0.0, 0.0), now),
            _ => self.y = self.ground().floor,
        }
    }

    /// The user asked for her.
    pub fn summon(&mut self, now: f64) {
        if self.state == State::Hidden {
            self.y = self.ground().floor;
            self.noticed(now);
            self.welcome(now);
            self.react(now);
        }
    }

    /// Hides her for a while, or until she is called.
    pub fn hide(&mut self, now: f64) {
        self.put_away(now);
        self.press = None;
        self.dizzy = false;
        self.enter(State::Hidden, now + self.settings.hide_seconds, now);
    }

    /// Something to tell the user, as soon as nothing is in the way.
    pub fn say(&mut self, note: Note, now: f64) {
        let same = |old: &Note| note.key.is_some() && old.key == note.key;
        if let Some(bubble) = self.bubble.as_mut().filter(|bubble| same(&bubble.note)) {
            *bubble = Bubble::new(note, now);
        } else if let Some(old) = self.waiting.iter_mut().find(|old| same(&old.note)) {
            *old = Waiting { note, since: now };
        } else {
            self.waiting.push_back(Waiting { note, since: now });
            if self.waiting.len() + usize::from(self.bubble.is_some()) > MAX_NOTES {
                self.waiting.pop_front();
            }
        }
        self.react(now);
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

    /// The screen was locked or unlocked. Unlocking is a sign of the user, which the idle source
    /// may notice only later.
    pub fn locked(&mut self, locked: bool, now: f64) {
        if self.locked == locked {
            return;
        }
        self.locked = locked;
        if locked {
            self.put_away(now);
            // The lock screen may swallow the end of a click.
            if self.state != State::Clip(Clip::Held) {
                self.press = None;
            }
        } else {
            self.noticed(now);
            self.touched(now);
        }
        self.react(now);
    }

    /// Some player began to play, or the last one stopped.
    pub fn music(&mut self, playing: bool, now: f64) {
        if !self.owns(Clip::Listen) {
            return;
        }
        if playing && !self.music.is_on(now) {
            self.plan_dance(now);
        }
        self.music.tell(playing, now);
        self.react(now);
    }

    /// Seconds since she put her headphones on, while she listens or dances.
    pub fn listening(&self, now: f64) -> Option<f64> {
        matches!(self.state, State::Clip(Clip::Listen | Clip::Dance)).then_some(now - self.tuned)
    }

    /// At night she is quieter.
    pub fn night(&mut self, night: bool, now: f64) {
        if self.night != night {
            self.night = night;
            self.plan_big(now);
            self.plan_habit(now);
            self.noticed(now);
            self.react(now);
        }
    }

    /// What she does in the chat, if anything.
    pub fn converse(&mut self, doing: Option<Doing>, now: f64) {
        if self.doing != doing {
            self.doing = doing;
            self.react(now);
        }
    }

    /// A new day: she greets the user when she next has time, or wakes up.
    pub fn morning(&mut self) {
        self.greets = !self.settings.still;
    }

    /// The menu or the chat box was opened, or both are closed: meanwhile she stands still and shows no
    /// bubble. What was chosen comes before `hold(false)`, or she may begin to tell something just to hide.
    pub fn hold(&mut self, on: bool, now: f64) {
        if self.menu == on {
            return;
        }
        self.menu = on;
        self.noticed(now);
        if on {
            self.put_away(now);
            self.then = None;
            if matches!(self.state, State::Clip(Clip::Walk | Clip::Turn)) {
                self.idle(now);
            }
        } else {
            self.big_at = self.big_at.max(now + 2.0);
            self.habit_at = self.habit_at.max(now + 2.0);
            self.seated = self.seated.max(now + 1.0);
        }
        self.react(now);
    }

    /// When she was last petted.
    pub fn petted(&self) -> Option<f64> {
        self.petted
    }

    /// `on_head` tells whether the pointer is over her head; it matters for presses and moves.
    pub fn handle(&mut self, event: &Event, on_head: bool, now: f64) {
        match *event {
            // The main loop opens the menu on it.
            Event::Down { button: Button::Right, .. } => {}
            Event::Down { button, x, y } => {
                self.touched(now);
                self.noticed(now);
                if button == Button::Left && !self.locked && self.state != State::Hidden {
                    self.press = Some(Press { x, y, on_head });
                    self.trail = Trail::default();
                    self.trail.push(now, x, y);
                    match self.state {
                        State::Clip(Clip::Walk | Clip::Turn) => self.idle(now),
                        State::Thrown | State::Clip(Clip::Fall) => self.grab(x, y, now),
                        _ => {}
                    }
                }
            }
            Event::Move { x, y } => {
                self.touched(now);
                if let Some(press) = &self.press {
                    self.trail.push(now, x, y);
                    if self.state == State::Clip(Clip::Held) {
                        (self.x, self.y) = self.hanging().clamp(x, y);
                        let least = self.body.height * SHAKE;
                        self.dizzy |=
                            turns(&mut self.shake, (x, y), least, now, SHAKE_WINDOW) >= SHAKES;
                    } else if (x - press.x).hypot(y - press.y) > DRAG_START {
                        self.grab(x, y, now);
                    }
                } else if on_head {
                    let least = self.body.height * RUB;
                    if turns(&mut self.rub, (x, y), least, now, RUB_WINDOW) >= RUBS {
                        self.stroked(now);
                    }
                } else {
                    self.rub = Default::default();
                }
            }
            Event::Up { button: Button::Left, x, .. } => {
                if let Some(press) = self.press.take() {
                    if self.state == State::Clip(Clip::Held) {
                        let speed = self.trail.velocity(now);
                        self.y += self.body.held_down;
                        self.fall(speed, now);
                    } else {
                        self.clicked(x, press.on_head, now);
                    }
                }
            }
            Event::Away => {
                self.away = true;
                self.put_away(now);
            }
            Event::Back => self.touched(now),
            // Keys and the wheel are for the chat box.
            Event::Key(_) | Event::Scroll { .. } | Event::Unfocused => {}
            Event::Up { .. } | Event::Leave | Event::Area { .. } | Event::Closed => {}
        }
        self.react(now);
    }

    /// Brings everything up to `now`.
    pub fn advance(&mut self, now: f64) {
        let time = (now - self.moved).clamp(0.0, 1.0);
        self.moved = now;
        self.drop_old(now);
        if self.bubble.as_ref().is_some_and(|bubble| now >= bubble.until) {
            self.close(now);
        }
        match self.state {
            State::Clip(Clip::Idle) if self.press.is_none() => self.bored(now),
            State::Clip(Clip::Sit) if self.press.is_none() => self.lounge(now),
            State::Clip(Clip::Walk) if !self.telling && now >= self.loop_end(self.trip_at) => {
                self.play(Clip::Trip, now);
            }
            State::Clip(Clip::Walk) => {
                let step = self.body.walk_speed * time;
                let left = self.walk_to - self.x;
                if left.abs() <= step {
                    self.x = self.walk_to;
                    let sits = if self.night { 0.8 } else { 0.35 };
                    if self.telling {
                        if !self.tell(true, now) {
                            self.idle(now);
                        }
                    } else if !self.music.is_on(now) && self.rng.chance(sits) {
                        self.sit(now);
                    } else {
                        self.idle(now);
                    }
                } else {
                    self.x += step * left.signum();
                }
            }
            State::Thrown | State::Clip(Clip::Fall) => {
                let landed = self.flight.advance(time, &self.ground());
                (self.x, self.y) = (self.flight.x, self.flight.y);
                if landed {
                    self.play(Clip::Land, now);
                }
            }
            State::Hidden if now >= self.until => self.summon(now),
            State::Clip(Clip::Wake) if now >= self.until => self.welcome(now),
            State::Clip(Clip::Land) if now >= self.until && self.owns(Clip::Dizzy) => {
                if std::mem::take(&mut self.dizzy) && !self.locked {
                    self.play(Clip::Dizzy, now);
                } else {
                    self.idle(now);
                }
            }
            State::Clip(Clip::Sitdown) if now >= self.until && self.backwards => {
                self.idle(now);
                if self.owns(Clip::Stretch) && now - self.sat > LONG_SIT && self.rng.chance(0.5) {
                    (self.habit, self.habit_at) = (Some(Clip::Stretch), now);
                }
                self.bored(now);
            }
            State::Clip(clip) if now >= self.until && clip.is_seated() => self.sit_on(now),
            State::Clip(Clip::Turn) if now >= self.until => {
                let telling = self.turned;
                self.face(self.walk_to);
                self.play(Clip::Walk, now);
                self.telling = telling;
            }
            State::Clip(Clip::Nod) if now >= self.until => self.play(Clip::Sleep, now),
            State::Clip(_) if now >= self.until && self.then.is_some() => {
                if let Some(clip) = self.then.take() {
                    self.play(clip, now);
                }
            }
            State::Clip(Clip::Headphones) if now >= self.until && self.backwards => {
                self.plan_big(now);
                self.noticed(now);
                self.idle(now);
            }
            State::Clip(Clip::Headphones) if now >= self.until => {
                self.hear(now);
                self.tuned = self.since;
            }
            State::Clip(Clip::Listen | Clip::Dance) if now >= self.until => self.hear(now),
            State::Clip(_) if now >= self.until => self.idle(now),
            _ => {}
        }
        self.react(now);
    }

    /// When the picture or her place will next change by itself.
    pub fn next_change(&self, now: f64) -> f64 {
        if self.state == State::Hidden {
            return self.until;
        }
        let timing = self.timing(self.clip());
        let frame = ((now - self.since) * timing.fps + 1e-6).floor() + 1.0;
        let mut next = self.until;
        let goes_on = timing.loops || timing.hold.is_some();
        if timing.frames > 1 && (goes_on || frame < f64::from(timing.frames)) {
            next = next.min(self.since + frame / timing.fps);
        }
        if let Some(bubble) = &self.bubble {
            // It also shows how many wait, and those can grow too old.
            next = self.waiting.iter().map(Waiting::end).fold(next.min(bubble.until), f64::min);
        }
        let pastime = self.clip().is_pastime() && self.leave == f64::INFINITY;
        let tell = if self.is_free() || pastime { self.tell_at() } else { None };
        next = next.min(tell.unwrap_or(f64::INFINITY));
        match self.state {
            State::Thrown | State::Clip(Clip::Walk | Clip::Fall) => next.min(self.moved + TICK),
            State::Clip(Clip::Idle) if self.press.is_none() => {
                let due = self.headphones_due().min(self.attention_due()).min(self.habit_due());
                next.min(self.small_at).min(self.big_due()).min(due)
            }
            State::Clip(Clip::Sit) if self.press.is_none() => {
                let due = self.headphones_due().min(self.attention_due());
                next.min(self.loop_end(self.small_at)).min(self.rise_due()).min(due)
            }
            State::Clip(Clip::Sulk) => next.min(self.headphones_due()).min(self.attention_due()),
            State::Clip(_) if pastime => {
                next.min(self.busy).min(self.headphones_due()).min(self.attention_due())
            }
            State::Clip(Clip::Pat | Clip::Sitpat) if self.leave == f64::INFINITY => {
                next.min(self.rubbed + PAT_REST)
            }
            _ => next,
        }
    }

    fn clip(&self) -> Clip {
        match self.state {
            State::Clip(clip) => clip,
            State::Thrown => Clip::Fall,
            State::Hidden => Clip::Idle,
        }
    }

    fn timing(&self, clip: Clip) -> Timing {
        self.body.timing[clip as usize]
    }

    fn frame(&self, now: f64) -> u32 {
        let timing = self.timing(self.clip());
        let frame = ((now - self.since) * timing.fps + 1e-6).max(0.0) as u64;
        let frames = u64::from(timing.frames);
        let frame = match timing.hold.map(|(first, end)| (u64::from(first), u64::from(end))) {
            Some((_, end)) if now >= self.leave - 1e-9 => {
                let left = ((now - self.leave) * timing.fps + 1e-6).max(0.0) as u64;
                (end + left).min(frames - 1)
            }
            Some((first, end)) if frame >= first => first + (frame - first) % (end - first),
            _ if timing.loops => frame % frames,
            _ => frame.min(frames - 1),
        };
        (if self.backwards { frames - 1 - frame } else { frame }) as u32
    }

    fn ground(&self) -> Limits {
        Limits::new(self.area, self.body.half_width, self.body.height, 0.0)
    }

    fn hanging(&self) -> Limits {
        Limits::new(self.area, self.body.half_width, self.body.held_up, self.body.held_down)
    }

    /// Puts her back inside.
    fn settle(&mut self) {
        let held = self.state == State::Clip(Clip::Held);
        let limits = if held { self.hanging() } else { self.ground() };
        (self.x, self.y) = limits.clamp(self.x, self.y);
        (self.flight.x, self.flight.y) = (self.x, self.y);
        self.walk_to = self.walk_to.clamp(limits.left, limits.right);
    }

    fn enter(&mut self, state: State, until: f64, now: f64) {
        self.state = state;
        self.since = now;
        self.until = until;
        self.backwards = false;
        self.moved = now;
        self.telling = false;
        self.leave = f64::INFINITY;
        self.then = None;
    }

    /// Has she pictures of her own for it?
    fn owns(&self, clip: Clip) -> bool {
        self.body.own[clip as usize]
    }

    /// Starts a clip. One that neither loops nor holds ends by itself, and with music she looks
    /// around after every loop.
    fn play(&mut self, clip: Clip, now: f64) {
        let endless = clip.loops() && !matches!(clip, Clip::Listen | Clip::Dance);
        // A missing clip may be stood in for by one that loops: once through is enough.
        let endless = endless || self.timing(clip).hold.is_some();
        let until = if endless { f64::INFINITY } else { now + self.timing(clip).length() };
        self.enter(State::Clip(clip), until, now);
    }

    fn idle(&mut self, now: f64) {
        self.play(Clip::Idle, now);
        let wait = self.rng.between(2.0, 6.0);
        self.small_at = self.loop_end(now + wait);
        // Even when something is due, stand for a moment first.
        self.big_at = self.big_at.max(now + 1.0);
        self.habit_at = self.habit_at.max(now + 1.0);
    }

    fn sit(&mut self, now: f64) {
        let (low, high) = if self.night { (180.0, 600.0) } else { (15.0, 50.0) };
        self.sat = now;
        self.seated = now + self.rng.between(low, high);
        self.plan_big(self.seated);
        self.idle_hands = self.rng.chance(PASTIMES);
        if self.owns(Clip::Sitdown) {
            self.play(Clip::Sitdown, now);
        } else {
            self.sit_on(now);
        }
    }

    /// Sits, or goes on sitting.
    fn sit_on(&mut self, now: f64) {
        self.play(Clip::Sit, now);
        self.small_at = now + self.rng.between(2.0, 6.0);
        self.seated = self.seated.max(now + 1.0);
    }

    /// Gets up: sitting down, played backwards.
    fn rise(&mut self, now: f64) {
        if self.owns(Clip::Sitdown) {
            self.play(Clip::Sitdown, now);
            self.backwards = true;
        } else {
            self.idle(now);
        }
    }

    /// When she has sat long enough. She doesn't get up under an open menu.
    fn rise_due(&self) -> f64 {
        if self.menu { f64::INFINITY } else { self.loop_end(self.seated) }
    }

    /// Sitting about: is it time for something?
    fn lounge(&mut self, now: f64) {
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

    /// Takes a book, a cup or a laptop, at most once each time she sits. True if she does.
    fn busy_hands(&mut self, now: f64) -> bool {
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
    fn pick(&mut self, clips: &[(Clip, f64)], last: Option<Clip>) -> Option<Clip> {
        let fits = |clip: Clip| self.owns(clip) && last != Some(clip);
        let left: Vec<_> = clips.iter().filter(|(clip, _)| fits(*clip)).collect();
        let mut at = self.rng.between(0.0, left.iter().map(|(_, weight)| weight).sum());
        let picked = left.iter().find(|(_, weight)| {
            at -= weight;
            at < 0.0
        });
        picked.map(|(clip, _)| *clip)
    }

    fn plan_habit(&mut self, now: f64) {
        let (low, high) = match self.settings.activity {
            _ if self.night => (60.0, 200.0),
            Activity::Calm => (90.0, 240.0),
            Activity::Normal => (35.0, 110.0),
            Activity::Lively => (15.0, 45.0),
        };
        self.habit_at = now + self.rng.between(low, high);
    }

    fn habit_due(&self) -> f64 {
        if self.settings.still || self.menu || self.bubble.is_some() {
            f64::INFINITY
        } else {
            self.loop_end(self.habit_at)
        }
    }

    /// Small things she does for herself. At night she is mostly tired.
    fn indulge(&mut self, now: f64) {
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

    fn plan_big(&mut self, now: f64) {
        let (low, high) = match self.settings.activity {
            _ if self.night => (60.0, 180.0),
            Activity::Calm => (45.0, 120.0),
            Activity::Normal => (15.0, 50.0),
            Activity::Lively => (5.0, 18.0),
        };
        self.big_at = now + self.rng.between(low, high);
    }

    fn plan_dance(&mut self, now: f64) {
        let (low, high) = match self.settings.activity {
            Activity::Calm => (90.0, 240.0),
            Activity::Normal => (30.0, 90.0),
            Activity::Lively => (15.0, 45.0),
        };
        self.dance_at = now + self.rng.between(low, high);
    }

    /// When to put the headphones on, if she may: they start from the first picture of `idle`. She
    /// gets up for music, but not under an open menu.
    fn headphones_due(&self) -> f64 {
        if !self.music.playing || self.press.is_some() {
            return f64::INFINITY;
        }
        match self.state {
            State::Clip(Clip::Idle) => self.loop_end(self.music.noticed()),
            State::Clip(Clip::Sit | Clip::Sulk) if !self.menu => self.music.noticed(),
            State::Clip(clip) if !self.menu && clip.is_pastime() => self.music.noticed(),
            _ => f64::INFINITY,
        }
    }

    /// The user paid attention to her, or couldn't: all is well again.
    fn noticed(&mut self, now: f64) {
        self.ask_at = self.quiet_until.max(now) + self.settings.attention_seconds;
        self.asked = 0;
        self.sulks = false;
    }

    /// When to ask for attention, or to sulk on.
    fn attention_due(&self) -> f64 {
        let not_now = self.settings.still
            || self.night
            || self.menu
            || self.away
            || self.locked
            || self.music.playing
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

    fn ask(&mut self, now: f64) {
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

    /// With the headphones on, at the end of a loop: goes on listening or dancing, or takes them
    /// off.
    fn hear(&mut self, now: f64) {
        // Without a gap, the pictures stay in step with the little notes.
        let start = if now - self.until < 0.1 { self.until } else { now };
        let dancing = self.state == State::Clip(Clip::Dance);
        let may_dance = !(self.settings.still || self.night || self.menu || self.bubble.is_some());
        if !self.music.is_on(now) {
            self.play(Clip::Headphones, now);
            self.backwards = true;
        } else if dancing && may_dance && start < self.dance_until - 1e-6 {
            self.play(Clip::Dance, start);
        } else if self.state == State::Clip(Clip::Listen) && may_dance && now >= self.dance_at {
            // Whole loops, as many as fit.
            let length = self.timing(Clip::Dance).length();
            let loops = self.rng.between(DANCE.0, DANCE.1) / length;
            self.dance_until = start + loops.floor().max((DANCE.0 / length).ceil()) * length;
            self.plan_dance(self.dance_until);
            self.play(Clip::Dance, start);
        } else {
            self.play(Clip::Listen, start);
        }
    }

    /// The end of the loop that runs at `time`: small moves start from its first picture.
    fn loop_end(&self, time: f64) -> f64 {
        let length = self.timing(self.clip()).length();
        self.since + ((time - self.since) / length - 1e-6).ceil().max(0.0) * length
    }

    /// When to stroll or sit, if she may.
    fn big_due(&self) -> f64 {
        if self.settings.still || self.menu || self.bubble.is_some() {
            f64::INFINITY
        } else {
            self.loop_end(self.big_at)
        }
    }

    /// Standing about: is it time for something?
    fn bored(&mut self, now: f64) {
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
            if self.rng.chance(sits) || !self.stroll(now) {
                self.sit(now);
            }
        } else if now >= self.habit_due() {
            self.indulge(now);
        } else if now >= self.small_at {
            let clip = if self.rng.chance(0.75) { Clip::Blink } else { Clip::Look };
            self.play(clip, now);
        }
    }

    /// Would the user see her say good morning, with nothing else going on?
    fn may_greet(&self) -> bool {
        !(self.menu || self.away || self.locked || self.bubble.is_some())
    }

    /// Picks a place to walk to. False if there is no room.
    fn stroll(&mut self, now: f64) -> bool {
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
    fn walk(&mut self, target: f64, telling: bool, now: f64) {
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

    fn face(&mut self, x: f64) {
        self.facing = if x < self.x { Facing::Left } else { Facing::Right };
    }

    /// Any sign of the user ends a nap, except behind a locked screen.
    fn touched(&mut self, now: f64) {
        if std::mem::take(&mut self.away) {
            self.noticed(now);
        }
        if matches!(self.state, State::Clip(Clip::Sleep | Clip::Nod)) && !self.locked {
            self.noticed(now);
            self.play(Clip::Wake, now);
        }
    }

    /// Tells what there is to tell. If there is nothing she waves, unless she did so a short while
    /// ago or it would be wasted.
    fn welcome(&mut self, now: f64) {
        if self.tell(false, now) {
            return;
        }
        if now - self.waved >= WAVE_REST && !self.locked && !self.menu {
            self.waved = now;
            self.greets = false;
            let tired = self.night && self.owns(Clip::Nightwave);
            self.play(if tired { Clip::Nightwave } else { Clip::Wave }, now);
        } else {
            self.idle(now);
        }
    }

    /// Is she doing nothing that has to end first?
    fn is_free(&self) -> bool {
        self.press.is_none()
            && !self.telling
            && matches!(
                self.state,
                State::Clip(
                    Clip::Idle | Clip::Walk | Clip::Sit | Clip::Listen | Clip::Dance | Clip::Sulk
                )
            )
    }

    /// Begins at once what doesn't wait until she is bored: a nap when the user is gone, the next
    /// note, music, or a wish for attention, in this order. True if there was something.
    fn react(&mut self, now: f64) -> bool {
        if !self.stays(now) {
            self.let_go(now);
        }
        if self.clip().is_pastime() {
            return false;
        }
        // A press may still become a drag: then she goes from sulking to that.
        if self.state == State::Clip(Clip::Sulk) && !self.sulks && self.press.is_none() {
            self.idle(now);
        }
        let gone = self.locked || self.away && !self.menu;
        if gone && self.settings.may_nap && (self.is_free() || self.telling) {
            match self.state {
                // Behind the lock screen nobody sees her nod off.
                _ if self.locked || !self.owns(Clip::Nod) => self.play(Clip::Sleep, now),
                State::Clip(Clip::Sit) => self.play(Clip::Nod, now),
                State::Clip(Clip::Idle | Clip::Walk) if self.owns(Clip::Sitdown) => self.sit(now),
                _ => self.play(Clip::Sleep, now),
            }
            return true;
        }
        if let Some(doing) = self.doing.filter(|_| self.menu && self.press.is_none()) {
            let [standing, seated] = doing.clips();
            let clip = match self.state {
                State::Clip(Clip::Idle) => Some(standing),
                State::Clip(Clip::Sit) => Some(seated),
                _ => None,
            };
            if let Some(clip) = clip.filter(|clip| self.owns(*clip)) {
                self.play(clip, now);
                return true;
            }
        }
        // For anything else she gets up first.
        let sits = self.state == State::Clip(Clip::Sit) && self.owns(Clip::Sitdown);
        if sits {
            self.drop_old(now);
            let news = self.press.is_none() && self.tell_at().is_some_and(|at| now >= at);
            let up = news || now >= self.headphones_due() || now >= self.attention_due();
            if up {
                self.rise(now);
            }
            return up;
        }
        if self.is_free() && self.tell(false, now) {
            return true;
        }
        if now >= self.headphones_due() {
            self.noticed(now);
            self.play(Clip::Headphones, now);
            return true;
        }
        let asks = now >= self.attention_due();
        if asks {
            self.ask(now);
        }
        asks
    }

    /// Does what makes her go on with a clip that lasts still hold?
    fn stays(&self, now: f64) -> bool {
        match self.state {
            State::Clip(Clip::Pat | Clip::Sitpat) => now < self.rubbed + PAT_REST && !self.locked,
            State::Clip(clip) if clip.is_pastime() => {
                let wanted = self.away
                    || self.locked
                    || self.menu
                    || self.tell_at().is_some_and(|at| now >= at)
                    || now >= self.headphones_due()
                    || now >= self.attention_due();
                now < self.busy && !wanted
            }
            State::Clip(clip) => {
                let talks = [Doing::Listens, Doing::Thinks, Doing::Speaks]
                    .into_iter()
                    .find(|doing| doing.clips().contains(&clip));
                talks.is_none() || talks == self.doing && self.menu && !self.locked
            }
            _ => true,
        }
    }

    /// Lets a clip that lasts come to its end, after the round it is in.
    fn let_go(&mut self, now: f64) {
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
    fn stroked(&mut self, now: f64) {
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

    /// When the next note may be told. None if there is none, or something other than time is in
    /// the way. What she is doing herself is not looked at.
    fn tell_at(&self) -> Option<f64> {
        let blocked = self.bubble.is_some()
            || self.away
            || self.locked
            || self.menu
            || self.press.is_some()
            || self.waiting.is_empty();
        (!blocked).then(|| self.quiet_until.max(self.closed + NOTE_PAUSE))
    }

    /// Opens the next bubble, or walks to a better place first. False if it can't be told now.
    fn tell(&mut self, arrived: bool, now: f64) -> bool {
        self.drop_old(now);
        if self.tell_at().is_none_or(|at| now < at) {
            return false;
        }
        let middle = self.x.clamp(self.area.0 * 0.25, self.area.0 * 0.75);
        let far = self.body.walk_speed * NOTE_WALK;
        let place = self.x + (middle - self.x).clamp(-far, far);
        let here = arrived || self.settings.still || now - self.closed < NOTE_HERE;
        if here || place == self.x {
            let next = self.waiting.pop_front();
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

    fn close(&mut self, now: f64) {
        self.bubble = None;
        self.closed = now;
        self.plan_big(now);
        self.habit_at = self.habit_at.max(now + NOTE_HERE);
    }

    /// Closes the bubble but keeps its note: it will be shown again, for its full time.
    fn put_away(&mut self, now: f64) {
        if let Some(Bubble { note, .. }) = self.bubble.take() {
            self.waiting.push_front(Waiting { note, since: now });
            self.close(now);
        }
    }

    fn drop_old(&mut self, now: f64) {
        self.waiting.retain(|waiting| now < waiting.end());
    }

    fn clicked(&mut self, x: f64, on_head: bool, now: f64) {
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

    fn grab(&mut self, x: f64, y: f64, now: f64) {
        self.play(Clip::Held, now);
        self.shake = Default::default();
        (self.x, self.y) = self.hanging().clamp(x, y);
    }

    fn fall(&mut self, speed: (f64, f64), now: f64) {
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
fn turns(strokes: &mut [Strokes; 2], at: (f64, f64), least: f64, now: f64, window: f64) -> usize {
    strokes[0].push(now, at.0, least);
    strokes[1].push(now, at.1, least);
    strokes[0].turns(now, window).max(strokes[1].turns(now, window))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: (f64, f64) = (1920.0, 1160.0);

    /// Two pictures that lead in, a round of four, and two that lead out.
    fn holds(clip: Clip) -> Option<(u32, u32)> {
        clip.holds().then_some((2, 6))
    }

    /// Without what would come between in most tests.
    fn body() -> Body {
        let mut own = [true; Clip::COUNT];
        for clip in [Clip::Nod, Clip::Turn, Clip::Sitread, Clip::Sittea, Clip::Sitlaptop] {
            own[clip as usize] = false;
        }
        Body { own, ..whole() }
    }

    fn whole() -> Body {
        let timing = Clip::ALL.map(|clip| Timing {
            frames: 8,
            fps: 8.0,
            loops: clip.loops(),
            hold: holds(clip),
        });
        Body {
            timing,
            half_width: 60.0,
            height: 165.0,
            held_up: 15.0,
            held_down: 150.0,
            walk_speed: 75.0,
            own: [true; Clip::COUNT],
        }
    }

    fn settings() -> Settings {
        Settings {
            activity: Activity::Lively,
            still: false,
            may_nap: true,
            hide_seconds: 3600.0,
            attention_seconds: f64::INFINITY,
        }
    }

    fn note(text: &str, seconds: Option<f64>) -> Note {
        Note { text: text.into(), seconds, ..Note::default() }
    }

    fn keyed(text: &str, key: &str) -> Note {
        Note { text: text.into(), key: Some(key.into()), ..Note::default() }
    }

    /// Runs a brain the way the main loop does, and keeps what it went through.
    struct Run {
        brain: Brain,
        now: f64,
        seen: Vec<State>,
        /// Her state, and when it began.
        state: State,
        since: f64,
        /// The bubble that is open, and all that have closed: text, start and end.
        open: Option<(String, f64)>,
        shown: Vec<(String, f64, f64)>,
        steps: usize,
    }

    impl Run {
        fn new(settings: Settings, seed: u64) -> Run {
            Run::with(body(), settings, seed)
        }

        /// With all of her pictures.
        fn whole(settings: Settings, seed: u64) -> Run {
            Run::with(whole(), settings, seed)
        }

        fn with(body: Body, settings: Settings, seed: u64) -> Run {
            let brain = Brain::new(settings, body, AREA, seed, 0.0);
            let state = State::Clip(Clip::Idle);
            let seen = vec![state];
            Run {
                brain,
                now: 0.0,
                seen,
                state,
                since: 0.0,
                open: None,
                shown: Vec::new(),
                steps: 0,
            }
        }

        fn still() -> Run {
            Run::new(Settings { still: true, ..settings() }, 1)
        }

        /// Looks at her after every change, as the main loop does.
        fn look(&mut self) {
            let state = self.brain.state();
            if self.seen.last() != Some(&state) {
                self.seen.push(state);
            }
            if self.state != state {
                let [listen, dance, headphones] =
                    [Clip::Listen, Clip::Dance, Clip::Headphones].map(State::Clip);
                if let State::Clip(old @ (Clip::Listen | Clip::Dance)) = self.state
                    && [listen, dance, headphones].contains(&state)
                {
                    let loops = (self.now - self.since) / self.brain.timing(old).length();
                    assert!((loops - loops.round()).abs() < 1e-6, "{old:?} cut short: {loops}");
                }
                if state == dance {
                    let Brain { settings, night, menu, .. } = self.brain;
                    assert!(!settings.still && !night && !menu && self.brain.bubble().is_none());
                }
                (self.state, self.since) = (state, self.now);
            }
            let text = self.brain.bubble().map(|note| note.text.clone());
            if text.as_deref() != self.open.as_ref().map(|open| open.0.as_str()) {
                if let Some((text, start)) = self.open.take() {
                    self.shown.push((text, start, self.now));
                }
                self.open = text.map(|text| (text, self.now));
            }
            let Brain { x, y, area, .. } = self.brain;
            assert!(x >= 0.0 && x <= area.0 && y >= 0.0 && y <= area.1, "{x},{y} in {area:?}");
            let Brain { away, locked, menu, state, .. } = self.brain;
            if self.open.is_some() {
                assert!(!away && !locked && !menu && !self.brain.is_quiet(self.now));
                let not_now =
                    [Clip::Walk, Clip::Sit, Clip::Sleep, Clip::Wake, Clip::Sulk].map(State::Clip);
                assert!(state != State::Hidden && !not_now.contains(&state), "{state:?}");
            }
            assert!(state != State::Clip(Clip::Sulk) || !menu && !self.brain.is_quiet(self.now));
            assert!(state != State::Clip(Clip::Sleep) || away || locked, "asleep for no reason");
        }

        fn run(&mut self, seconds: f64) {
            let end = self.now + seconds;
            loop {
                let next = self.brain.next_change(self.now);
                assert!(next > self.now, "no progress in {:?}", self.brain.state());
                self.now = next.min(end);
                self.brain.advance(self.now);
                self.steps += 1;
                self.look();
                if self.now >= end {
                    return;
                }
            }
        }

        fn act(&mut self, act: impl FnOnce(&mut Brain, f64)) {
            self.brain.advance(self.now);
            act(&mut self.brain, self.now);
            self.look();
        }

        fn send(&mut self, event: Event, on_head: bool) {
            self.act(|brain, now| brain.handle(&event, on_head, now));
        }

        fn say(&mut self, note: Note) {
            self.act(|brain, now| brain.say(note, now));
        }

        fn music(&mut self, playing: bool) {
            self.act(|brain, now| brain.music(playing, now));
        }

        /// Still, with music, and with her headphones on.
        fn listening() -> Run {
            let mut run = Run::still();
            run.music(true);
            run.run(5.0);
            assert!(run.is(Clip::Listen));
            run.seen.clear();
            run
        }

        /// The text in the open bubble.
        fn text(&self) -> Option<&str> {
            self.brain.bubble().map(|note| note.text.as_str())
        }

        fn texts(&self) -> Vec<&str> {
            self.shown.iter().map(|(text, ..)| text.as_str()).collect()
        }

        fn click(&mut self, button: Button, on_head: bool) {
            let (x, y) = (self.brain.x, self.brain.y - 100.0);
            self.send(Event::Down { button, x, y }, on_head);
            self.run(0.05);
            self.send(Event::Up { button, x, y }, false);
        }

        /// The pointer goes to and fro on her head so many times, a fifth of a second each.
        fn stroke(&mut self, times: usize) {
            for i in 0..times {
                let x = self.brain.x + if i % 2 == 0 { -15.0 } else { 15.0 };
                self.send(Event::Move { x, y: self.brain.y - 130.0 }, true);
                self.run(0.2);
            }
        }

        /// Sits, and has only just begun to.
        fn seat(&mut self) {
            self.act(|brain, now| brain.sit(now));
            assert!(self.is(Clip::Sitdown));
            self.run(1.0);
            assert!(self.is(Clip::Sit));
        }

        fn is(&self, clip: Clip) -> bool {
            self.brain.state() == State::Clip(clip)
        }

        fn saw(&self, clip: Clip) -> bool {
            self.seen.contains(&State::Clip(clip))
        }
    }

    #[test]
    fn lives_an_ordinary_life() {
        for seed in 0..20 {
            let mut run = Run::new(settings(), seed);
            run.run(1200.0);
            for clip in [Clip::Idle, Clip::Blink, Clip::Look, Clip::Walk, Clip::Sit] {
                assert!(run.saw(clip), "seed {seed} never did {clip:?}");
            }
            for clip in [Clip::Sleep, Clip::Wave, Clip::Happy, Clip::Fall, Clip::Annoyed] {
                assert!(!run.saw(clip), "seed {seed} did {clip:?} unasked");
            }
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_life() {
        let life = |seed| {
            let mut run = Run::new(settings(), seed);
            run.run(600.0);
            (run.seen, run.brain.x)
        };
        assert_eq!(life(7), life(7));
        assert_ne!(life(7), life(8));
    }

    #[test]
    fn still_means_still() {
        let mut run = Run::still();
        run.run(3600.0);
        for clip in [Clip::Walk, Clip::Sit, Clip::Sleep] {
            assert!(!run.saw(clip));
        }
        assert_eq!((run.brain.x, run.brain.y), (AREA.0 / 2.0, AREA.1));
    }

    #[test]
    fn naps_wakes_and_waves_but_not_too_often() {
        let mut run = Run::still();
        run.send(Event::Away, false);
        assert!(run.is(Clip::Sleep));
        run.run(500.0);
        assert!(run.is(Clip::Sleep));
        run.send(Event::Back, false);
        assert!(run.is(Clip::Wake));
        run.run(1.1);
        assert!(run.is(Clip::Wave));
        run.run(1.1);
        assert!(run.is(Clip::Idle));

        run.seen.clear();
        run.send(Event::Away, false);
        run.run(20.0);
        run.send(Event::Back, false);
        run.run(3.0);
        assert!(run.saw(Clip::Wake) && !run.saw(Clip::Wave), "{:?}", run.seen);

        run.run(200.0);
        run.send(Event::Away, false);
        run.send(Event::Back, false);
        run.run(1.1);
        assert!(run.is(Clip::Wave));
    }

    #[test]
    fn a_click_or_a_hover_wakes_her_at_once() {
        let (x, y) = (900.0, 1100.0);
        for event in [Event::Move { x, y }, Event::Down { button: Button::Left, x, y }] {
            let mut run = Run::still();
            run.send(Event::Away, false);
            run.run(30.0);
            run.send(event, false);
            assert!(run.is(Clip::Wake), "{event:?}");
            // The idle source notices a little later; that changes nothing.
            run.run(0.5);
            run.send(Event::Back, false);
            run.send(Event::Up { button: Button::Left, x, y }, false);
            run.run(0.6);
            assert!(run.is(Clip::Wave), "{event:?}: {:?}", run.seen);
        }
    }

    #[test]
    fn does_not_nap_when_told_not_to() {
        let mut run = Run::new(Settings { may_nap: false, ..settings() }, 3);
        run.send(Event::Away, false);
        run.run(600.0);
        assert!(!run.saw(Clip::Sleep));
    }

    #[test]
    fn leaving_during_another_clip_still_leads_to_a_nap() {
        let mut run = Run::still();
        run.click(Button::Left, true);
        run.send(Event::Away, false);
        assert!(run.is(Clip::Happy));
        run.run(2.0);
        assert!(run.is(Clip::Sleep));
    }

    #[test]
    fn petting_the_head_makes_her_happy() {
        let mut run = Run::still();
        run.click(Button::Left, true);
        assert!(run.is(Clip::Happy));
        run.run(1.1);
        assert!(run.is(Clip::Idle));
    }

    #[test]
    fn a_click_elsewhere_gets_a_look() {
        let mut run = Run::still();
        run.click(Button::Left, false);
        assert!(run.is(Clip::Look));
    }

    #[test]
    fn many_pokes_annoy_her() {
        let mut run = Run::still();
        for _ in 0..POKES {
            assert!(!run.is(Clip::Annoyed));
            run.click(Button::Left, true);
            run.run(0.2);
        }
        assert!(run.is(Clip::Annoyed));
        run.run(5.0);
        // Slow petting is fine.
        run.seen.clear();
        for _ in 0..10 {
            run.click(Button::Left, true);
            run.run(1.5);
        }
        assert!(!run.saw(Clip::Annoyed) && run.saw(Clip::Happy));
    }

    #[test]
    fn hides_for_an_hour_or_until_called() {
        let mut run = Run::still();
        run.act(Brain::hide);
        assert_eq!(run.brain.state(), State::Hidden);
        run.run(3590.0);
        assert_eq!(run.brain.state(), State::Hidden);
        run.run(20.0);
        assert_ne!(run.brain.state(), State::Hidden);

        run.act(Brain::hide);
        run.run(10.0);
        run.brain.summon(run.now);
        assert_ne!(run.brain.state(), State::Hidden);
        let state = run.brain.state();
        run.brain.summon(run.now);
        assert_eq!(run.brain.state(), state, "calling her twice changes nothing");
    }

    #[test]
    fn a_small_move_is_still_a_click() {
        let mut run = Run::still();
        let (x, y) = (run.brain.x, run.brain.y - 120.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.send(Event::Move { x: x + 3.0, y: y + 2.0 }, false);
        run.send(Event::Up { button: Button::Left, x: x + 3.0, y: y + 2.0 }, false);
        assert!(run.is(Clip::Happy));
    }

    #[test]
    fn can_be_carried_and_thrown() {
        for seed in 0..300 {
            let mut run = Run::new(settings(), seed);
            let mut rng = Rng::new(seed ^ 0xabcd);
            let (mut x, mut y) = (run.brain.x, run.brain.y - 100.0);
            run.send(Event::Down { button: Button::Left, x, y }, true);
            let (dx, dy) = (rng.between(-90.0, 90.0), rng.between(-90.0, 30.0));
            for _ in 0..15 {
                run.run(0.012);
                (x, y) = (x + dx, y + dy);
                run.send(Event::Move { x, y }, false);
            }
            assert!(run.is(Clip::Held));
            assert!(run.brain.y <= AREA.1 - 150.0, "her feet are above the floor");
            if rng.chance(0.3) {
                let area = (rng.between(200.0, 1900.0), rng.between(200.0, 1100.0));
                run.brain.resize(area, body(), run.now);
            }
            run.send(Event::Up { button: Button::Left, x, y }, false);
            if rng.chance(0.3) {
                run.run(0.1);
                let area = (rng.between(200.0, 1900.0), rng.between(200.0, 1100.0));
                run.brain.resize(area, body(), run.now);
            }
            run.run(8.0);
            assert!(run.saw(Clip::Land), "seed {seed}: {:?}", run.seen);
            assert_eq!(run.brain.y, run.brain.area.1);
        }
    }

    #[test]
    fn hangs_from_the_pointer() {
        let mut run = Run::still();
        let (x, y) = (run.brain.x, run.brain.y - 150.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.send(Event::Move { x: 400.0, y: 300.0 }, false);
        assert_eq!((run.brain.x, run.brain.y), (400.0, 300.0));
        run.run(1.0);
        run.send(Event::Up { button: Button::Left, x: 400.0, y: 300.0 }, false);
        assert!(run.is(Clip::Fall), "let go at rest, she drops");
        assert_eq!(run.brain.y, 450.0, "her body stays where it was");
        run.run(3.0);
        assert!(run.is(Clip::Idle) || run.is(Clip::Blink) || run.is(Clip::Look));
    }

    #[test]
    fn follows_the_floor() {
        let mut run = Run::still();
        run.brain.resize((800.0, 600.0), body(), run.now);
        assert_eq!(run.brain.y, 600.0);
        assert!(run.is(Clip::Idle));
        run.brain.resize((1920.0, 1160.0), body(), run.now);
        assert!(run.is(Clip::Fall));
        run.run(2.0);
        assert_eq!(run.brain.y, 1160.0);
    }

    #[test]
    fn sleeps_between_pictures_when_idle() {
        let mut run = Run::still();
        run.run(0.01);
        let next = run.brain.next_change(run.now);
        assert!((next - 0.125).abs() < 1e-9, "{next}");
    }

    #[test]
    fn hiding_for_no_time_is_over_at_once() {
        let mut run = Run::new(Settings { hide_seconds: 0.0, still: true, ..settings() }, 1);
        run.act(Brain::hide);
        assert_eq!(run.brain.state(), State::Hidden);
        assert_eq!(run.brain.next_change(run.now), run.now);
        run.act(|_, _| {});
        assert!(run.is(Clip::Wave));
    }

    #[test]
    fn hiding_ends_a_drag() {
        let mut run = Run::still();
        let (x, y) = (run.brain.x, run.brain.y - 150.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.send(Event::Move { x: 400.0, y: 300.0 }, false);
        run.act(Brain::hide);
        run.send(Event::Move { x: 500.0, y: 300.0 }, false);
        run.send(Event::Up { button: Button::Left, x: 500.0, y: 300.0 }, false);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.send(Event::Move { x: 400.0, y: 300.0 }, false);
        assert_eq!(run.brain.state(), State::Hidden);
        run.act(Brain::summon);
        assert_eq!(run.brain.y, AREA.1);
    }

    #[test]
    fn the_right_button_and_a_leaving_pointer_are_not_her_business() {
        let mut run = Run::new(settings(), 4);
        for asleep in [false, true] {
            if asleep {
                run.send(Event::Away, false);
            }
            let (state, since) = (run.brain.state, run.brain.since);
            run.send(Event::Leave, false);
            run.click(Button::Right, true);
            run.send(Event::Leave, false);
            assert_eq!((run.brain.state, run.brain.since), (state, since));
            assert_eq!(run.brain.away, asleep);
        }
    }

    #[test]
    fn remembers_when_she_was_petted() {
        let mut run = Run::still();
        assert_eq!(run.brain.petted(), None);
        run.click(Button::Left, false);
        assert_eq!(run.brain.petted(), None, "a look is no petting");
        run.run(5.0);
        run.click(Button::Left, true);
        let start = run.now;
        assert_eq!(run.brain.petted(), Some(start));
        run.run(0.3);
        run.click(Button::Left, true);
        assert_eq!(run.brain.petted(), Some(start), "still the same joy");
    }

    #[test]
    fn a_note_opens_with_a_wave_and_closes_when_read() {
        let long = "x".repeat(100);
        let longest = "\u{e9}".repeat(400);
        for (note, time) in [
            (note("done", None), 6.0),
            (note(&long, None), 10.0),
            (note(&longest, None), 20.0),
            (note("done", Some(2.5)), 2.5),
            (note(&longest, Some(45.0)), 45.0),
        ] {
            let mut run = Run::still();
            run.run(3.05);
            // A wave a moment ago is no reason not to wave.
            run.brain.waved = run.now;
            let start = run.now;
            run.say(note.clone());
            assert!(run.is(Clip::Wave));
            assert_eq!(run.brain.bubble(), Some(&note));
            run.run(60.0);
            let [(_, from, to)] = run.shown[..] else { panic!("{:?}", run.shown) };
            assert_eq!(from, start);
            assert!((to - from - time).abs() < 1e-9, "{time}: {from} to {to}");
        }
    }

    #[test]
    fn a_lasting_note_waits_for_the_click() {
        let mut run = Run::still();
        run.say(note("look", Some(0.0)));
        run.run(4000.0);
        assert_eq!(run.text(), Some("look"));
        run.act(Brain::dismiss);
        assert_eq!(run.text(), None);
        run.act(Brain::dismiss);
        run.run(60.0);
        assert_eq!(run.texts(), ["look"]);
    }

    #[test]
    fn walks_towards_the_middle_to_tell() {
        // Her walk is 75 a second, so 187.5 at most.
        for (x, expected) in [
            (100.0, 287.5),
            (400.0, 480.0),
            (480.0, 480.0),
            (900.0, 900.0),
            (1500.0, 1440.0),
            (1800.0, 1612.5),
        ] {
            for sitting in [false, true] {
                let mut run = Run::new(settings(), 9);
                run.brain.x = x;
                if sitting {
                    run.brain.sit_on(0.0);
                    run.look();
                }
                run.say(note("hello", None));
                if sitting {
                    // She gets up first.
                    assert!(run.is(Clip::Sitdown) && run.brain.backwards && run.text().is_none());
                    run.run(1.0);
                }
                let begin = run.now;
                assert_eq!(run.is(Clip::Walk), x != expected);
                assert_eq!(run.text().is_none(), x != expected);
                while run.text().is_none() {
                    let time = run.now - begin;
                    assert!(run.is(Clip::Walk) && time < 2.5 + 2.0 * TICK, "{x}: {time}");
                    run.run(TICK);
                }
                assert!(run.is(Clip::Wave));
                assert!((run.brain.x - expected).abs() < 1e-6, "{x}: {}", run.brain.x);
            }
        }
    }

    #[test]
    fn a_stroll_ends_when_there_is_news() {
        let mut run = Run::new(settings(), 2);
        run.brain.x = 960.0;
        run.brain.walk_to = 1800.0;
        run.brain.play(Clip::Walk, 0.0);
        run.run(1.0);
        run.say(note("news", None));
        assert!(run.is(Clip::Wave) && run.text() == Some("news"));
    }

    #[test]
    fn tells_from_where_she_is_when_told_to_be_still() {
        let mut run = Run::still();
        run.brain.x = 100.0;
        run.say(note("hello", None));
        assert_eq!(run.text(), Some("hello"));
        run.run(30.0);
        assert_eq!(run.brain.x, 100.0);
        assert!(!run.saw(Clip::Walk));
    }

    #[test]
    fn stays_with_an_open_bubble() {
        for seed in 0..10 {
            let mut run = Run::new(settings(), seed);
            run.say(note("look", Some(0.0)));
            run.run(3.0);
            let x = run.brain.x;
            run.seen.clear();
            // Walking, sitting and napping are checked at every step.
            run.run(400.0);
            assert_eq!(run.brain.x, x);
            assert!(run.saw(Clip::Blink) && run.saw(Clip::Look));
            run.act(Brain::dismiss);
            run.seen.clear();
            run.run(100.0);
            assert!(run.saw(Clip::Walk) || run.saw(Clip::Sit), "life goes on");
        }
    }

    #[test]
    fn can_be_petted_and_carried_with_an_open_bubble() {
        let mut run = Run::still();
        run.say(note("look", Some(0.0)));
        run.run(2.0);
        run.click(Button::Left, true);
        assert!(run.is(Clip::Happy));
        let (x, y) = (run.brain.x, run.brain.y - 100.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        for step in 1..10 {
            run.run(0.01);
            run.send(Event::Move { x: x + 20.0 * f64::from(step), y: 400.0 }, false);
        }
        assert!(run.is(Clip::Held));
        run.send(Event::Up { button: Button::Left, x: x + 180.0, y: 400.0 }, false);
        assert_eq!(run.brain.state(), State::Thrown);
        run.run(5.0);
        assert!(run.saw(Clip::Land));
        assert_eq!(run.text(), Some("look"));
        assert!(run.shown.is_empty(), "it was open all the time");
    }

    #[test]
    fn notes_take_turns_without_another_walk() {
        let mut run = Run::new(settings(), 5);
        run.brain.x = 80.0;
        for text in ["one", "two", "three"] {
            run.say(note(text, None));
        }
        assert_eq!(run.brain.more(), 3);
        run.run(3.0);
        assert_eq!((run.text(), run.brain.more()), (Some("one"), 2));
        run.seen.clear();
        run.run(18.0);
        run.act(Brain::dismiss);
        assert_eq!(run.texts(), ["one", "two", "three"]);
        assert!(!run.saw(Clip::Walk), "{:?}", run.seen);
        for pair in run.shown.windows(2) {
            let pause = pair[1].1 - pair[0].2;
            // A blink may have to end first.
            assert!((NOTE_PAUSE..NOTE_PAUSE + 1.1).contains(&pause), "{pause}");
        }
    }

    #[test]
    fn the_same_key_takes_the_place_of_the_old_note() {
        let mut run = Run::still();
        run.say(keyed("a1", "a"));
        run.say(keyed("b1", "b"));
        run.say(note("no key", None));
        run.say(keyed("c1", "c"));
        run.say(keyed("b2", "b"));
        run.say(note("no key either", None));
        assert_eq!(run.brain.more(), 4);
        run.run(5.0);
        run.say(keyed("a2", "a"));
        assert_eq!((run.text(), run.brain.more()), (Some("a2"), 4));
        run.run(5.9);
        assert_eq!(run.text(), Some("a2"), "its time began anew");
        run.run(60.0);
        assert_eq!(run.texts(), ["a1", "a2", "b2", "no key", "c1", "no key either"]);
    }

    #[test]
    fn a_note_can_be_taken_back() {
        let mut run = Run::still();
        for (text, key) in [("one", "1"), ("two", "2"), ("three", "3")] {
            run.say(keyed(text, key));
        }
        run.act(|brain, now| brain.unsay("2", now));
        run.act(|brain, now| brain.unsay("nobody", now));
        assert_eq!((run.text(), run.brain.more()), (Some("one"), 1));
        run.act(|brain, now| brain.unsay("1", now));
        assert_eq!(run.text(), None);
        run.run(60.0);
        assert_eq!(run.texts(), ["one", "three"]);

        // Taken back on the way there: she has nothing to say any more.
        let mut run = Run::new(settings(), 1);
        run.brain.x = 100.0;
        run.say(keyed("one", "1"));
        run.run(1.0);
        run.act(|brain, now| brain.unsay("1", now));
        run.run(2.0);
        assert!(!run.saw(Clip::Wave) && run.shown.is_empty() && run.open.is_none());
    }

    #[test]
    fn remembers_only_so_many_notes() {
        let mut run = Run::still();
        for i in 0..30 {
            run.say(note(&i.to_string(), Some(1.0)));
        }
        assert_eq!((run.text(), run.brain.more()), (Some("0"), MAX_NOTES - 1));
        run.run(100.0);
        let kept: Vec<String> =
            std::iter::once(0).chain(11..30).map(|i: i32| i.to_string()).collect();
        assert_eq!(run.texts(), kept);

        run.act(|brain, now| brain.quiet(Some(60.0), now));
        for i in 0..30 {
            run.say(note(&i.to_string(), None));
        }
        assert_eq!(run.brain.more(), MAX_NOTES);
    }

    type Act = fn(&mut Brain, f64);

    /// All that keeps notes waiting, with how it ends. The first two end by themselves too.
    const PAUSES: [(&str, Act, Act); 5] = [
        ("hidden", Brain::hide, Brain::summon),
        ("quiet", |b, t| b.quiet(Some(3600.0), t), |b, t| b.quiet(None, t)),
        ("away", |b, t| b.handle(&Event::Away, false, t), |b, t| b.handle(&Event::Back, false, t)),
        ("locked", |b, t| b.locked(true, t), |b, t| b.locked(false, t)),
        ("menu", |b, t| b.hold(true, t), |b, t| b.hold(false, t)),
    ];

    #[test]
    fn an_interrupted_note_is_shown_again_in_full() {
        for (name, start, end) in PAUSES {
            for time in [0.0, 0.3, 40.0, 1800.0] {
                let mut run = Run::still();
                run.say(note("first", None));
                run.say(note("second", None));
                run.run(4.0);
                run.act(start);
                assert_eq!((run.text(), run.brain.more()), (None, 2), "{name}");
                run.run(time);
                assert_eq!(run.shown.len(), 1, "{name}");
                run.act(end);
                run.run(30.0);
                let texts = ["first", "first", "second"];
                assert_eq!(run.texts(), texts, "{name} for {time}");
                let (_, from, to) = run.shown[1];
                assert!((to - from - 6.0).abs() < 1e-9, "{name}: {from} to {to}");
            }
        }
    }

    #[test]
    fn notes_wait_while_something_is_in_the_way() {
        for (name, start, end) in PAUSES {
            let mut run = Run::new(settings(), 3);
            run.act(start);
            run.say(note("hello", None));
            run.run(500.0);
            assert!(run.open.is_none() && run.shown.is_empty(), "{name}");
            run.act(end);
            run.run(5.0);
            assert_eq!(run.text(), Some("hello"), "{name}");
        }
    }

    #[test]
    fn an_hour_of_hiding_or_quiet_costs_no_note() {
        for (name, start, _) in &PAUSES[..2] {
            let mut run = Run::still();
            run.say(note("shown", None));
            run.say(note("waiting", None));
            run.run(4.0);
            run.act(start);
            run.run(3599.0);
            assert_eq!(run.shown.len(), 1, "{name}");
            run.run(20.0);
            assert_eq!(run.texts(), ["shown", "shown", "waiting"], "{name}");
        }
    }

    #[test]
    fn old_notes_are_dropped() {
        for (seconds, wait, told) in [
            (None, 3500.0, true),
            (None, 3700.0, false),
            (Some(5.0), 3700.0, false),
            (Some(0.0), 3700.0, true),
            (Some(0.0), 7.9 * 3600.0, true),
            (Some(0.0), 8.1 * 3600.0, false),
        ] {
            let mut run = Run::still();
            run.act(|brain, now| brain.locked(true, now));
            run.say(note("hello", seconds));
            run.run(wait);
            run.act(|brain, now| brain.locked(false, now));
            run.run(3.0);
            assert_eq!(run.text().is_some(), told, "{seconds:?} after {wait}");
        }
    }

    #[test]
    fn a_note_behind_a_lasting_one_grows_old_on_time() {
        let mut body = body();
        for timing in &mut body.timing {
            timing.frames = 1;
        }
        let mut run = Run::still();
        run.act(|brain, now| brain.resize(AREA, body, now));
        run.say(note("look", Some(0.0)));
        run.say(note("news", None));
        run.run(NOTE_WAIT - 0.01);
        assert_eq!(run.brain.more(), 1);
        run.run(0.02);
        assert_eq!((run.text(), run.brain.more()), (Some("look"), 0));
    }

    #[test]
    fn no_note_while_she_is_in_the_air() {
        let mut run = Run::still();
        let (x, y) = (run.brain.x, run.brain.y - 150.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.say(note("hello", None));
        run.run(1.0);
        assert_eq!(run.text(), None, "she is held by a finger");
        run.send(Event::Move { x: 700.0, y: 200.0 }, false);
        run.run(3.0);
        assert!(run.is(Clip::Held) && run.text().is_none());
        run.send(Event::Up { button: Button::Left, x: 700.0, y: 200.0 }, false);
        while !run.is(Clip::Idle) && !run.is(Clip::Wave) {
            assert_eq!(run.text(), None, "{:?}", run.brain.state());
            run.run(0.05);
        }
        assert!(run.saw(Clip::Land));
        assert_eq!(run.text(), Some("hello"), "as soon as she stands");
    }

    #[test]
    fn quiet_ends_on_time() {
        // One picture a clip: nothing but the note wakes the main loop.
        let mut body = body();
        for timing in &mut body.timing {
            timing.frames = 1;
        }
        for sitting in [false, true] {
            let mut run = Run::still();
            run.act(|brain, now| brain.resize(AREA, body, now));
            if sitting {
                run.act(|brain, now| {
                    brain.sit_on(now);
                    brain.seated = 1e6;
                });
            }
            run.act(|brain, now| brain.quiet(Some(30.0), now));
            assert!(run.brain.is_quiet(29.9) && !run.brain.is_quiet(30.0));
            run.say(note("hello", Some(0.0)));
            run.run(60.0);
            let (_, from) = run.open.as_ref().expect("the bubble is open");
            // A blink may have to end first, and she may have to get up.
            assert!((30.0..30.4).contains(from), "{from}");
        }
        let mut run = Run::still();
        run.act(|brain, now| brain.quiet(Some(0.0), now));
        assert!(!run.brain.is_quiet(run.now));
    }

    #[test]
    fn a_waiting_note_takes_the_place_of_the_greeting() {
        for (start, end) in [(PAUSES[2].1, PAUSES[2].2), (PAUSES[3].1, PAUSES[3].2)] {
            let mut run = Run::still();
            run.act(start);
            assert!(run.is(Clip::Sleep));
            run.say(note("hello", None));
            run.run(100.0);
            run.seen.clear();
            run.act(end);
            run.run(30.0);
            let waves = run.seen.iter().filter(|state| **state == State::Clip(Clip::Wave));
            assert_eq!(waves.count(), 1, "{:?}", run.seen);
            assert_eq!(run.texts(), ["hello"]);
        }
    }

    #[test]
    fn sleeps_behind_a_locked_screen() {
        let sleeps = |start: Clip| {
            let mut run = Run::new(settings(), 6);
            run.act(|brain, now| match start {
                Clip::Walk => assert!(brain.stroll(now)),
                Clip::Sit => brain.sit_on(now),
                _ => {}
            });
            assert!(run.is(start));
            run.act(|brain, now| brain.locked(true, now));
            assert!(run.is(Clip::Sleep), "{start:?}");
            run
        };
        sleeps(Clip::Walk);
        sleeps(Clip::Sit);
        let mut run = sleeps(Clip::Idle);
        // The password is typed, and the pointer moves.
        run.run(700.0);
        run.send(Event::Away, false);
        run.run(700.0);
        run.send(Event::Back, false);
        run.send(Event::Move { x: 900.0, y: 1100.0 }, false);
        run.click(Button::Left, true);
        run.run(5.0);
        run.act(|brain, now| brain.locked(true, now));
        assert!(run.is(Clip::Sleep));
        assert!(!run.saw(Clip::Wake));
        run.act(|brain, now| brain.locked(false, now));
        assert!(run.is(Clip::Wake));
        run.run(1.1);
        assert!(run.is(Clip::Wave));
    }

    #[test]
    fn unlocking_counts_as_coming_back() {
        // The idle source may notice only later.
        let mut run = Run::still();
        run.act(|brain, now| brain.locked(true, now));
        run.send(Event::Away, false);
        run.act(|brain, now| brain.locked(false, now));
        run.run(1.1);
        assert!(run.is(Clip::Wave));
        run.send(Event::Back, false);
        run.run(5.0);
        assert!(!run.is(Clip::Sleep));
        while !run.is(Clip::Idle) {
            run.run(0.1);
        }
        // Hearing once more that nothing is locked is no sign of the user.
        run.send(Event::Away, false);
        run.act(|brain, now| brain.locked(false, now));
        assert!(run.is(Clip::Sleep));
    }

    #[test]
    fn a_lock_does_not_make_her_nap_when_told_not_to() {
        let mut run = Run::new(Settings { may_nap: false, still: true, ..settings() }, 3);
        run.act(|brain, now| brain.locked(true, now));
        run.say(note("hello", None));
        run.run(100.0);
        assert!(!run.saw(Clip::Sleep) && run.open.is_none());
        run.act(|brain, now| brain.locked(false, now));
        assert_eq!(run.text(), Some("hello"));
    }

    #[test]
    fn a_lock_in_the_middle_of_something() {
        // While she is carried: she comes down first.
        let mut run = Run::still();
        let (x, y) = (run.brain.x, run.brain.y - 150.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.send(Event::Move { x: 700.0, y: 200.0 }, false);
        run.act(|brain, now| brain.locked(true, now));
        assert!(run.is(Clip::Held));
        run.send(Event::Up { button: Button::Left, x: 700.0, y: 200.0 }, false);
        run.run(5.0);
        assert!(run.is(Clip::Sleep));

        // Between the two halves of a click: the second never comes.
        let mut run = Run::still();
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.act(|brain, now| brain.locked(true, now));
        assert!(run.is(Clip::Sleep));

        // While she hides: nobody sees her come back, so she doesn't wave yet.
        let mut run = Run::new(Settings { hide_seconds: 60.0, still: true, ..settings() }, 1);
        run.act(Brain::hide);
        run.act(|brain, now| brain.locked(true, now));
        run.run(100.0);
        assert!(run.is(Clip::Sleep) && !run.saw(Clip::Wave));
        run.act(|brain, now| brain.locked(false, now));
        run.run(1.1);
        assert!(run.is(Clip::Wave));
    }

    #[test]
    fn stands_still_under_an_open_menu() {
        for seed in 0..10 {
            let mut run = Run::new(settings(), seed);
            run.act(|brain, now| assert!(brain.stroll(now)));
            run.run(0.5);
            run.act(|brain, now| brain.hold(true, now));
            assert!(run.is(Clip::Idle));
            let x = run.brain.x;
            run.seen.clear();
            run.run(300.0);
            assert_eq!(run.brain.x, x);
            assert!(run.saw(Clip::Blink) && run.saw(Clip::Look));
            for clip in [Clip::Walk, Clip::Sit, Clip::Wave] {
                assert!(!run.saw(clip), "{clip:?}");
            }
            run.act(|brain, now| brain.hold(false, now));
            assert!(run.is(Clip::Idle) || run.is(Clip::Blink) || run.is(Clip::Look));
            run.run(100.0);
            assert!(run.saw(Clip::Walk) || run.saw(Clip::Sit));

            // If she sat, she stays seated, for as long as it takes.
            run.act(|brain, now| brain.sit(now));
            run.act(|brain, now| brain.hold(true, now));
            run.run(300.0);
            assert!(run.brain.clip().is_seated());
            run.act(|brain, now| brain.hold(false, now));
            run.seen.clear();
            run.run(6.0);
            assert!(run.saw(Clip::Idle));
        }
        // It opened on a sleeping her: she wakes, but the wave would move her.
        let mut run = Run::still();
        run.send(Event::Away, false);
        run.send(Event::Back, false);
        run.act(|brain, now| brain.hold(true, now));
        run.run(5.0);
        assert!(!run.saw(Clip::Wave) && !run.is(Clip::Wake));
    }

    #[test]
    fn nights_are_quiet() {
        // Strolls an hour, and the share of the time she sits.
        let life = |activity, night| {
            let hours = 100.0;
            let mut run = Run::new(Settings { activity, ..settings() }, 11);
            run.brain.night(night, 0.0);
            let (mut strolls, mut sat) = (0.0, 0.0);
            let mut before = run.brain.state();
            while run.now < hours * 3600.0 {
                let next = run.brain.next_change(run.now);
                if before == State::Clip(Clip::Sit) {
                    sat += next - run.now;
                }
                run.now = next;
                run.brain.advance(next);
                let state = run.brain.state();
                if state != before && state == State::Clip(Clip::Walk) {
                    strolls += 1.0;
                }
                before = state;
            }
            (strolls / hours, sat / hours / 3600.0)
        };
        let calm = life(Activity::Calm, false);
        for activity in [Activity::Calm, Activity::Normal, Activity::Lively] {
            let (day, night) = (life(activity, false), life(activity, true));
            assert!(night.0 > 0.5 && night.0 < calm.0 / 2.0, "{activity:?}: {day:?} {night:?}");
            assert!(night.1 > 1.25 * day.1 && night.1 > 0.6, "{activity:?}: {day:?} {night:?}");
        }
    }

    fn clips(run: &Run) -> Vec<&'static str> {
        run.seen.iter().map(|state| state.name()).collect()
    }

    #[test]
    fn puts_the_headphones_on_and_takes_them_off() {
        let mut run = Run::still();
        run.run(10.0);
        run.seen.clear();
        run.music(true);
        run.run(1.95);
        assert!(!run.saw(Clip::Headphones), "not yet");
        while !run.is(Clip::Headphones) {
            run.run(0.05);
        }
        // A blink and the rest of a loop at most.
        let start = run.now;
        assert!((12.0..14.2).contains(&start), "{start}");
        let frame = |run: &Run| run.brain.pose(run.now).frame;
        assert_eq!((frame(&run), run.brain.listening(run.now)), (0, None));
        run.run(0.9);
        assert_eq!(frame(&run), 7);
        run.run(0.1);
        assert!(run.is(Clip::Listen) && run.brain.listening(run.now).unwrap() < 0.05);
        run.seen.clear();
        run.run(600.0);
        assert_eq!(clips(&run), ["listen"]);
        assert!(run.brain.listening(run.now).unwrap() > 599.0);

        run.music(false);
        run.run(3.95);
        assert!(run.is(Clip::Listen));
        while run.is(Clip::Listen) {
            run.run(0.01);
        }
        assert!(run.is(Clip::Headphones) && run.brain.listening(run.now).is_none());
        // Backwards: from the last picture to the first.
        let mut frames = vec![frame(&run)];
        while run.is(Clip::Headphones) {
            frames.push(frame(&run));
            run.run(0.01);
        }
        frames.dedup();
        assert_eq!(frames, [7, 6, 5, 4, 3, 2, 1, 0]);
        run.seen.clear();
        run.run(300.0);
        assert!(!run.saw(Clip::Listen) && run.saw(Clip::Blink));
    }

    #[test]
    fn the_first_look_backwards_is_the_last_picture() {
        let mut run = Run::listening();
        run.music(false);
        while run.is(Clip::Listen) {
            let next = run.brain.next_change(run.now);
            run.run(next - run.now);
        }
        assert_eq!(run.brain.pose(run.now).frame, 7);
    }

    #[test]
    fn short_sounds_and_short_pauses_change_nothing() {
        let mut run = Run::still();
        for _ in 0..20 {
            run.music(true);
            run.run(1.9);
            run.music(false);
            run.run(0.5);
        }
        run.run(10.0);
        assert!(!run.saw(Clip::Headphones));

        let mut run = Run::listening();
        for pause in [3.9, 0.0, 1.0, 2.5] {
            run.music(false);
            run.run(pause);
            run.music(true);
            run.run(1.0);
        }
        run.run(30.0);
        assert_eq!(clips(&run), ["listen"]);

        // It ends while she puts them on, and begins again while she takes them off.
        let mut run = Run::still();
        run.music(true);
        while !run.is(Clip::Headphones) {
            run.run(0.05);
        }
        run.brain.music = Music { playing: false, since: f64::NEG_INFINITY };
        run.run(1.0);
        assert!(run.is(Clip::Headphones) && run.brain.backwards, "off again at once");
        run.brain.music = Music { playing: true, since: f64::NEG_INFINITY };
        run.run(1.0);
        assert!(run.is(Clip::Headphones) && !run.brain.backwards, "and on");
    }

    #[test]
    fn dances_now_and_then() {
        for (activity, low, high) in
            [(Activity::Calm, 90, 240), (Activity::Normal, 30, 90), (Activity::Lively, 15, 45)]
        {
            let mut run = Run::new(Settings { activity, ..settings() }, 5);
            run.music(true);
            let mut spans = Vec::new();
            let (mut state, mut since) = (run.brain.state(), 0.0);
            while run.now < 3600.0 {
                let next = run.brain.next_change(run.now);
                run.run(next - run.now);
                if run.brain.state() != state {
                    spans.push((state, run.now - since));
                    (state, since) = (run.brain.state(), run.now);
                }
            }
            let of = |clip| {
                let spans = spans.iter().filter(move |span| span.0 == State::Clip(clip));
                spans.map(|span| span.1).collect::<Vec<f64>>()
            };
            let (dances, pauses) = (of(Clip::Dance), of(Clip::Listen));
            assert!(dances.len() >= 10, "{activity:?}: {dances:?}");
            assert!(dances.iter().all(|time| (7.99..20.01).contains(time)), "{dances:?}");
            let range = f64::from(low) - 0.01..f64::from(high) + 1.01;
            // The first is counted from when the music began.
            assert!(pauses[1..].iter().all(|time| range.contains(time)), "{pauses:?}");
            for clip in [Clip::Blink, Clip::Look, Clip::Sit] {
                let before = spans.iter().take_while(|span| span.0 != State::Clip(Clip::Listen));
                assert_eq!(of(clip).len(), before.filter(|s| s.0 == State::Clip(clip)).count());
            }
        }
    }

    #[test]
    fn long_and_short_dances_fit_whole_loops() {
        for (frames, low, high) in [(1, 8.0, 20.0), (40, 10.0, 20.0), (240, 30.0, 30.0)] {
            let mut body = body();
            body.timing[Clip::Dance as usize].frames = frames;
            let mut run = Run::new(settings(), 8);
            run.act(|brain, now| brain.resize(AREA, body, now));
            run.music(true);
            for _ in 0..3 {
                while !run.is(Clip::Dance) {
                    run.run(0.125);
                }
                let start = run.now;
                run.run(0.125);
                while run.is(Clip::Dance) {
                    run.run(0.125);
                }
                let time = run.now - start;
                assert!((low - 0.13..high + 0.13).contains(&time), "{frames} pictures: {time}");
            }
        }
    }

    #[test]
    fn a_dance_ends_early_for_the_night_and_the_menu() {
        let stops: [Act; 2] = [|brain, now| brain.night(true, now), |b, now| b.hold(true, now)];
        for stop in stops {
            let mut run = Run::new(settings(), 4);
            run.music(true);
            while !run.is(Clip::Dance) {
                run.run(0.5);
            }
            run.run(0.3);
            run.act(stop);
            assert!(run.is(Clip::Dance), "not in the middle of a step");
            run.run(1.0);
            assert!(run.is(Clip::Listen));
            run.seen.clear();
            run.run(1000.0);
            assert_eq!(clips(&run), ["listen"]);
        }
    }

    #[test]
    fn everything_else_comes_before_music() {
        let mut run = Run::listening();
        run.say(note("hello", Some(30.0)));
        assert!(run.is(Clip::Wave) && run.text() == Some("hello"));
        run.run(29.0);
        assert_eq!(clips(&run), ["wave", "headphones", "listen"]);
        assert!(run.text().is_some());

        let mut run = Run::listening();
        run.click(Button::Left, true);
        assert!(run.is(Clip::Happy));
        run.run(5.0);
        assert!(run.saw(Clip::Headphones) && run.is(Clip::Listen));

        let mut run = Run::listening();
        run.send(Event::Away, false);
        assert!(run.is(Clip::Sleep));
        run.run(100.0);
        assert!(run.is(Clip::Sleep));
        run.send(Event::Back, false);
        run.run(5.0);
        assert!(run.is(Clip::Listen) && run.saw(Clip::Wave));

        let mut run = Run::listening();
        run.act(|brain, now| brain.locked(true, now));
        assert!(run.is(Clip::Sleep));

        let mut run = Run::listening();
        run.act(Brain::hide);
        run.run(1000.0);
        assert_eq!(run.brain.state(), State::Hidden);
        // Nobody told her meanwhile that the music is over.
        run.brain.music(false, run.now);
        run.now += 100.0;
        run.seen.clear();
        run.brain.summon(run.now);
        run.look();
        run.run(10.0);
        assert!(!run.saw(Clip::Headphones));

        let mut run = Run::listening();
        let (x, y) = (run.brain.x, run.brain.y - 100.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.run(3.0);
        run.send(Event::Move { x: 700.0, y: 300.0 }, false);
        assert!(run.is(Clip::Held));
        run.run(20.0);
        assert!(run.is(Clip::Held));
        run.send(Event::Up { button: Button::Left, x: 700.0, y: 300.0 }, false);
        run.run(8.0);
        assert!(run.is(Clip::Listen));

        // The menu opens, and she goes on listening under it.
        let mut run = Run::listening();
        run.act(|brain, now| brain.hold(true, now));
        run.run(60.0);
        assert_eq!(clips(&run), ["listen"]);
    }

    #[test]
    fn gets_up_for_music() {
        for night in [false, true] {
            let mut run = Run::new(settings(), 6);
            run.brain.night(night, 0.0);
            run.brain.sit_on(0.0);
            run.brain.seated = 1e6;
            run.look();
            run.music(true);
            run.run(MUSIC_STARTS - 0.01);
            assert!(run.is(Clip::Sit));
            run.run(0.02);
            assert!(run.is(Clip::Sitdown) && run.brain.backwards);
            run.run(1.0);
            assert!(run.is(Clip::Headphones));
            run.run(5.0);
            assert!(run.is(Clip::Listen));
        }

        // Not under an open menu, but as soon as it closes.
        let mut run = Run::new(settings(), 6);
        run.brain.sit_on(0.0);
        run.look();
        run.act(|brain, now| brain.hold(true, now));
        run.music(true);
        run.run(100.0);
        assert!(run.brain.clip().is_seated());
        run.act(|brain, now| brain.hold(false, now));
        // A small move may have to end first.
        run.run(3.1);
        assert!(run.saw(Clip::Headphones));

        // A pressed button comes first.
        let mut run = Run::new(settings(), 6);
        run.brain.sit_on(0.0);
        run.look();
        let (x, y) = (run.brain.x, run.brain.y - 50.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.music(true);
        run.run(4.0);
        assert!(!run.saw(Clip::Headphones));
        run.send(Event::Up { button: Button::Left, x, y }, true);
        run.run(8.0);
        assert!(run.is(Clip::Listen));
    }

    #[test]
    fn does_not_sit_down_while_music_plays() {
        // She doesn't sit down after a stroll while music plays.
        for seed in 0..20 {
            let mut run = Run::new(settings(), seed);
            run.act(|brain, now| assert!(brain.stroll(now)));
            run.music(true);
            run.run(2.5);
            while run.is(Clip::Walk) {
                run.run(0.1);
            }
            assert!(!run.is(Clip::Sit) || run.since < MUSIC_STARTS, "seed {seed}");
        }
    }

    #[test]
    fn without_pictures_of_listening_music_is_nothing_to_her() {
        let life = |music: bool| {
            let mut run = Run::new(settings(), 12);
            run.act(|brain, now| {
                brain.resize(AREA, Body { own: [false; Clip::COUNT], ..body() }, now)
            });
            for i in 0..20 {
                if music {
                    run.music(i % 3 != 0);
                }
                run.run(17.0);
            }
            (run.seen, run.steps, run.brain.x)
        };
        assert_eq!(life(true), life(false));
    }

    #[test]
    fn notes_cost_no_extra_wakeups() {
        let steps = |prepare: fn(&mut Brain, f64)| {
            let mut run = Run::still();
            run.act(prepare);
            run.run(1000.0);
            run.steps
        };
        // Eight pictures a second, and nothing else.
        for prepare in [
            (|_, _| {}) as Act,
            |brain, now| brain.say(note("look", Some(0.0)), now),
            |brain, now| brain.music(true, now),
            |brain, now| {
                brain.quiet(Some(900.0), now);
                brain.say(note("later", None), now);
            },
            |brain, now| {
                brain.locked(true, now);
                brain.say(note("later", None), now);
            },
            |brain, now| {
                brain.hold(true, now);
                brain.say(note("later", None), now);
            },
        ] {
            let steps = steps(prepare);
            assert!((7000..9000).contains(&steps), "{steps}");
        }
    }

    /// Nobody cares for an hour, and then some.
    fn sulking(seed: u64) -> Run {
        let mut run = Run::new(Settings { attention_seconds: 3600.0, ..settings() }, seed);
        run.run(3590.0);
        assert!(!run.saw(Clip::Wave) && !run.saw(Clip::Annoyed));
        run.seen.clear();
        for _ in 0..800 {
            if run.is(Clip::Sulk) {
                return run;
            }
            run.run(1.0);
        }
        panic!("she never sulks: {:?}", run.seen);
    }

    #[test]
    fn asks_twice_for_attention_and_then_sulks() {
        for seed in 0..20 {
            let mut run = sulking(seed);
            assert!((4200.0..4250.0).contains(&run.now), "at {}", run.now);
            let asked = clips(&run);
            assert_eq!(asked.iter().filter(|clip| **clip == "wave").count(), 2, "{asked:?}");
            assert!(
                asked.ends_with(&["annoyed", "idle", "sulk"])
                    || asked.ends_with(&["annoyed", "sulk"])
            );
            // For as long as it takes, and on the spot.
            run.seen.clear();
            let x = run.brain.x;
            run.run(20_000.0);
            assert_eq!(clips(&run), ["sulk"]);
            assert!(run.is(Clip::Sulk) && run.brain.x == x);
            // The pointer may cross her by chance.
            run.send(Event::Move { x, y: run.brain.y - 50.0 }, false);
            assert!(run.is(Clip::Sulk));

            run.click(Button::Left, true);
            assert!(run.is(Clip::Happy) && run.brain.petted() == Some(run.now));
            run.seen.clear();
            run.run(3500.0);
            assert!(!run.saw(Clip::Sulk) && !run.saw(Clip::Wave));
        }
    }

    #[test]
    fn what_ends_sulking() {
        let calm = |mut run: Run, why: &str| {
            run.run(60.0);
            run.seen.clear();
            run.run(3000.0);
            assert!(
                !run.is(Clip::Sulk) && !run.saw(Clip::Sulk) && !run.saw(Clip::Annoyed),
                "{why}"
            );
        };
        let mut run = sulking(1);
        run.act(|brain, now| brain.hold(true, now));
        assert!(run.is(Clip::Idle));
        run.act(|brain, now| brain.hold(false, now));
        calm(run, "her menu");

        let mut run = sulking(2);
        let (x, y) = (run.brain.x, run.brain.y - 100.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        assert!(run.is(Clip::Sulk), "not before it is clear what the press becomes");
        run.send(Event::Move { x: x + 50.0, y: y - 50.0 }, false);
        assert!(run.is(Clip::Held));
        run.send(Event::Up { button: Button::Left, x: x + 50.0, y: y - 50.0 }, false);
        calm(run, "a drag");

        let mut run = sulking(3);
        run.act(Brain::hide);
        run.act(Brain::summon);
        calm(run, "hiding");

        let mut run = sulking(4);
        run.act(|brain, now| brain.quiet(Some(7200.0), now));
        assert!(run.is(Clip::Idle));
        run.seen.clear();
        run.run(7200.0);
        assert!(!run.saw(Clip::Sulk));
        calm(run, "do not disturb");

        let mut run = sulking(5);
        run.act(|brain, now| brain.night(true, now));
        run.seen.clear();
        run.run(20_000.0);
        assert!(!run.saw(Clip::Wave) && !run.is(Clip::Sulk));
        run.act(|brain, now| brain.night(false, now));
        calm(run, "the night");

        let mut run = sulking(6);
        run.send(Event::Away, false);
        assert!(run.is(Clip::Sleep));
        run.run(20_000.0);
        run.send(Event::Back, false);
        calm(run, "a nap");

        let mut run = sulking(7);
        // A press that the lock screen swallows.
        let (x, y) = (run.brain.x, run.brain.y - 100.0);
        run.send(Event::Down { button: Button::Left, x, y }, true);
        run.act(|brain, now| brain.locked(true, now));
        assert!(run.is(Clip::Sleep));
        run.act(|brain, now| brain.locked(false, now));
        calm(run, "the lock screen");

        let mut run = sulking(8);
        run.music(true);
        run.run(1.0);
        assert!(run.is(Clip::Sulk));
        run.run(6.0);
        assert!(run.is(Clip::Listen));
        run.run(8000.0);
        run.seen.clear();
        run.music(false);
        calm(run, "music");
    }

    #[test]
    fn notes_are_told_while_she_sulks() {
        let mut run = sulking(9);
        run.seen.clear();
        run.say(note("one", Some(4.0)));
        run.say(note("two", Some(4.0)));
        run.run(30.0);
        assert_eq!(run.texts(), ["one", "two"]);
        let after = clips(&run);
        assert_eq!(after.iter().filter(|clip| **clip == "sulk").count(), 1, "{after:?}");
        assert!(run.is(Clip::Sulk));
        // Clicking a bubble away is attention too.
        run.say(note("three", Some(0.0)));
        run.run(10.0);
        run.act(Brain::dismiss);
        run.seen.clear();
        run.run(3000.0);
        assert!(!run.saw(Clip::Sulk));
    }

    #[test]
    fn never_asks_for_attention_if_told_so() {
        for (attention_seconds, still) in [(f64::INFINITY, false), (60.0, true)] {
            let mut run = Run::new(Settings { attention_seconds, still, ..settings() }, 4);
            run.run(20_000.0);
            assert!(!run.saw(Clip::Wave) && !run.saw(Clip::Sulk));
        }
    }

    #[test]
    fn sits_down_lives_and_gets_up() {
        let mut seen = Vec::new();
        for seed in 0..20 {
            let mut run = Run::new(settings(), seed);
            run.seat();
            run.brain.seated = run.now + 60.0;
            run.seen.clear();
            while run.now < 61.0 {
                run.run(0.5);
                assert!(run.brain.clip().is_seated() || run.now > 60.0, "{:?}", run.brain.state());
            }
            seen.extend(clips(&run));
            // She gets up the way she sat down.
            while !run.is(Clip::Sitdown) {
                run.run(0.05);
            }
            assert!(run.brain.backwards && run.brain.pose(run.now).frame >= 6);
            run.run(0.95);
            assert!(run.brain.pose(run.now).frame <= 1);
            run.run(0.1);
            assert!(run.is(Clip::Idle) || run.is(Clip::Stretch), "{:?}", run.brain.state());
        }
        for clip in ["sitblink", "sitlook", "sitsway"] {
            assert!(seen.contains(&clip), "{clip}");
        }
    }

    #[test]
    fn habits_differ_by_day_and_night_and_never_repeat() {
        let habits = |night| {
            let mut run = Run::new(settings(), 5);
            run.brain.night(night, 0.0);
            run.run(20.0 * 3600.0);
            let mut done = clips(&run);
            done.retain(|clip| ["yawn", "preen", "stretch", "rock", "sneeze"].contains(clip));
            assert!(done.contains(&"rock") && done.contains(&"sneeze"));
            assert!(done.windows(2).all(|pair| pair[0] != pair[1]));
            let share =
                |name| done.iter().filter(|clip| **clip == name).count() as f64 / done.len() as f64;
            assert!(
                done.len() > 50 && share("preen") > 0.05 && share("stretch") > 0.05,
                "{done:?}"
            );
            share("yawn")
        };
        let (day, night) = (habits(false), habits(true));
        assert!(day > 0.05 && day < 0.35 && night > 0.4, "{day} {night}");
    }

    #[test]
    fn leans_into_a_hand_that_strokes_her() {
        let mut run = Run::still();
        // Once across her head is no stroking.
        run.stroke(2);
        assert!(!run.saw(Clip::Pat));
        run.run(3.0);
        run.stroke(5);
        assert!(run.is(Clip::Pat) && run.brain.petted().is_some());
        // For as long as it takes, in the frames that repeat.
        for _ in 0..25 {
            run.stroke(2);
            assert!(run.is(Clip::Pat));
        }
        assert!((2..6).contains(&run.brain.pose(run.now).frame));
        run.run(PAT_REST + 0.5 + 0.25 + 0.05);
        assert!(run.is(Clip::Idle), "{:?}", run.brain.state());

        // Seated she stays seated, and what is new waits until it is over.
        let mut run = Run::new(settings(), 3);
        run.seat();
        run.stroke(5);
        assert!(run.is(Clip::Sitpat));
        run.say(note("hello", None));
        run.stroke(5);
        assert!(run.is(Clip::Sitpat) && run.text().is_none());
        run.run(6.0);
        assert_eq!(run.text(), Some("hello"));

        // It ends sulking, like any petting.
        let mut run = sulking(2);
        run.stroke(5);
        assert!(run.saw(Clip::Happy) && !run.is(Clip::Sulk));

        // A locked screen ends it.
        let mut run = Run::still();
        run.stroke(5);
        run.act(|brain, now| brain.locked(true, now));
        run.run(1.0);
        assert!(run.is(Clip::Sleep));
    }

    #[test]
    fn thinks_while_an_answer_is_on_its_way() {
        let mut run = Run::still();
        run.act(|brain, now| brain.converse(Some(Doing::Thinks), now));
        run.run(5.0);
        assert!(!run.saw(Clip::Think), "only with the box open");
        run.act(|brain, now| brain.hold(true, now));
        run.run(30.0);
        assert!(run.is(Clip::Think));
        run.act(|brain, now| brain.converse(None, now));
        run.run(0.8);
        assert!(run.is(Clip::Idle));

        let mut run = Run::new(settings(), 1);
        run.seat();
        run.act(|brain, now| brain.hold(true, now));
        run.act(|brain, now| brain.converse(Some(Doing::Thinks), now));
        assert!(run.is(Clip::Sitthink));
        run.run(30.0);
        assert!(run.is(Clip::Sitthink));
        run.act(|brain, now| brain.hold(false, now));
        run.run(0.8);
        assert!(run.is(Clip::Sit), "{:?}", run.brain.state());
    }

    #[test]
    fn is_dizzy_after_a_shake_or_a_hard_throw() {
        let carry = |wide: f64, times: usize, speed: f64| {
            let mut run = Run::still();
            let (x, y) = (run.brain.x, run.brain.y - 100.0);
            run.send(Event::Down { button: Button::Left, x, y }, false);
            run.send(Event::Move { x, y: 500.0 }, false);
            for i in 0..times {
                let x = x + if i % 2 == 0 { wide } else { -wide };
                run.send(Event::Move { x, y: 500.0 }, false);
                run.run(0.15);
            }
            run.run(0.5);
            for step in 0..4 {
                let x = x + f64::from(step) * 0.016 * speed;
                run.send(Event::Move { x, y: 500.0 }, false);
                run.run(0.016);
            }
            run.send(Event::Up { button: Button::Left, x, y: 500.0 }, false);
            run.run(4.0);
            assert!(run.saw(Clip::Land));
            run.saw(Clip::Dizzy)
        };
        assert!(!carry(5.0, 20, 0.0), "a trembling hand is no shaking");
        assert!(!carry(100.0, 3, 800.0), "nor is carrying her about");
        assert!(carry(100.0, 10, 0.0) && carry(0.0, 0, 4000.0));
    }

    #[test]
    fn does_without_the_new_pictures() {
        let mut own = [true; Clip::COUNT];
        own[Clip::Sitdown as usize..].fill(false);
        let mut run = Run::new(settings(), 4);
        run.act(|brain, now| brain.resize(AREA, Body { own, ..body() }, now));
        run.run(3600.0);
        run.stroke(10);
        run.act(|brain, now| brain.hold(true, now));
        run.act(|brain, now| brain.converse(Some(Doing::Thinks), now));
        run.run(20.0);
        assert!(run.saw(Clip::Sit));
        for clip in &Clip::ALL[Clip::Sitdown as usize..] {
            assert!(!run.saw(*clip), "{clip:?}");
        }
    }

    fn mood(text: &str, mood: Mood) -> Note {
        Note { mood, ..note(text, None) }
    }

    #[test]
    fn good_and_bad_news_look_different() {
        for (how, clip) in
            [(Mood::Glad, Clip::Cheer), (Mood::Sad, Clip::Slump), (Mood::Plain, Clip::Wave)]
        {
            let mut run = Run::still();
            run.say(mood("news", how));
            run.run(0.5);
            assert!(run.is(clip) && run.text() == Some("news"), "{:?}", run.brain.state());
        }
    }

    #[test]
    fn turns_round_before_she_walks_the_other_way() {
        let mut run = Run::whole(settings(), 1);
        run.act(|brain, now| {
            (brain.facing, brain.x) = (Facing::Right, 900.0);
            brain.walk(600.0, false, now);
        });
        assert!(run.is(Clip::Turn) && run.brain.facing == Facing::Right);
        run.run(1.05);
        assert!(run.is(Clip::Walk) && run.brain.facing == Facing::Left);
        assert!(run.brain.x < 900.0);
        // On she goes, without another turn.
        run.act(|brain, now| brain.walk(500.0, false, now));
        assert!(run.is(Clip::Walk));

        // To tell something, too.
        let mut run = Run::whole(settings(), 1);
        run.act(|brain, _| (brain.facing, brain.x) = (Facing::Left, 100.0));
        run.say(note("hello", None));
        assert!(run.is(Clip::Turn) && run.text().is_none());
        run.run(NOTE_WALK + 2.0);
        assert_eq!(run.text(), Some("hello"));

        // The menu and a press end it.
        for press in [false, true] {
            let mut run = Run::whole(settings(), 1);
            run.act(|brain, now| {
                (brain.facing, brain.x) = (Facing::Right, 900.0);
                brain.walk(600.0, false, now);
            });
            run.run(0.3);
            if press {
                let (x, y) = (900.0, run.brain.y - 100.0);
                run.send(Event::Down { button: Button::Left, x, y }, true);
            } else {
                run.act(|brain, now| brain.hold(true, now));
            }
            run.run(3.0);
            assert!(!run.saw(Clip::Walk) && run.brain.x == 900.0);
        }
    }

    #[test]
    fn stumbles_once_in_a_long_while() {
        let trips = |night| {
            let mut run = Run::whole(settings(), 9);
            run.brain.night(night, 0.0);
            run.run(20.0 * 3600.0);
            let done = clips(&run);
            let count = |name| done.iter().filter(|clip| **clip == name).count();
            assert!(done.windows(2).all(|pair| pair[1] != "trip" || pair[0] == "walk"));
            (count("trip"), count("walk"))
        };
        let (trips_by_day, walks) = trips(false);
        assert!(trips_by_day > 0 && trips_by_day * 12 < walks, "{trips_by_day} of {walks}");
        assert_eq!(trips(true).0, 0);
    }

    #[test]
    fn sits_down_and_nods_off() {
        let names = |run: &Run| {
            let mut names = clips(run);
            names.retain(|name| ["sitdown", "nod", "sleep", "wake"].contains(name));
            names
        };
        let mut run = Run::whole(settings(), 1);
        run.send(Event::Away, false);
        run.run(10.0);
        assert_eq!(names(&run), ["sitdown", "nod", "sleep"]);
        run.send(Event::Back, false);
        assert!(run.is(Clip::Wake));

        // She isn't asleep yet when the user comes back.
        let mut run = Run::whole(settings(), 1);
        run.seat();
        run.send(Event::Away, false);
        assert!(run.is(Clip::Nod));
        run.run(0.5);
        run.send(Event::Back, false);
        assert!(run.is(Clip::Wake) && !run.saw(Clip::Sleep));

        // Behind a locked screen there is nobody to see it.
        let mut run = Run::whole(settings(), 1);
        run.act(|brain, now| brain.locked(true, now));
        run.run(1.0);
        assert!(run.is(Clip::Sleep) && !run.saw(Clip::Nod));
    }

    #[test]
    fn listens_and_speaks_in_the_chat() {
        for (doing, [standing, seated]) in
            [Doing::Listens, Doing::Thinks, Doing::Speaks].map(|doing| (doing, doing.clips()))
        {
            for (sits, clip) in [(false, standing), (true, seated)] {
                let mut run = Run::whole(settings(), 1);
                if sits {
                    run.seat();
                }
                run.act(|brain, now| brain.hold(true, now));
                run.act(|brain, now| brain.converse(Some(doing), now));
                run.run(20.0);
                assert!(run.is(clip), "{doing:?}: {:?}", run.brain.state());
                // From one to the next, and back to nothing.
                let next = if doing == Doing::Speaks { Doing::Listens } else { Doing::Speaks };
                run.act(|brain, now| brain.converse(Some(next), now));
                run.run(1.5);
                assert!(run.is(next.clips()[usize::from(sits)]), "{:?}", run.brain.state());
                run.act(|brain, now| brain.converse(None, now));
                run.run(0.8);
                assert!(run.is(if sits { Clip::Sit } else { Clip::Idle }));
            }
        }
    }

    /// Sits with something in her hands.
    fn busy(seed: u64) -> Run {
        let mut run = Run::whole(settings(), seed);
        run.seat();
        run.brain.idle_hands = true;
        while !run.brain.clip().is_pastime() {
            run.run(0.1);
            assert!(run.now < 20.0);
        }
        run.run(2.0);
        run
    }

    #[test]
    fn takes_something_in_her_hands_while_she_sits() {
        let mut seen = Vec::new();
        for seed in 0..20 {
            let mut run = busy(seed);
            let (clip, start) = (run.brain.clip(), run.now);
            seen.push(clip);
            while run.is(clip) {
                run.run(0.1);
            }
            let time = run.now - start;
            assert!((PASTIME.0 - 2.5..PASTIME.1 + 1.0).contains(&time), "{time}");
            // Then she sits on for a while, without another.
            assert!(run.is(Clip::Sit), "{:?}", run.brain.state());
            run.run(3.0);
            assert!(run.brain.clip().is_seated() && !run.brain.clip().is_pastime());
        }
        for clip in [Clip::Sitread, Clip::Sittea, Clip::Sitlaptop] {
            assert!(seen.contains(&clip), "{clip:?}");
        }
    }

    #[test]
    fn puts_it_away_when_there_is_something_else() {
        let ends = |act: &dyn Fn(&mut Run), seconds: f64| {
            let mut run = busy(2);
            act(&mut run);
            // After the round she is in, and what leads out.
            assert!(run.brain.clip().is_pastime());
            run.run(seconds);
            assert!(!run.brain.clip().is_pastime(), "{:?}", run.brain.state());
            run
        };
        let mut run = ends(&|run| run.say(note("hello", None)), 1.0);
        let start = run.now;
        while run.text().is_none() {
            run.run(0.1);
            assert!(run.now - start < 5.0, "{:?}", run.brain.state());
        }
        assert!(ends(&|run| run.music(true), 8.0).saw(Clip::Listen));
        assert!(ends(&|run| run.send(Event::Away, false), 4.0).saw(Clip::Nod));
        assert!(ends(&|run| run.act(|brain, now| brain.locked(true, now)), 1.0).is(Clip::Sleep));
        assert!(ends(&|run| run.act(|brain, now| brain.hold(true, now)), 1.0).is(Clip::Sit));
        assert!(ends(&|run| run.click(Button::Left, true), 1.0).brain.petted().is_some());
        // A hand on her head: she puts it away, and may then lean into it.
        let mut run = busy(2);
        run.stroke(5);
        run.run(1.0);
        assert!(!run.saw(Clip::Happy) && !run.brain.clip().is_pastime());
    }

    #[test]
    fn greets_by_the_time_of_day() {
        // In the morning she stretches first, once.
        let mut run = Run::new(settings(), 1);
        run.act(|brain, _| brain.morning());
        run.run(12.0);
        let mut names = clips(&run);
        names.retain(|name| ["stretch", "wave"].contains(name));
        assert_eq!(names, ["stretch", "wave"]);
        run.run(300.0);
        assert_eq!(clips(&run).iter().filter(|name| **name == "wave").count(), 1);

        // Not to an empty room: then it is for when the user comes back.
        let mut run = Run::new(settings(), 1);
        run.send(Event::Away, false);
        run.act(|brain, _| brain.morning());
        run.run(60.0);
        assert!(run.is(Clip::Sleep));
        run.send(Event::Back, false);
        run.run(1.5);
        assert!(run.is(Clip::Wave) && !run.brain.greets);

        // Late at night she can hardly keep her eyes open.
        let mut run = Run::new(settings(), 1);
        run.act(|brain, now| brain.night(true, now));
        run.send(Event::Away, false);
        run.run(60.0);
        run.send(Event::Back, false);
        run.run(1.5);
        assert!(run.is(Clip::Nightwave) && !run.saw(Clip::Wave));

        // Told to be still, she is.
        let mut run = Run::still();
        run.act(|brain, _| brain.morning());
        run.run(60.0);
        assert!(!run.saw(Clip::Wave));
    }

    #[test]
    fn everything_at_once() {
        for seed in 0..600 {
            let mut rng = Rng::new(seed ^ 0x5eed);
            let settings = Settings {
                activity: Activity::Lively,
                still: rng.chance(0.2),
                may_nap: rng.chance(0.8),
                hide_seconds: rng.between(0.5, 60.0),
                attention_seconds: rng.between(5.0, 120.0),
            };
            let her = if seed % 2 == 0 { body } else { whole };
            let mut run = Run::with(her(), settings, seed);
            let mut said: Vec<Note> = Vec::new();
            // Clicked away, taken back or replaced, and when.
            let mut gone: Vec<(String, f64)> = Vec::new();
            for _ in 0..150 {
                run.run(if rng.chance(0.3) { 0.0 } else { rng.between(0.0, 8.0) });
                let now = run.now;
                let on = rng.chance(0.4);
                let (x, y) = (rng.between(-50.0, 2000.0), rng.between(-50.0, 1200.0));
                let (her_x, her_y) = (run.brain.x, run.brain.y - 80.0);
                let known = |run: &Run, key: &str| {
                    let has = |note: &Note| note.key.as_deref() == Some(key);
                    let waiting = run.brain.waiting.iter().map(|waiting| &waiting.note);
                    waiting.chain(run.brain.bubble()).find(|note| has(note)).cloned()
                };
                match (rng.between(0.0, 18.0)) as u32 {
                    0..3 if run.brain.more() < MAX_NOTES - 2 => {
                        let seconds = [None, Some(0.0), Some(1.0), Some(9.0)];
                        let mut new = note(&said.len().to_string(), None);
                        new.seconds = seconds[rng.between(0.0, 4.0) as usize];
                        if rng.chance(0.3) {
                            new.key = Some("key".into());
                            gone.extend(known(&run, "key").map(|old| (old.text, now)));
                        }
                        said.push(new.clone());
                        run.say(new);
                    }
                    3 => {
                        gone.extend(known(&run, "key").map(|old| (old.text, now)));
                        run.act(|brain, now| brain.unsay("key", now));
                    }
                    4 => {
                        gone.extend(run.text().map(|text| (text.to_owned(), now)));
                        run.act(Brain::dismiss);
                    }
                    5 => run.act(|brain, now| brain.locked(on, now)),
                    6 => run.send(if on { Event::Away } else { Event::Back }, false),
                    7 => {
                        let seconds = on.then(|| rng.between(0.0, 40.0));
                        run.act(|brain, now| brain.quiet(seconds, now));
                    }
                    8 => run.act(if on { Brain::hide } else { Brain::summon }),
                    9 => run.act(|brain, now| brain.hold(on, now)),
                    10 => run.act(|brain, now| brain.night(on, now)),
                    11 => {
                        let area = (rng.between(50.0, 2500.0), rng.between(50.0, 1400.0));
                        run.act(|brain, now| brain.resize(area, her(), now));
                    }
                    14 => run.music(!on),
                    15 => {
                        let doings = [Doing::Listens, Doing::Thinks, Doing::Speaks].map(Some);
                        let doing = doings.get(rng.between(0.0, 4.0) as usize).copied().flatten();
                        run.act(|brain, now| brain.converse(doing, now));
                    }
                    16 => run.stroke(5),
                    17 => run.act(|brain, _| brain.morning()),
                    12 if on => run.click(Button::Left, rng.chance(0.5)),
                    12 => run.send(Event::Up { button: Button::Left, x, y }, false),
                    _ => {
                        let button = Button::Left;
                        run.send(Event::Down { button, x: her_x, y: her_y }, true);
                        run.run(0.05);
                        run.send(Event::Move { x, y }, false);
                        if rng.chance(0.7) {
                            run.send(Event::Up { button, x, y }, false);
                        }
                    }
                }
            }
            // The user comes back and reads everything.
            run.send(Event::Up { button: Button::Left, x: 0.0, y: 0.0 }, false);
            run.send(Event::Back, false);
            for (_, _, end) in PAUSES {
                run.act(end);
            }
            for _ in 0..400 {
                run.run(1.0);
                if let Some(note) = run.brain.bubble().filter(|note| lasting(note)) {
                    gone.push((note.text.clone(), run.now));
                    run.act(Brain::dismiss);
                }
            }
            assert!(run.open.is_none() && run.brain.more() == 0, "seed {seed}: some are left");
            for note in said {
                let mut shown = run.shown.iter().filter(|shown| shown.0 == note.text);
                let gone = gone.iter().find(|gone| gone.0 == note.text);
                if let Some((_, end)) = gone {
                    assert!(shown.all(|shown| shown.2 <= *end), "seed {seed}: {note:?} came back");
                    continue;
                }
                let full = Bubble::new(note.clone(), 0.0).until;
                let last = shown.next_back().map_or(0.0, |(_, from, to)| to - from);
                assert!((last - full).abs() < 1e-6, "seed {seed}: {note:?} shown for {last}");
                assert!(
                    shown.all(|(_, from, to)| to - from < full - 1e-9),
                    "seed {seed}: {note:?} shown twice"
                );
            }
        }
    }
}
