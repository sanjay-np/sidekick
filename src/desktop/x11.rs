//! Drawing on X11, and through XWayland where Wayland has no layer-shell: a small window without
//! decorations that moves with her and stays on top.

use std::os::fd::AsFd;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _, SK, SO};
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClipOrdering, Colormap, ColormapAlloc,
    ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, FocusInEvent,
    Gcontext, GrabMode, Gravity, ImageFormat, ImageOrder, InputFocus, KeyPressEvent, NotifyDetail,
    NotifyMode, PropMode, Rectangle, StackMode, Timestamp, VisualClass, Visualid, Window,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

use super::keymap::{self, Keymap};
use super::keys::{Compose, meaning, pasted};
use super::{Area, Button, Desktop, Event, Key, MAX_PASTE, Sprite, WHEEL_STEP, Watch};

/// Alpha from which a pixel can be clicked, and from which it is drawn at all when nothing
/// blends windows.
const CLICKABLE: u8 = 32;
const SOLID: u8 = 128;
const HAND: u16 = 60;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _GTK_FRAME_EXTENTS,
        _NET_ACTIVE_WINDOW,
        _NET_CLIENT_LIST,
        _NET_CLIENT_LIST_STACKING,
        _NET_CURRENT_DESKTOP,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_STICKY,
        _NET_WM_STRUT,
        _NET_WM_STRUT_PARTIAL,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _MOTIF_WM_HINTS,
        _NET_WORKAREA,
        CLIPBOARD,
        SIDEKICK_PASTE,
        UTF8_STRING,
    }
}

pub struct Server {
    conn: RustConnection,
    screen: usize,
}

pub fn connect() -> Result<Server> {
    let (conn, screen) = x11rb::connect(None)?;
    Ok(Server { conn, screen })
}

pub struct X11 {
    conn: RustConnection,
    root: Window,
    screen_size: (i32, i32),
    atoms: Atoms,
    /// Owned by the compositing manager, if one runs.
    compositor: Atom,
    window: Window,
    gc: Gcontext,
    swap_bytes: bool,
    /// What her windows are made with.
    visual: Visualid,
    colormap: Colormap,
    /// This server only passes on what a Wayland compositor gives it.
    xwayland: bool,
    watch: Watch,

    monitor: Area,
    /// The part of the monitor she may use, in device pixels.
    area: Area,
    scale: f64,
    /// Windows are blended, so transparency works.
    blended: bool,
    /// The active window, watched for turning fullscreen, and whether it is.
    active: Window,
    fullscreen: bool,

    /// The picture to show and where, in device pixels.
    wanted: Option<(Rc<Sprite>, i32, i32)>,
    place: Area,
    mapped: bool,
    /// The picture in the window.
    painted: Option<Rc<Sprite>>,
    pressed: Vec<Button>,
    pointer_at: (f64, f64),
    raise: Raise,
    news: News,
    /// While she is typed to.
    keyboard: Option<Keyboard>,
    events: Vec<Event>,
}

struct Keyboard {
    /// The window that gets the focus: hers, or one made for it.
    window: Window,
    map: Keymap,
    /// The layout changed: read it again before the next key.
    stale: bool,
    compose: Compose,
    focused: bool,
    /// She had no window to focus yet.
    wanted: bool,
    /// Who had the focus before her.
    before: (Window, InputFocus),
    /// Keys that were down when she got the focus, a bit each. They were meant for someone else.
    held: [u8; 31],
    /// The next KeymapNotify tells them.
    held_unknown: bool,
}

/// What has to be looked at again.
#[derive(Default)]
struct News {
    area: bool,
    active: bool,
    compositor: bool,
}

/// Decides when to go back on top. Two windows that both insist would otherwise fight for ever,
/// so each raise soon after the last one doubles the wait.
#[derive(Debug, Default)]
struct Raise {
    needed: bool,
    last: Option<Instant>,
    gap: Duration,
}

impl Raise {
    const SHORT: Duration = Duration::from_millis(200);
    const LONG: Duration = Duration::from_secs(60);

    fn due(&self) -> Option<Instant> {
        self.needed.then(|| self.last.map_or_else(Instant::now, |last| last + self.gap))
    }

    fn take(&mut self, now: Instant) -> bool {
        let since = self.last.map(|last| now.saturating_duration_since(last));
        if !self.needed || since.is_some_and(|since| since < self.gap) {
            return false;
        }
        let soon = since.is_some_and(|since| since < self.gap * 2 + Duration::from_secs(1));
        self.gap = if soon { (self.gap * 2).min(Self::LONG) } else { Self::SHORT };
        self.needed = false;
        self.last = Some(now);
        true
    }
}

