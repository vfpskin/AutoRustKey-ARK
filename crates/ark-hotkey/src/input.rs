//! `InputHook`: collecting keystrokes from the keyboard hook.
//!
//! The script describes each hook ([`Spec`]); [`start`] makes it active and
//! the hook thread calls [`on_key`] for every keystroke. What the script must
//! hear about (`OnKeyDown`, `OnKeyUp`, `OnChar`, the end) is queued as
//! [`Event`]s that the interpreter takes with [`take_events`]. Like AHK, the
//! hook started last hears each key first.
//!
//! Characters come from `ToUnicodeEx` with the layout of the foreground
//! window. A dead key is cleared from the system's buffer right away (by
//! translating it a second time) and replayed before the next key, so the
//! application still composes `´` + `e` = `é` itself.

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;

/// What one `InputHook` wants, as set from its options and properties.
/// Bits of `KeyOpt`, as in AHK. An end key may need Shift up or down.
const END_SHIFT: u8 = 1;
const END_PLAIN: u8 = 2;
const END: u8 = END_SHIFT | END_PLAIN;
const NOTIFY: u8 = 4;
const SUPPRESS: u8 = 8;
const VISIBLE: u8 = 16;
/// It types nothing for the hook (`+I`).
const NO_TEXT: u8 = 32;

/// `InputHook(options, endKeys, matchList)` and what its properties set.
#[derive(Clone, Debug)]
pub struct Spec {
    pub id: usize,
    /// `L`: end after this many characters; 0 collects no text.
    pub max_len: usize,
    /// Text keys reach the application (`V`, `VisibleText`).
    pub visible_text: bool,
    /// Keys that type nothing reach the application (`VisibleNonText`).
    pub visible_non_text: bool,
    /// `OnKeyDown` for every key that types nothing (`NotifyNonText`).
    pub notify_non_text: bool,
    /// `MinSendLevel`: what scripts send below it is not for this one.
    pub min_send_level: u32,
    /// `T`: ends by itself after this many seconds; 0 never does.
    pub timeout: f64,
    pub backspace_is_undo: bool,
    pub case_sensitive: bool,
    pub find_anywhere: bool,
    /// `M`: Ctrl+A gives its control character.
    modified: bool,
    /// `E`: the end keys of one character end by the character.
    end_chars: Option<Vec<u16>>,
    matches: Vec<String>,
    /// Flags by virtual key and by scan code.
    vks: [u8; 256],
    scs: [u8; 512],
}

impl Spec {
    pub fn new(id: usize, options: &str, end_keys: &str, matches: &str) -> Spec {
        let mut spec = Spec {
            id,
            max_len: 1023,
            visible_text: false,
            visible_non_text: true,
            notify_non_text: false,
            min_send_level: 0,
            timeout: 0.0,
            backspace_is_undo: true,
            case_sensitive: false,
            find_anywhere: false,
            modified: false,
            end_chars: None,
            matches: match_list(matches),
            vks: [0; 256],
            scs: [0; 512],
        };
        for (at, c) in options.char_indices() {
            let rest = options[at + c.len_utf8()..].trim_start();
            let digits = |dot: bool| {
                let end = rest.find(|d: char| !(d.is_ascii_digit() || dot && d == '.')).unwrap_or(rest.len());
                &rest[..end]
            };
            match c.to_ascii_uppercase() {
                'B' => spec.backspace_is_undo = false,
                'C' => spec.case_sensitive = true,
                'E' => spec.end_chars = Some(Vec::new()),
                'I' => spec.min_send_level = digits(false).parse::<u32>().unwrap_or(1) as u8 as u32,
                'L' => spec.max_len = digits(false).parse().unwrap_or(0),
                'M' => spec.modified = true,
                'T' => spec.timeout = digits(true).parse().unwrap_or(0.0),
                'V' => spec.visible_text = true,
                '*' => spec.find_anywhere = true,
                _ => {}
            }
        }
        spec.set_keys(end_keys, true, 0, END);
        spec
    }

