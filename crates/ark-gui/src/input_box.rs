//! `InputBox` of a script without `.arkui`: the dialog of AutoHotkey v2, made of
//! Windows controls (class `#32770`, `Edit1`, `Button1`, `Button2`, `Static1`).

use ark_win::{wide, HWND, RECT};
use std::ffi::c_void;

#[link(name = "user32")]
extern "system" {
    fn DialogBoxIndirectParamW(instance: *mut c_void, template: *const u32, owner: HWND, run: Proc, param: isize) -> isize;
    fn EndDialog(dialog: HWND, result: isize) -> i32;
    fn GetDlgItem(dialog: HWND, id: i32) -> HWND;
    fn MoveWindow(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn LoadStringW(module: *mut c_void, id: u32, text: *mut u16, len: i32) -> i32;
}

type Proc = unsafe extern "system" fn(HWND, u32, usize, isize) -> isize;

#[derive(Default)]
pub struct Ask<'a> {
    pub prompt: &'a str,
    pub title: &'a str,
    pub text: &'a str,
    /// Of the client area, and the place on the screen.
    pub w: Option<i32>,
    pub h: Option<i32>,
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// `Some(None)`: the mask of Windows.
    pub password: Option<Option<char>>,
    /// In milliseconds; 0, no limit.
    pub timeout: u32,
    pub answer: String,
}

const EDIT: i32 = 201;
const PROMPT: i32 = 204;
const OK: i32 = 1;
const CANCEL: i32 = 2;
const TIMEOUT: isize = 3;
/// Between the controls and around them.
const GAP: i32 = 5;

/// Shows it and waits; the text and how it ended: `OK`, `Cancel` or `Timeout`.
pub fn ask(owner: HWND, mut ask: Ask) -> (String, &'static str) {
    let template = template(ask.password.is_some());
    let result = unsafe { DialogBoxIndirectParamW(std::ptr::null_mut(), template.as_ptr(), owner, run, &mut ask as *mut Ask as isize) };
    let how = match result as i32 {
        OK => "OK",
        n if n as isize == TIMEOUT => "Timeout",
        _ => "Cancel",
    };
    (ask.answer, how)
}

/// A button of the message boxes of Windows, in its language, with the `&` of the
/// access key: 800 OK, 801 Cancel, 802 Abort, 803 Retry, 804 Ignore, 805 Yes, 806 No.
pub fn system_text(id: u32, english: &str) -> String {
    let mut text = [0u16; 64];
    let len = unsafe { LoadStringW(ark_win::GetModuleHandleW(wide("user32.dll").as_ptr()) as _, id, text.as_mut_ptr(), 64) };
    if len > 0 { ark_win::from_utf16(&text[..len as usize]) } else { english.to_string() }
}

/// `DLGTEMPLATE` in memory, in dialog units of Segoe UI 10.
fn template(password: bool) -> Vec<u32> {
    let mut t: Vec<u16> = Vec::new();
    let dword = |t: &mut Vec<u16>, n: u32| t.extend([n as u16, (n >> 16) as u16]);
    dword(&mut t, 0x80CC_0A4C); // WS_POPUP, a caption, WS_THICKFRAME, DS_CENTER, DS_SETFOREGROUND, DS_SHELLFONT…
    dword(&mut t, 0);
    t.extend([4, 0, 0, 210, 83, 0, 0, 0, 10]); // four controls, the box, no menu, class nor title, 10 points
    t.extend(wide("Segoe UI"));
    let edit = 0x5001_0080 | if password { 0x20 } else { 0 }; // ES_AUTOHSCROLL, ES_PASSWORD
    for (class, id, style, text) in [
        (0x81, EDIT, edit, String::new()),
        (0x80, OK, 0x5001_0001, system_text(800, "OK")),
        (0x80, CANCEL, 0x5001_0000, system_text(801, "Cancel")),
        (0x82, PROMPT, 0x5002_0000, String::new()),
    ] {
        t.resize(t.len().next_multiple_of(2), 0);
        dword(&mut t, style);
        dword(&mut t, if id == EDIT { 0x200 } else { 0 }); // WS_EX_CLIENTEDGE
        t.extend([0, 0, 50, 12, id as u16, 0xFFFF, class]);
        t.extend(wide(&text));
        t.push(0);
    }
    t.resize(t.len().next_multiple_of(2), 0);
    t.chunks(2).map(|c| c[0] as u32 | (c[1] as u32) << 16).collect()
}

unsafe fn size(hwnd: HWND) -> (i32, i32) {
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    ark_win::GetWindowRect(hwnd, &mut rc);
    (rc.right - rc.left, rc.bottom - rc.top)
}

unsafe fn place(dialog: HWND) {
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    ark_win::GetClientRect(dialog, &mut rc);
    let (w, h) = (rc.right, rc.bottom);
    let (bw, bh) = size(GetDlgItem(dialog, OK));
    let (_, eh) = size(GetDlgItem(dialog, EDIT));
    let buttons = h - GAP - bh;
    let edit = buttons - GAP - eh;
    let side = (w / 2 - bw) / 2;
    for (id, x, y, w, h) in [
        (PROMPT, GAP, GAP, w - 2 * GAP, (edit - 2 * GAP).max(0)),
        (EDIT, GAP, edit, w - 2 * GAP, eh),
        (OK, side + 3, buttons, bw, bh),
        (CANCEL, w / 2 + side - 2, buttons, bw, bh),
    ] {
        MoveWindow(GetDlgItem(dialog, id), x, y, w, h, 1);
    }
    ark_win::InvalidateRect(dialog, std::ptr::null(), 1);
}

