//! AHK v2 functions that need nothing from the interpreter: math, `IsXxx`,
//! file attributes, drives, registry, windows and standard controls.

use ark_win::Utf16;
use super::{bad_parameter, error_about, error_of, find_window, resolve_control, target_window, Thrown, Value};
use ark_win::{wide, BOOL, HANDLE, HWND, POINT};
use std::ptr::{null, null_mut};

#[link(name = "user32")]
extern "system" {
    fn IsWindowEnabled(hwnd: HWND) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    fn SetFileAttributesW(path: *const u16, attrs: u32) -> BOOL;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetDiskFreeSpaceExW(root: *const u16, free: *mut u64, total: *mut u64, all_free: *mut u64) -> BOOL;
    fn GetVolumeInformationW(
        root: *const u16, label: *mut u16, label_len: u32, serial: *mut u32,
        max_name: *mut u32, flags: *mut u32, fs: *mut u16, fs_len: u32,
    ) -> BOOL;
    fn GetSystemDefaultUILanguage() -> u16;
}

#[link(name = "shell32")]
extern "system" {
    fn SHFileOperationW(op: *mut FileOp) -> i32;
    fn SHGetFolderPathW(hwnd: HWND, csidl: i32, token: HANDLE, flags: u32, path: *mut u16) -> i32;
}

#[link(name = "shlwapi")]
extern "system" {
    fn StrCmpLogicalW(a: *const u16, b: *const u16) -> i32;
    fn StrCmpIW(a: *const u16, b: *const u16) -> i32;
}

#[link(name = "version")]
extern "system" {
    fn GetFileVersionInfoSizeW(path: *const u16, zero: *mut u32) -> u32;
    fn GetFileVersionInfoW(path: *const u16, zero: u32, len: u32, data: *mut u8) -> BOOL;
    fn VerQueryValueW(data: *const u8, block: *const u16, out: *mut *const u32, len: *mut u32) -> BOOL;
}

/// `SHFILEOPSTRUCTW`, packed only in 32 bits.
#[cfg_attr(target_pointer_width = "64", repr(C))]
#[cfg_attr(target_pointer_width = "32", repr(C, packed(1)))]
struct FileOp {
    hwnd: HWND,
    func: u32,
    from: *const u16,
    to: *const u16,
    flags: u16,
    aborted: BOOL,
    mappings: *mut std::ffi::c_void,
    title: *const u16,
}

fn text_of(buf: &[u16]) -> String {
    ark_win::from_utf16(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())])
}

fn os_error(what: &str) -> Thrown {
    error_of("OSError", format!("{what}: {}", std::io::Error::last_os_error()))
}

/// A shell folder (`CSIDL_*`), such as `A_Startup`.
pub fn shell_folder(csidl: i32) -> String {
    let mut buf = [0u16; 260];
    unsafe { SHGetFolderPathW(null_mut(), csidl, null_mut(), 0, buf.as_mut_ptr()) };
    text_of(&buf)
}

/// `A_Language`: `0409`, the language of the system.
pub fn language() -> String {
    format!("{:04X}", unsafe { GetSystemDefaultUILanguage() })
}

/// The control `spec` of the window `title`, or a `TargetError`.
pub fn control(spec: &str, title: &str) -> Result<HWND, Thrown> {
    let hwnd = resolve_control(spec, find_window(title));
    if unsafe { ark_win::IsWindow(hwnd) } == 0 {
        return Err(super::no_control(spec));
    }
    Ok(hwnd)
}

pub fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { ark_win::SendMessageW(hwnd, msg, w, l) as isize }
}

/// `true` for a ComboBox / DropDownList, `false` for a ListBox.
fn is_combo(hwnd: HWND) -> Result<bool, Thrown> {
    let class = ark_win::class_name_of(hwnd).to_ascii_lowercase();
    match (class.contains("combo"), class.contains("list")) {
        (true, _) => Ok(true),
        (_, true) => Ok(false),
        _ => Err(unsupported(hwnd)),
    }
}

fn unsupported(hwnd: HWND) -> Thrown {
    error_about("TargetError", "Not supported for this control type.", &ark_win::class_name_of(hwnd))
}

fn is_tab(hwnd: HWND) -> bool {
    ark_win::class_name_of(hwnd).to_ascii_lowercase().contains("tab")
}

