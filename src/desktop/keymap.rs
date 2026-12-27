//! The keyboard layout as the X server has it, read with the XKB extension. Asking the server is
//! right for every way a layout can be set: by name, by hand, or by Wayland through XWayland,
//! which leaves the names on the root window at their defaults.

use anyhow::{Context, Result, ensure};
use x11rb::connection::Connection;
use x11rb::protocol::xkb::{
    BoolCtrl, ConnectionExt as _, EventType, ID, KTMapEntry, KeySymMap, KeyType, MapPart,
    NKNDetail, PerClientFlag, SelectEventsAux, SelectEventsAuxNewKeyboardNotify, VMod,
};
use x11rb::protocol::xproto::{KeyButMask, ModMask};
use xkbcommon::xkb::Keysym;

use super::keys::Mods;

const SHIFT: u8 = 1 << 0;
const LOCK: u8 = 1 << 1;
const CONTROL: u8 = 1 << 2;
const ALT: u8 = 1 << 3;
const LOGO: u8 = 1 << 6;

/// How a key acts when the layout in use has a higher number than the key has layouts.
const CLAMP: u8 = 0x40;
const REDIRECT: u8 = 0x80;

pub struct Keymap {
    first: u8,
    types: Vec<KeyType>,
    keys: Vec<KeySymMap>,
}

/// Makes the server tell this client the layout in use with every key, news about the keymap, and
/// held keys as presses without releases in between.
pub fn prepare(conn: &impl Connection) -> Result<()> {
    let core = ID::USE_CORE_KBD.into();
    ensure!(conn.xkb_use_extension(1, 0)?.reply()?.supported, "the X server has no XKB");
    let news = NKNDetail::KEYCODES;
    let details = SelectEventsAux::new().new_keyboard_notify(SelectEventsAuxNewKeyboardNotify {
        affect_new_keyboard: news,
        new_keyboard_details: news,
    });
    let parts = MapPart::KEY_TYPES | MapPart::KEY_SYMS;
    let none = EventType::from(0u16);
    conn.xkb_select_events(core, none, EventType::MAP_NOTIFY, parts, parts, &details)?;
    let held = PerClientFlag::DETECTABLE_AUTO_REPEAT;
    let no_controls = BoolCtrl::from(0u32);
    conn.xkb_per_client_flags(core, held, held, no_controls, no_controls, no_controls)?.reply()?;
    Ok(())
}

impl Keymap {
    pub fn read(conn: &impl Connection) -> Result<Keymap> {
        let parts = MapPart::KEY_TYPES | MapPart::KEY_SYMS;
        let (core, none, nothing) =
            (ID::USE_CORE_KBD.into(), MapPart::from(0u16), VMod::from(0u16));
        let map = conn
            .xkb_get_map(core, parts, none, 0, 0, 0, 0, 0, 0, 0, 0, nothing, 0, 0, 0, 0, 0, 0)?
            .reply()
            .context("the keymap")?;
        Ok(Keymap {
            first: map.first_key_sym,
            types: map.map.types_rtrn.unwrap_or_default(),
            keys: map.map.syms_rtrn.unwrap_or_default(),
        })
    }

    /// What a key says with these modifiers, in this layout: `state` is that of the key event.
    pub fn sym(&self, code: u8, state: KeyButMask) -> Keysym {
        self.find(code, u16::from(state)).unwrap_or(Keysym::NoSymbol)
    }

    fn find(&self, code: u8, state: u16) -> Option<Keysym> {
        let key = self.keys.get(usize::from(code.checked_sub(self.first)?))?;
        let count = usize::from(key.group_info & 0x0f);
        let mut group = usize::from(state >> 13 & 3);
        if count == 0 {
            return None;
        }
        if group >= count {
            group = match key.group_info & 0xc0 {
                CLAMP => count - 1,
                REDIRECT => usize::from(key.group_info >> 4 & 3),
                _ => group % count,
            };
            group = if group < count { group } else { 0 };
        }
        let kind = self.types.get(usize::from(*key.kt_index.get(group)?))?;
        let used = bits(kind.mods_mask);
        let active = state as u8 & used;
        let fits = |entry: &&KTMapEntry| entry.active && bits(entry.mods_mask) == active;
        let level = kind.map.iter().find(fits).map_or(0, |entry| usize::from(entry.level));
        let sym = Keysym::from(*key.syms.get(group * usize::from(key.width) + level)?);
        // Caps Lock also works on keys that don't care about it themselves.
        let raise = state as u8 & LOCK != 0 && used & LOCK == 0;
        Some(if raise { upper(sym) } else { sym })
    }
}

fn bits(mask: ModMask) -> u8 {
    u16::from(mask) as u8
}

