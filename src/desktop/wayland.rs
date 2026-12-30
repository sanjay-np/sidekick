//! Drawing on Wayland compositors with zwlr_layer_shell_v1: one transparent layer surface over
//! the whole usable area, of which only the changed parts are redrawn.

use std::collections::VecDeque;
use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::data_device_manager::DataDeviceManagerState;
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers, RepeatInfo,
};
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, BTN_LEFT, BTN_RIGHT, CursorIcon, PointerEvent, PointerEventKind, PointerHandler,
    ThemeSpec, ThemedPointer,
};
use smithay_client_toolkit::seat::touch::TouchHandler;
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure, SurfaceKind,
};
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_dispatch2, delegate_registry, dispatch2::Dispatch2, registry_handlers,
};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalList, registry_queue_init};
use wayland_client::protocol::{
    wl_callback::{self, WlCallback},
    wl_data_device::WlDataDevice,
    wl_data_device_manager::DndAction,
    wl_keyboard::WlKeyboard,
    wl_output::{Transform, WlOutput},
    wl_pointer::WlPointer,
    wl_seat::WlSeat,
    wl_shm::Format,
    wl_surface::WlSurface,
    wl_touch::WlTouch,
};
use wayland_client::{Connection, DispatchError, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

use super::keys::{Mods, Repeat, meaning, typed};
use super::touch::Finger;
use super::{Area, Button, Desktop, Event, Key, Sprite, WHEEL_STEP, Watch};

/// Alpha from which a pixel can be clicked.
const CLICKABLE: u8 = 32;
const MAX_BUFFERS: usize = 3;
/// Pause before making a new surface when the compositor closed the last one.
const REOPEN_AFTER: Duration = Duration::from_secs(1);
/// Kinds of text in a clipboard, the best first.
const TEXTS: [&str; 4] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING"];
/// How long a compositor has to show whether it gives the keyboard to whoever asks nicely.
const TRY_FOR: Duration = Duration::from_millis(250);

/// A connection whose globals are known.
pub struct Display {
    conn: Connection,
    globals: GlobalList,
    queue: EventQueue<State>,
}

impl Display {
    pub fn connect() -> Result<Display> {
        let conn = Connection::connect_to_env()?;
        let (globals, queue) = registry_queue_init(&conn)?;
        Ok(Display { conn, globals, queue })
    }

    pub fn has_layer_shell(&self) -> bool {
        self.globals
            .contents()
            .with_list(|list| list.iter().any(|global| global.interface == "zwlr_layer_shell_v1"))
    }
}

pub struct Wayland {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    watch: Watch,
}

struct State {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    /// For fractional scales, when both are offered.
    fractional: Option<(WpFractionalScaleManagerV1, WpViewporter)>,
    pointers: Vec<(WlSeat, ThemedPointer)>,
    touchscreens: Vec<(WlSeat, WlTouch)>,
    finger: Finger,
    clipboard: Option<DataDeviceManagerState>,
    /// Where input methods such as fcitx and ibus come in, and on-screen keyboards.
    composers: Option<ZwpTextInputManagerV3>,
    /// The text of the clipboard, asked for a moment ago.
    paste: Option<File>,
    surface: Option<Surface>,
    reopen_at: Instant,
    /// What should be on the screen.
    wanted: Option<(Rc<Sprite>, f64, f64)>,
    /// The left, right and other buttons that are down, and where the pointer was last.
    pressed: Vec<Button>,
    pointer_at: (f64, f64),
    /// The pointer is over something that is drawn.
    pointer_in: bool,
    /// While she is typed to.
    typing: Option<Typing>,
    events: VecDeque<Event>,
}

/// Everything about the keyboard. It exists only between `type_here(true)` and
/// `type_here(false)`, so no key can come at any other time.
struct Typing {
    keyboards: Vec<(WlSeat, WlKeyboard)>,
    /// They tell what is in the clipboard.
    clipboards: Vec<(WlSeat, DataDevice)>,
    composers: Vec<Composer>,
    /// What an input method is composing, and where the caret is in it.
    unfinished: (String, usize),
    /// Where the caret is on the screen.
    caret: (f64, f64, f64),
    catcher: Option<Catcher>,
    /// She has the keyboard, and had it when the app last heard.
    focused: bool,
    told: bool,
    /// When she was last clicked, which may take the keyboard from her or should bring it.
    clicked: Option<Instant>,
    hold: Hold,
    mods: Mods,
    repeat: Repeat,
}

/// A line to an input method. What it says counts only once it says that it is done.
struct Composer {
    seat: WlSeat,
    input: ZwpTextInputV3,
    on: bool,
    unfinished: (String, usize),
    finished: String,
}

/// An invisible pixel that takes the keyboard. Compositors give it to a new surface that asks for
/// it, but not to one that is already there and only starts to ask. And KWin gives the keyboard
/// back only when the surface that has it vanishes. Her own surface never asks for it.
struct Catcher {
    layer: LayerSurface,
    /// It lost the keyboard while she insisted.
    left: bool,
    /// What it shows, once the compositor is ready for it.
    pixel: Option<(SlotPool, Buffer)>,
}

struct Surface {
    // The extras go before the surface they belong to.
    extras: Option<(WpFractionalScaleV1, WpViewport)>,
    layer: LayerSurface,
    size: Option<(u32, u32)>,
    scale: f64,
    buffers: Vec<Canvas>,
    /// Where the picture on the screen is, in device pixels.
    shown: Option<Area>,
    /// The compositor has yet to ask for the next picture.
    waiting: bool,
    dirty: bool,
}

/// A full-size buffer, and the part of it that is not transparent.
struct Canvas {
    pool: SlotPool,
    buffer: Buffer,
    painted: Option<Area>,
}

/// How firmly she holds the keyboard. All she wants is to be asked first: "on demand". But some
/// compositors then take it away again at once, or never give it without a click; there she has to
/// insist until the user goes elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    /// Just asked. Until then it shows whether that is enough. The time only runs once the
    /// compositor has seen the catcher: a busy computer must not make her insist.
    Trying {
        got: bool,
        until: Option<Instant>,
    },
    /// `sure` once the compositor knows: what it did before was no answer to that.
    Insisting {
        sure: bool,
    },
    Settled,
}