fn item_text(hwnd: HWND, combo: bool, index: isize) -> String {
    let (len, get) = if combo { (0x149, 0x148) } else { (0x18A, 0x189) };
    let len = send(hwnd, len, index as usize, 0);
    if len < 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 64];
    send(hwnd, get, index as usize, buf.as_mut_ptr() as isize);
    text_of(&buf)
}

/// Line `n` (from 0) of an `Edit`.
fn edit_line(hwnd: HWND, n: usize) -> String {
    let len = send(hwnd, 0xC1, send(hwnd, 0xBB, n, 0) as usize, 0);
    let mut buf = vec![0u16; len.max(0) as usize + 64];
    buf[0] = (buf.len() - 1) as u16; // EM_GETLINE reads the size from here.
    let got = send(hwnd, 0xC4, n, buf.as_mut_ptr() as isize);
    ark_win::from_utf16(&buf[..got.max(0) as usize])
}

fn edit_selection(hwnd: HWND) -> (u32, u32) {
    let (mut start, mut end) = (0u32, 0u32);
    send(hwnd, 0xB0, &mut start as *mut u32 as usize, &mut end as *mut u32 as isize);
    (start, end)
}

/// `1`, `0`, `-1` (the opposite), `On`, `Off`, `Toggle`.
fn switch(value: &str, now: bool) -> Result<bool, Thrown> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" => Ok(true),
        "0" | "off" | "false" => Ok(false),
        "-1" | "toggle" => Ok(!now),
        // The caller puts its own name.
        _ => Err(error_about("ValueError", "", value)),
    }
}

const ATTRIBUTES: [(char, u32); 8] = [
    ('R', 0x1), ('H', 0x2), ('S', 0x4), ('A', 0x20), ('N', 0x80), ('T', 0x100), ('C', 0x800), ('O', 0x1000),
];

/// `+RH-A^S`: the bits to add, to remove and to flip; without a sign the
/// letters replace what the file has.
fn change_attributes(now: u32, spec: &str) -> Result<u32, Thrown> {
    let (mut sign, mut attrs) = ('=', now);
    for c in spec.chars().filter(|c| !c.is_whitespace()) {
        if matches!(c, '+' | '-' | '^' | '=') {
            sign = c;
            continue;
        }
        let bit = ATTRIBUTES.iter().find(|(l, _)| *l == c.to_ascii_uppercase()).map(|(_, b)| *b);
        let Some(bit) = bit else {
            return Err(super::bad_parameter("FileSetAttrib", 1, spec));
        };
        if sign == '=' {
            attrs = 0;
            sign = '+';
        }
        match sign {
            '-' => attrs &= !bit,
            '^' => attrs ^= bit,
            _ => attrs |= bit,
        }
    }
    // `N` (normal) is only valid on its own.
    Ok(if attrs & !0x80 == 0 { 0x80 } else { attrs & !0x80 })
}

/// The files and folders that `FileSetAttrib` and `FileSetTime` change.
pub fn glob_paths(pattern: &str, mode: &str) -> Result<Vec<std::path::PathBuf>, Thrown> {
    let mode = mode.to_ascii_uppercase();
    let (dir, name) = pattern.split_at(pattern.rfind(['\\', '/']).map_or(0, |i| i + 1));
    let mut paths = Vec::new();
    if name.contains(['*', '?']) || mode.contains('R') {
        let mut dirs = vec![std::path::PathBuf::from(if dir.is_empty() { "." } else { dir })];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if mode.contains('R') && entry.file_type().is_ok_and(|t| t.is_dir()) {
                    dirs.push(entry.path());
                }
                if super::glob_one(name, &entry.file_name().to_string_lossy()) {
                    paths.push(entry.path());
                }
            }
        }
    } else {
        paths.push(pattern.into());
    }
    paths.retain(|path| {
        let is_dir = std::fs::symlink_metadata(path).map(|m| m.is_dir());
        is_dir.is_ok_and(|dir| mode.contains(if dir { 'D' } else { 'F' }) || !dir && !mode.contains('D'))
    });
    Ok(paths)
}

