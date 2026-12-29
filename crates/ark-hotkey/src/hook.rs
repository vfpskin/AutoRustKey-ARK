//! The low-level keyboard and mouse hooks and their message loop.
//!
//! The mouse hook sees every movement, so it is only installed when a hotkey
//! needs it (`want_mouse`), maybe long after the script started.
//!
//! Mirrors AutoHotkey's design: `SetWindowsHookExW(WH_KEYBOARD_LL, ...)` on a
//! dedicated thread that owns a `GetMessageW` loop, so the callback runs there
//! and every event can be suppressed (`return 1`) before reaching the target app.

use std::sync::{Arc, OnceLock};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use ark_win::{
    CallNextHookEx, DispatchMessageW, GetLastError, GetMessageW, GetModuleHandleW,
    GetCurrentThreadId, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LRESULT, LPARAM, MSG, MSLLHOOKSTRUCT,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_APP, WM_KEYUP, WM_SYSKEYUP, WPARAM,
};

#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub vk: u16,
    pub scan: u16,
    pub is_up: bool,
    /// The event was synthesized by any software (LLKHF_INJECTED).
    pub injected: bool,
    /// `SendLevel` of an event that a script sent, of ARK or of AutoHotkey.
    pub level: Option<u8>,
}

pub type Handler = Arc<dyn Fn(&KeyEvent) -> bool + Send + Sync + 'static>;

static HANDLER: OnceLock<Handler> = OnceLock::new();
static HELD: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();

fn held_set() -> &'static Mutex<HashSet<u16>> {
    HELD.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn is_down(vk: u16) -> bool {
    held_set().lock().map(|s| s.contains(&vk)).unwrap_or(false)
}

fn set_held(vk: u16, down: bool) {
    let mut held = held_set().lock().unwrap_or_else(|p| p.into_inner());
    if down {
        held.insert(vk);
    } else {
        held.remove(&vk);
    }
}

/// The last key pressed, and the one before the last event (`A_PriorKey`):
/// `sc << 16 | vk`.
static LAST_DOWN: AtomicU32 = AtomicU32::new(0);
static PRIOR_KEY: AtomicU32 = AtomicU32::new(0);

/// `(vk, sc)` of the key pressed before the last press or release.
pub fn prior_key() -> (u16, u16) {
    let key = PRIOR_KEY.load(Ordering::Relaxed);
    (key as u16, (key >> 16) as u16)
}

/// A key of `KeyHistory`.
#[derive(Clone)]
pub struct Pressed {
    pub vk: u16,
    pub sc: u16,
    /// `h`, `s`, `i`, `a` or a space.
    pub kind: char,
    pub up: bool,
    pub seconds: f64,
    /// The active window, when it is not the one of the key before.
    pub window: String,
}

struct History {
    keys: std::collections::VecDeque<Pressed>,
    max: usize,
    last: Option<std::time::Instant>,
    window: isize,
}

static HISTORY: Mutex<History> = Mutex::new(History { keys: std::collections::VecDeque::new(), max: 40, last: None, window: 0 });

pub fn key_history() -> Vec<Pressed> {
    HISTORY.lock().unwrap_or_else(|p| p.into_inner()).keys.iter().cloned().collect()
}

/// `KeyHistory(max)`.
pub fn keep_keys(max: usize) {
    let mut h = HISTORY.lock().unwrap_or_else(|p| p.into_inner());
    h.max = max.min(500);
    h.keys.clear();
}

fn log_key(vk: u16, sc: u16, up: bool, kind: char) {
    let mut h = HISTORY.lock().unwrap_or_else(|p| p.into_inner());
    if h.max == 0 {
        return;
    }
    let now = std::time::Instant::now();
    let seconds = h.last.replace(now).map_or(0.0, |l| (now - l).as_secs_f64());
    let front = unsafe { ark_win::GetForegroundWindow() } as isize;
    let window = if front != h.window { ark_win::window_text(front as _) } else { String::new() };
    h.window = front;
    while h.keys.len() >= h.max {
        h.keys.pop_front();
    }
    h.keys.push_back(Pressed { vk, sc, kind, up, seconds, window });
}

fn note_key(vk: u16, sc: u16, up: bool) {
    PRIOR_KEY.store(LAST_DOWN.load(Ordering::Relaxed), Ordering::Relaxed);
    if !up {
        LAST_DOWN.store((sc as u32) << 16 | vk as u32, Ordering::Relaxed);
    }
}

/// `SetCapsLockState("AlwaysOn")`: the key does nothing while it is here.
static LOCKED_KEYS: Mutex<Vec<u16>> = Mutex::new(Vec::new());

pub fn lock_key(vk: u16, on: bool) {
    let mut keys = LOCKED_KEYS.lock().unwrap_or_else(|p| p.into_inner());
    keys.retain(|k| *k != vk);
    if on {
        keys.push(vk);
    }
}

