//! Functions about the machine and other programs: drives, lists and menus of
//! any window, processes, regions, file times, shutdown.

use super::basics::{drive_type, glob_paths, send};
use super::{bad_parameter, error_about, error_of, target_window, Thrown, Value};
use ark_win::{wide, BOOL, HANDLE, HWND, POINT};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

type Handle = *mut std::ffi::c_void;

#[link(name = "user32")]
extern "system" {
    fn GetMenu(hwnd: HWND) -> Handle;
    fn GetSystemMenu(hwnd: HWND, revert: BOOL) -> Handle;
    fn GetSubMenu(menu: Handle, at: i32) -> Handle;
    fn GetMenuItemCount(menu: Handle) -> i32;
    fn GetMenuItemID(menu: Handle, at: i32) -> u32;
    fn GetMenuStringW(menu: Handle, at: u32, text: *mut u16, len: i32, flags: u32) -> i32;
    fn GetLayeredWindowAttributes(hwnd: HWND, key: *mut u32, alpha: *mut u8, flags: *mut u32) -> BOOL;
    fn ExitWindowsEx(flags: u32, reason: u32) -> BOOL;
    fn BlockInput(on: BOOL) -> BOOL;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateRectRgn(l: i32, t: i32, r: i32, b: i32) -> Handle;
    fn CreateEllipticRgn(l: i32, t: i32, r: i32, b: i32) -> Handle;
    fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> Handle;
    fn CreatePolygonRgn(points: *const POINT, count: i32, mode: i32) -> Handle;
}

#[link(name = "kernel32")]
extern "system" {
    fn SetVolumeLabelW(root: *const u16, label: *const u16) -> BOOL;
    fn CreateFileW(p: *const u16, access: u32, share: u32, sec: *const u8, how: u32, flags: u32, model: HANDLE) -> HANDLE;
    fn DeviceIoControl(
        h: HANDLE, code: u32, input: *const u8, len: u32, out: *mut u8, out_len: u32, got: *mut u32, over: *mut u8,
    ) -> BOOL;
    fn CloseHandle(h: HANDLE) -> BOOL;
    fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    fn SetPriorityClass(process: HANDLE, class: u32) -> BOOL;
    fn WriteProcessMemory(process: HANDLE, at: usize, bytes: *const u8, len: usize, done: *mut usize) -> BOOL;
    fn SystemTimeToFileTime(time: *const [u16; 8], out: *mut u64) -> BOOL;
    fn LocalFileTimeToFileTime(local: *const u64, out: *mut u64) -> BOOL;
    fn GetSystemTimeAsFileTime(out: *mut u64);
    fn SetFileTime(h: HANDLE, made: *const u64, read: *const u64, written: *const u64) -> BOOL;
    fn CopyFileW(from: *const u16, to: *const u16, keep: BOOL) -> BOOL;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    fn Process32FirstW(snapshot: HANDLE, entry: *mut ProcessEntry) -> BOOL;
    fn Process32NextW(snapshot: HANDLE, entry: *mut ProcessEntry) -> BOOL;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: HANDLE, access: u32, token: *mut HANDLE) -> BOOL;
    fn LookupPrivilegeValueW(system: *const u16, name: *const u16, luid: *mut u64) -> BOOL;
    fn AdjustTokenPrivileges(token: HANDLE, off: BOOL, new: *const Privilege, len: u32, old: *mut u8, got: *mut u32) -> BOOL;
}

#[link(name = "shell32")]
extern "system" {
    fn SHEmptyRecycleBinW(hwnd: HWND, root: *const u16, flags: u32) -> i32;
}

#[link(name = "winmm")]
extern "system" {
    fn mciSendStringW(command: *const u16, answer: *mut u16, len: u32, callback: HWND) -> u32;
}

#[repr(C, packed(4))]
struct Privilege {
    count: u32,
    luid: u64,
    attributes: u32,
}

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    exe: [u16; 260],
}