impl Hold {
    /// What follows from having the keyboard, or not.
    fn next(self, focused: bool, now: Instant) -> Hold {
        match self {
            Hold::Trying { got: true, .. } if !focused => Hold::Insisting { sure: false },
            Hold::Trying { until, .. } if until.is_none_or(|until| now < until) => self,
            Hold::Trying { .. } if focused => Hold::Settled,
            Hold::Trying { .. } => Hold::Insisting { sure: false },
            other => other,
        }
    }
}

impl Catcher {
    fn show(&mut self, shm: &Shm) {
        if self.pixel.is_none() {
            // Fresh shared memory is all zero: transparent.
            self.pixel = SlotPool::new(4, shm).ok().and_then(|mut pool| {
                let (buffer, _) = pool.create_buffer(1, 1, 4, Format::Argb8888).ok()?;
                buffer.attach_to(self.layer.wl_surface()).ok()?;
                Some((pool, buffer))
            });
        }
        self.layer.commit();
    }
}

impl Typing {
    fn lose_focus(&mut self) {
        self.focused = false;
        self.repeat.stop();
    }
}

impl Drop for Typing {
    fn drop(&mut self) {
        for (_, keyboard) in &self.keyboards {
            release(keyboard);
        }
        for composer in &self.composers {
            composer.input.destroy();
        }
    }
}

fn release(keyboard: &WlKeyboard) {
    if keyboard.version() >= 3 {
        keyboard.release();
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if let Some((fractional, viewport)) = &self.extras {
            fractional.destroy();
            viewport.destroy();
        }
    }
}

impl Surface {
    /// The surface in device pixels.
    fn device_size(&self) -> Option<Area> {
        let (w, h) = self.size?;
        let device = |logical: u32| (f64::from(logical) * self.scale).round() as i32;
        Some(Area { x: 0, y: 0, w: device(w), h: device(h) })
    }

    fn set_scale(&mut self, scale: f64) -> bool {
        let changed = self.scale != scale;
        if changed {
            self.scale = scale;
            self.buffers.clear();
            self.dirty = false;
        }
        changed
    }
}

impl Wayland {
    pub fn new(display: Display, watch: Watch) -> Result<Wayland> {
        let Display { conn, globals, queue } = display;
        let handle = queue.handle();
        let scaler = globals.bind(&handle, 1..=1, Quiet);
        let viewporter = globals.bind(&handle, 1..=1, Quiet);
        let state = State {
            registry: RegistryState::new(&globals),
            seats: SeatState::new(&globals, &handle),
            outputs: OutputState::new(&globals, &handle),
            compositor: CompositorState::bind(&globals, &handle).context("no wl_compositor")?,
            shm: Shm::bind(&globals, &handle).context("no wl_shm")?,
            layer_shell: LayerShell::bind(&globals, &handle).context("no layer shell")?,
            fractional: scaler.ok().zip(viewporter.ok()),
            pointers: Vec::new(),
            touchscreens: Vec::new(),
            finger: Finger::default(),
            clipboard: DataDeviceManagerState::bind(&globals, &handle).ok(),
            composers: globals.bind(&handle, 1..=1, Quiet).ok(),
            paste: None,
            surface: None,
            reopen_at: Instant::now(),
            wanted: None,
            pressed: Vec::new(),
            pointer_at: (0.0, 0.0),
            pointer_in: false,
            typing: None,
            events: VecDeque::new(),
        };
        let mut wayland = Wayland { conn, queue, state, watch };
        // Learn about the outputs first, to start with the right scale.
        wayland.queue.roundtrip(&mut wayland.state)?;
        wayland.queue.roundtrip(&mut wayland.state)?;
        Ok(wayland)
    }

