//! The window of an error or a `#Warn` warning, as that of AutoHotkey v2: the
//! text, which can be copied, and what to do next.

use ark_win::{wide, HWND, RECT};
use std::ffi::c_void;

#[link(name = "user32")]
extern "system" {
    fn DialogBoxIndirectParamW(instance: *mut c_void, template: *const u32, owner: HWND, run: Proc, param: isize) -> isize;
    fn EndDialog(dialog: HWND, result: isize) -> i32;
    fn GetDlgItem(dialog: HWND, id: i32) -> HWND;
    fn MoveWindow(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn GetSysColor(index: i32) -> u32;
}

type Proc = unsafe extern "system" fn(HWND, u32, usize, isize) -> isize;

pub struct ErrorBox<'a> {
    pub title: &'a str,
    pub text: &'a str,
    /// Shown when asked for. Empty: there is none.
    pub stack: &'a str,
    /// `Abort`, which closes it unless `Continue` is the only way out.
    pub abort: bool,
    pub go_on: bool,
}

pub const ABORT: i32 = 1;
pub const HELP: i32 = 2;
pub const EDIT: i32 = 3;
pub const RELOAD: i32 = 4;
pub const EXIT_APP: i32 = 5;
pub const CONTINUE: i32 = 6;
const TEXT: i32 = 10;
const STACK: &str = "Show call stack \u{bb}";

/// Shows it and waits: the button that closed it (`ABORT` for Esc or the X).
pub fn show(owner: HWND, what: &ErrorBox) -> i32 {
    unsafe { ark_win::LoadLibraryW(wide("msftedit.dll").as_ptr()) };
    let template = template(what);
    let result = unsafe { DialogBoxIndirectParamW(std::ptr::null_mut(), template.as_ptr(), owner, run, what as *const ErrorBox as isize) };
    if result > 2 { result as i32 } else if what.abort { ABORT } else { CONTINUE }
}

/// `DLGTEMPLATE` in memory, with Segoe UI 9.
fn template(what: &ErrorBox) -> Vec<u32> {
    let mut t: Vec<u16> = Vec::new();
    let dword = |t: &mut Vec<u16>, n: u32| t.extend([n as u16, (n >> 16) as u16]);
    dword(&mut t, 0x80C8_0AC4); // WS_POPUP, a caption, DS_CENTER, DS_SETFOREGROUND, DS_MODALFRAME, DS_SETFONT
    dword(&mut t, 0x40000); // WS_EX_APPWINDOW
    t.extend([7, 0, 0, 380, 100, 0, 0, 0, 9]); // seven controls, the box, no menu, class nor title, 9 points
    t.extend(wide("Segoe UI"));
    let mut control = |class: &[u16], id: i32, style: u32, text: &str| {
        t.resize(t.len().next_multiple_of(2), 0);
        t.extend([style as u16, (style >> 16) as u16, 0, 0, 0, 0, 50, 12, id as u16]);
        t.extend(class);
        t.extend(wide(text));
        t.push(0);
    };
    let button = |on: bool, first: bool| 0x4001_0000 | (on as u32) << 28 | first as u32;
    control(&[0xFFFF, 0x80], ABORT, button(what.abort, what.abort), "&Abort");
    control(&wide("RICHEDIT50W"), TEXT, 0x5000_0884, ""); // ES_MULTILINE, ES_READONLY, ES_NOHIDESEL…
    control(&[0xFFFF, 0x80], HELP, button(true, false), "&Help");
    control(&[0xFFFF, 0x80], EDIT, button(true, false), "&Edit");
    control(&[0xFFFF, 0x80], RELOAD, button(true, false), "&Reload");
    control(&[0xFFFF, 0x80], EXIT_APP, button(true, false), "E&xitApp");
    control(&[0xFFFF, 0x80], CONTINUE, button(what.go_on, !what.abort), "&Continue");
    t.resize(t.len().next_multiple_of(2), 0);
    t.chunks(2).map(|c| c[0] as u32 | (c[1] as u32) << 16).collect()
}

