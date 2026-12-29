//! Input injection: the Rust counterpart of AHK's SendInput path.
//!
//! `Send` uses the AHK v2 grammar: `^` Ctrl, `!` Alt, `+` Shift, `#` Win,
//! optional `<`/`>` for the left/right variant, `{Key}`, `{Key down}` and
//! `{Key up}`. A modifier applies to **the next key only** (`^ab` = Ctrl+a
//! and a plain `b`), which is exactly what AHK v2 documents.
//!
//! `~` is NOT a Send modifier (it is a hotkey prefix in AHK v2), so it is
//! typed literally. The same goes for `*`, `$` and `&`.
//!
//! Parsing is a pure function ([`parse_send`]) so the grammar can be unit
//! tested without injecting real keystrokes. Nothing here uses an API newer
//! than `SendInput`/`MapVirtualKeyW`: the whole path is Windows 7 safe.

use std::sync::atomic::{AtomicU8, Ordering};

use ark_win::{INPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput};

use crate::keys::{is_mouse, key_from_name, key_sc};

/// `MOUSEEVENTF_*` flags and data for a mouse "key". `None`: the release of a
/// wheel notch, which does not exist.
fn mouse_input(vk: u16, up: bool) -> Option<(u32, i32)> {
    let button = |down: u32, data: i32| Some((if up { down << 1 } else { down }, data));
    match vk {
        1 => button(0x0002, 0),
        2 => button(0x0008, 0),
        4 => button(0x0020, 0),
        5 => button(0x0080, 1),
        6 => button(0x0080, 2),
        _ if up => None,
        0x9C => Some((0x1000, -120)),
        0x9D => Some((0x1000, 120)),
        0x9E => Some((0x0800, -120)),
        0x9F => Some((0x0800, 120)),
        _ => None,
    }
}