fn is_locked(vk: u16) -> bool {
    LOCKED_KEYS.lock().unwrap_or_else(|p| p.into_inner()).contains(&vk)
}

/// Tick of the last physical (not injected) key and mouse event, for
/// `A_TimeIdleKeyboard` / `A_TimeIdleMouse`. 0 until the first one.
static LAST_KEY_TICK: AtomicU32 = AtomicU32::new(0);
static LAST_MOUSE_TICK: AtomicU32 = AtomicU32::new(0);

fn idle_since(tick: &AtomicU32) -> u32 {
    let now = unsafe { ark_win::GetTickCount() };
    match tick.load(Ordering::Relaxed) {
        // No event seen yet: the system-wide idle time is the best guess.
        0 => ark_win::idle_ms(),
        t => now.wrapping_sub(t),
    }
}

/// Milliseconds since the last physical keystroke (`A_TimeIdleKeyboard`).
pub fn keyboard_idle_ms() -> u32 {
    idle_since(&LAST_KEY_TICK)
}

/// Milliseconds since the last physical mouse event (`A_TimeIdleMouse`).
pub fn mouse_idle_ms() -> u32 {
    idle_since(&LAST_MOUSE_TICK)
}

static MOUSE_WANTED: AtomicBool = AtomicBool::new(false);
/// `InstallKeybdHook(true, true)`: hook again, ahead of hooks set up since.
static REHOOK: AtomicBool = AtomicBool::new(false);

/// Reinstall the keyboard hook so it is first in the chain again.
pub fn reinstall_keyboard() {
    REHOOK.store(true, Ordering::SeqCst);
    let thread = HOOK_THREAD.load(Ordering::SeqCst);
    if thread != 0 {
        unsafe { PostThreadMessageW(thread, WM_APP, 0, 0) };
    }
}
/// Thread that owns the hooks; 0 until it is running.
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);

/// Some hotkey uses the mouse: install its hook, now or when the thread starts.
pub fn want_mouse() {
    if !MOUSE_WANTED.swap(true, Ordering::SeqCst) {
        let thread = HOOK_THREAD.load(Ordering::SeqCst);
        if thread != 0 {
            unsafe { PostThreadMessageW(thread, WM_APP, 0, 0) };
        }
    }
}

/// Key code and "released" for a mouse message. `None`: a movement.
fn mouse_key(msg: u32, data: u32) -> Option<(u16, bool)> {
    let high = (data >> 16) as u16;
    let forward = high as i16 > 0;
    Some(match msg {
        0x0201 => (1, false),
        0x0202 => (1, true),
        0x0204 => (2, false),
        0x0205 => (2, true),
        0x0207 => (4, false),
        0x0208 => (4, true),
        0x020B | 0x020C => (if high == 2 { 6 } else { 5 }, msg == 0x020C),
        0x020A => (if forward { 0x9F } else { 0x9E }, false),
        0x020E => (if forward { 0x9D } else { 0x9C }, false),
        _ => return None,
    })
}

/// `BlockInput("MouseMove")`: what the user moves is lost, not what a program does.
static MOUSE_STILL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn block_mouse_move(on: bool) {
    MOUSE_STILL.store(on, Ordering::Relaxed);
    if on {
        want_mouse();
    }
}

