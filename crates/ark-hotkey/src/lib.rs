//! Hotkey engine: table of hotkeys, event matching and hook orchestration.

pub mod alt_tab;
pub mod condition;
pub mod hook;
pub mod hotstring;
pub mod input;
pub mod keys;
pub mod send;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use condition::Condition;
use hotstring::{HotstringBuffer, HotstringDef};
use keys::{key_matches, Hotkey, Key};

/// Runtime switches shared between the hook thread and the script thread.
#[derive(Debug, Default)]
pub struct Flags {
    /// `Suspend` turns every hotkey/hotstring off without unloading the hook.
    pub suspended: AtomicBool,
    /// Variants disabled at runtime by `Hotkey(spec, "Off")`: the hotkey and
    /// the `HotIf` condition it was turned off under, as in AHK v2.
    disabled: Mutex<Vec<(Hotkey, Condition)>>,
    /// Hotkeys created at runtime by `Hotkey(spec, Function)`. They win over
    /// the ones written with `::`, like AHK replacing the action.
    dynamic: Mutex<Vec<Entry>>,
    /// Hotstrings created or switched at runtime by `Hotstring()`.
    hotstrings: Mutex<Vec<HotstringDef>>,
    /// The ones written with `::`, to know which exist.
    written: Mutex<(Vec<Entry>, Vec<HotstringDef>)>,
    /// `Hotstring("EndChars", s)`: what completes a hotstring; `None` is the
    /// list AHK starts with.
    end_chars: Mutex<Option<String>>,
    /// `Hotstring("Reset")`: what was typed until now does not count.
    pub forget_typed: AtomicBool,
    /// `Hotstring("MouseReset", false)`.
    pub ignore_mouse: AtomicBool,
}

/// What completes a hotstring unless the script changes it.
pub const END_CHARS: &str = "-()[]{}:;'\"/\\,.?!\n \t";

impl Flags {
    /// The hotkeys and hotstrings that the script has written with `::`.
    pub fn set_written(&self, hotkeys: &[Entry], hotstrings: &[HotstringDef]) {
        *self.written.lock().unwrap_or_else(|p| p.into_inner()) = (hotkeys.to_vec(), hotstrings.to_vec());
    }

    /// AHK looks again at which hotkeys work: `Suspend`, a new hotkey.
    pub fn settle(&self) {
        self.dynamic.lock().unwrap_or_else(|p| p.into_inner()).iter_mut().for_each(|e| e.late = false);
    }

    /// Whether any variant of the hotkey exists.
    pub fn has_key(&self, hotkey: &Hotkey) -> bool {
        self.written.lock().unwrap_or_else(|p| p.into_inner()).0.iter().any(|e| e.hotkey.same(hotkey))
            || self.dynamic.lock().unwrap_or_else(|p| p.into_inner()).iter().any(|e| e.hotkey.same(hotkey))
    }

    /// That variant of the hotkey, even turned off.
    pub fn entry(&self, hotkey: &Hotkey, condition: &Condition) -> Option<Entry> {
        let find = |list: &[Entry]| list.iter().find(|e| e.is_variant(hotkey, condition)).cloned();
        let dynamic = find(&self.dynamic.lock().unwrap_or_else(|p| p.into_inner()));
        dynamic.or_else(|| find(&self.written.lock().unwrap_or_else(|p| p.into_inner()).0))
    }

