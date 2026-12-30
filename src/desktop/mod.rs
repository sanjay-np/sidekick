//! Where she is drawn. The backend is chosen by what the running system offers, never by name.

mod keymap;
mod keys;
mod touch;
mod wayland;
mod x11;

use std::fs::File;
use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::idle::Idle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Other,
}

impl Button {
    pub fn name(self) -> &'static str {
        match self {
            Button::Left => "left",
            Button::Right => "right",
            Button::Other => "other",
        }
    }
}

/// Coordinates are logical pixels from the top left of the area she may use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The usable area changed (also sent once at the start).
    Area {
        width: f64,
        height: f64,
        scale: f64,
    },
    Down {
        button: Button,
        x: f64,
        y: f64,
    },
    Move {
        x: f64,
        y: f64,
    },
    Up {
        button: Button,
        x: f64,
        y: f64,
    },
    /// The pointer left everything that is drawn. Not a sign of the user.
    Leave,
    /// The user left, or came back.
    Away,
    Back,
    /// Only between `type_here(true)` and `type_here(false)`.
    Key(Key),
    /// What an input method has not finished changed: see `Desktop::unfinished`. Finished text comes
    /// as `Key`s.
    Unfinished,
    /// The wheel turned over her or what is around her, in logical pixels: down is positive.
    Scroll {
        by: f64,
    },
    /// The keyboard went to another window.
    Unfocused,
    Closed,
}

/// What a key means in a line of text. `Event` stays `Copy`: composed text comes as several
/// `Char`s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    NewLine,
    Escape,
    Backspace,
    BackWord,
    Delete,
    DeleteWord,
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    ClearAll,
    /// The backends turn it into the text of the clipboard.
    Paste,
}

/// Logical pixels for one step of the wheel: three lines of text.
const WHEEL_STEP: f64 = 45.0;

impl Event {
    /// Did the user do this with her, and not with the desktop?
    fn is_input(&self) -> bool {
        use Event::{Down, Key, Move, Scroll, Unfinished, Up};
        matches!(self, Down { .. } | Move { .. } | Up { .. } | Key(_) | Scroll { .. })
            || matches!(self, Unfinished)
    }
}

/// One picture, premultiplied, 4 bytes a pixel in B, G, R, A order, in device pixels.
#[derive(Debug, PartialEq)]
pub struct Sprite {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A box in device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Area {
    fn intersect(self, other: Area) -> Option<Area> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let w = (self.x + self.w).min(other.x + other.w) - x;
        let h = (self.y + self.h).min(other.y + other.h) - y;
        (w > 0 && h > 0).then_some(Area { x, y, w, h })
    }
}

impl Sprite {
    /// Rectangles that cover her outline, in bands `band` pixels high. Pixels count from
    /// `alpha` up.
    fn outline(&self, band: u32, alpha: u8) -> Vec<Area> {
        let mut boxes: Vec<Area> = Vec::new();
        let row_bytes = self.width as usize * 4;
        let mut filled = vec![false; self.width as usize];
        for top in (0..self.height).step_by(band as usize) {
            let height = band.min(self.height - top);
            filled.fill(false);
            let rows = &self.pixels[top as usize * row_bytes..][..height as usize * row_bytes];
            for row in rows.chunks_exact(row_bytes) {
                for (mark, pixel) in filled.iter_mut().zip(row.as_chunks::<4>().0) {
                    *mark |= pixel[3] >= alpha;
                }
            }
            let mut x = 0;
            for run in filled.chunk_by(|a, b| a == b) {
                let w = run.len() as i32;
                if run[0] {
                    let (y, h) = (top as i32, height as i32);
                    // Grow the box above if this run just continues it.
                    let above =
                        boxes.iter_mut().rev().find(|b| b.x == x && b.w == w && b.y + b.h == y);
                    match above {
                        Some(above) => above.h += h,
                        None => boxes.push(Area { x, y, w, h }),
                    }
                }
                x += w;
            }
        }
        boxes
    }
}

pub trait Desktop {
    /// Show `sprite` with its top left corner at (x, y). Clicks count only where it is visible.
    fn show(&mut self, sprite: &Rc<Sprite>, x: f64, y: f64) -> Result<()>;
    fn hide(&mut self) -> Result<()>;
    /// Wait for events, at most `timeout`. While a button is held, moves outside her count too.
    /// Returns early, with no events, when a signal arrives.
    fn wait(&mut self, timeout: Duration) -> Result<Vec<Event>>;
    /// Change how long the user has to be idle before `Away`.
    fn nap_after(&mut self, limit: Duration);
    /// Take the keyboard, or give it back. She takes it only while her chat is open. `true` once
    /// more takes it again after `Unfocused`, as a click on her does by itself.
    fn type_here(&mut self, on: bool) -> Result<()>;
    /// Text that an input method such as fcitx is still composing, and where the caret is in it.
    fn unfinished(&self) -> (&str, usize) {
        ("", 0)
    }
    /// Where the caret is, left, top and height, so that an input method can show its list there.
    fn caret_at(&mut self, _place: (f64, f64, f64)) {}
}

