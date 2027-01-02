//! Sidekick: she lives along the bottom of the screen and works beside the user.

mod alerts;
mod appearance;
mod brain;
mod bus;
mod chat;
mod clock;
mod config;
mod control;
mod desktop;
mod errands;
mod hook;
mod idle;
mod lock;
mod message;
mod music;
mod overlay;
mod pack;
mod physics;
mod saved;
mod talk;
mod text;
mod voice;

use std::fs::File;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use signal_hook::consts::{SIGINT, SIGTERM, SIGUSR1};

use brain::{Brain, Doing, Settings, State};
use chat::Chat;
use config::{Action, Activity, Config, MAX_HEIGHT, MIN_HEIGHT, Night, Replies};
use desktop::{Button, Desktop, Event, Sprite, Watch};
use errands::{Errand, Errands, FOCUS};
use idle::Idle;
use message::{AtWork, Heard, Note, Post, Rank, Request, Words};
use overlay::{HEARTS, Hit, Item, Menu, Overlay, Scene, Spot, Tuning};
use pack::{Art, Pack, Rect, Shot};
use talk::{Ear, Talk, Turn, Wish};
use voice::{Voice, VoiceSettings};

/// Shortest time between two pictures.
const FRAME: f64 = 1.0 / 120.0;
/// And while only hearts move.
const HEART_FRAME: f64 = 1.0 / 30.0;
/// The menu closes when the pointer has been elsewhere for this long.
const MENU_REST: f64 = 1.5;
/// How much a click on the size buttons changes.
const SIZE_STEP: f64 = 20.0;
/// How long "Do not disturb" lasts.
const QUIET: f64 = 3600.0;
/// Minutes she does without attention if that is switched on in the menu and never configured.
const ATTENTION: f64 = 60.0;
/// Two clicks on her within this time, and this close together, open the chat.
const DOUBLE_CLICK: (f64, f64) = (0.4, 8.0);
/// Logical pixels in a line of her answer, for the wheel.
const CHAT_LINE: f64 = 20.0;
/// When she says good morning, in minutes of the day.
const MORNING: std::ops::Range<u32> = 5 * 60..11 * 60;
/// Seconds between looks at the clock.
const CLOCK: f64 = 30.0;
/// While there is something to remember she looks at least so often: when the computer sleeps, her own
/// sense of time does too.
const MEMORY: f64 = 20.0;
/// She works along with a coding agent once its turn has taken so many seconds, and no longer believes
/// that it is at work when it hasn't been heard of for so many.
const AGENT_WORKS: f64 = 5.0;
const AGENT_LOST: f64 = 1800.0;
/// Minutes before she suggests a break if that is switched on in the menu and never configured.
const BREAK: f64 = 90.0;
/// What the line says when she is to remind the user of something.
const REMIND_ME: &str = "Remind me in 20 minutes to ";

/// Reads her pictures at the right size. That needs tens of megabytes for a moment, which glibc
/// would rather keep than give back.
fn load_art(pack: &Pack, height: f64, scale: f64) -> Result<Art> {
    #[cfg(target_env = "gnu")]
    // SAFETY: sets a number inside the allocator, which takes care of its own locking.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
    }
    let art = pack.load(height, scale)?;
    #[cfg(target_env = "gnu")]
    // SAFETY: only gives unused memory back to the system.
    unsafe {
        libc::malloc_trim(0);
    }
    Ok(art)
}

fn main() -> ExitCode {
    let args: Vec<String> =
        std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()).collect();
    if let Some(code) = voice::cli(&args).or_else(|| control::cli(&args)) {
        return code;
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sidekick: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let config = Config::load()?;
    match config.action {
        Action::Run => live(&config),
        Action::Help => {
            print!("{}", config::HELP);
            Ok(())
        }
        Action::Version => {
            println!("sidekick {}", env!("CARGO_PKG_VERSION"));
            if let Ok(pack) = find_pack(&config) {
                println!("{}: {} ({})", pack.name(), pack.credit(), pack.license());
            }
            Ok(())
        }
        Action::Check => {
            let pack = find_pack(&config)?;
            let frames = pack.check().with_context(|| pack.dir().display().to_string())?;
            println!("{}: good, {frames} frames", pack.dir().display());
            println!("{}: {} ({})", pack.name(), pack.credit(), pack.license());
            Ok(())
        }
    }
}

/// The folder asked for, or the first good one in the usual places.
fn find_pack(config: &Config) -> Result<Pack> {
    if let Some(dir) = &config.pack {
        return Pack::open(dir);
    }
    let mut places: Vec<PathBuf> = Vec::new();
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned()));
    places.extend(beside.clone());
    places.extend(config::xdg_dir("XDG_DATA_HOME", ".local/share").map(|dir| dir.join("sidekick")));
    places.push("/usr/share/sidekick".into());
    // A development build sits in target/release or target/debug of the source tree.
    if let Some(target) = beside.as_deref().and_then(|dir| dir.parent())
        && target.file_name().is_some_and(|name| name == "target")
    {
        places.extend(target.parent().map(PathBuf::from));
    }
    for name in ["unity-chan", "placeholder"] {
        for place in &places {
            let dir = place.join("assets").join(name);
            if !dir.join("pack.json").exists() {
                continue;
            }
            match Pack::open(&dir) {
                Ok(pack) => return Ok(pack),
                Err(error) => eprintln!("sidekick: skipping a broken {error:#}"),
            }
        }
    }
    let places: Vec<String> = places.iter().map(|place| place.display().to_string()).collect();
    bail!("no character found; looked for assets/ in {} (see --pack)", places.join(", "))
}

/// Holds the session's lock file for as long as it lives.
fn lock_session() -> Result<File> {
    use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let path = dir.join(format!("{}.lock", control::session()));
    let flags = OFlags::CREATE | OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let file = open(&path, flags, Mode::RUSR | Mode::WUSR)
        .with_context(|| format!("cannot open {}", path.display()))?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(File::from(file)),
        Err(rustix::io::Errno::WOULDBLOCK) => bail!(
            "already running in this session (`sidekick show` calls her back if she is hidden, \
             --allow-multiple starts another)"
        ),
        Err(error) => Err(error).with_context(|| format!("cannot lock {}", path.display())),
    }
}

/// Signals set a flag, then make `wake` readable.
struct Signals {
    stop: Arc<AtomicBool>,
    summon: Arc<AtomicBool>,
}

