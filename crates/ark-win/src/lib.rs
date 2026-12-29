//! Minimal, dependency-free Win32 bindings.
//!
//! Only what AutoRustKey needs today: low-level input hooks, input injection,
//! key state, the message loop and a couple of helpers.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

pub mod callback;
pub mod com;
pub mod dialog;
pub mod foreign;
pub mod script_thread;
pub mod gdiplus;
pub mod print;
pub mod sound;
pub mod uia;

use std::ffi::c_void;
use std::collections::HashMap;
use std::sync::Mutex;

pub type HWND = *mut c_void;
pub type HANDLE = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HHOOK = *mut c_void;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type BOOL = i32;
pub type UINT = u32;
pub type DWORD = u32;
pub type ATOM = u16;

/// `SYSTEMTIME` as `GetLocalTime`/`GetSystemTime` fill it in. All fields are
/// 16-bit words; `day_of_week` is 0 = Sunday.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SystemTime {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

impl SystemTime {
    /// Local time, or the epoch if the FFI call fails to fill the struct.
    pub fn local() -> Self {
        let mut st = Self::default();
        unsafe { GetLocalTime(&mut st) };
        st
    }

    /// UTC.
    pub fn utc() -> Self {
        let mut st = Self::default();
        unsafe { GetSystemTime(&mut st) };
        st
    }

    /// `YYYYMMDDHHMMSS`, the AHK `A_Now` format.
    pub fn stamp(&self) -> String {
        format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// The same stamp as a number: dates sort and compare like an `i64`, which
    /// is what `DateTime` / `MonthCal` need (a string would need parsing).
    pub fn stamp_i64(&self) -> i64 {
        (self.year as i64) * 10_000_000_000
            + (self.month as i64) * 100_000_000
            + (self.day as i64) * 1_000_000
            + (self.hour as i64) * 10_000
            + (self.minute as i64) * 100
            + (self.second as i64)
    }

    /// `YYYY-MM-DD HH:MM:SS`, for logs.
    pub fn iso(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// 1 = Sunday … 7 = Saturday, as `A_WDay`.
    pub fn wday(&self) -> u16 {
        self.day_of_week + 1
    }

    /// Day of the year, 1-based, as `A_YDay`.
    pub fn yday(&self) -> u16 {
        const CUM: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        let leap = (self.year % 4 == 0 && self.year % 100 != 0) || self.year % 400 == 0;
        let extra = if leap && self.month > 2 { 1 } else { 0 };
        CUM[(self.month.clamp(1, 12) - 1) as usize] + self.day + extra
    }

    /// ISO week number (1–53).
    pub fn iso_week(&self) -> u16 {
        // Days since the Monday of week 1, computed from the day of the year
        // and the weekday. Good enough for `A_YWeek` and cheaper than a full
        // calendar implementation.
        let yday = self.yday() as i32;
        let wday_mon = ((self.day_of_week as i32 + 6) % 7) + 1; // 1 = Monday
        let week = (yday - wday_mon + 10) / 7;
        week.clamp(1, 53) as u16
    }
}
pub type HDC = *mut c_void;
pub type HCURSOR = *mut c_void;

pub type ULONG_PTR = usize;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub f_erase: BOOL,
    pub rc_paint: RECT,
    pub f_restore: BOOL,
    pub f_inc_update: BOOL,
    pub rgb_reserved: [u8; 32],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WNDCLASSEXW {
    pub cb_size: UINT,
    pub style: UINT,
    pub lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    pub cb_cls_extra: i32,
    pub cb_wnd_extra: i32,
    pub h_instance: HINSTANCE,
    pub h_icon: *mut c_void,
    pub h_cursor: HCURSOR,
    pub h_brush: *mut c_void,
    pub lpsz_menu_name: *const u16,
    pub lpsz_class_name: *const u16,
    pub h_icon_sm: *mut c_void,
}

pub const GWLP_USERDATA: i32 = -21;
/// `GetWindowLongPtrW(hwnd, GWL_STYLE)` — needed to recompute the outer
/// window rectangle from a client size (`Gui.Move`).
pub const GWL_STYLE: i32 = -16;
/// `GWL_EXSTYLE` — the extended style word (`WS_EX_TOPMOST`, `WS_EX_TOOLWINDOW`…).
/// Exposed through `WinGetExStyle`, the companion of `WinGetStyle`.
pub const GWL_EXSTYLE: i32 = -20;
/// `SetWindowPos` flags: keep the Z order and do not steal focus.
pub const SWP_NOZORDER: UINT = 0x0004;
pub const SWP_NOACTIVATE: UINT = 0x0010;
/// No cambiar el tamaño (para mover o centrar sin tocar la caja).
pub const SWP_NOSIZE: UINT = 0x0001;
/// No cambiar la posición (para redimensionar en el sitio).
pub const SWP_NOMOVE: UINT = 0x0002;
/// `SWP_FRAMECHANGED`: recalcula el marco tras cambiar el estilo con
/// `SetWindowLongPtrW(GWL_STYLE, …)` (ventanas `-Caption`).
pub const SWP_FRAMECHANGED: UINT = 0x0020;
/// `HWND_TOPMOST`: `SetWindowPos` with this as `hWndInsertAfter` pins the
/// window above every other (AHK v2 `Gui("AlwaysOnTop")`).
pub const HWND_TOPMOST: HWND = -1isize as HWND;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_DESTROY: u32 = 0x0002;
/// `WM_COMMAND`: a menu item (or accelerator, or control) was chosen. For a
/// menu **bar** (`Gui.MenuBar`) the chosen item's id arrives in `wParam & 0xFFFF`
/// and must be routed to the script's handler.
pub const WM_COMMAND: u32 = 0x0111;
/// `WM_SIZE`: the client area changed (maximize, restore, drag-resize).
pub const WM_SIZE: u32 = 0x0005;
/// `WM_GETMINMAXINFO`: the system asks how small/large the window may be
/// dragged. Used to enforce a minimum size (`MinSize=`).
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
/// `WM_NCHITTEST`: the system asks which part of the window is under the
/// mouse. A caption-less window (`-Caption`) answers `HTCAPTION` on its top
/// strip so the user can still drag it.
pub const WM_NCHITTEST: u32 = 0x0084;
/// Returned by `WM_NCHITTEST` to say "this is the title bar" (drag area).
pub const HTCAPTION: isize = 2;
pub const WM_ERASEBKGND: u32 = 0x0014;

// ---- Menus (`Menu()` de AHK v2) --------------------------------------------
pub type HMENU = *mut c_void;

#[repr(C)]
pub struct MENUITEMINFOW {
    pub cb_size: UINT,
    pub f_mask: UINT,
    pub f_type: UINT,
    pub f_state: UINT,
    pub w_id: UINT,
    pub h_sub_menu: HMENU,
    pub hbmp_checked: *mut c_void,
    pub hbmp_unchecked: *mut c_void,
    pub dw_item_data: usize,
    pub dw_type_data: *mut u16,
    pub cch: UINT,
    pub hbmp_item: *mut c_void,
}

#[repr(C)]
pub struct MENUINFO {
    pub cb_size: u32,
    pub f_mask: u32,
    pub dw_style: u32,
    pub cy_max: UINT,
    pub hbr_back: *mut c_void,
    pub dw_context_help_id: u32,
    pub dw_menu_data: usize,
}

/// A `BITMAPINFO` with no color table (enough for 32bpp DIBs).
#[repr(C)]
pub struct BITMAPINFOHEADER {
    pub size: u32,
    pub width: i32,
    pub height: i32,
    pub planes: u16,
    pub bit_count: u16,
    pub compression: u32,
    pub size_image: u32,
    pub x_ppm: i32,
    pub y_ppm: i32,
    pub clr_used: u32,
    pub clr_important: u32,
}

/// Item de texto normal.
pub const MF_STRING: UINT = 0x0000;
/// Línea separadora (el texto y el id se ignoran).
pub const MF_SEPARATOR: UINT = 0x0800;
/// El ítem es un submenú: el parámetro es el `HMENU` hijo.
pub const MF_POPUP: UINT = 0x0010;
pub const MF_CHECKED: UINT = 0x0008;
pub const MF_UNCHECKED: UINT = 0x0000;
pub const MF_GRAYED: UINT = 0x0001;
pub const MF_DISABLED: UINT = 0x0002;

/// `TrackPopupMenu` devuelve el id elegido en vez de mandar `WM_COMMAND`.
pub const TPM_RETURNCMD: UINT = 0x0100;
/// Acepta también el botón derecho (menú contextual).
pub const TPM_RIGHTBUTTON: UINT = 0x0002;
/// No manda `WM_COMMAND` al dueño: la elección vuelve por el valor de retorno.
pub const TPM_NONOTIFY: UINT = 0x0080;

// ---- Bandeja del sistema ---------------------------------------------------
/// Primer mensaje libre para la aplicación (`WM_APP`).
pub const WM_APP: u32 = 0x8000;
pub const NIM_ADD: DWORD = 0x0000_0000;
pub const NIM_MODIFY: DWORD = 0x0000_0001;
pub const NIM_DELETE: DWORD = 0x0000_0002;
pub const NIF_MESSAGE: UINT = 0x0000_0001;
pub const NIF_ICON: UINT = 0x0000_0002;
pub const NIF_TIP: UINT = 0x0000_0004;

/// `LoadImageW`: carga el icono desde un fichero `.ico`.
pub const IMAGE_ICON: UINT = 1;
pub const LR_LOADFROMFILE: UINT = 0x0000_0010;
pub const LR_DEFAULTSIZE: UINT = 0x0000_0040;

/// `NOTIFYICONDATAW` (versión 3, x64 = 976 bytes). El orden y los rellenos son
/// los del SDK; Rust aplica las mismas reglas de alineación que MSVC.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NotifyIconDataW {
    pub cbSize: DWORD,
    pub hWnd: HWND,
    pub uID: UINT,
    pub uFlags: UINT,
    pub uCallbackMessage: UINT,
    pub hIcon: HANDLE,
    pub szTip: [u16; 128],
    pub dwState: DWORD,
    pub dwStateMask: DWORD,
    pub szInfo: [u16; 256],
    pub uVersion: UINT,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: DWORD,
    pub guidItem: [u8; 16],
    pub hBalloonIcon: HANDLE,
}

impl NotifyIconDataW {
    pub fn new(hwnd: HWND, id: UINT) -> Self {
        NotifyIconDataW {
            cbSize: std::mem::size_of::<NotifyIconDataW>() as DWORD,
            hWnd: hwnd,
            uID: id,
            uFlags: 0,
            uCallbackMessage: 0,
            hIcon: std::ptr::null_mut(),
            szTip: [0; 128],
            dwState: 0,
            dwStateMask: 0,
            szInfo: [0; 256],
            uVersion: 0,
            szInfoTitle: [0; 64],
            dwInfoFlags: 0,
            guidItem: [0; 16],
            hBalloonIcon: std::ptr::null_mut(),
        }
    }