    /// `KeyOpt(keys, options)`; the error is the option that is wrong.
    pub fn key_opt(&mut self, keys: &str, options: &str) -> Result<(), String> {
        let (mut add, mut remove, mut adding) = (0u8, 0u8, true);
        for (at, c) in options.char_indices() {
            let flag = match c.to_ascii_uppercase() {
                '+' | '-' => {
                    adding = c == '+';
                    continue;
                }
                ' ' | '\t' => continue,
                'Z' => {
                    (add, remove) = (0, u8::MAX);
                    continue;
                }
                'E' => END,
                'I' => NO_TEXT,
                'N' => NOTIFY,
                'S' => SUPPRESS,
                'V' => VISIBLE,
                _ => return Err(options[at..].to_string()),
            };
            if adding {
                add |= flag;
                remove |= match flag {
                    SUPPRESS => VISIBLE,
                    VISIBLE => SUPPRESS,
                    _ => 0,
                };
            } else {
                remove |= flag;
                add &= !flag;
            }
        }
        if keys.eq_ignore_ascii_case("{all}") {
            self.vks.iter_mut().chain(self.scs.iter_mut()).for_each(|f| *f = *f & !remove | add);
        } else {
            self.set_keys(keys, false, remove, add);
        }
        Ok(())
    }

    /// Flags for each key of a list: `a`, `{Enter}`, `{}}`.
    fn set_keys(&mut self, keys: &str, end_keys: bool, remove: u8, add: u8) {
        let mut rest = keys;
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            let mut name = c.to_string();
            if c == '}' {
                continue;
            }
            if c == '{' {
                let Some(end) = rest.find('}') else { continue };
                if end == 0 && !rest.starts_with("}}") {
                    continue;
                }
                let end = end.max(1);
                name = rest[..end].to_string();
                rest = &rest[end + 1..];
            }
            let mut one = name.chars();
            if let (Some(c), None) = (one.next(), one.next()) {
                let mut units = [0u16; 2];
                let units = c.encode_utf16(&mut units);
                if let (true, Some(chars)) = (end_keys, &mut self.end_chars) {
                    chars.extend_from_slice(units);
                    continue;
                }
                let scan = unsafe { ark_win::VkKeyScanW(units[0]) };
                if units.len() > 1 || scan == -1 {
                    continue;
                }
                let add = match add {
                    // The key of `!` ends it with Shift, that of `1` without.
                    END if end_keys && !c.is_alphabetic() => if scan & 0x100 != 0 { END_SHIFT } else { END_PLAIN },
                    add => add,
                };
                self.set_vk(scan as u16 & 0xFF, remove, add, false);
            } else if let Some(key) = crate::keys::key_from_name(&name) {
                let by_number = name.get(..2).is_some_and(|n| n.eq_ignore_ascii_case("vk"));
                // `{Enter}` and `{Left}` are not those of the numeric pad.
                let twin = matches!(key.vk, 0x0D | 0x21..=0x28 | 0x2D | 0x2E);
                match key.sc {
                    0 if twin && !by_number => self.set_sc(crate::keys::key_sc(key.vk), remove, add),
                    0 => self.set_vk(key.vk, remove, add, by_number),
                    sc => self.set_sc(sc, remove, add),
                }
            }
        }
    }

    fn set_vk(&mut self, vk: u16, remove: u8, add: u8, by_number: bool) {
        let Some(flags) = self.vks.get_mut(vk as usize) else { return };
        *flags = *flags & !remove | add;
        if remove != 0 && !by_number {
            self.set_sc(crate::keys::key_sc(vk), remove, 0);
        }
    }

    fn set_sc(&mut self, sc: u16, remove: u8, add: u8) {
        if let Some(flags) = self.scs.get_mut(sc as usize) {
            *flags = *flags & !remove | add;
        }
    }

    fn flags(&self, vk: u16, sc: u16) -> u8 {
        let of = |list: &[u8], at: u16| list.get(at as usize).copied().unwrap_or(0);
        of(&self.vks, vk) | of(&self.scs, sc)
    }

    /// The phrase of the list that `text` completes.
    fn matched(&self, text: &str) -> Option<&String> {
        let fold = |t: &str| if self.case_sensitive { t.to_string() } else { t.to_lowercase() };
        let text = fold(text);
        self.matches.iter().find(|m| if self.find_anywhere { text.contains(&fold(m)) } else { text == fold(m) })
    }
}