/// Returns what they wake, and its other end for everyone else who has to.
fn watch_signals() -> Result<(Signals, UnixStream, UnixStream)> {
    let signals = Signals { stop: Arc::default(), summon: Arc::default() };
    let (wake, sender) = UnixStream::pair()?;
    let flags = [(SIGTERM, &signals.stop), (SIGINT, &signals.stop), (SIGUSR1, &signals.summon)];
    for (signal, flag) in flags {
        signal_hook::flag::register(signal, flag.clone())?;
        signal_hook::low_level::pipe::register(signal, sender.try_clone()?)?;
    }
    sender.set_nonblocking(true)?;
    Ok((signals, wake, sender))
}

/// Writes the lines the test rigs read.
struct Log {
    on: bool,
    start: Instant,
    last_state: Option<State>,
    last_move: f64,
    last_place: (f64, f64),
    /// The text of the open bubble with how many wait, and whether the open menu shows settings.
    last_bubble: Option<(String, usize)>,
    last_menu: Option<bool>,
    /// Whether the chat box is open, and how it stands with the last question.
    last_chat: Option<(Turn, Ear, bool)>,
}

impl Log {
    fn line(&self, value: &Value) {
        if self.on {
            // Nobody reading is no reason to stop.
            let _ = writeln!(std::io::stdout().lock(), "{value}");
        }
    }

    fn input(&self, event: &Event, now: f64) {
        let (kind, button, x, y) = match *event {
            Event::Down { button, x, y } => ("down", button, x, y),
            Event::Up { button, x, y } => ("up", button, x, y),
            _ => return,
        };
        self.line(&json!({"event": "input", "t": tidy(now), "kind": kind,
            "button": button.name(), "x": tidy(x), "y": tidy(y)}));
    }

    fn state(&mut self, brain: &Brain, shot: Option<&Shot>, now: f64) {
        let state = brain.state();
        let pose = brain.pose(now);
        let place = (pose.x, pose.y);
        let changed = self.last_state != Some(state);
        let moved = self.last_place != place && now - self.last_move >= 0.5;
        if !self.on || !(changed || moved) {
            return;
        }
        (self.last_state, self.last_move, self.last_place) = (Some(state), now, place);
        let Some(shot) = shot else {
            self.line(&json!({"event": "hidden", "t": tidy(now)}));
            return;
        };
        let list = |r: Rect| corners(r.moved(pose.x, pose.y));
        self.line(&json!({"event": "state", "t": tidy(now), "state": state.name(),
            "facing": pose.facing.name(), "x": tidy(pose.x), "y": tidy(pose.y),
            "box": list(shot.visible), "head": list(shot.head)}));
    }

    /// After drawing: what is open around her, and where.
    fn around(&mut self, scene: &Scene, overlay: &Overlay, now: f64) {
        if !self.on {
            return;
        }
        let bubble = scene.bubble.map(|note| (note.text.clone(), scene.more));
        if bubble != self.last_bubble {
            self.line(&match scene.bubble {
                Some(note) => json!({"event": "bubble", "t": tidy(now), "open": true,
                    // What is said in the chat stays there.
                    "text": if note.key.as_deref() == Some("chat") { "" } else { &note.text }, "from": note.from, "more": scene.more,
                    "box": overlay.bubble_box().map(corners)}),
                None => json!({"event": "bubble", "t": tidy(now), "open": false}),
            });
            self.last_bubble = bubble;
        }
        let chat = scene.talk.map(|(talk, _)| (talk.turn, talk.ear, talk.speaking));
        if chat != self.last_chat {
            self.last_chat = chat;
            // Never what is said.
            self.line(&match chat {
                Some((turn, ear, speaking)) => {
                    let spots: serde_json::Map<String, Value> = overlay
                        .chat_spots()
                        .into_iter()
                        .map(|(spot, place)| (spot.name().to_owned(), json!(corners(place))))
                        .collect();
                    json!({"event": "chat", "t": tidy(now), "open": true, "turn": turn.name(),
                        "ear": ear.name(), "speaking": speaking,
                        "box": overlay.chat_box().map(corners), "spots": spots})
                }
                None => json!({"event": "chat", "t": tidy(now), "open": false}),
            });
        }
        let menu = scene.menu.map(|menu| menu.settings);
        if menu != self.last_menu {
            self.last_menu = menu;
            let items: serde_json::Map<String, Value> = overlay
                .item_boxes()
                .into_iter()
                .map(|(item, place)| (item.name().to_owned(), json!(corners(place))))
                .collect();
            self.line(&if menu.is_some() {
                json!({"event": "menu", "t": tidy(now), "open": true, "items": items})
            } else {
                json!({"event": "menu", "t": tidy(now), "open": false})
            });
        }
    }

    /// She went out of sight, and everything around her too.
    fn nothing(&mut self, now: f64) {
        if self.last_bubble.take().is_some() {
            self.line(&json!({"event": "bubble", "t": tidy(now), "open": false}));
        }
        if self.last_chat.take().is_some() {
            self.line(&json!({"event": "chat", "t": tidy(now), "open": false}));
        }
        if self.last_menu.take().is_some() {
            self.line(&json!({"event": "menu", "t": tidy(now), "open": false}));
        }
    }
}

fn corners(r: Rect) -> [f64; 4] {
    [tidy(r.x), tidy(r.y), tidy(r.w), tidy(r.h)]
}