    pub fn with_tip(mut self, text: &str) -> Self {
        let mut i = 0;
        for ch in text.utf16().take(127) {
            self.szTip[i] = ch;
            i += 1;
        }
        self.szTip[i] = 0;
        self
    }
}
pub const SRCCOPY: u32 = 0x00CC0020;
pub const CS_HREDRAW: u32 = 0x0002;
pub const CS_VREDRAW: u32 = 0x0001;
pub const CS_DBLCLKS: u32 = 0x0008;
pub const WS_OVERLAPPEDWINDOW: DWORD = 0x00CF0000;
/// Thick frame: the user can drag the window borders to resize it.
pub const WS_THICKFRAME: DWORD = 0x0004_0000;
/// System menu (Alt+Space) and the close button.
pub const WS_SYSMENU: DWORD = 0x0008_0000;
pub const WS_VISIBLE: DWORD = 0x10000000;
pub const IDC_ARROW: *const u16 = 32512 as *const u16;
/// `IDI_APPLICATION`: el icono genérico de Windows, red de seguridad si el
/// `.exe` no lleva recurso de icono (por ejemplo un binario de `cargo test`).
pub const IDI_APPLICATION: *const u16 = 32512 as *const u16;
/// Id del icono de la aplicación dentro del `.exe` (ver `crates/ark-cli/ark.rc`).
pub const APP_ICON_ID: usize = 1;
/// Tipos de recurso de icono del PE. `RT_GROUP_ICON` es el directorio que carga
/// `LoadIconW` / `app_icon()`; `RT_ICON` son las imágenes individuales que
/// referencia. `MAKEINTRESOURCE(n)` codifica el id como puntero (loword = id).
pub const RT_GROUP_ICON: *const u16 = 14usize as *const u16;
pub const RT_ICON: *const u16 = 3usize as *const u16;
/// `WM_SETICON`: fija el icono de la ventana (barra de título y Alt+Tab).
pub const WM_SETICON: u32 = 0x0080;
/// `wParam` de `WM_SETICON`: icono grande (Alt+Tab) y pequeño (barra de título).
pub const ICON_BIG: usize = 1;
pub const ICON_SMALL: usize = 0;

pub type WNDENUMPROC = unsafe extern "system" fn(hwnd: HWND, lparam: LPARAM) -> BOOL;

pub const WH_KEYBOARD_LL: i32 = 13;
pub const WH_MOUSE_LL: i32 = 14;

/// WM_CLOSE.
pub const WM_CLOSE: u32 = 0x0010;
/// ShowWindow commands.
pub const SW_MINIMIZE: i32 = 6;
pub const SW_MAXIMIZE: i32 = 3;
pub const SW_RESTORE: i32 = 9;
pub const SW_SHOW: i32 = 5;
pub const SW_HIDE: i32 = 0;
/// `SW_SHOWNOACTIVATE`: mostrar sin robar el foco (`Show("NoActivate")`).
pub const SW_SHOWNOACTIVATE: i32 = 4;
/// `SW_SHOWMINIMIZED` / `SW_SHOWMAXIMIZED`, para `Show("Minimize"/"Maximize")`.
pub const SW_SHOWMINIMIZED: i32 = 2;
pub const SW_SHOWMAXIMIZED: i32 = 3;

/// `GetStdHandle(STD_ERROR_HANDLE)`.
pub const STD_ERROR_HANDLE: u32 = -12i32 as u32;
/// `GetFileType` results.
pub const FILE_TYPE_UNKNOWN: u32 = 0x0000;
pub const FILE_TYPE_DISK: u32 = 0x0001;
pub const FILE_TYPE_CHAR: u32 = 0x0002;
pub const FILE_TYPE_PIPE: u32 = 0x0003;
/// `(HANDLE)-1`: the standard handle does not exist.
pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;

/// CF_UNICODETEXT, the clipboard format AHK writes to.
pub const CF_UNICODETEXT: u32 = 13;/// GMEM_MOVEABLE: the clipboard wants a movable allocation.
pub const GMEM_MOVEABLE: u32 = 0x0002;

pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const TME_LEAVE: u32 = 0x0000_0002;
pub const SM_CXSCREEN: i32 = 0;
pub const SM_CYSCREEN: i32 = 1;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;

pub const LLKHF_INJECTED: u32 = 0x10;
pub const LLKHF_UP: u32 = 0x80;

pub const INPUT_KEYBOARD: u32 = 1;
pub const INPUT_MOUSE: u32 = 0;
pub const KEYEVENTF_KEYUP: u32 = 0x0002;
pub const KEYEVENTF_UNICODE: u32 = 0x0004;
pub const KEYEVENTF_SCANCODE: u32 = 0x0008;

pub const VK_SHIFT: i32 = 0x10;
pub const VK_CONTROL: i32 = 0x11;
pub const VK_A: i32 = 0x41;
pub const VK_C: i32 = 0x43;
pub const VK_V: i32 = 0x56;
pub const VK_X: i32 = 0x58;
pub const VK_MENU: i32 = 0x12;
pub const VK_LSHIFT: i32 = 0xA0;
pub const VK_RSHIFT: i32 = 0xA1;
pub const VK_LCONTROL: i32 = 0xA2;
pub const VK_RCONTROL: i32 = 0xA3;
pub const VK_LMENU: i32 = 0xA4;
pub const VK_RMENU: i32 = 0xA5;
pub const VK_LWIN: i32 = 0x5B;
pub const VK_RWIN: i32 = 0x5C;
pub const VK_BACK: i32 = 0x08;
pub const VK_TAB: i32 = 0x09;
pub const VK_RETURN: i32 = 0x0D;
pub const VK_ESCAPE: i32 = 0x1B;
pub const VK_END: i32 = 0x23;
pub const VK_HOME: i32 = 0x24;
pub const VK_LEFT: i32 = 0x25;
pub const VK_UP: i32 = 0x26;
pub const VK_RIGHT: i32 = 0x27;
pub const VK_DOWN: i32 = 0x28;
pub const VK_PRIOR: i32 = 0x21; // Page Up
pub const VK_NEXT: i32 = 0x22; // Page Down
pub const VK_DELETE: i32 = 0x2E;
pub const IDC_HAND: *const u16 = 32649 as *const u16;
pub const IDC_IBEAM: *const u16 = 32513 as *const u16;
pub const IDC_SIZEWE: *const u16 = 32644 as *const u16;
pub const IDC_SIZENS: *const u16 = 32645 as *const u16;

// --- Styled popups (`MsgBox`, `ToolTip`, `TrayTip`, splash) ---------------
/// `WM_TIMER`: the popup's auto-close timer fired.
pub const WM_TIMER: u32 = 0x0113;
/// Class style that asks DWM for a drop shadow on a borderless popup.
pub const CS_DROPSHADOW: u32 = 0x0002_0000;
pub const WS_POPUP: DWORD = 0x8000_0000;
/// Child window clipped to its parent's client area.
pub const WS_CHILD: DWORD = 0x4000_0000;
/// Prevent a parent from painting over its child windows.
pub const WS_CLIPCHILDREN: DWORD = 0x0200_0000;
/// Prevent sibling child windows from painting over one another.
pub const WS_CLIPSIBLINGS: DWORD = 0x0400_0000;
/// `WS_CAPTION`: barra de título (`WS_BORDER | WS_DLGFRAME`). Se quita con
/// `-Caption`.
pub const WS_CAPTION: DWORD = 0x00C0_0000;
pub const WS_MAXIMIZEBOX: DWORD = 0x0001_0000;
pub const WS_EX_TOPMOST: DWORD = 0x0000_0008;
pub const WS_EX_TOOLWINDOW: DWORD = 0x0000_0080;
/// Show without stealing focus (tooltips, toasts).
pub const WS_EX_NOACTIVATE: DWORD = 0x0800_0000;
/// Ventana con transparencia uniforme (`SetLayeredWindowAttributes`): el velo
/// que oscurece la ventana de atrás de un `MsgBox`.
pub const WS_EX_LAYERED: DWORD = 0x0008_0000;
/// `SetLayeredWindowAttributes`: usar el byte de alfa.
pub const LWA_ALPHA: DWORD = 0x0000_0002;
/// `SetLayeredWindowAttributes`: one colour is not drawn.
pub const LWA_COLORKEY: DWORD = 0x0000_0001;
/// `SystemParametersInfoW` action: rect of the desktop minus the taskbar.
pub const SPI_GETWORKAREA: u32 = 0x0030;

/// Magic marker AHK stamps on its own injected input (`dwExtraInfo`).
/// Observed in AutoHotkey64.exe: 0xFFC3D44D / 0xFFC3D44E / 0xFFC3D450.
pub const ARK_EXTRA_INFO: usize = 0xFFC3_D44D;

thread_local!(static SEND_LEVEL: std::cell::Cell<u8> = const { std::cell::Cell::new(0) });

/// `SendLevel` of what this thread sends from now on.
pub fn set_send_level(level: u8) {
    SEND_LEVEL.set(level);
}

/// The mark of AutoHotkey, less the level: its scripts understand ours.
fn extra_info() -> usize {
    ARK_EXTRA_INFO - SEND_LEVEL.get() as usize
}

/// `SendLevel` of an event with that mark, `None` if no script sent it.
pub fn sent_level(extra: usize) -> Option<u8> {
    // The two above are of what AutoHotkey always ignores.
    let level = (extra & 0xFFFF_FFFF).abs_diff(ARK_EXTRA_INFO);
    match (extra & 0xFFFF_FFFF) > ARK_EXTRA_INFO {
        true => (level <= 2).then_some(0),
        false => (level <= 100).then_some(level as u8),
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

/// `MINMAXINFO` payload of `WM_GETMINMAXINFO`. Sizes are **whole window**
/// (frame included), not client area.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MINMAXINFO {
    pub pt_reserved: POINT,
    pub pt_max_size: POINT,
    pub pt_max_position: POINT,
    pub pt_min_track_size: POINT,
    pub pt_max_track_size: POINT,
}

/// `TRACKMOUSEEVENT` for `TrackMouseEvent`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TRACKMOUSEEVENT {
    pub cb_size: u32,
    pub flags: u32,
    pub hwnd: HWND,
    pub hover_time: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: UINT,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: DWORD,
    pub pt: POINT,
    pub lPrivate: DWORD,
}

impl Default for MSG {
    fn default() -> Self {
        MSG {
            hwnd: std::ptr::null_mut(),
            message: 0,
            wParam: 0,
            lParam: 0,
            time: 0,
            pt: POINT::default(),
            lPrivate: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KBDLLHOOKSTRUCT {
    pub vkCode: DWORD,
    pub scanCode: DWORD,
    pub flags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: ULONG_PTR,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSLLHOOKSTRUCT {
    pub pt: POINT,
    /// High word: wheel movement (signed) or which X button.
    pub mouseData: DWORD,
    pub flags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: ULONG_PTR,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KEYBDINPUT {
    pub wVk: u16,
    pub wScan: u16,
    pub dwFlags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: ULONG_PTR,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MOUSEINPUT {
    pub dx: i32,
    pub dy: i32,
    pub mouseData: DWORD,
    pub dwFlags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: ULONG_PTR,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HARDWAREINPUT {
    pub uMsg: DWORD,
    pub wParamL: u16,
    pub wParamH: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union INPUT_UNION {
    pub ki: KEYBDINPUT,
    pub mi: MOUSEINPUT,
    pub hi: HARDWAREINPUT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct INPUT {
    pub r#type: DWORD,
    pub u: INPUT_UNION,
}

impl INPUT {
    /// `x` and `y` in the units of MOUSEEVENTF_ABSOLUTE.
    pub fn mouse(flags: DWORD, data: i32, x: i32, y: i32) -> Self {
        INPUT {
            r#type: INPUT_MOUSE,
            u: INPUT_UNION {
                mi: MOUSEINPUT { dx: x, dy: y, mouseData: data as DWORD, dwFlags: flags, time: 0, dwExtraInfo: extra_info() },
            },
        }
    }

    pub fn key(vk: u16, scan: u16, flags: DWORD) -> Self {
        INPUT {
            r#type: INPUT_KEYBOARD,
            u: INPUT_UNION {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: extra_info(),
                },
            },
        }
    }
}

pub type HookProc = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

#[link(name = "user32")]
extern "system" {
    pub fn PostThreadMessageW(idThread: DWORD, msg: u32, wParam: WPARAM, lParam: LPARAM) -> BOOL;
    pub fn SetWindowsHookExW(idHook: i32, lpfn: Option<HookProc>, hmod: HINSTANCE, dwThreadId: DWORD) -> HHOOK;
    pub fn CallNextHookEx(hhk: HHOOK, nCode: i32, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn UnhookWindowsHookEx(hhk: HHOOK) -> BOOL;
    pub fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: UINT, max: UINT) -> BOOL;
    pub fn TranslateMessage(msg: *const MSG) -> BOOL;
    pub fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    pub fn SendInput(cInputs: UINT, pInputs: *const INPUT, cbSize: i32) -> UINT;
    pub fn GetAsyncKeyState(vKey: i32) -> i16;
    pub fn MapVirtualKeyW(code: UINT, mapType: UINT) -> UINT;
    pub fn VkKeyScanW(ch: u16) -> i16;
    pub fn VkKeyScanExW(ch: u16, layout: isize) -> i16;
    pub fn MapVirtualKeyExW(code: UINT, mapType: UINT, layout: isize) -> UINT;
    pub fn GetKeyboardLayout(thread: u32) -> isize;
    pub fn ToUnicodeEx(
        vk: UINT,
        scan: UINT,
        state: *const u8,
        buf: *mut u16,
        len: i32,
        flags: UINT,
        layout: isize,
    ) -> i32;
    pub fn GetKeyNameTextW(lParam: LPARAM, lpString: *mut u16, cchSize: i32) -> i32;
    pub fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, utype: UINT) -> i32;
    /// Undocumented but present since XP; AHK uses it for `MsgBox "T5"`.
    /// Returns 32000 when the time runs out.
    pub fn MessageBoxTimeoutW(
        hwnd: HWND,
        text: *const u16,
        caption: *const u16,
        utype: UINT,
        lang: u16,
        ms: u32,
    ) -> i32;
    pub fn PostQuitMessage(exitCode: i32);
    pub fn GetForegroundWindow() -> HWND;
    pub fn FindWindowW(lpClassName: *const u16, lpWindowName: *const u16) -> HWND;
    pub fn SetProcessDPIAware() -> BOOL;
    pub fn IsWindowEnabled(hwnd: HWND) -> BOOL;
    pub fn GetKeyboardState(keys: *mut u8) -> BOOL;
    pub fn SetKeyboardState(keys: *const u8) -> BOOL;
    pub fn RealChildWindowFromPoint(hwnd: HWND, point: POINT) -> HWND;
    pub fn MessageBeep(kind: u32) -> BOOL;
    pub fn AttachThreadInput(idAttach: u32, idAttachTo: u32, fAttach: BOOL) -> BOOL;
    pub fn IsWindow(hwnd: HWND) -> BOOL;
    pub fn GetConsoleWindow() -> HWND;
    pub fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> BOOL;
    pub fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    pub fn RegisterClassExW(wc: *const WNDCLASSEXW) -> ATOM;
    pub fn CreateWindowExW(
        ex: DWORD,
        class: *const u16,
        title: *const u16,
        style: DWORD,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: *mut c_void,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    pub fn BeginPaint(hwnd: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(hwnd: HWND, ps: *const PAINTSTRUCT) -> BOOL;
    /// Obtain a DC covering the whole window, including its non-client frame.
    pub fn GetWindowDC(hwnd: HWND) -> HDC;
    pub fn GetClientRect(hwnd: HWND, rc: *mut RECT) -> BOOL;
    pub fn ScreenToClient(hwnd: HWND, pt: *mut POINT) -> BOOL;
    /// Outer window rectangle in screen coordinates (unlike `GetClientRect`).
    pub fn GetWindowRect(hwnd: HWND, rc: *mut RECT) -> BOOL;
    /// Whether a window is currently maximized or minimized.
    pub fn IsZoomed(hwnd: HWND) -> BOOL;
    pub fn IsIconic(hwnd: HWND) -> BOOL;
    pub fn GetParent(hwnd: HWND) -> HWND;
    pub fn GetDlgCtrlID(hwnd: HWND) -> i32;
    pub fn InvalidateRect(hwnd: HWND, rc: *const RECT, erase: BOOL) -> BOOL;
    /// Auto-close timer for the styled popups (`TrayTip`, splash).
    pub fn SetTimer(hwnd: HWND, id: usize, timeout: u32, proc: *mut c_void) -> usize;
    pub fn KillTimer(hwnd: HWND, id: usize) -> BOOL;
    pub fn GetCursorPos(pt: *mut POINT) -> BOOL;
    pub fn DefDlgProcW(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    pub fn GetMenuState(menu: HANDLE, id: UINT, flags: UINT) -> UINT;
    pub fn SetCursorPos(x: i32, y: i32) -> BOOL;
    /// Rounded window outline, applied with `SetWindowRgn` so a borderless
    /// popup gets real rounded corners without a layered window.
    pub fn CreateRoundRectRgn(x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> *mut c_void;
    pub fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, winini: u32) -> BOOL;
    pub fn AdjustWindowRectEx(
        rc: *mut RECT,
        style: DWORD,
        menu: BOOL,
        ex_style: DWORD,
    ) -> BOOL;
    pub fn LoadCursorW(instance: HINSTANCE, name: *const u16) -> HCURSOR;
    pub fn SetCursor(cursor: HCURSOR) -> HCURSOR;
    fn GetCursorInfo(info: *mut CursorInfo) -> BOOL;
    // ---- Menus ------------------------------------------------------------
    pub fn CreatePopupMenu() -> HMENU;
    pub fn AppendMenuW(menu: HMENU, flags: UINT, id: usize, item: *const u16) -> BOOL;
    pub fn DestroyMenu(menu: HMENU) -> BOOL;
    pub fn SetMenuItemInfoW(menu: HMENU, item: UINT, by_position: BOOL, info: *const MENUITEMINFOW) -> BOOL;
    pub fn SetMenuInfo(menu: HMENU, info: *const MENUINFO) -> BOOL;
    pub fn GetMenuItemCount(menu: HMENU) -> i32;
    pub fn PrivateExtractIconsW(
        file: *const u16,
        index: i32,
        cx: i32,
        cy: i32,
        icons: *mut HANDLE,
        ids: *mut UINT,
        count: UINT,
        flags: UINT,
    ) -> UINT;
    /// Devuelve el **id del ítem elegido** (`TPM_RETURNCMD`), o 0 si se cerró
    /// sin elegir.
    pub fn TrackPopupMenu(
        menu: HMENU,
        flags: UINT,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: HWND,
        rc: *const RECT,
    ) -> UINT;
    /// Crea el menú **raíz** de una barra de menú (`Gui.MenuBar`). A diferencia
    /// de `CreatePopupMenu`, éste se engancha a la ventana con `SetMenu` y no se
    /// abre con `TrackPopupMenu`: las selecciones llegan como `WM_COMMAND`.
    pub fn CreateMenu() -> HMENU;
    pub fn GetActiveWindow() -> HWND;
    pub fn LoadImageW(
        instance: HINSTANCE,
        name: *const u16,
        kind: UINT,
        cx: i32,
        cy: i32,
        load: UINT,
    ) -> HANDLE;
    pub fn DestroyIcon(icon: HANDLE) -> BOOL;
    pub fn CopyIcon(icon: HANDLE) -> HANDLE;
    pub fn LoadIconW(instance: HINSTANCE, name: *const u16) -> HANDLE;
    pub fn DrawIconEx(
        hdc: HDC,
        x: i32,
        y: i32,
        icon: HANDLE,
        width: i32,
        height: i32,
        step: u32,
        brush: *mut c_void,
        flags: UINT,
    ) -> BOOL;
    pub fn IsWindowVisible(hwnd: HWND) -> BOOL;
    pub fn EnumWindows(callback: Option<WNDENUMPROC>, lparam: LPARAM) -> BOOL;
    /// `OpenClipboard(hwnd)`: el `HWND` es el dueño de la ventana de
    /// portapapeles. En x86 la API está decorada `@4` (lleva el parámetro), así
    /// que declararla sin argumentos enlazaba solo por accidente en x64.
    pub fn OpenClipboard(hwnd: HWND) -> BOOL;
    pub fn CloseClipboard() -> BOOL;
    pub fn EmptyClipboard() -> BOOL;
    pub fn SetClipboardData(clipboard: u32, handle: *mut c_void) -> *mut c_void;
    pub fn GetClipboardData(clipboard: u32) -> *mut c_void;
    pub fn IsClipboardFormatAvailable(format: u32) -> BOOL;
    pub fn CountClipboardFormats() -> i32;
    pub fn GetClipboardSequenceNumber() -> u32;
    pub fn EnumClipboardFormats(format: u32) -> u32;
    pub fn Sleep(ms: DWORD);
    pub fn GetClassNameW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
    pub fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    /// Monitor containing the largest part of a window (or the nearest one).
    pub fn MonitorFromWindow(hwnd: HWND, flags: DWORD) -> *mut c_void;
    pub fn MonitorFromPoint(point: POINT, flags: DWORD) -> *mut c_void;
    pub fn SetCapture(hwnd: HWND) -> HWND;
    pub fn GetCapture() -> HWND;
    pub fn ReleaseCapture() -> BOOL;
    pub fn GetFocus() -> HWND;
    pub fn GetKeyState(vk: i32) -> i16;
    pub fn ClientToScreen(hwnd: HWND, point: *mut POINT) -> BOOL;
    pub fn GetLayeredWindowAttributes(hwnd: HWND, key: *mut u32, alpha: *mut u8, flags: *mut DWORD) -> BOOL;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn TrackMouseEvent(event: *mut TRACKMOUSEEVENT) -> BOOL;
    // --- Introspección para `WindowSpy` (P-06 / N-06) ------------------------
    pub fn WindowFromPoint(point: POINT) -> HWND;
    pub fn ChildWindowFromPointEx(hwnd: HWND, point: POINT, flags: UINT) -> HWND;
    pub fn EnumChildWindows(hwnd: HWND, cb: Option<WNDENUMPROC>, lparam: LPARAM) -> BOOL;
    pub fn GetWindowLongW(hwnd: HWND, index: i32) -> i32;
    pub fn GetAncestor(hwnd: HWND, flags: UINT) -> HWND;
    pub fn SetParent(hwnd: HWND, parent: HWND) -> HWND;
    pub fn GetGUIThreadInfo(thread: u32, info: *mut GuiThreadInfo) -> BOOL;
    // --- Monitores (`MonitorGet*`) -------------------------------------------
    pub fn EnumDisplayMonitors(
        dc: *mut c_void,
        clip: *const RECT,
        cb: Option<MonitorEnumProc>,
        data: LPARAM,
    ) -> BOOL;
    pub fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> BOOL;
}

pub type MonitorEnumProc = unsafe extern "system" fn(
    monitor: *mut c_void,
    dc: *mut c_void,
    rect: *mut RECT,
    data: LPARAM,
) -> BOOL;

// ---- Get/SetWindowLongPtr: export real solo en 64 bits -------------------
//
// `GetWindowLongPtrW` / `SetWindowLongPtrW` **no existen como export** en el
// user32 de 32 bits: en x86 son macros que el SDK resuelve a
// `GetWindowLongW` / `SetWindowLongW`. Declararlas en el bloque `extern`
// enlazaba en x64 y fallaba en i686 con LNK2019 (`__imp__GetWindowLongPtrW@8`
// sin resolver). Estas envolturas mantienen la misma firma para que las ~12
// llamadas de `ark-gui` no cambien.
#[cfg(target_pointer_width = "64")]
#[link(name = "user32")]
unsafe extern "system" {
    #[link_name = "GetWindowLongPtrW"]
    fn get_window_long_ptr_w(hwnd: HWND, index: i32) -> isize;
    #[link_name = "SetWindowLongPtrW"]
    fn set_window_long_ptr_w(hwnd: HWND, index: i32, value: isize) -> isize;
}

/// `GetWindowLongPtrW`: en 32 bits se resuelve a `GetWindowLongW`.
#[inline]
#[cfg(target_pointer_width = "64")]
pub unsafe fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize {
    get_window_long_ptr_w(hwnd, index)
}

#[inline]
#[cfg(target_pointer_width = "32")]
pub unsafe fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize {
    GetWindowLongW(hwnd, index) as isize
}

/// `SetWindowLongPtrW`: en 32 bits se resuelve a `SetWindowLongW`.
#[inline]
#[cfg(target_pointer_width = "64")]
pub unsafe fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize {
    while_sending(|| set_window_long_ptr_w(hwnd, index, value))
}

#[inline]
#[cfg(target_pointer_width = "32")]
pub unsafe fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize {
    SetWindowLongW(hwnd, index, value as i32) as isize
}

#[link(name = "psapi")]
unsafe extern "system" {
    pub fn OpenProcess(dwDesiredAccess: u32, inherit: i32, pid: u32) -> *mut c_void;
    pub fn QueryFullProcessImageNameW(proc: *mut c_void, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
    pub fn CloseHandle(handle: *mut c_void) -> i32;
}

// ---------------------------------------------------------------------------
// Estado de la GUI del hilo en primer plano (`ControlGetFocus`)
// ---------------------------------------------------------------------------

/// `GUITHREADINFO` de `GetGUIThreadInfo`. `GetFocus()` only reports the focus
/// of the calling thread's queue, so another application's focused control has
/// to be read from its own thread info.
#[repr(C)]
#[derive(Default)]
pub struct GuiThreadInfo {
    pub cb_size: u32,
    pub flags: u32,
    pub hwnd_active: HWND,
    pub hwnd_focus: HWND,
    pub hwnd_capture: HWND,
    pub hwnd_menu_owner: HWND,
    pub hwnd_move_size: HWND,
    pub hwnd_caret: HWND,
    pub rc_caret: RECT,
}

#[link(name = "kernel32")]
extern "system" {
    pub fn IsWow64Process(process: HANDLE, wow64: *mut BOOL) -> BOOL;
    pub fn GetCurrentProcess() -> HANDLE;
}

#[link(name = "shell32")]
extern "system" {
    /// Deprecated by Microsoft, but it is exactly the check AHK's
    /// `A_IsAdmin` performs and needs no token round-trip.
    fn IsUserAnAdmin() -> BOOL;
}

/// True when the current process has an elevated administrator token.
pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

#[link(name = "ntdll")]
extern "system" {
    /// Real OS version. `GetVersionExW` lies on Windows 8.1+ (it reports 6.2
    /// unless the manifest opts in), and `RtlGetVersion` is the honest one.
    pub fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
}

/// `OSVERSIONINFOW`.
#[repr(C)]
pub struct OsVersionInfoW {
    pub os_version_info_size: u32,
    pub major_version: u32,
    pub minor_version: u32,
    pub build_number: u32,
    pub platform_id: u32,
    pub sz_csd_version: [u16; 128],
}

// ---------------------------------------------------------------------------
// Procesos (P-13): `ProcessExist`, `ProcessClose`, `ProcessWait`,
// `ProcessWaitClose`, `ProcessGetName`, `ProcessGetPath`
// ---------------------------------------------------------------------------

/// `PROCESS_TERMINATE`.
pub const PROCESS_TERMINATE: u32 = 0x0001;
/// `PROCESS_QUERY_LIMITED_INFORMATION`.
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
/// `SYNCHRONIZE`: hace falta para `WaitForSingleObject`.
pub const SYNCHRONIZE: u32 = 0x0010_0000;
/// `INFINITE` para esperar sin límite.
pub const INFINITE: u32 = 0xFFFF_FFFF;
/// `STILL_ACTIVE`, el código de salida de un proceso vivo.
pub const STILL_ACTIVE: u32 = 259;

#[link(name = "kernel32")]
extern "system" {
    pub fn TerminateProcess(process: HANDLE, exit_code: u32) -> BOOL;
    /// Devuelve `WAIT_OBJECT_0` (0) si el proceso terminó, `WAIT_TIMEOUT` (258)
    /// si se agotó el plazo.
    pub fn WaitForSingleObject(handle: HANDLE, ms: DWORD) -> DWORD;
    pub fn GetExitCodeProcess(process: HANDLE, code: *mut u32) -> BOOL;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetCurrentThreadId() -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn VirtualQuery(address: *const usize, info: *mut usize, size: usize) -> usize;
}

/// Bytes of stack this thread has left.
pub fn stack_left() -> usize {
    thread_local!(static BOTTOM: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    let here = 0usize;
    let address = std::ptr::from_ref(&here) as usize;
    if BOTTOM.get() == 0 {
        // `MEMORY_BASIC_INFORMATION`: the second field, `AllocationBase`, is
        // the lowest address reserved for the stack.
        let mut info = [0usize; 8];
        unsafe { VirtualQuery(&here, info.as_mut_ptr(), std::mem::size_of_val(&info)) };
        BOTTOM.set(info[1]);
    }
    address - BOTTOM.get()
}

/// ¿Sigue vivo ese PID? Un proceso que ya terminó (o que es de otro usuario y
/// no deja abrirse) da `false`.
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // Hacen falta las dos: `SYNCHRONIZE` para poder esperar y
    // `PROCESS_QUERY_LIMITED_INFORMATION` para que `GetExitCodeProcess` no
    // falle con "acceso denegado" (con solo `SYNCHRONIZE` devuelve 0 y el
    // proceso parecería muerto).
    let handle = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid)
    };
    if handle.is_null() {
        return false;
    }
    let mut code: u32 = 0;
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    unsafe { CloseHandle(handle) };
    ok != 0 && code == STILL_ACTIVE
}

/// `TerminateProcess`. `false` si no se pudo abrir o matar.
pub fn process_terminate(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let ok = unsafe { TerminateProcess(handle, 1) };
    unsafe { CloseHandle(handle) };
    ok != 0
}

/// Espera a que el proceso termine. `true` si terminó (o ya no existía),
/// `false` si se agotó `timeout_ms` (`INFINITE` para esperar siempre).
pub fn process_wait(pid: u32, timeout_ms: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        // No se puede abrir: o ya murió, o no tenemos permiso. Se comprueba
        // con `process_alive` para no confundir los dos casos.
        return !process_alive(pid);
    }
    let result = unsafe { WaitForSingleObject(handle, timeout_ms) };
    unsafe { CloseHandle(handle) };
    result == 0
}

/// Ruta completa del ejecutable de un PID. No usar `GetModuleFileNameExW`: en
/// Windows 7 exige `PROCESS_VM_READ` y sin eso devuelve vacío.
pub fn process_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let mut n = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut n) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return None;
    }
    Some(crate::from_utf16(&buf[..n as usize]))
}

/// `PROCESSENTRY32W` de `CreateToolhelp32Snapshot`.
#[repr(C)]
pub struct ProcessEntry32W {
    pub dwSize: DWORD,
    pub cntUsage: DWORD,
    pub th32ProcessID: DWORD,
    pub th32DefaultHeapID: ULONG_PTR,
    pub th32ModuleID: DWORD,
    pub cntThreads: DWORD,
    pub th32ParentProcessID: DWORD,
    pub pcPriClassBase: i32,
    pub dwFlags: DWORD,
    pub szExeFile: [u16; 260],
}

/// `TH32CS_SNAPPROCESS`: foto de la lista de procesos.
pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    pub fn Process32FirstW(snapshot: HANDLE, entry: *mut ProcessEntry32W) -> BOOL;
    pub fn Process32NextW(snapshot: HANDLE, entry: *mut ProcessEntry32W) -> BOOL;
}

/// Todos los procesos vivos como `(pid, nombre del ejecutable)`.
pub fn process_list() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
        return out;
    }
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<ProcessEntry32W>() as DWORD;
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) };
    while ok != 0 {
        let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
        out.push((
            entry.th32ProcessID,
            crate::from_utf16(&entry.szExeFile[..end]),
        ));
        ok = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    unsafe { CloseHandle(snapshot) };
    out
}

/// Primer PID cuyo ejecutable se llama así. Acepta `notepad` y `notepad.exe`.
pub fn find_process(name: &str) -> Option<u32> {
    let wanted = name.trim().to_ascii_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let with_exe = if wanted.ends_with(".exe") {
        wanted.clone()
    } else {
        format!("{wanted}.exe")
    };
    process_list()
        .into_iter()
        .find(|(_, exe)| {
            let exe = exe.to_ascii_lowercase();
            exe == wanted || exe == with_exe
        })
        .map(|(pid, _)| pid)
}

// ---------------------------------------------------------------------------
// Marcas de tiempo de ficheros (P-11): `FileGetTime`
// ---------------------------------------------------------------------------

/// `FILETIME`: intervalos de 100 ns desde 1601-01-01 UTC.
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct FileTime {
    pub low: u32,
    pub high: u32,
}

/// `FILE_READ_ATTRIBUTES`: lo mínimo para leer marcas de tiempo.
pub const FILE_READ_ATTRIBUTES: u32 = 0x0080;
/// Compartir lectura, escritura y borrado: no bloquea el fichero a otros.
pub const FILE_SHARE_ALL: u32 = 0x0000_0007;
/// `OPEN_EXISTING`: el fichero tiene que existir, no se crea nada.
pub const OPEN_EXISTING: u32 = 3;
/// Permite abrir **directorios**, no solo ficheros.
pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        sa: *mut c_void,
        disposition: u32,
        flags: u32,
        template: *mut c_void,
    ) -> HANDLE;
    pub fn GetFileTime(
        handle: HANDLE,
        creation: *mut FileTime,
        access: *mut FileTime,
        write: *mut FileTime,
    ) -> BOOL;
    pub fn FileTimeToLocalFileTime(input: *const FileTime, output: *mut FileTime) -> BOOL;
    pub fn FileTimeToSystemTime(input: *const FileTime, output: *mut SystemTime) -> BOOL;
}