    /// `Ok(false)` if the compositor is gone.
    fn exchange(&mut self, readable: bool) -> Result<bool> {
        let result = (|| -> Result<(), DispatchError> {
            if readable && let Some(guard) = self.queue.prepare_read() {
                match guard.read() {
                    Err(WaylandError::Io(error))
                        if error.kind() == std::io::ErrorKind::WouldBlock => {}
                    other => drop(other?),
                }
            }
            self.queue.dispatch_pending(&mut self.state)?;
            Ok(())
        })();
        match result {
            Ok(()) => Ok(true),
            Err(error) => match self.conn.protocol_error() {
                Some(protocol) => Err(protocol).context("the compositor refused a request"),
                None if matches!(error, DispatchError::Backend(WaylandError::Io(_))) => Ok(false),
                None => Err(error).context("reading from the compositor"),
            },
        }
    }

    fn upkeep(&mut self) -> Result<()> {
        let handle = self.queue.handle();
        if self.state.surface.is_none()
            && Instant::now() >= self.state.reopen_at
            && self.state.outputs.outputs().next().is_some()
        {
            self.state.open_surface(&handle);
        }
        self.state.look_at_focus(&self.conn, &handle)?;
        self.state.draw(&handle)
    }

    fn flush(&self) {
        // A full socket empties later; a broken one shows when reading.
        let _ = self.conn.flush();
    }
}

impl Desktop for Wayland {
    fn show(&mut self, sprite: &Rc<Sprite>, x: f64, y: f64) -> Result<()> {
        self.state.wanted = Some((sprite.clone(), x, y));
        self.state.changed(&self.queue.handle())
    }

    fn hide(&mut self) -> Result<()> {
        self.state.wanted = None;
        self.state.changed(&self.queue.handle())
    }

    fn wait(&mut self, timeout: Duration) -> Result<Vec<Event>> {
        let deadline = Instant::now() + timeout;
        let mut events = Vec::new();
        let mut readable = false;
        loop {
            // What the compositor said counts before the time that has passed.
            if !self.exchange(readable || self.state.typing.is_some())? {
                events.push(Event::Closed);
                return Ok(events);
            }
            self.upkeep()?;
            if let Some(pipe) = self.state.paste.take() {
                self.watch.paste(pipe)?;
            }
            if self.state.events.iter().any(Event::is_input) {
                self.watch.touched(&mut events);
            }
            events.extend(self.state.events.drain(..));
            self.flush();
            let now = Instant::now();
            if !events.is_empty() || (readable && now >= deadline) {
                return Ok(events);
            }
            let reopen = self.state.surface.is_none() && self.state.reopen_at > now;
            let mut until = if reopen { deadline.min(self.state.reopen_at) } else { deadline };
            if let Some(typing) = &self.state.typing {
                until = typing.repeat.due().map_or(until, |due| until.min(due));
                if let Hold::Trying { until: Some(end), .. } = typing.hold {
                    until = until.min(end);
                }
            }
            if let Some(due) = self.state.finger.due() {
                until = until.min(due);
            }
            let woken = self.watch.sleep(self.conn.as_fd(), until, &mut events)?;
            readable = woken.display;
            if !readable {
                self.state.events.extend(self.state.finger.take(Instant::now()));
                if !self.state.events.is_empty() {
                    continue;
                }
            }
            // Only when there is no news: the key may have been let go in the meantime.
            if !readable && let Some(typing) = &mut self.state.typing {
                let keys = typing.repeat.take(Instant::now()).iter().copied().map(Event::Key);
                self.state.events.extend(keys);
                if !self.state.events.is_empty() {
                    continue;
                }
            }
            if woken.signal || (!readable && Instant::now() >= deadline) {
                return Ok(events);
            }
        }
    }

    fn nap_after(&mut self, limit: Duration) {
        self.watch.nap_after(limit);
    }

    fn type_here(&mut self, on: bool) -> Result<()> {
        let handle = self.queue.handle();
        if on {
            self.state.take_keyboard(&handle)?;
        } else {
            self.state.give_keyboard_back();
            self.watch.forget_paste();
        }
        self.flush();
        Ok(())
    }

    fn unfinished(&self) -> (&str, usize) {
        let typing = self.state.typing.as_ref();
        typing.map_or(("", 0), |typing| (&typing.unfinished.0, typing.unfinished.1))
    }

    fn caret_at(&mut self, place: (f64, f64, f64)) {
        let high = self.state.high();
        if let Some(typing) = &mut self.state.typing
            && std::mem::replace(&mut typing.caret, place) != place
        {
            for composer in typing.composers.iter().filter(|composer| composer.on) {
                composer.tell_caret(place, high);
                composer.input.commit();
            }
            self.flush();
        }
    }
}

impl Composer {
    /// The place counts from the corner of the surface that has the keyboard: the catcher, a pixel
    /// in the lower left corner of an area `high` pixels high.
    fn tell_caret(&self, (x, y, h): (f64, f64, f64), high: f64) {
        self.input.set_cursor_rectangle(x as i32, (y - (high - 1.0)) as i32, 1, h as i32);
    }
}

/// Belongs to every `Composer`.
struct Composing;