/// Error `code` of Windows as AHK tells it: `(5) Access is denied.`
pub fn windows_error(code: u32) -> Thrown {
    let text = std::io::Error::from_raw_os_error(code as i32).to_string();
    let text = text.rfind(" (os error").map_or(text.as_str(), |at| &text[..at]);
    let mut error = super::ErrorValue::new("OSError", format!("({code}) {text}"));
    error.number = Some(code);
    Thrown::from(Value::Error(std::sync::Arc::new(error)))
}

pub fn last_error() -> Thrown {
    windows_error(unsafe { ark_win::GetLastError() })
}

fn done() -> Value {
    Value::Str(String::new())
}

/// The caret of the active window, on the screen.
pub fn caret() -> Option<(i32, i32)> {
    let mut info = ark_win::GuiThreadInfo { cb_size: std::mem::size_of::<ark_win::GuiThreadInfo>() as u32, ..Default::default() };
    unsafe {
        let mut pid = 0;
        let thread = ark_win::GetWindowThreadProcessId(ark_win::foreground_hwnd(), &mut pid);
        if ark_win::GetGUIThreadInfo(thread, &mut info) == 0 || info.hwnd_caret.is_null() {
            return None;
        }
        let mut at = POINT { x: info.rc_caret.left, y: info.rc_caret.top };
        ark_win::ClientToScreen(info.hwnd_caret, &mut at);
        Some((at.x, at.y))
    }
}

// ---- windows ----

fn region(spec: &str) -> Option<Handle> {
    let number = |t: &str| -> i32 {
        let end = t.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *i == 0 && matches!(c, '-' | '+'))).map_or(t.len(), |(i, _)| i);
        t[..end].parse().unwrap_or(0)
    };
    let mut points = Vec::new();
    let (mut w, mut h, mut round, mut ellipse, mut mode) = (None, None, None, false, 1);
    for word in spec.split([' ', '\t']).filter(|w| !w.is_empty()) {
        let first = word.chars().next()?;
        let rest = &word[first.len_utf8()..];
        match first.to_ascii_uppercase() {
            '0'..='9' | '-' | '+' => {
                let dash = rest.find('-')? + 1;
                points.push(POINT { x: number(word), y: number(&word[dash + 1..]) });
            }
            'E' => ellipse = true,
            'R' if rest.is_empty() => round = Some((30, 30)),
            'R' => round = Some((number(rest), rest.split_once('-').map_or(number(rest), |(_, h)| number(h)))),
            'W' if rest.get(..3).is_some_and(|r| r.eq_ignore_ascii_case("ind")) => mode = 2,
            'W' => w = Some(number(rest)),
            'H' => h = Some(number(rest)),
            _ => return None,
        }
    }
    let POINT { x, y } = *points.first()?;
    let made = unsafe {
        match (w, h, round) {
            (Some(w), Some(h), _) if ellipse => CreateEllipticRgn(x, y, x + w, y + h),
            (Some(w), Some(h), Some((rw, rh))) => CreateRoundRectRgn(x, y, x + w, y + h, rw, rh),
            (Some(w), Some(h), None) => CreateRectRgn(x, y, x + w, y + h),
            // No polygon: what `SetWindowRgn` says of it.
            _ if points.len() < 2 => return Some(null_mut()),
            _ => CreatePolygonRgn(points.as_ptr(), points.len() as i32, mode),
        }
    };
    (!made.is_null()).then_some(made)
}

/// The item of a menu that `want` names: `3&` or how its text starts.
fn menu_item(menu: Handle, want: &str) -> Option<i32> {
    let count = unsafe { GetMenuItemCount(menu) };
    let mut buf = [0u16; 1024];
    if let Some(n) = want.strip_suffix('&').and_then(|n| n.parse::<i32>().ok()) {
        return Some(n - 1).filter(|n| (0..count).contains(n));
    }
    let want = want.to_lowercase();
    (0..count).find(|i| {
        let len = unsafe { GetMenuStringW(menu, *i as u32, buf.as_mut_ptr(), 1024, 0x400) }.max(0) as usize; // MF_BYPOSITION
        let text = ark_win::from_utf16(&buf[..len]).to_lowercase();
        text.starts_with(&want) || text.replace('&', "").starts_with(&want)
    })
}