impl X11 {
    pub fn new(server: Server, watch: Watch) -> Result<X11> {
        let Server { conn, screen: number } = server;
        for (name, present) in [
            ("SHAPE", conn.extension_information(shape::X11_EXTENSION_NAME)?),
            ("RANDR", conn.extension_information(randr::X11_EXTENSION_NAME)?),
            ("XFIXES", conn.extension_information(x11rb::protocol::xfixes::X11_EXTENSION_NAME)?),
        ] {
            present.with_context(|| format!("the X server lacks the {name} extension"))?;
        }
        conn.xfixes_query_version(5, 0)?.reply()?;
        conn.randr_query_version(1, 5)?.reply()?;
        let atoms = Atoms::new(&conn)?.reply()?;
        let compositor =
            conn.intern_atom(false, format!("_NET_WM_CM_S{number}").as_bytes())?.reply()?.atom;

        let setup = conn.setup();
        let screen = &setup.roots[number];
        let root = screen.root;
        let screen_size = (screen.width_in_pixels.into(), screen.height_in_pixels.into());
        let swap_bytes = setup.image_byte_order != ImageOrder::LSB_FIRST;
        let visual = find_visual(screen).context("the X server has no 32-bit visual")?;

        let xwayland = conn.query_extension(b"XWAYLAND")?.reply()?.present;
        let colormap = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual)?;
        let window = conn.generate_id()?;
        let attributes = CreateWindowAux::new()
            .override_redirect(1)
            .border_pixel(0)
            .background_pixel(0)
            .bit_gravity(Gravity::NORTH_WEST)
            .colormap(colormap)
            .event_mask(pointer_events());
        conn.create_window(
            32,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &attributes,
        )?
        .check()
        .context("cannot create a window")?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, window, &CreateGCAux::new())?;

        let root_events = EventMask::PROPERTY_CHANGE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::SUBSTRUCTURE_NOTIFY;
        conn.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(root_events),
        )?;
        conn.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE)?;
        let owner_events = SelectionEventMask::SET_SELECTION_OWNER
            | SelectionEventMask::SELECTION_WINDOW_DESTROY
            | SelectionEventMask::SELECTION_CLIENT_CLOSE;
        conn.xfixes_select_selection_input(root, compositor, owner_events)?;

        let nothing = Area { x: 0, y: 0, w: 1, h: 1 };
        let mut x11 = X11 {
            root,
            screen_size,
            atoms,
            compositor,
            window,
            gc,
            swap_bytes,
            visual,
            colormap,
            xwayland,
            watch,
            monitor: nothing,
            area: nothing,
            scale: 1.0,
            blended: false,
            active: NONE,
            fullscreen: false,
            wanted: None,
            place: nothing,
            mapped: false,
            painted: None,
            pressed: Vec::new(),
            pointer_at: (0.0, 0.0),
            raise: Raise::default(),
            news: News { area: true, active: true, compositor: true },
            keyboard: None,
            events: Vec::new(),
            conn,
        };
        x11.describe_window(window)?;
        x11.give_cursor()?;
        x11.catch_up()?;
        Ok(x11)
    }

    /// Tells window managers and compositors what this window is.
    fn describe_window(&self, window: Window) -> Result<()> {
        let (conn, atoms) = (&self.conn, &self.atoms);
        let set = PropMode::REPLACE;
        conn.change_property8(
            set,
            window,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"sidekick\0Sidekick\0",
        )?;
        conn.change_property8(set, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"Sidekick")?;
        conn.change_property8(set, window, atoms._NET_WM_NAME, atoms.UTF8_STRING, b"Sidekick")?;
        conn.change_property32(
            set,
            window,
            atoms._NET_WM_PID,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )?;
        let kind = [atoms._NET_WM_WINDOW_TYPE_UTILITY];
        conn.change_property32(set, window, atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &kind)?;
        let state = [
            atoms._NET_WM_STATE_ABOVE,
            atoms._NET_WM_STATE_STICKY,
            atoms._NET_WM_STATE_SKIP_TASKBAR,
            atoms._NET_WM_STATE_SKIP_PAGER,
        ];
        conn.change_property32(set, window, atoms._NET_WM_STATE, AtomEnum::ATOM, &state)?;

        // "This window brings its own frame and shadow, of no size": the common way to ask any
        // compositor not to draw a shadow around the window's rectangle.
        let extents = [0; 4];
        conn.change_property32(
            set,
            window,
            atoms._GTK_FRAME_EXTENTS,
            AtomEnum::CARDINAL,
            &extents,
        )?;
        Ok(())
    }

    /// A hand over her, if the server has the classic cursor font.
    fn give_cursor(&self) -> Result<()> {
        let conn = &self.conn;
        let (font, cursor) = (conn.generate_id()?, conn.generate_id()?);
        let made = conn.open_font(font, b"cursor")?.check().is_ok()
            && conn
                .create_glyph_cursor(cursor, font, font, HAND, HAND + 1, 0, 0, 0, !0, !0, !0)?
                .check()
                .is_ok();
        if made {
            conn.change_window_attributes(
                self.window,
                &ChangeWindowAttributesAux::new().cursor(cursor),
            )?;
        }
        Ok(())
    }

    fn numbers(&self, window: Window, name: Atom, kind: AtomEnum) -> Option<Vec<u32>> {
        let cookie = self.conn.get_property(false, window, name, kind, 0, 4096).ok()?;
        // The window may be gone by now; then it has no properties.
        Some(cookie.reply().ok()?.value32()?.collect())
    }

    /// Looks again at whatever the news say has changed, and brings the window up to date.
    fn catch_up(&mut self) -> Result<()> {
        let news = std::mem::take(&mut self.news);
        if news.compositor {
            let blended = self.conn.get_selection_owner(self.compositor)?.reply()?.owner != NONE;
            if blended != self.blended {
                self.blended = blended;
                self.painted = None;
            }
        }
        if news.area {
            self.measure()?;
        }
        if news.active || news.area {
            self.look_at_active()?;
        }
        self.update()?;
        if self.mapped && self.raise.take(Instant::now()) {
            let above = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
            self.conn.configure_window(self.window, &above)?;
        }
        Ok(())
    }

    fn measure(&mut self) -> Result<()> {
        let (w, h) = self.screen_size;
        let whole = Area { x: 0, y: 0, w, h };
        let monitors = self.conn.randr_get_monitors(self.root, true)?.reply()?.monitors;
        let chosen = monitors.iter().find(|monitor| monitor.primary).or(monitors.first());
        // Some servers report monitors larger than the screen.
        self.monitor = chosen
            .and_then(|monitor| {
                let (x, y) = (monitor.x.into(), monitor.y.into());
                Area { x, y, w: monitor.width.into(), h: monitor.height.into() }.intersect(whole)
            })
            .unwrap_or(whole);
        let desktop = self
            .numbers(self.root, self.atoms._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL)
            .and_then(|list| list.first().copied())
            .unwrap_or(0) as usize;
        let work_area = self
            .numbers(self.root, self.atoms._NET_WORKAREA, AtomEnum::CARDINAL)
            .and_then(|list| {
                let [x, y, w, h] = *list.get(desktop * 4..)?.first_chunk()?;
                Some(Area { x: x as i32, y: y as i32, w: w as i32, h: h as i32 })
            });
        let area =
            usable(self.screen_size, self.monitor, monitors.len(), work_area, &self.struts());

        let dpi = x11rb::resource_manager::new_from_default(&self.conn)
            .ok()
            .and_then(|database| database.get_value::<f64>("Xft.dpi", "").ok().flatten());
        let scale = dpi.map_or(1.0, |dpi| (dpi / 96.0).clamp(1.0, 4.0));
        if area != self.area || scale != self.scale {
            (self.area, self.scale) = (area, scale);
            let (width, height) = (f64::from(area.w) / scale, f64::from(area.h) / scale);
            self.events.push(Event::Area { width, height, scale });
        }
        Ok(())
    }

    /// The edges that panels keep for themselves, as _NET_WM_STRUT_PARTIAL lists them.
    fn struts(&self) -> Vec<[u32; 12]> {
        let clients = self
            .numbers(self.root, self.atoms._NET_CLIENT_LIST, AtomEnum::WINDOW)
            .unwrap_or_default();
        let strut = |window| {
            let partial =
                self.numbers(window, self.atoms._NET_WM_STRUT_PARTIAL, AtomEnum::CARDINAL);
            if let Some(strut) = partial.and_then(|list| list.first_chunk().copied()) {
                return Some(strut);
            }
            let short = self.numbers(window, self.atoms._NET_WM_STRUT, AtomEnum::CARDINAL)?;
            let [left, right, top, bottom] = *short.first_chunk()?;
            let far = u32::from(u16::MAX);
            Some([left, right, top, bottom, 0, far, 0, far, 0, far, 0, far])
        };
        clients.into_iter().filter_map(strut).collect()
    }

    /// Is the active window fullscreen on her monitor?
    fn look_at_active(&mut self) -> Result<()> {
        let active = self
            .numbers(self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW)
            .and_then(|list| list.first().copied())
            .unwrap_or(NONE);
        if active != self.active {
            let listen = |mask| ChangeWindowAttributesAux::new().event_mask(mask);
            if self.active != NONE && !self.is_hers(self.active) {
                self.conn.change_window_attributes(self.active, &listen(EventMask::NO_EVENT))?;
            }
            if active != NONE && !self.is_hers(active) {
                let mask = EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY;
                self.conn.change_window_attributes(active, &listen(mask))?;
            }
            self.active = active;
        }
        self.fullscreen = active != NONE
            && self
                .numbers(active, self.atoms._NET_WM_STATE, AtomEnum::ATOM)
                .is_some_and(|state| state.contains(&self.atoms._NET_WM_STATE_FULLSCREEN))
            && self.outer(active).is_some_and(|area| area.intersect(self.monitor).is_some());
        Ok(())
    }

    fn outer(&self, window: Window) -> Option<Area> {
        let size = self.conn.get_geometry(window).ok()?.reply().ok()?;
        let at = self.conn.translate_coordinates(window, self.root, 0, 0).ok()?.reply().ok()?;
        Some(Area {
            x: at.dst_x.into(),
            y: at.dst_y.into(),
            w: size.width.into(),
            h: size.height.into(),
        })
    }

    /// Makes the window match what is wanted.
    fn update(&mut self) -> Result<()> {
        let Some((sprite, x, y)) = self.wanted.clone().filter(|_| !self.fullscreen) else {
            if self.mapped {
                // Not to the root window, where keys do nothing.
                self.give_focus_back()?;
                self.conn.unmap_window(self.window)?;
                self.mapped = false;
                self.painted = None;
                self.release_all();
            }
            return Ok(());
        };
        // The window only ever grows: resizing it for every clip would flicker.
        let place = Area {
            x,
            y,
            w: self.place.w.max(sprite.width as i32),
            h: self.place.h.max(sprite.height as i32),
        };
        if place != self.place {
            let mut change = ConfigureWindowAux::new().x(place.x).y(place.y);
            if (place.w, place.h) != (self.place.w, self.place.h) {
                change = change.width(place.w as u32).height(place.h as u32);
                self.painted = None;
            }
            self.conn.configure_window(self.window, &change)?;
            self.place = place;
        }
        let same = self.painted.as_ref().is_some_and(|painted| Rc::ptr_eq(painted, &sprite));
        if !same {
            self.shape(&sprite)?;
        }
        if !self.mapped {
            let above = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
            self.conn.configure_window(self.window, &above)?;
            self.conn.map_window(self.window)?;
            self.mapped = true;
            if self.keyboard.as_ref().is_some_and(|keyboard| keyboard.wanted) {
                self.take_focus(CURRENT_TIME)?;
            }
        }
        if !same {
            self.paint(&sprite)?;
            self.painted = Some(sprite);
        }
        Ok(())
    }

    fn shape(&self, sprite: &Sprite) -> Result<()> {
        let boxes = |list: Vec<Area>| -> Vec<Rectangle> {
            let part = |a: Area| Rectangle {
                x: a.x as i16,
                y: a.y as i16,
                width: a.w as u16,
                height: a.h as u16,
            };
            list.into_iter().map(part).collect()
        };
        let any = ClipOrdering::UNSORTED;
        let clicks = boxes(sprite.outline(4, CLICKABLE));
        self.conn.shape_rectangles(SO::SET, SK::INPUT, any, self.window, 0, 0, &clicks)?;
        if self.blended {
            self.conn.shape_mask(SO::SET, SK::BOUNDING, self.window, 0, 0, NONE)?;
        } else {
            let outline = boxes(sprite.outline(1, SOLID));
            self.conn.shape_rectangles(SO::SET, SK::BOUNDING, any, self.window, 0, 0, &outline)?;
        }
        Ok(())
    }

    fn paint(&self, sprite: &Sprite) -> Result<()> {
        let row = self.place.w as usize * 4;
        let mut pixels = vec![0; row * self.place.h as usize];
        let rows = sprite.pixels.chunks_exact(sprite.width as usize * 4);
        for (to, from) in pixels.chunks_exact_mut(row).zip(rows) {
            to[..from.len()].copy_from_slice(from);
        }
        for pixel in pixels.as_chunks_mut::<4>().0 {
            if !self.blended {
                // Nothing blends her edge with what is behind: show its own colour, not a
                // darkened one.
                let alpha = u32::from(pixel[3]).max(1);
                for channel in &mut pixel[..3] {
                    *channel = (u32::from(*channel) * 255 / alpha).min(255) as u8;
                }
                pixel[3] = 255;
            }
            if self.swap_bytes {
                pixel.reverse();
            }
        }
        // Large pictures go in slices that fit into a request.
        let rows = ((self.conn.maximum_request_bytes() - 64) / row).max(1);
        for (index, slice) in pixels.chunks(rows * row).enumerate() {
            self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                self.window,
                self.gc,
                self.place.w as u16,
                (slice.len() / row) as u16,
                0,
                (index * rows) as i16,
                0,
                32,
                slice,
            )?;
        }
        Ok(())
    }

    fn release_all(&mut self) {
        let (x, y) = self.pointer_at;
        self.events.extend(self.pressed.drain(..).map(|button| Event::Up { button, x, y }));
    }

    /// Root coordinates to hers.
    fn point(&mut self, x: i16, y: i16) -> (f64, f64) {
        let logical = |at: i16, start: i32| f64::from(i32::from(at) - start) / self.scale;
        self.pointer_at = (logical(x, self.area.x), logical(y, self.area.y));
        self.pointer_at
    }

    fn is_hers(&self, window: Window) -> bool {
        window == self.window
            || self.keyboard.as_ref().is_some_and(|keyboard| keyboard.window == window)
    }

    fn take_focus(&mut self, time: Timestamp) -> Result<()> {
        let Some(keyboard) = &mut self.keyboard else { return Ok(()) };
        keyboard.wanted = !self.mapped;
        if !self.mapped || keyboard.focused {
            return Ok(());
        }
        if self.xwayland {
            return self.ask_for_focus();
        }
        let now = self.conn.get_input_focus()?.reply()?;
        if now.focus != self.window {
            keyboard.before = (now.focus, now.revert_to);
            self.conn.set_input_focus(InputFocus::POINTER_ROOT, self.window, time)?;
        }
        Ok(())
    }

    /// Under a Wayland compositor the X focus alone brings no keys, and a window that stays out of
    /// the window manager's hands, as hers does, is never given the keyboard. So an invisible
    /// ordinary window asks for it: new ones get it.
    fn ask_for_focus(&mut self) -> Result<()> {
        self.drop_helper()?;
        let (conn, atoms) = (&self.conn, &self.atoms);
        let window = conn.generate_id()?;
        let look = CreateWindowAux::new()
            .border_pixel(0)
            .background_pixel(0)
            .colormap(self.colormap)
            .event_mask(key_events());
        let (x, y) = (self.area.x as i16, (self.area.y + self.area.h - 1) as i16);
        let kind = WindowClass::INPUT_OUTPUT;
        conn.create_window(32, window, self.root, x, y, 1, 1, 0, kind, self.visual, &look)?;
        self.describe_window(window)?;
        // Mutter gives new utility windows no focus.
        let dialog = [atoms._NET_WM_WINDOW_TYPE_DIALOG];
        let name = atoms._NET_WM_WINDOW_TYPE;
        conn.change_property32(PropMode::REPLACE, window, name, AtomEnum::ATOM, &dialog)?;
        // "Decorations: none".
        let bare = [2, 0, 0, 0, 0];
        let hints = atoms._MOTIF_WM_HINTS;
        conn.change_property32(PropMode::REPLACE, window, hints, hints, &bare)?;
        conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, window, 0, 0, &[])?;
        conn.map_window(window)?;
        if let Some(keyboard) = &mut self.keyboard {
            keyboard.window = window;
        }
        Ok(())
    }

    /// The compositor gives the keyboard to the last window again when the helper vanishes.
    fn drop_helper(&mut self) -> Result<()> {
        if let Some(keyboard) = &mut self.keyboard
            && keyboard.window != self.window
        {
            self.conn.destroy_window(keyboard.window)?;
            keyboard.window = self.window;
        }
        Ok(())
    }

    fn give_focus_back(&mut self) -> Result<()> {
        let Some(keyboard) = &mut self.keyboard else { return Ok(()) };
        if std::mem::take(&mut keyboard.focused) {
            self.events.push(Event::Unfocused);
        }
        if self.xwayland {
            return self.drop_helper();
        }
        // Only if she still has it: the user may have gone elsewhere.
        if self.conn.get_input_focus()?.reply()?.focus != self.window {
            return Ok(());
        }
        let (window, revert_to) = keyboard.before;
        // The window may be gone by now, or out of sight.
        for (window, revert_to) in [
            (window, revert_to),
            (self.active, InputFocus::PARENT),
            (InputFocus::POINTER_ROOT.into(), InputFocus::POINTER_ROOT),
        ] {
            if self.conn.set_input_focus(revert_to, window, CURRENT_TIME)?.check().is_ok() {
                break;
            }
        }
        Ok(())
    }

    fn open_keyboard(&mut self) -> Result<()> {
        keymap::prepare(&self.conn)?;
        self.keyboard = Some(Keyboard {
            window: self.window,
            map: Keymap::read(&self.conn)?,
            stale: false,
            compose: Compose::open(),
            focused: false,
            wanted: false,
            before: (InputFocus::POINTER_ROOT.into(), InputFocus::POINTER_ROOT),
            held: [0; 31],
            held_unknown: false,
        });
        if !self.xwayland {
            // Not before: with the focus on nobody, keys go to the window under the pointer.
            self.listen(pointer_events() | key_events())?;
        }
        Ok(())
    }

    fn listen(&self, events: EventMask) -> Result<()> {
        let change = ChangeWindowAttributesAux::new().event_mask(events);
        self.conn.change_window_attributes(self.window, &change)?;
        Ok(())
    }

    fn press_key(&mut self, press: &KeyPressEvent) -> Result<()> {
        let Some(keyboard) = self.keyboard.as_mut().filter(|keyboard| keyboard.focused) else {
            return Ok(());
        };
        let (code, state) = (press.detail, press.state);
        if key_bit(code).is_some_and(|(byte, bit)| keyboard.held[byte] & bit != 0) {
            return Ok(());
        }
        if std::mem::take(&mut keyboard.stale) {
            match Keymap::read(&self.conn) {
                Ok(map) => keyboard.map = map,
                Err(error) => eprintln!("sidekick: keeping the old keyboard layout: {error:#}"),
            }
        }
        let sym = keyboard.map.sym(code, state);
        if sym.is_modifier_key() {
            return Ok(());
        }
        let text = keyboard.compose.feed(sym);
        // The server's numbers start 8 above the kernel's.
        let keys =
            meaning(sym, text.as_deref(), u32::from(code).saturating_sub(8), keymap::mods(state));
        if keys == [Key::Paste] {
            let (conn, atoms) = (&self.conn, &self.atoms);
            // The answer is a SelectionNotify.
            conn.convert_selection(
                self.window,
                atoms.CLIPBOARD,
                atoms.UTF8_STRING,
                atoms.SIDEKICK_PASTE,
                press.time,
            )?;
            return Ok(());
        }
        self.events.extend(keys.into_iter().map(Event::Key));
        Ok(())
    }

    /// The text of the clipboard has come. Very long ones come in parts: those are left alone.
    fn take_paste(&mut self) -> Result<()> {
        let (property, kind) = (self.atoms.SIDEKICK_PASTE, self.atoms.UTF8_STRING);
        let most = MAX_PASTE as u32 / 4;
        let text = self.conn.get_property(true, self.window, property, kind, 0, most)?.reply()?;
        // One of another kind, or with something left, stays until it is deleted.
        self.conn.delete_property(self.window, property)?;
        if text.type_ == kind && self.keyboard.is_some() {
            self.events.extend(pasted(&text.value).into_iter().map(Event::Key));
        }
        Ok(())
    }

    fn focus_changed(&mut self, focused: bool, change: &FocusInEvent) {
        let Some(keyboard) = &mut self.keyboard else { return };
        if change.event != keyboard.window
            || !focus_moved(change.mode, change.detail)
            || keyboard.focused == focused
        {
            return;
        }
        keyboard.focused = focused;
        keyboard.compose.reset();
        keyboard.held = [0; 31];
        keyboard.held_unknown = focused;
        if !focused {
            self.events.push(Event::Unfocused);
        }
    }

    fn take_event(&mut self, event: XEvent) -> Result<()> {
        match event {
            XEvent::ButtonPress(press) if matches!(press.detail, 4 | 5) => {
                let by = if press.detail == 4 { -WHEEL_STEP } else { WHEEL_STEP };
                self.events.push(Event::Scroll { by });
            }
            XEvent::KeyPress(press) => self.press_key(&press)?,
            XEvent::SelectionNotify(answer)
                if answer.requestor == self.window && answer.property != NONE =>
            {
                self.take_paste()?;
            }
            XEvent::KeyRelease(release) => {
                if let Some(keyboard) = &mut self.keyboard
                    && let Some((byte, bit)) = key_bit(release.detail)
                {
                    keyboard.held[byte] &= !bit;
                }
            }
            XEvent::FocusIn(change) => self.focus_changed(true, &change),
            XEvent::FocusOut(change) => self.focus_changed(false, &change),
            // Comes right after FocusIn, but also when the pointer enters.
            XEvent::KeymapNotify(down) => {
                if let Some(keyboard) = &mut self.keyboard
                    && std::mem::take(&mut keyboard.held_unknown)
                {
                    keyboard.held = down.keys;
                }
            }
            XEvent::XkbMapNotify(_) | XEvent::XkbNewKeyboardNotify(_) => {
                if let Some(keyboard) = &mut self.keyboard {
                    keyboard.stale = true;
                }
            }
            XEvent::ButtonPress(press) => {
                let Some(button) = name_button(press.detail) else { return Ok(()) };
                let (x, y) = self.point(press.root_x, press.root_y);
                if self.pressed.is_empty() {
                    let mask = EventMask::BUTTON_PRESS
                        | EventMask::BUTTON_RELEASE
                        | EventMask::POINTER_MOTION;
                    self.conn.grab_pointer(
                        false,
                        self.window,
                        mask,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                        NONE,
                        NONE,
                        press.time,
                    )?;
                }
                self.pressed.push(button);
                self.events.push(Event::Down { button, x, y });
                self.take_focus(press.time)?;
            }
            XEvent::MotionNotify(motion) => {
                let (x, y) = self.point(motion.root_x, motion.root_y);
                self.events.push(Event::Move { x, y });
            }
            // She also gets these when she moves under a pointer that lies still.
            XEvent::EnterNotify(enter) => {
                let before = self.pointer_at;
                let (x, y) = self.point(enter.root_x, enter.root_y);
                if (x, y) != before {
                    self.events.push(Event::Move { x, y });
                }
            }
            XEvent::LeaveNotify(leave) => {
                self.point(leave.root_x, leave.root_y);
                if has_left(leave.mode, self.pressed.is_empty()) {
                    self.events.push(Event::Leave);
                }
            }
            XEvent::ButtonRelease(release) => {
                let Some(button) = name_button(release.detail) else { return Ok(()) };
                let (x, y) = self.point(release.root_x, release.root_y);
                self.pressed.retain(|pressed| *pressed != button);
                if self.pressed.is_empty() {
                    self.conn.ungrab_pointer(CURRENT_TIME)?;
                }
                self.events.push(Event::Up { button, x, y });
            }
            XEvent::Expose(expose) if expose.window == self.window => self.painted = None,
            XEvent::PropertyNotify(change) if change.window == self.root => {
                let atoms = &self.atoms;
                if change.atom == atoms._NET_ACTIVE_WINDOW {
                    self.news.active = true;
                    self.raise.needed = true;
                } else if change.atom == atoms._NET_CLIENT_LIST_STACKING {
                    self.raise.needed = true;
                } else if [
                    atoms._NET_WORKAREA,
                    atoms._NET_CURRENT_DESKTOP,
                    atoms._NET_CLIENT_LIST,
                    AtomEnum::RESOURCE_MANAGER.into(),
                ]
                .contains(&change.atom)
                {
                    self.news.area = true;
                }
            }
            XEvent::PropertyNotify(change) if change.window == self.active => {
                self.news.active |= change.atom == self.atoms._NET_WM_STATE;
            }
            XEvent::ConfigureNotify(change) if change.window == self.root => {
                self.screen_size = (change.width.into(), change.height.into());
                self.news.area = true;
            }
            XEvent::ConfigureNotify(change) if change.window != self.window => {
                self.news.active |= self.fullscreen && change.window == self.active;
                // Another window went right on top of her. Menus and the like may.
                self.raise.needed |=
                    change.above_sibling == self.window && !change.override_redirect;
            }
            XEvent::MapNotify(new) if new.window != self.window => {
                self.raise.needed |= !new.override_redirect;
            }
            XEvent::DestroyNotify(gone) if gone.window == self.active => {
                self.active = NONE;
                self.news.active = true;
            }
            XEvent::RandrScreenChangeNotify(_) => self.news.area = true,
            XEvent::XfixesSelectionNotify(_) => self.news.compositor = true,
            // Errors come from windows that vanished before we could look at them.
            _ => {}
        }
        Ok(())
    }

    fn try_wait(&mut self, timeout: Duration) -> Result<Vec<Event>> {
        let deadline = Instant::now() + timeout;
        let mut events = Vec::new();
        loop {
            while let Some(event) = self.conn.poll_for_event()? {
                self.take_event(event)?;
            }
            self.catch_up()?;
            self.conn.flush()?;
            if self.events.iter().any(Event::is_input) {
                self.watch.touched(&mut events);
            }
            events.append(&mut self.events);
            if !events.is_empty() || Instant::now() >= deadline {
                return Ok(events);
            }
            // Replies may have brought events along; those would not wake the poll below.
            if let Some(event) = self.conn.poll_for_event()? {
                self.take_event(event)?;
                continue;
            }
            let raise = self.raise.due().filter(|_| self.mapped);
            let until = raise.map_or(deadline, |due| due.min(deadline));
            let woken = self.watch.sleep(self.conn.stream().as_fd(), until, &mut events)?;
            if woken.signal {
                return Ok(events);
            }
        }
    }
}