/// `FileGetTime`: `M` modificación, `C` creación, `A` último acceso →
/// `YYYYMMDDHHMMSS` en hora **local**, que es lo que devuelve AHK v2.
///
/// Devuelve `None` si el fichero no existe o no se puede abrir, para que el
/// intérprete decida el mensaje.
pub fn file_stamp(path: &str, which: char) -> Option<String> {
    let wide = wide(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_ALL,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let (mut created, mut accessed, mut written) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    let ok = unsafe { GetFileTime(handle, &mut created, &mut accessed, &mut written) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return None;
    }
    let source = match which.to_ascii_uppercase() {
        'C' => created,
        'A' => accessed,
        _ => written,
    };
    filetime_stamp(&source)
}

/// A UTC `FILETIME` as local `YYYYMMDDHHMISS`.
pub fn filetime_stamp(source: &FileTime) -> Option<String> {
    let mut local = FileTime::default();
    if unsafe { FileTimeToLocalFileTime(source, &mut local) } == 0 {
        return None;
    }
    let mut st = SystemTime::default();
    if unsafe { FileTimeToSystemTime(&local, &mut st) } == 0 {
        return None;
    }
    Some(st.stamp())
}

#[link(name = "kernel32")]
extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    pub fn GetTickCount() -> DWORD;
    /// Local time and UTC, the source of every `A_Now*` variable.
    pub fn GetLocalTime(out: *mut SystemTime);
    pub fn GetSystemTime(out: *mut SystemTime);
    pub fn GetLastError() -> DWORD;
    pub fn SetLastError(code: DWORD);
    pub fn IsValidCodePage(code_page: u32) -> BOOL;
    pub fn GetACP() -> u32;
    fn GetPrivateProfileStringW(
        section: *const u16,
        key: *const u16,
        default: *const u16,
        out: *mut u16,
        size: DWORD,
        file: *const u16,
    ) -> DWORD;
    fn GetPrivateProfileSectionW(section: *const u16, out: *mut u16, size: DWORD, file: *const u16) -> DWORD;
    fn GetPrivateProfileSectionNamesW(out: *mut u16, size: DWORD, file: *const u16) -> DWORD;
    fn WritePrivateProfileStringW(section: *const u16, key: *const u16, value: *const u16, file: *const u16) -> BOOL;
    fn WritePrivateProfileSectionW(section: *const u16, lines: *const u16, file: *const u16) -> BOOL;
    // API de recursos del PE, usada por el compilador para cambiar el icono del
    // `.exe` (equivalente a la parte de icono de Ahk2Exe). Sin dependencias
    // externas: son funciones de `kernel32.dll`.
    pub fn BeginUpdateResourceW(pFileName: *const u16, bDeleteExistingResources: BOOL) -> HANDLE;
    pub fn UpdateResourceW(
        hUpdate: HANDLE,
        lpType: *const u16,
        lpName: *const u16,
        wLanguage: u16,
        lpData: *const u8,
        cb: u32,
    ) -> BOOL;
    pub fn EndUpdateResourceW(hUpdate: HANDLE, fDiscard: BOOL) -> BOOL;
    /// `A_ComputerName` / `A_UserName` fallbacks.
    pub fn GetComputerNameW(buf: *mut u16, len: *mut u32) -> BOOL;
    /// `GlobalAlloc(uFlags, dwBytes)` — **flags primero**, como en Win32.
    /// Estaba declarada al revés (`size, flags`) y con `bytes` en el hueco de
    /// los flags: la reserva fallaba siempre y `clipboard_set` dejaba el
    /// portapapeles vacío (había llamado ya a `EmptyClipboard`).
    pub fn GlobalAlloc(flags: u32, size: usize) -> *mut c_void;
    pub fn GlobalLock(mem: *mut c_void) -> *mut c_void;
    pub fn GlobalUnlock(mem: *mut c_void) -> BOOL;
    pub fn GlobalSize(mem: *mut c_void) -> usize;
    pub fn GlobalFree(mem: *mut c_void) -> *mut c_void;
    pub fn Beep(freq: u32, dur: u32) -> BOOL;
    pub fn GetConsoleProcessList(process_list: *mut DWORD, count: DWORD) -> DWORD;
    pub fn AllocConsole() -> BOOL;
    pub fn FreeConsole() -> BOOL;
    pub fn AttachConsole(pid: DWORD) -> BOOL;
    /// `std_handle` is one of `STD_INPUT_HANDLE`/`STD_OUTPUT_HANDLE`/
    /// `STD_ERROR_HANDLE`. `INVALID_HANDLE_VALUE` (`-1`) means "no such
    /// stream"; `null` means "the handle was never redirected or inherited".
    pub fn GetStdHandle(std_handle: DWORD) -> HANDLE;
    /// `FILE_TYPE_CHAR` for a console, `FILE_TYPE_PIPE`/`FILE_TYPE_DISK` when
    /// the stream was redirected to a pipe or a file.
    pub fn GetFileType(handle: HANDLE) -> DWORD;
    pub fn GetFileAttributesW(path: *const u16) -> DWORD;
    pub fn LoadLibraryA(name: *const u8) -> *mut c_void;
    pub fn LoadLibraryW(name: *const u16) -> *mut c_void;
    pub fn OutputDebugStringW(text: *const u16);
    pub fn GetProcAddress(module: *mut c_void, proc: *const u8) -> *mut c_void;
    pub fn FreeLibrary(module: *mut c_void) -> BOOL;
    pub fn GetModuleFileNameW(module: *mut c_void, buf: *mut u16, size: u32) -> u32;
    /// `#SingleInstance`: named mutex detects an already-running instance.
    /// `ERROR_ALREADY_EXISTS` in `GetLastError()` right after the call means
    /// another process owns the mutex. Never call `ReleaseMutex` here.
    pub fn CreateMutexW(attrs: *mut c_void, owner: BOOL, name: *const u16) -> HANDLE;
    /// Auto-reset event shared by every instance of the same script.
    /// `#SingleInstance Force` signals it so the previous process exits.
    /// `manual_reset = 0`, `initial_state = 0`.
    pub fn CreateEventW(
        attrs: *mut c_void,
        manual_reset: BOOL,
        initial_state: BOOL,
        name: *const u16,
    ) -> HANDLE;
    pub fn SetEvent(event: HANDLE) -> BOOL;
    pub fn ResetEvent(event: HANDLE) -> BOOL;
}

/// `GetLastError()` after `CreateMutexW` when the mutex already existed.
pub const ERROR_ALREADY_EXISTS: DWORD = 183;
/// `WaitForSingleObject` result when the event was signaled.
pub const WAIT_OBJECT_0: DWORD = 0;

/// Whether another thread sent the message this one handles, and waits for it.
pub fn sender_waits() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn InSendMessageEx(reserved: *mut c_void) -> u32;
    }
    // ISMEX_SEND without ISMEX_REPLIED.
    unsafe { InSendMessageEx(std::ptr::null_mut()) & 9 == 1 }
}

/// Wait up to `ms`, answering meanwhile what other threads send to the windows
/// of this one; the messages posted to them stay in the queue.
pub fn wait_answering(ms: u32) {
    #[link(name = "user32")]
    extern "system" {
        fn MsgWaitForMultipleObjects(count: u32, handles: *const HANDLE, all: BOOL, ms: u32, mask: u32) -> u32;
        fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> BOOL;
    }
    const QS_SENDMESSAGE: u32 = 0x40;
    unsafe {
        MsgWaitForMultipleObjects(0, std::ptr::null(), 0, ms, QS_SENDMESSAGE);
        let mut msg = MSG::default();
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, QS_SENDMESSAGE << 16); // PM_QS_SENDMESSAGE
    }
}

/// Whether Windows has a font of that name.
pub fn font_exists(family: &str) -> bool {
    type Found = unsafe extern "system" fn(*const c_void, *const c_void, u32, isize) -> i32;
    #[link(name = "gdi32")]
    extern "system" {
        fn EnumFontFamiliesW(hdc: HDC, family: *const u16, found: Found, param: isize) -> i32;
    }
    // The enumeration stops, and gives 0, at the first one.
    unsafe extern "system" fn found(_: *const c_void, _: *const c_void, _: u32, _: isize) -> i32 {
        0
    }
    let name = wide(family);
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        let missing = EnumFontFamiliesW(hdc, name.as_ptr(), found, 0) != 0;
        ReleaseDC(std::ptr::null_mut(), hdc);
        !missing
    }
}

#[link(name = "gdi32")]
extern "system" {
    pub fn CreateSolidBrush(color: u32) -> *mut c_void;
    pub fn DeleteObject(obj: *mut c_void) -> BOOL;
    pub fn SelectObject(hdc: HDC, obj: *mut c_void) -> *mut c_void;
    pub fn GdiFlush() -> BOOL;
    pub fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    pub fn SetTextColor(hdc: HDC, color: u32) -> u32;
    pub fn TextOutW(hdc: HDC, x: i32, y: i32, text: *const u16, len: i32) -> BOOL;
    pub fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: DWORD,
        underline: DWORD,
        strike: DWORD,
        charset: DWORD,
        out_precision: DWORD,
        clip_precision: DWORD,
        quality: DWORD,
        pitch: DWORD,
        face: *const u16,
    ) -> *mut c_void;
    pub fn FillRect(hdc: HDC, rc: *const RECT, brush: *mut c_void) -> i32;
    pub fn RoundRect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, w: i32, h: i32) -> BOOL;
    pub fn CreatePen(style: i32, width: i32, color: u32) -> *mut c_void;
    pub fn Rectangle(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> BOOL;
    pub fn MoveToEx(hdc: HDC, x: i32, y: i32, lp: *mut POINT) -> BOOL;
    pub fn LineTo(hdc: HDC, x: i32, y: i32) -> BOOL;
    pub fn Ellipse(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> BOOL;
    pub fn CreateCompatibleDC(hdc: HDC) -> HDC;
    pub fn CreateDIBSection(
        hdc: HDC,
        info: *const BITMAPINFOHEADER,
        usage: UINT,
        bits: *mut *mut c_void,
        section: HANDLE,
        offset: u32,
    ) -> *mut c_void;
    pub fn CreateCompatibleBitmap(hdc: HDC, w: i32, h: i32) -> *mut c_void;
    pub fn GetDC(hwnd: HWND) -> HDC;
    pub fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
    pub fn GetPixel(hdc: HDC, x: i32, y: i32) -> u32;
    pub fn DeleteDC(hdc: HDC) -> BOOL;
    pub fn BitBlt(
        dst: HDC,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        src: HDC,
        src_x: i32,
        src_y: i32,
        rop: u32,
    ) -> BOOL;
    /// `blend` es un `BLENDFUNCTION` (4 bytes) empaquetado.
    pub fn GdiAlphaBlend(
        dst: HDC,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        src: HDC,
        src_x: i32,
        src_y: i32,
        src_w: i32,
        src_h: i32,
        blend: u32,
    ) -> BOOL;
}

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const c_void, size: u32) -> i32;
}

/// Ask DWM to paint the non-client area (title bar) dark.
pub fn set_dark_title_bar(hwnd: HWND, dark: bool) {
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    let value: i32 = if dark { 1 } else { 0 };
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &value as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Serializa el portapapeles entre hilos del proceso: con `OpenClipboard(NULL)`
/// dos hilos pueden abrirlo a la vez y el `CloseClipboard` de uno libera la
/// memoria que el otro está leyendo (heap corruption en los tests paralelos).
static CLIPBOARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `#ClipboardTimeout`: how long to insist while another program has it.
static CLIPBOARD_TIMEOUT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1000);

pub fn set_clipboard_timeout(ms: i64) {
    CLIPBOARD_TIMEOUT.store(ms, std::sync::atomic::Ordering::Relaxed);
}