/// How much the wheel turned last (`A_EventInfo`).
pub static WHEEL: AtomicU32 = AtomicU32::new(120);

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lparam as *const MSLLHOOKSTRUCT);
        if wparam == 0x0200 && info.flags & 1 == 0 && MOUSE_STILL.load(Ordering::Relaxed) {
            return 1;
        }
        if let (Some((vk, is_up)), Some(handler)) =
            (mouse_key(wparam as u32, info.mouseData), HANDLER.get())
        {
            if crate::keys::is_wheel(vk) {
                WHEEL.store(((info.mouseData >> 16) as i16).unsigned_abs() as u32, Ordering::Relaxed);
            }
            let event = KeyEvent {
                vk,
                scan: 0,
                is_up,
                injected: info.flags & 1 != 0, // LLMHF_INJECTED
                level: ark_win::sent_level(info.dwExtraInfo),
            };
            if debug_on() {
                eprintln!("[ark] mouse {event:?}");
            }
            if !event.injected {
                LAST_MOUSE_TICK.store(ark_win::GetTickCount().max(1), Ordering::Relaxed);
            }
            // A swallowed button never reaches GetAsyncKeyState.
            if event.level.is_none() {
                note_key(vk, 0, is_up);
            }
            if event.level.is_none() && !crate::keys::is_wheel(vk) {
                set_held(vk, !is_up);
            }
            if handler(&event) {
                return 1;
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

fn debug_on() -> bool {
    static DEBUG: OnceLock<bool> = OnceLock::new();
    *DEBUG.get_or_init(|| std::env::var_os("ARK_DEBUG").is_some())
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(handler) = HANDLER.get() {
            let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
            let msg = wparam as u32;
            let event = KeyEvent {
                vk: kb.vkCode as u16,
                scan: match kb.scanCode as u16 {
                    0 => crate::keys::key_sc(kb.vkCode as u16),
                    // 1: LLKHF_EXTENDED
                    sc => sc | if kb.flags & 1 != 0 { 0x100 } else { 0 },
                },
                is_up: msg == WM_KEYUP || msg == WM_SYSKEYUP,
                injected: (kb.flags & LLKHF_INJECTED) != 0,
                level: ark_win::sent_level(kb.dwExtraInfo),
            };
            if debug_on() {
                eprintln!(
                    "[ark] vk={:#04x} scan={:#04x} up={} injected={} self={}",
                    event.vk, event.scan, event.is_up, event.injected, event.level.is_some()
                );
            }
            if !event.injected {
                LAST_KEY_TICK.store(ark_win::GetTickCount().max(1), Ordering::Relaxed);
            }
            // Track held keys so `mods_match` doesn't depend on GetAsyncKeyState
            // (which is unreliable for SendInput-injected modifiers).
            // What the user holds, not what `Send` lets go of meanwhile.
            if event.level.is_none() {
                set_held(event.vk, !event.is_up);
            }
            if event.level.is_none() {
                note_key(event.vk, event.scan, event.is_up);
            }
            let hotkey = handler(&event);
            // What no hotkey took is for the `InputHook`s; one may hide it.
            let collected = !hotkey && crate::input::on_key(event.vk, event.scan, event.is_up, event.level);
            let gone = hotkey || collected || event.level.is_none() && is_locked(event.vk);
            log_key(event.vk, event.scan, event.is_up, match () {
                _ if hotkey => 'h',
                _ if gone => 's',
                _ if event.level.is_some() => 'i',
                _ if event.injected => 'a',
                _ => ' ',
            });
            if gone {
                return 1; // swallowed: the target application never sees it
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Waits until the hook is in place, so that the script does not send keys
/// before.
pub fn wait_ready() {
    for _ in 0..200 {
        if HOOK_THREAD.load(Ordering::SeqCst) != 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Install the hook and pump messages until the thread is asked to quit.
/// Blocks the calling thread, exactly like AHK's hook thread.
pub fn install(handler: Handler) -> Result<(), String> {
    HANDLER
        .set(handler)
        .map_err(|_| "keyboard hook already installed".to_string())?;

    unsafe {
        let hmod = GetModuleHandleW(std::ptr::null());
        let mut hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hmod, 0);
        if hook.is_null() {
            return Err(format!("SetWindowsHookExW failed (error {})", GetLastError()));
        }
        crate::send::mark_hook(false, true);
        if debug_on() {
            eprintln!("[ark] keyboard hook installed");
        }

        HOOK_THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
        let mut mouse: HHOOK = std::ptr::null_mut();

        let mut msg = MSG::default();
        loop {
            if mouse.is_null() && MOUSE_WANTED.load(Ordering::SeqCst) {
                mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hmod, 0);
                if mouse.is_null() {
                    MOUSE_WANTED.store(false, Ordering::SeqCst);
                    eprintln!("ark: mouse hotkeys are off: SetWindowsHookExW failed (error {})", GetLastError());
                } else {
                    crate::send::mark_hook(true, true);
                    if debug_on() {
                        eprintln!("[ark] mouse hook installed");
                    }
                }
            }
            if REHOOK.swap(false, Ordering::SeqCst) {
                let fresh = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hmod, 0);
                if !fresh.is_null() {
                    UnhookWindowsHookEx(hook);
                    hook = fresh;
                }
            }
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnhookWindowsHookEx(hook);
        if !mouse.is_null() {
            UnhookWindowsHookEx(mouse);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::mouse_key;

    #[test]
    fn mouse_messages_map_to_keys() {
        assert_eq!(mouse_key(0x0200, 0), None); // WM_MOUSEMOVE
        assert_eq!(mouse_key(0x0201, 0), Some((1, false)));
        assert_eq!(mouse_key(0x0205, 0), Some((2, true)));
        assert_eq!(mouse_key(0x020B, 2 << 16), Some((6, false)));
        assert_eq!(mouse_key(0x020C, 1 << 16), Some((5, true)));
        assert_eq!(mouse_key(0x020A, 120 << 16), Some((0x9F, false)));
        assert_eq!(mouse_key(0x020A, (-120i32 as u32) << 16), Some((0x9E, false)));
        assert_eq!(mouse_key(0x020E, 120 << 16), Some((0x9D, false)));
    }
}