impl Desktop for X11 {
    fn show(&mut self, sprite: &Rc<Sprite>, x: f64, y: f64) -> Result<()> {
        let x = self.area.x + (x * self.scale).round() as i32;
        let y = self.area.y + (y * self.scale).round() as i32;
        self.wanted = Some((sprite.clone(), x, y));
        self.update()?;
        Ok(self.conn.flush()?)
    }

    fn hide(&mut self) -> Result<()> {
        self.wanted = None;
        self.update()?;
        Ok(self.conn.flush()?)
    }

    fn wait(&mut self, timeout: Duration) -> Result<Vec<Event>> {
        match self.try_wait(timeout) {
            Err(error) if error.is::<x11rb::errors::ConnectionError>() => Ok(vec![Event::Closed]),
            Err(error)
                if matches!(
                    error.downcast_ref(),
                    Some(x11rb::errors::ReplyError::ConnectionError(_))
                ) =>
            {
                Ok(vec![Event::Closed])
            }
            other => other,
        }
    }

    fn nap_after(&mut self, limit: Duration) {
        self.watch.nap_after(limit);
    }

    fn type_here(&mut self, on: bool) -> Result<()> {
        if on {
            if self.keyboard.is_none()
                && let Err(error) = self.open_keyboard()
            {
                eprintln!("sidekick: no keyboard: {error:#}");
            }
            self.take_focus(CURRENT_TIME)?;
        } else if self.keyboard.is_some() {
            self.give_focus_back()?;
            self.keyboard = None;
            self.listen(pointer_events())?;
            self.events.retain(|event| !matches!(event, Event::Key(_) | Event::Unfocused));
        }
        Ok(self.conn.flush()?)
    }
}