fn menu_select(hwnd: HWND, path: &[String]) -> Result<(), Thrown> {
    let system = path[0] == "0&";
    let mut menu = unsafe { if system { GetSystemMenu(hwnd, 0) } else { GetMenu(hwnd) } };
    if menu.is_null() {
        return Err(error_of("TargetError", "Non-existent or unsupported menu.".into()));
    }
    let (mut id, mut last) = (None, 0);
    for (i, want) in path.iter().enumerate().skip(system as usize) {
        if want.is_empty() {
            break;
        }
        let bad = || bad_parameter("MenuSelect", i + 3, want);
        if menu.is_null() {
            return Err(bad());
        }
        last = i;
        let at = menu_item(menu, want).ok_or_else(bad)?;
        let item = unsafe { GetMenuItemID(menu, at) };
        id = Some(item).filter(|id| *id != u32::MAX);
        menu = unsafe { GetSubMenu(menu, at) };
    }
    let Some(id) = id else { return Err(bad_parameter("MenuSelect", last + 3, &path[last])) };
    let msg = if system { 0x112 } else { 0x111 }; // WM_SYSCOMMAND, WM_COMMAND
    unsafe { ark_win::PostMessageW(hwnd, msg, id as usize, 0) };
    Ok(())
}

/// Memory of the program that owns a window.
struct Remote {
    process: HANDLE,
    at: usize,
}

impl Remote {
    fn new(hwnd: HWND, size: usize) -> Option<Self> {
        unsafe {
            let mut pid = 0;
            ark_win::GetWindowThreadProcessId(hwnd, &mut pid);
            // PROCESS_VM_OPERATION | READ | WRITE | QUERY_INFORMATION
            let process = OpenProcess(0x8 | 0x10 | 0x20 | 0x400, 0, pid);
            if process.is_null() {
                return None;
            }
            // MEM_COMMIT, PAGE_READWRITE
            let at = ark_win::VirtualAllocEx(process as _, null_mut(), size, 0x1000, 0x4) as usize;
            let remote = Remote { process, at };
            (at != 0).then_some(remote)
        }
    }
    fn write(&self, at: usize, bytes: &[u8]) {
        unsafe { WriteProcessMemory(self.process, self.at + at, bytes.as_ptr(), bytes.len(), null_mut()) };
    }
    fn read(&self, at: usize, bytes: &mut [u8]) {
        let mut got = 0usize;
        unsafe { ark_win::ReadProcessMemory(self.process as _, (self.at + at) as _, bytes.as_mut_ptr() as _, bytes.len(), &mut got) };
    }
    /// 8 bytes a pointer, or 4 in a 32-bit program.
    fn wide_pointers(&self) -> bool {
        let is_32 = |p: HANDLE| {
            let mut wow = 0;
            unsafe { ark_win::IsWow64Process(p, &mut wow) != 0 && wow != 0 }
        };
        // A 32-bit ARK on a 32-bit Windows is not under WOW64 either.
        !is_32(self.process) && (cfg!(target_pointer_width = "64") || is_32(unsafe { ark_win::GetCurrentProcess() }))
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        unsafe {
            if self.at != 0 {
                ark_win::VirtualFreeEx(self.process as _, self.at as _, 0, 0x8000); // MEM_RELEASE
            }
            CloseHandle(self.process);
        }
    }
}