fn inject(input: &INPUT) -> bool {
    unsafe { SendInput(1, input, std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// Press or release a virtual key (scancode resolved through the current layout).
/// `vk` and scan code of a `Key::code`.
fn split_code(code: u16) -> (u16, u16) {
    let vk = code & 0xFF;
    (vk, key_sc(vk) ^ (code & 0x100))
}

pub fn send_key(code: u16, up: bool) -> bool {
    let (vk, sc) = split_code(code);
    if is_mouse(vk) {
        if let Some((flags, data)) = mouse_input(vk, up) {
            ark_win::mouse_event(flags, data);
        }
        return true;
    }
    // Without the extended flag the arrows are those of the numpad, and with
    // NumLock on Windows releases Shift around them (`+{Down}`).
    const KEYEVENTF_EXTENDEDKEY: u32 = 1;
    let extended = if sc & 0x100 != 0 { KEYEVENTF_EXTENDEDKEY } else { 0 };
    let flags = if up { KEYEVENTF_KEYUP } else { 0 } | extended;
    inject(&INPUT::key(vk, sc & 0xFF, flags))
}

/// Type a single UTF-16 unit as a Unicode key event (layout independent).
fn send_unicode_unit(unit: u16, up: bool) -> bool {
    let flags = KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 };
    inject(&INPUT::key(0, unit, flags))
}

pub fn type_char(c: char) -> bool {
    let mut buf = [0u16; 2];
    let mut ok = true;
    for unit in c.encode_utf16(&mut buf) {
        ok &= send_unicode_unit(*unit, false);
        ok &= send_unicode_unit(*unit, true);
    }
    ok
}

/// The modifiers before a key: `+<^` of `+<^b`, and the rest.
pub fn split_modifiers(text: &str) -> (Vec<u16>, &str) {
    let mut keys = Vec::new();
    let mut side = 0;
    let mut rest = text;
    while let Some(c) = rest.chars().next().filter(|c| rest.len() > c.len_utf8() && (is_modifier(*c) || "<>".contains(*c))) {
        match c {
            '<' => side = 1,
            '>' => side = 2,
            _ => keys.push(modifier_vk(c, std::mem::take(&mut side))),
        }
        rest = &rest[1..];
    }
    (keys, rest)
}

fn is_modifier(c: char) -> bool {
    matches!(c, '^' | '!' | '+' | '#')
}

/// Virtual key of a modifier prefix. `side`: 0 generic, 1 left, 2 right.
fn modifier_vk(c: char, side: u8) -> u16 {
    match (c, side) {
        ('^', 1) => 0xA2, // VK_LCONTROL
        ('^', 2) => 0xA3, // VK_RCONTROL
        ('^', _) => 0x11, // VK_CONTROL
        ('!', 1) => 0xA4, // VK_LMENU
        ('!', 2) => 0xA5, // VK_RMENU
        ('!', _) => 0x12, // VK_MENU (Alt)
        ('+', 1) => 0xA0, // VK_LSHIFT
        ('+', 2) => 0xA1, // VK_RSHIFT
        ('+', _) => 0x10, // VK_SHIFT
        ('#', 1) => 0x5B, // VK_LWIN
        ('#', 2) => 0x5C, // VK_RWIN
        ('#', _) => 0x5B,
        _ => 0,
    }
}

/// Bits of a set of modifiers, left and right apart.
const LCTRL: u8 = 1;
const RCTRL: u8 = 2;
const LALT: u8 = 4;
const RALT: u8 = 8;
const LSHIFT: u8 = 16;
const RSHIFT: u8 = 32;
const LWIN: u8 = 64;
const RWIN: u8 = 128;
const CTRL: u8 = LCTRL | RCTRL;
const ALT: u8 = LALT | RALT;
const SHIFT: u8 = LSHIFT | RSHIFT;
const WIN: u8 = LWIN | RWIN;
const MODIFIERS: [(u8, u16, u16); 8] = [
    (LCTRL, 0xA2, 0x11),
    (RCTRL, 0xA3, 0x11),
    (LALT, 0xA4, 0x12),
    (RALT, 0xA5, 0x12),
    (LSHIFT, 0xA0, 0x10),
    (RSHIFT, 0xA1, 0x10),
    (LWIN, 0x5B, 0x5B),
    (RWIN, 0x5C, 0x5C),
];

/// The bit of a modifier key, 0 for any other; the generic ones are the left.
fn modifier_bit(vk: u16) -> u8 {
    MODIFIERS.iter().find(|(_, key, generic)| vk == *key || vk == *generic).map_or(0, |m| m.0)
}

/// Modifiers that the script left down with `{Ctrl down}`.
static PERSISTENT: AtomicU8 = AtomicU8::new(0);

/// How the script wants its keys and clicks sent.
#[derive(Clone, Copy)]
pub struct Settings {
    /// All at once with one `SendInput`; else one by one (`SendMode("Event")`).
    pub input: bool,
    /// `SetKeyDelay`, `SetMouseDelay`, `SetDefaultMouseSpeed`; -1 is no delay.
    pub key_delay: i32,
    pub key_duration: i32,
    pub mouse_delay: i32,
    pub speed: i32,
    /// Where the coordinates of `CoordMode("Mouse")` start.
    pub origin: (i32, i32),
}

const PLAIN: Settings = Settings { input: true, key_delay: -1, key_duration: -1, mouse_delay: -1, speed: 2, origin: (0, 0) };

thread_local! {
    static SETTINGS: std::cell::Cell<Settings> = const { std::cell::Cell::new(PLAIN) };
}

/// For the next keys and clicks of this thread.
pub fn configure(settings: Settings) {
    SETTINGS.with(|s| s.set(settings));
}

/// The mutexes with which AutoHotkey tells the others that it has a hook.
static HOOK_MARKS: std::sync::Mutex<[isize; 2]> = std::sync::Mutex::new([0; 2]);

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(security: *const u8, own: i32, name: *const u16) -> isize;
}

fn hook_mark(mouse: bool) -> (isize, bool) {
    let name = ark_win::wide(if mouse { "AHK Mouse" } else { "AHK Keybd" });
    let mark = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    (mark, unsafe { ark_win::GetLastError() } == 183) // ERROR_ALREADY_EXISTS
}

/// The hook of this program was put in or taken out.
pub(crate) fn mark_hook(mouse: bool, on: bool) {
    let mut marks = HOOK_MARKS.lock().unwrap_or_else(|p| p.into_inner());
    let mark = &mut marks[mouse as usize];
    if on && *mark == 0 {
        *mark = hook_mark(mouse).0;
    } else if !on && *mark != 0 {
        unsafe { ark_win::CloseHandle(std::mem::take(mark) as _) };
    }
}

/// Whether another script has a hook, which would let the user's keys in
/// between those of a `SendInput`.
fn another_hook(mouse: bool) -> bool {
    let mut marks = HOOK_MARKS.lock().unwrap_or_else(|p| p.into_inner());
    let mark = &mut marks[mouse as usize];
    if *mark != 0 {
        unsafe { ark_win::CloseHandle(*mark as _) };
    }
    let (new, exists) = hook_mark(mouse);
    if *mark != 0 {
        *mark = new;
    } else {
        unsafe { ark_win::CloseHandle(new as _) };
    }
    exists
}

fn wait(ms: i32) {
    if let Ok(ms) = u64::try_from(ms) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// Whether AltGr of `layout` is Ctrl+Alt.
fn has_alt_gr(layout: isize) -> bool {
    static KNOWN: std::sync::Mutex<(isize, bool)> = std::sync::Mutex::new((0, false));
    let mut known = KNOWN.lock().unwrap_or_else(|p| p.into_inner());
    if known.0 != layout {
        let found = (0x20..0x180u16).chain([0x20AC]).any(|c| {
            let key = unsafe { ark_win::VkKeyScanExW(c, layout) } as u16;
            key != 0xFFFF && key >> 8 & 6 == 6
        });
        *known = (layout, found);
    }
    known.1
}

/// The key of `layout` that types `c` and the modifiers it needs.
fn key_of(c: char, layout: isize) -> Option<(u16, u8)> {
    if c == '\n' {
        return Some((0x0D, 0));
    }
    let found = unsafe { ark_win::VkKeyScanExW(u16::try_from(c as u32).ok()?, layout) } as u16;
    let (vk, state) = (found & 0xFF, found >> 8);
    if found == 0xFFFF {
        // `^a` on a layout without Latin letters.
        return c.is_ascii_alphabetic().then(|| (c.to_ascii_uppercase() as u16, if c.is_ascii_uppercase() { LSHIFT } else { 0 }));
    }
    if state & 0x38 != 0 {
        return None;
    }
    let mut mods = match state & 6 {
        6 => RALT,
        2 => LCTRL,
        4 => LALT,
        _ => 0,
    };
    if state & 1 != 0 {
        mods |= LSHIFT;
    }
    Some((vk, mods))
}

/// `vk`, `sc` with 0x100 for the extended ones, and the modifiers of the name
/// between the braces.
fn key_named(name: &str, layout: isize) -> Option<(u16, u16, u8)> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return key_of(c, layout).map(|(vk, mods)| (vk, key_sc(vk), mods));
    }
    if let Some((vk, sc)) = crate::keys::parse_vk_sc(name) {
        return (vk != 0).then(|| (vk, if sc != 0 { sc } else { key_sc(vk) }, 0));
    }
    let (vk, sc) = split_code(key_from_name(name)?.code());
    Some((vk, sc, 0))
}