impl Dispatch2<ZwpTextInputV3, State> for Composing {
    fn event(
        &self,
        state: &mut State,
        input: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        let high = state.high();
        let Some(typing) = &mut state.typing else { return };
        let Some(composer) = typing.composers.iter_mut().find(|known| known.input == *input) else {
            return;
        };
        match event {
            zwp_text_input_v3::Event::Enter { .. } => {
                input.enable();
                input.set_content_type(ContentHint::Multiline, ContentPurpose::Normal);
                composer.tell_caret(typing.caret, high);
                input.commit();
                composer.on = true;
            }
            zwp_text_input_v3::Event::Leave { .. } => {
                input.disable();
                input.commit();
                composer.on = false;
                (composer.unfinished, composer.finished) = Default::default();
                if !std::mem::take(&mut typing.unfinished).0.is_empty() {
                    state.events.push_back(Event::Unfinished);
                }
            }
            zwp_text_input_v3::Event::PreeditString { text, cursor_begin, .. } => {
                let text = text.unwrap_or_default();
                let caret = usize::try_from(cursor_begin).unwrap_or(text.len()).min(text.len());
                composer.unfinished = (text, caret);
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                composer.finished = text.unwrap_or_default();
            }
            zwp_text_input_v3::Event::Done { .. } => {
                let finished = std::mem::take(&mut composer.finished);
                let unfinished = std::mem::take(&mut composer.unfinished);
                let keys = typed(&finished).into_iter().map(Event::Key);
                state.events.extend(keys);
                if typing.unfinished != unfinished {
                    typing.unfinished = unfinished;
                    state.events.push_back(Event::Unfinished);
                }
            }
            // She doesn't tell what is around the caret, so nothing there can be deleted.
            _ => {}
        }
    }
}

impl State {
    /// The height of the area she may use.
    fn high(&self) -> f64 {
        let size = self.surface.as_ref().and_then(|surface| surface.size);
        size.map_or(1.0, |(_, high)| high.into())
    }

    fn take_keyboard(&mut self, handle: &QueueHandle<State>) -> Result<()> {
        if self.typing.is_none() {
            self.typing = Some(Typing {
                keyboards: Vec::new(),
                clipboards: Vec::new(),
                composers: Vec::new(),
                unfinished: Default::default(),
                caret: Default::default(),
                catcher: None,
                focused: false,
                told: false,
                clicked: None,
                hold: Hold::Settled,
                mods: Mods::default(),
                repeat: Repeat::new(),
            });
            for seat in self.seats.seats() {
                if self.seats.info(&seat).is_some_and(|info| info.has_keyboard) {
                    self.listen(handle, seat);
                }
            }
        }
        let Some(typing) = self.typing.as_mut().filter(|typing| !typing.focused) else {
            return Ok(());
        };
        // Leave nothing of the last one, or its end would take the keyboard from the new one.
        typing.catcher = None;
        typing.hold = Hold::Trying { got: false, until: None };
        let layer = self.layer_shell.create_layer_surface(
            handle,
            self.compositor.create_surface(handle),
            Layer::Top,
            Some("sidekick-keys"),
            None,
        );
        layer.set_anchor(Anchor::BOTTOM | Anchor::LEFT);
        layer.set_size(1, 1);
        layer.set_keyboard_interactivity(on_demand(&layer));
        let nothing = Region::new(&self.compositor)?;
        layer.wl_surface().set_input_region(Some(nothing.wl_region()));
        layer.commit();
        typing.catcher = Some(Catcher { layer, left: false, pixel: None });
        Ok(())
    }

    fn give_keyboard_back(&mut self) {
        if self.typing.take().is_some() {
            self.events.retain(|event| {
                !matches!(event, Event::Key(_) | Event::Unfocused | Event::Unfinished)
            });
            self.paste = None;
        }
    }

    /// Asks the program that owns the clipboard for its text.
    fn ask_for_paste(&mut self, keyboard: &WlKeyboard) {
        let Some(typing) = &self.typing else { return };
        let seat =
            typing.keyboards.iter().find(|(_, known)| known == keyboard).map(|(seat, _)| seat);
        let device = typing.clipboards.iter().find(|(owner, _)| Some(owner) == seat);
        let Some(offer) = device.and_then(|(_, device)| device.data().selection_offer()) else {
            return;
        };
        let kind = offer.with_mime_types(|offered| {
            TEXTS
                .into_iter()
                .find(|text| offered.iter().any(|kind| kind.eq_ignore_ascii_case(text)))
        });
        if let Some(pipe) = kind.and_then(|kind| offer.receive(kind.into()).ok()) {
            self.paste = Some(OwnedFd::from(pipe).into());
        }
    }

    fn listen(&mut self, handle: &QueueHandle<State>, seat: WlSeat) {
        let Some(typing) = &mut self.typing else { return };
        if let Some(clipboard) = &self.clipboard {
            typing.clipboards.push((seat.clone(), clipboard.get_data_device(handle, &seat)));
        }
        if let Some(composers) = &self.composers {
            typing.composers.push(Composer {
                input: composers.get_text_input(&seat, handle, Composing),
                seat: seat.clone(),
                on: false,
                unfinished: Default::default(),
                finished: String::new(),
            });
        }
        match self.seats.get_keyboard(handle, &seat, None) {
            Ok(keyboard) => typing.keyboards.push((seat, keyboard)),
            Err(error) => eprintln!("sidekick: no keyboard: {error}"),
        }
    }