unsafe extern "system" fn run(dialog: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    const USER: i32 = 2 * std::mem::size_of::<usize>() as i32; // DWLP_USER
    match msg {
        // WM_INITDIALOG
        0x110 => {
            let ask = &mut *(lparam as *mut Ask);
            ark_win::SetWindowLongPtrW(dialog, USER, lparam);
            let edit = GetDlgItem(dialog, EDIT);
            ark_win::SetWindowTextW(dialog, wide(ask.title).as_ptr());
            ark_win::SetWindowTextW(GetDlgItem(dialog, PROMPT), wide(ask.prompt).as_ptr());
            ark_win::SetWindowTextW(edit, wide(ask.text).as_ptr());
            if let Some(Some(mask)) = ask.password {
                ark_win::SendMessageW(edit, 0xCC, mask as usize, 0); // EM_SETPASSWORDCHAR
            }
            for (kind, icon) in [(0, ark_win::small_app_icon()), (1, ark_win::app_icon())] {
                ark_win::SendMessageW(dialog, 0x80, kind, icon as isize); // WM_SETICON
            }
            let (w, h) = size(dialog);
            let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            ark_win::GetClientRect(dialog, &mut client);
            let w = ask.w.map_or(w, |n| n + w - client.right);
            let h = ask.h.map_or(h, |n| n + h - client.bottom);
            let mut work = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            ark_win::SystemParametersInfoW(0x30, 0, &mut work as *mut RECT as *mut c_void, 0); // SPI_GETWORKAREA
            let x = ask.x.unwrap_or(work.left + (work.right - work.left - w) / 2);
            let y = ask.y.unwrap_or(work.top + (work.bottom - work.top - h) / 2);
            MoveWindow(dialog, x, y, w, h, 0);
            place(dialog);
            if ask.timeout > 0 {
                ark_win::SetTimer(dialog, 1, ask.timeout, std::ptr::null_mut());
            }
            1
        }
        // WM_SIZE
        5 => {
            place(dialog);
            0
        }
        // WM_GETMINMAXINFO: the two buttons fit.
        0x24 => {
            let ok = GetDlgItem(dialog, OK);
            if !ok.is_null() {
                let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                ark_win::GetClientRect(dialog, &mut client);
                let least = 2 * size(ok).0 + 14 + size(dialog).0 - client.right;
                *((lparam as *mut i32).add(6)) = least; // ptMinTrackSize.x
                *((lparam as *mut i32).add(7)) = 0;
            }
            0
        }
        // WM_COMMAND and WM_TIMER
        0x111 | 0x113 => {
            let result = match (msg, (wparam & 0xFFFF) as i32) {
                (0x113, _) => TIMEOUT,
                (_, id @ (OK | CANCEL)) => id as isize,
                _ => return 0,
            };
            let ask = ark_win::GetWindowLongPtrW(dialog, USER) as *mut Ask;
            if !ask.is_null() {
                (*ask).answer = ark_win::control_text(GetDlgItem(dialog, EDIT));
                EndDialog(dialog, result);
            }
            1
        }
        _ => 0,
    }
}

thread_local! {
    static TIMED_OUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the time of [`end_after`] ended a dialog, once.
pub fn timed_out() -> bool {
    TIMED_OUT.with(|t| t.replace(false))
}

/// The next dialog of this thread ends in `ms`, as the `T` of `MsgBox` in AHK;
/// 0, never.
pub fn end_after(ms: u32) {
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowsHookExW(kind: i32, run: unsafe extern "system" fn(i32, usize, isize) -> isize, module: *mut c_void, thread: u32) -> *mut c_void;
        fn UnhookWindowsHookEx(hook: *mut c_void) -> i32;
        fn CallNextHookEx(hook: *mut c_void, code: i32, wparam: usize, lparam: isize) -> isize;
    }
    thread_local! {
        static WAIT: std::cell::Cell<(*mut c_void, u32)> = const { std::cell::Cell::new((std::ptr::null_mut(), 0)) };
    }
    unsafe extern "system" fn end(dialog: HWND, _: u32, _: usize, _: u32) {
        TIMED_OUT.with(|t| t.set(true));
        EndDialog(dialog, 2);
    }
    unsafe extern "system" fn created(code: i32, wparam: usize, lparam: isize) -> isize {
        // HCBT_CREATEWND: the first one is the dialog.
        if code == 3 {
            let (hook, ms) = WAIT.with(|w| w.get());
            ark_win::SetTimer(wparam as HWND, 0x41524B, ms, end as *mut c_void);
            UnhookWindowsHookEx(hook);
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }
    if ms > 0 {
        let hook = unsafe { SetWindowsHookExW(5, created, std::ptr::null_mut(), ark_win::GetCurrentThreadId()) }; // WH_CBT
        WAIT.with(|w| w.set((hook, ms)));
    }
}