fn tidy(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn live(config: &Config) -> Result<()> {
    let lock = if config.allow_multiple { None } else { Some(lock_session()?) };
    let pack = find_pack(config)?;
    let (signals, wake, waker) = watch_signals()?;
    let (sender, requests) = channel();
    let post = Post::new(sender, waker);
    // Only the holder of the lock listens: there is one socket per session.
    let _server = lock.as_ref().and_then(|_| {
        control::serve(
            post.clone(),
            Duration::from_secs_f64(config.agent_after),
            config.chat,
            config.voice,
        )
        .inspect_err(|error| eprintln!("sidekick: commands won't reach her: {error:#}"))
        .ok()
    });
    lock::watch(post.clone());
    appearance::watch(post.clone());
    let music = pack.listens().then(|| saved::get("music", config.music, |_| true));
    let mut players = Some((post.clone(), config.music_ignore.clone()));
    if music == Some(true)
        && let Some((post, ignore)) = players.take()
    {
        music::watch(post, &ignore);
    }
    alerts::watch(&post, config.battery, config.disk, config.github);
    let chat = config.chat.then(|| Chat::new(post.clone(), &config.chat_model)).transpose()?;
    let settings = VoiceSettings {
        name: config.voice_name,
        pitch: config.voice_pitch,
        language: config.voice_language,
    };
    let voice = (config.chat && config.voice).then(|| Voice::new(post, settings)).transpose()?;
    let nap_after = Duration::from_secs_f64(config.nap_after);
    let idle = Idle::new(nap_after);
    let idle_name = idle.name();
    let (backend, mut desktop) = desktop::open(config.backend, Watch::new(wake, idle)?)?;

    // The first area tells how large to make her.
    let mut early = Vec::new();
    let (width, height, scale) = loop {
        if signals.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let events = desktop.wait(Duration::from_secs(60))?;
        let area = events.iter().rev().find_map(|event| match *event {
            Event::Area { width, height, scale } => Some((width, height, scale)),
            _ => None,
        });
        if events.contains(&Event::Closed) {
            bail!("the display went away");
        }
        early.extend(events);
        if let Some(area) = area {
            break area;
        }
    };
    let wanted_height =
        if config.height_asked { config.height } else { saved_height(config.height) };
    let art = load_art(&pack, wanted_height, scale)?;
    let seed = config.seed.unwrap_or_else(|| {
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        time.as_nanos() as u64 ^ u64::from(std::process::id())
    });
    let activity = saved::get("activity", config.activity, |_| true);
    let attention_minutes = saved::get("attention", config.attention_minutes, |minutes| {
        *minutes == 0.0 || *minutes == on_minutes(config.attention_minutes, ATTENTION)
    });
    let break_minutes = saved::get("breaks", config.break_minutes, |minutes| {
        *minutes == 0.0 || *minutes == on_minutes(config.break_minutes, BREAK)
    });
    let settings = Settings {
        activity,
        still: config.still,
        may_nap: config.may_nap,
        // 0: until she is called back.
        hide_seconds: if config.hide_minutes == 0.0 {
            f64::INFINITY
        } else {
            config.hide_minutes * 60.0
        },
        attention_seconds: or_never(attention_minutes),
    };
    let replies = saved::get("voice_replies", config.voice_replies, |_| true);
    let tuning = Tuning {
        activity,
        music,
        attention: attention_minutes > 0.0,
        breaks: break_minutes > 0.0,
        aloud: voice.is_some().then_some(replies),
    };
    let start = Instant::now();
    let log = Log {
        on: config.log,
        start,
        last_state: None,
        last_move: 0.0,
        last_place: (0.0, 0.0),
        last_bubble: None,
        last_menu: None,
        last_chat: None,
    };
    log.line(&json!({"event": "start", "backend": backend.name(), "idle": idle_name,
        "area": [width, height], "scale": scale}));
    let brain = Brain::new(settings, art.body, (width, height), seed, 0.0);
    let mut life = Life {
        pack,
        wanted_height,
        // A size from the command line is for this run only.
        keep_size: (!config.height_asked).then_some(config.height),
        hide_minutes: config.hide_minutes,
        nap_after,
        night: config.night,
        clock: f64::NEG_INFINITY,
        morning: false,
        dark: false,
        area: (width, height),
        art,
        brain,
        colors: &overlay::LIGHT,
        overlay: Overlay::new(config.font.clone()),
        menu: None,
        menu_left: None,
        chat,
        talk: Talk::new(voice.is_some()),
        reading_reply: false,
        voice,
        tuning,
        configured: Configured {
            activity: config.activity,
            music: config.music,
            attention_minutes: config.attention_minutes,
            break_minutes: config.break_minutes,
            replies: config.voice_replies,
        },
        players,
        playing: false,
        // A second Sidekick would tell everything twice.
        errands: if lock.is_some() { Errands::usual() } else { Errands::default() },
        agents: (0.0, Vec::new()),
        break_seconds: or_never(break_minutes),
        here: Some(0.0),
        pointed: None,
        keyboard: None,
        pressed: None,
        left_down: false,
        clicked: None,
        log,
        shown: None,
        stale: false,
        quit: false,
    };
    early.retain(|event| matches!(event, Event::Away | Event::Back));
    for event in &early {
        life.handle(event, 0.0);
    }
    life.run(desktop.as_mut(), &signals, &requests)
}

/// What a button went down on, other than her for the left one, which the brain looks after.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Around(Hit),
    /// The right button, on her.
    Her,
}

/// What the config says of the settings that the menu can change.
struct Configured {
    activity: Activity,
    music: bool,
    attention_minutes: f64,
    break_minutes: f64,
    replies: Replies,
}

/// Everything about her while she is on the screen.
struct Life {
    pack: Pack,
    wanted_height: f64,
    /// The height in the config, if sizes chosen in the menu are to be remembered.
    keep_size: Option<f64>,
    hide_minutes: f64,
    nap_after: Duration,
    night: Option<Night>,
    /// When the clock was last looked at, and whether it was night then.
    clock: f64,
    morning: bool,
    dark: bool,
    area: (f64, f64),
    art: Art,
    brain: Brain,
    colors: &'static overlay::Palette,
    overlay: Overlay,
    menu: Option<Menu>,
    /// When the pointer left everything while the menu was open.
    menu_left: Option<f64>,
    /// Her line to OpenCode, if she can be talked to, and the chat box.
    chat: Option<Chat>,
    talk: Talk,
    /// The voice was given a bubble to read, possibly still preparing the first sentence.
    reading_reply: bool,
    /// Her ears and her voice.
    voice: Option<Voice>,
    /// How she is set now, and what the config says.
    tuning: Tuning,
    configured: Configured,
    /// What it takes to follow the media players, until that begins, and whether one plays.
    players: Option<(Post, Vec<String>)>,
    playing: bool,
    /// What she does for the user.
    errands: Errands,
    /// The coding agents that are in the middle of something, and when she heard so.
    agents: (f64, Vec<AtWork>),
    /// How long the user is at it before she suggests a break, and since when they are. None: they are
    /// away.
    break_seconds: f64,
    here: Option<f64>,
    /// What the pointer is on in it.
    pointed: Option<Spot>,
    /// The keyboard is to be taken or given back.
    keyboard: Option<bool>,
    pressed: Option<(Button, Target)>,
    /// The left button went down on her and is still down.
    left_down: bool,
    /// When and where the left button last went down on her body, for double clicks.
    clicked: Option<(f64, f64, f64)>,
    log: Log,
    /// The picture on the screen and where it is.
    shown: Option<(Rc<Sprite>, f64, f64)>,
    /// The area changed: draw even if the picture is the same.
    stale: bool,
    quit: bool,
}