fn list_view(options: &str, hwnd: HWND) -> Result<Value, Thrown> {
    let bad = || bad_parameter("ListViewGetContent", 1, options);
    let (mut count, mut selected, mut focused, mut column) = (false, false, false, None);
    for word in options.split_whitespace() {
        match word.to_ascii_lowercase().as_str() {
            "count" => count = true,
            "selected" => selected = true,
            "focused" => focused = true,
            "col" => column = Some(0),
            // AHK looks past what it does not know.
            w => {
                if let Some(n) = w.strip_prefix("col") {
                    column = Some(n.parse().unwrap_or(0));
                }
            }
        }
    }
    let ask = |msg: u32, w: usize, l: isize| {
        let mut reply = 0usize;
        // SMTO_ABORTIFHUNG
        let ok = unsafe { ark_win::SendMessageTimeoutW(hwnd, msg, w, l as _, 2, 2000, &mut reply as *mut usize as _) };
        (ok != 0).then_some(reply as isize)
    };
    let header = ask(0x101F, 0, 0).unwrap_or(0) as HWND; // LVM_GETHEADER
    let columns = if header.is_null() { -1 } else { send(header, 0x1200, 0, 0) }; // HDM_GETITEMCOUNT
    let rows = ask(0x1004, 0, 0).ok_or_else(|| error_of("Error", "Failed".into()))?; // LVM_GETITEMCOUNT
    // LVM_GETNEXTITEM: LVNI_FOCUSED 1, LVNI_SELECTED 2.
    let next = |from: isize, flag: isize| ask(0x100C, from as usize, flag).unwrap_or(-1);
    if count {
        return Ok(Value::Int(match () {
            _ if focused => next(-1, 1) + 1,
            _ if selected => ask(0x1032, 0, 0).unwrap_or(0), // LVM_GETSELECTEDCOUNT
            _ if column.is_some() => columns,
            _ => rows,
        } as i64));
    }
    let shown = match column {
        Some(n) if n < 1 || columns >= 0 && n > columns => return Err(bad()),
        Some(n) => n - 1..n,
        None => 0..columns.max(1),
    };
    let chosen: Vec<isize> = if selected || focused {
        let flag = focused as isize | (selected as isize) << 1;
        std::iter::successors(Some(next(-1, flag)), |at| Some(next(*at, flag))).take_while(|at| *at >= 0).collect()
    } else {
        (0..rows).collect()
    };
    const TEXT: usize = 128;
    const LEN: usize = 8192;
    let Some(remote) = Remote::new(hwnd, TEXT + LEN * 2) else { return Err(last_error()) };
    let wide_pointers = remote.wide_pointers();
    let text = |row: isize, column: isize| {
        // LVITEM: mask, item, subitem, state, stateMask, text, textMax
        let mut item = vec![0u8; TEXT];
        item[0] = 1; // LVIF_TEXT
        item[8..12].copy_from_slice(&(column as i32).to_ne_bytes());
        let at = remote.at + TEXT;
        if wide_pointers {
            item[24..32].copy_from_slice(&(at as u64).to_ne_bytes());
            item[32..36].copy_from_slice(&(LEN as u32 - 1).to_ne_bytes());
        } else {
            item[20..24].copy_from_slice(&(at as u32).to_ne_bytes());
            item[24..28].copy_from_slice(&(LEN as u32 - 1).to_ne_bytes());
        }
        remote.write(0, &item);
        let len = ask(0x1073, row as usize, remote.at as isize).unwrap_or(0).clamp(0, LEN as isize - 1) as usize; // LVM_GETITEMTEXTW
        let mut bytes = vec![0u8; len * 2];
        remote.read(TEXT, &mut bytes);
        ark_win::from_utf16(&bytes.chunks_exact(2).map(|b| u16::from_ne_bytes([b[0], b[1]])).collect::<Vec<_>>())
    };
    let row = |r: isize| shown.clone().map(|c| text(r, c)).collect::<Vec<_>>().join("\t");
    Ok(Value::Str(chosen.into_iter().map(row).collect::<Vec<_>>().join("\n")))
}

// ---- drives ----

