//! Has the user left? Asked of the compositor, else of the X server, else guessed from when she
//! was last touched.

use std::os::fd::{AsFd, BorrowedFd};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::desktop::Event;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    ExtIdleNotify,
    ScreenSaver,
    Touch,
}

/// An X server inside a Wayland session sees only part of the input, so it isn't asked there.
fn choose(notifier: bool, wayland_session: bool, screen_saver: impl FnOnce() -> bool) -> Choice {
    if notifier {
        Choice::ExtIdleNotify
    } else if !wayland_session && screen_saver() {
        Choice::ScreenSaver
    } else {
        Choice::Touch
    }
}

/// Tells when idle time crosses the limit, either way.
#[derive(Debug)]
struct Gate {
    limit: Duration,
    away: bool,
    /// The limit asked for since the user left. Measured by a new limit they might seem to be
    /// back, or to leave once more, so it has to wait until they are here.
    next: Option<Duration>,
}

impl Gate {
    fn new(limit: Duration) -> Gate {
        Gate { limit, away: false, next: None }
    }

    /// Takes over the new limit if there is one and the user is here. True if it did.
    fn adopt(&mut self) -> bool {
        if self.away {
            return false;
        }
        let Some(limit) = self.next.take().filter(|next| *next != self.limit) else { return false };
        self.limit = limit;
        true
    }

    fn update(&mut self, idle: Duration) -> Option<Event> {
        let away = idle >= self.limit;
        (std::mem::replace(&mut self.away, away) != away).then_some(if away {
            Event::Away
        } else {
            Event::Back
        })
    }

    /// How long until the answer could change.
    fn wait(&self, idle: Duration) -> Duration {
        if self.away {
            Duration::from_secs(1)
        } else {
            self.limit.saturating_sub(idle).max(Duration::from_millis(50))
        }
    }
}

enum Source {
    Notifier(Notifier),
    Screen { conn: Box<RustConnection>, root: u32, next: Instant },
    Touch { last: Instant },
}

pub struct Idle {
    source: Source,
    gate: Gate,
}

impl Idle {
    pub fn new(limit: Duration) -> Idle {
        let notifier = Notifier::connect(limit).ok();
        let mut screen = None;
        let wayland_session = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let choice = choose(notifier.is_some(), wayland_session, || {
            screen = connect_screen_saver().ok();
            screen.is_some()
        });
        let source = match (choice, notifier, screen) {
            (Choice::ExtIdleNotify, Some(notifier), _) => Source::Notifier(notifier),
            (Choice::ScreenSaver, _, Some((conn, root))) => {
                Source::Screen { conn, root, next: Instant::now() }
            }
            _ => Source::Touch { last: Instant::now() },
        };
        Idle { source, gate: Gate::new(limit) }
    }

    /// Changes how long the user has to be idle to count as away.
    pub fn nap_after(&mut self, limit: Duration) {
        self.gate.next = Some(limit);
        self.adopt();
    }

    fn adopt(&mut self) {
        if !self.gate.adopt() {
            return;
        }
        match &mut self.source {
            Source::Notifier(notifier) => notifier.restart(self.gate.limit),
            // Ask again now: by the new limit the user may have left already.
            Source::Screen { next, .. } => *next = Instant::now(),
            Source::Touch { .. } => {}
        }
    }