impl Life {
    fn run(
        &mut self,
        desktop: &mut dyn Desktop,
        signals: &Signals,
        requests: &Receiver<Request>,
    ) -> Result<()> {
        let mut drawn = f64::NEG_INFINITY;
        loop {
            let now = self.now();
            if signals.summon.swap(false, Ordering::Relaxed) {
                self.brain.summon(now);
            }
            for request in requests.try_iter() {
                self.obey(request, now);
            }
            if self.quit || signals.stop.load(Ordering::Relaxed) {
                return desktop.hide();
            }
            self.look_at_clock(desktop, now);
            self.look_after(now);
            if self.menu_left.is_some_and(|left| now >= left + MENU_REST) {
                self.close_menu(now);
            }
            if let Some(on) = self.keyboard.take() {
                desktop.type_here(on)?;
                self.talk.focused = on;
            }
            self.brain.converse(self.doing(), now);
            self.brain.advance(now);
            self.read_reply();
            let mut next = self.brain.next_change(now);
            // Pointers may report a thousand times a second: that is no reason to draw as often.
            if now - drawn >= FRAME {
                if self.draw(desktop, now)? {
                    drawn = now;
                }
                if let Some(caret) = self.overlay.caret().filter(|_| self.talk.open) {
                    desktop.caret_at(caret);
                }
            } else {
                next = next.min(drawn + FRAME);
            }
            if self.hearts(now).is_some() {
                next = next.min(now + HEART_FRAME);
            }
            if let Some(time) = self.brain.listening(now) {
                next = next.min(now + overlay::tune_rests(time));
            }
            if self.talk.open && self.talk.turn == Turn::Thinking {
                next = next.min(now + overlay::dots_rest(now));
            }
            if let Some(left) = self.menu_left {
                next = next.min(left + MENU_REST);
            }
            next = next.min(self.next_look(now));
            let wait = Duration::from_secs_f64((next - self.now()).clamp(0.0, 3600.0));
            for event in desktop.wait(wait)? {
                if event == Event::Closed {
                    return Ok(());
                }
                if event == Event::Unfinished {
                    let (text, caret) = desktop.unfinished();
                    self.talk.unfinished = (text.to_owned(), caret);
                }
                self.handle(&event, self.now());
            }
        }
    }

    fn now(&self) -> f64 {
        self.log.start.elapsed().as_secs_f64()
    }

    /// Nights are quieter, and she naps sooner.
    fn look_at_clock(&mut self, desktop: &mut dyn Desktop, now: f64) {
        let Some(night) = self.night.filter(|_| now - self.clock >= CLOCK) else { return };
        self.clock = now;
        let Some(minute) = clock::minute_of_day() else { return };
        let dark = night.contains(minute);
        if dark != self.dark {
            self.dark = dark;
            self.brain.night(dark, now);
            desktop.nap_after(if dark { self.nap_after / 2 } else { self.nap_after });
        }
        let morning = !dark && MORNING.contains(&minute);
        if morning && !self.morning {
            self.brain.morning();
        }
        self.morning = morning;
    }

    /// Tells what is due, and works along while there is work.
    fn look_after(&mut self, now: f64) {
        let due = self.errands.due(clock::now());
        self.join_in(now);
        for note in due {
            if note.key.as_deref() == Some("focus") {
                // She has just said that it is time for one.
                self.here = self.here.map(|_| now);
            }
            // The user wanted to be reminded: for that she comes back.
            if note.rank == Rank::Wanted && !self.brain.is_quiet(now) {
                self.brain.summon(now);
            }
            self.brain.say(note, now);
        }
        let Some(here) = self.here else { return };
        let busy = self.errands.focus().is_some()
            || self.brain.is_quiet(now)
            || self.brain.state() == State::Hidden;
        if now - here >= self.break_seconds && !busy {
            self.here = Some(now);
            let time = clock::span(now - here);
            let text = format!("You've been at it for {time}. Stretch your legs for a moment?");
            self.brain.say(Note { text, key: Some("break".into()), ..Note::default() }, now);
        }
    }

    /// Lets her do as the user does: focus, or work while there is work.
    fn join_in(&mut self, now: f64) {
        let focused = self.errands.focus().is_some();
        let heard = now - self.agents.0;
        let works = |agent: &AtWork| {
            let long = agent.working.is_some_and(|time| time + heard >= AGENT_WORKS);
            long && !agent.waits && agent.silent + heard < AGENT_LOST
        };
        let works = self.agents.1.iter().any(works);
        self.brain.focus(focused, now);
        self.brain.work(focused || works, now);
    }

    /// When `look_after` may have something to do next.
    fn next_look(&self, now: f64) -> f64 {
        let mut next = f64::INFINITY;
        if let Some(due) = self.errands.next() {
            next = now + ((due - clock::now()).max(0) as f64).min(MEMORY);
        }
        for agent in &self.agents.1 {
            let begins = agent.working.map_or(0.0, |time| self.agents.0 + AGENT_WORKS - time);
            next = next.min(if begins > now { begins } else { now + MEMORY });
        }
        // Later, if something is in the way then.
        let pause = self.here.map_or(f64::INFINITY, |here| here + self.break_seconds);
        next.min(if pause > now { pause } else { now + MEMORY })
    }

    /// The user came back, or left.
    fn here(&mut self, here: bool, now: f64) {
        self.here = here.then(|| self.here.unwrap_or(now));
        if !here {
            self.brain.unsay("break", now);
        }
    }

    fn run_errand(&mut self, errand: Errand, now: f64) -> Result<String> {
        let done = self.errands.run(errand, clock::now())?;
        self.join_in(now);
        Ok(done)
    }

    /// The coding agents she still believes to be busy, with the seconds since their turn began.
    fn busy_agents(&self, now: f64) -> impl Iterator<Item = (&AtWork, Option<f64>)> {
        let heard = now - self.agents.0;
        let there = self.agents.1.iter().filter(move |agent| agent.silent + heard < AGENT_LOST);
        there.map(move |agent| (agent, agent.working.map(|time| time + heard)))
    }