/// What the user asked for with --backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Auto,
    Wayland,
    X11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Wayland,
    X11,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Backend::Wayland => "wayland",
            Backend::X11 => "x11",
        }
    }
}

/// What a Wayland connection has for us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaylandAnswer {
    NoServer,
    NoLayerShell,
    LayerShell,
}

/// `x11` is only asked when its answer matters: asking may start an X server.
fn choose(
    request: Request,
    wayland: impl FnOnce() -> WaylandAnswer,
    x11: impl FnOnce() -> bool,
) -> Result<Backend> {
    let wayland = if request == Request::X11 { WaylandAnswer::NoServer } else { wayland() };
    let missing = match wayland {
        WaylandAnswer::LayerShell => return Ok(Backend::Wayland),
        WaylandAnswer::NoLayerShell => "the Wayland compositor does not offer zwlr_layer_shell_v1",
        WaylandAnswer::NoServer => "no Wayland compositor answers at WAYLAND_DISPLAY",
    };
    if request == Request::Wayland {
        bail!("cannot use Wayland: {missing}");
    }
    if x11() {
        return Ok(Backend::X11);
    }
    let missing_x11 = "no X11 server answers at DISPLAY";
    if request == Request::X11 {
        bail!("cannot use X11: {missing_x11}");
    }
    bail!(
        "nowhere to draw: {missing}, and {missing_x11}. \
         Either one is enough; on Wayland without layer-shell, XWayland is needed"
    );
}

/// Opens the best backend there is.
pub fn open(request: Request, watch: Watch) -> Result<(Backend, Box<dyn Desktop>)> {
    let mut display = None;
    let mut server = None;
    let backend = choose(
        request,
        || match wayland::Display::connect() {
            Ok(found) if found.has_layer_shell() => {
                display = Some(found);
                WaylandAnswer::LayerShell
            }
            Ok(_) => WaylandAnswer::NoLayerShell,
            Err(_) => WaylandAnswer::NoServer,
        },
        || {
            server = x11::connect().ok();
            server.is_some()
        },
    )?;
    let desktop: Box<dyn Desktop> = match backend {
        Backend::Wayland => {
            let display = display.context("no Wayland connection")?;
            Box::new(wayland::Wayland::new(display, watch).context("Wayland")?)
        }
        Backend::X11 => {
            let server = server.context("no X11 connection")?;
            Box::new(x11::X11::new(server, watch).context("X11")?)
        }
    };
    Ok((backend, desktop))
}

/// What every backend waits for besides its own connection: signals, and the user leaving.
pub struct Watch {
    signals: UnixStream,
    idle: Idle,
    /// Text on its way from another program's clipboard.
    paste: Option<Paste>,
}

/// Most bytes she takes from the clipboard, and how long the other program may take.
const MAX_PASTE: usize = 64 << 10;
const PASTE_WAIT: Duration = Duration::from_secs(2);

struct Paste {
    pipe: File,
    bytes: Vec<u8>,
    until: Instant,
}

impl Paste {
    /// Reads what is there. `true` once that is all, or has to be.
    fn read(&mut self) -> bool {
        let mut part = [0; 4096];
        loop {
            match self.pipe.read(&mut part) {
                Ok(0) => return true,
                Ok(count) => self.bytes.extend_from_slice(&part[..count]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    return Instant::now() >= self.until;
                }
                Err(_) => return true,
            }
            if self.bytes.len() >= MAX_PASTE {
                return true;
            }
        }
    }
}

#[derive(Default)]
struct Woken {
    display: bool,
    signal: bool,
}

impl Watch {
    /// `signals` becomes readable when a signal arrives.
    pub fn new(signals: UnixStream, idle: Idle) -> Result<Watch> {
        signals.set_nonblocking(true)?;
        Ok(Watch { signals, idle, paste: None })
    }

    /// Types what comes out of `pipe`, once it is all there.
    fn paste(&mut self, pipe: File) -> Result<()> {
        rustix::fs::fcntl_setfl(&pipe, rustix::fs::OFlags::NONBLOCK)?;
        self.paste = Some(Paste { pipe, bytes: Vec::new(), until: Instant::now() + PASTE_WAIT });
        Ok(())
    }

    /// She is no longer typed to.
    fn forget_paste(&mut self) {
        self.paste = None;
    }