fn open_clipboard() -> bool {
    let start = std::time::Instant::now();
    let limit = CLIPBOARD_TIMEOUT.load(std::sync::atomic::Ordering::Relaxed);
    loop {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        if limit >= 0 && start.elapsed().as_millis() as i64 >= limit {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

pub fn clipboard_get() -> String {
    let _guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        // `NULL`: el portapapeles queda asociado a la tarea actual, que es lo
        // que necesita un intérprete de scripts sin ventana propia.
        if !open_clipboard() {
            return String::new();
        }
        let mem = GetClipboardData(CF_UNICODETEXT);
        let text = if mem.is_null() { String::new() } else { read_utf16(mem) };
        CloseClipboard();
        text
    }
}

/// `ClipWait`: whether the clipboard holds text or files (`any` = any data).
/// Needs no `OpenClipboard`, so it does not take the clipboard lock.
pub fn clipboard_has(any: bool) -> bool {
    const CF_TEXT: u32 = 1;
    const CF_HDROP: u32 = 15;
    unsafe {
        if any {
            CountClipboardFormats() > 0
        } else {
            [CF_TEXT, CF_UNICODETEXT, CF_HDROP]
                .iter()
                .any(|&f| IsClipboardFormatAvailable(f) != 0)
        }
    }
}

/// Read a UTF-16 string from a clipboard (or other) global memory block.
/// The block's own size bounds the read, so there is no length cap and a
/// block without its NUL is not overrun.
unsafe fn read_utf16(mem: *mut c_void) -> String {
    unsafe {
        if mem.is_null() {
            return String::new();
        }
        let base = GlobalLock(mem) as *const u16;
        if base.is_null() {
            return String::new();
        }
        let units = std::slice::from_raw_parts(base, GlobalSize(mem) / 2);
        let out = clipboard_text(units);
        GlobalUnlock(mem);
        out
    }
}

/// Text of `CF_UNICODETEXT` units up to the first NUL; surrogate pairs (emoji)
/// decode to their character, a lone surrogate to U+FFFD.
pub fn clipboard_text(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    crate::from_utf16(&units[..end])
}

/// Write a CF_UNICODETEXT string into the clipboard (AHK `Clipboard := x`).
/// Unidades UTF-16 de `text` más el NUL final, listas para `CF_UNICODETEXT`.
///
/// Se separa de `clipboard_set` para poder comprobarlo sin tocar el
/// portapapeles del sistema: un carácter fuera del BMP (un emoji) ocupa **dos**
/// unidades, y contarlas con `chars().count()` reservaba la mitad de lo
/// necesario.
pub fn clipboard_units(text: &str) -> Vec<u16> {
    text.utf16().chain(std::iter::once(0u16)).collect()
}

/// `ClipboardAll()`: every format on the clipboard, in AHK's layout
/// (`UInt format, UInt size, bytes` per format, then `UInt 0`). Formats that
/// are GDI handles rather than memory blocks are skipped, as in AHK.
pub fn clipboard_all() -> Vec<u8> {
    let _guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    unsafe {
        if !open_clipboard() {
            return out;
        }
        let mut format = 0;
        loop {
            format = EnumClipboardFormats(format);
            if format == 0 {
                break;
            }
            // CF_BITMAP, CF_METAFILEPICT, CF_PALETTE, CF_ENHMETAFILE, owner/display formats.
            if matches!(format, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E) {
                continue;
            }
            let mem = GetClipboardData(format);
            if mem.is_null() {
                continue;
            }
            let size = GlobalSize(mem);
            let src = GlobalLock(mem) as *const u8;
            if src.is_null() {
                continue;
            }
            out.extend_from_slice(&format.to_le_bytes());
            out.extend_from_slice(&(size as u32).to_le_bytes());
            out.extend_from_slice(std::slice::from_raw_parts(src, size));
            GlobalUnlock(mem);
        }
        CloseClipboard();
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

/// `A_Clipboard := ClipboardAll`: puts back what [`clipboard_all`] saved.
pub fn clipboard_restore(data: &[u8]) -> Result<(), String> {
    let _guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        if !open_clipboard() {
            return Err("Clipboard: could not open the clipboard".into());
        }
        EmptyClipboard();
        let mut at = 0;
        while at + 8 <= data.len() {
            let format = u32::from_le_bytes(data[at..at + 4].try_into().unwrap_or_default());
            if format == 0 {
                break;
            }
            let size = u32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap_or_default()) as usize;
            at += 8;
            let Some(bytes) = data.get(at..at + size) else { break };
            at += size;
            let mem = GlobalAlloc(GMEM_MOVEABLE, size.max(1));
            let dst = GlobalLock(mem) as *mut u8;
            if dst.is_null() {
                continue;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, size);
            GlobalUnlock(mem);
            if SetClipboardData(format, mem).is_null() {
                GlobalFree(mem);
            }
        }
        CloseClipboard();
    }
    Ok(())
}

pub fn clipboard_set(text: &str) -> Result<(), String> {
    // `encode_utf16` y no `chars().map(|c| c as u16)`: un carácter fuera del
    // BMP (un emoji, por ejemplo) ocupa **dos** unidades UTF-16, así que contar
    // `chars()` reservaba la mitad de lo necesario y el `as u16` truncaba el
    // carácter.
    if text.is_empty() {
        // `A_Clipboard := ""` vacía el portapapeles (AHK v2), que es lo que
        // espera el clásico `A_Clipboard := ""` + `Send "^c"` + `ClipWait`.
        let _guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            if !open_clipboard() {
                return Err("Clipboard: could not open the clipboard".into());
            }
            EmptyClipboard();
            CloseClipboard();
        }
        return Ok(());
    }
    let src = clipboard_units(text);
    let bytes = src.len() * 2;
    unsafe {
        // La reserva va **antes** de abrir y vaciar: si falla, el portapapeles
        // del usuario se queda como estaba. Antes se vaciaba primero y
        // cualquier error posterior lo dejaba vacío (que es exactamente lo que
        // pasaba: `GlobalAlloc` estaba declarada con los argumentos al revés).
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if mem.is_null() {
            return Err("Clipboard: out of memory".into());
        }
        let dst = GlobalLock(mem) as *mut u16;
        if dst.is_null() {
            GlobalFree(mem);
            return Err("Clipboard: could not lock the block".into());
        }
        for (i, c) in src.iter().enumerate() {
            dst.add(i).write(*c);
        }
        GlobalUnlock(mem);

        // `NULL`: el portapapeles queda asociado a la tarea actual, que es lo
        // que necesita un intérprete de scripts sin ventana propia.
        let _guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
        if !open_clipboard() {
            GlobalFree(mem);
            return Err("Clipboard: could not open the clipboard".into());
        }
        EmptyClipboard();
        if SetClipboardData(CF_UNICODETEXT, mem).is_null() {
            // Solo aquí se libera: si `SetClipboardData` tuvo éxito, la memoria
            // pasa a ser del sistema y liberarla sería un doble free.
            GlobalFree(mem);
            CloseClipboard();
            return Err("Clipboard: could not set the clipboard".into());
        }
        CloseClipboard();
        Ok(())
    }
}

/// True when the physical key is currently held (high bit of GetAsyncKeyState).
pub fn key_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

/// True when a toggle key (CapsLock, NumLock) is on (low bit).
pub fn key_toggled(vk: i32) -> bool {
    // A new thread has the state of this moment; an old one, that of the last
    // message it read, and GetAsyncKeyState does not say.
    std::thread::spawn(move || unsafe { GetKeyState(vk) & 1 != 0 }).join().unwrap_or(false)
}

pub fn set_window_text(hwnd: HWND, text: &str) {
    let text: Vec<u16> = text.utf16().chain([0]).collect();
    unsafe { SetWindowTextW(hwnd, text.as_ptr()) };
}

/// Title of a window (`""` when it has none).
pub fn window_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = vec![0u16; unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize + 1];
    unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    // Not by its answer: a `Link` counts the end too.
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    crate::from_utf16(&buf[..end])
}

/// AHK-style default title matching: case-insensitive substring.
pub fn foreground_title_contains(needle: &str) -> bool {
    let title = window_text(unsafe { GetForegroundWindow() });
    title.to_lowercase().contains(&needle.to_lowercase())
}

/// Visible and not cloaked: like AHK v2, windows of other virtual desktops and
/// suspended Store apps count as hidden. Before Windows 8 nothing is cloaked.
fn is_shown(hwnd: HWND) -> bool {
    const DWMWA_CLOAKED: u32 = 14;
    type GetAttribute = unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> i32;
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return false;
    }
    let Some(address) = foreign_proc("dwmapi", "DwmGetWindowAttribute") else {
        return true;
    };
    let mut cloaked = 0u32;
    let failed = unsafe {
        let get: GetAttribute = std::mem::transmute(address);
        get(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4)
    };
    failed != 0 || cloaked == 0
}

struct EnumCtx {
    needle: String,
    found: bool,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut EnumCtx);
    if !is_shown(hwnd) {
        return 1;
    }
    if window_text(hwnd).to_lowercase().contains(&ctx.needle) {
        ctx.found = true;
        return 0;
    }
    1
}

/// True when any visible top-level window title contains `needle`.
pub fn any_window_title_contains(needle: &str) -> bool {
    let mut ctx = EnumCtx {
        needle: needle.to_lowercase(),
        found: false,
    };
    unsafe {
        EnumWindows(Some(enum_windows_proc), &mut ctx as *mut EnumCtx as LPARAM);
    }
    ctx.found
}

/// All visible top-level windows (title + class + exe).
pub fn any_window() -> Vec<WindowInfo> {
    struct Ctx {
        items: Vec<WindowInfo>,
    }
    unsafe extern "system" fn proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut Ctx);
        if !is_shown(hwnd) {
            return 1;
        }
        let info = window_info_of(hwnd);
        ctx.items.push(info);
        return 1;
    }
    let mut ctx = Ctx { items: Vec::new() };
    unsafe {
        EnumWindows(Some(proc), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.items
}

/// A visible window's identifying text.
#[derive(Debug, Clone, Default)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub class_name: String,
    pub exe: String,
}

/// Title + class + exe of the foreground window.
pub fn foreground_window_info() -> WindowInfo {
    let hwnd = unsafe { GetForegroundWindow() };
    window_info_of(hwnd)
}

/// All top-level windows (title + class + exe). Hidden ones are included only
/// while `DetectHiddenWindows` is on, like AHK.
pub fn all_windows() -> Vec<WindowInfo> {
    struct Ctx {
        items: Vec<WindowInfo>,
        hidden: bool,
    }
    unsafe extern "system" fn proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut Ctx);
        if !ctx.hidden && !is_shown(hwnd) {
            return 1;
        }
        let info = window_info_of(hwnd);
        ctx.items.push(info);
        return 1;
    }
    let mut ctx = Ctx {
        items: Vec::new(),
        hidden: detect_hidden_windows(),
    };
    unsafe {
        EnumWindows(Some(proc), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.items
}

pub fn window_info_of(hwnd: HWND) -> WindowInfo {
    let class_name = {
        let mut buf = [0u16; 512];
        let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if n > 0 {
            crate::from_utf16(&buf[..n as usize])
        } else {
            String::new()
        }
    };
    let exe = exe_of(hwnd);
    WindowInfo {
        hwnd: hwnd as isize,
        title: window_text(hwnd),
        class_name,
        exe,
    }
}

pub fn ctrl_down() -> bool {
    key_down(VK_CONTROL) || key_down(VK_LCONTROL) || key_down(VK_RCONTROL)
}

// ---------------------------------------------------------------------------
// Introspección de ventanas (N-06): lo que necesita un `WindowSpy`
// ---------------------------------------------------------------------------

/// The top-level window a control belongs to (`GA_ROOT`).
pub fn top_level(hwnd: HWND) -> HWND {
    if hwnd.is_null() {
        return hwnd;
    }
    const GA_ROOT: UINT = 2;
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.is_null() {
        hwnd
    } else {
        root
    }
}

/// Mueve el cursor a `(x, y)` en coordenadas de pantalla (`MouseMove`).
pub fn set_cursor_pos(x: i32, y: i32) {
    unsafe { SetCursorPos(x, y) };
}

/// Un evento de ratón con `SendInput` en la posición actual del cursor.
/// `flags` son `MOUSEEVENTF_*` (botón abajo/arriba, rueda); `data` es el
/// `mouseData` (giro de rueda o botón X).
pub fn mouse_event(flags: DWORD, data: i32) {
    let input = INPUT::mouse(flags, data, 0, 0);
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
}

/// Make a window translucent (`alpha`) and/or hide one `0xRRGGBB` colour of it.
/// Both `None`: opaque again.
pub fn set_transparency(hwnd: HWND, color: Option<u32>, alpha: Option<u8>) -> Result<(), String> {
    let style = window_ex_style(hwnd);
    let layered = color.is_some() || alpha.is_some();
    let style = if layered { style | WS_EX_LAYERED } else { style & !WS_EX_LAYERED };
    let key = color.map_or(0, |c| (c & 0xFF) << 16 | c & 0xFF00 | c >> 16 & 0xFF);
    let flags = color.map_or(0, |_| LWA_COLORKEY) | alpha.map_or(0, |_| LWA_ALPHA);
    unsafe {
        SetWindowLongW(hwnd, GWL_EXSTYLE, style as i32);
        if layered && SetLayeredWindowAttributes(hwnd, key, alpha.unwrap_or(255), flags) == 0 {
            return Err(format!("the window does not accept transparency (error {})", GetLastError()));
        }
    }
    Ok(())
}

/// Opacity set by `set_transparency`, by this program or another.
pub fn window_alpha(hwnd: HWND) -> Option<u8> {
    let (mut key, mut alpha, mut flags) = (0, 0, 0);
    let ok = unsafe { GetLayeredWindowAttributes(hwnd, &mut key, &mut alpha, &mut flags) };
    (ok != 0 && flags & LWA_ALPHA != 0).then_some(alpha)
}

/// Cursor position in screen coordinates.
pub fn cursor_pos() -> (i32, i32) {
    let mut pt = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut pt) };
    (pt.x, pt.y)
}

/// The deepest window at a screen point: a control when the point is over one,
/// the top-level window otherwise.
pub fn window_at(x: i32, y: i32) -> HWND {
    unsafe { WindowFromPoint(POINT { x, y }) }
}

/// Child window at a **client**-relative point of `parent`, `null` when the
/// point is over the parent itself.
pub fn child_at(parent: HWND, x: i32, y: i32) -> HWND {
    const CWP_SKIPINVISIBLE: UINT = 0x0001;
    unsafe { ChildWindowFromPointEx(parent, POINT { x, y }, CWP_SKIPINVISIBLE) }
}

/// `(x, y, w, h)` of the window including its frame, in screen coordinates.
pub fn window_rect(hwnd: HWND) -> (i32, i32, i32, i32) {
    let mut rc = RECT::default();
    if hwnd.is_null() || unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
        return (0, 0, 0, 0);
    }
    (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
}

/// `(x, y, w, h)` of a window where it is placed: on the screen, or in the
/// client area of its parent (`+Parent`).
pub fn placed_rect(hwnd: HWND) -> (i32, i32, i32, i32) {
    in_parent(hwnd, window_rect(hwnd))
}

/// A place on the screen, in the client area of the parent of `hwnd` if it has one.
pub fn in_parent(hwnd: HWND, (x, y, w, h): (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let child = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } & 0x4000_0000 != 0; // WS_CHILD
    if !child {
        return (x, y, w, h);
    }
    let (px, py, ..) = client_rect_screen(unsafe { GetAncestor(hwnd, 1) }); // GA_PARENT
    (x - px, y - py, w, h)
}

/// `(x, y, w, h)` of the client area in screen coordinates — what AHK's
/// `WinGetClientPos` returns.
pub fn client_rect_screen(hwnd: HWND) -> (i32, i32, i32, i32) {
    let mut rc = RECT::default();
    if hwnd.is_null() || unsafe { GetClientRect(hwnd, &mut rc) } == 0 {
        return (0, 0, 0, 0);
    }
    let mut origin = POINT { x: 0, y: 0 };
    unsafe { ClientToScreen(hwnd, &mut origin) };
    (origin.x, origin.y, rc.right - rc.left, rc.bottom - rc.top)
}

/// A rectangle of the screen, row by row, as `0xRRGGBB`.
pub fn capture(x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u32>> {
    if w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mut info: BITMAPINFOHEADER = std::mem::zeroed();
        info.size = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        (info.width, info.height, info.planes, info.bit_count) = (w, -h, 1, 32);
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(screen, &info, 0, &mut bits, std::ptr::null_mut(), 0);
        let mut out = None;
        if !bitmap.is_null() {
            let dc = CreateCompatibleDC(screen);
            let old = SelectObject(dc, bitmap);
            if BitBlt(dc, 0, 0, w, h, screen, x, y, 0x00CC_0020) != 0 {
                let px = std::slice::from_raw_parts(bits as *const u32, w as usize * h as usize);
                out = Some(px.iter().map(|c| c & 0xFF_FFFF).collect());
            }
            SelectObject(dc, old);
            DeleteDC(dc);
            DeleteObject(bitmap);
        }
        ReleaseDC(std::ptr::null_mut(), screen);
        out
    }
}

/// Colour of one screen pixel as `0xRRGGBB`. `None` when the screen DC cannot
/// be read (a locked session, a secure desktop).
pub fn pixel_color(x: i32, y: i32) -> Option<u32> {
    const CLR_INVALID: u32 = 0xFFFF_FFFF;
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let raw = GetPixel(dc, x, y);
        ReleaseDC(std::ptr::null_mut(), dc);
        if raw == CLR_INVALID {
            return None;
        }
        // COLORREF is 0x00BBGGRR; AHK reports 0xRRGGBB.
        Some(((raw & 0xFF) << 16) | (raw & 0x00FF_00) | ((raw >> 16) & 0xFF))
    }
}

pub fn foreground_hwnd() -> HWND {
    unsafe { GetForegroundWindow() }
}

/// Control that owns the keyboard focus in the foreground thread. `GetFocus`
/// only sees the calling thread, so the focus is read from the GUI thread info.
pub fn focused_hwnd() -> HWND {
    let mut info = GuiThreadInfo {
        cb_size: std::mem::size_of::<GuiThreadInfo>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetGUIThreadInfo(0, &mut info) != 0 {
            return info.hwnd_focus;
        }
    }
    std::ptr::null_mut()
}

/// Control with the keyboard focus **in the thread that owns `hwnd`**.
///
/// `GetGUIThreadInfo(0, …)` only inspects the foreground thread, so asking for
/// the focus of a background window returned somebody else's control. AHK v2's
/// `ControlGetFocus(WinTitle)` reads the focus of the *target* window's queue;
/// passing that window's thread id does exactly that.
pub fn focused_hwnd_of(hwnd: HWND) -> HWND {
    if hwnd.is_null() {
        return std::ptr::null_mut();
    }
    let thread = unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) };
    if thread == 0 {
        return std::ptr::null_mut();
    }
    let mut info = GuiThreadInfo {
        cb_size: std::mem::size_of::<GuiThreadInfo>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetGUIThreadInfo(thread, &mut info) != 0 {
            return info.hwnd_focus;
        }
    }
    std::ptr::null_mut()
}

pub fn class_name_of(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 512];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n > 0 {
        crate::from_utf16(&buf[..n as usize])
    } else {
        String::new()
    }
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    if !hwnd.is_null() {
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    }
    pid
}

/// Full path of the executable that owns `hwnd`.
pub fn exe_of(hwnd: HWND) -> String {
    let pid = pid_of(hwnd);
    if pid == 0 {
        return String::new();
    }
    process_path(pid).unwrap_or_default()
}

/// Every child window of `parent`, in Z order.
pub fn child_windows(parent: HWND) -> Vec<HWND> {
    // `EnumChildWindows(NULL, …)` enumerates the children of *every* top-level
    // window in the system. A target that failed to resolve must therefore
    // yield an empty list, never "all windows" (that is what made
    // `WinGetTextFast(false)` return text from dozens of unrelated programs).
    if parent.is_null() {
        return Vec::new();
    }
    struct Ctx {
        items: Vec<HWND>,
    }
    unsafe extern "system" fn proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut Ctx);
        ctx.items.push(hwnd);
        1
    }
    let mut ctx = Ctx { items: Vec::new() };
    unsafe {
        EnumChildWindows(parent, Some(proc), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.items
}

pub fn window_style(hwnd: HWND) -> u32 {
    if hwnd.is_null() {
        return 0;
    }
    unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 }
}

/// Extended window styles (`WS_EX_*`). Companion of `window_style` for
/// AHK v2's `WinGetExStyle`.
pub fn window_ex_style(hwnd: HWND) -> u32 {
    if hwnd.is_null() {
        return 0;
    }
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 }
}

/// Changes the styles (`ex`: the extended ones) and redraws the frame.
pub fn set_window_style(hwnd: HWND, ex: bool, style: u32) {
    unsafe {
        SetWindowLongW(hwnd, if ex { GWL_EXSTYLE } else { GWL_STYLE }, style as i32);
        // SWP_NOSIZE | NOMOVE | NOZORDER | NOACTIVATE | FRAMECHANGED
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, 0x0037);
    }
}

pub fn is_window_visible(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) } != 0
}

/// The dots per inch this process sees: 96 unless it said it is aware of the
/// real ones (`SetProcessDPIAware`), and fixed from the first look, as in AHK.
pub fn dpi() -> u32 {
    static DPI: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let known = DPI.load(std::sync::atomic::Ordering::Relaxed);
    if known != 0 {
        return known;
    }
    let found = screen_dpi();
    DPI.store(found, std::sync::atomic::Ordering::Relaxed);
    found
}