    /// What is going on, for the user.
    fn status(&self, now: f64) -> String {
        let mut lines = Vec::new();
        for (AtWork { agent, folder, waits, .. }, time) in self.busy_agents(now) {
            let place = if folder.is_empty() { String::new() } else { format!(" in {folder}") };
            match time {
                _ if *waits => lines.insert(0, format!("{agent} is waiting for you{place}")),
                Some(time) => {
                    lines.push(format!("{agent} is at work{place}, for {}", clock::span(time)));
                }
                None => {}
            }
        }
        lines.extend(self.errands.tell(clock::now()));
        // Otherwise she tells them right away.
        let held = self.errands.focus().is_some() || self.brain.is_quiet(now);
        match self.brain.more() {
            1 if held => lines.push("I'm holding a note for you".into()),
            more if held && more > 0 => {
                lines.push(format!("I'm holding {more} notes for you"));
            }
            _ => {}
        }
        if lines.is_empty() {
            "All quiet. Nothing needs you right now.".into()
        } else {
            lines.join("\n")
        }
    }

    /// The same for the model. It goes wherever the question goes: so without the names of folders.
    fn scene(&self, now: f64) -> String {
        let time = clock::now();
        let mut scene = format!("Now: {}.", clock::tell_all(time));
        if let Some(focus) = self.errands.focus() {
            scene += &format!(" {}.", focus.tell(time));
        }
        let list: Vec<String> = self
            .errands
            .reminders()
            .iter()
            .map(|one| format!("{}: {}", one.number, one.tell(time)))
            .collect();
        let none = |list: &[String]| if list.is_empty() { "none".into() } else { list.join("; ") };
        scene += &format!(" Reminders: {}.", none(&list));
        let agents: Vec<String> = self
            .busy_agents(now)
            .filter_map(|(AtWork { agent, waits, .. }, time)| match time {
                _ if *waits => Some(format!("{agent} waits for the user")),
                time => time.map(|time| format!("{agent} has worked for {}", clock::span(time))),
            })
            .collect();
        scene + &format!(" Coding agents at work: {}.", none(&agents))
    }

    fn tell_status(&mut self, now: f64) {
        let (text, key) = (self.status(now), Some("status".into()));
        self.brain.say(Note { text, key, rank: Rank::Asked, ..Note::default() }, now);
    }

    /// Wait for the bubble to appear. She may still be walking over, or the screen locked.
    fn read_reply(&mut self) {
        if self.tuning.aloud != Some(Replies::Always)
            || !self.brain.bubble().is_some_and(|note| note.rank == Rank::Asked)
        {
            self.stop_reply();
            return;
        }
        if let Some(voice) = &self.voice
            && let Some(text) = self.brain.unread_reply()
        {
            voice.hush();
            voice.say(text);
            voice.end();
            self.reading_reply = true;
        }
    }

    fn stop_reply(&mut self) {
        if std::mem::take(&mut self.reading_reply)
            && let Some(voice) = &self.voice
        {
            voice.hush();
        }
    }

    /// Her part in the conversation, including answers outside chat.
    fn doing(&self) -> Option<Doing> {
        let talk = &self.talk;
        match (talk.ear, talk.turn) {
            _ if !talk.open => (self.reading_reply && talk.speaking).then_some(Doing::Speaks),
            (Ear::Opening | Ear::Open, _) => Some(Doing::Listens),
            _ if talk.speaking => Some(Doing::Speaks),
            (Ear::Thinking, _) | (_, Turn::Thinking) => Some(Doing::Thinks),
            _ => None,
        }
    }

    /// Does what another program asks for, or tells her about the lock screen or music.
    fn obey(&mut self, request: Request, now: f64) {
        self.brain.advance(now);
        match request {
            Request::Say(note) => self.brain.say(note, now),
            Request::Unsay(key) => self.brain.unsay(&key, now),
            Request::Hide => {
                self.brain.hide(now);
                self.close_menu(now);
                self.close_chat(now);
            }
            Request::Show => self.brain.summon(now),
            Request::Quiet(seconds) => self.brain.quiet(seconds, now),
            Request::Locked(locked) => {
                self.here(!locked, now);
                self.brain.locked(locked, now);
                self.close_menu(now);
                if locked {
                    self.close_chat(now);
                }
            }
            Request::DarkMode(dark) => {
                self.colors = if dark { &overlay::DARK } else { &overlay::LIGHT };
            }
            Request::Music(playing) => {
                self.playing = playing;
                if self.tuning.music == Some(true) {
                    self.brain.music(playing, now);
                }
            }
            Request::Chat if self.talk.open => self.close_chat(now),
            Request::Chat => self.open_chat(now),
            Request::NewChat => {
                self.forget_chat();
                self.open_chat(now);
            }
            Request::Ask(text) => {
                self.open_chat(now);
                let wish = self.talk.ask(&text, now);
                self.grant(wish, now);
            }
            Request::Words(number, words) => self.hear(number, words, now),
            Request::Errand(errand) => {
                // Whoever asked got their answer before it was tried.
                if let Err(error) = self.run_errand(errand, now) {
                    let text = format!("That didn't work: {error:#}");
                    self.brain.say(Note { text, rank: Rank::Asked, ..Note::default() }, now);
                }
            }
            Request::Status => {
                self.close_chat(now);
                self.brain.summon(now);
                self.tell_status(now);
            }
            Request::Agents(agents) => {
                self.agents = (now, agents);
                self.join_in(now);
            }
            Request::Talk => {
                self.open_chat(now);
                let wish = self.talk.microphone();
                self.grant(wish, now);
            }
            Request::Voice(Heard::Level(_)) if !self.talk.open => {}
            Request::Voice(heard) => {
                let wish = self.talk.listen(heard, now);
                self.grant(wish, now);
            }
            Request::Quit => self.quit = true,
        }
        self.note(now);
    }