#[derive(Clone, Copy, PartialEq)]
enum Press {
    Down,
    Up,
    Both,
}

/// `Click`'s options: `X Y`, button, count, `Down`/`Up`, `Rel`.
#[derive(Debug, Clone, PartialEq)]
pub struct ClickSpec {
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// Virtual key of the button, or of the wheel.
    pub vk: u16,
    pub count: i32,
    pub down: bool,
    pub up: bool,
    pub relative: bool,
}

impl Default for ClickSpec {
    fn default() -> Self {
        ClickSpec { x: None, y: None, vk: 1, count: 1, down: false, up: false, relative: false }
    }
}

/// The virtual key of a button, `Left`, `R`, `WheelUp`, `X1`…
pub fn button(name: &str) -> Option<u16> {
    Some(match name.to_ascii_lowercase().as_str() {
        "left" | "l" => 1,
        "right" | "r" => 2,
        "middle" | "m" => 4,
        "x1" => 5,
        "x2" => 6,
        "wheelleft" | "wl" => 0x9C,
        "wheelright" | "wr" => 0x9D,
        "wheeldown" | "wd" => 0x9E,
        "wheelup" | "wu" => 0x9F,
        _ => return None,
    })
}

/// One number is the count; two, X and Y; three, X, Y and the count.
pub fn parse_click(text: &str) -> ClickSpec {
    let mut spec = ClickSpec::default();
    let mut nums = Vec::new();
    for word in text.split([' ', ',', '\t']).filter(|t| !t.is_empty()) {
        if let Ok(n) = word.parse::<f64>() {
            nums.push(n as i32);
        } else if let Some(vk) = button(word) {
            spec.vk = vk;
        } else {
            match word.to_ascii_lowercase().as_str() {
                "down" | "d" => spec.down = true,
                "up" | "u" => spec.up = true,
                "rel" | "relative" => spec.relative = true,
                _ => {}
            }
        }
    }
    match nums.as_slice() {
        [c] => spec.count = *c,
        [x, y] => (spec.x, spec.y) = (Some(*x), Some(*y)),
        [x, y, c, ..] => (spec.x, spec.y, spec.count) = (Some(*x), Some(*y), *c),
        _ => {}
    }
    spec
}

/// The window of a `ControlSend`: its keys go as messages, and the modifiers in
/// the keyboard state that its thread reads.
struct Target {
    hwnd: ark_win::HWND,
    own: u32,
    thread: u32,
    attached: bool,
    /// They have one keyboard state: attached now, or both of the script.
    shared: bool,
    before: [u8; 256],
    /// The state that its thread sees now.
    state: [u8; 256],
}

impl Target {
    /// Time to read what it has: the state is that of the moment it reads.
    fn settle() {
        wait(30);
    }

    fn set(&mut self, vk: u16, down: bool) {
        let generic = MODIFIERS.iter().find(|m| m.1 == vk).map_or(vk, |m| m.2);
        for key in [vk, generic] {
            self.state[key as usize] = if down { 0x80 } else { 0 };
        }
    }

    fn show(&self) {
        if self.shared {
            Target::settle();
            unsafe { ark_win::SetKeyboardState(self.state.as_ptr()) };
        }
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        if self.shared {
            Target::settle();
            unsafe { ark_win::SetKeyboardState(self.before.as_ptr()) };
        }
        if self.attached {
            unsafe { ark_win::AttachThreadInput(self.own, self.thread, 0) };
        }
    }
}

/// One `Send`, following the steps of AutoHotkey's.
struct Sender {
    set: Settings,
    target: Option<Target>,
    layout: isize,
    alt_gr: bool,
    /// Modifiers down, when they are not to be asked to Windows.
    mods: u8,
    /// Those that stay down between the keys.
    kept: u8,
    /// What goes in one `SendInput`.
    queue: Vec<INPUT>,
    /// Where the mouse will be.
    cursor: Option<(i32, i32)>,
    last: (u16, bool),
}

fn modifiers_now() -> u8 {
    MODIFIERS.iter().filter(|m| ark_win::key_down(m.1 as i32)).fold(0, |all, m| all | m.0)
}