fn upper(sym: Keysym) -> Keysym {
    let Some(letter) = sym.key_char().filter(|letter| letter.is_lowercase()) else { return sym };
    let mut upper = letter.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(one), None) => Keysym::from_char(one),
        _ => sym,
    }
}

pub fn mods(state: KeyButMask) -> Mods {
    let on = |mask: u8| u16::from(state) as u8 & mask != 0;
    Mods { shift: on(SHIFT), ctrl: on(CONTROL), alt: on(ALT), logo: on(LOGO) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVEL3: u8 = 1 << 7;

    fn kind(mask: u8, levels: &[(u8, u8)]) -> KeyType {
        let none = VMod::from(0u16);
        let entry = |&(mods, level): &(u8, u8)| KTMapEntry {
            active: true,
            mods_mask: mods.into(),
            level,
            mods_mods: mods.into(),
            mods_vmods: none,
        };
        KeyType {
            mods_mask: mask.into(),
            mods_mods: mask.into(),
            mods_vmods: none,
            num_levels: levels.len() as u8 + 1,
            has_preserve: false,
            map: levels.iter().map(entry).collect(),
            preserve: Vec::new(),
        }
    }

    fn key(kinds: [u8; 4], group_info: u8, width: u8, letters: &str) -> KeySymMap {
        let syms = letters.chars().map(|letter| Keysym::from_char(letter).raw()).collect();
        KeySymMap { kt_index: kinds, group_info, width, syms }
    }

    /// Latin and Nepali on two keys: 10 has both, 11 only the first.
    fn keymap(outside: u8) -> Keymap {
        let types = vec![
            kind(0, &[]),
            kind(SHIFT | LOCK, &[(SHIFT, 1), (LOCK, 1)]),
            kind(SHIFT | LEVEL3, &[(SHIFT, 1), (LEVEL3, 2), (SHIFT | LEVEL3, 3)]),
        ];
        let keys =
            vec![key([1, 2, 0, 0], 2, 4, "aA..ाआü्"), key([2, 0, 0, 0], 1 | outside, 4, "öÖ@~")];
        Keymap { first: 10, types, keys }
    }

    fn letter(map: &Keymap, code: u8, mods: u8, group: u16) -> Option<char> {
        map.sym(code, KeyButMask::from(u16::from(mods) | group << 13)).key_char()
    }

    #[test]
    fn modifiers_choose_the_level() {
        let map = keymap(0);
        assert_eq!(letter(&map, 10, 0, 0), Some('a'));
        assert_eq!(letter(&map, 10, SHIFT, 0), Some('A'));
        assert_eq!(letter(&map, 10, LOCK, 0), Some('A'));
        assert_eq!(letter(&map, 10, SHIFT | LOCK, 0), Some('a'));
        assert_eq!(letter(&map, 11, LEVEL3, 0), Some('@'));
        assert_eq!(letter(&map, 11, SHIFT | LEVEL3, 0), Some('~'));
        // Ctrl is no part of the key's levels.
        assert_eq!(letter(&map, 10, SHIFT | CONTROL, 0), Some('A'));
    }

    #[test]
    fn caps_lock_works_on_keys_that_ignore_it() {
        let map = keymap(0);
        assert_eq!(letter(&map, 11, LOCK, 0), Some('Ö'));
        assert_eq!(letter(&map, 11, SHIFT | LOCK, 0), Some('Ö'));
        assert_eq!(letter(&map, 11, LEVEL3 | LOCK, 0), Some('@'));
        assert_eq!(letter(&map, 10, LEVEL3 | LOCK, 1), Some('Ü'));
        assert_eq!(upper(Keysym::from_char('ß')), Keysym::from_char('ß'));
    }

    #[test]
    fn the_layout_in_use_counts() {
        let map = keymap(0);
        assert_eq!(letter(&map, 10, 0, 1), Some('ा'));
        assert_eq!(letter(&map, 10, SHIFT, 1), Some('आ'));
        // The key has only one layout: the number wraps, stops at the last, or goes where it says.
        for outside in [0, CLAMP, REDIRECT, REDIRECT | 0x30] {
            assert_eq!(letter(&keymap(outside), 11, 0, 1), Some('ö'), "{outside:#x}");
        }
    }

    #[test]
    fn unknown_keys_say_nothing() {
        let mut map = keymap(0);
        assert_eq!(map.sym(9, KeyButMask::from(0u16)), Keysym::NoSymbol);
        assert_eq!(map.sym(200, KeyButMask::from(0u16)), Keysym::NoSymbol);
        map.keys[0].group_info = 0;
        assert_eq!(map.sym(10, KeyButMask::from(0u16)), Keysym::NoSymbol);
        map.keys[1].syms.clear();
        assert_eq!(map.sym(11, KeyButMask::from(0u16)), Keysym::NoSymbol);
    }
}