/// What she always hears of. Keys come only while she is typed to.
fn pointer_events() -> EventMask {
    EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::ENTER_WINDOW
        | EventMask::LEAVE_WINDOW
        | EventMask::EXPOSURE
}

fn key_events() -> EventMask {
    EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::KEYMAP_STATE
        | EventMask::FOCUS_CHANGE
}

/// Does this FocusIn or FocusOut mean that another window has the keyboard now?
fn focus_moved(mode: NotifyMode, detail: NotifyDetail) -> bool {
    // GRAB and UNGRAB: a shortcut or the volume keys, for a moment. POINTER: the focus is on
    // nobody and the pointer over her.
    !matches!(mode, NotifyMode::GRAB | NotifyMode::UNGRAB)
        && !matches!(detail, NotifyDetail::POINTER | NotifyDetail::INFERIOR)
}

/// Where a KeymapNotify event keeps a key.
fn key_bit(code: u8) -> Option<(usize, u8)> {
    Some((usize::from(code / 8).checked_sub(1)?, 1 << (code % 8)))
}

fn find_visual(screen: &x11rb::protocol::xproto::Screen) -> Option<Visualid> {
    let deep = screen.allowed_depths.iter().find(|depth| depth.depth == 32)?;
    let fits = |visual: &&x11rb::protocol::xproto::Visualtype| {
        visual.class == VisualClass::TRUE_COLOR
            && (visual.red_mask, visual.blue_mask) == (0xff_0000, 0xff)
    };
    deep.visuals.iter().find(fits).map(|visual| visual.visual_id)
}