fn drive_command(name: &str, drive: &str) -> Result<Value, Thrown> {
    if drive.is_empty() {
        // The first CD drive.
        let door = if name == "driveretract" { "closed" } else { "open" };
        let rc = unsafe { mciSendStringW(wide(&format!("set cdaudio door {door} wait")).as_ptr(), null_mut(), 0, null_mut()) };
        return if rc == 0 { Ok(done()) } else { Err(error_of("Error", "Failed".into())) };
    }
    let letter = drive.chars().next().unwrap_or_default();
    let path = format!("\\\\.\\{letter}:");
    unsafe {
        // GENERIC_READ, shared, OPEN_EXISTING
        let h = CreateFileW(wide(&path).as_ptr(), 0x8000_0000, 3, null(), 3, 0, null_mut());
        if h as isize == -1 {
            return Err(last_error());
        }
        let (code, input): (u32, &[u8]) = match name {
            "driveeject" => (0x2D_4808, &[]),
            "driveretract" => (0x2D_480C, &[]),
            "drivelock" => (0x2D_4804, &[1]),
            _ => (0x2D_4804, &[0]),
        };
        let mut got = 0;
        let ok = DeviceIoControl(h, code, input.as_ptr(), input.len() as u32, null_mut(), 0, &mut got, null_mut());
        let result = if ok != 0 { Ok(done()) } else { Err(last_error()) };
        CloseHandle(h);
        result
    }
}

// ---- files ----

/// A local `YYYYMMDDHH24MISS` as a file time; "": now.
fn file_time(stamp: &str) -> Option<u64> {
    let mut out = 0u64;
    unsafe {
        if stamp.is_empty() {
            GetSystemTimeAsFileTime(&mut out);
            return Some(out);
        }
        let p = super::datetime::Parts::from_stamp(stamp)?;
        let time = [p.year as u32, p.month, 0, p.day, p.hour, p.minute, p.second, 0].map(|n: u32| n as u16);
        let mut local = 0;
        (SystemTimeToFileTime(&time, &mut local) != 0 && LocalFileTimeToFileTime(&local, &mut out) != 0).then_some(out)
    }
}

fn set_file_time(stamp: &str, pattern: &str, which: &str, mode: &str) -> Result<(), Thrown> {
    let time = file_time(stamp).ok_or_else(|| bad_parameter("FileSetTime", 1, stamp))?;
    let mut failed = 0;
    let paths = glob_paths(pattern, mode)?;
    for path in paths {
        unsafe {
            // FILE_WRITE_ATTRIBUTES, shared, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS
            let h = CreateFileW(wide(&path.to_string_lossy()).as_ptr(), 0x100, 7, null(), 3, 0x0200_0000, null_mut());
            if h as isize == -1 {
                failed += 1;
                continue;
            }
            let to = |on: bool| if on { &time as *const u64 } else { null() };
            let w = which.chars().next().map(|c| c.to_ascii_uppercase());
            if SetFileTime(h, to(w == Some('C')), to(w == Some('A')), to(!matches!(w, Some('C' | 'A')))) == 0 {
                failed += 1;
            }
            CloseHandle(h);
        }
    }
    if failed > 0 { Err(error_about("Error", "Failed", &failed.to_string())) } else { Ok(()) }
}

// ---- processes ----

pub fn parent_of(pid: u32) -> Option<u32> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(2, 0); // TH32CS_SNAPPROCESS
        let mut entry: ProcessEntry = std::mem::zeroed();
        entry.size = std::mem::size_of::<ProcessEntry>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        let mut parent = None;
        while more != 0 && parent.is_none() {
            parent = (entry.pid == pid).then_some(entry.parent);
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        parent
    }
}