/// `ab,cd`: a comma that is part of a phrase is written twice.
fn match_list(list: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = list.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ',' && chars.next_if_eq(&',').is_none() {
            out.push(String::new());
        } else if let Some(last) = out.last_mut() {
            last.push(c);
        }
    }
    out.retain(|m| !m.is_empty());
    out
}

/// What the interpreter must run for a hook.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    KeyDown { id: usize, vk: u16, sc: u16 },
    KeyUp { id: usize, vk: u16, sc: u16 },
    Char { id: usize, text: String },
    /// The input ended, by itself or by `Stop`.
    End { id: usize },
}

/// What `Input`, `EndReason`, `EndKey`, `EndMods` and `Match` give.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    pub input: Vec<u16>,
    pub reason: &'static str,
    pub key: String,
    pub mods: String,
    pub matched: String,
}

struct Active {
    spec: Spec,
    /// The keys that typed something when they went down.
    typed: HashSet<(u16, u16)>,
    started: std::time::Instant,
}

static ACTIVE: Mutex<Vec<Active>> = Mutex::new(Vec::new());
static RESULTS: Mutex<BTreeMap<usize, Results>> = Mutex::new(BTreeMap::new());
/// Keys whose press a hook suppressed: their release is too.
static HIDDEN: Mutex<BTreeMap<(u16, u16), usize>> = Mutex::new(BTreeMap::new());
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
/// A dead key waiting for the next key: `(vk, sc, keyboard state)`.
/// An accent waiting for its letter: key, scan code and keyboard state.
pub(crate) type DeadKey = Option<(u16, u16, [u8; 256])>;

static DEAD: Mutex<DeadKey> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Make `spec` active (`Start`), or update it if it already is.
pub fn start(spec: Spec) {
    let mut active = lock(&ACTIVE);
    if let Some(a) = active.iter_mut().find(|a| a.spec.id == spec.id) {
        a.spec = spec;
        return;
    }
    lock(&RESULTS).insert(spec.id, Results::default());
    active.push(Active { spec, typed: HashSet::new(), started: std::time::Instant::now() });
}

pub fn results(id: usize) -> Results {
    lock(&RESULTS).get(&id).cloned().unwrap_or_default()
}

/// `EndReason` and the event of the end.
fn ended(id: usize, end: impl FnOnce(&mut Results)) {
    end(lock(&RESULTS).entry(id).or_default());
    lock(&EVENTS).push(Event::End { id });
}

/// The modifiers that are down, as `EndMods` writes them.
fn held_mods() -> String {
    let all = [(0xA2, "<^"), (0xA3, ">^"), (0xA4, "<!"), (0xA5, ">!"), (0xA0, "<+"), (0xA1, ">+"), (0x5B, "<#"), (0x5C, ">#")];
    all.iter().filter(|(vk, _)| crate::is_held(*vk)).map(|(_, m)| *m).collect()
}

/// New options for a hook that may be running (a property was set).
pub fn update(spec: Spec) {
    let mut active = lock(&ACTIVE);
    if let Some(a) = active.iter_mut().find(|a| a.spec.id == spec.id) {
        a.spec = spec;
    }
}

/// `Stop`: `true` if it was running.
pub fn stop(id: usize) -> bool {
    let mut active = lock(&ACTIVE);
    let before = active.len();
    active.retain(|a| a.spec.id != id);
    let was = active.len() != before;
    if was {
        ended(id, |r| r.reason = "Stopped");
    }
    was
}