/// Does this LeaveNotify mean that the pointer is off her?
fn has_left(mode: NotifyMode, released: bool) -> bool {
    // GRAB: somebody took the pointer, wherever it is. UNGRAB: ours has ended with the pointer
    // elsewhere; had it still been over her, there would be no event. While a button is held she
    // has the pointer, and that end is still to come.
    mode != NotifyMode::GRAB && released
}

fn name_button(number: u8) -> Option<Button> {
    match number {
        1 => Some(Button::Left),
        3 => Some(Button::Right),
        // The wheel.
        4..=7 => None,
        _ => Some(Button::Other),
    }
}

/// The part of `monitor` that panels leave free. `work_area` spans all monitors, so with several
/// it only helps when no panel says where it is.
fn usable(
    (width, height): (i32, i32),
    monitor: Area,
    monitors: usize,
    work_area: Option<Area>,
    struts: &[[u32; 12]],
) -> Area {
    // A claim that leaves too little is a mistake, or meant for another monitor.
    let sound = |area: Area| area.w * 2 >= monitor.w && area.h * 2 >= monitor.h;
    let mut free = monitor;
    for strut in struts {
        let [left, right, top, bottom, rest @ ..] = strut.map(|v| v.min(1 << 16) as i32);
        let span = |index: usize| (rest[index], (rest[index + 1] - rest[index] + 1).max(0));
        let claims = [
            Area { x: 0, y: span(0).0, w: left, h: span(0).1 },
            Area { x: width - right, y: span(2).0, w: right, h: span(2).1 },
            Area { x: span(4).0, y: 0, w: span(4).1, h: top },
            Area { x: span(6).0, y: height - bottom, w: span(6).1, h: bottom },
        ];
        for (side, claim) in claims.into_iter().enumerate() {
            let Some(taken) = claim.intersect(monitor) else { continue };
            let mut rest = free;
            match side {
                0 => {
                    let cut = (taken.x + taken.w - rest.x).max(0);
                    rest.x += cut;
                    rest.w -= cut;
                }
                1 => rest.w = rest.w.min(taken.x - rest.x),
                2 => {
                    let cut = (taken.y + taken.h - rest.y).max(0);
                    rest.y += cut;
                    rest.h -= cut;
                }
                _ => rest.h = rest.h.min(taken.y - rest.y),
            }
            if sound(rest) {
                free = rest;
            }
        }
    }
    if monitors <= 1 || struts.is_empty() {
        let rest = work_area.and_then(|area| area.intersect(free)).filter(|area| sound(*area));
        free = rest.unwrap_or(free);
    }
    free
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Area = Area { x: 0, y: 0, w: 1920, h: 1080 };
    const RIGHT: Area = Area { x: 1920, y: 0, w: 1280, h: 1024 };

    fn bottom(height: u32, from: u32, to: u32) -> [u32; 12] {
        [0, 0, 0, height, 0, 0, 0, 0, 0, 0, from, to]
    }

    #[test]
    fn stands_above_a_panel() {
        let work = Area { x: 0, y: 30, w: 1920, h: 1000 };
        assert_eq!(usable((1920, 1080), LEFT, 1, Some(work), &[]), work);
        let found = usable((1920, 1080), LEFT, 1, None, &[bottom(40, 0, 1919)]);
        assert_eq!(found, Area { h: 1040, ..LEFT });
        assert_eq!(usable((1920, 1080), LEFT, 1, None, &[]), LEFT);
    }

    #[test]
    fn a_panel_on_another_monitor_does_not_matter() {
        let screen = (3200, 1080);
        // 56 rows below the right monitor belong to nobody, then 40 for the panel.
        let panel = bottom(96, 1920, 3199);
        let work = Area { x: 0, y: 0, w: 3200, h: 984 };
        assert_eq!(usable(screen, LEFT, 2, Some(work), &[panel]), LEFT);
        assert_eq!(usable(screen, RIGHT, 2, Some(work), &[panel]), Area { h: 984, ..RIGHT });
    }

    #[test]
    fn panels_on_the_other_edges_count_too() {
        let far = 4000;
        let left = [50, 0, 0, 0, 0, far, 0, 0, 0, 0, 0, 0];
        let right = [0, 60, 0, 0, 0, 0, 0, far, 0, 0, 0, 0];
        let top = [0, 0, 24, 0, 0, 0, 0, 0, 0, far, 0, 0];
        let found = usable((1920, 1080), LEFT, 1, None, &[left, right, top]);
        assert_eq!(found, Area { x: 50, y: 24, w: 1810, h: 1056 });
        // Without a word about struts, the work area still helps on several monitors.
        let work = Area { x: 0, y: 32, w: 3200, h: 1048 };
        assert_eq!(
            usable((3200, 1080), RIGHT, 2, Some(work), &[]),
            Area { y: 32, h: 992, ..RIGHT }
        );
    }

    #[test]
    fn nonsense_is_ignored() {
        let tiny = Area { x: 0, y: 0, w: 1920, h: 10 };
        assert_eq!(usable((1920, 1080), LEFT, 1, Some(tiny), &[]), LEFT);
        assert_eq!(usable((1920, 1080), LEFT, 1, None, &[bottom(u32::MAX, 0, 5000)]), LEFT);
    }

    #[test]
    fn a_grab_is_not_a_leave() {
        assert!(has_left(NotifyMode::NORMAL, true));
        assert!(has_left(NotifyMode::UNGRAB, true), "a drag that ended elsewhere");
        assert!(!has_left(NotifyMode::GRAB, true), "another program's menu or screenshot");
        assert!(!has_left(NotifyMode::NORMAL, false), "held: the end of the grab tells");
    }

    #[test]
    fn a_shortcut_does_not_take_the_focus() {
        assert!(focus_moved(NotifyMode::NORMAL, NotifyDetail::NONLINEAR));
        assert!(focus_moved(NotifyMode::WHILE_GRABBED, NotifyDetail::NONLINEAR));
        assert!(!focus_moved(NotifyMode::GRAB, NotifyDetail::NONLINEAR));
        assert!(!focus_moved(NotifyMode::NORMAL, NotifyDetail::POINTER));
    }

    #[test]
    fn finds_keys_in_a_keymap_event() {
        assert_eq!(key_bit(8), Some((0, 1)));
        assert_eq!(key_bit(39), Some((3, 0x80)));
        assert_eq!(key_bit(255), Some((30, 0x80)));
        assert_eq!(key_bit(7), None);
    }

    #[test]
    fn does_not_fight_for_the_top() {
        let start = Instant::now();
        let mut raise = Raise::default();
        let mut count = 0;
        for tick in 0..60_000 {
            raise.needed = true;
            count += u32::from(raise.take(start + Duration::from_millis(tick * 10)));
        }
        assert!((5..25).contains(&count), "{count} raises in ten minutes");
        // After a quiet spell she answers at once again.
        raise.needed = true;
        assert!(raise.take(start + Duration::from_secs(3600)));
        assert_eq!(raise.gap, Raise::SHORT);
    }
}