pub fn set_priority(level: &str, pid: u32) -> Result<(), Thrown> {
    let lower = level.to_ascii_lowercase();
    let class = match lower.as_str() {
        "l" | "low" => 0x40,
        "b" | "belownormal" => 0x4000,
        "n" | "normal" => 0x20,
        "a" | "abovenormal" => 0x8000,
        "h" | "high" => 0x80,
        "r" | "realtime" => 0x100,
        _ => return Err(bad_parameter("ProcessSetPriority", 1, level)),
    };
    unsafe {
        let h = OpenProcess(0x200, 0, pid); // PROCESS_SET_INFORMATION
        if h.is_null() {
            return Err(last_error());
        }
        let result = if SetPriorityClass(h, class) != 0 { Ok(()) } else { Err(last_error()) };
        CloseHandle(h);
        result
    }
}

fn shutdown(flags: u32) -> Result<(), Thrown> {
    unsafe {
        let mut token = null_mut();
        // TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY
        if OpenProcessToken(ark_win::GetCurrentProcess(), 0x20 | 0x8, &mut token) != 0 {
            let mut luid = 0;
            LookupPrivilegeValueW(null(), wide("SeShutdownPrivilege").as_ptr(), &mut luid);
            let new = Privilege { count: 1, luid, attributes: 2 }; // SE_PRIVILEGE_ENABLED
            AdjustTokenPrivileges(token, 0, &new, 0, null_mut(), null_mut());
            CloseHandle(token);
        }
        if ExitWindowsEx(flags, 0) == 0 { Err(last_error()) } else { Ok(()) }
    }
}

// ---- BlockInput ----

/// Whether `Send` (1) and the mouse functions (2) block what the user does.
static BLOCK_WHILE: AtomicU8 = AtomicU8::new(0);
static BLOCKED: AtomicBool = AtomicBool::new(false);

fn block(on: bool) {
    BLOCKED.store(on, Relaxed);
    unsafe { BlockInput(on as BOOL) };
}

/// Keeps the user out while the script types or moves the mouse.
#[must_use]
pub struct Blocking(bool);

impl Blocking {
    pub fn new(mouse: bool) -> Self {
        let on = BLOCK_WHILE.load(Relaxed) & if mouse { 2 } else { 1 } != 0 && !BLOCKED.load(Relaxed);
        if on {
            unsafe { BlockInput(1) };
        }
        Blocking(on)
    }
}

impl Drop for Blocking {
    fn drop(&mut self) {
        if self.0 {
            unsafe { BlockInput(0) };
        }
    }
}

/// `SetRegView`: what is added to the access of every key, and its name.
pub fn reg_view(view: &str) -> Option<(u32, &'static str)> {
    Some(match view.to_ascii_lowercase().as_str() {
        "32" => (0x200, "32"),
        "64" => (0x100, "64"),
        "default" => (0, "Default"),
        _ => return None,
    })
}