fn set_attributes(spec: &str, pattern: &str, mode: &str) -> Result<(), Thrown> {
    use std::os::windows::fs::MetadataExt;
    let mut failed = None;
    for path in glob_paths(pattern, mode)? {
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let attrs = change_attributes(meta.file_attributes(), spec)?;
        if unsafe { SetFileAttributesW(wide(&path.to_string_lossy()).as_ptr(), attrs) } == 0 {
            failed = Some(os_error("FileSetAttrib"));
        }
    }
    failed.map_or(Ok(()), Err)
}

/// `FileRecycle`: `path` may have wildcards.
fn recycle(path: &str) -> Result<(), Thrown> {
    if path.trim().is_empty() {
        return Err(error_of("ValueError", "FileRecycle: the file name is missing".into()));
    }
    // A full path: with a relative one Windows deletes for good.
    let full = std::env::current_dir().unwrap_or_default().join(path);
    let mut from = wide(&full.to_string_lossy().replace('/', "\\"));
    from.push(0);
    let mut op = FileOp {
        hwnd: null_mut(),
        func: 3,                            // FO_DELETE
        from: from.as_ptr(),
        to: null(),
        flags: 0x40 | 0x4 | 0x10 | 0x400,   // ALLOWUNDO, SILENT, NOCONFIRMATION, NOERRORUI
        aborted: 0,
        mappings: null_mut(),
        title: null(),
    };
    match unsafe { SHFileOperationW(&mut op) } {
        0 => Ok(()),
        code => Err(error_of("Error", format!("FileRecycle failed for `{path}` (0x{code:X})"))),
    }
}

fn file_version(path: &str) -> Result<String, Thrown> {
    let name = wide(path);
    unsafe {
        let len = GetFileVersionInfoSizeW(name.as_ptr(), null_mut());
        let mut data = vec![0u8; len as usize];
        let (mut info, mut info_len): (*const u32, u32) = (null(), 0);
        if len == 0
            || GetFileVersionInfoW(name.as_ptr(), 0, len, data.as_mut_ptr()) == 0
            || VerQueryValueW(data.as_ptr(), wide("\\").as_ptr(), &mut info, &mut info_len) == 0
        {
            return Err(os_error(&format!("FileGetVersion `{path}`")));
        }
        let (high, low) = (info.add(2).read_unaligned(), info.add(3).read_unaligned());
        Ok(format!("{}.{}.{}.{}", high >> 16, high & 0xFFFF, low >> 16, low & 0xFFFF))
    }
}

pub fn drive_type(root: &str) -> &'static str {
    match unsafe { GetDriveTypeW(wide(root).as_ptr()) } {
        0 => "Unknown",
        2 => "Removable",
        3 => "Fixed",
        4 => "Network",
        5 => "CDROM",
        6 => "RAMDisk",
        _ => "",
    }
}

fn drive(name: &str, path: &str) -> Result<Value, Thrown> {
    let root = if path.is_empty() { String::new() } else { format!("{}\\", path.trim_end_matches(['\\', '/'])) };
    let root_w = wide(&root);
    Ok(match name {
        "drivegettype" => Value::Str(drive_type(&root).into()),
        "drivegetcapacity" | "drivegetspacefree" | "drivegetstatus" => {
            let (mut mine, mut total, mut free) = (0, 0, 0);
            let ok = unsafe { GetDiskFreeSpaceExW(root_w.as_ptr(), &mut mine, &mut total, &mut free) } != 0;
            if name == "drivegetstatus" {
                let error = std::io::Error::last_os_error().raw_os_error();
                return Ok(Value::Str(match error {
                    _ if ok => "Ready",
                    Some(3) => "Invalid",
                    Some(21) => "NotReady",
                    Some(19) => "ReadOnly",
                    _ => "Unknown",
                }.into()));
            }
            if !ok {
                return Err(os_error(&format!("drive `{path}`")));
            }
            Value::num((if name == "drivegetcapacity" { total } else { free } / 1_048_576) as f64)
        }
        _ => {
            let (mut label, mut fs, mut serial) = ([0u16; 261], [0u16; 261], 0u32);
            let ok = unsafe {
                GetVolumeInformationW(root_w.as_ptr(), label.as_mut_ptr(), 261, &mut serial, null_mut(), null_mut(), fs.as_mut_ptr(), 261)
            };
            if ok == 0 {
                return Err(os_error(&format!("drive `{path}`")));
            }
            match name {
                "drivegetlabel" => Value::Str(text_of(&label)),
                "drivegetfilesystem" => Value::Str(text_of(&fs)),
                _ => Value::num(serial as f64),
            }
        }
    })
}