    fn stop_listening(&mut self, seat: &WlSeat) {
        let Some(typing) = &mut self.typing else { return };
        typing.clipboards.retain(|(owner, _)| owner != seat);
        for composer in typing.composers.extract_if(.., |composer| composer.seat == *seat) {
            composer.input.destroy();
        }
        let before = typing.keyboards.len();
        for (_, keyboard) in typing.keyboards.extract_if(.., |(owner, _)| owner == seat) {
            release(&keyboard);
        }
        if typing.keyboards.len() < before {
            typing.lose_focus();
        }
    }

    /// Looks at who has the keyboard, once all news are read.
    fn look_at_focus(&mut self, conn: &Connection, handle: &QueueHandle<State>) -> Result<()> {
        let Some(typing) = &mut self.typing else { return Ok(()) };
        let focused = typing.focused;
        let hold = typing.hold.next(focused, Instant::now());
        if hold != typing.hold
            && hold == (Hold::Insisting { sure: false })
            && let Some(Catcher { layer, .. }) = &typing.catcher
        {
            layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            layer.commit();
            conn.display().sync(handle, Heard::Insisting);
        }
        typing.hold = hold;
        if matches!(hold, Hold::Trying { .. } | Hold::Insisting { sure: false }) {
            return Ok(());
        }
        // niri takes the keyboard away with a click on anything that doesn't ask for it.
        if !focused && typing.clicked.take().is_some_and(|clicked| clicked.elapsed() < TRY_FOR) {
            return self.take_keyboard(handle);
        }
        if std::mem::replace(&mut typing.told, focused) && !focused {
            self.events.push_back(Event::Unfocused);
        }
        Ok(())
    }

