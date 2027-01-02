//! What she does and when: pure logic. Time (in seconds) and randomness are passed in.

mod notes;
mod pastimes;
mod touch;

use std::collections::VecDeque;

use crate::config::Activity;
use crate::desktop::{Button, Event};
use crate::message::{Mood, Note, Rank};
use crate::pack::{Body, Clip, Facing, Timing};
use crate::physics::{Flight, Limits, Strokes, Trail};
use notes::{Bubble, Waiting};
use touch::turns;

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
/// How long she works at a stretch while she works along with the user, and how long she drinks her
/// tea in between. That happens so often.
const STINT: (f64, f64) = (60.0, 180.0);
const SIP: (f64, f64) = (12.0, 25.0);
const SIPS: f64 = 0.3;
/// How long she stays seated when the work is done: often it goes on soon.
const WORK_ENDS: (f64, f64) = (8.0, 20.0);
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
    /// The user focuses: only wanted notes come through.
    focused: bool,
    /// The user or a coding agent is at work, and she works along.
    work: bool,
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
            focused: false,
            work: false,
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

    fn conversing(&self) -> bool {
        self.menu
            || self.doing == Some(Doing::Speaks)
                && self.bubble().is_some_and(|note| note.rank == Rank::Asked)
    }

    /// What she does in the chat or while reading a reply.
    pub fn converse(&mut self, doing: Option<Doing>, now: f64) {
        if self.doing != doing {
            self.doing = doing;
            self.expire_bubble(now);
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
            Event::Key(_) | Event::Scroll { .. } | Event::Unfocused | Event::Unfinished => {}
            Event::Up { .. } | Event::Leave | Event::Area { .. } | Event::Closed => {}
        }
        self.react(now);
    }

    fn expire_bubble(&mut self, now: f64) {
        if self.bubble.as_ref().is_some_and(|bubble| now >= bubble.expires(self.doing)) {
            self.close(now);
        }
    }

    /// Brings everything up to `now`.
    pub fn advance(&mut self, now: f64) {
        let time = (now - self.moved).clamp(0.0, 1.0);
        self.moved = now;
        self.drop_old(now);
        self.expire_bubble(now);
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
                    } else if self.works() || !self.music.is_on(now) && self.rng.chance(sits) {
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
            next = self
                .waiting
                .iter()
                .map(Waiting::end)
                .fold(next.min(bubble.expires(self.doing)), f64::min);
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
        self.plan_big(if self.works() { now } else { self.seated });
        self.idle_hands = self.rng.chance(PASTIMES) || self.works();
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

    /// When she has sat long enough. She doesn't get up under an open menu, nor while she works.
    fn rise_due(&self) -> f64 {
        if self.menu || self.works() { f64::INFINITY } else { self.loop_end(self.seated) }
    }

    /// When to put the headphones on, if she may: they start from the first picture of `idle`. She
    /// gets up for music, but not under an open menu. Work comes first.
    fn headphones_due(&self) -> f64 {
        if !self.music.playing || self.press.is_some() || self.works() {
            return f64::INFINITY;
        }
        match self.state {
            State::Clip(Clip::Idle) => self.loop_end(self.music.noticed()),
            State::Clip(Clip::Sit | Clip::Sulk) if !self.menu => self.music.noticed(),
            State::Clip(clip) if !self.menu && clip.is_pastime() => self.music.noticed(),
            _ => f64::INFINITY,
        }
    }

    /// With the headphones on, at the end of a loop: goes on listening or dancing, or takes them
    /// off.
    fn hear(&mut self, now: f64) {
        // Without a gap, the pictures stay in step with the little notes.
        let start = if now - self.until < 0.1 { self.until } else { now };
        let dancing = self.state == State::Clip(Clip::Dance);
        let may_dance = !(self.settings.still || self.night || self.menu || self.bubble.is_some());
        if !self.music.is_on(now) || self.works() {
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

    /// Would the user see her say good morning, with nothing else going on?
    fn may_greet(&self) -> bool {
        !(self.menu || self.away || self.locked || self.bubble.is_some())
    }

    fn face(&mut self, x: f64) {
        self.facing = if x < self.x { Facing::Left } else { Facing::Right };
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
        if let Some(doing) = self.doing.filter(|_| self.conversing() && self.press.is_none()) {
            let [standing, seated] = doing.clips();
            let clip = match self.state {
                State::Clip(Clip::Idle) => Some(standing),
                State::Clip(Clip::Wave) if !self.menu => Some(standing),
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
                talks.is_none() || talks == self.doing && self.conversing() && !self.locked
            }
            _ => true,
        }
    }
}

#[cfg(test)]
#[path = "brain_tests.rs"]
mod tests;