/// `IsAlpha`, `IsDigit`, ...: every character of a string; `""` passes.
fn is_kind(name: &str, value: Option<&Value>, locale: bool) -> Result<Value, Thrown> {
    let Some(Value::Str(s)) = value else {
        return Err(error_of("TypeError", format!("{name} needs a string")));
    };
    let hex = s.trim_start_matches(['+', '-']);
    let hex = hex.strip_prefix("0x").or_else(|| hex.strip_prefix("0X"));
    let s = if name == "isxdigit" { hex.unwrap_or(s) } else { s };
    Ok(Value::Bool(s.chars().all(|c| match name {
        "isdigit" => c.is_ascii_digit(),
        "isxdigit" => c.is_ascii_hexdigit(),
        "isspace" => matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C'),
        "isalpha" => c.is_ascii_alphabetic() || locale && c.is_alphabetic(),
        "isupper" => c.is_ascii_uppercase() || locale && c.is_uppercase(),
        "islower" => c.is_ascii_lowercase() || locale && c.is_lowercase(),
        _ => c.is_ascii_alphanumeric() || locale && c.is_alphanumeric(),
    })))
}

pub fn compare(a: &str, b: &str, mode: &str) -> f64 {
    let diff = |a: &str, b: &str| {
        let (mut a, mut b) = (a.utf16(), b.utf16());
        loop {
            match (a.next(), b.next()) {
                (None, None) => return 0.0,
                (x, y) if x == y => {}
                (x, y) => return x.unwrap_or(0) as f64 - y.unwrap_or(0) as f64,
            }
        }
    };
    match mode.to_ascii_lowercase().as_str() {
        "1" | "on" => a.utf16().cmp(b.utf16()) as i32 as f64,
        "logical" => unsafe { StrCmpLogicalW(wide(a).as_ptr(), wide(b).as_ptr()) as f64 },
        "locale" => unsafe { StrCmpIW(wide(a).as_ptr(), wide(b).as_ptr()) as f64 },
        _ => diff(&a.to_ascii_lowercase(), &b.to_ascii_lowercase()),
    }
}