    fn open_surface(&mut self, handle: &QueueHandle<State>) {
        let surface = self.compositor.create_surface(handle);
        let extras = self.fractional.as_ref().map(|(scaler, viewporter)| {
            (
                scaler.get_fractional_scale(&surface, handle, ScaleOf(surface.clone())),
                viewporter.get_viewport(&surface, handle, Quiet),
            )
        });
        // No output is named: the compositor puts her where the user is.
        let layer = self.layer_shell.create_layer_surface(
            handle,
            surface,
            Layer::Top,
            Some("sidekick"),
            None,
        );
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, 0);
        if let Ok(nothing) = Region::new(&self.compositor) {
            layer.wl_surface().set_input_region(Some(nothing.wl_region()));
        }
        layer.commit();
        // With one output its scale is a good first guess; the compositor corrects it if needed.
        let scales: Vec<i32> = self
            .outputs
            .outputs()
            .filter_map(|output| self.outputs.info(&output))
            .map(|info| info.scale_factor)
            .collect();
        let scale =
            if let ([scale], None) = (&scales[..], &extras) { f64::from(*scale) } else { 1.0 };
        self.surface = Some(Surface {
            extras,
            layer,
            size: None,
            scale,
            buffers: Vec::new(),
            shown: None,
            waiting: false,
            dirty: false,
        });
    }

    fn changed(&mut self, handle: &QueueHandle<State>) -> Result<()> {
        if let Some(surface) = &mut self.surface {
            surface.dirty = true;
        }
        self.draw(handle)
    }

    fn area_changed(&mut self) {
        if let Some(Surface { size: Some((width, height)), scale, .. }) = self.surface {
            self.events.push_back(Event::Area {
                width: width.into(),
                height: height.into(),
                scale,
            });
        }
    }

    /// Brings the screen up to date, if something changed and the compositor is ready for it.
    fn draw(&mut self, handle: &QueueHandle<State>) -> Result<()> {
        let Some(surface) = &mut self.surface else { return Ok(()) };
        let Some(screen) = surface.device_size() else { return Ok(()) };
        if !surface.dirty || surface.waiting {
            return Ok(());
        }
        let scale = surface.scale;
        let place = self.wanted.as_ref().map(|(sprite, x, y)| Area {
            x: (x * scale).round() as i32,
            y: (y * scale).round() as i32,
            w: sprite.width as i32,
            h: sprite.height as i32,
        });

        let free = surface
            .buffers
            .iter_mut()
            .position(|canvas| canvas.buffer.canvas(&mut canvas.pool).is_some());
        let index = match free {
            Some(index) => index,
            None if surface.buffers.len() < MAX_BUFFERS => {
                let bytes = screen.w as usize * screen.h as usize * 4;
                let mut pool = SlotPool::new(bytes, &self.shm).context("shared memory")?;
                // Fresh shared memory is all zero: transparent.
                let (buffer, _) =
                    pool.create_buffer(screen.w, screen.h, screen.w * 4, Format::Argb8888)?;
                surface.buffers.push(Canvas { pool, buffer, painted: None });
                surface.buffers.len() - 1
            }
            // A buffer will come back; its release wakes us.
            None => return Ok(()),
        };
        let canvas = &mut surface.buffers[index];
        let pixels = canvas.buffer.canvas(&mut canvas.pool).context("the buffer is in use")?;
        let row = screen.w as usize * 4;
        if let Some(old) = canvas.painted.take() {
            for y in old.y..old.y + old.h {
                pixels[y as usize * row + old.x as usize * 4..][..old.w as usize * 4].fill(0);
            }
        }
        let new = place.and_then(|place| place.intersect(screen));
        if let (Some(new), Some(place), Some((sprite, ..))) = (new, place, &self.wanted) {
            let sprite_row = sprite.width as usize * 4;
            let bytes = new.w as usize * 4;
            for y in new.y..new.y + new.h {
                let from = (y - place.y) as usize * sprite_row + (new.x - place.x) as usize * 4;
                let to = y as usize * row + new.x as usize * 4;
                pixels[to..][..bytes].copy_from_slice(&sprite.pixels[from..][..bytes]);
            }
        }
        canvas.painted = new;

        let target = surface.layer.wl_surface();
        if let (Some((_, viewport)), Some((w, h))) = (&surface.extras, surface.size) {
            viewport.set_destination(w as i32, h as i32);
        } else if target.version() >= 3 {
            target.set_buffer_scale(scale as i32);
        }
        for area in [surface.shown, new].into_iter().flatten() {
            if target.version() >= 4 {
                target.damage_buffer(area.x, area.y, area.w, area.h);
            } else {
                target.damage(0, 0, i32::MAX, i32::MAX);
            }
        }
        let region = Region::new(&self.compositor)?;
        if let (Some(place), Some((sprite, ..))) = (place, &self.wanted) {
            for part in sprite.outline(8, CLICKABLE) {
                let low = |v: i32| (f64::from(v) / scale).floor() as i32;
                let high = |v: i32| (f64::from(v) / scale).ceil() as i32;
                let (x, y) = (place.x + part.x, place.y + part.y);
                let (left, top) = (low(x), low(y));
                region.add(left, top, high(x + part.w) - left, high(y + part.h) - top);
            }
        }
        target.set_input_region(Some(region.wl_region()));
        target.frame(handle, FrameCallbackData(target.clone()));
        canvas.buffer.attach_to(target).context("attach")?;
        surface.layer.commit();
        surface.shown = new;
        surface.waiting = true;
        surface.dirty = false;
        Ok(())
    }

    fn is_ours(&self, surface: &WlSurface) -> bool {
        self.surface.as_ref().is_some_and(|ours| ours.layer.wl_surface() == surface)
    }

    fn catcher(&mut self, surface: &WlSurface) -> Option<&mut Catcher> {
        let catcher = self.typing.as_mut()?.catcher.as_mut()?;
        (catcher.layer.wl_surface() == surface).then_some(catcher)
    }

    fn scale_changed(&mut self, target: &WlSurface, scale: f64) {
        if self.is_ours(target)
            && let Some(surface) = &mut self.surface
            && surface.set_scale(scale)
        {
            self.area_changed();
        }
    }

    /// The pointer or the surface went away, perhaps with buttons down.
    fn leave(&mut self) {
        let (x, y) = self.pointer_at;
        for button in std::mem::take(&mut self.pressed) {
            self.events.push_back(Event::Up { button, x, y });
        }
        if std::mem::take(&mut self.pointer_in) {
            self.events.push_back(Event::Leave);
        }
    }

    fn no_more_touch(&mut self, seat: &WlSeat) {
        for (_, touch) in self.touchscreens.extract_if(.., |(owner, _)| owner == seat) {
            if touch.version() >= 3 {
                touch.release();
            }
            self.events.extend(self.finger.cancel());
        }
    }

    fn set_cursor(&self, conn: &Connection, pointer: &WlPointer, icon: CursorIcon) {
        let themed = self.pointers.iter().find(|(_, themed)| themed.pointer() == pointer);
        if let Some((_, themed)) = themed {
            // Without a cursor theme the last cursor simply stays.
            let _ = themed.set_cursor(conn, icon);
        }
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.is_ours(layer.wl_surface()) {
            self.surface = None;
            self.reopen_at = Instant::now() + REOPEN_AFTER;
            self.leave();
            self.events.extend(self.finger.cancel());
        }
        if self.catcher(layer.wl_surface()).is_some()
            && let Some(typing) = &mut self.typing
        {
            typing.lose_focus();
            typing.catcher = None;
            typing.hold = Hold::Settled;
        }
    }

    fn configure(
        &mut self,
        conn: &Connection,
        handle: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(typing) = &mut self.typing
            && let Some(catcher) = &mut typing.catcher
            && catcher.layer == *layer
        {
            catcher.show(&self.shm);
            if let Hold::Trying { until: None, .. } = typing.hold {
                conn.display().sync(handle, Heard::Asking);
            }
            return;
        }
        let (width, height) = configure.new_size;
        let size = Some((width.max(1), height.max(1)));
        if self.is_ours(layer.wl_surface())
            && let Some(surface) = &mut self.surface
        {
            // Answer with a picture at once, even if the last one was never shown.
            surface.waiting = false;
            let drawn = !surface.buffers.is_empty();
            surface.dirty = drawn;
            if surface.size != size {
                surface.size = size;
                surface.buffers.clear();
                // The picture no longer fits; the next one is on its way.
                surface.dirty = drawn && self.wanted.is_none();
                self.area_changed();
            }
        }
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        if self.fractional.is_none() {
            self.scale_changed(surface, factor.max(1).into());
        }
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if self.is_ours(surface)
            && let Some(ours) = &mut self.surface
        {
            ours.waiting = false;
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl PointerHandler for State {
    fn pointer_frame(
        &mut self,
        conn: &Connection,
        _: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if !self.is_ours(&event.surface) {
                continue;
            }
            let (x, y) = event.position;
            let before = self.pointer_at;
            if !matches!(event.kind, PointerEventKind::Leave { .. }) {
                self.pointer_at = (x, y);
            }
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    self.pointer_in = true;
                    self.set_cursor(conn, pointer, CursorIcon::Grab);
                    // She may also have moved under a pointer that lies still.
                    if (x, y) != before {
                        self.events.push_back(Event::Move { x, y });
                    }
                }
                PointerEventKind::Leave { .. } => self.leave(),
                PointerEventKind::Motion { .. } => self.events.push_back(Event::Move { x, y }),
                PointerEventKind::Press { button, .. } => {
                    if let Some(typing) = &mut self.typing {
                        typing.clicked = Some(Instant::now());
                    }
                    let button = name_button(button);
                    self.pressed.push(button);
                    self.events.push_back(Event::Down { button, x, y });
                    self.set_cursor(conn, pointer, CursorIcon::Grabbing);
                }
                PointerEventKind::Release { button, .. } => {
                    let button = name_button(button);
                    self.pressed.retain(|pressed| *pressed != button);
                    self.events.push_back(Event::Up { button, x, y });
                    self.set_cursor(conn, pointer, CursorIcon::Grab);
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let by = scrolled(&vertical);
                    if by != 0.0 {
                        self.events.push_back(Event::Scroll { by });
                    }
                }
            }
        }
    }
}

