//! From what the keyboard says to what it means in a line of text. Knows no window system.
//! Nothing in here may ever write a key anywhere.

use std::time::{Duration, Instant};

use xkbcommon::xkb::compose::{COMPILE_NO_FLAGS, FeedResult, STATE_NO_FLAGS, State, Status, Table};
use xkbcommon::xkb::{self, Keysym};

use super::Key;

/// The key that says "u" on a QWERTY keyboard, as the kernel numbers it.
const KEY_U: u32 = 22;
const KEY_V: u32 = 47;
/// Most characters of a pasted text: more than a question may have.
const MAX_PASTED: usize = 20_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

/// What a pressed key does. `text` is what it types in the user's layout, with dead keys and
/// Compose: None while such a sequence goes on. `code` is the kernel's number of the key.
pub fn meaning(sym: Keysym, text: Option<&str>, code: u32, mods: Mods) -> Vec<Key> {
    let Some(text) = text else { return Vec::new() };
    // Shortcuts of the desktop, or of nobody.
    if mods.alt || mods.logo {
        return Vec::new();
    }
    let named = match sym {
        Keysym::Return | Keysym::KP_Enter | Keysym::ISO_Enter if mods.shift || mods.ctrl => {
            Key::NewLine
        }
        Keysym::Return | Keysym::KP_Enter | Keysym::ISO_Enter => Key::Enter,
        Keysym::Escape => Key::Escape,
        Keysym::BackSpace if mods.ctrl => Key::BackWord,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete | Keysym::KP_Delete if mods.ctrl => Key::DeleteWord,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Left | Keysym::KP_Left if mods.ctrl => Key::WordLeft,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right if mods.ctrl => Key::WordRight,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        Keysym::Insert | Keysym::KP_Insert if mods.shift && !mods.ctrl => Key::Paste,
        Keysym::XF86_Paste => Key::Paste,
        _ if mods.ctrl && !mods.shift && is_letter(sym, code, 'u', KEY_U) => Key::ClearAll,
        // With Shift too, as in terminals.
        _ if mods.ctrl && is_letter(sym, code, 'v', KEY_V) => Key::Paste,
        _ if mods.ctrl => return Vec::new(),
        _ => return text.chars().filter(|c| !c.is_control()).map(Key::Char).collect(),
    };
    vec![named]
}

/// In a layout without Latin letters the key counts by its place.
fn is_letter(sym: Keysym, code: u32, letter: char, place: u32) -> bool {
    match sym.key_char() {
        Some(typed) if typed.is_ascii() => typed.eq_ignore_ascii_case(&letter),
        _ => code == place,
    }
}

/// The text of the clipboard, as if it were typed. Its line breaks never send it.
pub fn pasted(bytes: &[u8]) -> Vec<Key> {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    // A copied line often brings its end along.
    typed(text.trim_end_matches(['\n', '\r', '\0']))
}

/// A whole text at once.
pub fn typed(text: &str) -> Vec<Key> {
    text.chars()
        .filter_map(|c| match c {
            '\n' | '\r' => Some(Key::NewLine),
            '\t' => Some(Key::Char(' ')),
            _ if c.is_control() => None,
            _ => Some(Key::Char(c)),
        })
        .take(MAX_PASTED)
        .collect()
}

/// Dead keys and the Compose key. The Wayland toolkit brings its own.
pub struct Compose(Option<State>);

impl Compose {
    /// The user's own table, or the one of the language in use.
    pub fn open() -> Compose {
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .filter_map(std::env::var_os)
            .find(|value| !value.is_empty())
            .unwrap_or_else(|| "C".into());
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let table = Table::new_from_locale(&context, &locale, COMPILE_NO_FLAGS).ok();
        Compose(table.map(|table| State::new(&table, STATE_NO_FLAGS)))
    }

