//! Key names, hotkey specs and the AHK-style hotkey grammar.
//!
//! Grammar (subset of AutoHotkey v2):
//!   spec := [prefix]* key
//!   prefix := '#' (Win) | '^' (Ctrl) | '!' (Alt) | '+' (Shift)
//!           | '*' (wildcard) | '~' (passthrough) | '$' (force hook)
//!           | '<' / '>' (left/right side of the next modifier or key)

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// `<^` and `>^`: the ones that must be of that side, as the bits of
    /// `Mods::BITS`.
    pub left: u8,
    pub right: u8,
}

impl Mods {
    pub fn any(&self) -> bool {
        self.ctrl || self.alt || self.shift || self.win
    }

    /// Bit and virtual keys (left, right) of Ctrl, Alt, Shift and Win.
    pub const BITS: [(u8, u16, u16); 4] = [(1, 0xA2, 0xA3), (2, 0xA4, 0xA5), (4, 0xA0, 0xA1), (8, 0x5B, 0x5C)];

    /// `<^!+#`, as in a script.
    fn written(&self) -> String {
        let mut out = String::new();
        for (((bit, ..), wanted), sign) in Self::BITS.iter().zip(self.wanted()).zip(['^', '!', '+', '#']) {
            if self.left & bit != 0 {
                out.push('<');
            }
            if self.right & bit != 0 {
                out.push('>');
            }
            if wanted {
                out.push(sign);
            }
        }
        out
    }

    fn wanted(&self) -> [bool; 4] {
        [self.ctrl, self.alt, self.shift, self.win]
    }

    /// Whether these are the keys held down, given by `down`. With `extra`,
    /// others may be held too.
    pub fn held(&self, extra: bool, down: impl Fn(u16) -> bool) -> bool {
        Self::BITS.iter().zip(self.wanted()).all(|((bit, l, r), wanted)| {
            let (l, r) = (down(*l), down(*r));
            let (left, right) = (self.left & bit != 0, self.right & bit != 0);
            match (wanted, left || right) {
                (false, _) => extra || !l && !r,
                (true, false) => l || r,
                (true, true) => (!left || l) && (!right || r) && (extra || left == l && right == r),
            }
        })
    }

    /// `<^`: only the one of that side.
    pub fn sided(&self) -> bool {
        self.left | self.right != 0
    }

    /// How many conditions they set: the one with more goes first.
    fn weight(&self) -> u32 {
        self.wanted().iter().map(|w| *w as u32 * 2).sum::<u32>() + self.left.count_ones() + self.right.count_ones()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub vk: u16,
    pub name: String,
    /// The only scan code it means; 0: whatever has that `vk`.
    pub sc: u16,
}

impl Key {
    /// Whether it is the key that Windows tells of.
    pub fn is(&self, vk: u16, sc: u16) -> bool {
        if self.sc != 0 { self.sc == sc } else { crate::key_matches(self.vk, vk) }
    }