pub fn call(name: &str, args: &[Value], control: impl Fn(&str, &str) -> Result<HWND, Thrown>) -> Result<Value, Thrown> {
    let text = |i: usize| args.get(i).map(|v| v.as_text()).unwrap_or_default();
    match name {
        "blockinput" => {
            let mode = text(0);
            match mode.to_ascii_lowercase().as_str() {
                "on" | "1" => block(true),
                "off" | "0" => block(false),
                "send" => BLOCK_WHILE.store(1, Relaxed),
                "mouse" => BLOCK_WHILE.store(2, Relaxed),
                "sendandmouse" => BLOCK_WHILE.store(3, Relaxed),
                "default" => BLOCK_WHILE.store(0, Relaxed),
                "mousemove" => ark_hotkey::hook::block_mouse_move(true),
                "mousemoveoff" => ark_hotkey::hook::block_mouse_move(false),
                _ => return Err(bad_parameter("BlockInput", 1, &mode)),
            }
        }
        "controlshowdropdown" | "controlhidedropdown" => {
            let hwnd = control(&text(0), &text(1))?;
            send(hwnd, 0x14F, (name == "controlshowdropdown") as usize, 0); // CB_SHOWDROPDOWN
        }
        "listviewgetcontent" => return list_view(&text(0), control(&text(1), &text(2))?),
        "menuselect" => {
            let hwnd = target_window(&text(0))?;
            let path: Vec<String> = (2..9).map(text).collect();
            menu_select(hwnd, &path)?;
        }
        "wingettranscolor" => {
            let hwnd = target_window(&text(0))?;
            let (mut key, mut alpha, mut flags) = (0u32, 0u8, 0u32);
            let ok = unsafe { GetLayeredWindowAttributes(hwnd, &mut key, &mut alpha, &mut flags) } != 0;
            if ok && flags & 1 != 0 {
                let [r, g, b, _] = key.to_le_bytes();
                return Ok(Value::Str(format!("0x{r:02X}{g:02X}{b:02X}")));
            }
        }
        "winsetregion" => {
            let hwnd = target_window(&text(1))?;
            let spec = text(0);
            let made = if spec.is_empty() { null_mut() } else { region(&spec).ok_or_else(|| bad_parameter("WinSetRegion", 1, &spec))? };
            if made.is_null() && !spec.is_empty() {
                return Err(windows_error(87));
            }
            if unsafe { ark_win::SetWindowRgn(hwnd, made, 1) } == 0 {
                return Err(last_error());
            }
        }
        "winactivatebottom" => {
            let all = super::find_windows(&text(0));
            let hwnd = all.last().copied().ok_or_else(|| super::no_window(&text(0)))?;
            super::activate(hwnd);
        }
        "drivelock" | "driveunlock" if text(0).is_empty() => {
            return Err(bad_parameter(if name == "drivelock" { "DriveLock" } else { "DriveUnlock" }, 1, ""))
        }
        "driveeject" | "driveretract" | "drivelock" | "driveunlock" => return drive_command(name, &text(0)),
        "drivesetlabel" => {
            let root = format!("{}\\", text(0).trim_end_matches(['\\', '/']));
            if root.len() == 1 {
                return Err(windows_error(3));
            }
            if unsafe { SetVolumeLabelW(wide(&root).as_ptr(), wide(&text(1)).as_ptr()) } == 0 {
                return Err(last_error());
            }
        }
        "drivegetstatuscd" => {
            let drive = text(0);
            let mut answer = [0u16; 128];
            let mut ask = |command: String| {
                let rc = unsafe { mciSendStringW(wide(&command).as_ptr(), answer.as_mut_ptr(), 128, null_mut()) };
                let end = answer.iter().position(|c| *c == 0).unwrap_or(0);
                (rc == 0).then(|| ark_win::from_utf16(&answer[..end]))
            };
            let failed = || error_of("Error", "Failed".into());
            if drive.is_empty() {
                return ask("status cdaudio mode".into()).map(Value::Str).ok_or_else(failed);
            }
            let root = format!("{}\\", drive.trim_end_matches(['\\', '/']));
            if drive_type(&root) != "CDROM" {
                return Err(failed());
            }
            ask(format!("open {drive} type cdaudio alias ark_cd wait shareable")).ok_or_else(failed)?;
            let mode = ask("status ark_cd mode".into());
            ask("close ark_cd wait".into());
            return mode.map(Value::Str).ok_or_else(failed);
        }
        "filerecycleempty" => {
            let root = text(0);
            let root = wide(&root);
            let at = if root.len() > 1 { root.as_ptr() } else { null() };
            let rc = unsafe { SHEmptyRecycleBinW(null_mut(), at, 1 | 2 | 4) }; // No question, no progress, no sound.
            if rc != 0 {
                return Err(windows_error(rc as u32));
            }
        }
        "filesettime" => set_file_time(&text(0), &text(1), &text(2), &text(3))?,
        "fileinstall" => {
            let keep = !args.get(2).is_some_and(|v| v.truthy());
            if let Some(files) = INSTALLED.get() {
                let (_, data) = files
                    .iter()
                    .find(|f| f.0.eq_ignore_ascii_case(&text(0)))
                    .ok_or_else(|| windows_error(1812))?; // ERROR_RESOURCE_DATA_NOT_FOUND
                let mut open = std::fs::OpenOptions::new();
                open.write(true).create_new(keep).create(!keep).truncate(!keep);
                let done = open.open(text(1)).and_then(|mut f| std::io::Write::write_all(&mut f, data));
                return match done {
                    Ok(()) => Ok(Value::Null),
                    Err(e) => Err(windows_error(e.raw_os_error().unwrap_or(5) as u32)),
                };
            }
            if unsafe { CopyFileW(wide(&text(0)).as_ptr(), wide(&text(1)).as_ptr(), keep as BOOL) } == 0 {
                return Err(last_error());
            }
        }
        "monitorgetname" => {
            let n = match args.first() {
                Some(v) if v.as_number()? != 0.0 => v.as_number()? as usize,
                _ => ark_win::monitor_primary(),
            };
            let name = ark_win::monitor_name(n).ok_or_else(|| bad_parameter("MonitorGetName", 1, &text(0)))?;
            return Ok(Value::Str(name));
        }
        "shutdown" => shutdown(args[0].as_number()? as u32)?,
        "sysgetipaddresses" => {
            return Ok(Value::array(ark_win::ip_addresses().into_iter().map(Value::Str).collect()));
        }
        _ => return Err(format!("unknown function `{name}`").into()),
    }
    Ok(done())
}