    /// What a pressed key types. None if it only began or went on with a sequence, or broke it.
    pub fn feed(&mut self, sym: Keysym) -> Option<String> {
        let plain = || Some(xkb::keysym_to_utf8(sym).trim_end_matches('\0').to_owned());
        let Some(state) = &mut self.0 else { return plain() };
        if state.feed(sym) == FeedResult::Ignored {
            return None;
        }
        match state.status() {
            Status::Nothing => plain(),
            Status::Composed => state.utf8(),
            Status::Composing | Status::Cancelled => None,
        }
    }

    pub fn reset(&mut self) {
        if let Some(state) = &mut self.0 {
            state.reset();
        }
    }
}

/// Repeats the key that is held down, where that is the app's work. The desktop says how fast.
#[derive(Debug)]
pub struct Repeat {
    /// How long to hold a key before it repeats, and how often then. None: never.
    pace: Option<(Duration, Duration)>,
    held: Option<Held>,
}

#[derive(Debug)]
struct Held {
    code: u32,
    keys: Vec<Key>,
    next: Option<Instant>,
}

impl Repeat {
    pub fn new() -> Repeat {
        // What X servers do, until the desktop says something else.
        Repeat { pace: Some((Duration::from_millis(600), Duration::from_millis(40))), held: None }
    }

    /// `rate` is in keys a second; 0 turns it off.
    pub fn set_pace(&mut self, rate: u32, delay: Duration) {
        self.pace = (rate > 0).then(|| (delay, Duration::from_secs(1) / rate));
        if self.pace.is_none()
            && let Some(held) = &mut self.held
        {
            held.next = None;
        }
    }

    /// The last key pressed repeats, if it does anything; the one before stops.
    pub fn press(&mut self, code: u32, keys: &[Key], now: Instant) {
        let next = self.pace.map(|(delay, _)| now + delay);
        self.held = (!keys.is_empty()).then(|| Held { code, keys: keys.to_vec(), next });
    }

    pub fn release(&mut self, code: u32) {
        self.held.take_if(|held| held.code == code);
    }

    pub fn stop(&mut self) {
        self.held = None;
    }

    /// When to call `take`. None while no key is down.
    pub fn due(&self) -> Option<Instant> {
        self.held.as_ref()?.next
    }

    /// What the held key does again now, if it is time for that. After a pause it does not catch
    /// up: nobody wants ten letters at once.
    pub fn take(&mut self, now: Instant) -> &[Key] {
        let Some((_, gap)) = self.pace else { return &[] };
        match &mut self.held {
            Some(Held { keys, next: Some(next), .. }) if *next <= now => {
                *next = if *next + gap > now { *next + gap } else { now + gap };
                keys
            }
            _ => &[],
        }
    }

    /// The desktop itself says that the held key repeats.
    pub fn again(&self, code: u32) -> &[Key] {
        self.held.as_ref().filter(|held| held.code == code).map_or(&[], |held| &held.keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, logo: false };
    const SHIFT: Mods = Mods { shift: true, ..NONE };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };

    fn press(sym: Keysym, mods: Mods) -> Vec<Key> {
        meaning(sym, Some(&xkb::keysym_to_utf8(sym)), 0, mods)
    }

    #[test]
    fn letters_of_any_script_are_typed() {
        assert_eq!(press(Keysym::a, NONE), [Key::Char('a')]);
        assert_eq!(press(Keysym::A, SHIFT), [Key::Char('A')]);
        assert_eq!(press(Keysym::from_char('क'), NONE), [Key::Char('क')]);
        assert_eq!(press(Keysym::KP_7, NONE), [Key::Char('7')]);
        assert_eq!(press(Keysym::space, NONE), [Key::Char(' ')]);
        // One key may type several characters.
        let two = [Key::Char('क'), Key::Char('्')];
        assert_eq!(meaning(Keysym::from_char('क'), Some("क्"), 0, NONE), two);
    }

    #[test]
    fn keys_without_a_meaning_do_nothing() {
        for sym in [Keysym::Tab, Keysym::F5, Keysym::Shift_L, Keysym::Insert, Keysym::Menu] {
            assert_eq!(press(sym, NONE), [], "{sym:?}");
        }
        // In the middle of a sequence even keys with a name only break it.
        assert_eq!(meaning(Keysym::BackSpace, None, 0, NONE), []);
        assert_eq!(meaning(Keysym::dead_acute, None, 0, NONE), []);
    }