pub fn in_progress(id: usize) -> bool {
    lock(&ACTIVE).iter().any(|a| a.spec.id == id)
}

/// Events queued since the last call, in the order they happened.
pub fn take_events() -> Vec<Event> {
    lock(&ACTIVE).retain(|a| {
        let expired = a.spec.timeout > 0.0 && a.started.elapsed().as_secs_f64() >= a.spec.timeout;
        if expired {
            ended(a.spec.id, |r| r.reason = "Timeout");
        }
        !expired
    });
    std::mem::take(&mut *lock(&EVENTS))
}

/// Keyboard state as the hook sees it: held modifiers and the lock toggles.
fn keyboard_state() -> [u8; 256] {
    let mut state = [0u8; 256];
    for vk in [0x10u16, 0x11, 0x12, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C] {
        if crate::is_held(vk) {
            state[vk as usize] = 0x80;
        }
    }
    for (side, both) in [(0xA0, 0x10), (0xA1, 0x10), (0xA2, 0x11), (0xA3, 0x11), (0xA4, 0x12), (0xA5, 0x12)] {
        if state[side] != 0 {
            state[both] = 0x80;
        }
    }
    for toggle in [0x14usize, 0x90, 0x91] {
        if unsafe { ark_win::GetKeyState(toggle as i32) } & 1 != 0 {
            state[toggle] |= 1;
        }
    }
    state
}

fn foreground_layout() -> isize {
    unsafe {
        let fg = ark_win::GetForegroundWindow();
        let thread = ark_win::GetWindowThreadProcessId(fg, std::ptr::null_mut());
        ark_win::GetKeyboardLayout(thread)
    }
}

/// `Some(n)`: translated, `n` units in `buf`; `None`: a dead key.
fn to_unicode(vk: u16, sc: u16, state: &[u8; 256], layout: isize, buf: &mut [u16; 8]) -> Option<usize> {
    let n = unsafe {
        ark_win::ToUnicodeEx(vk as u32, sc as u32, state.as_ptr(), buf.as_mut_ptr(), buf.len() as i32, 0, layout)
    };
    (n >= 0).then_some(n as usize)
}

/// Text a key press types, `None` when it types nothing. The caller keeps the
/// accent that waits for its letter.
pub(crate) fn typed_after(vk: u16, sc: u16, dead: &mut DeadKey) -> Result<Option<String>, ()> {
    let text = ark_win::from_utf16(&units_after(vk, sc, dead)?);
    // Ctrl+letter gives a control character: that is not text.
    Ok((!text.chars().all(|c| (c as u32) < 0x20 || c == '\u{7f}')).then_some(text))
}

/// What the key types, control characters too; `Err`: an accent that waits.
fn units_after(vk: u16, sc: u16, dead: &mut DeadKey) -> Result<Vec<u16>, ()> {
    // VK_PACKET: a character that a program sends as it is.
    if vk == 0xE7 {
        return Ok(vec![sc]);
    }
    let layout = foreground_layout();
    let state = keyboard_state();
    let mut buf = [0u16; 8];
    if let Some((dvk, dsc, dstate)) = dead.take() {
        // Put the dead key back, then the key composes with it (or not).
        let _ = to_unicode(dvk, dsc, &dstate, layout, &mut buf);
    }
    match to_unicode(vk, sc, &state, layout, &mut buf) {
        None => {
            // Dead key: clear it from the buffer, keep it for the next key.
            let _ = to_unicode(vk, sc, &state, layout, &mut buf);
            *dead = Some((vk, sc, state));
            Err(())
        }
        Some(n) => Ok(buf[..n].to_vec()),
    }
}