/// What a finger does is told as a mouse would: see `Finger`. When it goes she isn't told that the
/// pointer left, or a menu opened with it would close.
impl TouchHandler for State {
    fn down(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        _: u32,
        surface: WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        if self.is_ours(&surface) {
            if let Some(typing) = &mut self.typing {
                typing.clicked = Some(Instant::now());
            }
            self.finger.down(id, position, Instant::now());
        }
    }

    fn up(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch, _: u32, _: u32, id: i32) {
        self.events.extend(self.finger.up(id));
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        id: i32,
        position: (f64, f64),
    ) {
        self.events.extend(self.finger.moved(id, position));
    }

    fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch) {
        self.events.extend(self.finger.cancel());
    }

    fn shape(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: i32,
        _: f64,
        _: f64,
    ) {
    }

    fn orientation(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch, _: i32, _: f64) {}
}

/// She only ever reads the clipboard, and only when asked to paste. Nothing can be dropped on her.
impl DataDeviceHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        _: &WlSurface,
    ) {
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
}

impl DataOfferHandler for State {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

/// How far a turn of the wheel or two fingers scroll, in logical pixels.
fn scrolled(axis: &AxisScroll) -> f64 {
    // Wheels count steps, fine ones in parts of 120. Fingers move the text itself.
    if axis.value120 != 0 {
        f64::from(axis.value120) / 120.0 * WHEEL_STEP
    } else if axis.discrete != 0 {
        f64::from(axis.discrete) * WHEEL_STEP
    } else {
        axis.absolute
    }
}

/// Before version 4 there is only "always".
fn on_demand(layer: &LayerSurface) -> KeyboardInteractivity {
    match layer.kind() {
        SurfaceKind::Wlr(surface) if surface.version() < 4 => KeyboardInteractivity::Exclusive,
        _ => KeyboardInteractivity::OnDemand,
    }
}

impl KeyboardHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
        // Keys that are already down were meant for someone else.
        _: &[u32],
        _: &[Keysym],
    ) {
        let Some(typing) = &mut self.typing else { return };
        let Some(catcher) = &mut typing.catcher else { return };
        if catcher.layer.wl_surface() != surface {
            return;
        }
        typing.focused = true;
        if let Hold::Trying { got, .. } = &mut typing.hold {
            *got = true;
        }
        // Compositors that let her insist still try to go where the user clicks.
        if catcher.left && typing.hold == (Hold::Insisting { sure: true }) {
            // Its surface is gone before the compositor could say that it lost the keyboard.
            typing.catcher = None;
            typing.lose_focus();
            typing.hold = Hold::Settled;
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
    ) {
        if let Some(typing) = &mut self.typing
            && let Some(catcher) = &mut typing.catcher
            && catcher.layer.wl_surface() == surface
        {
            catcher.left = true;
            typing.lose_focus();
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        keyboard: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        let Some(typing) = self.typing.as_mut().filter(|typing| typing.focused) else {
            return;
        };
        // Modifiers don't stop another key from repeating.
        if !event.keysym.is_modifier_key() {
            let keys = meaning(event.keysym, event.utf8.as_deref(), event.raw_code, typing.mods);
            if keys == [Key::Paste] {
                typing.repeat.stop();
                self.ask_for_paste(keyboard);
                return;
            }
            typing.repeat.press(event.raw_code, &keys, Instant::now());
            self.events.extend(keys.into_iter().map(Event::Key));
        }
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if let Some(typing) = &self.typing {
            let keys = typing.repeat.again(event.raw_code);
            self.events.extend(keys.iter().copied().map(Event::Key));
        }
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if let Some(typing) = &mut self.typing {
            typing.repeat.release(event.raw_code);
        }
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        if let Some(typing) = &mut self.typing {
            let Modifiers { shift, ctrl, alt, logo, .. } = modifiers;
            typing.mods = Mods { shift, ctrl, alt, logo };
        }
    }

    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        info: RepeatInfo,
    ) {
        if let Some(typing) = &mut self.typing {
            let (rate, delay) = match info {
                RepeatInfo::Repeat { rate, delay } => (rate.get(), delay),
                RepeatInfo::Disable => (0, 0),
            };
            typing.repeat.set_pace(rate, Duration::from_millis(delay.into()));
        }
    }
}