    #[test]
    fn editing_keys_have_names() {
        for (sym, mods, key) in [
            (Keysym::Return, NONE, Key::Enter),
            (Keysym::KP_Enter, NONE, Key::Enter),
            (Keysym::Return, SHIFT, Key::NewLine),
            (Keysym::KP_Enter, CTRL, Key::NewLine),
            (Keysym::Escape, NONE, Key::Escape),
            (Keysym::BackSpace, SHIFT, Key::Backspace),
            (Keysym::BackSpace, CTRL, Key::BackWord),
            (Keysym::Delete, NONE, Key::Delete),
            (Keysym::KP_Delete, CTRL, Key::DeleteWord),
            (Keysym::Left, NONE, Key::Left),
            (Keysym::KP_Right, NONE, Key::Right),
            (Keysym::Left, CTRL, Key::WordLeft),
            (Keysym::Right, CTRL, Key::WordRight),
            (Keysym::KP_Home, NONE, Key::Home),
            (Keysym::Page_Down, NONE, Key::PageDown),
            (Keysym::u, CTRL, Key::ClearAll),
        ] {
            assert_eq!(press(sym, mods), [key], "{sym:?} {mods:?}");
        }
    }

    #[test]
    fn shortcuts_type_nothing() {
        let alt = Mods { alt: true, ..NONE };
        let logo = Mods { logo: true, ..NONE };
        let both = Mods { shift: true, ..CTRL };
        for (sym, mods) in [
            (Keysym::a, CTRL),
            (Keysym::a, alt),
            (Keysym::s, logo),
            (Keysym::Return, alt),
            (Keysym::u, both),
            (Keysym::u, Mods { ctrl: true, ..alt }),
        ] {
            assert_eq!(press(sym, mods), [], "{sym:?} {mods:?}");
        }
    }

    #[test]
    fn ctrl_u_works_in_every_layout() {
        let at = |sym, code| meaning(sym, Some(""), code, CTRL);
        assert_eq!(at(Keysym::from_char('ु'), KEY_U), [Key::ClearAll]);
        assert_eq!(at(Keysym::from_char('म'), KEY_U + 1), []);
        // On Dvorak the letter counts, not the place.
        assert_eq!(at(Keysym::g, KEY_U), []);
        assert_eq!(at(Keysym::u, 33), [Key::ClearAll]);
    }

    #[test]
    fn pasting_has_its_usual_keys() {
        let shift = Mods { shift: true, ..CTRL };
        for (sym, mods) in [
            (Keysym::v, CTRL),
            (Keysym::V, shift),
            (Keysym::Insert, SHIFT),
            (Keysym::XF86_Paste, NONE),
        ] {
            assert_eq!(press(sym, mods), [Key::Paste], "{sym:?} {mods:?}");
        }
        assert_eq!(meaning(Keysym::from_char('व'), Some(""), KEY_V, CTRL), [Key::Paste]);
        assert_eq!(press(Keysym::Insert, NONE), []);
        assert_eq!(press(Keysym::v, NONE), [Key::Char('v')]);
    }

    #[test]
    fn a_pasted_text_is_typed_but_never_sent() {
        let typed = |text: &str| pasted(text.as_bytes());
        let (a, b, line) = (Key::Char('a'), Key::Char('b'), Key::NewLine);
        assert_eq!(typed("a\r\nb\n"), [a, line, b]);
        assert_eq!(typed("\u{1b}a\tb\0"), [a, Key::Char(' '), b]);
        assert_eq!(pasted(b"a\xff"), [a, Key::Char('\u{fffd}')]);
        assert_eq!(typed("\n"), []);
        assert_eq!(typed(&"a".repeat(MAX_PASTED + 5)).len(), MAX_PASTED);
    }