fn is_modifier(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Ctrl, Alt or Win are down, but not as AltGr: the key is no text.
fn is_command() -> bool {
    let [ctrl, alt] = [[0xA2, 0xA3], [0xA4, 0xA5]].map(|k| k.iter().any(|vk| crate::is_held(*vk)));
    let win = [0x5B, 0x5C].iter().any(|vk| crate::is_held(*vk));
    ctrl != alt || win && !(ctrl && alt)
}

/// Called by the hook thread for every keystroke that no hotkey took.
/// `true`: suppress it. The hook started last goes first.
pub fn on_key(vk: u16, sc: u16, up: bool, level: Option<u8>) -> bool {
    let mut active = lock(&ACTIVE);
    let hidden_by = if up { lock(&HIDDEN).remove(&(vk, sc)) } else { None };
    if active.is_empty() {
        return hidden_by.is_some();
    }
    let heard = |a: &Active| !level.is_some_and(|l| (l as u32) < a.spec.min_send_level);
    if up {
        for a in active.iter_mut().rev().filter(|a| heard(a)) {
            let (id, typed) = (a.spec.id, a.typed.remove(&(vk, sc)));
            if a.spec.flags(vk, sc) & NOTIFY != 0 || a.spec.notify_non_text && !typed {
                lock(&EVENTS).push(Event::KeyUp { id, vk, sc });
            }
            if hidden_by == Some(id) {
                break;
            }
        }
        return hidden_by.is_some();
    }
    let command = is_command();
    let shift = crate::is_held(0xA0) || crate::is_held(0xA1);
    // `None`: an accent that waits for its letter; it is text already.
    let units = if is_modifier(vk) || command && !active.iter().any(|a| a.spec.modified) {
        Some(Vec::new())
    } else {
        units_after(vk, sc, &mut lock(&DEAD)).ok()
    };
    let units = units.map(|u| match vk {
        0x08 => Vec::new(),
        _ => u.into_iter().map(|c| if c == 13 { 10 } else { c }).collect::<Vec<u16>>(),
    });
    let mut over: Option<usize> = None;
    let mut done: Vec<usize> = Vec::new();
    for a in active.iter_mut().rev().filter(|a| heard(a)) {
        let (id, spec) = (a.spec.id, &a.spec);
        let flags = spec.flags(vk, sc);
        let nothing = flags & NO_TEXT != 0 || command && !spec.modified;
        let units = if nothing { Some(&[][..]) } else { units.as_deref() };
        let is_text = units.is_none_or(|u| !u.is_empty());
        let units = units.unwrap_or_default();
        let toggles = matches!(vk, 0x14 | 0x90 | 0x91);
        let mut visible = match flags & (VISIBLE | SUPPRESS) {
            0 if is_modifier(vk) || toggles => true,
            0 if is_text => spec.visible_text,
            0 => spec.visible_non_text,
            set => set & VISIBLE != 0,
        };
        let ends = flags & if shift { END_SHIFT } else { END_PLAIN } != 0;
        if ends {
            // Only Shift gives the character of that key.
            let key = match flags & END {
                END_SHIFT => ark_win::from_utf16(units),
                _ => crate::keys::key_name(vk, sc),
            };
            done.push(id);
            ended(id, |r| (r.reason, r.key, r.mods) = ("EndKey", key, held_mods()));
        } else {
            if is_text {
                a.typed.insert((vk, sc));
            } else {
                a.typed.remove(&(vk, sc));
            }
            if vk == 0x08 && spec.backspace_is_undo && !command {
                lock(&RESULTS).entry(id).or_default().input.pop();
                if flags & (VISIBLE | SUPPRESS) == 0 {
                    visible = spec.visible_text;
                }
            }
            if flags & NOTIFY != 0 || spec.notify_non_text && !is_text {
                lock(&EVENTS).push(Event::KeyDown { id, vk, sc });
            }
            if !units.is_empty() && collect(spec, units) {
                done.push(id);
            }
        }
        if !visible {
            over = Some(id);
            break;
        }
    }
    active.retain(|a| !done.contains(&a.spec.id));
    if let Some(id) = over {
        lock(&HIDDEN).insert((vk, sc), id);
    }
    over.is_some()
}

/// Adds what a key typed; `true` if that ends the input.
fn collect(spec: &Spec, units: &[u16]) -> bool {
    let id = spec.id;
    let same = |a: u16, b: u16| {
        let low = |u: u16| char::from_u32(u as u32).map(|c| c.to_lowercase().to_string());
        a == b || !spec.case_sensitive && low(a).is_some() && low(a) == low(b)
    };
    if let Some(c) = units.iter().find(|u| spec.end_chars.iter().flatten().any(|e| same(*e, **u))) {
        let key = ark_win::from_utf16(&[*c]);
        ended(id, |r| (r.reason, r.key, r.mods) = ("EndKey", key, held_mods()));
        return true;
    }
    let heard = || lock(&EVENTS).push(Event::Char { id, text: ark_win::from_utf16(units) });
    if spec.max_len == 0 {
        heard();
        return false;
    }
    let input = {
        let mut results = lock(&RESULTS);
        let input = &mut results.entry(id).or_default().input;
        input.extend(units.iter().take(spec.max_len.saturating_sub(input.len())));
        input.clone()
    };
    if let Some(m) = spec.matched(&ark_win::from_utf16(&input)) {
        ended(id, |r| (r.reason, r.matched, r.mods) = ("Match", m.clone(), held_mods()));
        return true;
    }
    if input.len() >= spec.max_len {
        ended(id, |r| (r.reason, r.mods) = ("Max", held_mods()));
        return true;
    }
    heard();
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The running hooks are shared by the whole process: one test at a time.
    static HOOKS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn an_input_with_a_timeout_ends_by_itself() {
        let _one = HOOKS.lock().unwrap_or_else(|p| p.into_inner());
        start(Spec::new(9001, "T0.03", "", ""));
        start(Spec::new(9002, "", "", ""));
        take_events();
        assert!(in_progress(9001));
        std::thread::sleep(std::time::Duration::from_millis(60));
        take_events();
        assert!(!in_progress(9001) && in_progress(9002));
        stop(9002);
    }

    #[test]
    fn key_options_combine_with_the_hook_defaults() {
        let mut spec = Spec::new(1, "", "{F5}", "");
        spec.key_opt("{All}", "+N +S").unwrap();
        spec.key_opt("{Esc}", "-N +V").unwrap();
        let has = |vk: u16, flag: u8| spec.flags(vk, crate::keys::key_sc(vk)) & flag != 0;
        assert!(has(0x41, NOTIFY) && has(0x41, SUPPRESS));
        assert!(!has(0x1B, NOTIFY) && has(0x1B, VISIBLE));
        assert!(has(0x74, END) && !has(0x41, END));
        assert!(Spec::new(1, "", "", "").key_opt("a", "+Q").is_err());
    }

    #[test]
    fn notified_keys_are_queued_for_the_hook_started_last_first() {
        let _one = HOOKS.lock().unwrap_or_else(|p| p.into_inner());
        // A function key types nothing: no layout lookup is needed for it.
        let mut first = Spec::new(901, "V", "", "");
        first.key_opt("{F6}", "+N").unwrap();
        start(first);
        start(Spec { notify_non_text: true, ..Spec::new(902, "V", "", "") });
        assert!(!on_key(0x75, 0x40, false, None));
        on_key(0x75, 0x40, true, None);
        let events: Vec<Event> = take_events().into_iter().filter(|e| match e {
            Event::KeyDown { id, .. } | Event::KeyUp { id, .. } => *id >= 901,
            _ => false,
        }).collect();
        assert_eq!(
            events,
            vec![
                Event::KeyDown { id: 902, vk: 0x75, sc: 0x40 },
                Event::KeyDown { id: 901, vk: 0x75, sc: 0x40 },
                Event::KeyUp { id: 902, vk: 0x75, sc: 0x40 },
                Event::KeyUp { id: 901, vk: 0x75, sc: 0x40 },
            ]
        );
        assert!(stop(901) && stop(902));
        assert!(!in_progress(901));
    }
}