    /// The name used in the log.
    pub fn name(&self) -> &'static str {
        match self.source {
            Source::Notifier(_) => "ext-idle-notify",
            Source::Screen { .. } => "screensaver",
            Source::Touch { .. } => "touch",
        }
    }

    /// Readable when [`Idle::update`] should be called.
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        match &self.source {
            Source::Notifier(notifier) => Some(notifier.conn.as_fd()),
            _ => None,
        }
    }

    /// When to call [`Idle::update`] even if nothing is readable.
    pub fn due(&self) -> Option<Instant> {
        match &self.source {
            Source::Notifier(_) => None,
            Source::Screen { next, .. } => Some(*next),
            Source::Touch { last } => (!self.gate.away).then(|| *last + self.gate.limit),
        }
    }

    pub fn update(&mut self, readable: bool) -> Vec<Event> {
        let events = match &mut self.source {
            Source::Notifier(notifier) if readable => match notifier.read() {
                Ok(events) => {
                    if let Some(last) = events.last() {
                        self.gate.away = *last == Event::Away;
                    }
                    events
                }
                Err(_) => {
                    self.source = Source::Touch { last: Instant::now() };
                    let back = std::mem::take(&mut self.gate.away).then_some(Event::Back);
                    back.into_iter().collect()
                }
            },
            Source::Notifier(_) => Vec::new(),
            Source::Screen { conn, root, next } => {
                if Instant::now() < *next {
                    return Vec::new();
                }
                let reply = conn.screensaver_query_info(*root).ok().and_then(|c| c.reply().ok());
                let idle = reply.map_or(0, |info| info.ms_since_user_input);
                let idle = Duration::from_millis(idle.into());
                let event = self.gate.update(idle);
                *next = Instant::now() + self.gate.wait(idle);
                event.into_iter().collect()
            }
            Source::Touch { last } => self.gate.update(last.elapsed()).into_iter().collect(),
        };
        self.adopt();
        events
    }

    pub fn touched(&mut self) -> Option<Event> {
        let Source::Touch { last } = &mut self.source else { return None };
        *last = Instant::now();
        let event = self.gate.update(Duration::ZERO);
        self.adopt();
        event
    }
}

fn connect_screen_saver() -> Result<(Box<RustConnection>, u32)> {
    use x11rb::connection::Connection as _;
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    conn.screensaver_query_info(root)?.reply()?;
    Ok((Box::new(conn), root))
}

/// ext_idle_notifier_v1 on a connection of its own, so it works whatever she is drawn with.
struct Notifier {
    conn: Connection,
    queue: EventQueue<Heard>,
    notifier: ExtIdleNotifierV1,
    seat: WlSeat,
    heard: Heard,
}

#[derive(Default)]
struct Heard {
    /// The only one that counts: a replaced one may still have something to say.
    current: Option<ExtIdleNotificationV1>,
    events: Vec<Event>,
}

impl Notifier {
    fn connect(limit: Duration) -> Result<Notifier> {
        let conn = Connection::connect_to_env()?;
        let (globals, queue) = registry_queue_init::<Heard>(&conn)?;
        let handle = queue.handle();
        let notifier: ExtIdleNotifierV1 = globals.bind(&handle, 1..=1, ())?;
        let seat: WlSeat = globals.bind(&handle, 1..=1, ()).context("no seat")?;
        let mut found = Notifier { conn, queue, notifier, seat, heard: Heard::default() };
        found.restart(limit);
        found.queue.roundtrip(&mut found.heard)?;
        Ok(found)
    }

    /// Asks for word after `limit`, in place of what was asked before. The compositor counts from
    /// now, and tells nothing about a user who has already left.
    fn restart(&mut self, limit: Duration) {
        let limit = limit.as_millis().try_into().unwrap_or(u32::MAX);
        let new = self.notifier.get_idle_notification(limit, &self.seat, &self.queue.handle(), ());
        if let Some(old) = self.heard.current.replace(new) {
            old.destroy();
            // What it said before anyone asked no longer counts either.
            self.heard.events.clear();
        }
        // A broken connection shows when reading.
        let _ = self.queue.flush();
    }