/// `name` is one of the functions `call_builtin` sends here.
pub fn call(name: &str, args: &[Value]) -> Result<Value, Thrown> {
    let text = |i: usize| args.get(i).map(|v| v.as_text()).unwrap_or_default();
    let has = |i: usize| !text(i).is_empty();
    let done = Ok(Value::Str(String::new()));
    match name {
        "acos" | "asin" | "atan" | "ln" => {
            let n = args.first().ok_or_else(|| format!("{name} needs a number"))?.as_number()?;
            if name == "ln" && n < 0.0 || name != "ln" && name != "atan" && n.abs() > 1.0 {
                let name = super::signatures::of(name).map_or(name, |s| s.0);
                return Err(super::bad_parameter(name, 1, &args[0].as_text()));
            }
            return Ok(Value::Num(match name {
                "acos" => n.acos(),
                "asin" => n.asin(),
                "atan" => n.atan(),
                _ => n.ln(),
            }));
        }
        "isfloat" => {
            return Ok(Value::Bool(match args.first() {
                Some(Value::Num(_)) => true,
                Some(Value::Str(s)) => super::parse_ahk_number(s).is_some() && !super::looks_like_integer(s),
                _ => false,
            }))
        }
        "isalnum" | "isalpha" | "isdigit" | "islower" | "isspace" | "isupper" | "isxdigit" => {
            return is_kind(name, args.first(), text(1).eq_ignore_ascii_case("locale"))
        }
        "strcompare" => return Ok(Value::num(compare(&text(0), &text(1), &text(2)))),
        "outputdebug" => unsafe { ark_win::OutputDebugStringW(wide(&text(0)).as_ptr()) },
        "envset" => {
            let var = text(0);
            if var.is_empty() || var.contains(['=', '\0']) || text(1).contains('\0') {
                return Err(error_of("ValueError", format!("EnvSet: invalid name or value for `{var}`")));
            }
            if args.len() > 1 {
                std::env::set_var(var, text(1));
            } else {
                std::env::remove_var(var);
            }
        }
        // ---- files and drives ----
        "filegetattrib" => {
            return match super::path_attributes(&text(0), false) {
                none if none.is_empty() => Err(error_of("OSError", format!("FileGetAttrib: `{}` not found", text(0)))),
                attrs => Ok(Value::Str(attrs)),
            }
        }
        "filesetattrib" => set_attributes(&text(0), &text(1), &text(2))?,
        "filerecycle" => recycle(&text(0))?,
        "filegetversion" => return file_version(&text(0)).map(Value::Str),
        "drivegetlist" => {
            let mask = unsafe { GetLogicalDrives() };
            let letters = (0..26u8).filter(|i| mask >> i & 1 == 1).map(|i| (b'A' + i) as char);
            let wanted = text(0);
            return Ok(Value::Str(
                letters
                    .filter(|l| wanted.is_empty() || drive_type(&format!("{l}:\\")).eq_ignore_ascii_case(&wanted))
                    .collect(),
            ));
        }
        "drivegetcapacity" | "drivegetfilesystem" | "drivegetlabel" | "drivegetserial" | "drivegetspacefree"
        | "drivegetstatus" | "drivegettype" => return drive(name, &text(0)),
        // ---- registry ----
        "regcreatekey" => ark_win::reg_create_key(&text(0)).map_err(|e| error_of("OSError", e))?,
        "regdelete" => ark_win::reg_delete_value(&text(0), &text(1)).map_err(|e| error_of("OSError", e))?,
        "regdeletekey" => ark_win::reg_delete_key(&text(0)).map_err(|e| error_of("OSError", e))?,
        // ---- windows ----
        "winshow" => {
            // It is the function that finds hidden windows on its own.
            let before = ark_win::detect_hidden_windows();
            ark_win::set_detect_hidden_windows(true);
            let hwnd = target_window(&text(0));
            ark_win::set_detect_hidden_windows(before);
            unsafe { crate::show_window(hwnd?, ark_win::SW_SHOW) };
        }
        "winhide" => {
            unsafe { crate::show_window(target_window(&text(0))?, ark_win::SW_HIDE) };
        }
        "winkill" => {
            let hwnd = target_window(&text(0))?;
            let (mut reply, mut pid) = (0usize, 0u32);
            unsafe {
                ark_win::GetWindowThreadProcessId(hwnd, &mut pid);
                // SMTO_ABORTIFHUNG
                ark_win::SendMessageTimeoutW(hwnd, ark_win::WM_CLOSE, 0, 0, 2, 500, &mut reply as *mut usize as _);
                if ark_win::IsWindow(hwnd) != 0 {
                    ark_win::process_terminate(pid);
                }
            }
        }
        "winmovetop" | "winmovebottom" => {
            let after = if name == "winmovetop" { 0isize } else { 1 } as HWND;
            let flags = ark_win::SWP_NOMOVE | ark_win::SWP_NOSIZE | ark_win::SWP_NOACTIVATE;
            unsafe { crate::set_window_pos(target_window(&text(0))?, after, [0; 4], flags) };
        }
        "winredraw" => {
            unsafe { ark_win::InvalidateRect(target_window(&text(0))?, null(), 1) };
        }
        "winsettitle" => {
            unsafe { ark_win::SetWindowTextW(target_window(&text(1))?, wide(&text(0)).as_ptr()) };
        }
        "winsetenabled" => {
            let hwnd = target_window(&text(1))?;
            unsafe { ark_win::EnableWindow(hwnd, switch(&text(0), IsWindowEnabled(hwnd) != 0).map_err(|_| bad_parameter("WinSetEnabled", 1, &text(0)))? as BOOL) };
        }
        "wingetminmax" => {
            let hwnd = target_window(&text(0))?;
            let (min, max) = unsafe { (ark_win::IsIconic(hwnd) != 0, ark_win::IsZoomed(hwnd) != 0) };
            return Ok(Value::num(if min { -1.0 } else if max { 1.0 } else { 0.0 }));
        }
        "winminimizeall" | "winminimizeallundo" => unsafe {
            let bar = ark_win::FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            ark_win::PostMessageW(bar, 0x111, if name == "winminimizeall" { 419 } else { 416 }, 0);
        },
        // ---- controls: the value goes first, then the control and the window ----
        "controlsetenabled" | "controlsetchecked" | "controladditem" | "controlchooseindex" | "controlchoosestring"
        | "controldeleteitem" | "controlfinditem" | "editgetline" | "editpaste" => {
            return with_value(name, args, control(&text(1), &text(2))?)
        }
        "controlmove" => {
            let hwnd = control(&text(4), &text(5))?;
            unsafe {
                let parent = ark_win::GetParent(hwnd);
                let owner = if has(5) { target_window(&text(5))? } else { ark_win::GetAncestor(hwnd, 2) };
                let (x, y, w, h) = ark_win::window_rect(hwnd);
                let mut at = POINT { x, y };
                ark_win::ScreenToClient(owner, &mut at);
                let mut rect = [at.x, at.y, w, h];
                for (i, side) in rect.iter_mut().enumerate() {
                    if has(i) {
                        *side = args[i].as_number()? as i32;
                    }
                }
                let mut at = POINT { x: rect[0], y: rect[1] };
                ark_win::ClientToScreen(owner, &mut at);
                ark_win::ScreenToClient(parent, &mut at);
                crate::set_window_pos(hwnd, null_mut(), [at.x, at.y, rect[2], rect[3]], 0x4 | ark_win::SWP_NOACTIVATE);
            }
        }
        _ => {
            let hwnd = control(&text(0), &text(1))?;
            return Ok(match name {
                "controlshow" | "controlhide" => {
                    let how = if name == "controlshow" { ark_win::SW_SHOWNOACTIVATE } else { ark_win::SW_HIDE };
                    unsafe { crate::show_window(hwnd, how) };
                    Value::Str(String::new())
                }
                "controlgetenabled" => Value::Bool(unsafe { IsWindowEnabled(hwnd) } != 0),
                "controlgetvisible" => Value::Bool(ark_win::is_window_visible(hwnd)),
                "controlgetchecked" => Value::Bool(send(hwnd, 0xF0, 0, 0) == 1),
                "controlgetstyle" => Value::num(ark_win::window_style(hwnd) as f64),
                "controlgetexstyle" => Value::num(ark_win::window_ex_style(hwnd) as f64),
                "controlgetindex" if is_tab(hwnd) => Value::Int(send(hwnd, 0x130B, 0, 0) as i64 + 1),
                "controlgetindex" => {
                    Value::num((send(hwnd, if is_combo(hwnd)? { 0x147 } else { 0x188 }, 0, 0) + 1) as f64)
                }
                "controlgetchoice" => {
                    let combo = is_combo(hwnd)?;
                    let at = send(hwnd, if combo { 0x147 } else { 0x188 }, 0, 0);
                    if at < 0 {
                        return Err(error_of("Error", "Failed".into()));
                    }
                    Value::Str(item_text(hwnd, combo, at))
                }
                "controlgetitems" => {
                    let combo = is_combo(hwnd)?;
                    let count = send(hwnd, if combo { 0x146 } else { 0x18B }, 0, 0);
                    Value::array((0..count).map(|i| Value::Str(item_text(hwnd, combo, i))).collect())
                }
                "editgetlinecount" => Value::num(send(hwnd, 0xBA, 0, 0) as f64),
                "editgetcurrentline" => {
                    Value::num((send(hwnd, 0xC9, edit_selection(hwnd).0 as usize, 0) + 1) as f64)
                }
                "editgetcurrentcol" => {
                    let caret = edit_selection(hwnd).0 as isize;
                    let line = send(hwnd, 0xC9, caret as usize, 0);
                    Value::num((caret - send(hwnd, 0xBB, line as usize, 0) + 1) as f64)
                }
                "editgetselectedtext" => {
                    let (start, end) = edit_selection(hwnd);
                    let len = send(hwnd, 0xE, 0, 0).max(0) as usize; // WM_GETTEXTLENGTH
                    let mut buf = vec![0u16; len + 1];
                    let got = send(hwnd, 0xD, buf.len(), buf.as_mut_ptr() as isize).max(0) as usize;
                    let end = (end as usize).min(got);
                    Value::Str(ark_win::from_utf16(&buf[(start as usize).min(end)..end]))
                }
                other => return Err(format!("unknown function `{other}`").into()),
            });
        }
    }
    done
}