/// [`dpi`] as it is now: the one of the fonts.
pub fn screen_dpi() -> u32 {
    #[link(name = "gdi32")]
    extern "system" {
        fn GetDeviceCaps(hdc: HDC, index: i32) -> i32;
    }
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        let found = GetDeviceCaps(hdc, 90); // LOGPIXELSY
        ReleaseDC(std::ptr::null_mut(), hdc);
        if found > 0 { found as u32 } else { 96 }
    }
}

/// `major.minor.build`, the value AHK v2 exposes as `A_OSVersion`.
pub fn os_version() -> String {
    let mut info = OsVersionInfoW {
        os_version_info_size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major_version: 0,
        minor_version: 0,
        build_number: 0,
        platform_id: 0,
        sz_csd_version: [0u16; 128],
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    if status != 0 {
        return String::new();
    }
    format!(
        "{}.{}.{}",
        info.major_version, info.minor_version, info.build_number
    )
}

/// `A_Is64bitOS`: a 64-bit process can only run on a 64-bit OS.
pub fn is_64bit_os() -> bool {
    if cfg!(target_pointer_width = "64") {
        return true;
    }
    let mut wow64: BOOL = 0;
    let ok = unsafe { IsWow64Process(GetCurrentProcess(), &mut wow64) };
    ok != 0 && wow64 != 0
}

/// `WM_GETTEXT`.
pub const WM_GETTEXT: u32 = 0x000D;
/// `WM_GETTEXTLENGTH`.
pub const WM_GETTEXTLENGTH: u32 = 0x000E;
/// `SB_GETTEXTLENGTHW` / `SB_GETTEXTW` (`msctls_statusbar32`).
pub const SB_GETTEXTLENGTHW: u32 = 0x0400 + 12;
pub const SB_GETTEXTW: u32 = 0x0400 + 13;

/// Text a control exposes through `WM_GETTEXT`.
pub fn control_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let len = unsafe { SendMessageW(hwnd, WM_GETTEXTLENGTH, 0, 0) } as usize;
    if len == 0 {
        // Not every control answers WM_GETTEXTLENGTH; fall back to the title.
        return window_text(hwnd);
    }
    let mut buf = vec![0u16; len + 1];
    let copied = unsafe {
        SendMessageW(
            hwnd,
            WM_GETTEXT,
            buf.len() as WPARAM,
            buf.as_mut_ptr() as LPARAM,
        )
    };
    if copied <= 0 {
        return String::new();
    }
    crate::from_utf16(&buf[..copied as usize])
}

/// First child whose class starts with `prefix` (the status bar of a window).
pub fn find_child_by_class(hwnd: HWND, prefix: &str) -> HWND {
    child_windows(hwnd)
        .into_iter()
        .find(|c| class_name_of(*c).to_lowercase().starts_with(prefix))
        .unwrap_or(std::ptr::null_mut())
}

/// Text of one part of a status bar (`part` is 1-based; 0 = the whole bar).
/// How many parts the status bar of a window has, if it has one.
pub fn status_bar_parts(hwnd: HWND) -> Option<usize> {
    let sb = find_child_by_class(hwnd, "msctls_statusbar32");
    const SB_GETPARTS: UINT = 0x406;
    (!sb.is_null()).then(|| unsafe { SendMessageW(sb, SB_GETPARTS, 0, 0) } as usize)
}

pub fn status_bar_text(hwnd: HWND, part: usize) -> String {
    let sb = find_child_by_class(hwnd, "msctls_statusbar32");
    if sb.is_null() {
        return String::new();
    }
    // `SB_GETTEXTW` is `WM_USER+13`. Windows only marshals pointers for the
    // system message range (< WM_USER); handing our buffer address to a
    // *foreign* process makes that process dereference an address in its own
    // address space. The safe technique (used by AHK v2) is to allocate the
    // text buffer *inside the target process* and read it back with
    // `ReadProcessMemory` — that is what `status_bar_text_remote` does. Bars
    // owned by this process keep the simple in-process path.
    if pid_of(sb) != std::process::id() {
        return status_bar_text_remote(sb, part);
    }
    let index = part.saturating_sub(1) as WPARAM;
    let len = unsafe { SendMessageW(sb, SB_GETTEXTLENGTHW, index, 0) } & 0xFFFF;
    if len == 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = unsafe {
        SendMessageW(
            sb,
            SB_GETTEXTW,
            index,
            buf.as_mut_ptr() as LPARAM,
        )
    };
    if copied == 0 {
        return String::new();
    }
    crate::from_utf16(&buf[..(copied as usize).min(buf.len())])
}

/// AHK's `ClassNN`: class name plus the 1-based index among the siblings of
/// that same class (`Button1`, `Edit2`).
pub fn class_nn(parent: HWND, child: HWND) -> String {
    if child.is_null() {
        return String::new();
    }
    let class = class_name_of(child);
    let siblings = child_windows(parent);
    let mut index = 0usize;
    for c in siblings {
        if class_name_of(c) == class {
            index += 1;
        }
        if c == child {
            break;
        }
    }
    format!("{class}{index}")
}

/// Number of monitors currently attached.
pub fn monitor_count() -> usize {
    struct Ctx {
        count: usize,
    }
    unsafe extern "system" fn proc(
        _mon: *mut c_void,
        _dc: *mut c_void,
        _rc: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let ctx = &mut *(data as *mut Ctx);
        ctx.count += 1;
        1
    }
    let mut ctx = Ctx { count: 0 };
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(proc), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.count
}

/// `(x, y, w, h)` of monitor `index` (1-based). `work` selects the work area
/// (the desktop minus the taskbar).
pub fn monitor_rect(index: usize, work: bool) -> (i32, i32, i32, i32) {
    struct Ctx {
        want: usize,
        seen: usize,
        work: bool,
        out: (i32, i32, i32, i32),
    }
    unsafe extern "system" fn proc(
        mon: *mut c_void,
        _dc: *mut c_void,
        _rc: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let ctx = &mut *(data as *mut Ctx);
        ctx.seen += 1;
        if ctx.seen != ctx.want {
            return 1;
        }
        let mut info = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: RECT::default(),
            rc_work: RECT::default(),
            dw_flags: 0,
        };
        if GetMonitorInfoW(mon, &mut info) == 0 {
            return 0;
        }
        let rc = if ctx.work { info.rc_work } else { info.rc_monitor };
        ctx.out = (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
        0
    }
    let mut ctx = Ctx {
        want: index.max(1),
        seen: 0,
        work,
        out: (0, 0, 0, 0),
    };
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(proc), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.out
}

/// The process and the main window of the script with this title.
pub fn find_main_window(title: &str) -> Option<(u32, HWND)> {
    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    }
    unsafe {
        let hwnd = FindWindowW(wide("AutoHotkey").as_ptr(), wide(title).as_ptr());
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (!hwnd.is_null() && pid != std::process::id()).then_some((pid, hwnd))
    }
}

pub fn ask_yes_no(text: &str, title: &str) -> bool {
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), 4) == 6 }
}

#[link(name = "kernel32")]
extern "system" {
    pub fn OpenEventW(access: u32, inherit: BOOL, name: *const u16) -> HANDLE;
}

/// The IPv4 addresses of this computer, in the order of Windows.
pub fn ip_addresses() -> Vec<String> {
    #[repr(C)]
    struct HostEnt {
        name: *mut u8,
        aliases: *mut *mut u8,
        kind: i16,
        length: i16,
        list: *mut *mut [u8; 4],
    }
    #[link(name = "ws2_32")]
    extern "system" {
        fn WSAStartup(version: u16, data: *mut u8) -> i32;
        fn WSACleanup() -> i32;
        fn gethostname(name: *mut u8, len: i32) -> i32;
        fn gethostbyname(name: *const u8) -> *const HostEnt;
    }
    let mut data = [0u64; 64]; // WSADATA
    let mut name = [0u8; 256];
    let mut out = Vec::new();
    unsafe {
        if WSAStartup(0x0101, data.as_mut_ptr().cast()) != 0 {
            return out;
        }
        if gethostname(name.as_mut_ptr(), 256) == 0 {
            if let Some(host) = gethostbyname(name.as_ptr()).as_ref() {
                let mut at = host.list;
                while !(*at).is_null() {
                    out.push((**at).map(|n| n.to_string()).join("."));
                    at = at.add(1);
                }
            }
        }
        WSACleanup();
    }
    out
}

/// `\\\\.\\DISPLAY1`: the device of a monitor, in `monitor_rect`'s order.
pub fn monitor_name(index: usize) -> Option<String> {
    #[repr(C)]
    struct Named {
        info: MonitorInfo,
        name: [u16; 32],
    }
    struct Ctx {
        left: usize,
        out: Option<String>,
    }
    unsafe extern "system" fn proc(mon: *mut c_void, _dc: *mut c_void, _rc: *mut RECT, data: LPARAM) -> BOOL {
        let ctx = &mut *(data as *mut Ctx);
        ctx.left -= 1;
        if ctx.left > 0 {
            return 1;
        }
        let mut named: Named = std::mem::zeroed();
        named.info.cb_size = std::mem::size_of::<Named>() as u32;
        if GetMonitorInfoW(mon, &mut named.info) != 0 {
            let end = named.name.iter().position(|c| *c == 0).unwrap_or(32);
            ctx.out = Some(crate::from_utf16(&named.name[..end]));
        }
        0
    }
    let mut ctx = Ctx { left: index, out: None };
    if index > 0 {
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(proc), &mut ctx as *mut Ctx as LPARAM) };
    }
    ctx.out
}

/// Number (1-based, in `monitor_rect`'s order) of the primary monitor.
pub fn monitor_primary() -> usize {
    struct Ctx {
        seen: usize,
        found: usize,
    }
    unsafe extern "system" fn proc(mon: *mut c_void, _dc: *mut c_void, _rc: *mut RECT, data: LPARAM) -> BOOL {
        let ctx = &mut *(data as *mut Ctx);
        ctx.seen += 1;
        let mut info = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: RECT::default(),
            rc_work: RECT::default(),
            dw_flags: 0,
        };
        if GetMonitorInfoW(mon, &mut info) != 0 && info.dw_flags & 1 != 0 {
            ctx.found = ctx.seen;
            return 0;
        }
        1
    }
    let mut ctx = Ctx { seen: 0, found: 1 };
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(proc), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.found
}

/// `MONITORINFO`.
#[repr(C)]
pub struct MonitorInfo {
    pub cb_size: u32,
    pub rc_monitor: RECT,
    pub rc_work: RECT,
    pub dw_flags: u32,
}

/// Base file name of the executable that owns `hwnd` (`notepad.exe`).
pub fn process_name_of(hwnd: HWND) -> String {
    let path = exe_of(hwnd);
    path.rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

#[link(name = "user32")]
extern "system" {
    fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> i32;
}

/// Dispatch the messages waiting in this thread's queue, without blocking.
/// The script's main thread calls it while idle: hooks it set up
/// (`SetWinEventHook`) are delivered through its queue.
pub fn pump_thread_messages() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, 1 /* PM_REMOVE */) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[repr(C)]
struct LastInputInfo {
    cb_size: u32,
    dw_time: u32,
}

#[link(name = "user32")]
extern "system" {
    fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
}

/// Milliseconds since the last input of any kind (`A_TimeIdle`).
pub fn idle_ms() -> u32 {
    let mut info = LastInputInfo { cb_size: 8, dw_time: 0 };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return 0;
    }
    unsafe { GetTickCount() }.wrapping_sub(info.dw_time)
}

/// `A_ComputerName` — `COMPUTERNAME`, or the NetBIOS name if the variable is
/// missing (rare, but a service account can lose it).
pub fn computer_name() -> String {
    if let Ok(name) = std::env::var("COMPUTERNAME") {
        if !name.is_empty() {
            return name;
        }
    }
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok = unsafe { GetComputerNameW(buf.as_mut_ptr(), &mut len) };
    if ok == 0 {
        return String::new();
    }
    crate::from_utf16(&buf[..len as usize])
}

/// `A_UserName` — `USERNAME`, with `GetUserNameW` as the fallback.
pub fn user_name() -> String {
    if let Ok(name) = std::env::var("USERNAME") {
        if !name.is_empty() {
            return name;
        }
    }
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok = unsafe { GetUserNameW(buf.as_mut_ptr(), &mut len) };
    if ok == 0 {
        return String::new();
    }
    // `GetUserNameW` includes the terminating NUL in `len`.
    let n = (len as usize).saturating_sub(1);
    crate::from_utf16(&buf[..n.min(buf.len())])
}