    /// Its `vk` for `Send`, with 0x100 for the one of a pair that `key_sc`
    /// does not give: `NumpadUp`, `NumpadEnter`.
    pub fn code(&self) -> u16 {
        // `{vk26}` is that of the numeric pad.
        let plain = self.sc == 0 && matches!(self.vk, 0x21..=0x28 | 0x2D | 0x2E);
        let twin = self.sc != 0 && self.sc & 0x100 != key_sc(self.vk) & 0x100;
        self.vk | if plain || twin { 0x100 } else { 0 }
    }
}

/// The keys with a twin in the numeric pad: AHK tells them by scan code.
fn own_sc(name: &str) -> u16 {
    match name {
        "enter" | "return" => 0x1C,
        "numpadenter" => 0x11C,
        "home" => 0x147,
        "up" => 0x148,
        "pgup" => 0x149,
        "left" => 0x14B,
        "right" => 0x14D,
        "end" => 0x14F,
        "down" => 0x150,
        "pgdn" => 0x151,
        "insert" | "ins" => 0x152,
        "delete" | "del" => 0x153,
        "numpadhome" => 0x47,
        "numpadup" => 0x48,
        "numpadpgup" => 0x49,
        "numpadleft" => 0x4B,
        "numpadright" => 0x4D,
        "numpadend" => 0x4F,
        "numpaddown" => 0x50,
        "numpadpgdn" => 0x51,
        "numpadins" => 0x52,
        "numpaddel" => 0x53,
        _ => 0,
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub mods: Mods,
    pub key: Key,
    pub passthrough: bool,
    pub wildcard: bool,
    pub hook_only: bool,
    /// `~*Ctrl up::` — the hotkey fires when the key is released.
    pub up: bool,
    /// `a & b`: the key held first. `passthrough` is then about it.
    pub prefix: Option<Key>,
}

impl Hotkey {
    /// How it is written in a script: `^!F14`, `~a & b`.
    pub fn written(&self) -> String {
        let mut out = String::new();
        if self.passthrough {
            out.push('~');
        }
        if self.hook_only {
            out.push('$');
        }
        if self.wildcard {
            out.push('*');
        }
        out += &self.mods.written();
        if let Some(first) = &self.prefix {
            out += &format!("{} & ", first.name);
        }
        out += &self.key.name;
        if self.up {
            out += " up";
        }
        out
    }
}

/// Whether the key `vk` of a hotkey is the one that the hook reports: `Ctrl`
/// is either of the two.
pub fn key_matches(vk: u16, event: u16) -> bool {
    vk == event
        || match vk {
            0x10 => matches!(event, 0xA0 | 0xA1),
            0x11 => matches!(event, 0xA2 | 0xA3),
            0x12 => matches!(event, 0xA4 | 0xA5),
            _ => false,
        }
}

/// `Ctrl`, `Alt` or `Shift` without a side.
pub fn is_neutral(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12)
}

pub fn is_modifier(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

impl Hotkey {
    /// Whether they are the same hotkey: `~` and `$` do not count.
    pub fn same(&self, other: &Hotkey) -> bool {
        // By name: `Esc` and `Escape` are two.
        let name = |k: &Key| k.name.to_ascii_lowercase();
        let of = |h: &Hotkey| (name(&h.key), h.mods, h.up, h.wildcard, h.prefix.as_ref().map(name));
        of(self) == of(other)
    }

    /// One that Windows can watch for: a key and modifiers of either side.
    pub fn simple(&self) -> bool {
        !(self.hook_only || self.passthrough || self.wildcard || self.up || self.prefix.is_some() || self.mods.sided())
            && !self.uses_mouse()
            && !is_modifier(self.key.vk)
            && self.key.sc == 0
    }

    pub fn uses_mouse(&self) -> bool {
        is_mouse(self.key.vk) || self.prefix.as_ref().is_some_and(|k| is_mouse(k.vk))
    }

    /// The most precise goes first, `*` last.
    pub fn rank(&self) -> u32 {
        self.mods.weight() + if self.wildcard { 0 } else { 100 }
    }

    pub fn label(&self) -> String {
        let mut s = String::new();
        if self.wildcard {
            s.push('*');
        }
        if self.passthrough {
            s.push('~');
        }
        if self.hook_only {
            s.push('$');
        }
        if let Some(prefix) = &self.prefix {
            s.push_str(&format!("{} & ", prefix.name));
        }
        for ((bit, wanted), c) in [8, 1, 2, 4].into_iter().zip([self.mods.win, self.mods.ctrl, self.mods.alt, self.mods.shift]).zip(['#', '^', '!', '+']) {
            if self.mods.left & bit != 0 {
                s.push('<');
            }
            if self.mods.right & bit != 0 {
                s.push('>');
            }
            if wanted {
                s.push(c);
            }
        }
        s.push_str(&self.key.name);
        if self.up {
            s.push_str(" up");
        }
        s
    }
}

/// Key that types `c` unshifted in the active keyboard layout (`ñ`, `-`, `,`).
/// Characters that need Shift or AltGr are not keys of their own: `None`.
fn vk_from_layout(c: char) -> Option<u16> {
    let c = c.to_lowercase().next()?;
    let unit = u16::try_from(c as u32).ok()?;
    let scan = unsafe { ark_win::VkKeyScanW(unit) };
    (0..=0xFF).contains(&scan).then_some(scan as u16)
}

/// `vk41`, `sc01E`, `vk41sc01E` (hex, as in AHK): `(vk, sc)`, 0 when absent.
/// A lone `scNNN` gets its vk from the layout.
pub fn parse_vk_sc(name: &str) -> Option<(u16, u16)> {
    let lower = name.to_ascii_lowercase();
    let hex = |s: &str| u64::from_str_radix(s, 16).ok();
    let (vk, sc) = if let Some(rest) = lower.strip_prefix("vk") {
        match rest.split_once("sc") {
            Some((v, s)) => (hex(v)? as u8 as u16, hex(s)? as u16),
            None => (hex(rest)? as u8 as u16, 0),
        }
    } else if let Some(rest) = lower.strip_prefix("sc") {
        (0, hex(rest)? as u16)
    } else {
        return None;
    };
    let vk = if vk == 0 {
        // MAPVK_VSC_TO_VK_EX (3) tells left from right modifiers.
        let ext = if sc & 0x100 != 0 { 0xE000 } else { 0 };
        unsafe { ark_win::MapVirtualKeyW(((sc & 0xFF) | ext) as u32, 3) as u16 }
    } else {
        vk
    };
    Some((vk, sc))
}

/// AHK's name for a key (`GetKeyName`): `Enter`, `NumpadEnd`, `LControl`, and
/// for character keys the lowercase character of the active layout. A `sc`
/// of 0 means "any": the vk alone decides. "" when the key has no name.
pub fn key_name(vk: u16, sc: u16) -> String {
    // The numpad sends the navigation vks with NumLock off; the non-extended
    // scan code tells them apart (as AHK does).
    let numpad = match (sc, vk) {
        (0x11C, _) => Some("NumpadEnter"),
        (0x47, 0x24) => Some("NumpadHome"),
        (0x48, 0x26) => Some("NumpadUp"),
        (0x49, 0x21) => Some("NumpadPgUp"),
        (0x4B, 0x25) => Some("NumpadLeft"),
        (0x4C, 0x0C) => Some("NumpadClear"),
        (0x4D, 0x27) => Some("NumpadRight"),
        (0x4F, 0x23) => Some("NumpadEnd"),
        (0x50, 0x28) => Some("NumpadDown"),
        (0x51, 0x22) => Some("NumpadPgDn"),
        (0x52, 0x2D) => Some("NumpadIns"),
        (0x53, 0x2E) => Some("NumpadDel"),
        _ => None,
    };
    if let Some(name) = numpad {
        return name.into();
    }
    let fixed = match vk {
        0x01 => "LButton",
        0x02 => "RButton",
        0x03 => "CtrlBreak",
        0x04 => "MButton",
        0x05 => "XButton1",
        0x06 => "XButton2",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0C => "Clear",
        0x0D => "Enter",
        0x10 => "Shift",
        0x11 => "Control",
        0x12 => "Alt",
        0x13 => "Pause",
        0x14 => "CapsLock",
        0x1B => "Escape",
        0x20 => "Space",
        0x21 => "PgUp",
        0x22 => "PgDn",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x29 => "Select",
        0x2A => "Print",
        0x2B => "Execute",
        0x2C => "PrintScreen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x2F => "Help",
        0x5B => "LWin",
        0x5C => "RWin",
        0x5D => "AppsKey",
        0x5F => "Sleep",
        0x60..=0x69 => return format!("Numpad{}", vk - 0x60),
        0x6A => "NumpadMult",
        0x6B => "NumpadAdd",
        0x6C => "NumpadSep",
        0x6D => "NumpadSub",
        0x6E => "NumpadDot",
        0x6F => "NumpadDiv",
        0x70..=0x87 => return format!("F{}", vk - 0x6F),
        0x90 => "NumLock",
        0x91 => "ScrollLock",
        0xA0 => "LShift",
        0xA1 => "RShift",
        0xA2 => "LControl",
        0xA3 => "RControl",
        0xA4 => "LAlt",
        0xA5 => "RAlt",
        0xA6 => "Browser_Back",
        0xA7 => "Browser_Forward",
        0xA8 => "Browser_Refresh",
        0xA9 => "Browser_Stop",
        0xAA => "Browser_Search",
        0xAB => "Browser_Favorites",
        0xAC => "Browser_Home",
        0xAD => "Volume_Mute",
        0xAE => "Volume_Down",
        0xAF => "Volume_Up",
        0xB0 => "Media_Next",
        0xB1 => "Media_Prev",
        0xB2 => "Media_Stop",
        0xB3 => "Media_Play_Pause",
        0xB4 => "Launch_Mail",
        0xB5 => "Launch_Media",
        0xB6 => "Launch_App1",
        0xB7 => "Launch_App2",
        0x9C => "WheelLeft",
        0x9D => "WheelRight",
        0x9E => "WheelDown",
        0x9F => "WheelUp",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.into();
    }
    // Character keys: what the layout types, lowercase (MAPVK_VK_TO_CHAR).
    let ch = unsafe { ark_win::MapVirtualKeyW(vk as u32, 2) } & 0x7FFF_FFFF;
    match char::from_u32(ch) {
        Some(c) if ch != 0 => c.to_lowercase().collect(),
        _ => String::new(),
    }
}

/// Scan code of `vk` (`GetKeySC`), with 0x100 for extended keys.
pub fn key_sc(vk: u16) -> u16 {
    let sc = unsafe { ark_win::MapVirtualKeyW(vk as u32, 0) } as u16;
    let extended = matches!(
        vk,
        0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0x90 | 0xA3 | 0xA5 | 0xA6..=0xB7
    );
    if extended && sc != 0 { sc | 0x100 } else { sc }
}

/// Resolve a key name (case-insensitive) to a virtual-key code.
pub fn key_from_name(name: &str) -> Option<Key> {
    if let Some((vk, sc)) = parse_vk_sc(name) {
        // One or the other: `vk41sc01E` is only for `Send` and `GetKeyName`.
        let both = sc != 0 && !name.to_ascii_lowercase().starts_with("sc") || name.to_ascii_lowercase().rfind("sc") > Some(0);
        return (vk != 0 && !both).then(|| Key { vk, name: name.to_string(), sc });
    }
    let lower = name.to_ascii_lowercase();
    let vk = match lower.as_str() {
        // letters and digits
        s if s.len() == 1 => {
            let c = s.chars().next().unwrap();
            if c.is_ascii_alphabetic() {
                c.to_ascii_uppercase() as u16
            } else if c.is_ascii_digit() {
                c as u16
            } else {
                vk_from_layout(c)?
            }
        }
        // `ñ` and friends: one character, several bytes
        s if s.chars().count() == 1 => vk_from_layout(s.chars().next().unwrap())?,
        // function keys
        s if s.starts_with('f') && s.len() <= 3 => {
            let n: u16 = s[1..].parse().ok()?;
            if (1..=24).contains(&n) {
                0x70 + n - 1
            } else {
                return None;
            }
        }
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "escape" | "esc" => 0x1B,
        "backspace" | "bs" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pgup" => 0x21,
        "pgdn" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "capslock" => 0x14,
        "numlock" => 0x90,
        "scrolllock" => 0x91,
        "printscreen" => 0x2C,
        "pause" => 0x13,
        "appskey" => 0x5D,
        "lwin" => 0x5B,
        "rwin" => 0x5C,
        "lctrl" | "lcontrol" => 0xA2,
        "rctrl" | "rcontrol" => 0xA3,
        "lshift" => 0xA0,
        "rshift" => 0xA1,
        "lalt" => 0xA4,
        "ralt" => 0xA5,
        "ctrl" | "control" => 0x11,
        "shift" => 0x10,
        "alt" => 0x12,
        "lbutton" => 0x01,
        "rbutton" => 0x02,
        "mbutton" => 0x04,
        "xbutton1" => 0x05,
        "xbutton2" => 0x06,
        // Windows has no codes for the wheel: these are unused ones, as in AHK.
        "wheelleft" => 0x9C,
        "wheelright" => 0x9D,
        "wheeldown" => 0x9E,
        "wheelup" => 0x9F,
        "numpad0" => 0x60,
        "numpad1" => 0x61,
        "numpad2" => 0x62,
        "numpad3" => 0x63,
        "numpad4" => 0x64,
        "numpad5" => 0x65,
        "numpad6" => 0x66,
        "numpad7" => 0x67,
        "numpad8" => 0x68,
        "numpad9" => 0x69,
        "numpadmult" => 0x6A,
        "numpadadd" => 0x6B,
        "numpadsub" => 0x6D,
        "numpaddiv" => 0x6F,
        "numpaddot" => 0x6E,
        "numpadenter" => 0x0D,
        "numpadhome" => 0x24,
        "numpadend" => 0x23,
        "numpadpgup" => 0x21,
        "numpadpgdn" => 0x22,
        "numpadup" => 0x26,
        "numpaddown" => 0x28,
        "numpadleft" => 0x25,
        "numpadright" => 0x27,
        "numpadins" => 0x2D,
        "numpaddel" => 0x2E,
        "numpadclear" => 0x0C,
        "clear" => 0x0C,
        "sleep" => 0x5F,
        "ctrlbreak" => 0x03,
        "help" => 0x2F,
        "break" => 0x13,
        // multimedia and browser keys (same names as AHK)
        "browser_back" => 0xA6,
        "browser_forward" => 0xA7,
        "browser_refresh" => 0xA8,
        "browser_stop" => 0xA9,
        "browser_search" => 0xAA,
        "browser_favorites" => 0xAB,
        "browser_home" => 0xAC,
        "volume_mute" => 0xAD,
        "volume_down" => 0xAE,
        "volume_up" => 0xAF,
        "media_next" => 0xB0,
        "media_prev" => 0xB1,
        "media_stop" => 0xB2,
        "media_play_pause" => 0xB3,
        "launch_mail" => 0xB4,
        "launch_media" => 0xB5,
        "launch_app1" => 0xB6,
        "launch_app2" => 0xB7,
        _ => return None,
    };
    Some(Key {
        vk,
        name: name.to_string(),
        sc: own_sc(&lower),
    })
}

/// The wheel has no release: each notch is one press.
pub fn is_wheel(vk: u16) -> bool {
    (0x9C..=0x9F).contains(&vk)
}

/// Mouse button or wheel (3 is `VK_CANCEL`, a key).
pub fn is_mouse(vk: u16) -> bool {
    matches!(vk, 1 | 2 | 4 | 5 | 6) || is_wheel(vk)
}

/// Parse an AHK-style hotkey spec such as `^!t`, `#<Left`, `~*F1`, `$^Space`.
pub fn parse_hotkey(spec: &str) -> Result<Hotkey, String> {
    let invalid = || format!("Invalid hotkey.\n  Specifically: {spec}");
    let unknown = |name: &str| format!("Invalid key name.\n  Specifically: {name}");
    // A scan code that the layout does not use is a key too.
    let named = |name: &str| {
        let unused = || {
            let (0, sc @ 1..) = parse_vk_sc(name).filter(|_| !name.to_ascii_lowercase().starts_with("vk"))? else { return None };
            Some(Key { vk: 0, name: name.to_string(), sc })
        };
        key_from_name(name).or_else(unused)
    };
    // `Ctrl up`, `a & b up`: the trailing word marks a key-release hotkey.
    let (body, up) = match spec.trim().rsplit_once([' ', '\t']) {
        Some((head, tail)) if tail.eq_ignore_ascii_case("up") && !head.trim().is_empty() && !head.trim_end().ends_with(" &") => (head.trim(), true),
        _ => (spec.trim(), false),
    };
    let mut hotkey = Hotkey {
        mods: Mods::default(),
        key: Key { vk: 0, name: String::new(), sc: 0 },
        passthrough: false,
        wildcard: false,
        hook_only: false,
        up,
        prefix: None,
    };
    if let Some((first, second)) = body.split_once(" & ") {
        let first = first.trim();
        let tilde = first.strip_prefix('~');
        let second = second.trim();
        hotkey.passthrough = tilde.is_some();
        let (first, second) = (tilde.unwrap_or(first).trim(), second.strip_prefix('~').unwrap_or(second));
        hotkey.prefix = Some(named(first).ok_or_else(|| unknown(first))?);
        hotkey.key = named(second).ok_or_else(|| unknown(second))?;
        hotkey.wildcard = true;
        return Ok(hotkey);
    }
    let mut rest = body;
    let (mut left, mut right) = (false, false);
    loop {
        let mut chars = rest.chars();
        let Some(c) = chars.next() else {
            return Err(invalid());
        };
        // The last one is the key, even if it is a symbol: `^+` is Ctrl and `+`.
        if chars.as_str().is_empty() {
            break;
        }
        let bit = match c {
            '^' => 1,
            '!' => 2,
            '+' => 4,
            '#' => 8,
            _ => 0,
        };
        match c {
            '~' => hotkey.passthrough = true,
            '*' => hotkey.wildcard = true,
            '$' => hotkey.hook_only = true,
            '<' => left = true,
            '>' => right = true,
            '^' => hotkey.mods.ctrl = true,
            '!' => hotkey.mods.alt = true,
            '+' => hotkey.mods.shift = true,
            '#' => hotkey.mods.win = true,
            _ => break,
        }
        if bit != 0 {
            hotkey.mods.left |= if left { bit } else { 0 };
            hotkey.mods.right |= if right { bit } else { 0 };
            (left, right) = (false, false);
        }
        rest = chars.as_str();
    }
    hotkey.key = match (named(rest), key_that_types(rest)) {
        (Some(key), _) => key,
        // `?::` is the key that writes it, with what has to be held for that.
        (None, Some((key, state))) => {
            hotkey.mods.shift |= state & 1 != 0;
            hotkey.mods.ctrl |= state & 2 != 0;
            hotkey.mods.alt |= state & 4 != 0;
            key
        }
        _ => return Err(unknown(rest)),
    };
    Ok(hotkey)
}

/// The key that writes a character, and what to hold: 1 Shift, 2 Ctrl, 4 Alt.
pub fn key_that_types(text: &str) -> Option<(Key, u8)> {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return None };
    let scan = unsafe { ark_win::VkKeyScanW(u16::try_from(c as u32).ok()?) };
    (scan != -1).then(|| (Key { vk: scan as u16 & 0xFF, name: text.to_string(), sc: 0 }, (scan >> 8) as u8))
}

/// Map a virtual-key code to the character it types (US layout).
pub fn vk_to_char(vk: u16, shift: bool, caps: bool) -> Option<char> {
    let ch = match vk {
        0x41..=0x5A => {
            let c = (vk as u8) as char;
            if shift ^ caps {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            }
        }
        0x30..=0x39 => {
            if shift {
                ")!@#$%^&*(".chars().nth((vk - 0x30) as usize)?
            } else {
                char::from_u32(vk as u32)?
            }
        }
        0x60..=0x69 => char::from_u32(0x30 + (vk as u32 - 0x60))?,
        0x20 => ' ',
        0xBA => {
            if shift {
                ':'
            } else {
                ';'
            }
        }
        0xBB => {
            if shift {
                '+'
            } else {
                '='
            }
        }
        0xBC => {
            if shift {
                '<'
            } else {
                ','
            }
        }
        0xBD => {
            if shift {
                '_'
            } else {
                '-'
            }
        }
        0xBE => {
            if shift {
                '>'
            } else {
                '.'
            }
        }
        0xBF => {
            if shift {
                '?'
            } else {
                '/'
            }
        }
        0xC0 => {
            if shift {
                '~'
            } else {
                '`'
            }
        }
        0xDB => {
            if shift {
                '{'
            } else {
                '['
            }
        }
        0xDC => {
            if shift {
                '|'
            } else {
                '\\'
            }
        }
        0xDD => {
            if shift {
                '}'
            } else {
                ']'
            }
        }
        0xDE => {
            if shift {
                '"'
            } else {
                '\''
            }
        }
        _ => return None,
    };
    Some(ch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_hotkeys() {
        let hk = parse_hotkey("^!t").unwrap();
        assert!(hk.mods.ctrl && hk.mods.alt && !hk.mods.shift && !hk.mods.win);
        assert_eq!(hk.key.vk, 'T' as u16);

        let hk = parse_hotkey("~*F1").unwrap();
        assert!(hk.passthrough && hk.wildcard);
        assert_eq!(hk.key.vk, 0x70);

        let hk = parse_hotkey("#<Left").unwrap();
        assert!(hk.mods.win);
        assert_eq!(hk.key.vk, 0x25);

        assert!(parse_hotkey("^NoSuchKey").is_err());

        let hk = parse_hotkey("#LButton up").unwrap();
        assert!(hk.mods.win && hk.up && is_mouse(hk.key.vk) && !is_wheel(hk.key.vk));
        for name in ["WheelUp", "WheelDown", "WheelLeft", "WheelRight"] {
            assert!(is_wheel(key_from_name(name).unwrap().vk), "{name}");
        }
        assert!(!is_mouse(0x41) && !is_mouse(3));

        assert_eq!(parse_hotkey("^Volume_Up").unwrap().key.vk, 0xAF);
        assert_eq!(key_from_name("Media_Play_Pause").unwrap().vk, 0xB3);
        assert_eq!(key_from_name("Browser_Home").unwrap().vk, 0xAC);
        assert_eq!(key_from_name("Launch_App1").unwrap().vk, 0xB6);
    }

    #[test]
    fn layout_characters_are_keys() {
        // Which characters exist depends on the installed layout: compare with it.
        for c in ['ñ', 'Ñ', '-', ',', '?', '€'] {
            let lower = c.to_lowercase().next().unwrap();
            let scan = unsafe { ark_win::VkKeyScanW(lower as u16) };
            let expected = (0..=0xFF).contains(&scan).then_some(scan as u16);
            assert_eq!(key_from_name(&c.to_string()).map(|k| k.vk), expected, "{c}");
            // What needs Shift or AltGr is a hotkey too: that of its key.
            assert_eq!(parse_hotkey(&format!("#{c}")).is_ok(), scan != -1, "{c}");
        }
        assert!(parse_hotkey("#😀").is_err());
    }

    #[test]
    fn label_roundtrip() {
        let hk = parse_hotkey("^!t").unwrap();
        assert_eq!(hk.label(), "^!t");
    }
}
