//! She is run the way the main loop does it, with a clock of her own.

use super::notes::lasting;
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
        Run { brain, now: 0.0, seen, state, since: 0.0, open: None, shown: Vec::new(), steps: 0 }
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
        if let Some(note) = self.brain.bubble() {
            assert!(!self.brain.focused || note.rank != Rank::Usual, "{note:?} disturbs");
        }
        if self.open.is_some() {
            let asked = self.brain.bubble().is_some_and(|note| note.rank == Rank::Asked);
            assert!(!away && !locked && !menu && (asked || !self.brain.is_quiet(self.now)));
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
    let kept: Vec<String> = std::iter::once(0).chain(11..30).map(|i: i32| i.to_string()).collect();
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
        run.act(|brain, now| brain.resize(AREA, Body { own: [false; Clip::COUNT], ..body() }, now));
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
            asked.ends_with(&["annoyed", "idle", "sulk"]) || asked.ends_with(&["annoyed", "sulk"])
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
        assert!(!run.is(Clip::Sulk) && !run.saw(Clip::Sulk) && !run.saw(Clip::Annoyed), "{why}");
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
fn what_the_menu_sets_counts_at_once() {
    let mut run = Run::new(Settings { attention_seconds: 60.0, ..settings() }, 4);
    run.brain.set_attention(f64::INFINITY, run.now);
    run.run(600.0);
    assert_eq!(run.brain.asked, 0);
    run.brain.set_attention(60.0, run.now);
    let from = run.now;
    while run.brain.asked == 0 && run.now < from + 600.0 {
        run.run(1.0);
    }
    assert!(run.brain.asked > 0 && run.now >= from + 60.0);

    let mut run = Run::new(Settings { activity: Activity::Calm, ..settings() }, 4);
    run.brain.set_activity(Activity::Lively, run.now);
    assert!(run.brain.habit_at <= run.now + 45.0 && run.brain.big_at <= run.now + 18.0);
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
        assert!(done.len() > 50 && share("preen") > 0.05 && share("stretch") > 0.05, "{done:?}");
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
            match (rng.between(0.0, 20.0)) as u32 {
                0..3 if run.brain.more() < MAX_NOTES - 2 => {
                    let seconds = [None, Some(0.0), Some(1.0), Some(9.0)];
                    let mut new = note(&said.len().to_string(), None);
                    new.seconds = seconds[rng.between(0.0, 4.0) as usize];
                    new.rank = if rng.chance(0.2) { Rank::Wanted } else { Rank::Usual };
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
                18 => run.act(|brain, now| brain.work(on, now)),
                19 => run.act(|brain, now| brain.focus(on, now)),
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
        run.act(|brain, now| brain.focus(false, now));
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

/// She has pictures of everything, and there is work.
fn working(seed: u64) -> Run {
    let mut run = Run::whole(Settings { attention_seconds: 600.0, ..settings() }, seed);
    run.run(f64::from(seed as u32) * 3.7);
    run.act(|brain, now| brain.work(true, now));
    // She may have a book in her hands, which she puts away in her own time.
    run.run(70.0);
    assert!(run.is(Clip::Sitlaptop), "seed {seed}: {:?}", run.seen);
    run
}

#[test]
fn works_along_while_there_is_work() {
    for seed in 0..20 {
        let mut run = working(seed);
        run.seen.clear();
        run.run(3600.0);
        let seen = clips(&run);
        let fits = ["sitlaptop", "sittea", "sit"];
        assert!(seen.iter().all(|clip| fits.contains(clip)), "seed {seed}: {seen:?}");
        assert!(seen.contains(&"sittea"), "an hour without tea: {seen:?}");
        // It is over: soon she is her old self.
        run.act(|brain, now| brain.work(false, now));
        run.seen.clear();
        run.run(120.0);
        assert!(run.saw(Clip::Idle), "seed {seed}: {:?}", run.seen);
    }
}

#[test]
fn work_comes_before_music_but_not_before_news() {
    let mut run = working(3);
    run.music(true);
    run.run(60.0);
    assert!(!run.saw(Clip::Listen) && !run.saw(Clip::Headphones));
    run.seen.clear();
    run.say(note("done", Some(5.0)));
    run.run(20.0);
    assert!(run.saw(Clip::Wave) && run.shown.len() == 1, "{:?}", run.seen);
    run.run(30.0);
    assert!(run.is(Clip::Sitlaptop), "back to work: {:?}", run.seen);
    run.seen.clear();
    run.act(|brain, now| brain.work(false, now));
    run.run(60.0);
    assert!(run.saw(Clip::Headphones) && run.saw(Clip::Listen), "{:?}", run.seen);
    // And from the music to work.
    run.act(|brain, now| brain.work(true, now));
    run.run(40.0);
    assert!(run.is(Clip::Sitlaptop), "{:?}", run.seen);
}

#[test]
fn nobody_has_to_work() {
    let mut still = Run::with(whole(), Settings { still: true, ..settings() }, 1);
    // Without pictures of it she does as always.
    let mut without = Run::new(settings(), 1);
    for run in [&mut still, &mut without] {
        run.act(|brain, now| brain.work(true, now));
        run.run(600.0);
        assert!(!run.saw(Clip::Sitlaptop));
    }
    assert!(clips(&without).contains(&"walk"));
    // When the user leaves she naps all the same.
    let mut run = working(5);
    run.send(Event::Away, false);
    run.run(60.0);
    assert!(run.is(Clip::Sleep));
    run.send(Event::Back, false);
    run.run(60.0);
    assert!(run.is(Clip::Sitlaptop));
}

fn ranked(text: &str, rank: Rank) -> Note {
    Note { rank, ..note(text, Some(5.0)) }
}

#[test]
fn a_focus_session_lets_only_reminders_through() {
    let mut run = Run::still();
    run.say(ranked("usual", Rank::Usual));
    run.run(1.0);
    run.act(|brain, now| brain.focus(true, now));
    assert_eq!(run.text(), None, "put away");
    run.say(ranked("later", Rank::Usual));
    run.say(ranked("reminder", Rank::Wanted));
    run.run(3.0);
    assert_eq!(run.text(), Some("reminder"));
    run.run(600.0);
    assert_eq!((run.text(), run.brain.more()), (None, 2));
    // One that takes the place of a reminder has to wait as well.
    run.say(Note { rank: Rank::Wanted, ..keyed("first", "key") });
    run.run(1.0);
    run.say(keyed("second", "key"));
    assert_eq!((run.text(), run.brain.more()), (None, 3));
    run.act(|brain, now| brain.unsay("key", now));
    run.say(ranked("praise", Rank::Wanted));
    run.act(|brain, now| brain.focus(false, now));
    run.shown.clear();
    run.run(60.0);
    let told: Vec<&str> = run.shown.iter().map(|shown| shown.0.as_str()).collect();
    assert_eq!(told, ["praise", "usual", "later"]);
}

#[test]
fn only_a_visible_reply_is_read_once_and_waits_for_speech() {
    let mut run = Run::still();
    let reply = || Note { key: Some("status".into()), ..ranked("all quiet", Rank::Asked) };
    run.act(|brain, now| brain.hold(true, now));
    run.say(reply());
    assert_eq!(run.brain.unread_reply(), None);
    run.act(|brain, now| brain.hold(false, now));
    run.run(0.1);
    assert_eq!(run.brain.unread_reply(), Some("all quiet"));
    assert_eq!(run.brain.unread_reply(), None);
    run.act(|brain, now| brain.converse(Some(Doing::Speaks), now));
    run.run(8.0);
    assert_eq!(run.text(), Some("all quiet"));
    run.act(|brain, now| brain.converse(None, now));
    run.run(0.1);
    assert_eq!(run.text(), None);
    run.say(reply());
    run.run(1.0);
    assert_eq!(run.brain.unread_reply(), Some("all quiet"));
    run.say(reply());
    assert_eq!(run.brain.unread_reply(), Some("all quiet"));
    run.act(|brain, now| brain.dismiss(now));
    for rank in [Rank::Usual, Rank::Wanted] {
        run.say(ranked("note", rank));
        run.run(2.0);
        assert_eq!(run.text(), Some("note"));
        assert_eq!(run.brain.unread_reply(), None);
        run.act(|brain, now| brain.dismiss(now));
    }
}

#[test]
fn what_was_asked_for_comes_at_once() {
    let mut run = Run::still();
    run.act(|brain, now| brain.quiet(Some(600.0), now));
    run.say(ranked("usual", Rank::Usual));
    run.say(ranked("reminder", Rank::Wanted));
    run.run(5.0);
    assert_eq!(run.text(), None, "do not disturb means all of them");
    run.say(ranked("status", Rank::Asked));
    run.run(1.0);
    assert_eq!(run.text(), Some("status"));
    // It is of no use later.
    run.act(|brain, now| brain.hold(true, now));
    run.act(|brain, now| brain.hold(false, now));
    run.run(5.0);
    assert_eq!((run.text(), run.brain.more()), (None, 2));

    // It goes before one that is open, which comes again.
    let mut run = Run::still();
    run.say(ranked("usual", Rank::Usual));
    run.run(1.0);
    run.say(ranked("status", Rank::Asked));
    run.run(2.0);
    assert_eq!(run.text(), Some("status"));
    run.run(6.0);
    assert_eq!(run.text(), Some("usual"));
}

#[test]
fn a_reminder_is_never_dropped() {
    let mut run = Run::still();
    run.send(Event::Away, false);
    run.say(ranked("reminder", Rank::Wanted));
    for count in 0..MAX_NOTES * 2 {
        run.say(note(&count.to_string(), None));
    }
    assert_eq!(run.brain.more(), MAX_NOTES);
    run.run(3.0 * 24.0 * 3600.0);
    run.send(Event::Back, false);
    run.run(5.0);
    assert_eq!((run.text(), run.brain.more()), (Some("reminder"), 0));
}