/// `DetectHiddenWindows` is a process-wide setting in AHK, so it lives here and
/// every enumeration honours it.
static DETECT_HIDDEN_WINDOWS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn set_detect_hidden_windows(on: bool) {
    DETECT_HIDDEN_WINDOWS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// `DetectHiddenText`, on from the start as in AHK.
static DETECT_HIDDEN_TEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_detect_hidden_text(on: bool) {
    DETECT_HIDDEN_TEXT.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn detect_hidden_text() -> bool {
    DETECT_HIDDEN_TEXT.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn detect_hidden_windows() -> bool {
    DETECT_HIDDEN_WINDOWS.load(std::sync::atomic::Ordering::Relaxed)
}pub fn alt_down() -> bool {
    key_down(VK_MENU) || key_down(VK_LMENU) || key_down(VK_RMENU)
}

pub fn shift_down() -> bool {
    key_down(VK_SHIFT) || key_down(VK_LSHIFT) || key_down(VK_RSHIFT)
}

pub fn win_down() -> bool {
    key_down(VK_LWIN) || key_down(VK_RWIN)
}

/// UTF-16 conversion helper (no `std::os::windows` dependency needed).
/// `SHELLEXECUTEINFOW` (subset used by `Run` for documents/URLs).
#[repr(C)]
pub struct SHELLEXECUTEINFOW {
    pub cb_size: u32,
    pub f_mask: u32,
    pub hwnd: HWND,
    pub lp_verb: *const u16,
    pub lp_file: *const u16,
    pub lp_parameters: *const u16,
    pub lp_directory: *const u16,
    pub n_show: i32,
    pub h_inst_app: *mut c_void,
    pub lp_id_list: *mut c_void,
    pub lp_class: *const u16,
    pub h_key_class: *mut c_void,
    pub dw_hot_key: u32,
    pub h_icon: *mut c_void,
    pub h_process: *mut c_void,
}

#[link(name = "shell32")]
extern "system" {
    pub fn ShellExecuteExW(info: *mut SHELLEXECUTEINFOW) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn GetProcessId(process: *mut c_void) -> DWORD;
}

#[repr(C)]
struct CursorInfo {
    size: DWORD,
    flags: DWORD,
    cursor: HCURSOR,
    at: POINT,
}

/// `A_Cursor`: the pointer on the screen now.
pub fn cursor_name() -> &'static str {
    const NAMES: [(usize, &str); 14] = [
        (32512, "Arrow"), (32513, "IBeam"), (32514, "Wait"), (32515, "Cross"), (32516, "UpArrow"), (32640, "Size"),
        (32641, "Icon"), (32642, "SizeNWSE"), (32643, "SizeNESW"), (32644, "SizeWE"), (32645, "SizeNS"),
        (32646, "SizeAll"), (32648, "No"), (32650, "AppStarting"),
    ];
    let mut info = CursorInfo { size: std::mem::size_of::<CursorInfo>() as DWORD, flags: 0, cursor: std::ptr::null_mut(), at: POINT::default() };
    unsafe { GetCursorInfo(&mut info) };
    let is = |id: usize| unsafe { LoadCursorW(std::ptr::null_mut(), id as *const u16) } == info.cursor;
    if info.cursor.is_null() {
        return "Unknown";
    }
    NAMES.iter().find(|(id, _)| is(*id)).map_or("Unknown", |(_, name)| name)
}

/// The path from the root: Windows looks for a bare `.ini` name in its own folder.
fn ini_path(file: &str) -> Vec<u16> {
    wide(&std::path::absolute(file).map_or_else(|_| file.to_string(), |p| p.to_string_lossy().into_owned()))
}

/// A value of an `.ini`; without `key`, its section, and without `section`, the
/// names of all of them. `None` if it is not there (and `GetLastError` tells).
pub fn ini_read(file: &str, section: Option<&str>, key: Option<&str>) -> Option<String> {
    let file = ini_path(file);
    let mut out = vec![0u16; 65536];
    let size = out.len() as DWORD;
    let len = unsafe {
        SetLastError(0);
        match (section.map(wide), key.map(wide)) {
            (None, _) => GetPrivateProfileSectionNamesW(out.as_mut_ptr(), size, file.as_ptr()),
            (Some(s), None) => GetPrivateProfileSectionW(s.as_ptr(), out.as_mut_ptr(), size, file.as_ptr()),
            (Some(s), Some(k)) => {
                GetPrivateProfileStringW(s.as_ptr(), k.as_ptr(), wide("").as_ptr(), out.as_mut_ptr(), size, file.as_ptr())
            }
        }
    };
    // A file without sections has no names, and that is not an error.
    let no_names = section.is_none() && std::path::Path::new(&crate::from_utf16(&file[..file.len() - 1])).exists();
    if !no_names && unsafe { GetLastError() } != 0 {
        return None;
    }
    out.truncate(len as usize);
    let text = crate::from_utf16(&out).replace('\0', "\n");
    Some(if section.is_none() || key.is_none() { text.trim_end_matches('\n').to_string() } else { text })
}

/// Writes a value of an `.ini`; without `key`, its whole section. Without
/// `value` it is taken away.
pub fn ini_write(file: &str, section: &str, key: Option<&str>, value: Option<&str>) -> std::io::Result<()> {
    let path = ini_path(file);
    if value.is_some() && !std::path::Path::new(file).exists() {
        // Windows would make it ANSI.
        let start = std::iter::once(0xFEFF).chain(format!("[{section}]\r\n").utf16().collect::<Vec<_>>());
        std::fs::write(file, start.flat_map(u16::to_le_bytes).collect::<Vec<u8>>())?;
    }
    let section = wide(section);
    let done = unsafe {
        match (key.map(wide), value) {
            (Some(k), v) => {
                let v = v.map(wide);
                WritePrivateProfileStringW(section.as_ptr(), k.as_ptr(), v.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()), path.as_ptr())
            }
            (None, Some(lines)) => {
                let mut lines = wide(&lines.replace("\r\n", "\n").replace('\n', "\0"));
                lines.push(0);
                WritePrivateProfileSectionW(section.as_ptr(), lines.as_ptr(), path.as_ptr())
            }
            (None, None) => WritePrivateProfileStringW(section.as_ptr(), std::ptr::null(), std::ptr::null(), path.as_ptr()),
        }
    };
    if done == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[link(name = "kernel32")]
extern "system" {
    fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
}

/// `path` with its names of 8.3 characters, if the disk keeps them.
pub fn short_path(path: &str) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetShortPathNameW(wide(path).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| crate::from_utf16(&buf[..n]))
}

pub fn wide(s: &str) -> Vec<u16> {
    s.utf16().chain(std::iter::once(0)).collect()
}

/// Icono elegido por el script con `TraySetIcon`: grande y chico. Vacío: el oficial.
static SCRIPT_ICONS: [std::sync::atomic::AtomicPtr<c_void>; 2] =
    [const { std::sync::atomic::AtomicPtr::new(std::ptr::null_mut()) }; 2];

/// Iconos de las ventanas del script: el de la barra de tareas (32) y el de la
/// barra de título (16); nulos, el oficial. Los anteriores no se liberan: alguna
/// ventana puede estar usándolos.
pub fn set_script_icon(icons: [HANDLE; 2]) {
    for (slot, icon) in SCRIPT_ICONS.iter().zip(icons) {
        slot.store(icon, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Icono de 16x16 para la barra de título: el del script o el oficial.
pub fn small_app_icon() -> HANDLE {
    let icon = SCRIPT_ICONS[1].load(std::sync::atomic::Ordering::SeqCst);
    if icon.is_null() { app_icon() } else { icon }
}

/// Pone en la ventana los iconos actuales (barra de tareas, Alt+Tab y título).
pub fn apply_window_icon(hwnd: HWND) {
    unsafe {
        // One of another thread may be waiting for this one.
        let own = GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) == GetCurrentThreadId();
        for (which, icon) in [(ICON_BIG, app_icon()), (ICON_SMALL, small_app_icon())] {
            if own {
                SendMessageW(hwnd, WM_SETICON, which, icon as isize);
            } else {
                PostMessageW(hwnd, WM_SETICON, which, icon as isize);
            }
        }
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

/// Icono de la aplicación: el que puso el script o, si no, el oficial, leído del
/// **recurso 1** incrustado en el
/// `.exe` (`crates/ark-cli/ark.rc` → `imgs/ico/AutoRustKey.ico`).
///
/// Si el binario no lleva el recurso —los de `cargo test`, por ejemplo— devuelve
/// el icono genérico de Windows, así que nunca es nulo y las ventanas y la
/// bandeja siempre tienen algo que pintar.
pub fn app_icon() -> HANDLE {
    let icon = SCRIPT_ICONS[0].load(std::sync::atomic::Ordering::SeqCst);
    if !icon.is_null() {
        return icon;
    }
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let icon = LoadIconW(hinst, APP_ICON_ID as *const u16);
        if icon.is_null() {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    }
}

/// Reemplaza el icono del ejecutable en `path` por el contenido de `ico` (un
/// archivo `.ico`). Es la parte de icono de Ahk2Exe: el compilador llama a
/// esto para que el `.exe` resultante muestre el icono elegido, tanto en el
/// Explorador como en la barra de título de las ventanas GUI (porque `app_icon()`
/// lee precisamente el `RT_GROUP_ICON` id 1 que aquí se reescribe).
///
/// Usa solo la API de recursos de Win32 (`Begin/Update/EndUpdateResourceW`), sin
/// dependencias externas. Se llama **antes** de añadir el pie del script, para
/// no interferir con la API de recursos.
///
/// `path` debe apuntar a un archivo ya existente (el compilador copia `ark.exe`
/// y luego invoca esto). Si algo falla, descarta los cambios y devuelve un error
/// legible; el `.exe` queda igual salvo el icono.
pub fn set_exe_icon(path: &str, ico: &[u8]) -> Result<(), String> {
    // La API de recursos solo existe en Windows; en otro SO no tiene sentido.
    #[cfg(windows)]
    unsafe {
        let images = parse_ico(ico)?;
        if images.is_empty() {
            return Err("the .ico contains no images".into());
        }
        let wpath = wide(path);
        let h = BeginUpdateResourceW(wpath.as_ptr(), 0);
        if h.is_null() {
            return Err(format!(
                "BeginUpdateResourceW failed for {path}: err {}",
                GetLastError()
            ));
        }
        // Cada imagen del .ico se vuelca como RT_ICON con un id secuencial (1..N).
        for (i, img) in images.iter().enumerate() {
            let id = (i + 1) as usize;
            let ok = UpdateResourceW(
                h,
                RT_ICON,
                id as *const u16,
                0,
                img.data.as_ptr(),
                img.data.len() as u32,
            );
            if ok == 0 {
                EndUpdateResourceW(h, 1); // descartar
                return Err(format!(
                    "UpdateResourceW (RT_ICON {id}) failed: err {}",
                    GetLastError()
                ));
            }
        }
        // El RT_GROUP_ICON (id 1) referencia esas imágenes por su id.
        let group = build_group_icon(&images);
        let ok = UpdateResourceW(
            h,
            RT_GROUP_ICON,
            1 as *const u16,
            0,
            group.as_ptr(),
            group.len() as u32,
        );
        if ok == 0 {
            EndUpdateResourceW(h, 1);
            return Err(format!(
                "UpdateResourceW (RT_GROUP_ICON) failed: err {}",
                GetLastError()
            ));
        }
        if EndUpdateResourceW(h, 0) == 0 {
            return Err(format!("EndUpdateResourceW failed: err {}", GetLastError()));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (path, ico);
        Err("set_exe_icon is only available on Windows".into())
    }
}

/// Una imagen suelta dentro de un `.ico` (datos crudos + metadatos del dir).
struct IcoImage {
    header: [u8; 8], // bWidth,bHeight,bColorCount,bReserved,wPlanes(2),wBitCount(2)
    bytes_in_res: u32,
    data: Vec<u8>,
}

/// Descompone un `.ico` en sus imágenes individuales (cada entrada del
/// directorio apunta a un bloque de `dwBytesInRes` bytes en `dwImageOffset`).
fn parse_ico(ico: &[u8]) -> Result<Vec<IcoImage>, String> {
    if ico.len() < 6 {
        return Err(".ico file too short".into());
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if count == 0 {
        return Err("the .ico declares 0 images".into());
    }
    let mut images = Vec::with_capacity(count);
    let mut off = 6usize;
    for _ in 0..count {
        if off + 16 > ico.len() {
            return Err("truncated .ico directory entry".into());
        }
        // ICONDIRENTRY: w(1) h(1) colors(1) reserved(1) planes(2) bitcount(2) bytesInRes(4) imageOffset(4)
        let mut header = [0u8; 8];
        header.copy_from_slice(&ico[off..off + 8]);
        let bytes_in_res =
            u32::from_le_bytes([ico[off + 8], ico[off + 9], ico[off + 10], ico[off + 11]]);
        let image_offset =
            u32::from_le_bytes([ico[off + 12], ico[off + 13], ico[off + 14], ico[off + 15]])
                as usize;
        let bytes = bytes_in_res as usize;
        if image_offset + bytes > ico.len() {
            return Err(".ico image out of range".into());
        }
        images.push(IcoImage {
            header,
            bytes_in_res,
            data: ico[image_offset..image_offset + bytes].to_vec(),
        });
        off += 16;
    }
    Ok(images)
}

/// Construye el `RT_GROUP_ICON` (NEWHEADER + N entradas GRPICONDIRENTRY de 14
/// bytes) que referencia las imágenes por su id secuencial.
fn build_group_icon(images: &[IcoImage]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + images.len() * 14);
    out.extend_from_slice(&0u16.to_le_bytes()); // reservado
    out.extend_from_slice(&1u16.to_le_bytes()); // tipo = icono
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    for (i, img) in images.iter().enumerate() {
        let id = (i + 1) as u16;
        out.push(img.header[0]); // ancho
        out.push(img.header[1]); // alto
        out.push(img.header[2]); // color count
        out.push(0); // reservado
        out.extend_from_slice(&[img.header[4], img.header[5]]); // planes (LE)
        out.extend_from_slice(&[img.header[6], img.header[7]]); // bitcount (LE)
        out.extend_from_slice(&img.bytes_in_res.to_le_bytes()); // 4 bytes
        out.extend_from_slice(&id.to_le_bytes()); // nID (2 bytes)
    }
    out
}

// ---------------------------------------------------------------------------
// Diálogos nativos de archivo y carpeta (P-04)
//
// Se usan las API clásicas (`GetOpenFileNameW`, `SHBrowseForFolderW`) y no
// `IFileDialog`: sin crates, sin COM manual y el mismo aspecto que AHK.
// ---------------------------------------------------------------------------

/// `OPENFILENAMEW` completo. `repr(C)` reproduce el relleno que mete el
/// compilador de C, así que `size_of` vale para `lStructSize`.
#[repr(C)]
pub struct OpenFileNameW {
    pub lStructSize: DWORD,
    pub hwndOwner: HWND,
    pub hInstance: HINSTANCE,
    pub lpstrFilter: *const u16,
    pub lpstrCustomFilter: *mut u16,
    pub nMaxCustFilter: DWORD,
    pub nFilterIndex: DWORD,
    pub lpstrFile: *mut u16,
    pub nMaxFile: DWORD,
    pub lpstrFileTitle: *mut u16,
    pub nMaxFileTitle: DWORD,
    pub lpstrInitialDir: *const u16,
    pub lpstrTitle: *const u16,
    pub Flags: DWORD,
    pub nFileOffset: u16,
    pub nFileExtension: u16,
    pub lpstrDefExt: *const u16,
    pub lCustData: LPARAM,
    pub lpfnHook: *mut c_void,
    pub lpTemplateName: *const u16,
    pub pvReserved: *mut c_void,
    pub dwReserved: DWORD,
    pub FlagsEx: DWORD,
}

impl Default for OpenFileNameW {
    fn default() -> Self {
        OpenFileNameW {
            lStructSize: std::mem::size_of::<OpenFileNameW>() as DWORD,
            hwndOwner: std::ptr::null_mut(),
            hInstance: std::ptr::null_mut(),
            lpstrFilter: std::ptr::null(),
            lpstrCustomFilter: std::ptr::null_mut(),
            nMaxCustFilter: 0,
            nFilterIndex: 0,
            lpstrFile: std::ptr::null_mut(),
            nMaxFile: 0,
            lpstrFileTitle: std::ptr::null_mut(),
            nMaxFileTitle: 0,
            lpstrInitialDir: std::ptr::null(),
            lpstrTitle: std::ptr::null(),
            Flags: 0,
            nFileOffset: 0,
            nFileExtension: 0,
            lpstrDefExt: std::ptr::null(),
            lCustData: 0,
            lpfnHook: std::ptr::null_mut(),
            lpTemplateName: std::ptr::null(),
            pvReserved: std::ptr::null_mut(),
            dwReserved: 0,
            FlagsEx: 0,
        }
    }
}

// `OPENFILENAMEW` flags.
pub const OFN_OVERWRITEPROMPT: DWORD = 0x0000_0002;
pub const OFN_NOCHANGEDIR: DWORD = 0x0000_0008;
pub const OFN_PATHMUSTEXIST: DWORD = 0x0000_0800;
pub const OFN_FILEMUSTEXIST: DWORD = 0x0000_1000;
pub const OFN_ALLOWMULTISELECT: DWORD = 0x0000_0200;
pub const OFN_EXPLORER: DWORD = 0x0008_0000;

/// `BROWSEINFOW` para `SHBrowseForFolderW`.
#[repr(C)]
pub struct BrowseInfoW {
    pub hwndOwner: HWND,
    pub pidlRoot: *mut c_void,
    pub pszDisplayName: *mut u16,
    pub lpszTitle: *const u16,
    pub ulFlags: UINT,
    pub lpfn: Option<unsafe extern "system" fn(HWND, UINT, LPARAM, LPARAM) -> i32>,
    pub lParam: LPARAM,
    pub iImage: i32,
}

// `BROWSEINFOW` flags.
pub const BIF_RETURNONLYFSDIRS: UINT = 0x0001;
pub const BIF_EDITBOX: UINT = 0x0010;
pub const BIF_NEWDIALOGSTYLE: UINT = 0x0040;

/// `BFFM_SETSELECTIONW`: mensaje que el callback usa para fijar la carpeta
/// inicial (el diálogo clásico no tiene parámetro para eso).
pub const BFFM_SETSELECTIONW: u32 = 0x0400 + 0x67;
/// `BFFM_INITIALIZED`: primer mensaje del callback.
pub const BFFM_INITIALIZED: UINT = 1;

/// `SendMessageW` con `BFFM_SETSELECTIONW`: `lParam` es el `LPARAM` del texto.
pub fn browse_set_selection(hwnd: HWND, text: LPARAM) -> LRESULT {
    unsafe { SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, text) }
}

#[link(name = "comdlg32")]
extern "system" {
    pub fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> BOOL;
    pub fn GetSaveFileNameW(ofn: *mut OpenFileNameW) -> BOOL;
    /// 0 = el usuario canceló; cualquier otra cosa = error real.
    pub fn CommDlgExtendedError() -> DWORD;
}

#[link(name = "advapi32")]
extern "system" {
    /// `A_UserName` fallback. `len` cuenta el NUL final al volver.
    pub fn GetUserNameW(buf: *mut u16, len: *mut u32) -> BOOL;
    pub fn RegOpenKeyExW(key: HANDLE, sub: *const u16, options: u32, sam: u32, out: *mut HANDLE) -> i32;
    pub fn RegCloseKey(key: HANDLE) -> i32;
    pub fn RegCreateKeyExW(
        key: HANDLE,
        sub: *const u16,
        reserved: u32,
        class: *const u16,
        options: u32,
        sam: u32,
        security: *const c_void,
        out: *mut HANDLE,
        disposition: *mut u32,
    ) -> i32;
    pub fn RegSetValueExW(key: HANDLE, name: *const u16, reserved: u32, kind: u32, data: *const u8, len: u32) -> i32;
    pub fn RegQueryValueExW(
        key: HANDLE,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    pub fn RegEnumKeyExW(
        key: HANDLE,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        time: *mut FileTime,
    ) -> i32;
    pub fn RegEnumValueW(
        key: HANDLE,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
}

/// One item of `Loop Reg`: a value (`kind` = `REG_SZ`, ...) or a subkey
/// (`kind` = `KEY`, with its last write time) of `key`.
#[derive(Debug, Clone, PartialEq)]
pub struct RegItem {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub time: String,
}

/// Root of a registry path (`HKLM\Software` -> HKEY_LOCAL_MACHINE + `Software`),
/// with the root spelled in full as AHK reports it in `A_LoopRegKey`.
fn reg_root(path: &str) -> Option<(HANDLE, &'static str, &str)> {
    let (root, rest) = path.split_once('\\').unwrap_or((path, ""));
    let (value, full): (u32, &'static str) = match root.to_ascii_uppercase().as_str() {
        "HKCR" | "HKEY_CLASSES_ROOT" => (0x8000_0000, "HKEY_CLASSES_ROOT"),
        "HKCU" | "HKEY_CURRENT_USER" => (0x8000_0001, "HKEY_CURRENT_USER"),
        "HKLM" | "HKEY_LOCAL_MACHINE" => (0x8000_0002, "HKEY_LOCAL_MACHINE"),
        "HKU" | "HKEY_USERS" => (0x8000_0003, "HKEY_USERS"),
        "HKCC" | "HKEY_CURRENT_CONFIG" => (0x8000_0005, "HKEY_CURRENT_CONFIG"),
        _ => return None,
    };
    // Las raíces son `(HKEY)(LONG)0x8000000x`: con signo, así que en x64 valen
    // 0xFFFFFFFF8000000x.
    Some((value as i32 as isize as HANDLE, full, rest.trim_matches('\\')))
}

fn reg_type_name(kind: u32) -> &'static str {
    match kind {
        1 => "REG_SZ",
        2 => "REG_EXPAND_SZ",
        3 => "REG_BINARY",
        4 => "REG_DWORD",
        5 => "REG_DWORD_BIG_ENDIAN",
        6 => "REG_LINK",
        7 => "REG_MULTI_SZ",
        8 => "REG_RESOURCE_LIST",
        9 => "REG_FULL_RESOURCE_DESCRIPTOR",
        10 => "REG_RESOURCE_REQUIREMENTS_LIST",
        11 => "REG_QWORD",
        _ => "REG_NONE",
    }
}

/// `Loop Reg`: the values and/or subkeys of `path`, recursing into every
/// subkey when `recurse` (values of a key come before its subkeys). An unknown
/// root is an error; a key that does not exist or cannot be read has no items.
/// A registry value as AHK v2's `RegRead` returns it.
#[derive(Debug, Clone, PartialEq)]
pub enum RegValue {
    Text(String),
    Number(f64),
}

/// `RegRead(Key, ValueName)`: `REG_SZ`/`REG_EXPAND_SZ` as text (not
/// expanded), `REG_MULTI_SZ` joined by `\n`, `REG_DWORD`/`REG_QWORD` as a
/// number and `REG_BINARY` as hex digits, like AHK (registry view of the build).
pub fn reg_read(path: &str, value: &str) -> Result<RegValue, String> {
    const KEY_QUERY_VALUE: u32 = 0x0001;
    let (root, _, sub) = reg_root(path.trim()).ok_or_else(|| format!("invalid root key in `{path}`"))?;
    let mut hkey: HANDLE = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(root, wide(sub).as_ptr(), 0, reg_access(KEY_QUERY_VALUE), &mut hkey) };
    if rc != 0 {
        unsafe { SetLastError(rc as u32) };
        unsafe { SetLastError(rc as u32) };
        return Err(format!("(error {rc}) cannot open `{path}`"));
    }
    let name = wide(value);
    let (mut kind, mut len) = (0u32, 0u32);
    let mut data = Vec::new();
    let mut rc = unsafe { RegQueryValueExW(hkey, name.as_ptr(), std::ptr::null_mut(), &mut kind, std::ptr::null_mut(), &mut len) };
    if rc == 0 {
        data = vec![0u8; len as usize + 2];
        rc = unsafe { RegQueryValueExW(hkey, name.as_ptr(), std::ptr::null_mut(), &mut kind, data.as_mut_ptr(), &mut len) };
        data.truncate(len as usize);
    }
    unsafe { RegCloseKey(hkey) };
    if rc != 0 {
        unsafe { SetLastError(rc as u32) };
        return Err(format!("(error {rc}) value `{value}` not found in `{path}`"));
    }
    let text = |d: &[u8]| {
        let units: Vec<u16> = d.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        crate::from_utf16(&units)
    };
    Ok(match kind {
        1 | 2 => RegValue::Text(text(&data).trim_end_matches('\0').to_string()),
        7 => RegValue::Text(
            text(&data).trim_end_matches('\0').split('\0').collect::<Vec<_>>().join("\n"),
        ),
        4 if data.len() >= 4 => RegValue::Number(u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as f64),
        11 if data.len() >= 8 => {
            RegValue::Number(u64::from_le_bytes(data[..8].try_into().unwrap_or_default()) as i64 as f64)
        }
        _ => RegValue::Text(data.iter().map(|b| format!("{b:02X}")).collect()),
    })
}

/// `RegWrite(Value, ValueType, KeyName, ValueName)`: creates the key when it
/// does not exist. `kind` is an AHK type name; the numbers arrive as `f64`.
pub fn reg_write(path: &str, name: &str, kind: &str, value: &RegValue) -> Result<(), String> {
    const KEY_SET_VALUE: u32 = 0x0002;
    let (root, _, sub) = reg_root(path.trim()).ok_or_else(|| format!("invalid root key in `{path}`"))?;
    let text = match value {
        RegValue::Text(t) => t.clone(),
        RegValue::Number(n) => n.to_string(),
    };
    let number = || match value {
        RegValue::Number(n) => Ok(*n as i64),
        RegValue::Text(t) => Err(format!("`{t}` is not a number")),
    };
    let bytes = |s: &str| -> Vec<u8> { s.utf16().flat_map(u16::to_le_bytes).collect() };
    let (code, data) = match kind.trim().to_ascii_uppercase().as_str() {
        "REG_SZ" => (1, bytes(&format!("{text}\0"))),
        "REG_EXPAND_SZ" => (2, bytes(&format!("{text}\0"))),
        "REG_MULTI_SZ" if text.is_empty() => (7, bytes("\0")),
        "REG_MULTI_SZ" => (7, bytes(&format!("{}\0\0", text.trim_end_matches('\n').replace('\n', "\0")))),
        "REG_DWORD" => (4, (number()? as u32).to_le_bytes().to_vec()),
        "REG_QWORD" => (11, number()?.to_le_bytes().to_vec()),
        "REG_BINARY" => {
            let hex: Vec<u8> = text.bytes().collect();
            let data = hex
                .chunks(2)
                .map(|p| std::str::from_utf8(p).ok().filter(|p| p.len() == 2).and_then(|p| u8::from_str_radix(p, 16).ok()))
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(|| format!("`{text}` is not a list of hex digit pairs"))?;
            (3, data)
        }
        other => return Err(format!("unknown value type `{other}`")),
    };
    let mut hkey: HANDLE = std::ptr::null_mut();
    let mut rc = unsafe {
        RegCreateKeyExW(
            root, wide(sub).as_ptr(), 0, std::ptr::null(), 0, KEY_SET_VALUE, std::ptr::null(), &mut hkey, std::ptr::null_mut(),
        )
    };
    if rc == 0 {
        rc = unsafe { RegSetValueExW(hkey, wide(name).as_ptr(), 0, code, data.as_ptr(), data.len() as u32) };
        unsafe { RegCloseKey(hkey) };
    }
    if rc == 0 {
        Ok(())
    } else {
        unsafe { SetLastError(rc as u32) };
        Err(format!("(error {rc}) cannot write `{name}` in `{path}`"))
    }
}

pub fn reg_list(path: &str, values: bool, keys: bool, recurse: bool) -> Result<Vec<RegItem>, String> {
    let (root, full_root, sub) = reg_root(path.trim()).ok_or_else(|| format!("Loop Reg: invalid root key in `{path}`"))?;
    let mut out = Vec::new();
    reg_walk(root, full_root, sub, values, keys, recurse, &mut out);
    Ok(out)
}

fn reg_walk(root: HANDLE, full_root: &str, sub: &str, values: bool, keys: bool, recurse: bool, out: &mut Vec<RegItem>) {
    const KEY_READ: u32 = 0x20019;
    let key_name = if sub.is_empty() { full_root.to_string() } else { format!("{full_root}\\{sub}") };
    let mut hkey: HANDLE = std::ptr::null_mut();
    if unsafe { RegOpenKeyExW(root, wide(sub).as_ptr(), 0, reg_access(KEY_READ), &mut hkey) } != 0 {
        return;
    }
    // Value names reach 16383 chars, key names 255.
    let mut buf = vec![0u16; 16_384];
    if values {
        for index in 0.. {
            let mut len = buf.len() as u32;
            let mut kind = 0u32;
            let rc = unsafe {
                RegEnumValueW(hkey, index, buf.as_mut_ptr(), &mut len, std::ptr::null_mut(), &mut kind, std::ptr::null_mut(), std::ptr::null_mut())
            };
            if rc != 0 {
                break;
            }
            out.push(RegItem {
                key: key_name.clone(),
                name: crate::from_utf16(&buf[..len as usize]),
                kind: reg_type_name(kind).to_string(),
                time: String::new(),
            });
        }
    }
    let mut subkeys = Vec::new();
    for index in 0.. {
        let mut len = buf.len() as u32;
        let mut time = FileTime::default();
        let rc = unsafe {
            RegEnumKeyExW(hkey, index, buf.as_mut_ptr(), &mut len, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), &mut time)
        };
        if rc != 0 {
            break;
        }
        let name = crate::from_utf16(&buf[..len as usize]);
        if keys {
            out.push(RegItem {
                key: key_name.clone(),
                name: name.clone(),
                kind: "KEY".into(),
                time: filetime_stamp(&time).unwrap_or_default(),
            });
        }
        subkeys.push(name);
    }
    unsafe { RegCloseKey(hkey) };
    if recurse {
        for name in subkeys {
            let child = if sub.is_empty() { name } else { format!("{sub}\\{name}") };
            reg_walk(root, full_root, &child, values, keys, recurse, out);
        }
    }
}

#[link(name = "shell32")]
extern "system" {
    pub fn SHParseDisplayName(
        name: *const u16,
        context: *mut c_void,
        out: *mut *mut c_void,
        wanted: u32,
        found: *mut u32,
    ) -> i32;
    pub fn SHBrowseForFolderW(bi: *mut BrowseInfoW) -> *mut c_void;
    pub fn SHGetPathFromIDListW(pidl: *const c_void, path: *mut u16) -> BOOL;
    /// Añade, modifica o quita un icono de la bandeja del sistema.
    pub fn Shell_NotifyIconW(msg: DWORD, data: *const NotifyIconDataW) -> BOOL;
}

#[link(name = "ole32")]
extern "system" {
    /// `COINIT_APARTMENTTHREADED` = 2. `S_OK`/`S_FALSE` = vale; el resto se
    /// ignora porque el diálogo funciona igual.
    pub fn CoInitializeEx(reserved: *mut c_void, coinit: DWORD) -> i32;
    pub fn CoUninitialize();
    pub fn CoTaskMemFree(mem: *mut c_void);
}

// ---------------------------------------------------------------------------
// Nombres localizados de días y meses, para `FormatTime`
// ---------------------------------------------------------------------------

/// `LOCALE_USER_DEFAULT`: el idioma que el usuario tiene configurado.
pub const LOCALE_USER_DEFAULT: u32 = 0x0400;
/// `LOCALE_SDAYNAME1` + 0..6 (domingo … sábado).
pub const LOCALE_SDAYNAME1: u32 = 0x2A;
/// `LOCALE_SABBREVDAYNAME1` + 0..6.
pub const LOCALE_SABBREVDAYNAME1: u32 = 0x31;
/// `LOCALE_SSHORTESTDAYNAME1` + 0..6, Monday first (Vista+): "Mo", "lu".
pub const LOCALE_SSHORTESTDAYNAME1: u32 = 0x60;
/// `LOCALE_SMONTHNAME1` + 0..11.
pub const LOCALE_SMONTHNAME1: u32 = 0x38;
/// `LOCALE_SABBREV_MONTHNAME1` + 0..11.
pub const LOCALE_SABBREV_MONTHNAME1: u32 = 0x44;
/// "a. m." / "AM" según el idioma.
pub const LOCALE_S1159: u32 = 0x28;
/// "p. m." / "PM".
pub const LOCALE_S2359: u32 = 0x29;

#[link(name = "kernel32")]
extern "system" {
    /// `cch` = tamaño del búfer en caracteres; devuelve 0 si no hay dato.
    pub fn GetLocaleInfoW(locale: u32, lctype: u32, buf: *mut u16, cch: i32) -> i32;
    fn GetDateFormatW(locale: u32, flags: u32, date: *const SystemTime, format: *const u16, buf: *mut u16, cch: i32) -> i32;
    fn GetTimeFormatW(locale: u32, flags: u32, time: *const SystemTime, format: *const u16, buf: *mut u16, cch: i32) -> i32;
}

type Formatter = unsafe extern "system" fn(u32, u32, *const SystemTime, *const u16, *mut u16, i32) -> i32;

fn formatted(call: Formatter, locale: u32, flags: u32, when: &SystemTime, picture: Option<&str>) -> String {
    let picture: Option<Vec<u16>> = picture.map(|p| p.utf16().chain([0]).collect());
    let mut buf = vec![0u16; 2000];
    let n = unsafe { call(locale, flags, when, picture.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()), buf.as_mut_ptr(), buf.len() as i32) };
    crate::from_utf16(&buf[..(n - 1).max(0) as usize])
}

/// A date as Windows writes it in `locale`; empty if it cannot.
pub fn date_text(locale: u32, flags: u32, when: &SystemTime, picture: Option<&str>) -> String {
    formatted(GetDateFormatW, locale, flags, when, picture)
}

/// The same with the time.
pub fn time_text(locale: u32, flags: u32, when: &SystemTime, picture: Option<&str>) -> String {
    formatted(GetTimeFormatW, locale, flags, when, picture)
}

/// Un texto de la configuración regional del usuario (`None` si no existe).
/// Sin esto `FormatTime` escribiría los días y meses en inglés y cantaría en
/// cualquier equipo que no esté en inglés.
pub fn locale_string(lctype: u32) -> Option<String> {
    let mut buf = vec![0u16; 128];
    let n = unsafe { GetLocaleInfoW(LOCALE_USER_DEFAULT, lctype, buf.as_mut_ptr(), 128) };
    if n <= 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
    if end == 0 {
        return None;
    }
    Some(crate::from_utf16(&buf[..end]))
}

// ---------------------------------------------------------------------------
// FFI genérico (E-07) y lectura de status bar de otro proceso (E-16)
// ---------------------------------------------------------------------------

// `SendMessageTimeoutW` (user32): envía un mensaje con tiempo de espera y
// escribe el resultado del mensaje en `*result`. Imprescindible para
// `SB_GETTEXTW` de un status bar de otro proceso, donde no podemos pasar
// nuestro propio búfer (el puntero sería inválido en el espacio del destino).

// Funciones de `kernel32` para memoria de otro proceso (E-16) y para convertir
// cadenas a la página de códigos ANSI del sistema (E-07, tipo `AStr`).
#[link(name = "kernel32")]
extern "system" {
    pub fn VirtualAllocEx(
        process: *mut c_void,
        addr: *mut c_void,
        size: usize,
        alloc_type: u32,
        protect: u32,
    ) -> *mut c_void;
    pub fn VirtualFreeEx(
        process: *mut c_void,
        addr: *mut c_void,
        size: usize,
        free_type: u32,
    ) -> i32;
    pub fn ReadProcessMemory(
        process: *mut c_void,
        base: *const c_void,
        buffer: *mut u8,
        size: usize,
        read: *mut usize,
    ) -> i32;
    pub fn WideCharToMultiByte(
        codepage: u32,
        flags: u32,
        wide: *const u16,
        wide_len: i32,
        multi: *mut u8,
        multi_len: i32,
        default: *const u8,
        used_default: *mut i32,
    ) -> i32;
    pub fn MultiByteToWideChar(
        codepage: u32,
        flags: u32,
        multi: *const u8,
        multi_len: i32,
        wide: *mut u16,
        wide_len: i32,
    ) -> i32;
}

/// `CP_ACP`: la página de códigos ANSI del sistema (la usa `WideCharToMultiByte`).
pub const CP_ACP: u32 = 0;

/// `CP_OEMCP`: la página de códigos de la consola (la que usa el `cmd.exe`).
pub const CP_OEMCP: u32 = 1;

/// Decodifica bytes de una página de códigos de Windows (`CP_ACP` = 0,
/// `CP_OEMCP` = 1, o un número como 1252). Los bytes que no existen en esa
/// página se sustituyen, igual que hace Windows; `None` solo si la página es
/// desconocida para el sistema.
///
/// Es lo que permite leer un TXT de Tango en ANSI sin pasar por PowerShell
/// (`S72-01`): `MultiByteToWideChar` ya está en kernel32 desde Windows 2000, así
/// que sirve también para el binario x86 de Windows 7.
pub fn from_code_page(code_page: u32, bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    let len = bytes.len() as i32;
    let need = unsafe {
        MultiByteToWideChar(
            code_page,
            0,
            bytes.as_ptr(),
            len,
            std::ptr::null_mut(),
            0,
        )
    };
    if need <= 0 {
        return None;
    }
    let mut buf = vec![0u16; need as usize];
    let n = unsafe {
        MultiByteToWideChar(
            code_page,
            0,
            bytes.as_ptr(),
            len,
            buf.as_mut_ptr(),
            need,
        )
    };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(crate::from_utf16(&buf))
}

/// Codifica texto en una página de códigos de Windows (`CP_ACP` = 0). Los
/// caracteres que no existen en esa página se pierden como `?`, que es lo que
/// hace Windows en vez de fallar.
pub fn to_code_page(code_page: u32, s: &str) -> Option<Vec<u8>> {
    let w: Vec<u16> = s.utf16().collect();
    if w.is_empty() {
        return Some(Vec::new());
    }
    let need = unsafe {
        WideCharToMultiByte(
            code_page,
            0,
            w.as_ptr(),
            w.len() as i32,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if need <= 0 {
        return None;
    }
    let mut out = vec![0u8; need as usize];
    let n = unsafe {
        WideCharToMultiByte(
            code_page,
            0,
            w.as_ptr(),
            w.len() as i32,
            out.as_mut_ptr(),
            need,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if n <= 0 {
        return None;
    }
    out.truncate(n as usize);
    Some(out)
}

/// Convierte UTF-8/UTF-16 a la página de códigos ANSI del sistema (tipo `AStr`
/// de `DllCall`). Devuelve los bytes **sin** terminador; quien llama añade el 0.
pub fn to_ansi(s: &str) -> Vec<u8> {
    let w: Vec<u16> = s.utf16().collect();
    let need = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            w.as_ptr(),
            w.len() as i32,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if need <= 0 {
        return Vec::new();
    }
    let mut out = vec![0u8; need as usize];
    unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            w.as_ptr(),
            w.len() as i32,
            out.as_mut_ptr(),
            need,
            std::ptr::null(),
            std::ptr::null_mut(),
        );
    }
    out
}

/// Resuelve `[dll\]función` a un puntero de función real mediante
/// `LoadLibraryA`/`GetProcAddress`, sin crates externos. Si `dll` está vacío se
/// prueba una lista corta de DLL del sistema (como hace AHK cuando no se indica
/// la biblioteca). Sin el export exacto, prueba con `W` al final. Devuelve
/// `None` si la DLL o el export no existen.
pub fn foreign_proc(dll: &str, proc: &str) -> Option<*const c_void> {
    // Looked up once: a script may make thousands of calls per second.
    static FOUND: Mutex<Option<HashMap<(String, String), usize>>> = Mutex::new(None);
    let key = (dll.to_string(), proc.to_string());
    let mut found = FOUND.lock().unwrap_or_else(|p| p.into_inner());
    let found = found.get_or_insert_with(HashMap::new);
    if let Some(addr) = found.get(&key) {
        return Some(*addr as *const c_void);
    }
    let addr = find_foreign_proc(dll, proc)?;
    found.insert(key, addr as usize);
    Some(addr)
}

/// `#DllLoad file`: loads the library for good. `false` when it cannot.
/// `#WinActivateForce`: without trying the gentle way first.
static ACTIVATE_FORCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_activate_force(on: bool) {
    ACTIVATE_FORCE.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[link(name = "kernel32")]
extern "system" {
    fn SetDllDirectoryW(path: *const u16) -> BOOL;
}

/// Where libraries are looked for besides the usual places; empty: nowhere else.
pub fn set_dll_folder(folder: &str) {
    let path = wide(folder);
    unsafe { SetDllDirectoryW(if folder.is_empty() { std::ptr::null() } else { path.as_ptr() }) };
}

pub fn load_library(path: &str) -> bool {
    !unsafe { LoadLibraryW(wide(path).as_ptr()) }.is_null()
}

fn find_foreign_proc(dll: &str, proc: &str) -> Option<*const c_void> {
    let cstr = |s: &str| -> Vec<u8> { s.bytes().chain(std::iter::once(0)).collect() };
    // As AHK: the one that takes Unicode if there is none with that very name.
    let names = [cstr(proc), cstr(&format!("{proc}W"))];
    let usual = ["user32", "kernel32", "comctl32", "gdi32"];
    let files = if dll.is_empty() { &usual[..] } else { &[dll][..] };
    files.iter().find_map(|file| {
        let module = unsafe { LoadLibraryW(wide(file).as_ptr()) };
        names.iter().map(|n| unsafe { GetProcAddress(module, n.as_ptr()) }).find(|p| !module.is_null() && !p.is_null())
    }).map(|p| p as *const c_void)
}

/// Lee el texto de un status bar de **otro proceso** sin crashearlo (E-16).
/// Asigna el búfer de texto *dentro del proceso destino* con `VirtualAllocEx`,
/// le pide que escriba ahí vía `SendMessageTimeoutW` y lo recupera con
/// `ReadProcessMemory`.
fn status_bar_text_remote(sb: HWND, part: usize) -> String {
    let pid = pid_of(sb);
    if pid == 0 {
        return String::new();
    }
    // PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION
    let access = 0x10 | 0x8 | 0x20;
    let h = unsafe { OpenProcess(access, 0, pid) };
    if h.is_null() {
        return String::new();
    }
    let index = part.saturating_sub(1);
    let mut len: usize = 0;
    // SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG
    let ok = unsafe {
        SendMessageTimeoutW(
            sb,
            SB_GETTEXTLENGTHW,
            index,
            0,
            0x1 | 0x8,
            2000,
            &mut len,
        )
    };
    if ok == 0 || len == 0 {
        unsafe { CloseHandle(h) };
        return String::new();
    }
    let buf_bytes = (len + 1) * 2;
    // MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE
    let remote = unsafe {
        VirtualAllocEx(h, std::ptr::null_mut(), buf_bytes, 0x1000 | 0x2000, 0x4)
    };
    if remote.is_null() {
        unsafe { CloseHandle(h) };
        return String::new();
    }
    let mut copied: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            sb,
            SB_GETTEXTW,
            index,
            remote as usize,
            0x1 | 0x8,
            2000,
            &mut copied,
        )
    };
    let mut local: Vec<u16> = vec![0u16; len as usize + 1];
    if ok != 0 {
        unsafe {
            ReadProcessMemory(
                h,
                remote as *const c_void,
                local.as_mut_ptr() as *mut u8,
                buf_bytes,
                std::ptr::null_mut(),
            );
        }
    }
    unsafe {
        // MEM_RELEASE
        VirtualFreeEx(h, remote, 0, 0x8000);
        CloseHandle(h);
    }
    let take = (copied & 0xFFFF) as usize;
    let take = take.min(local.len().saturating_sub(1));
    crate::from_utf16(&local[..take])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un carácter fuera del BMP ocupa dos unidades UTF-16: reservar
    /// `chars().count()` dejaba el bloque del portapapeles corto y truncaba el
    /// carácter.
    #[test]
    fn clipboard_text_keeps_emoji_and_has_no_length_cap() {
        let long = "x".repeat(70_000) + "\u{1F600}";
        assert_eq!(clipboard_text(&clipboard_units(&long)), long);
        assert_eq!(clipboard_text(&[0x61, 0x62]), "ab");
    }

    #[test]
    fn clipboard_units_count_surrogate_pairs() {
        // 'a' + emoji (2 unidades) + NUL.
        let units = clipboard_units("a\u{1F600}");
        assert_eq!(units.len(), 4);
        assert_eq!(units.last(), Some(&0u16));
        // El emoji viaja como par subrogado, no como un `u16` truncado.
        assert!(units[1] >= 0xD800 && units[1] <= 0xDBFF, "primer subrogado");
        assert!(units[2] >= 0xDC00 && units[2] <= 0xDFFF, "segundo subrogado");
        // Ida y vuelta.
        let back = String::from_utf16(&units[..units.len() - 1]).unwrap();
        assert_eq!(back, "a\u{1F600}");
    }

    /// Los ayudantes de proceso ven al propio binario de test.
    #[test]
    fn process_helpers_see_the_current_process() {
        let me = std::process::id();
        assert!(process_alive(me), "el propio proceso deberia estar vivo");
        assert!(!process_alive(0), "el PID 0 nunca es un proceso real");
        assert!(!process_alive(999_999), "un PID inventado no esta vivo");
        assert!(process_wait(me, 0) == false, "el test sigue corriendo");
    }

    /// `process_path` devuelve el ejecutable y `find_process` lo encuentra por
    /// nombre, con y sin `.exe`.
    #[test]
    fn find_process_locates_this_binary_by_name() {
        let me = std::process::id();
        let path = process_path(me).expect("ruta del ejecutable");
        let name = std::path::Path::new(&path)
            .file_name()
            .expect("nombre")
            .to_string_lossy()
            .to_string();
        let found = find_process(&name).expect("deberia encontrarse");
        assert!(process_alive(found));
        let sin_ext = name.trim_end_matches(".exe").to_string();
        assert!(find_process(&sin_ext).is_some(), "sin .exe tambien");
        assert!(find_process("no_existe_jamas_xyz").is_none());
    }

    /// `locale_string` trae los nombres de la configuración regional del
    /// sistema (en un equipo en español, "lunes" y no "Monday").
    #[test]
    fn locale_string_returns_names() {
        let lunes = locale_string(LOCALE_SDAYNAME1).expect("nombre del lunes");
        assert!(!lunes.is_empty());
        assert_ne!(lunes, "LOCALE_SDAYNAME1");
        let enero = locale_string(LOCALE_SMONTHNAME1).expect("nombre de enero");
        assert!(!enero.is_empty());
        assert_ne!(lunes, enero);
    }

    /// E-07: la FFI genérica resuelve un export por nombre y lo invoca con los
    /// trampolines, sin crates externos. `lstrlenW` no está en ninguna lista
    /// blanca: aquí se ejercita el camino general.

    /// E-07: `foreign_proc` falla limpiamente con un export o DLL inexistente.
    #[test]
    fn ffi_unknown_export_is_none() {
        // Q8: sin DLL y sin la `W` final, como AHK.
        assert!(foreign_proc("", "PostMessage").is_some());
        assert_eq!(foreign_proc("", "PostMessage"), foreign_proc("user32", "PostMessageW"));
        assert!(foreign_proc("user32", "MessageBox").is_some());
        assert!(foreign_proc("kernel32", "NoExisteEstaFuncion12345").is_none());
        assert!(foreign_proc("no_existe_dll_xyz.dll", "X").is_none());
    }

    /// E-07: `to_ansi` produce bytes ANSI para una cadena conocida.
    #[test]
    fn to_ansi_basic() {
        let bytes = to_ansi("AB");
        assert_eq!(bytes, b"AB");
    }
}

/// `SetForegroundWindow` que no se rinde ante el bloqueo de foco de Windows:
/// si falla, se engancha un momento a la cola de entrada de la ventana activa
/// (lo mismo que hace AutoHotkey en `WinActivate`).
pub unsafe fn force_foreground(hwnd: HWND) -> bool {
    if !ACTIVATE_FORCE.load(std::sync::atomic::Ordering::Relaxed) && SetForegroundWindow(hwnd) != 0 && GetForegroundWindow() == hwnd {
        return true;
    }
    let fg = GetForegroundWindow();
    let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
    let me = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
    let attached = script_thread::attach(me, fg_thread);
    BringWindowToTop(hwnd);
    SetForegroundWindow(hwnd);
    if attached {
        AttachThreadInput(me, fg_thread, 0);
    }
    GetForegroundWindow() == hwnd
}

#[cfg(test)]
mod script_icon_tests {
    use super::*;

    #[test]
    fn script_icon_replaces_the_official_one() {
        let before = app_icon();
        let icon = unsafe { CopyIcon(before) };
        set_script_icon([icon, std::ptr::null_mut()]);
        assert_eq!((app_icon(), small_app_icon()), (icon, icon));
        set_script_icon([std::ptr::null_mut(); 2]);
        assert_eq!(app_icon(), before);
    }
}

#[repr(C)]
struct TextMetricW {
    height: i32,
    ascent: i32,
    descent: i32,
    internal_leading: i32,
    external_leading: i32,
    ave_char_width: i32,
    max_char_width: i32,
    weight: i32,
    overhang: i32,
    digitized_aspect_x: i32,
    digitized_aspect_y: i32,
    first_char: u16,
    last_char: u16,
    default_char: u16,
    break_char: u16,
    italic: u8,
    underlined: u8,
    struck_out: u8,
    pitch_and_family: u8,
    char_set: u8,
}

#[link(name = "gdi32")]
extern "system" {
    fn GetTextMetricsW(hdc: HDC, tm: *mut TextMetricW) -> BOOL;
}
#[link(name = "user32")]
extern "system" {
    fn DrawTextW(hdc: HDC, text: *const u16, len: i32, rc: *mut RECT, format: u32) -> i32;
}

/// What AHK v2 measures to size a control: the text box (`DrawText` with
/// `DT_CALCRECT`) plus the font's `tmHeight`, `tmAveCharWidth` and
/// `tmExternalLeading`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GdiText {
    pub overhang: i32,
    pub w: i32,
    pub h: i32,
    pub tm_height: i32,
    pub ave_char: i32,
    pub ext_leading: i32,
    /// Width of a check box / radio circle (`SM_CXMENUCHECK`), the extra
    /// AHK v2 adds to a `Checkbox`/`Radio` text (15 on Windows 11, 13 on 7).
    pub check: i32,
}

/// Measures `text` with a GDI font of `px` pixels (`lfHeight = -px`), like
/// AHK's `Gui.Add`. `wrap` breaks lines at that width (`DT_WORDBREAK`).
pub fn gdi_measure_text(family: &str, px: i32, bold: bool, italic: bool, text: &str, wrap: Option<i32>) -> GdiText {
    let format = DT_NOPREFIX | DT_EXPANDTABS | if wrap.is_some() { DT_WORDBREAK } else { 0 };
    let face: Vec<u16> = family.utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let font = CreateFontW(-px, 0, 0, 0, if bold { 700 } else { 400 }, italic as DWORD, 0, 0, 1, 0, 0, 0, 0, face.as_ptr());
        let size = gdi_draw_size(font, text, wrap.unwrap_or(0).max(0), format);
        DeleteObject(font);
        size
    }
}

pub const DT_WORDBREAK: u32 = 0x10;
pub const DT_EXPANDTABS: u32 = 0x40;
pub const DT_NOPREFIX: u32 = 0x800;
pub const DT_EDITCONTROL: u32 = 0x2000;

#[link(name = "gdi32")]
extern "system" {
    fn GetCharABCWidthsW(dc: HDC, first: u32, last: u32, abc: *mut i32) -> i32;
}

/// `DrawText` without drawing: what `text` takes from a rectangle `right` wide.
pub fn gdi_draw_size(font: HANDLE, text: &str, right: i32, format: u32) -> GdiText {
    const DT_CALCRECT: u32 = 0x400;
    let body: Vec<u16> = if text.is_empty() { "H".utf16().collect() } else { text.utf16().collect() };
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let old = SelectObject(dc, font);
        let mut tm: TextMetricW = std::mem::zeroed();
        GetTextMetricsW(dc, &mut tm);
        let mut rc = RECT { left: 0, top: 0, right, bottom: 0 };
        let height = DrawTextW(dc, body.as_ptr(), body.len() as i32, &mut rc, DT_CALCRECT | format);
        // What the last character sticks out, which `DrawText` does not count.
        let (mut abc, mut overhang) = ([0i32; 3], 0);
        let last = *body.last().unwrap_or(&0) as u32;
        if !text.is_empty() && GetCharABCWidthsW(dc, last, last, abc.as_mut_ptr()) != 0 && abc[2] < 0 {
            overhang = -abc[2];
        }
        SelectObject(dc, old);
        ReleaseDC(std::ptr::null_mut(), dc);
        GdiText {
            w: rc.right - rc.left,
            overhang,
            h: height,
            tm_height: tm.height,
            ave_char: tm.ave_char_width,
            ext_leading: tm.external_leading,
            check: GetSystemMetrics(71), // SM_CXMENUCHECK
        }
    }
}

#[cfg(test)]
mod gdi_text_tests {
    #[test]
    fn segoe_ui_9pt_metrics_match_windows() {
        let m = super::gdi_measure_text("Segoe UI", 12, false, false, "Auto width", None);
        assert!((15..=16).contains(&m.tm_height), "{m:?}");
        assert!(m.w > 40 && m.w < 80, "{m:?}");
        let two = super::gdi_measure_text("Segoe UI", 12, false, false, "aaaa bbbb cccc", Some(30));
        assert!(two.h >= 32, "{two:?}");
    }
}

#[link(name = "urlmon")]
extern "system" {
    pub fn URLDownloadToFileW(caller: *mut c_void, url: *const u16, file: *const u16, reserved: u32, status: *mut c_void) -> i32;
}

/// `SetRegView`: KEY_WOW64_32KEY or KEY_WOW64_64KEY for every key, or 0.
pub static REG_VIEW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn reg_access(sam: u32) -> u32 {
    sam | REG_VIEW.load(std::sync::atomic::Ordering::Relaxed)
}

/// `RegCreateKey`, with every key on the way.
pub fn reg_create_key(path: &str) -> Result<(), String> {
    let (root, _, sub) = reg_root(path.trim()).ok_or_else(|| format!("invalid root key in `{path}`"))?;
    let mut key: HANDLE = std::ptr::null_mut();
    const KEY_WRITE: u32 = 0x2_0006;
    reg_result(unsafe { RegCreateKeyExW(root, wide(sub).as_ptr(), 0, std::ptr::null(), 0, reg_access(KEY_WRITE), std::ptr::null(), &mut key, std::ptr::null_mut()) }, "RegCreateKey", path)?;
    unsafe { RegCloseKey(key) };
    Ok(())
}

fn reg_result(code: i32, function: &str, path: &str) -> Result<(), String> {
    if code == 0 {
        return Ok(());
    }
    unsafe { SetLastError(code as u32) };
    Err(format!("{function} `{path}` (error {code})"))
}

/// `RegDelete(KeyName, ValueName)`; an empty name is the default value.
pub fn reg_delete_value(path: &str, name: &str) -> Result<(), String> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegDeleteValueW(key: HANDLE, name: *const u16) -> i32;
    }
    let (root, _, sub) = reg_root(path.trim()).ok_or_else(|| format!("invalid root key in `{path}`"))?;
    let mut key: HANDLE = std::ptr::null_mut();
    const KEY_SET_VALUE: u32 = 2;
    let mut code = unsafe { RegOpenKeyExW(root, wide(sub).as_ptr(), 0, reg_access(KEY_SET_VALUE), &mut key) };
    if code == 0 {
        code = unsafe { RegDeleteValueW(key, wide(name).as_ptr()) };
        unsafe { RegCloseKey(key) };
    }
    reg_result(code, "RegDelete", path)
}