impl Sender {
    fn new(target: Option<ark_win::HWND>, mouse: bool) -> Self {
        let mut set = SETTINGS.with(|s| s.get());
        if target.is_some() {
            set.input = false;
        } else if set.input && (another_hook(false) || mouse && another_hook(true)) {
            set.input = false;
            set.key_duration = if set.key_delay < 0 && set.key_duration < 0 { -1 } else { 0 };
            set.key_delay = -1;
        }
        let thread = unsafe { ark_win::GetWindowThreadProcessId(target.unwrap_or_else(|| ark_win::GetForegroundWindow()), std::ptr::null_mut()) };
        let layout = unsafe { ark_win::GetKeyboardLayout(thread) };
        let target = target.map(|hwnd| {
            let own = unsafe { ark_win::GetCurrentThreadId() };
            let attached = ark_win::script_thread::attach(own, thread);
            let mut before = [0u8; 256];
            unsafe { ark_win::GetKeyboardState(before.as_mut_ptr()) };
            Target { hwnd, own, thread, attached, shared: attached || ark_win::script_thread::together(own, thread), before, state: before }
        });
        Sender {
            set,
            mods: if target.is_some() { 0 } else { modifiers_now() },
            target,
            layout,
            alt_gr: has_alt_gr(layout),
            kept: 0,
            queue: Vec::new(),
            cursor: None,
            last: (0, false),
        }
    }

    fn put(&mut self, input: INPUT) {
        if self.set.input {
            self.queue.push(input);
        } else {
            inject(&input);
        }
    }