    fn read(&mut self) -> Result<Vec<Event>> {
        if let Some(guard) = self.queue.prepare_read() {
            guard.read()?;
        }
        self.queue.dispatch_pending(&mut self.heard)?;
        self.queue.flush()?;
        Ok(std::mem::take(&mut self.heard.events))
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for Heard {
    fn event(
        heard: &mut Heard,
        from: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Heard>,
    ) {
        if heard.current.as_ref() != Some(from) {
            return;
        }
        match event {
            ext_idle_notification_v1::Event::Idled => heard.events.push(Event::Away),
            ext_idle_notification_v1::Event::Resumed => heard.events.push(Event::Back),
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Heard {
    fn event(
        _: &mut Heard,
        _: &WlRegistry,
        _: <WlRegistry as wayland_client::Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Heard>,
    ) {
    }
}

delegate_noop!(Heard: ignore WlSeat);
delegate_noop!(Heard: ExtIdleNotifierV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compositor_knows_best() {
        let never = || panic!("the X server must not be asked");
        assert_eq!(choose(true, true, never), Choice::ExtIdleNotify);
        assert_eq!(choose(true, false, never), Choice::ExtIdleNotify);
    }

    #[test]
    fn the_x_server_is_asked_only_on_a_real_x11_session() {
        assert_eq!(choose(false, false, || true), Choice::ScreenSaver);
        assert_eq!(choose(false, true, || true), Choice::Touch);
        assert_eq!(choose(false, false, || false), Choice::Touch);
    }

    #[test]
    fn leaving_and_coming_back_are_told_once() {
        let second = Duration::from_secs;
        let mut gate = Gate::new(second(10));
        assert_eq!(gate.update(second(3)), None);
        assert_eq!(gate.wait(second(3)), second(7));
        assert_eq!(gate.update(second(10)), Some(Event::Away));
        assert_eq!(gate.update(second(60)), None);
        assert_eq!(gate.wait(second(60)), second(1));
        assert_eq!(gate.update(second(0)), Some(Event::Back));
        assert_eq!(gate.update(second(1)), None);
    }

    #[test]
    fn a_new_limit_counts_at_once_while_the_user_is_here() {
        let second = Duration::from_secs;
        let mut gate = Gate::new(second(600));
        assert_eq!(gate.update(second(400)), None);
        gate.next = Some(second(600));
        assert!(!gate.adopt(), "nothing changed");
        gate.next = Some(second(300));
        assert!(gate.adopt());
        assert_eq!(gate.update(second(401)), Some(Event::Away));
    }

    #[test]
    fn a_new_limit_waits_for_a_user_who_is_away() {
        let second = Duration::from_secs;
        for limit in [100, 900] {
            let mut gate = Gate::new(second(300));
            assert_eq!(gate.update(second(310)), Some(Event::Away));
            gate.next = Some(second(limit));
            assert!(!gate.adopt());
            assert_eq!(gate.update(second(311)), None, "still away, whatever the limit is now");
            assert_eq!(gate.update(second(1)), Some(Event::Back));
            assert!(gate.adopt());
            assert_eq!(gate.limit, second(limit));
            assert_eq!(gate.update(second(2)), None);
        }
        // Changed there and back again while they were away.
        let mut gate = Gate::new(second(300));
        gate.update(second(310));
        gate.next = Some(second(100));
        gate.next = Some(second(300));
        gate.update(second(0));
        assert!(!gate.adopt());
    }

    #[test]
    fn a_new_limit_works_when_only_touches_tell() {
        let limit = Duration::from_millis;
        let last = Instant::now();
        let mut idle = Idle { source: Source::Touch { last }, gate: Gate::new(limit(60_000)) };
        idle.nap_after(limit(20));
        assert_eq!(idle.due(), Some(last + limit(20)));
        std::thread::sleep(limit(25));
        assert_eq!(idle.update(false), [Event::Away]);
        idle.nap_after(limit(60_000));
        assert_eq!(idle.update(false), []);
        assert_eq!(idle.due(), None, "asleep until she is touched");
        assert_eq!(idle.touched(), Some(Event::Back));
        assert_eq!(idle.gate.limit, limit(60_000));
        assert_eq!(idle.update(false), []);
        assert_eq!(idle.touched(), None);
    }
}