/// `RegDeleteKey`: the key and everything in it.
pub fn reg_delete_key(path: &str) -> Result<(), String> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegDeleteTreeW(root: HANDLE, sub: *const u16) -> i32;
        fn RegDeleteKeyExW(root: HANDLE, sub: *const u16, view: u32, reserved: u32) -> i32;
    }
    let (root, _, sub) = reg_root(path.trim()).ok_or_else(|| format!("invalid root key in `{path}`"))?;
    // With an empty subkey Windows would empty the whole root.
    if sub.is_empty() {
        return Err(format!("RegDeleteKey: `{path}` is a root key"));
    }
    // DELETE | ENUMERATE_SUB_KEYS | SET_VALUE | QUERY_VALUE.
    const EMPTY_IT: u32 = 0x1_0000 | 8 | 2 | 1;
    let (sub, mut key): (_, HANDLE) = (wide(sub), std::ptr::null_mut());
    let mut code = unsafe { RegOpenKeyExW(root, sub.as_ptr(), 0, reg_access(EMPTY_IT), &mut key) };
    if code == 0 {
        code = unsafe { RegDeleteTreeW(key, std::ptr::null()) };
        unsafe { RegCloseKey(key) };
    }
    if code == 0 {
        code = unsafe { RegDeleteKeyExW(root, sub.as_ptr(), reg_access(0), 0) };
    }
    reg_result(code, "RegDeleteKey", path)
}