    fn flush(&mut self) {
        if !self.queue.is_empty() {
            unsafe { SendInput(self.queue.len() as u32, self.queue.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
            self.queue.clear();
        }
    }

    fn key_pause(&self) {
        if !self.set.input {
            wait(self.set.key_delay);
        }
    }

    fn change_pause(&self) {
        if !self.set.input {
            wait(self.set.key_duration);
        }
    }

    fn mouse_pause(&self) {
        if !self.set.input {
            wait(self.set.mouse_delay);
        }
    }

    fn now(&self) -> u8 {
        if self.set.input || self.target.is_some() { self.mods } else { modifiers_now() }
    }

    fn key(&mut self, vk: u16, sc: u16, press: Press) {
        if let Some(target) = &mut self.target {
            let lparam = 1 | (sc as isize & 0x1FF) << 16;
            let named = modifier_bit(vk) != 0;
            for (up, wanted) in [(false, press != Press::Up), (true, press != Press::Down)] {
                if !wanted {
                    continue;
                }
                if named && press != Press::Both {
                    target.set(vk, !up);
                    target.show();
                }
                let (msg, lparam) = if up { (0x101, lparam | 0xC000_0000u32 as isize) } else { (0x100, lparam) };
                unsafe { ark_win::PostMessageW(target.hwnd, msg, vk as usize, lparam) };
                if !up && press == Press::Both {
                    wait(self.set.key_duration);
                }
            }
            return;
        }
        let extended = (sc >> 8 & 1) as u32; // KEYEVENTF_EXTENDEDKEY
        let mut bit = modifier_bit(vk);
        if bit == RALT && self.alt_gr {
            bit |= LCTRL; // Windows adds it
        }
        if press != Press::Up {
            self.mods |= bit;
            self.put(INPUT::key(vk, sc & 0xFF, extended));
        }
        if press == Press::Both {
            self.change_pause();
        }
        if press != Press::Down {
            self.mods &= !bit;
            self.put(INPUT::key(vk, sc & 0xFF, extended | KEYEVENTF_KEYUP));
        }
        self.last = (vk, press == Press::Down);
    }

    fn modifier(&mut self, bit: u8, press: Press) {
        let vk = MODIFIERS.iter().find(|m| m.0 == bit).map_or(0, |m| m.1);
        self.key(vk, key_sc(vk), press);
    }

    fn mask(&mut self, press: Press) {
        let (vk, sc) = split_code(crate::mask_key());
        self.key(vk, sc, press);
    }

    /// Presses and releases what it takes to go from the modifiers down now to
    /// `new`. Win or Alt alone open Start or the menu bar: `mask_down` and
    /// `mask_up` put another key in between.
    fn change(&mut self, mut new: u8, mask_down: bool, mask_up: bool) {
        let mut now = self.now();
        if now == new {
            return;
        }
        if let Some(target) = &mut self.target {
            // AltGr is Ctrl and Alt for who asks the keyboard state.
            let shown = |mods: u8| if mods & RALT != 0 && self.alt_gr { mods | LCTRL } else { mods };
            for (bit, vk, _) in MODIFIERS {
                if (shown(now) ^ shown(new)) & bit != 0 {
                    target.set(vk, shown(new) & bit != 0);
                }
            }
            target.show();
            self.mods = new;
            return self.change_pause();
        }
        let no_ctrl = now & CTRL == 0;
        let ctrl_stays_up = new & CTRL == 0 && !(self.alt_gr && new & RALT != 0);
        let hide_down = mask_down && no_ctrl && ctrl_stays_up;
        let win_later = no_ctrl && now & (SHIFT | ALT) == 0 && new & (CTRL | SHIFT | ALT) != 0;
        let alt_later = no_ctrl && new & CTRL != 0;
        // Alt+Shift changes the language.
        let shift_first = alt_later || now & ALT == 0 && new & ALT != 0;

        for win in [LWIN, RWIN] {
            if now & !new & win != 0 {
                if !win_later {
                    if no_ctrl && mask_up {
                        self.mask(Press::Both);
                    }
                    self.modifier(win, Press::Up);
                }
            } else if new & !now & win != 0 {
                self.press_hidden(win, hide_down);
            }
        }
        if shift_first {
            self.release(now & !new & SHIFT);
        }
        if now & !new & LALT != 0 {
            if !alt_later {
                if no_ctrl && mask_up {
                    self.mask(Press::Both);
                }
                self.modifier(LALT, Press::Up);
            }
        } else if new & !now & LALT != 0 {
            self.press_hidden(LALT, hide_down);
        }
        if now & !new & RALT != 0 {
            if !alt_later || self.alt_gr {
                if self.alt_gr {
                    now &= !LCTRL;
                } else if no_ctrl && mask_up {
                    self.mask(Press::Both);
                }
                self.modifier(RALT, Press::Up);
            }
        } else if new & !now & RALT != 0 {
            if self.alt_gr {
                // Else Windows leaves Ctrl down when AltGr goes up.
                self.release(now & CTRL);
                now &= !RCTRL;
                self.modifier(RALT, Press::Down);
                now |= LCTRL;
                new |= LCTRL;
            } else {
                self.press_hidden(RALT, hide_down);
            }
        }
        for ctrl in [LCTRL, RCTRL] {
            if now & !new & ctrl != 0 {
                // AltGr needs it.
                if !(ctrl == LCTRL && self.alt_gr && new & RALT != 0) {
                    self.modifier(ctrl, Press::Up);
                }
            } else if new & !now & ctrl != 0 {
                self.modifier(ctrl, Press::Down);
            }
        }
        for shift in [LSHIFT, RSHIFT] {
            if now & !new & shift != 0 {
                if !shift_first {
                    self.modifier(shift, Press::Up);
                }
            } else if new & !now & shift != 0 {
                self.modifier(shift, Press::Down);
            }
        }
        if win_later {
            self.release(now & !new & WIN);
        }
        if alt_later {
            self.release(now & !new & if self.alt_gr { LALT } else { ALT });
        }
        self.change_pause();
    }

    fn release(&mut self, which: u8) {
        for (bit, ..) in MODIFIERS {
            if which & bit != 0 {
                self.modifier(bit, Press::Up);
            }
        }
    }

    fn press_hidden(&mut self, bit: u8, hide: bool) {
        if hide {
            self.mask(Press::Down);
        }
        self.modifier(bit, Press::Down);
        if hide {
            self.mask(Press::Up);
        }
    }

    /// `times` a key or a click with `mods` besides the ones that stay down.
    fn send_key(&mut self, (vk, sc): (u16, u16), mods: u8, press: Press, times: i32, click: Option<&ClickSpec>) {
        let plain = modifier_bit(vk) == 0;
        for _ in 0..times {
            if plain {
                self.change(mods | self.kept, false, true);
            }
            if is_mouse(vk) && self.target.is_none() {
                let one = ClickSpec { vk, count: 1, down: press == Press::Down, up: press == Press::Up, ..click.cloned().unwrap_or_default() };
                self.click(&one, self.set.speed);
            } else {
                self.key(vk, sc, press);
                self.key_pause();
            }
        }
        if plain {
            // Ctrl and Shift may serve for the next key.
            let now = self.now();
            let mut extra = now & !self.kept & (WIN | ALT);
            if extra & RALT != 0 && self.alt_gr {
                extra |= LCTRL & !self.kept; // goes up with it
            }
            if extra != 0 {
                self.change(now & !extra, true, false);
            }
        }
    }

    /// A character without a key.
    fn character(&mut self, c: char, mods: u8) {
        let mut buf = [0u16; 2];
        if let Some(target) = &self.target {
            for unit in c.encode_utf16(&mut buf) {
                unsafe { ark_win::PostMessageW(target.hwnd, 0x102, *unit as usize, 0) }; // WM_CHAR
            }
            return;
        }
        for unit in c.encode_utf16(&mut buf) {
            self.change(mods | self.kept, false, true);
            self.put(INPUT::key(0, *unit, KEYEVENTF_UNICODE));
            self.put(INPUT::key(0, *unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            self.key_pause();
        }
    }

    /// `{Asc 0225}`: Alt and the number on the numpad.
    fn alt_code(&mut self, digits: &str) {
        let Ok(n) = digits.trim().parse::<i32>() else { return };
        self.change(LALT, false, true);
        let zero = if digits.trim().starts_with('0') { "0" } else { "" };
        for d in format!("{zero}{n}").bytes().filter(u8::is_ascii_digit) {
            let vk = 0x60 + (d - b'0') as u16;
            self.key(vk, key_sc(vk), Press::Both);
        }
        self.key(0x12, key_sc(0x12), Press::Up);
        self.mods &= !LALT;
        self.key_pause();
    }

    fn mouse_event(&mut self, flags: u32, data: i32, (x, y): (i32, i32)) {
        self.put(INPUT::mouse(flags, data, x, y));
    }

    /// The flags and the place for the clicks that come after it.
    fn move_mouse(&mut self, x: i32, y: i32, speed: i32, relative: bool) -> (u32, (i32, i32)) {
        const MOVE: u32 = 0x8001; // MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE
        let (ox, oy) = if relative { self.cursor.unwrap_or_else(ark_win::cursor_pos) } else { self.set.origin };
        let (x, y) = (ox + x, oy + y);
        let size = [0, 1].map(|n| unsafe { ark_win::GetSystemMetrics(n) }.max(1) as i64);
        let units = |n: i32, size: i64| (65536 * n as i64 / size + if n < 0 { -1 } else { 1 }) as i32;
        let place = |(x, y): (i32, i32)| (units(x, size[0]), units(y, size[1]));
        let goal = place((x, y));
        if self.set.input {
            self.cursor = Some((x, y));
        }
        let speed = speed.clamp(0, 100);
        if self.set.input || speed == 0 {
            self.mouse_event(MOVE, 0, goal);
            self.mouse_pause();
            return (MOVE, goal);
        }
        let mut at = place(ark_win::cursor_pos());
        let step = |from: i32, to: i32| {
            let left = to - from;
            from + left.signum() * (left.abs() / speed).max(32).min(left.abs())
        };
        while at != goal {
            at = (step(at.0, goal.0), step(at.1, goal.1));
            self.mouse_event(MOVE, 0, at);
            self.mouse_pause();
        }
        (MOVE, goal)
    }

    /// The flags of a button that goes down (`up` moves them) and its data. The
    /// names are those of the user's hand.
    fn button_flags(vk: u16) -> (u32, i32) {
        let swapped = unsafe { ark_win::GetSystemMetrics(23) } != 0; // SM_SWAPBUTTON
        let vk = match vk {
            1 if swapped => 2,
            2 if swapped => 1,
            vk => vk,
        };
        mouse_input(vk, false).unwrap_or((0, 0))
    }

    fn click(&mut self, spec: &ClickSpec, speed: i32) {
        let (moved, at) = match (spec.x, spec.y) {
            (Some(x), Some(y)) => self.move_mouse(x, y, speed, spec.relative),
            _ => (0, (0, 0)),
        };
        if spec.count < 1 {
            return;
        }
        let (flags, data) = Sender::button_flags(spec.vk);
        if crate::keys::is_wheel(spec.vk) {
            return self.mouse_event(moved | flags, data * spec.count, at);
        }
        for _ in 0..spec.count {
            if !spec.up {
                self.mouse_event(moved | flags, data, at);
                self.mouse_pause();
            }
            if !spec.down {
                self.mouse_event(moved | flags << 1, data, at);
                self.mouse_pause();
            }
        }
    }

    /// `{…}`, without the braces.
    fn braced(&mut self, body: &str, mods: u8) {
        let lower = body.to_ascii_lowercase();
        if lower.starts_with("click") {
            let spec = parse_click(&body[5..]);
            if spec.count < 1 {
                if let (Some(x), Some(y)) = (spec.x, spec.y) {
                    self.move_mouse(x, y, self.set.speed, spec.relative);
                }
                return;
            }
            let press = if spec.down { Press::Down } else if spec.up { Press::Up } else { Press::Both };
            return self.send_key((spec.vk, 0), mods, press, spec.count, Some(&spec));
        }
        let (name, rest) = body.split_once([' ', '\t']).unwrap_or((body, ""));
        let word = rest.trim_start().to_ascii_lowercase();
        let mut lasting = false;
        let (press, times) = if word.starts_with("down") {
            lasting = !word[4..].starts_with("temp") && !word[4..].starts_with('r');
            (Press::Down, 1)
        } else if word == "up" {
            (Press::Up, 1)
        } else if word.is_empty() {
            (Press::Both, 1)
        } else {
            (Press::Both, leading_int(&word))
        };
        if times < 1 {
            return;
        }
        if let Some((vk, sc, own)) = key_named(name, self.layout) {
            let bit = modifier_bit(vk);
            if bit != 0 {
                self.hold(vk, bit, press, lasting);
            }
            return self.send_key((vk, sc), mods | own, press, times, None);
        }
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if press != Press::Up {
                for _ in 0..times {
                    self.character(c, mods);
                }
            }
        } else if let Some((vk, press)) = named_change(&lower) {
            self.hold(vk, modifier_bit(vk), press, press == Press::Down);
            self.change(self.kept, false, false);
            self.key(vk, key_sc(vk), press);
            self.key_pause();
        } else if let Some(digits) = lower.strip_prefix("asc ").filter(|_| self.target.is_none()) {
            self.alt_code(digits);
        } else if let Some(hex) = lower.strip_prefix("u+") {
            let end = hex.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(hex.len());
            if let Some(c) = u32::from_str_radix(&hex[..end], 16).ok().and_then(char::from_u32) {
                self.character(c, mods);
            }
        }
    }

    /// `{Shift down}` and `{Shift up}`: it counts for the keys that follow, and
    /// `lasting` for the next `Send` too.
    fn hold(&mut self, vk: u16, bit: u8, press: Press, lasting: bool) {
        if self.target.is_some() {
            return;
        }
        match press {
            Press::Down => {
                if lasting {
                    PERSISTENT.fetch_or(bit, Ordering::SeqCst);
                }
                self.kept |= bit;
            }
            Press::Up => {
                if bit & (ALT | WIN) != 0 && self.last == (vk, true) {
                    self.mask(Press::Both);
                }
                PERSISTENT.fetch_and(!bit, Ordering::SeqCst);
                self.kept &= !bit;
                if bit == RALT && self.alt_gr {
                    self.kept &= !LCTRL;
                }
            }
            Press::Both => {}
        }
    }

    fn text(&mut self, keys: &str, mut raw: Raw) {
        let mut rest = keys;
        let mut mods = 0;
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            if raw == Raw::No {
                let bit = match c {
                    '^' => LCTRL,
                    '+' => LSHIFT,
                    '!' => LALT,
                    '#' => LWIN,
                    '}' => continue,
                    '{' => {
                        let Some((body, after)) = braces(rest) else { continue };
                        rest = after;
                        let lower = body.to_ascii_lowercase();
                        if lower.starts_with("raw") {
                            raw = Raw::Keys;
                        } else if lower.starts_with("text") {
                            if lower[4..].trim().is_empty() {
                                raw = Raw::Text;
                            }
                        } else if !body.is_empty() {
                            self.braced(body, mods);
                        }
                        mods = 0;
                        continue;
                    }
                    _ => 0,
                };
                if bit != 0 {
                    // Left or right, one that stays down is enough.
                    if self.kept & (bit | bit << 1) == 0 {
                        mods |= bit;
                    }
                    continue;
                }
            }
            let key = if raw == Raw::Text {
                match c {
                    '\r' => {
                        rest = rest.strip_prefix('\n').unwrap_or(rest);
                        Some((0x0D, 0))
                    }
                    '\n' => Some((0x0D, 0)),
                    '\u{8}' => Some((8, 0)),
                    '\t' => Some((9, 0)),
                    _ => None,
                }
            } else {
                key_of(c, self.layout)
            };
            match key {
                Some((vk, own)) => self.send_key((vk, key_sc(vk)), mods | own, Press::Both, 1, None),
                None => self.character(c, mods),
            }
            mods = 0;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Raw {
    No,
    Keys,
    Text,
}

/// What is between a `{` already read and its `}`, and what follows; `{}}` is
/// a `}`. `None`: there is no `}`.
fn braces(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start_matches([' ', '\t']);
    let mut end = text.find('}')?;
    if end == 0 {
        let after = &text[1..];
        if after.starts_with('}') {
            end = 1;
        } else if after.starts_with([' ', '\t']) {
            // `{} down}`
            let word = after.trim_start().to_ascii_lowercase();
            if word.starts_with("down") || word.starts_with("up") {
                end = 1 + after.find('}')?;
            }
        }
    }
    Some((&text[..end], &text[end + 1..]))
}

/// `atoi`.
fn leading_int(text: &str) -> i32 {
    let end = text.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *i == 0 && "+-".contains(*c))).map_or(text.len(), |(i, _)| i);
    text[..end].parse().unwrap_or(0)
}

/// `{ShiftDown}`, `{CtrlUp}`…
fn named_change(name: &str) -> Option<(u16, Press)> {
    let (key, press) = if let Some(key) = name.strip_suffix("down") { (key, Press::Down) } else { (name.strip_suffix("up")?, Press::Up) };
    let vk = match key {
        "alt" => 0x12,
        "shift" => 0x10,
        "ctrl" | "control" => 0x11,
        "lwin" => 0x5B,
        "rwin" => 0x5C,
        _ => return None,
    };
    Some((vk, press))
}

/// The modifiers of `{Blind^+}`, which it lets go, and what follows. `None`:
/// it is not blind.
fn blind(keys: &str) -> Option<(u8, &str)> {
    let rest = keys.get(..6).filter(|w| w.eq_ignore_ascii_case("{Blind")).map(|_| &keys[6..])?;
    let (word, rest) = rest.split_once('}')?;
    let (mut out, mut side) = (0, CTRL | ALT | SHIFT | WIN);
    for c in word.chars() {
        let both = match c {
            '<' => { side = LCTRL | LALT | LSHIFT | LWIN; continue }
            '>' => { side = RCTRL | RALT | RSHIFT | RWIN; continue }
            '^' => CTRL,
            '!' => ALT,
            '+' => SHIFT,
            '#' => WIN,
            _ => 0,
        };
        out |= both & side;
        side = 0xFF;
    }
    Some((out, rest))
}

/// One at a time: what a hotstring types waits for the `Send` that triggered it.
static TYPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn typing() -> std::sync::MutexGuard<'static, ()> {
    TYPING.lock().unwrap_or_else(|p| p.into_inner())
}

/// `Send`; `raw` is how it starts: `SendText` takes everything as text.
pub fn send_text(keys: &str, text: bool) {
    let _turn = typing();
    type_text(keys, text);
}

/// What a hotstring does, in one go: erases, types and ends.
pub fn hotstring(hit: &crate::hotstring::Hit) {
    let _turn = typing();
    ark_win::set_send_level(hit.level);
    configure(Settings { input: hit.delay.is_none(), key_delay: hit.delay.unwrap_or(-1), ..PLAIN });
    let mut keys = if hit.erase > 0 { format!("{{BS {}}}", hit.erase) } else { String::new() };
    keys.push_str(&hit.text);
    if let Some(c) = hit.terminator {
        if !hit.text.starts_with("{Raw}") && !hit.text.starts_with("{Text}") {
            keys.push_str("{Raw}");
        }
        keys.push(c);
    }
    type_text(&keys, false);
}

/// The same for who already has `typing()`.
pub fn type_text(keys: &str, text: bool) {
    if keys.is_empty() {
        return;
    }
    let raw = if text { Raw::Text } else { Raw::No };
    let mut s = Sender::new(None, !text && keys.to_ascii_lowercase().contains("{click"));
    let now = modifiers_now();
    PERSISTENT.fetch_and(now, Ordering::SeqCst);
    s.kept = PERSISTENT.load(Ordering::SeqCst);
    // Held by the user, as far as can be known.
    let user = now & !s.kept;
    let blind = if text { None } else { blind(keys) };
    if let Some((out, _)) = blind {
        s.kept = now & !out;
    }
    s.text(blind.map_or(keys, |b| b.1), raw);
    let held = || MODIFIERS.iter().filter(|m| crate::hook::is_down(m.1)).fold(0, |all, m| all | m.0);
    let end = match blind {
        // Only what the user let go or pressed meanwhile, and what it left out.
        Some((out, _)) => {
            let phys = held();
            s.kept & !(user & !phys) | now & out & (phys | !user)
        }
        None => s.kept | user & held(),
    };
    s.change(end, true, true);
    s.flush();
}

/// `ControlSend` and, with `text`, `ControlSendText`: `hwnd` needs no focus.
pub fn control_send(hwnd: ark_win::HWND, keys: &str, text: bool) {
    let mut s = Sender::new(Some(hwnd), false);
    let keys = if text { keys } else { blind(keys).map_or(keys, |b| b.1) };
    s.text(keys, if text { Raw::Text } else { Raw::No });
    s.change(0, true, true);
}

/// `Click` and `MouseMove` (no clicks: only the movement).
pub fn click(spec: &ClickSpec, speed: Option<i32>) {
    let mut s = Sender::new(None, true);
    let speed = speed.unwrap_or(s.set.speed);
    s.click(spec, speed);
    s.flush();
}

/// `MouseClickDrag`.
pub fn drag(vk: u16, from: Option<(i32, i32)>, to: (i32, i32), speed: Option<i32>, relative: bool) {
    let mut s = Sender::new(None, true);
    let speed = speed.unwrap_or(s.set.speed);
    let (flags, data) = Sender::button_flags(vk);
    let (moved, at) = from.map_or((0, (0, 0)), |(x, y)| s.move_mouse(x, y, speed, relative));
    s.mouse_event(moved | flags, data, at);
    s.mouse_pause();
    let (moved, at) = s.move_mouse(to.0, to.1, speed, relative);
    s.mouse_pause();
    s.mouse_event(moved | flags << 1, data, at);
    s.mouse_pause();
    s.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[link(name = "user32")]
    extern "system" {
        fn LoadKeyboardLayoutW(id: *const u16, flags: u32) -> isize;
    }

    /// What a `Send` makes on a layout without AltGr: `41` a key down, `^41` up,
    /// `u` a character.
    fn events(keys: &str) -> String {
        let layout = unsafe { LoadKeyboardLayoutW(ark_win::wide("00000409").as_ptr(), 0x80) };
        let mut s = Sender {
            set: PLAIN,
            target: None,
            layout,
            alt_gr: false,
            mods: 0,
            kept: 0,
            queue: Vec::new(),
            cursor: None,
            last: (0, false),
        };
        s.text(keys, Raw::No);
        s.change(s.kept, true, true);
        let word = |i: &INPUT| {
            let k = unsafe { i.u.ki };
            let up = if k.dwFlags & KEYEVENTF_KEYUP != 0 { "^" } else { "" };
            if k.dwFlags & KEYEVENTF_UNICODE != 0 { format!("{up}u{:X}", k.wScan) } else { format!("{up}{:X}", k.wVk) }
        };
        s.queue.iter().map(word).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn keys_go_out_as_in_autohotkey() {
        for (keys, wanted) in [
            ("aB", "41 ^41 A0 42 ^42 ^A0"),
            // Shift stays down for the next key, Alt does not.
            ("ABc", "A0 41 ^41 42 ^42 ^A0 43 ^43"),
            ("^{a 2}", "A2 41 ^41 41 ^41 ^A2"),
            ("!f!g", "A4 46 ^46 ^A4 A4 47 ^47 ^A4"),
            ("+{Left}{Right}", "A0 25 ^25 ^A0 27 ^27"),
            ("{a down}{a up}{b 2}{c 0}", "41 ^41 42 ^42 42 ^42"),
            ("{Raw}a^", "41 ^41 A0 36 ^36 ^A0"),
            ("{Text}a", "u61 ^u61"),
            ("{U+4E2D}{漢}", "u4E2D ^u4E2D u6F22 ^u6F22"),
            ("{Asc 065}", "A4 60 ^60 66 ^66 65 ^65 ^12"),
            ("{vk41sc02}{Bogus}{}", "41 ^41"),
            ("{{}{}}", "A0 DB ^DB DD ^DD ^A0"),
            ("a{b", "41 ^41 42 ^42"),
            ("^+{Shift}", "10 ^10"),
        ] {
            assert_eq!(events(keys), wanted, "{keys}");
        }
    }

    #[test]
    fn click_options() {
        let spec = parse_click("10, 20 Right 2 Down Rel");
        assert_eq!(spec, ClickSpec { x: Some(10), y: Some(20), vk: 2, count: 2, down: true, up: false, relative: true });
        assert_eq!(parse_click("WU 3"), ClickSpec { vk: 0x9F, count: 3, ..ClickSpec::default() });
    }

    #[test]
    fn blind_leaves_out_modifiers() {
        assert_eq!(blind("{Blind}a"), Some((0, "a")));
        assert_eq!(blind("{blind<^+}a"), Some((LCTRL | SHIFT, "a")));
        assert_eq!(blind("a"), None);
    }

    #[test]
    fn mouse_keys_become_mouse_events() {
        assert_eq!(mouse_input(1, false), Some((0x0002, 0)));
        assert_eq!(mouse_input(1, true), Some((0x0004, 0)));
        assert_eq!(mouse_input(6, true), Some((0x0100, 2)));
        assert_eq!(mouse_input(0x9F, false), Some((0x0800, 120)));
        assert_eq!(mouse_input(0x9F, true), None);
    }
}