    fn handle(&mut self, event: &Event, now: f64) {
        self.log.input(event, now);
        self.brain.advance(now);
        match *event {
            Event::Area { width, height, scale } => {
                if scale != self.art.scale() {
                    self.reload(scale);
                }
                self.area = (width, height);
                self.close_menu(now);
                self.brain.resize(self.area, self.art.body, now);
                self.stale = true;
            }
            Event::Down { button, x, y } => {
                // Any click on her or the box takes the keyboard back.
                if self.talk.open && !self.talk.focused {
                    self.keyboard = Some(true);
                }
                self.press(event, button, x, y, now);
            }
            Event::Up { button, x, y } => self.release(event, button, x, y, now),
            Event::Move { x, y } => {
                self.menu_left = None;
                if let Some(menu) = &mut self.menu {
                    menu.hover = match self.overlay.hit(x, y) {
                        Some(Hit::Menu(item)) => item,
                        _ => None,
                    };
                }
                self.pointed = match self.overlay.hit(x, y) {
                    Some(Hit::Chat(spot)) if self.talk.open => Some(spot),
                    _ => None,
                };
                let pose = self.brain.pose(now);
                let on_head = self.overlay.hit(x, y).is_none()
                    && self
                        .shot(now)
                        .is_some_and(|shot| shot.head.contains(x - pose.x, y - pose.y));
                self.brain.handle(event, on_head, now);
            }
            Event::Leave => {
                self.pointed = None;
                if let Some(menu) = &mut self.menu {
                    menu.hover = None;
                    self.menu_left = Some(now);
                }
            }
            Event::Key(key) if self.talk.open => {
                let wish = self.talk.key(key, now);
                self.grant(wish, now);
            }
            Event::Scroll { by } if self.talk.open => self.overlay.scroll(by / CHAT_LINE, 0.0),
            Event::Unfocused => {
                self.talk.focused = false;
                self.talk.unfinished = Default::default();
            }
            Event::Key(_) | Event::Scroll { .. } | Event::Unfinished => {}
            Event::Away => {
                self.here(false, now);
                self.brain.handle(event, false, now);
                self.close_chat(now);
            }
            Event::Back | Event::Closed => {
                self.here(true, now);
                self.brain.handle(event, false, now);
            }
        }
        // Short states count too, even if no picture of them is drawn.
        self.note(now);
    }

    fn press(&mut self, event: &Event, button: Button, x: f64, y: f64, now: f64) {
        if self.brain.state() == State::Hidden {
            return;
        }
        if let Some(hit) = self.overlay.hit(x, y) {
            self.pressed = Some((button, Target::Around(hit)));
            return;
        }
        let pose = self.brain.pose(now);
        let shot = self.art.shot(pose.clip, pose.frame, pose.facing);
        let (on_x, on_y) = (x - pose.x, y - pose.y);
        // A click on a heart or a note is a click on nothing.
        let floating = self.hearts(now).is_some() || self.brain.listening(now).is_some();
        if floating && !shot.visible.contains(on_x, on_y) {
            return;
        }
        match button {
            Button::Left if self.menu.is_some() => self.close_menu(now),
            Button::Left => {
                self.left_down = true;
                let on_head = shot.head.contains(on_x, on_y);
                self.brain.handle(event, on_head, now);
                // Twice on the head means more petting.
                let last = self.clicked.replace((now, x, y)).filter(|_| !on_head);
                if on_head {
                    self.clicked = None;
                }
                if last.is_some_and(|(then, was_x, was_y)| {
                    now - then <= DOUBLE_CLICK.0 && (x - was_x).hypot(y - was_y) <= DOUBLE_CLICK.1
                }) {
                    self.clicked = None;
                    if !self.talk.open {
                        self.open_chat(now);
                    }
                }
            }
            Button::Right if !self.left_down => self.pressed = Some((button, Target::Her)),
            _ => {}
        }
    }

    fn release(&mut self, event: &Event, button: Button, x: f64, y: f64, now: f64) {
        if button == Button::Left && std::mem::take(&mut self.left_down) {
            self.brain.handle(event, false, now);
            return;
        }
        let Some((_, target)) = self.pressed.take_if(|(pressed, _)| *pressed == button) else {
            return;
        };
        match target {
            Target::Her if self.menu.is_some() => self.close_menu(now),
            Target::Her => self.open_menu(now),
            // Letting go somewhere else is a change of mind.
            Target::Around(hit) if self.overlay.hit(x, y) != Some(hit) => {}
            Target::Around(Hit::Bubble) => {
                let key = self.brain.bubble().and_then(|note| note.key.clone());
                let key = key.unwrap_or_default();
                self.errands.seen(&key);
                self.brain.dismiss(now);
                if key == "chat" {
                    self.open_chat(now);
                }
            }
            Target::Around(Hit::Chat(spot)) if button == Button::Left => match spot {
                Spot::Body => {}
                Spot::New => self.forget_chat(),
                Spot::Close => self.close_chat(now),
                Spot::Microphone => {
                    let wish = self.talk.microphone();
                    self.grant(wish, now);
                }
            },
            Target::Around(Hit::Chat(_)) => {}
            Target::Around(Hit::Menu(Some(item))) if button == Button::Left => {
                self.choose(item, now);
            }
            Target::Around(Hit::Menu(_)) => {}
        }
    }

    fn open_menu(&mut self, now: f64) {
        self.close_chat(now);
        let Some(shot) = self.shot(now) else { return };
        let pose = self.brain.pose(now);
        self.brain.hold(true, now);
        self.menu = Some(Menu {
            beside: shot.visible.moved(pose.x, pose.y),
            hover: None,
            talk: self.chat.is_some(),
            focus: self.errands.focus().map(|focus| {
                // As `clock::span` rounds it.
                (focus.left(clock::now()) / 60.0).round().max(1.0) as i64
            }),
            quiet: self.brain.is_quiet(now),
            hide_minutes: self.hide_minutes,
            height: self.wanted_height,
            can_shrink: next_size(self.wanted_height, false).is_some(),
            can_grow: next_size(self.wanted_height, true).is_some(),
            tuning: self.tuning,
            settings: false,
        });
        self.menu_left = None;
    }

    fn close_menu(&mut self, now: f64) {
        self.menu_left = None;
        if self.menu.take().is_some() {
            self.brain.hold(false, now);
        }
    }

    fn open_chat(&mut self, now: f64) {
        if self.chat.is_none() {
            return;
        }
        self.close_menu(now);
        // Stop a bubble before a new question can start the microphone or its own answer.
        self.stop_reply();
        // Whoever wants to talk is here, and wants to see her.
        self.brain.summon(now);
        self.brain.handle(&Event::Back, false, now);
        self.brain.unsay("chat", now);
        self.brain.hold(true, now);
        self.talk.open = true;
        self.keyboard = Some(true);
    }

    /// Closes the box. An answer that is still coming goes on, and will be told.
    fn close_chat(&mut self, now: f64) {
        if std::mem::take(&mut self.talk.open) {
            if self.talk.ear != Ear::Off {
                self.talk.ear = Ear::Off;
                self.grant(Wish::Cancel, now);
            }
            self.grant(Wish::Hush, now);
            self.pointed = None;
            self.talk.unfinished = Default::default();
            self.keyboard = Some(false);
            self.brain.hold(false, now);
        }
    }