#[cfg(test)]
mod reg_tests {
    use super::*;

    #[test]
    fn reg_write_round_trips_every_type() {
        #[link(name = "advapi32")]
        extern "system" {
            fn RegDeleteKeyW(key: HANDLE, sub: *const u16) -> i32;
        }
        let sub = format!("Software\\ArkRegWriteTest{}", std::process::id());
        let key = format!("HKCU\\{sub}");
        // A low-integrity process (a sandbox) cannot write to HKCU.
        if reg_write(&key, "v", "REG_SZ", &RegValue::Number(0.0)).is_err_and(|e| e.contains("(error 5)")) {
            return;
        }
        let check = |kind: &str, value: RegValue, back: RegValue| {
            reg_write(&key, "v", kind, &value).unwrap();
            assert_eq!(reg_read(&key, "v"), Ok(back), "{kind}");
        };
        let text = |t: &str| RegValue::Text(t.into());
        check("REG_SZ", text("a\u{f1}o"), text("a\u{f1}o"));
        check("REG_SZ", RegValue::Number(5.0), text("5"));
        check("REG_MULTI_SZ", text("a\nb"), text("a\nb"));
        check("REG_DWORD", RegValue::Number(1.0), RegValue::Number(1.0));
        check("REG_QWORD", RegValue::Number(-2.0), RegValue::Number(-2.0));
        check("reg_binary", text("01FFA0"), text("01FFA0"));
        let errors = [reg_write(&key, "v", "REG_BINARY", &text("0")), reg_write(&key, "v", "REG_DWORD", &text("x")), reg_write(&key, "v", "NOPE", &text(""))];
        let (root, _, _) = reg_root(&key).unwrap();
        unsafe { RegDeleteKeyW(root, wide(&sub).as_ptr()) };
        assert!(errors.iter().all(|e| e.is_err()));
    }

    #[test]
    fn reg_read_gets_text_and_numbers() {
        let v = super::reg_read(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild").unwrap();
        assert!(matches!(v, super::RegValue::Text(t) if !t.is_empty()));
        assert!(super::reg_read(r"HKCU\NoExiste\Ark", "x").is_err());
    }
}

#[link(name = "kernel32")]
extern "system" {
    pub fn MulDiv(n: i32, by: i32, over: i32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    pub fn DragAcceptFiles(hwnd: HWND, accept: BOOL);
    fn DragQueryFileW(drop: HANDLE, index: UINT, text: *mut u16, len: UINT) -> UINT;
    fn DragQueryPoint(drop: HANDLE, point: *mut POINT) -> BOOL;
    fn DragFinish(drop: HANDLE);
}

/// The files of a `WM_DROPFILES` and where they fell; it frees them.
/// # Safety
/// `drop` is the one of the message.
pub unsafe fn dropped_files(drop: HANDLE) -> (Vec<String>, POINT) {
    let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
    let mut files = Vec::new();
    for i in 0..count {
        let mut text = vec![0u16; DragQueryFileW(drop, i, std::ptr::null_mut(), 0) as usize + 1];
        let len = DragQueryFileW(drop, i, text.as_mut_ptr(), text.len() as u32) as usize;
        files.push(from_utf16(&text[..len]));
    }
    let mut point = POINT { x: 0, y: 0 };
    DragQueryPoint(drop, &mut point);
    DragFinish(drop);
    (files, point)
}

/// Where a `String` keeps half of a surrogate pair, which AHK's texts may
/// have on its own: U+D800 is U+10F800, and so on (private use).
const HALVES: u32 = 0x10F800;

/// The UTF-16 units of a text of the script.
pub trait Utf16 {
    fn utf16(&self) -> impl Iterator<Item = u16> + Clone + '_;
}

impl Utf16 for str {
    fn utf16(&self) -> impl Iterator<Item = u16> + Clone + '_ {
        self.chars().flat_map(|c| {
            let mut units = [0u16; 2];
            let count = match half(c) {
                Some(unit) => {
                    units[0] = unit;
                    1
                }
                None => c.encode_utf16(&mut units).len(),
            };
            units.into_iter().take(count)
        })
    }
}

/// The half of a pair that `c` stands for.
pub fn half(c: char) -> Option<u16> {
    (c as u32).checked_sub(HALVES).map(|n| 0xD800 + n as u16)
}

pub fn from_utf16(units: &[u16]) -> String {
    let lone = |unit: u16| char::from_u32(HALVES + (unit - 0xD800) as u32).unwrap_or(char::REPLACEMENT_CHARACTER);
    char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or_else(|e| lone(e.unpaired_surrogate()))).collect()
}

/// `text` with each pair as two halves, for what goes unit by unit.
pub fn apart(text: &str) -> String {
    text.utf16().map(|u| from_utf16(&[u])).collect()
}

/// The two halves of `apart` are one character again.
pub fn whole(text: &str) -> String {
    from_utf16(&text.utf16().collect::<Vec<u16>>())
}

/// Adds `more`; two halves that meet are a character again.
pub fn join(text: &mut String, more: &str) {
    let ends = text.chars().next_back().and_then(half).filter(|u| *u < 0xDC00);
    let starts = more.chars().next().and_then(half).filter(|u| *u >= 0xDC00);
    if let (Some(high), Some(low), Some(first)) = (ends, starts, more.chars().next()) {
        text.pop();
        text.push_str(&from_utf16(&[high, low]));
        text.push_str(&more[first.len_utf8()..]);
    } else {
        text.push_str(more);
    }
}

/// For a file: UTF-8 has no halves of pairs.
pub fn to_utf8(text: &str) -> std::borrow::Cow<'_, str> {
    if text.chars().any(|c| half(c).is_some()) {
        text.chars().map(|c| if half(c).is_some() { char::REPLACEMENT_CHARACTER } else { c }).collect::<String>().into()
    } else {
        text.into()
    }
}

/// What the script does while one of its windows attends a message it sent: that
/// window may have to run a function of the script (`SetWindowSubclass`).
static LEND: std::sync::OnceLock<fn(&mut dyn FnMut())> = std::sync::OnceLock::new();

pub fn set_lend(f: fn(&mut dyn FnMut())) {
    let _ = LEND.set(f);
}

fn while_sending<R>(f: impl FnOnce() -> R) -> R {
    match LEND.get() {
        Some(lend) if script_thread::is_current() => {
            let (mut f, mut result) = (Some(f), None);
            lend(&mut || result = f.take().map(|f| f()));
            result.expect("sent")
        }
        _ => f(),
    }
}

/// Functions of Windows that send messages to the window and wait for them.
macro_rules! senders {
    ($($name:ident($($arg:ident: $t:ty),*) -> $r:ty;)*) => {
        mod sender {
            use super::*;
            #[link(name = "user32")]
            extern "system" {
                $(pub fn $name($($arg: $t),*) -> $r;)*
            }
        }
        $(
            /// # Safety
            /// As the function of Windows.
            pub unsafe fn $name($($arg: $t),*) -> $r {
                while_sending(|| sender::$name($($arg),*))
            }
        )*
    };
}

senders! {
    SetActiveWindow(hwnd: HWND) -> HWND;
    BringWindowToTop(hwnd: HWND) -> BOOL;
    SetWindowRgn(hwnd: HWND, rgn: *mut c_void, redraw: BOOL) -> i32;
    SetMenu(hwnd: HWND, menu: HMENU) -> BOOL;
    DrawMenuBar(hwnd: HWND) -> BOOL;
    SetLayeredWindowAttributes(hwnd: HWND, key: u32, alpha: u8, flags: DWORD) -> BOOL;
    DestroyWindow(hwnd: HWND) -> BOOL;
    SetWindowLongW(hwnd: HWND, index: i32, value: i32) -> i32;
    SetForegroundWindow(hwnd: HWND) -> BOOL;
    ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
    SendMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> LRESULT;
    UpdateWindow(hwnd: HWND) -> BOOL;
    SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: UINT) -> BOOL;
    GetWindowTextW(hwnd: HWND, text: *mut u16, max: i32) -> i32;
    GetWindowTextLengthW(hwnd: HWND) -> i32;
    SetWindowTextW(hwnd: HWND, text: *const u16) -> BOOL;
    SetFocus(hwnd: HWND) -> HWND;
    SendMessageTimeoutW(hwnd: HWND, msg: u32, wparam: usize, lparam: usize, flags: u32, timeout: u32, result: *mut usize) -> BOOL;
    EnableWindow(hwnd: HWND, enable: BOOL) -> BOOL;
}