fn with_value(name: &str, args: &[Value], hwnd: HWND) -> Result<Value, Thrown> {
    let text = args[0].as_text();
    let wide_text = wide(&text);
    let string = wide_text.as_ptr() as isize;
    let missing = || error_of("Error", "Failed".into());
    // Tells the window, as when the user does it (CBN_SELCHANGE = LBN_SELCHANGE).
    let changed = || unsafe {
        let id = ark_win::GetWindowLongPtrW(hwnd, -12) as usize & 0xFFFF;
        ark_win::SendMessageW(ark_win::GetParent(hwnd), 0x111, id | 1 << 16, hwnd as isize);
    };
    let done = Value::Str(String::new());
    match name {
        "controlsetenabled" => unsafe {
            ark_win::EnableWindow(hwnd, switch(&text, IsWindowEnabled(hwnd) != 0).map_err(|_| bad_parameter("ControlSetEnabled", 1, &text))? as BOOL);
        },
        "controlsetchecked" => {
            let now = send(hwnd, 0xF0, 0, 0) == 1;
            if switch(&text, now).map_err(|_| bad_parameter("ControlSetChecked", 1, &text))? != now {
                // A click in the middle, with its window as the active one.
                let mut area = ark_win::RECT { left: 0, top: 0, right: 0, bottom: 0 };
                unsafe {
                    let (me, them) = (ark_win::GetCurrentThreadId(), ark_win::GetWindowThreadProcessId(hwnd, null_mut()));
                    let attached = ark_win::script_thread::attach(me, them);
                    ark_win::SetActiveWindow(ark_win::GetAncestor(hwnd, 2)); // GA_ROOT
                    ark_win::GetWindowRect(hwnd, &mut area);
                    let at = ((area.bottom - area.top) / 2) << 16 | (area.right - area.left) / 2;
                    ark_win::PostMessageW(hwnd, 0x201, 1, at as isize);
                    ark_win::PostMessageW(hwnd, 0x202, 0, at as isize);
                    if attached {
                        ark_win::AttachThreadInput(me, them, 0);
                    }
                }
            }
        }
        "editgetline" => {
            let n = args[0].as_number()?;
            if n < 1.0 || n > send(hwnd, 0xBA, 0, 0) as f64 {
                return Err(bad_parameter("EditGetLine", 1, &text));
            }
            return Ok(Value::Str(edit_line(hwnd, n as usize - 1)));
        }
        "editpaste" => {
            send(hwnd, 0xC2, 1, string);
        }
        "controladditem" => {
            return Ok(Value::num((send(hwnd, if is_combo(hwnd)? { 0x143 } else { 0x180 }, 0, string) + 1) as f64))
        }
        "controlfinditem" => {
            return match send(hwnd, if is_combo(hwnd)? { 0x158 } else { 0x1A2 }, usize::MAX, string) {
                at if at < 0 => Err(missing()),
                at => Ok(Value::num((at + 1) as f64)),
            }
        }
        "controldeleteitem" => {
            let msg = if is_combo(hwnd)? { 0x144 } else { 0x182 };
            if send(hwnd, msg, (args[0].as_number()? - 1.0) as isize as usize, 0) < 0 {
                return Err(missing());
            }
        }
        "controlchoosestring" => {
            let at = send(hwnd, if is_combo(hwnd)? { 0x14D } else { 0x18C }, usize::MAX, string);
            if at < 0 {
                return Err(missing());
            }
            changed();
            return Ok(Value::num((at + 1) as f64));
        }
        _ => {
            // `ControlChooseIndex(0)` leaves nothing selected.
            let at = args[0].as_number()? as isize - 1;
            if at < -1 {
                return Err(bad_parameter("ControlChooseIndex", 1, &text));
            }
            if is_tab(hwnd) {
                // As the user would: the tab with the focus, then the choice.
                if send(hwnd, 0x1330, at as usize, 0) < 0 || at < 0 {
                    return Err(missing());
                }
                return Ok(done);
            }
            if send(hwnd, if is_combo(hwnd)? { 0x14E } else { 0x186 }, at as usize, 0) < 0 && at != -1 {
                return Err(missing());
            }
            changed();
        }
    }
    Ok(done)
}