    fn forget_chat(&mut self) {
        if let Some(chat) = &self.chat {
            chat.forget();
            self.talk.forget();
            if let Some(voice) = &self.voice {
                voice.hush();
            }
        }
    }

    fn grant(&mut self, wish: Wish, now: f64) {
        match wish {
            Wish::Nothing => {}
            Wish::Ask(number, text) => {
                if let Some(voice) = &self.voice {
                    voice.hush();
                }
                if let Some(errand) = Errand::direct(&text, clock::now()) {
                    let done = self.run_errand(errand, now);
                    let done = done.unwrap_or_else(|error| format!("That didn't work: {error:#}"));
                    if let Some(voice) = self.voice.as_ref().filter(|_| self.reads_aloud(number)) {
                        voice.say(&done);
                        voice.end();
                    }
                    self.talk.did_at_once(&done);
                } else if let Some(chat) = &self.chat {
                    chat.ask(number, &text, &self.scene(now));
                }
            }
            Wish::Stop => {
                if let Some(chat) = &self.chat {
                    chat.stop();
                }
            }
            Wish::Close => self.close_chat(now),
            Wish::Listen => {
                // Whoever begins to speak has heard enough of the last answer.
                if let Some(chat) = self.chat.as_ref().filter(|_| self.talk.is_busy()) {
                    chat.stop();
                }
                if let Some(voice) = &self.voice {
                    voice.listen();
                }
            }
            Wish::Finish | Wish::Cancel | Wish::Hush => {
                if let Some(voice) = &self.voice {
                    match wish {
                        Wish::Finish => voice.finish(),
                        Wish::Cancel => voice.cancel(),
                        _ => voice.hush(),
                    }
                }
            }
            Wish::Lines(lines) => self.overlay.scroll(lines, 0.0),
            Wish::Pages(pages) => self.overlay.scroll(0.0, pages),
        }
    }

    /// Is the answer to this question to be read aloud? Only while the box is open: it shows who is
    /// speaking, and how to stop it.
    fn reads_aloud(&self, number: u64) -> bool {
        let aloud = match self.tuning.aloud {
            Some(Replies::Spoken) => self.talk.spoken,
            Some(Replies::Always) => true,
            Some(Replies::Never) | None => false,
        };
        aloud && self.talk.open && self.talk.awaits(number)
    }

    fn hear(&mut self, number: u64, words: Words, now: f64) {
        let aloud = self.reads_aloud(number);
        if let Words::Order(verb, rest) = &words {
            if self.talk.awaits(number) {
                let time = clock::now();
                let done =
                    Errand::parse(verb, rest, time).and_then(|one| self.run_errand(one, now));
                // Talk mode reads the confirmation too, even after a spoken introduction.
                let news = self.tuning.aloud == Some(Replies::Always)
                    || done.is_err()
                    || self.talk.answer.trim().is_empty();
                let done = done.unwrap_or_else(|error| format!("That didn't work: {error:#}"));
                if let Some(voice) = self.voice.as_ref().filter(|_| aloud && news) {
                    voice.say(&format!("{done}\n"));
                }
                self.talk.did(&done);
            }
            return;
        }
        if let Some(voice) = self.voice.as_ref().filter(|_| aloud) {
            match &words {
                Words::Piece(piece) => voice.say(piece),
                Words::Order(..) => {}
                Words::Done => voice.end(),
                Words::Failed(why) => {
                    voice.say(why);
                    voice.end();
                }
                Words::Stopped => voice.hush(),
            }
        }
        // Stopped by the user: that is no news.
        let news = words != Words::Stopped;
        if self.talk.hear(number, words) && news && !self.talk.open {
            let text = control::clean(&self.talk.answer, message::MAX_TEXT);
            let key = Some("chat".into());
            self.brain.say(Note { text, key, ..Note::default() }, now);
        }
    }

    fn choose(&mut self, item: Item, now: f64) {
        match item {
            Item::Talk => {
                self.close_menu(now);
                self.open_chat(now);
            }
            Item::Status => {
                self.tell_status(now);
                self.close_menu(now);
            }
            Item::Remind => {
                self.close_menu(now);
                self.open_chat(now);
                self.talk.begin(REMIND_ME);
            }
            Item::Focus => {
                // Before the menu closes, or she may begin to tell something that has to wait.
                let on = self.errands.focus().is_none();
                let errand = if on {
                    Errand::Focus { minutes: FOCUS, on: String::new() }
                } else {
                    Errand::EndFocus
                };
                let text = match self.run_errand(errand, now) {
                    Ok(_) if on => format!("{FOCUS} minutes, starting now. I'll hold your notes."),
                    Ok(done) => format!("{done}."),
                    Err(error) => format!("That didn't work: {error:#}"),
                };
                let key = Some("focus".into());
                self.brain.say(Note { text, key, rank: Rank::Asked, ..Note::default() }, now);
                self.close_menu(now);
            }
            Item::Smaller | Item::Larger => {
                if let Some(height) = next_size(self.wanted_height, item == Item::Larger) {
                    self.set_height(height, now);
                }
            }
            Item::Hide => {
                self.brain.hide(now);
                self.close_menu(now);
            }
            Item::Quiet => {
                let seconds = (!self.brain.is_quiet(now)).then_some(QUIET);
                self.brain.quiet(seconds, now);
                self.close_menu(now);
            }
            Item::Settings | Item::Back => {
                if let Some(menu) = &mut self.menu {
                    (menu.settings, menu.hover) = (item == Item::Settings, None);
                }
            }
            Item::Activity
            | Item::Music
            | Item::Attention
            | Item::Breaks
            | Item::Aloud
            | Item::TalkMode => {
                self.tune(item, now);
            }
            Item::Quit => self.quit = true,
        }
    }