    /// The hotkeys as `ListHotkeys` shows them: type, whether it is off, name.
    pub fn list_hotkeys(&self) -> Vec<(&'static str, bool, String)> {
        let written = self.written.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
        let dynamic = self.dynamic.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let off = self.disabled.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut out: Vec<(&'static str, bool, String)> = Vec::new();
        for Entry { hotkey: h, condition: c, hook, .. } in written.into_iter().chain(dynamic) {
            let name = h.written();
            if out.iter().any(|(_, _, n)| *n == name) {
                continue;
            }
            let mouse = matches!(h.key.vk, 1 | 2 | 4..=6 | 0x9C..=0x9F);
            let by_hook = hook || h.passthrough || h.wildcard || h.hook_only || h.up || h.prefix.is_some() || !matches!(c, Condition::Always);
            let is_off = off.iter().any(|(o, oc)| o.same(&h) && condition::same_variant(oc, &c));
            out.push((if mouse { "m-hook" } else if by_hook { "k-hook" } else { "reg" }, is_off, name));
        }
        out
    }

    /// Whether that variant of the hotkey exists, even turned off.
    pub fn has_hotkey(&self, hotkey: &Hotkey, condition: &Condition) -> bool {
        self.entry(hotkey, condition).is_some()
    }

    pub fn has_hotstring(&self, def: &HotstringDef) -> bool {
        self.written.lock().unwrap_or_else(|p| p.into_inner()).1.iter().any(|d| d.same(def))
            || self.hotstrings.lock().unwrap_or_else(|p| p.into_inner()).iter().any(|d| d.same(def))
    }

    fn mouse_reset(&self) -> bool {
        !self.ignore_mouse.load(Ordering::Relaxed)
    }

    pub fn end_chars(&self) -> String {
        self.end_chars.lock().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_else(|| END_CHARS.into())
    }

    pub fn set_end_chars(&self, chars: String) {
        *self.end_chars.lock().unwrap_or_else(|p| p.into_inner()) = Some(chars);
    }

    /// `Hotstring(trigger, Replacement)`: adds it or replaces the one with
    /// the same trigger (also one written with `::`).
    pub fn register_hotstring(&self, def: HotstringDef) {
        let mut list = self.hotstrings.lock().unwrap_or_else(|p| p.into_inner());
        list.retain(|d| !d.same(&def));
        list.push(def);
    }

    /// Copy of the runtime hotstrings (for tests and `--check`-like reports).
    pub fn runtime_hotstrings(&self) -> Vec<HotstringDef> {
        self.hotstrings.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// `Hotstring(trigger, , "On" | "Off" | "Toggle")`: `state` is `None` to
    /// toggle. A `::` hotstring is turned off with a disabled stand-in.
    pub fn set_hotstring_state(&self, def: HotstringDef, state: Option<bool>) {
        let mut list = self.hotstrings.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = list.iter().position(|d| d.same(&def)) {
            let on = state.unwrap_or(!list[i].enabled);
            if on && list[i].is_shadow() {
                list.remove(i);
            } else {
                list[i].enabled = on;
            }
        } else if state != Some(true) {
            let mut shadow = HotstringDef { replacement: String::new(), action: None, ..def };
            shadow.enabled = false;
            list.push(shadow);
        }
    }

    /// Adds a hotkey at runtime, or changes the action of one added before.
    pub fn register(&self, entry: Entry) {
        if entry.hotkey.uses_mouse() {
            hook::want_mouse();
        }
        let mut list = self.dynamic.lock().unwrap_or_else(|p| p.into_inner());
        let new = &entry.hotkey;
        list.retain(|e| !e.is_variant(new, &entry.condition));
        list.push(entry);
    }

    /// Turns off the variant of `hotkey` that has `condition` (`Always` is the
    /// one outside any `HotIf`); the others keep working.
    pub fn disable(&self, hotkey: &Hotkey, condition: &Condition) {
        if !self.is_disabled(hotkey, condition) {
            let mut list = self.disabled.lock().unwrap_or_else(|p| p.into_inner());
            list.push((hotkey.clone(), condition.clone()));
        }
    }

    pub fn enable(&self, hotkey: &Hotkey, condition: &Condition) {
        let mut list = self.disabled.lock().unwrap_or_else(|p| p.into_inner());
        list.retain(|(h, c)| !(h.same(hotkey) && condition::same_variant(c, condition)));
    }

    pub fn is_disabled(&self, hotkey: &Hotkey, condition: &Condition) -> bool {
        let list = self.disabled.lock().unwrap_or_else(|p| p.into_inner());
        list.iter().any(|(h, c)| h.same(hotkey) && condition::same_variant(c, condition))
    }
}

/// One hotkey definition coming from a script.
#[derive(Debug, Clone)]
pub struct Entry {
    pub hotkey: Hotkey,
    /// Index of the action (the script body) to run.
    pub action: usize,
    /// `Some(key)` for a remap such as `a::b`.
    pub remap: Option<Key>,
    /// `a::+b`: modifiers held while the target goes down.
    pub remap_mods: Vec<u16>,
    /// `a::?`: those that the character needs, also while it goes up.
    pub remap_typed: Vec<u16>,
    /// `x::AltTab` and the like: there is nothing else to run.
    pub alt_tab: Option<alt_tab::AltTab>,
    /// `#UseHook`: Windows does not get to know this hotkey.
    pub hook: bool,
    /// `#HotIf` condition; `Always` when unconditional.
    pub condition: Condition,
    /// `#SuspendExempt`: this hotkey keeps firing while `Suspend` is on.
    pub exempt: bool,
    /// `Hotkey(name, , "S")` while suspended: exempt from the next `settle`.
    pub late: bool,
    /// `#InputLevel`: only what a script sends with a higher `SendLevel` fires it.
    pub level: u8,
}

impl Entry {
    fn is_variant(&self, hotkey: &Hotkey, condition: &Condition) -> bool {
        self.hotkey.same(hotkey) && condition::same_variant(&self.condition, condition)
    }

    pub fn new(hotkey: Hotkey, action: usize) -> Self {
        Entry {
            hotkey,
            action,
            remap: None,
            remap_mods: Vec::new(),
            remap_typed: Vec::new(),
            hook: false,
            condition: Condition::Always,
            exempt: false,
            late: false,
            alt_tab: None,
            level: 0,
        }
    }

    pub fn remap(hotkey: Hotkey, target: Key) -> Self {
        Entry {
            hotkey,
            action: usize::MAX,
            remap: Some(target),
            remap_mods: Vec::new(),
            remap_typed: Vec::new(),
            hook: true,
            condition: Condition::Always,
            exempt: false,
            late: false,
            alt_tab: None,
            level: 0,
        }
    }

    pub fn with_condition(mut self, condition: Condition) -> Self {
        self.condition = condition;
        self
    }

    pub fn with_mods(mut self, mods: Vec<u16>, typed: Vec<u16>) -> Self {
        self.remap_mods = mods;
        self.remap_typed = typed;
        self
    }

    pub fn with_hook(mut self, hook: bool) -> Self {
        self.hook |= hook;
        self
    }

    pub fn with_level(mut self, level: u8) -> Self {
        self.level = level;
        self
    }

    pub fn with_exempt(mut self, exempt: bool) -> Self {
        self.exempt = exempt;
        self
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing matched: forward the event.
    Pass,
    /// The event belongs to us but triggers nothing (key-up of a swallowed key).
    Swallow,
    /// Run the script body; `suppress` tells whether the app sees the key.
    Run { action: usize, suppress: bool },
    /// The same for a hotkey that AHK leaves to Windows (`RegisterHotKey`): no
    /// other key covers up its Alt or Win.
    Registered { action: usize },
    /// Send the remap target instead of the original key.
    Remap { key: Key, up: bool, level: u8, mods: Vec<u16> },
    /// Keys of `x::AltTab`.
    Keys { keys: alt_tab::Keys, suppress: bool },
    /// A hotstring completed: erase, type the replacement, re-send the terminator.
    Hotstring(hotstring::Hit),
}

/// A key held down that a hotkey uses.
#[derive(Default)]
struct Held {
    /// The application did not see it go down: it will not see it go up.
    swallowed: bool,
    /// Target of a remap, with its level.
    remap: Option<(Key, u8, Vec<u16>)>,
    /// What `x up::` runs when it is released.
    up: Option<usize>,
    /// What it runs when it is released, if no other key was pressed since:
    /// that of a key that is also the first of `a & b`.
    alone: Option<usize>,
    /// It is the first of `a & b::AltTab`.
    put: alt_tab::Put,
}

pub struct Engine {
    entries: Vec<Entry>,
    /// By key and scan code.
    down: HashMap<(u16, u16), Held>,
    hotstrings: HotstringBuffer,
    /// Accent waiting for its letter.
    dead: input::DeadKey,
    /// Window where the text of the hotstrings is being typed.
    window: isize,
    /// The list of windows of Alt+Tab, opened by `AltTabMenu` or the like.
    alt_tab_menu: bool,
    flags: Arc<Flags>,
}

impl Engine {
    pub fn new(entries: Vec<Entry>) -> Self {
        Engine::with_hotstrings(entries, Vec::new())
    }

    pub fn with_hotstrings(entries: Vec<Entry>, defs: Vec<HotstringDef>) -> Self {
        Engine {
            entries,
            down: HashMap::new(),
            hotstrings: HotstringBuffer::new(defs),
            dead: None,
            window: 0,
            alt_tab_menu: false,
            flags: Arc::new(Flags::default()),
        }
    }

    /// Share the suspend flag with the script thread.
    pub fn share_flags(mut self, flags: Arc<Flags>) -> Self {
        self.flags = flags;
        self
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn handle(&mut self, ev: &hook::KeyEvent) -> Outcome {
        let flags = self.flags.clone();
        let dynamic = lock(&flags.dynamic);
        let suspended = flags.suspended.load(Ordering::Relaxed);
        // What a script sends only counts for the hotkeys of a lower level.
        let allowed = |level: u8, exempt: bool| ev.level.is_none_or(|sent| sent > level) && (exempt || !suspended);
        // AHK gives the simple ones to Windows, which does not tell who sent
        // the key (`F1::Send("{F1}")` fires itself) nor hides its release.
        let vk = ev.vk;
        let id = (vk, ev.scan);
        let every = || dynamic.iter().chain(&self.entries).filter(|e| !flags.is_disabled(&e.hotkey, &e.condition));
        let shared = every().any(|e| {
            let key = e.hotkey.key.is(vk, ev.scan);
            let first = e.hotkey.prefix.as_ref().is_some_and(|p| p.is(vk, ev.scan));
            first || key && e.hotkey.prefix.is_none() && (e.hotkey.wildcard || e.hotkey.up)
        });
        let registered = |e: &Entry| {
            !shared && !e.hook && e.level == 0 && e.remap.is_none() && e.alt_tab.is_none() && e.hotkey.simple()
                && every().any(|o| matches!(o.condition, Condition::Always) && o.hotkey.same(&e.hotkey))
        };
        // Those of `Hotkey()` first: they replace the ones written with `::`.
        let usable: Vec<&Entry> = dynamic
            .iter()
            .chain(self.entries.iter().filter(|e| !dynamic.iter().any(|d| d.is_variant(&e.hotkey, &e.condition))))
            .filter(|e| (allowed(e.level, e.exempt && !e.late) || registered(e) && (e.exempt && !e.late || !suspended)) && !flags.is_disabled(&e.hotkey, &e.condition))
            .collect();
        let wheel = keys::is_wheel(vk);
        // The key itself does not count as held.
        let menu = self.alt_tab_menu;
        let mods = |e: &Entry| {
            // While the list of windows is open Alt is held, and maybe Ctrl let go.
            let listed = menu && e.alt_tab.is_some();
            let held = |k: u16| if listed { !matches!(k, 0xA4 | 0xA5) && ark_win::key_down(k as i32) } else { is_held(k) };
            e.hotkey.mods.held(e.hotkey.wildcard, |k| k != vk && held(k))
        };
        // The most precise one whose condition is met; `#HotIf` before the rest.
        let best = |up: bool| {
            let mut list: Vec<&&Entry> =
                usable.iter().filter(|e| e.hotkey.prefix.is_none() && e.hotkey.up == up && e.hotkey.key.is(vk, ev.scan) && mods(e)).collect();
            list.sort_by_key(|e| std::cmp::Reverse((e.hotkey.rank(), !matches!(e.condition, Condition::Always))));
            list.into_iter().find(|e| e.condition.holds_for(e.action)).copied()
        };

        if ev.is_up {
            // `<^a::AltTab` lets go of Ctrl by itself.
            if ev.level == Some(0) && self.down.get(&id).is_some_and(|h| h.put.alt) {
                return Outcome::Pass;
            }
            let held = self.down.remove(&id).unwrap_or_default();
            if held.put.alt || matches!(vk, 0xA4 | 0xA5) {
                self.alt_tab_menu = false;
            }
            if held.put.alt {
                return Outcome::Keys { keys: held.put.release(), suppress: held.swallowed };
            }
            if let Some((key, level, mods)) = held.remap {
                return Outcome::Remap { key, up: true, level, mods };
            }
            let action = held.alone.or(held.up).or_else(|| best(true).map(|e| e.action));
            return match action {
                Some(action) => Outcome::Run { action, suppress: held.swallowed },
                None if held.swallowed => Outcome::Swallow,
                None => Outcome::Pass,
            };
        }

        for (key, held) in self.down.iter_mut() {
            if *key != id {
                held.alone = None;
            }
        }
        // `a & b` before `b` alone.
        let held_keys: Vec<(u16, u16)> = self.down.keys().copied().filter(|k| *k != id).collect();
        let combo = |up: bool| {
            let mut list = usable.iter().filter(|e| e.hotkey.up == up && e.hotkey.key.is(vk, ev.scan));
            list.find(|e| {
                e.hotkey.prefix.as_ref().is_some_and(|p| held_keys.iter().any(|k| p.is(k.0, k.1)) || keys::is_modifier(p.vk) && vk != p.vk && is_neutral_held(p.vk))
                    && e.condition.holds_for(e.action)
            })
        };
        if let Some((entry, kind)) = combo(false).and_then(|e| Some((e, e.alt_tab?))) {
            let first = held_keys.iter().find(|k| entry.hotkey.prefix.as_ref().is_some_and(|p| p.is(k.0, k.1)));
            let first = first.and_then(|k| self.down.get_mut(k));
            let mut none = alt_tab::Put::default();
            let put = first.map_or(&mut none, |h| &mut h.put);
            if let Some(keys) = kind.keys(&mut self.alt_tab_menu, Some(put)) {
                if !wheel {
                    self.down.insert(id, Held { swallowed: true, ..Default::default() });
                }
                return Outcome::Keys { keys, suppress: true };
            }
            return Outcome::Pass;
        }
        if let (Some(run), up) = (combo(false), combo(true)) {
            if !wheel {
                self.down.insert(id, Held { swallowed: true, up: up.map(|e| e.action), ..Default::default() });
            }
            return Outcome::Run { action: run.action, suppress: true };
        }
        let up_combo = combo(true).map(|e| e.action);

        // Is it the first key of an `a & b`?
        let mut combos = usable.iter().filter(|e| e.hotkey.prefix.as_ref().is_some_and(|p| p.is(vk, ev.scan)) && e.condition.holds_for(e.action)).peekable();
        let is_prefix = combos.peek().is_some();
        let tilde = combos.any(|e| e.hotkey.passthrough);
        let found = best(false);
        let up = best(true);
        let mut held = Held { up: up_combo.or(up.map(|e| e.action)), ..Default::default() };
        let outcome = match found {
            Some(entry) => {
                if let Some(kind) = entry.alt_tab {
                    let Some(keys) = kind.keys(&mut self.alt_tab_menu, None) else { return Outcome::Pass };
                    if !wheel {
                        self.down.insert(id, Held { swallowed: true, ..held });
                    }
                    return Outcome::Keys { keys, suppress: true };
                }
                if let Some(target) = &entry.remap {
                    if !wheel {
                        self.down.insert(id, Held { remap: Some((target.clone(), entry.level, entry.remap_typed.clone())), ..held });
                    }
                    return Outcome::Remap { key: target.clone(), up: false, level: entry.level, mods: [&entry.remap_mods[..], &entry.remap_typed].concat() };
                }
                let see = entry.hotkey.passthrough;
                if registered(entry) {
                    // Of the media keys the release is not seen either.
                    if matches!(vk, 0xA6..=0xB7) {
                        self.down.insert(id, Held { swallowed: true, ..Default::default() });
                    }
                    return Outcome::Registered { action: entry.action };
                }
                // `Ctrl::` waits for the release and leaves the key alone.
                if keys::is_neutral(entry.hotkey.key.vk) && !see {
                    held.alone = Some(entry.action);
                    Outcome::Pass
                } else if is_prefix && !tilde && !see {
                    held.alone = Some(entry.action);
                    held.swallowed = !keys::is_modifier(vk);
                    if held.swallowed { Outcome::Swallow } else { Outcome::Pass }
                } else {
                    held.swallowed = !see;
                    Outcome::Run { action: entry.action, suppress: !see }
                }
            }
            None => {
                // It loses its own function, unless it has hotkeys with
                // modifiers: then it is only one of those that did not fire.
                let other_use = || dynamic.iter().chain(&self.entries).any(|e| e.hotkey.prefix.is_none() && e.hotkey.mods.any() && e.hotkey.key.is(vk, ev.scan));
                let takes = is_prefix && !tilde && !keys::is_modifier(vk) && !other_use();
                held.swallowed = takes || up_combo.is_some() || up.is_some_and(|e| !e.hotkey.passthrough);
                if held.swallowed { Outcome::Swallow } else { Outcome::Pass }
            }
        };
        let swallowed = held.swallowed;
        if !wheel {
            // While it repeats, what its first press left stays.
            let before = self.down.insert(id, held).unwrap_or_default();
            if let Some(now) = self.down.get_mut(&id) {
                now.up = now.up.or(before.up);
            }
        }
        if swallowed || !matches!(outcome, Outcome::Pass) {
            return outcome;
        }
        drop(usable);
        self.typed(ev, &flags, |d| allowed(d.level, d.options.exempt))
    }

    /// Feeds the hotstrings with a key that no hotkey took.
    fn typed(&mut self, ev: &hook::KeyEvent, flags: &Flags, usable: impl Fn(&HotstringDef) -> bool) -> Outcome {
        let added = lock(&flags.hotstrings);
        if self.hotstrings.is_empty() && added.is_empty() {
            return Outcome::Pass;
        }
        // Text sent with too low a level is not seen, as in AHK.
        if ev.level == Some(0) {
            return Outcome::Pass;
        }
        let window = unsafe { ark_win::GetForegroundWindow() } as isize;
        if flags.forget_typed.swap(false, Ordering::Relaxed) || self.window != window {
            self.window = window;
            self.hotstrings.reset();
        }
        match ev.vk {
            0x08 => self.hotstrings.on_backspace(),
            // The mouse and the keys that move the caret.
            1 | 2 if flags.mouse_reset() => self.hotstrings.reset(),
            0x21..=0x28 => self.hotstrings.reset(),
            vk if keys::is_modifier(vk) || keys::is_mouse(vk) => {}
            vk => {
                let text = match vk {
                    0x0D => "\n".into(),
                    0x09 => "\t".into(),
                    _ => input::typed_after(vk, ev.scan & 0xFF, &mut self.dead).ok().flatten().unwrap_or_default(),
                };
                for c in text.chars() {
                    if let Some(hit) = self.hotstrings.on_char(c, &added, &flags.end_chars(), &usable) {
                        return Outcome::Hotstring(hit);
                    }
                }
            }
        }
        Outcome::Pass
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn is_held(vk: u16) -> bool {
    hook::is_down(vk) || ark_win::key_down(vk as i32)
}

/// Whether a modifier is held; `Ctrl` is either of the two.
fn is_neutral_held(vk: u16) -> bool {
    match vk {
        0x10 => is_held(0xA0) || is_held(0xA1),
        0x11 => is_held(0xA2) || is_held(0xA3),
        0x12 => is_held(0xA4) || is_held(0xA5),
        _ => is_held(vk),
    }
}

/// `A_MenuMaskKey`.
static MASK_KEY: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0x11);

pub fn set_mask_key(vk: u16) {
    MASK_KEY.store(vk, Ordering::Relaxed);
}

pub(crate) fn mask_key() -> u16 {
    MASK_KEY.load(Ordering::Relaxed)
}

/// `A_EndChar` of the last hotstring.
static END_CHAR: Mutex<Option<char>> = Mutex::new(None);

pub fn end_char() -> String {
    lock(&END_CHAR).map(String::from).unwrap_or_default()
}

/// Start the hook on its own thread; every matched action is sent to `tx`.
pub fn start(
    engine: Arc<Mutex<Engine>>,
    tx: Sender<usize>,
) -> std::thread::JoinHandle<Result<(), String>> {
    std::thread::spawn(move || {
        {
            let engine = engine.lock().unwrap_or_else(|p| p.into_inner());
            if engine.entries.iter().any(|e| e.hotkey.uses_mouse()) || !engine.hotstrings.is_empty() {
                hook::want_mouse();
            }
        }
        // The replacements are sent from here, not from inside the hook.
        let (typist, work) = std::sync::mpsc::channel::<hotstring::Hit>();
        let actions = tx.clone();
        std::thread::spawn(move || {
            for hit in work {
                send::hotstring(&hit);
                if let Some(action) = hit.action {
                    *lock(&END_CHAR) = hit.end_char;
                    let _ = actions.send(action);
                }
            }
        });
        let handler: hook::Handler = Arc::new(move |ev: &hook::KeyEvent| {
            // Take the lock only to decide, then release it before injecting:
            // SendInput inside the hook callback re-enters this callback on the
            // same thread, and a std Mutex is not reentrant.
            let outcome = {
                let mut guard = match engine.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard.handle(ev)
            };
            match outcome {
                Outcome::Pass => false,
                Outcome::Swallow => true,
                Outcome::Run { action, suppress } => {
                    // Windows only saw Win or Alt go down: without another key
                    // in between, releasing it opens Start or the menu bar.
                    if suppress && (ark_win::win_down() || ark_win::alt_down()) && !ark_win::ctrl_down() {
                        send::send_key(mask_key(), false);
                        send::send_key(mask_key(), true);
                    }
                    let _ = tx.send(action);
                    suppress
                }
                Outcome::Registered { action } => {
                    // Windows only gets what no `InputHook` hides.
                    if !input::on_key(ev.vk, ev.scan, ev.is_up, ev.level) {
                        let _ = tx.send(action);
                    }
                    true
                }
                Outcome::Remap { key, up, level, mods } => {
                    ark_win::set_send_level(level);
                    for vk in &mods {
                        send::send_key(*vk, false);
                    }
                    send::send_key(key.code(), up);
                    for vk in mods.iter().rev() {
                        send::send_key(*vk, true);
                    }
                    // `WheelUp::a`: there will be no release to pass on.
                    if keys::is_wheel(ev.vk) {
                        send::send_key(key.code(), true);
                    }
                    true
                }
                Outcome::Keys { keys, suppress } => {
                    ark_win::set_send_level(0);
                    for (vk, up) in keys {
                        send::send_key(vk, up);
                    }
                    suppress
                }
                // Like AHK, replace the trigger right here: the app must never
                // see the terminator, and the next keystroke must arrive after
                // the replacement is in place.
                Outcome::Hotstring(hit) => {
                    let suppress = hit.suppress;
                    let _ = typist.send(hit);
                    suppress
                }
            }
        });
        hook::install(handler)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use keys::parse_hotkey;

    fn ev(vk: u16, up: bool) -> hook::KeyEvent {
        hook::KeyEvent {
            vk,
            scan: 0,
            is_up: up,
            injected: false,
            level: None,
        }
    }

    #[test]
    fn hotkey_without_modifiers_matches_when_none_held() {
        // Note: this reads real keyboard state, so only assert the plumbing.
        let hk = parse_hotkey("$F24").unwrap();
        let mut engine = Engine::new(vec![Entry::new(hk, 7)]);
        let outcome = engine.handle(&ev(0x87, false));
        if ark_win::ctrl_down() || ark_win::alt_down() || ark_win::shift_down() || ark_win::win_down() {
            assert_eq!(outcome, Outcome::Pass);
        } else {
            assert_eq!(
                outcome,
                Outcome::Run {
                    action: 7,
                    suppress: true
                }
            );
        }
    }

    #[test]
    fn mouse_buttons_swallow_their_release_and_the_wheel_repeats() {
        if ark_win::ctrl_down() || ark_win::alt_down() || ark_win::shift_down() || ark_win::win_down() {
            return;
        }
        let entry = |spec: &str, action| Entry::new(parse_hotkey(spec).unwrap(), action);
        let mut engine = Engine::new(vec![
            entry("XButton1", 1),
            entry("~RButton", 2),
            entry("WheelUp", 3),
            Entry::remap(parse_hotkey("WheelDown").unwrap(), keys::key_from_name("a").unwrap()),
        ]);
        let run = |action, suppress| Outcome::Run { action, suppress };
        assert_eq!(engine.handle(&ev(5, false)), run(1, true));
        assert_eq!(engine.handle(&ev(5, true)), Outcome::Swallow);
        assert_eq!(engine.handle(&ev(2, false)), run(2, false));
        assert_eq!(engine.handle(&ev(2, true)), Outcome::Pass);
        assert_eq!(engine.handle(&ev(1, false)), Outcome::Pass);
        for _ in 0..2 {
            assert_eq!(engine.handle(&ev(0x9F, false)), run(3, true));
            assert!(matches!(engine.handle(&ev(0x9E, false)), Outcome::Remap { up: false, .. }));
        }
    }

    #[test]
    fn injected_events_are_ignored() {
        let hk = parse_hotkey("$F24").unwrap();
        let mut engine = Engine::new(vec![Entry::new(hk, 1)]);
        let mut e = ev(0x87, false);
        e.level = Some(0);
        assert_eq!(engine.handle(&e), Outcome::Pass);
    }

    #[test]
    fn hotif_condition_falls_through_to_next_entry() {
        let hk = parse_hotkey("$F24").unwrap();
        let never = Condition::Not(Box::new(Condition::Always));
        let mut engine = Engine::new(vec![
            Entry::new(hk.clone(), 0).with_condition(never),
            Entry::new(hk, 1),
        ]);
        if ark_win::ctrl_down() || ark_win::alt_down() || ark_win::shift_down() || ark_win::win_down() {
            return;
        }
        assert_eq!(
            engine.handle(&ev(0x87, false)),
            Outcome::Run {
                action: 1,
                suppress: true
            }
        );
    }

    #[test]
    fn a_hotkey_registered_at_runtime_fires_and_replaces_the_action() {
        if ark_win::ctrl_down() || ark_win::alt_down() || ark_win::shift_down() || ark_win::win_down() {
            return;
        }
        let hk = parse_hotkey("$F24").unwrap();
        let flags = Arc::new(Flags::default());
        let mut engine = Engine::new(vec![Entry::new(hk.clone(), 3)]).share_flags(flags.clone());
        for action in [8, 9] {
            flags.register(Entry::new(hk.clone(), action));
            assert_eq!(
                engine.handle(&ev(0x87, false)),
                Outcome::Run { action, suppress: true }
            );
        }
        flags.disable(&hk, &Condition::Always);
        assert_eq!(engine.handle(&ev(0x86, false)), Outcome::Pass);
        assert_eq!(engine.handle(&ev(0x87, true)), Outcome::Swallow);
        assert_eq!(engine.handle(&ev(0x87, false)), Outcome::Pass);
    }

    #[test]
    fn runtime_hotkey_disable_and_enable() {
        let hk = parse_hotkey("$F24").unwrap();
        let flags = Arc::new(Flags::default());
        let mut engine =
            Engine::new(vec![Entry::new(hk.clone(), 3)]).share_flags(flags.clone());
        if ark_win::ctrl_down() || ark_win::alt_down() || ark_win::shift_down() || ark_win::win_down() {
            return;
        }
        flags.disable(&hk, &Condition::Always);
        assert_eq!(engine.handle(&ev(0x87, false)), Outcome::Pass);
        flags.enable(&hk, &Condition::Always);
        assert_eq!(
            engine.handle(&ev(0x87, false)),
            Outcome::Run {
                action: 3,
                suppress: true
            }
        );
    }

    #[test]
    fn off_only_turns_off_the_variant_of_its_condition() {
        if ark_win::ctrl_down() || ark_win::alt_down() || ark_win::shift_down() || ark_win::win_down() {
            return;
        }
        let hk = parse_hotkey("$F24").unwrap();
        let other = Condition::Not(Box::new(Condition::Not(Box::new(Condition::Always))));
        let flags = Arc::new(Flags::default());
        let mut engine = Engine::new(vec![Entry::new(hk.clone(), 3).with_condition(other.clone())])
            .share_flags(flags.clone());
        // The one with a condition goes before the one of everywhere.
        flags.register(Entry::new(hk.clone(), 8));
        let mut fires = |action| {
            assert_eq!(engine.handle(&ev(0x87, false)), Outcome::Run { action, suppress: true });
            engine.handle(&ev(0x87, true));
        };
        fires(3);
        flags.disable(&hk, &other);
        fires(8);
        flags.register(Entry::new(hk.clone(), 9).with_condition(other.clone()));
        flags.enable(&hk, &other);
        fires(9);
        flags.disable(&hk, &other);
        fires(8);
        let script = |index| Condition::Script { index, text: "WinActive(x) ".into() };
        assert!(condition::same_variant(&script(1), &script(4)));
    }

    #[test]
    fn suspended_engine_passes_everything() {
        let hk = parse_hotkey("$F24").unwrap();
        let flags = Arc::new(Flags::default());
        flags.suspended.store(true, Ordering::Relaxed);
        let mut engine = Engine::new(vec![Entry::new(hk, 0)]).share_flags(flags);
        assert_eq!(engine.handle(&ev(0x87, false)), Outcome::Pass);
    }

    #[test]
    fn suspend_respects_exempt_hotkeys() {
        let hk = parse_hotkey("$F24").unwrap();

        // Exempt hotkeys still fire while `Suspend` is on.
        let flags = Arc::new(Flags::default());
        flags.suspended.store(true, Ordering::Relaxed);
        let mut engine = Engine::new(vec![Entry::new(hk.clone(), 0).with_exempt(true)])
            .share_flags(flags);
        assert_eq!(
            engine.handle(&ev(0x87, false)),
            Outcome::Run {
                action: 0,
                suppress: true
            }
        );

        // Non-exempt hotkeys stay silent while suspended.
        let flags2 = Arc::new(Flags::default());
        flags2.suspended.store(true, Ordering::Relaxed);
        let mut engine = Engine::new(vec![Entry::new(hk, 1)]).share_flags(flags2);
        assert_eq!(engine.handle(&ev(0x87, false)), Outcome::Pass);
    }
}