    fn compose() -> Compose {
        let context = xkb::Context::new(xkb::CONTEXT_NO_DEFAULT_INCLUDES);
        let table = "<dead_acute> <e> : \"é\" eacute\n<Multi_key> <minus> <greater> : \"→\"\n";
        let table = Table::new_from_buffer(
            &context,
            table,
            "C.UTF-8",
            xkb::compose::FORMAT_TEXT_V1,
            COMPILE_NO_FLAGS,
        );
        Compose(Some(State::new(&table.unwrap(), STATE_NO_FLAGS)))
    }

    #[test]
    fn dead_keys_and_compose_make_one_letter() {
        let mut compose = compose();
        let mut feed = |sym| compose.feed(sym);
        assert_eq!(feed(Keysym::dead_acute), None);
        assert_eq!(feed(Keysym::Shift_L), None);
        assert_eq!(feed(Keysym::e).as_deref(), Some("é"));
        assert_eq!(feed(Keysym::e).as_deref(), Some("e"));
        assert_eq!(feed(Keysym::Multi_key), None);
        assert_eq!(feed(Keysym::minus), None);
        assert_eq!(feed(Keysym::greater).as_deref(), Some("→"));
        assert_eq!(feed(Keysym::Left).as_deref(), Some(""));
    }

    #[test]
    fn a_broken_sequence_leaves_nothing_behind() {
        let mut compose = compose();
        assert_eq!(compose.feed(Keysym::dead_acute), None);
        assert_eq!(compose.feed(Keysym::BackSpace), None);
        assert_eq!(compose.feed(Keysym::e).as_deref(), Some("e"));
        assert_eq!(compose.feed(Keysym::dead_acute), None);
        compose.reset();
        assert_eq!(compose.feed(Keysym::e).as_deref(), Some("e"));
        let mut without = Compose(None);
        assert_eq!(without.feed(Keysym::e).as_deref(), Some("e"));
    }

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_held_key_repeats_at_the_desktops_pace() {
        let start = Instant::now();
        let mut repeat = Repeat::new();
        repeat.set_pace(20, Duration::from_millis(300));
        assert_eq!(repeat.due(), None);
        repeat.press(30, &[Key::Char('a')], start);
        assert_eq!(repeat.due(), Some(after(start, 300)));
        assert_eq!(repeat.take(after(start, 299)), []);
        let mut count = 0;
        for ms in 0..=1000 {
            count += repeat.take(after(start, ms)).len();
        }
        assert_eq!(count, 15, "at 300, 350 and so on to 1000 ms");
    }

    #[test]
    fn repeating_stops_with_the_key() {
        let start = Instant::now();
        let mut repeat = Repeat::new();
        repeat.press(30, &[Key::Left], start);
        repeat.release(31);
        assert!(repeat.due().is_some());
        repeat.release(30);
        assert_eq!(repeat.due(), None);
        // The next key takes over, and one that does nothing ends it.
        repeat.press(30, &[Key::Left], start);
        repeat.press(31, &[Key::Right], start);
        repeat.release(30);
        assert_eq!(repeat.take(after(start, 5000)), [Key::Right]);
        repeat.press(32, &[], start);
        assert_eq!(repeat.due(), None);
        repeat.press(30, &[Key::Left], start);
        repeat.stop();
        assert_eq!(repeat.due(), None);
    }

    #[test]
    fn repeating_does_not_catch_up() {
        let start = Instant::now();
        let mut repeat = Repeat::new();
        repeat.press(30, &[Key::Left], start);
        assert_eq!(repeat.take(after(start, 60_000)), [Key::Left]);
        assert_eq!(repeat.take(after(start, 60_001)), []);
    }

    #[test]
    fn a_desktop_may_turn_repeating_off_or_do_it_itself() {
        let start = Instant::now();
        let mut repeat = Repeat::new();
        repeat.press(30, &[Key::Left], start);
        repeat.set_pace(0, Duration::ZERO);
        assert_eq!(repeat.due(), None);
        repeat.press(31, &[Key::Right], start);
        assert_eq!(repeat.due(), None);
        assert_eq!(repeat.again(31), [Key::Right]);
        assert_eq!(repeat.again(30), []);
    }
}