fn name_button(code: u32) -> Button {
    match code {
        BTN_LEFT => Button::Left,
        BTN_RIGHT => Button::Right,
        _ => Button::Other,
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        handle: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            let cursor = self.compositor.create_surface(handle);
            let shm = self.shm.wl_shm().clone();
            let theme = ThemeSpec::System;
            match self.seats.get_pointer_with_theme::<_, ()>(handle, &seat, &shm, cursor, theme) {
                Ok(pointer) => self.pointers.push((seat, pointer)),
                Err(error) => eprintln!("sidekick: no pointer: {error}"),
            }
        } else if capability == Capability::Keyboard {
            self.listen(handle, seat);
        } else if capability == Capability::Touch {
            match self.seats.get_touch(handle, &seat) {
                Ok(touch) => self.touchscreens.push((seat, touch)),
                Err(error) => eprintln!("sidekick: no touchscreen: {error}"),
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            self.pointers.retain(|(owner, _)| *owner != seat);
            self.leave();
        } else if capability == Capability::Keyboard {
            self.stop_listening(&seat);
        } else if capability == Capability::Touch {
            self.no_more_touch(&seat);
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: WlSeat) {
        self.pointers.retain(|(owner, _)| *owner != seat);
        self.leave();
        self.stop_listening(&seat);
        self.no_more_touch(&seat);
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

/// For objects that send no events.
struct Quiet;

macro_rules! quiet {
    ($($object:ty),*) => {$(
        impl Dispatch2<$object, State> for Quiet {
            fn event(
                &self,
                _: &mut State,
                _: &$object,
                _: <$object as Proxy>::Event,
                _: &Connection,
                _: &QueueHandle<State>,
            ) {
            }
        }
    )*};
}
quiet!(WpFractionalScaleManagerV1, WpViewporter, WpViewport, ZwpTextInputManagerV3);

/// Comes back when the compositor has read what the catcher last asked for.
enum Heard {
    Asking,
    Insisting,
}

impl Dispatch2<WlCallback, State> for Heard {
    fn event(
        &self,
        state: &mut State,
        _: &WlCallback,
        _: wl_callback::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        let Some(typing) = &mut state.typing else { return };
        match (self, &mut typing.hold) {
            (Heard::Asking, Hold::Trying { until, .. }) => *until = Some(Instant::now() + TRY_FOR),
            (Heard::Insisting, Hold::Insisting { sure }) => {
                *sure = true;
                if let Some(catcher) = &mut typing.catcher {
                    catcher.left = false;
                }
            }
            // She has moved on since.
            _ => {}
        }
    }
}

/// The surface a fractional scale is for.
struct ScaleOf(WlSurface);

impl Dispatch2<WpFractionalScaleV1, State> for ScaleOf {
    fn event(
        &self,
        state: &mut State,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.scale_changed(&self.0, (f64::from(scale) / 120.0).max(0.25));
        }
    }
}

delegate_registry!(State);
delegate_dispatch2!(State);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insists_only_where_asking_is_not_enough() {
        let now = Instant::now();
        let (soon, late) = (now + TRY_FOR / 2, now + TRY_FOR);
        let trying = |got| Hold::Trying { got, until: Some(late) };
        let insisting = Hold::Insisting { sure: false };
        let unseen = Hold::Trying { got: false, until: None };
        assert_eq!(unseen.next(false, late), unseen, "the compositor is busy");
        assert_eq!(trying(false).next(false, soon), trying(false), "it may still come");
        assert_eq!(trying(false).next(false, late), insisting, "it never came");
        assert_eq!(trying(true).next(true, soon), trying(true));
        assert_eq!(trying(true).next(false, soon), insisting, "it was taken away at once");
        assert_eq!(trying(true).next(true, late), Hold::Settled);
        assert_eq!(Hold::Settled.next(false, late), Hold::Settled, "the user went elsewhere");
    }

    #[test]
    fn wheels_scroll_by_steps_and_fingers_by_pixels() {
        let step = |value120, discrete, absolute| {
            scrolled(&AxisScroll { value120, discrete, absolute, ..AxisScroll::default() })
        };
        assert_eq!(step(120, 0, 15.0), WHEEL_STEP);
        assert_eq!(step(-30, 0, -3.75), -WHEEL_STEP / 4.0);
        assert_eq!(step(0, -2, -30.0), -2.0 * WHEEL_STEP);
        assert_eq!(step(0, 0, 7.5), 7.5);
        assert_eq!(step(0, 0, 0.0), 0.0);
    }
}