    /// Sleeps until the display connection has data, a signal arrives, the user leaves or comes
    /// back, or it is `deadline`.
    fn sleep(
        &mut self,
        display: BorrowedFd,
        deadline: Instant,
        events: &mut Vec<Event>,
    ) -> Result<Woken> {
        let until = self.idle.due().map_or(deadline, |due| due.min(deadline));
        let until = self.paste.as_ref().map_or(until, |paste| paste.until.min(until));
        let time = until.saturating_duration_since(Instant::now());
        let time = Timespec { tv_sec: time.as_secs() as i64, tv_nsec: time.subsec_nanos().into() };
        let mut fds = vec![
            PollFd::from_borrowed_fd(display, PollFlags::IN),
            PollFd::from_borrowed_fd(self.signals.as_fd(), PollFlags::IN),
        ];
        fds.extend(self.idle.fd().map(|fd| PollFd::from_borrowed_fd(fd, PollFlags::IN)));
        let paste = self.paste.as_ref().map(|paste| paste.pipe.as_fd());
        fds.extend(paste.map(|pipe| PollFd::from_borrowed_fd(pipe, PollFlags::IN)));
        match poll(&mut fds, Some(&time)) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => return Ok(Woken::default()),
            Err(error) => return Err(error).context("poll"),
        }
        let ready: Vec<bool> = fds.iter().map(|fd| !fd.revents().is_empty()).collect();
        drop(fds);
        if ready[1] {
            while matches!((&self.signals).read(&mut [0; 64]), Ok(count) if count > 0) {}
        }
        let idle = self.idle.fd().is_some() && ready[2];
        events.extend(self.idle.update(idle));
        if let Some(paste) = self.paste.take_if(Paste::read) {
            events.extend(keys::pasted(&paste.bytes).into_iter().map(Event::Key));
        }
        Ok(Woken { display: ready[0], signal: ready[1] })
    }

    /// She was clicked or dragged, so the user is here.
    fn touched(&mut self, events: &mut Vec<Event>) {
        events.extend(self.idle.touched());
    }

    fn nap_after(&mut self, limit: Duration) {
        self.idle.nap_after(limit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pastes_what_comes_out_of_a_pipe() {
        let (signals, _signals) = UnixStream::pair().unwrap();
        let (display, _display) = UnixStream::pair().unwrap();
        let mut watch = Watch::new(signals, Idle::new(Duration::from_secs(600))).unwrap();
        let (pipe, mut writer) = std::io::pipe().unwrap();
        watch.paste(std::os::fd::OwnedFd::from(pipe).into()).unwrap();
        let mut events = Vec::new();
        let mut sleep = |events: &mut Vec<Event>, ms| {
            let until = Instant::now() + Duration::from_millis(ms);
            watch.sleep(display.as_fd(), until, events).unwrap();
        };
        std::io::Write::write_all(&mut writer, "né".as_bytes()).unwrap();
        sleep(&mut events, 1000);
        sleep(&mut events, 1);
        assert_eq!(events, [], "more may come");
        std::io::Write::write_all(&mut writer, b"\nx").unwrap();
        drop(writer);
        sleep(&mut events, 1000);
        let typed = [Key::Char('n'), Key::Char('é'), Key::NewLine, Key::Char('x')];
        assert_eq!(events, typed.map(Event::Key));
    }

    fn never() -> bool {
        panic!("X11 must not be asked")
    }

    #[test]
    fn layer_shell_wins_without_waking_x11() {
        let found = choose(Request::Auto, || WaylandAnswer::LayerShell, never);
        assert_eq!(found.unwrap(), Backend::Wayland);
    }

    #[test]
    fn x11_stands_in() {
        for answer in [WaylandAnswer::NoLayerShell, WaylandAnswer::NoServer] {
            assert_eq!(choose(Request::Auto, || answer, || true).unwrap(), Backend::X11);
        }
    }

    #[test]
    fn says_what_is_missing() {
        let error = |request, answer| choose(request, || answer, || false).unwrap_err().to_string();
        let text = error(Request::Auto, WaylandAnswer::NoLayerShell);
        assert!(text.contains("zwlr_layer_shell_v1") && text.contains("DISPLAY"), "{text}");
        assert!(error(Request::Auto, WaylandAnswer::NoServer).contains("WAYLAND_DISPLAY"));
        let text = error(Request::X11, WaylandAnswer::LayerShell);
        assert!(text.contains("X11") && !text.contains("Wayland"), "{text}");
    }

    #[test]
    fn a_request_is_kept() {
        let wayland = || panic!("Wayland must not be asked");
        assert_eq!(choose(Request::X11, wayland, || true).unwrap(), Backend::X11);
        assert!(choose(Request::Wayland, || WaylandAnswer::NoLayerShell, never).is_err());
        assert!(choose(Request::Wayland, || WaylandAnswer::LayerShell, never).is_ok());
    }

    #[test]
    fn outline_covers_exactly_the_visible_pixels() {
        let shape = ["..##..", "..##..", "######", "#....#"];
        let pixels = shape
            .iter()
            .flat_map(|row| row.bytes())
            .flat_map(|c| [0, 0, 0, if c == b'#' { 255 } else { 0 }])
            .collect();
        let sprite = Sprite { width: 6, height: 4, pixels };
        let area = |x, y, w, h| Area { x, y, w, h };
        assert_eq!(
            sprite.outline(1, 128),
            [area(2, 0, 2, 2), area(0, 2, 6, 1), area(0, 3, 1, 1), area(5, 3, 1, 1)]
        );
        assert_eq!(sprite.outline(2, 128), [area(2, 0, 2, 2), area(0, 2, 6, 2)]);
    }
}