    /// Changes a setting to the next of its values, for now and for the next time she starts.
    fn tune(&mut self, item: Item, now: f64) {
        let (tuning, configured) = (&mut self.tuning, &self.configured);
        let kept = match item {
            Item::Activity => {
                tuning.activity = match tuning.activity {
                    Activity::Calm => Activity::Normal,
                    Activity::Normal => Activity::Lively,
                    Activity::Lively => Activity::Calm,
                };
                self.brain.set_activity(tuning.activity, now);
                saved::keep("activity", tuning.activity, configured.activity)
            }
            Item::Music => {
                let on = tuning.music != Some(true);
                tuning.music = Some(on);
                if on && let Some((post, ignore)) = self.players.take() {
                    music::watch(post, &ignore);
                }
                self.brain.music(on && self.playing, now);
                saved::keep("music", on, configured.music)
            }
            Item::Attention => {
                tuning.attention = !tuning.attention;
                let minutes =
                    on_if(tuning.attention, on_minutes(configured.attention_minutes, ATTENTION));
                self.brain.set_attention(or_never(minutes), now);
                saved::keep("attention", minutes, configured.attention_minutes)
            }
            Item::Breaks => {
                tuning.breaks = !tuning.breaks;
                let minutes = on_if(tuning.breaks, on_minutes(configured.break_minutes, BREAK));
                self.break_seconds = or_never(minutes);
                self.here = self.here.map(|_| now);
                saved::keep("breaks", minutes, configured.break_minutes)
            }
            Item::TalkMode | Item::Aloud => {
                let Some(current) = tuning.aloud else { return };
                let next = if item == Item::TalkMode {
                    current.toggle_talk_mode(configured.replies)
                } else {
                    match current {
                        Replies::Spoken => Replies::Always,
                        Replies::Always => Replies::Never,
                        Replies::Never => Replies::Spoken,
                    }
                };
                tuning.aloud = Some(next);
                saved::keep("voice_replies", next, configured.replies)
            }
            _ => return,
        };
        if let Err(error) = kept {
            eprintln!("sidekick: the setting won't be remembered: {error:#}");
        }
        if let Some(menu) = &mut self.menu {
            menu.tuning = self.tuning;
        }
        self.log.line(&json!({"event": "setting", "t": tidy(now), "name": item.name()}));
    }

    fn set_height(&mut self, height: f64, now: f64) {
        self.wanted_height = height;
        self.reload(self.art.scale());
        self.brain.resize(self.area, self.art.body, now);
        self.stale = true;
        if let Some(menu) = &mut self.menu {
            menu.height = height;
            menu.can_shrink = next_size(height, false).is_some();
            menu.can_grow = next_size(height, true).is_some();
        }
        if let Some(configured) = self.keep_size
            && let Err(error) = saved::keep("height", height, configured)
        {
            eprintln!("sidekick: her size won't be remembered: {error:#}");
        }
        self.log.line(&json!({"event": "height", "t": tidy(now), "height": height}));
    }

    fn reload(&mut self, scale: f64) {
        // Her folder may be changing under us: better the wrong size than no companion.
        match load_art(&self.pack, self.wanted_height, scale) {
            Ok(art) => self.art = art,
            Err(error) => eprintln!("sidekick: keeping the old size: {error:#}"),
        }
    }

    /// Seconds since she was petted, while hearts still float.
    fn hearts(&self, now: f64) -> Option<f64> {
        let since = now - self.brain.petted()?;
        (0.0..HEARTS).contains(&since).then_some(since)
    }

    fn shot(&mut self, now: f64) -> Option<Shot> {
        let pose = self.brain.pose(now);
        (self.brain.state() != State::Hidden)
            .then(|| self.art.shot(pose.clip, pose.frame, pose.facing))
    }

    fn note(&mut self, now: f64) {
        if self.log.on {
            let shot = self.shot(now);
            self.log.state(&self.brain, shot.as_ref(), now);
        }
    }

    /// Updates the screen if there is anything new. True if there was.
    fn draw(&mut self, desktop: &mut dyn Desktop, now: f64) -> Result<bool> {
        self.note(now);
        let Some(shot) = self.shot(now) else {
            if self.shown.take().is_some() {
                desktop.hide()?;
                self.overlay.clear();
                self.log.nothing(now);
            }
            return Ok(false);
        };
        let pose = self.brain.pose(now);
        // Whole device pixels only: moving by less changes nothing.
        let snap = |v: f64| (v * self.art.scale()).round() / self.art.scale();
        let scene = Scene {
            colors: self.colors,
            area: self.area,
            scale: self.art.scale(),
            her: (&shot.sprite, snap(pose.x + shot.x), snap(pose.y + shot.y)),
            visible: shot.visible.moved(pose.x, pose.y),
            head: shot.head.moved(pose.x, pose.y),
            bubble: self.brain.bubble().filter(|_| self.menu.is_none()),
            more: self.brain.more(),
            menu: self.menu.as_ref(),
            talk: self.talk.open.then_some((&self.talk, self.pointed)),
            now,
            hearts: self.hearts(now),
            tune: self.brain.listening(now),
        };
        let picture = self.overlay.draw(&scene);
        self.log.around(&scene, &self.overlay, now);
        let (x, y) = (picture.x, picture.y);
        let same = !std::mem::take(&mut self.stale)
            && matches!(&self.shown, Some((sprite, sx, sy))
            if Rc::ptr_eq(sprite, &picture.sprite) && (*sx, *sy) == (x, y));
        if !same {
            desktop.show(&picture.sprite, x, y)?;
            self.shown = Some((picture.sprite, x, y));
        }
        Ok(!same)
    }
}

/// The size chosen in the menu, else the configured one.
fn saved_height(configured: f64) -> f64 {
    saved::get("height", configured, |height| (MIN_HEIGHT..=MAX_HEIGHT).contains(height))
}

/// How many minutes something takes once it is switched on.
fn on_minutes(configured: f64, usual: f64) -> f64 {
    if configured > 0.0 { configured } else { usual }
}

fn on_if(on: bool, minutes: f64) -> f64 {
    if on { minutes } else { 0.0 }
}

/// 0 minutes: never.
fn or_never(minutes: f64) -> f64 {
    if minutes > 0.0 { minutes * 60.0 } else { f64::INFINITY }
}

/// The next size up or down in the menu's steps. None if there is none.
fn next_size(height: f64, up: bool) -> Option<f64> {
    let steps = height / SIZE_STEP;
    let next = if up { steps.floor() + 1.0 } else { steps.ceil() - 1.0 } * SIZE_STEP;
    (MIN_HEIGHT..=MAX_HEIGHT).contains(&next).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_go_in_steps_and_stop_at_the_limits() {
        assert_eq!(next_size(160.0, true), Some(180.0));
        assert_eq!(next_size(160.0, false), Some(140.0));
        assert_eq!(next_size(170.0, true), Some(180.0));
        assert_eq!(next_size(170.0, false), Some(160.0));
        assert_eq!(next_size(100.0, false), None);
        assert_eq!(next_size(MAX_HEIGHT, true), None);
    }
}