/// What a compiled script carries for `FileInstall`.
pub static INSTALLED: std::sync::OnceLock<Vec<(String, Vec<u8>)>> = std::sync::OnceLock::new();

/// CapsLock off until it goes out of scope.
pub struct CapsOff;

impl CapsOff {
    pub fn new() -> Self {
        ark_hotkey::send::send_key(0x14, false);
        ark_hotkey::send::send_key(0x14, true);
        CapsOff
    }
}

impl Drop for CapsOff {
    fn drop(&mut self) {
        ark_hotkey::send::send_key(0x14, false);
        ark_hotkey::send::send_key(0x14, true);
    }
}

/// `Run` after `RunAs`: the process and its number.
pub fn start_as(user: &str, password: &str, domain: &str, command: &str, dir: &str, show: i32) -> Option<(HANDLE, u32)> {
    #[repr(C)]
    struct Startup {
        cb: u32,
        names: [*mut u16; 3],
        place: [u32; 7],
        flags: u32,
        show: u16,
        reserved: u16,
        more: *mut u8,
        handles: [HANDLE; 3],
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn CreateProcessWithLogonW(user: *const u16, domain: *const u16, password: *const u16, flags: u32, app: *const u16, command: *mut u16, creation: u32, env: *const u8, dir: *const u16, startup: *const Startup, out: *mut [usize; 3]) -> i32;
    }
    let or_null = |text: &str, buffer: &Vec<u16>| if text.is_empty() { std::ptr::null() } else { buffer.as_ptr() };
    let (domain_w, dir_w, mut command) = (wide(domain), wide(dir), wide(command));
    let mut out = [0usize; 3];
    unsafe {
        let mut startup: Startup = std::mem::zeroed();
        startup.cb = std::mem::size_of::<Startup>() as u32;
        startup.flags = 1; // STARTF_USESHOWWINDOW
        startup.show = show as u16;
        let ok = CreateProcessWithLogonW(
            wide(user).as_ptr(), or_null(domain, &domain_w), wide(password).as_ptr(), 1, std::ptr::null(),
            command.as_mut_ptr(), 0, std::ptr::null(), or_null(dir, &dir_w), &startup, &mut out,
        );
        if ok == 0 {
            return None;
        }
        ark_win::CloseHandle(out[1] as HANDLE);
        Some((out[0] as HANDLE, ark_win::GetProcessId(out[0] as HANDLE)))
    }
}