/// Writes the text and gives everything its place.
unsafe fn fill(dialog: HWND, what: &ErrorBox, with_stack: bool) {
    let dpi = ark_win::screen_dpi() as i32;
    let px = |n: i32| (n * dpi + 48) / 96;
    let edit = GetDlgItem(dialog, TEXT);
    let mut text = what.text.trim_end().to_string();
    if !what.stack.is_empty() {
        text.push_str("\n\n");
        text.push_str(if with_stack { what.stack.trim_end() } else { STACK });
    }
    let w = px(570);
    ark_win::SendMessageW(edit, 0x443, 0, GetSysColor(5) as isize); // EM_SETBKGNDCOLOR, COLOR_WINDOW
    MoveWindow(edit, 0, 0, w, px(100), 0);
    let margin = RECT { left: px(11), top: px(11), right: w - px(11), bottom: px(4000) };
    ark_win::SendMessageW(edit, 0xB3, 0, &margin as *const RECT as isize); // EM_SETRECT
    ark_win::SetWindowTextW(edit, wide(&text).as_ptr());
    if !what.stack.is_empty() && !with_stack {
        // `CHARFORMATW` with only CFE_LINK, for the last line.
        let end = text.encode_utf16().count();
        let range = [(end - STACK.encode_utf16().count()) as i32, end as i32];
        let mut format = [0u32; 23];
        (format[0], format[1], format[2]) = (92, 0x20, 0x20);
        ark_win::SendMessageW(edit, 0x437, 0, range.as_ptr() as isize); // EM_EXSETSEL
        ark_win::SendMessageW(edit, 0x444, 1, format.as_ptr() as isize); // EM_SETCHARFORMAT, SCF_SELECTION
        ark_win::SendMessageW(edit, 0xB1, 0, 0);
        ark_win::SendMessageW(edit, 0x445, 0, 0x0400_0000); // EM_SETEVENTMASK, ENM_LINK
    }
    let lines = (ark_win::SendMessageW(edit, 0xBA, 0, 0) as i32).clamp(1, 40); // EM_GETLINECOUNT
    let h = px(15 * lines + 26);
    MoveWindow(edit, 0, 0, w, h, 1);
    let last = |id| if id == CONTINUE && what.abort { 395 } else { 479 };
    for (id, x) in [(HELP, 15), (EDIT, 99), (RELOAD, 183), (EXIT_APP, 267), (CONTINUE, last(CONTINUE)), (ABORT, last(ABORT))] {
        MoveWindow(GetDlgItem(dialog, id), px(x), h + px(11), px(75), px(23), 1);
    }
    let (mut outer, mut client) = (RECT { left: 0, top: 0, right: 0, bottom: 0 }, RECT { left: 0, top: 0, right: 0, bottom: 0 });
    ark_win::GetWindowRect(dialog, &mut outer);
    ark_win::GetClientRect(dialog, &mut client);
    let (ww, wh) = (outer.right - outer.left - client.right + w, outer.bottom - outer.top - client.bottom + h + px(45));
    let mut work = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    ark_win::SystemParametersInfoW(0x30, 0, &mut work as *mut RECT as *mut c_void, 0); // SPI_GETWORKAREA
    MoveWindow(dialog, work.left + (work.right - work.left - ww) / 2, work.top + (work.bottom - work.top - wh) / 2, ww, wh, 1);
}

unsafe extern "system" fn run(dialog: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    const USER: i32 = 2 * std::mem::size_of::<usize>() as i32; // DWLP_USER
    match msg {
        // WM_INITDIALOG
        0x110 => {
            let what = &*(lparam as *const ErrorBox);
            ark_win::SetWindowLongPtrW(dialog, USER, lparam);
            ark_win::SetWindowTextW(dialog, wide(what.title).as_ptr());
            for (kind, icon) in [(0, ark_win::small_app_icon()), (1, ark_win::app_icon())] {
                ark_win::SendMessageW(dialog, 0x80, kind, icon as isize); // WM_SETICON
            }
            fill(dialog, what, false);
            ark_win::MessageBeep(0x10);
            ark_win::SetFocus(GetDlgItem(dialog, if what.abort { ABORT } else { CONTINUE }));
            0
        }
        // WM_NOTIFY: a click on the link (EN_LINK).
        0x4E => {
            let what = ark_win::GetWindowLongPtrW(dialog, USER) as *const ErrorBox;
            // `NMHDR`, and the message the text got.
            let code = *((lparam as *const u32).byte_add(2 * std::mem::size_of::<usize>()));
            let got = *((lparam as *const u32).byte_add(3 * std::mem::size_of::<usize>()));
            if code == 0x70B && got == 0x202 && !what.is_null() {
                fill(dialog, &*what, true);
            }
            0
        }
        // WM_COMMAND
        0x111 => {
            match (wparam & 0xFFFF) as i32 {
                // The X and Esc come as IDCANCEL, which is the number of Help.
                HELP if lparam == 0 => _ = EndDialog(dialog, ABORT as isize),
                HELP => _ = std::process::Command::new("explorer.exe").arg("https://www.autohotkey.com/docs/v2/").spawn(),
                id @ (ABORT | EDIT | RELOAD | EXIT_APP | CONTINUE) => _ = EndDialog(dialog, id as isize),
                _ => return 0,
            }
            1
        }
        _ => 0,
    }
}
