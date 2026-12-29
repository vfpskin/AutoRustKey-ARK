//! Native Win32 window for a script's `Gui()`, as AutoHotkey v2 builds it:
//! every control is a real Windows control (`Button`, `Edit`, `Static`,
//! `SysListView32`…) with its own `HWND`, font and messages.
//!
//! GDI+ drawing stays for `.arkui` / `.arkskin` only (`GuiWindow`). This module
//! speaks the same protocol (`GuiCmd` in, `GuiEvent` out), so the interpreter
//! talks to both windows the same way.

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Mutex};

use ark_win::*;

use crate::native_list;
use crate::{
    menu, tray, Control, ControlKind, ControlUpdate, GuiCmd, GuiEvent, GuiWindow, ListAction,
    ListReply, TreeAction, TreeReply, OPEN_WINDOWS,
};

#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControlsEx(icc: *const InitCommonControls) -> BOOL;
    fn SetWindowSubclass(
        hwnd: HWND,
        proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT,
        id: usize,
        data: usize,
    ) -> BOOL;
    fn DefSubclassProc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
}

#[link(name = "uxtheme")]
extern "system" {
    fn SetWindowTheme(hwnd: HWND, app: *const u16, list: *const u16) -> i32;
    fn EnableThemeDialogTexture(hwnd: HWND, flags: u32) -> i32;
}

extern "system" {
    fn DrawTextW(hdc: HDC, text: *const u16, len: i32, rc: *mut RECT, format: u32) -> i32;
    fn EnableWindow(hwnd: HWND, enable: BOOL) -> BOOL;
    fn IsWindowEnabled(hwnd: HWND) -> BOOL;
    fn GetMessagePos() -> u32;
    fn GetNextDlgGroupItem(dlg: HWND, ctrl: HWND, previous: BOOL) -> HWND;
    fn GetClassInfoExW(module: HINSTANCE, class: *const u16, info: *mut c_void) -> BOOL;
    fn IsDialogMessageW(dlg: HWND, msg: *mut MSG) -> BOOL;
    fn GetSysColorBrush(index: i32) -> *mut c_void;
    fn GetSysColor(index: i32) -> u32;
    fn SetBkColor(hdc: HDC, color: u32) -> u32;
    fn GetStockObject(which: i32) -> *mut c_void;
    fn GetNextDlgTabItem(dlg: HWND, ctl: HWND, previous: BOOL) -> HWND;
    fn IsChild(parent: HWND, child: HWND) -> BOOL;
    fn MapWindowPoints(from: HWND, to: HWND, points: *mut POINT, count: u32) -> i32;
    fn CreateDialogIndirectParamW(
        instance: *mut c_void,
        template: *const DlgTemplate,
        parent: HWND,
        proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> isize,
        param: LPARAM,
    ) -> HWND;
}

/// `DLGTEMPLATE` with no menu, class, title nor controls.
#[repr(C)]
struct DlgTemplate {
    style: u32,
    ex: u32,
    /// Item count, x, y, cx, cy, menu, class, title.
    rest: [u16; 8],
}

/// `DRAWITEMSTRUCT`.
#[repr(C)]
struct DrawItem {
    kind: u32,
    ctrl: u32,
    id: u32,
    action: u32,
    state: u32,
    hwnd: HWND,
    dc: HDC,
    rc: RECT,
    data: usize,
}

/// Font of a native control (`LOGFONT`), `px` tall.
#[derive(Clone, Debug, PartialEq)]
pub struct LogFont {
    pub family: String,
    pub px: i32,
    pub weight: i32,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub quality: u32,
}

impl LogFont {
    pub unsafe fn create(&self) -> ark_win::HANDLE {
        let face = wide(&self.family);
        // Windows' `DEFAULT_GUI_FONT`, which AHK uses as it is.
        let default = self.family == "MS Shell Dlg" && (self.px, self.weight, self.quality) == (11, 400, 0) && !self.italic && !self.underline && !self.strike;
        CreateFontW(
            -self.px, 0, 0, 0, self.weight, self.italic as u32, self.underline as u32, self.strike as u32,
            !default as u32, 0, 0, self.quality, 0, face.as_ptr(),
        )
    }
}

/// `BackgroundRed`, `BackgroundTrans` and `BackgroundDefault` of a control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Back {
    Color(u32),
    Trans,
    Default,
}

/// What only a native control needs to know when it is created.
#[derive(Clone, Debug, Default)]
pub struct Extra {
    pub back: Option<Back>,
    pub font: Option<LogFont>,
    /// The tab control and its page (0-based) this control lives in.
    pub page: Option<(String, usize)>,
    /// `Tab3`: the pages sit on a dialog that moves with the tab control.
    pub tab_dialog: bool,
    /// What `set_picture` shows.
    pub image: String,
}

#[repr(C)]
struct InitCommonControls {
    size: u32,
    classes: u32,
}

#[repr(C)]
struct Nmhdr {
    from: HWND,
    id: usize,
    code: i32,
}

#[repr(C)]
struct TvItem {
    mask: u32,
    item: isize,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    text_max: i32,
    image: i32,
    selected_image: i32,
    children: i32,
    lparam: isize,
}

impl Default for TvItem {
    fn default() -> Self {
        // Plain C struct: all zero is the empty item.
        unsafe { std::mem::zeroed() }
    }
}

impl Default for LvItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
struct NmTreeView {
    hdr: Nmhdr,
    action: u32,
    old: TvItem,
    new: TvItem,
    drag: POINT,
}

#[repr(C)]
struct LvItem {
    mask: u32,
    item: i32,
    sub_item: i32,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    text_max: i32,
    image: i32,
    lparam: isize,
}

#[repr(C)]
struct NmListView {
    hdr: Nmhdr,
    item: i32,
    sub_item: i32,
    new_state: u32,
    old_state: u32,
    changed: u32,
    action: POINT,
    lparam: isize,
}

/// `NMTVITEMCHANGE`, `NMTVDISPINFOW`, `NMLVDISPINFOW`.
#[repr(C)]
struct NmTreeChange {
    hdr: Nmhdr,
    changed: u32,
    item: isize,
    new_state: u32,
    old_state: u32,
    lparam: isize,
}

#[repr(C)]
struct NmTreeEdit {
    hdr: Nmhdr,
    item: TvItem,
}

#[repr(C)]
struct NmListEdit {
    hdr: Nmhdr,
    item: LvItem,
}

#[repr(C)]
struct TcItem {
    mask: u32,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    text_max: i32,
    image: i32,
    lparam: isize,
}

// ---- Window messages and styles -------------------------------------------
const WM_DESTROY_: u32 = 0x0002;
const WM_SIZE_: u32 = 0x0005;
const WM_CLOSE_: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_DRAWITEM: u32 = 0x002B;
const WM_SETFONT: u32 = 0x0030;
const WM_NOTIFY: u32 = 0x004E;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_DROPFILES: u32 = 0x0233;
const WM_KEYDOWN_: u32 = 0x0100;
const WM_COMMAND_: u32 = 0x0111;
const WM_HSCROLL: u32 = 0x0114;
const WM_VSCROLL: u32 = 0x0115;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORLISTBOX: u32 = 0x0134;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_WAKE: u32 = 0x0400; // also DM_GETDEFID: `IsDialogMessage` asks it
const DC_HASDEFID: isize = 0x534B;

const WS_TABSTOP: u32 = 0x0001_0000;
const WS_GROUP: u32 = 0x0002_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_HSCROLL: u32 = 0x0010_0000;
const WS_DISABLED: u32 = 0x0800_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;

const COLOR_BTNFACE: i32 = 15;
const COLOR_WINDOW: i32 = 5;

// Static / Button / Edit / ComboBox / ListBox styles.
const SS_CENTER: u32 = 0x1;
const SS_RIGHT: u32 = 0x2;
const SS_BITMAP: u32 = 0xE;
const SS_ICON: u32 = 0x3;
const SS_LEFTNOWORDWRAP: u32 = 0xC;
const BS_DEFPUSHBUTTON: u32 = 0x1;
const BS_AUTOCHECKBOX: u32 = 0x3;
const BS_AUTO3STATE: u32 = 0x6;
const BS_GROUPBOX: u32 = 0x7;
const BS_AUTORADIOBUTTON: u32 = 0x9;
const BS_MULTILINE: u32 = 0x2000;
const ES_CENTER: u32 = 0x1;
const ES_RIGHT: u32 = 0x2;
const ES_MULTILINE: u32 = 0x4;
const ES_UPPERCASE: u32 = 0x8;
const ES_LOWERCASE: u32 = 0x10;
const ES_PASSWORD: u32 = 0x20;
const ES_AUTOVSCROLL: u32 = 0x40;
const ES_AUTOHSCROLL: u32 = 0x80;
const ES_READONLY: u32 = 0x800;
const ES_WANTRETURN: u32 = 0x1000;
const ES_NUMBER: u32 = 0x2000;
const CBS_NOINTEGRALHEIGHT: u32 = 0x400;
const CBS_SIMPLE: u32 = 0x1;
const CBS_DROPDOWN: u32 = 0x2;
const CBS_UPPERCASE: u32 = 0x2000;
const CBS_LOWERCASE: u32 = 0x4000;
const CBS_DROPDOWNLIST: u32 = 0x3;
const CBS_AUTOHSCROLL: u32 = 0x40;
const CBS_SORT: u32 = 0x100;
const LBS_NOTIFY: u32 = 0x1;
const LBS_SORT: u32 = 0x2;
const LBS_NOSEL: u32 = 0x4000;
const LBS_EXTENDEDSEL: u32 = 0x800;
const LBS_USETABSTOPS: u32 = 0x80;
const TBS_AUTOTICKS: u32 = 0x1;
const TBS_NOTICKS: u32 = 0x10;
const TBS_LEFT: u32 = 0x4; // also "top"
const TBS_BOTH: u32 = 0x8;
const TBS_FIXEDLENGTH: u32 = 0x40;
const TBS_TOOLTIPS: u32 = 0x100;

// Control messages.
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const EM_GETSEL: u32 = 0x00B0;
const EM_SETSEL: u32 = 0x00B1;
const EM_SETREADONLY: u32 = 0x00CF;
const EM_LIMITTEXT: u32 = 0x00C5;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_GETLBTEXT: u32 = 0x0148;
const CB_GETLBTEXTLEN: u32 = 0x0149;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_SELECTSTRING: u32 = 0x014D;
const CB_SETCURSEL: u32 = 0x014E;
const CB_GETCOUNT: u32 = 0x0146;
const CB_DELETESTRING: u32 = 0x0144;
const CB_SETMINVISIBLE: u32 = 0x1701;
const LB_ADDSTRING: u32 = 0x0180;
const LB_DELETESTRING: u32 = 0x0182;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_SETSEL: u32 = 0x0185;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const LB_GETTEXT: u32 = 0x0189;
const LB_GETTEXTLEN: u32 = 0x018A;
const LB_GETCOUNT: u32 = 0x018B;
const LB_SELECTSTRING: u32 = 0x018C;
const STM_SETIMAGE: u32 = 0x0172;

// Common controls.
const UDM_SETRANGE32: u32 = 0x046F;
const UDM_SETPOS32: u32 = 0x0471;
const UDM_GETPOS32: u32 = 0x0472;
const UDS_WRAP: u32 = 0x1;
const UDS_SETBUDDYINT: u32 = 0x2;
const UDS_ALIGNRIGHT: u32 = 0x4;
const UDS_ALIGNLEFT: u32 = 0x8;
const UDS_AUTOBUDDY: u32 = 0x10;
const UDS_ARROWKEYS: u32 = 0x20;
const UDS_HORZ: u32 = 0x40;
const TBM_GETPOS: u32 = 0x0400;
const TBM_SETPOS: u32 = 0x0405;
const TBM_SETRANGEMIN: u32 = 0x0407;
const TBM_SETRANGEMAX: u32 = 0x0408;
const TBS_VERT: u32 = 0x2;
const PBM_SETPOS: u32 = 0x0402;
const PBM_SETRANGE32: u32 = 0x0406;
const PBM_GETPOS: u32 = 0x0408;
const PBS_SMOOTH: u32 = 0x1;
const PBS_VERTICAL: u32 = 0x4;
const SB_SETTEXTW: u32 = 0x040B;
const SB_SETPARTS: u32 = 0x0404;
const TCM_GETCURSEL: u32 = 0x130B;
const TCM_SETCURSEL: u32 = 0x130C;
const TCM_DELETEALLITEMS: u32 = 0x1309;
const TCM_INSERTITEMW: u32 = 0x133E;
const TCM_GETITEMCOUNT: u32 = 0x1304;
const TCM_GETITEMW: u32 = 0x133C;
const TCM_DELETEITEM: u32 = 0x1308;
pub const TCM_ADJUSTRECT: u32 = 0x1328;
const TCS_BOTTOM: u32 = 0x2; // `Right` with `TCS_VERTICAL`
const TCS_VERTICAL: u32 = 0x80;
const TCS_BUTTONS: u32 = 0x100;
const TCS_MULTILINE: u32 = 0x200;
const HKM_SETHOTKEY: u32 = 0x0401;
const HKM_GETHOTKEY: u32 = 0x0402;
const HKM_SETRULES: u32 = 0x0403;
const DTM_GETSYSTEMTIME: u32 = 0x1001;
const DTM_SETSYSTEMTIME: u32 = 0x1002;
const DTM_SETFORMATW: u32 = 0x1032;
const MCM_GETCURSEL: u32 = 0x1001;
const MCM_SETCURSEL: u32 = 0x1002;

const LVS_REPORT: u32 = 0x1;
const LVS_SHOWSELALWAYS: u32 = 0x8;
const LVIS_FOCUSED: u32 = 0x1;
const LVIS_SELECTED: u32 = 0x2;

const TVS_HASBUTTONS: u32 = 0x1;
const TVS_HASLINES: u32 = 0x2;
const TVS_LINESATROOT: u32 = 0x4;
const TVS_SHOWSELALWAYS: u32 = 0x20;
const TVE_EXPAND: usize = 0x2;

// Notifications.
const NM_CLICK: i32 = -2;
const NM_DBLCLK: i32 = -3;
const NM_RETURN: i32 = -4;
const NM_SETFOCUS: i32 = -7;
const NM_KILLFOCUS: i32 = -8;
const LVN_ITEMCHANGED: i32 = -101;
const LVN_ENDLABELEDITW: i32 = -176;
const TVN_ITEMCHANGEDW: i32 = -419;
const TVN_ENDLABELEDITW: i32 = -460;
const LVN_COLUMNCLICK: i32 = -108;
const TVN_SELCHANGEDW: i32 = -451;
const TVN_ITEMEXPANDEDW: i32 = -455;
const TCN_SELCHANGE: i32 = -551;

/// `(gui HWND, control id, control HWND)` of every native control, so
/// `GuiCtrl.Hwnd` returns the real window (`SetWindowSubclass`, `DllCall`).
static CONTROLS: Mutex<Vec<(isize, String, isize)>> = Mutex::new(Vec::new());
/// Top-level windows created by this module.
static WINDOWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Is `gui` a native `Gui()` window (not a GDI+ `.arkui` one)?
pub fn is_native(gui: HWND) -> bool {
    lock(&WINDOWS).contains(&(gui as isize))
}

/// Windows with `-DPIScale`.
static UNSCALED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// `±DPIScale` of a window.
pub fn set_scaling(gui: HWND, on: bool) {
    let mut unscaled = lock(&UNSCALED);
    unscaled.retain(|h| *h != gui as isize);
    if !on {
        unscaled.push(gui as isize);
    }
}

/// What a size that a script gives for `hwnd`, a native window or a control
/// of one, is counted in: 96 unless it follows the scale of the screen.
pub fn scale_of(hwnd: HWND) -> i32 {
    let mut gui = hwnd;
    while !gui.is_null() && !is_native(gui) {
        gui = unsafe { GetParent(gui) };
    }
    if gui.is_null() || lock(&UNSCALED).contains(&(gui as isize)) { 96 } else { ark_win::dpi() as i32 }
}

/// From a size of the script to one of the screen, and back.
pub fn scaled(hwnd: HWND, n: i32) -> i32 {
    unsafe { ark_win::MulDiv(n, scale_of(hwnd), 96) }
}

pub fn unscaled(hwnd: HWND, n: i32) -> i32 {
    unsafe { ark_win::MulDiv(n, 96, scale_of(hwnd)) }
}

/// Treat `gui` as a native window without creating one: the interpreter's
/// tests drive `Gui.Add` through a fake handle and a plain channel.
#[doc(hidden)]
pub fn mark_native(gui: HWND) {
    lock(&WINDOWS).push(gui as isize);
}

/// The `HWND` of control `id` inside native window `gui`.
pub fn control_hwnd(gui: HWND, id: &str) -> Option<HWND> {
    lock(&CONTROLS)
        .iter()
        .find(|(g, c, _)| *g == gui as isize && c == id)
        .map(|(_, _, h)| *h as HWND)
}

/// The window and the id of a control, for `GuiCtrlFromHwnd`.
pub fn control_of(hwnd: HWND) -> Option<(HWND, String)> {
    lock(&CONTROLS).iter().find(|(_, _, h)| *h == hwnd as isize).map(|(g, c, _)| (*g as HWND, c.clone()))
}

struct NativeCtrl {
    id: String,
    kind: ControlKind,
    hwnd: HWND,
    fg: Option<u32>,
    back: Option<Back>,
    /// Of `Back::Color`, with its `COLORREF`.
    brush: Option<(u32, *mut c_void)>,
    /// `TreeView`: our item ids (`u32`, what the script sees) ↔ `HTREEITEM`.
    /// `Picture`: the bitmap or icon shown, freed with the window.
    image: (*mut c_void, bool),
    page: Option<(String, usize)>,
    /// `Tab3`: the dialog its pages sit on (null for any other control).
    dialog: HWND,
    /// As the script set them: a page out of sight hides and disables its
    /// controls whatever these say.
    visible: bool,
    enabled: bool,
    /// Notification codes asked for with `OnCommand`.
    codes: Vec<u32>,
    /// The same with `OnNotify`.
    notify_codes: Vec<u32>,
}

struct Native {
    hwnd: HWND,
    events: mpsc::Sender<GuiEvent>,
    commands: mpsc::Receiver<GuiCmd>,
    ctrls: Vec<NativeCtrl>,
    next_cid: u16,
    /// `BackColor`: `(COLORREF, brush)`.
    bg: Option<(u32, *mut c_void)>,
    fonts: Vec<(LogFont, *mut c_void)>,
    /// Least and most of the client area: see `GuiCmd::Track`.
    track: [[Option<i32>; 2]; 2],
    menu: HMENU,
    menu_model: Option<menu::MenuModel>,
    shown: bool,
    /// Placed by a first `Show` (also `Show("Hide")`, as AHK).
    placed: bool,
    confirm_close: bool,
    default_button: u16,
    /// Script writes (`ctrl.Value := …`) do not raise `Change`, as in AHK.
    quiet: bool,
    last_kind: Option<ControlKind>,
    /// `GuiCmd::Close` seen: destroy once the queue is drained.
    destroy: bool,
    /// Inside `IsDialogMessage`: a `WM_COMMAND` without a window is then the
    /// default button (Enter), not a menu item.
    in_dialog_message: bool,
    /// The radio already reported for the key being handled: with the arrows
    /// Windows clicks it twice.
    radio_clicked: HWND,
}

/// Start a native window on its own thread. Same contract as
/// [`crate::spawn_detached`]: the window starts hidden until `ShowWindow`.
pub fn spawn(window: GuiWindow) -> (HWND, mpsc::Sender<GuiCmd>, mpsc::Receiver<GuiEvent>) {
    let (event_tx, event_rx) = mpsc::channel::<GuiEvent>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<GuiCmd>();
    let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();
    let spec = Spec {
        title: window.title.clone(),
        caption: window.caption,
        tool_window: window.tool_window,
        parent: window.parent_hwnd as isize,
        resizable: window.resizable,
        on_top: window.always_on_top,
        style: (window.style_add, window.style_remove),
        ex: (window.ex_style_add, window.ex_style_remove),
        min: (window.min_w > 0 || window.min_h > 0).then_some((window.min_w, window.min_h)),
    };
    ark_win::script_thread::window_thread(move || {
        ark_win::script_thread::join();
        unsafe { run(spec, event_tx, cmd_rx, hwnd_tx) };
        ark_win::script_thread::leave();
    });
    let hwnd = hwnd_rx.recv().unwrap_or(0) as HWND;
    (hwnd, cmd_tx, event_rx)
}

struct Spec {
    title: String,
    caption: bool,
    tool_window: bool,
    /// `+Parent`, or 0.
    parent: isize,
    resizable: bool,
    on_top: bool,
    style: (u32, u32),
    ex: (u32, u32),
    min: Option<(i32, i32)>,
}

const CLASS: &str = "AutoHotkeyGUI";

/// The caption of a button takes several lines: it has them, or it has room.
fn wraps(text: &str, o: &str) -> bool {
    !has_off(o, "wrap") && (text.contains('\n') || explicit_size(o) || several_rows(o))
}

unsafe fn run(
    spec: Spec,
    events: mpsc::Sender<GuiEvent>,
    commands: mpsc::Receiver<GuiCmd>,
    hwnd_tx: mpsc::Sender<isize>,
) {
    let icc = InitCommonControls {
        size: std::mem::size_of::<InitCommonControls>() as u32,
        // WIN95 | DATE | STANDARD | LINK classes.
        classes: 0xFF | 0x100 | 0x4000 | 0x8000,
    };
    InitCommonControlsEx(&icc);
    let instance = GetModuleHandleW(std::ptr::null());
    let class = wide(CLASS);
    let wc = WNDCLASSEXW {
        cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfn_wnd_proc: Some(wnd_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: if cfg!(target_pointer_width = "64") { 48 } else { 30 }, // DLGWINDOWEXTRA
        h_instance: instance,
        h_icon: app_icon(),
        h_cursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
        h_brush: (COLOR_BTNFACE + 1) as isize as *mut c_void,
        lpsz_menu_name: std::ptr::null(),
        lpsz_class_name: class.as_ptr(),
        h_icon_sm: small_app_icon(),
    };
    RegisterClassExW(&wc); // fails harmlessly once the class exists

    // AHK v2 default: WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX.
    let mut style = WS_POPUP | WS_CLIPSIBLINGS | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut ex = 0u32;
    if !spec.caption {
        style &= !WS_CAPTION;
    }
    if spec.resizable {
        style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
    }
    if spec.tool_window {
        ex |= WS_EX_TOOLWINDOW;
    }
    if spec.on_top {
        ex |= WS_EX_TOPMOST;
    }
    style = (style | spec.style.0) & !spec.style.1;
    ex = (ex | spec.ex.0) & !spec.ex.1;
    if spec.parent != 0 {
        style = style & !WS_POPUP | WS_CHILD;
    }
    let title = wide(&spec.title);
    let hwnd = CreateWindowExW(
        ex,
        class.as_ptr(),
        title.as_ptr(),
        style,
        0x8000_0000u32 as i32, // CW_USEDEFAULT
        0x8000_0000u32 as i32,
        0, // until `Show`, or for ever
        0,
        spec.parent as HWND,
        std::ptr::null_mut(),
        instance,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        let _ = hwnd_tx.send(0);
        return;
    }
    ark_win::apply_window_icon(hwnd);
    let boxed = Box::new(Native {
        hwnd,
        events,
        commands,
        ctrls: Vec::new(),
        next_cid: 3, // 1 and 2 are IDOK / IDCANCEL
        bg: None,
        fonts: Vec::new(),
        track: [spec.min.map_or([None; 2], |(w, h)| [Some(w), Some(h)]), [None; 2]],
        menu: std::ptr::null_mut(),
        menu_model: None,
        shown: false,
        placed: false,
        confirm_close: false,
        default_button: 0,
        quiet: false,
        last_kind: None,
        destroy: false,
        in_dialog_message: false,
        radio_clicked: std::ptr::null_mut(),
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(boxed) as isize);
    lock(&WINDOWS).push(hwnd as isize);
    add_runner();
    OPEN_WINDOWS.fetch_add(1, Ordering::SeqCst);
    let _ = hwnd_tx.send(hwnd as isize);

    OWN.set(hwnd as isize);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        dispatch(hwnd, &mut msg);
    }
    lock(&WINDOWS).retain(|w| *w != hwnd as isize);
    remove_runner();
    lock(&CONTROLS).retain(|(g, _, _)| *g != hwnd as isize);
    OPEN_WINDOWS.fetch_sub(1, Ordering::SeqCst);
}

thread_local! {
    /// The objects of the `ActiveX` controls of this thread, with their window.
    static ACTIVE_X: std::cell::RefCell<Vec<(isize, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The same ones on their way to the thread of the script.
static HANDED: Mutex<Vec<(isize, usize)>> = Mutex::new(Vec::new());

/// What `ark_win::com::receive` takes, once, for the `ActiveX` control `hwnd`.
pub fn take_active_x(hwnd: HWND) -> Option<usize> {
    let mut handed = lock(&HANDED);
    let i = handed.iter().position(|(h, _)| *h == hwnd as isize)?;
    Some(handed.remove(i).1)
}

/// Instead of a coordinate, in `ShowWindow`.
pub const CENTER: i32 = i32::MIN;

/// The class of a `Custom` control: `ClassSysLink`.
pub fn custom_class(options: &str) -> Option<&str> {
    let words = options.split_whitespace().map(|w| w.trim_start_matches('+'));
    words.filter_map(|w| w.get(..5).filter(|k| k.eq_ignore_ascii_case("class")).map(|_| &w[5..])).last()
}

/// Whether a window of that class can be made here.
pub fn class_exists(class: &str) -> bool {
    let name = wide(class);
    let mut info = [0u64; 10]; // WNDCLASSEXW
    info[0] = if usize::BITS == 64 { 80 } else { 48 };
    let here = unsafe { GetModuleHandleW(std::ptr::null()) };
    [std::ptr::null_mut(), here].iter().any(|m| unsafe { GetClassInfoExW(*m, name.as_ptr(), info.as_mut_ptr() as *mut c_void) } != 0)
}

/// Whether an `ActiveX` control keeps the key of a message.
unsafe fn active_x_takes(msg: &mut MSG) -> bool {
    if !(0x100..=0x109).contains(&msg.message) {
        return false;
    }
    let object = ACTIVE_X.with_borrow(|all| all.iter().find(|(h, _)| IsChild(*h as HWND, msg.hwnd) != 0).map(|(_, o)| *o));
    object.is_some_and(|o| ark_win::com::translate_key(o, msg as *mut MSG as *mut c_void))
}

/// One turn of the message loop of the window `hwnd`.
unsafe fn dispatch(hwnd: HWND, msg: &mut MSG) {
    // `OnMessage` sees a posted message first, before `IsDialogMessage`
    // keeps it (the characters typed at the window); `wnd_proc` reports
    // the ones sent.
    if !msg.hwnd.is_null() {
        if tray::note_message(msg.hwnd as isize, msg.message, msg.wParam, msg.lParam).is_some() {
            return;
        }
        SEEN.set((msg.hwnd as isize, msg.message, msg.wParam, msg.lParam));
    }
    if active_x_takes(msg) {
        return;
    }
    // Esc: AHK's `Escape` event (before `IsDialogMessage` turns it into an
    // `IDCANCEL` that a menu item with id 2 would share).
    if msg.message == WM_KEYDOWN_
        && msg.wParam == 0x1B
        && (msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd) != 0)
        && !dropped_down(msg.hwnd)
    {
        if let Some(st) = state(hwnd) {
            st.emit("", "escape", 0, 0, 0);
        }
        return;
    }
    // Ctrl+A selects everything in an `Edit`, also where Windows does not do it.
    let ctrl_a = msg.message == WM_KEYDOWN_ && msg.wParam == 0x41 && ark_win::GetKeyState(0x11) < 0 && ark_win::GetKeyState(0x12) >= 0;
    if ctrl_a && state(hwnd).is_some_and(|st| st.ctrls.iter().any(|c| c.hwnd == msg.hwnd)) && ark_win::class_name_of(msg.hwnd) == "Edit" {
        SendMessageW(msg.hwnd, EM_SETSEL, 0, -1);
        return;
    }
    if msg.message == WM_KEYDOWN_ && state(hwnd).is_some_and(|st| st.page_key(msg.hwnd, msg.wParam)) {
        return;
    }
    if let Some(st) = state(hwnd) {
        st.in_dialog_message = true;
        st.radio_clicked = std::ptr::null_mut();
    }
    let done = IsDialogMessageW(hwnd, msg) != 0;
    if let Some(st) = state(hwnd) {
        st.in_dialog_message = false;
    }
    if done {
        return;
    }
    TranslateMessage(msg);
    DispatchMessageW(msg);
}

/// `Sleep` in a function that runs on the thread of a window: the window goes
/// on attending its messages. `false`: this thread has no window.
pub fn sleep_attending(ms: u32) -> bool {
    let hwnd = OWN.get() as HWND;
    if hwnd.is_null() {
        return false;
    }
    let until = std::time::Instant::now() + std::time::Duration::from_millis(ms as u64);
    let mut msg = MSG::default();
    loop {
        while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, 1) } != 0 {
            // `WM_QUIT` belongs to the loop of the window.
            if msg.message == 0x0012 {
                unsafe { PostQuitMessage(msg.wParam as i32) };
                std::thread::sleep(until.saturating_duration_since(std::time::Instant::now()));
                return true;
            }
            unsafe { dispatch(hwnd, &mut msg) };
        }
        let left = until.saturating_duration_since(std::time::Instant::now()).as_millis() as u32;
        if left == 0 {
            return true;
        }
        unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, left, 0x04FF) }; // QS_ALLINPUT
    }
}

#[link(name = "user32")]
extern "system" {
    fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> BOOL;
    fn MsgWaitForMultipleObjects(count: u32, handles: *const *mut c_void, all: BOOL, ms: u32, mask: u32) -> u32;
}

/// Is the focused control an open drop-down list? Esc then closes the list.
unsafe fn dropped_down(focus: HWND) -> bool {
    const CB_GETDROPPEDSTATE: u32 = 0x0157;
    let combo = GetParent(focus);
    SendMessageW(focus, CB_GETDROPPEDSTATE, 0, 0) != 0
        || (!combo.is_null() && SendMessageW(combo, CB_GETDROPPEDSTATE, 0, 0) != 0)
}

unsafe fn state<'a>(hwnd: HWND) -> Option<&'a mut Native> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Native;
    if ptr.is_null() {
        None
    } else {
        Some(&mut *ptr)
    }
}

thread_local! {
    /// The window of this thread.
    static OWN: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// The posted message that `OnMessage` saw already, on its way to `wnd_proc`.
    static SEEN: std::cell::Cell<(isize, u32, WPARAM, LPARAM)> = const { std::cell::Cell::new((0, 0, 0, 0)) };
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let this = (hwnd as isize, msg, wparam, lparam);
    if SEEN.get() == this {
        SEEN.set((0, 0, 0, 0));
    } else if let Some(answer) = tray::note_message(hwnd as isize, msg, wparam, lparam) {
        return answer;
    }
    let Some(st) = state(hwnd) else {
        return DefDlgProcW(hwnd, msg, wparam, lparam);
    };
    match msg {
        WM_WAKE => {
            st.drain();
            if st.destroy {
                // After `drain`: WM_DESTROY frees `st`.
                DestroyWindow(hwnd);
                return 0;
            }
            // `DM_GETDEFID`: the default button for Enter.
            if st.default_button != 0 {
                return (DC_HASDEFID << 16) | st.default_button as isize;
            }
            0
        }
        WM_COMMAND_ => {
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            let id = (wparam & 0xFFFF) as u32;
            if lparam == 0 {
                if st.in_dialog_message && st.default_button != 0 && id == st.default_button as u32 {
                    // Enter, with the default button on a `Tab3` page.
                    let button = st.ctrls.iter().find(|c| GetDlgCtrlID(c.hwnd) == id as i32);
                    if let Some(c) = button.filter(|c| IsWindowEnabled(c.hwnd) != 0) {
                        st.emit(&c.id, "click", 0, 0, 0);
                    }
                    return 0;
                }
                if code == 0 && id == 2 && (st.menu.is_null() || GetMenuState(st.menu, 2, 0) == u32::MAX) {
                    st.emit("", "escape", 0, 0, 0);
                    return 0;
                }
                if code == 0 && id != 0 && !st.menu.is_null() {
                    st.emit(&id.to_string(), "menuselect", 0, 0, 0);
                }
                return 0;
            }
            st.on_command(lparam as HWND, code);
            0
        }
        WM_NOTIFY => {
            let hdr = &*(lparam as *const Nmhdr);
            let watched = st.ctrls.iter().find(|c| c.hwnd == hdr.from && c.notify_codes.contains(&(hdr.code as u32)));
            if let (Some(c), Some(run)) = (watched, NOTIFY.get()) {
                let id = c.id.clone();
                if let Some(answer) = run(hwnd, &id, hdr.code, lparam) {
                    return answer;
                }
            }
            // The script may have closed the window.
            match state(hwnd) {
                Some(st) => st.on_notify(hdr, lparam),
                None => 0,
            }
        }
        WM_HSCROLL | WM_VSCROLL if lparam != 0 => {
            let code = wparam & 0xFFFF;
            // SB_ENDSCROLL (8) follows every change; TB_THUMBTRACK (5) is the drag.
            if code != 8 && code != 5 {
                if let Some(c) = st.ctrls.iter().find(|c| c.hwnd == lparam as HWND) {
                    let id = c.id.clone();
                    st.emit(&id, "change", 0, 0, 0);
                }
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = wparam as HDC;
            let of = |h: HWND| st.ctrls.iter().find(|c| c.hwnd == h);
            // The edit and the list of a ComboBox ask through it.
            let ctrl = of(lparam as HWND).or_else(|| of(GetParent(lparam as HWND)));
            let fg = ctrl.and_then(|c| c.fg);
            // A read-only Edit keeps its grey over a `BackColor`.
            let edit = ctrl.is_some_and(|c| c.kind == ControlKind::Edit);
            if let Some(fg) = fg {
                SetTextColor(dc, fg);
            }
            if let Some(c) = ctrl.filter(|c| c.kind != ControlKind::GroupBox) {
                if let Some((color, brush)) = c.brush {
                    SetBkColor(dc, color);
                    return brush as isize;
                }
                match c.back {
                    Some(Back::Trans) if !edit => {
                        SetBkMode(dc, 1); // TRANSPARENT
                        return GetStockObject(5) as isize; // NULL_BRUSH
                    }
                    Some(Back::Default) if msg == WM_CTLCOLORSTATIC => {
                        SetBkColor(dc, GetSysColor(COLOR_BTNFACE));
                        return GetSysColorBrush(COLOR_BTNFACE) as isize;
                    }
                    _ => {}
                }
            }
            if msg == WM_CTLCOLORSTATIC || msg == WM_CTLCOLORBTN {
                let (color, brush) = st
                    .bg
                    .filter(|_| !edit)
                    .unwrap_or_else(|| (GetSysColor(COLOR_BTNFACE), GetSysColorBrush(COLOR_BTNFACE)));
                SetBkColor(dc, color);
                return brush as isize;
            }
            if fg.is_some() {
                SetBkColor(dc, GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as isize;
            }
            DefDlgProcW(hwnd, msg, wparam, lparam)
        }
        WM_DRAWITEM => {
            let item = &*(lparam as *const DrawItem);
            let tab = st.ctrls.iter().find(|c| c.hwnd == item.hwnd && c.kind == ControlKind::Tab);
            if let (Some(c), Some((_, brush))) = (tab, tab.and_then(|c| c.brush).or(st.bg)) {
                let mut rc = item.rc;
                FillRect(item.dc, &rc, brush);
                SetBkMode(item.dc, 1); // TRANSPARENT
                SetTextColor(item.dc, c.fg.unwrap_or(0));
                let text = wide(&tab_text(c.hwnd, item.id as i32 as isize));
                DrawTextW(item.dc, text.as_ptr(), -1, &mut rc, 0x1 | 0x4 | 0x20); // CENTER | VCENTER | SINGLELINE
            }
            1
        }
        WM_ERASEBKGND => {
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let brush = st.bg.map(|b| b.1).unwrap_or_else(|| GetSysColorBrush(COLOR_BTNFACE));
            FillRect(wparam as HDC, &rc, brush);
            1
        }
        WM_SIZE_ => {
            for c in st.ctrls.iter().filter(|c| c.kind == ControlKind::StatusBar) {
                SendMessageW(c.hwnd, WM_SIZE_, 0, 0);
            }
            let min_max = match wparam {
                1 => -1, // SIZE_MINIMIZED
                2 => 1,  // SIZE_MAXIMIZED
                _ => 0,
            };
            let (w, h) = ((lparam & 0xFFFF) as i32, ((lparam >> 16) & 0xFFFF) as i32);
            st.emit("", "size", min_max, w, h);
            0
        }
        WM_GETMINMAXINFO => {
            let frame: [i32; 2] = st.frame_extra().into();
            // MINMAXINFO: `ptMinTrackSize` from byte 24, then `ptMaxTrackSize`.
            for (i, limit) in st.track.iter().flatten().enumerate() {
                if let Some(limit) = limit.filter(|l| *l != CENTER) {
                    *(lparam as *mut i32).add(6 + i) = limit + frame[i % 2];
                }
            }
            0
        }
        WM_DROPFILES => {
            let (files, at) = ark_win::dropped_files(wparam as _);
            // The smallest one there: a `GroupBox` covers those inside it.
            let area = |c: &&NativeCtrl| {
                let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                GetWindowRect(c.hwnd, &mut rc);
                let mut corner = POINT { x: rc.left, y: rc.top };
                ScreenToClient(hwnd, &mut corner);
                let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
                let inside = (corner.x..corner.x + w).contains(&at.x) && (corner.y..corner.y + h).contains(&at.y);
                (inside && IsWindowVisible(c.hwnd) != 0).then_some(w * h)
            };
            let on = st.ctrls.iter().filter_map(|c| Some((area(&c)?, c))).min_by_key(|(a, _)| *a);
            let id = on.map(|(_, c)| c.id.clone()).unwrap_or_default();
            lock(&DROPPED).push_back(files);
            // The place it tells is where the mouse is by then.
            let mut at = POINT { x: 0, y: 0 };
            GetCursorPos(&mut at);
            ScreenToClient(hwnd, &mut at);
            st.emit_at(&id, "dropfiles", 0, at.x, at.y);
            0
        }
        WM_CONTEXTMENU => {
            let mut pt = POINT { x: (lparam & 0xFFFF) as i16 as i32, y: ((lparam >> 16) & 0xFFFF) as i16 as i32 };
            ScreenToClient(hwnd, &mut pt);
            let by_key = lparam as i32 == -1;
            let from = wparam as HWND;
            if !by_key && pt.y < 0 {
                return DefDlgProcW(hwnd, msg, wparam, lparam); // the title bar has its own
            }
            let (id, item, at) = match st.ctrls.iter().find(|c| c.hwnd == from) {
                Some(c) => {
                    let (item, at) = context_item(hwnd, c, by_key);
                    (c.id.clone(), item, at)
                }
                None => (String::new(), 0, None),
            };
            // A click is where the mouse is now, not where the message says.
            GetCursorPos(&mut pt);
            ScreenToClient(hwnd, &mut pt);
            let pt = at.unwrap_or(pt);
            st.emit_at(&id, if by_key { "contextkey" } else { "contextmenu" }, item, pt.x, pt.y);
            0
        }
        menu::WM_SHOW_MENU => menu::on_show_menu(hwnd, wparam, lparam),
        WM_CLOSE_ => {
            if st.confirm_close {
                st.emit("", "closequery", 0, 0, 0);
            } else {
                // AHK only hides it: `Show` brings it back.
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        WM_DESTROY_ => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let st = Box::from_raw(st as *mut Native);
            for (_, font) in &st.fonts {
                DeleteObject(*font);
            }
            for c in &st.ctrls {
                free_image(c.image);
            }
            for (_, brush) in st.ctrls.iter().filter_map(|c| c.brush).chain(st.bg) {
                DeleteObject(brush);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefDlgProcW(hwnd, msg, wparam, lparam),
    }
}

/// Of each thread of a native window: its number and a window that nobody else
/// knows, that runs functions there. Not the window of the `Gui()`: the script
/// may be watching its messages.
static RUNNERS: Mutex<Vec<(u32, isize)>> = Mutex::new(Vec::new());
const WM_RUN: u32 = 0x8000;

unsafe extern "system" fn runner_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_RUN && wparam != 0 {
        let run = &mut *(wparam as *mut &mut dyn FnMut());
        run();
        return 0;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn add_runner() {
    let none = std::ptr::null_mut();
    // `HWND_MESSAGE`: it is in no list of windows.
    let hwnd = CreateWindowExW(0, wide("Static").as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, -3isize as HWND, none, none, none);
    SetWindowLongPtrW(hwnd, -4, runner_proc as *const () as isize); // GWLP_WNDPROC
    lock(&RUNNERS).push((GetCurrentThreadId(), hwnd as isize));
}

unsafe fn remove_runner() {
    let me = GetCurrentThreadId();
    let mut runners = lock(&RUNNERS);
    let Some(at) = runners.iter().position(|r| r.0 == me) else { return };
    let (_, hwnd) = runners.remove(at);
    drop(runners);
    DestroyWindow(hwnd as HWND);
}

/// Runs `f` on the thread of the native window that `hwnd` is, or is in: a
/// script of AHK is on it, and activating or focusing from another differs.
pub fn on_its_thread<R>(hwnd: HWND, f: impl FnOnce() -> R) -> R {
    let mut f = Some(f);
    let mut result = None;
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let runner = lock(&RUNNERS).iter().find(|r| r.0 == thread).map(|r| r.1 as HWND);
        if let Some(runner) = runner.filter(|_| thread != GetCurrentThreadId()) {
            let mut run = || result = f.take().map(|f| f());
            let mut run: &mut dyn FnMut() = &mut run;
            SendMessageW(runner, WM_RUN, &mut run as *mut _ as usize, 0);
        }
    }
    match (result, f) {
        (Some(r), _) => r,
        (None, Some(f)) => f(),
        (None, None) => unreachable!("run without a result"),
    }
}

/// Have a native window attend what `commands` has for it, before going on.
pub fn attend(hwnd: HWND) {
    on_its_thread(hwnd, || unsafe { wnd_proc(hwnd, WM_WAKE, 0, 0) });
}

/// The files of each `dropfiles` event, in order.
static DROPPED: Mutex<std::collections::VecDeque<Vec<String>>> = Mutex::new(std::collections::VecDeque::new());

pub fn take_dropped() -> Vec<String> {
    lock(&DROPPED).pop_front().unwrap_or_default()
}

/// `(window, control, code, lParam)` of a notification asked for with
/// `OnNotify`; `Some`: what the script answered.
pub type NotifyHandler = fn(HWND, &str, i32, isize) -> Option<isize>;
static NOTIFY: std::sync::OnceLock<NotifyHandler> = std::sync::OnceLock::new();

pub fn set_notify_handler(run: NotifyHandler) {
    let _ = NOTIFY.set(run);
}

/// The dialog under the pages of a `Tab3`: what its controls report goes to
/// the window, and Windows paints it like the inside of the tab.
unsafe extern "system" fn tab_dialog_proc(dlg: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    const WM_CTLCOLORDLG: u32 = 0x0136;
    let gui = GetParent(dlg);
    let Some(st) = state(gui) else { return 0 };
    match msg {
        WM_COMMAND_ | WM_NOTIFY | WM_HSCROLL | WM_VSCROLL | WM_CONTEXTMENU => {
            let result = SendMessageW(gui, msg, wparam, lparam);
            SetWindowLongPtrW(dlg, 0, result); // DWLP_MSGRESULT
            1
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => SendMessageW(gui, msg, wparam, lparam),
        WM_CTLCOLORDLG => {
            let own = st.ctrls.iter().find(|c| c.dialog == dlg).and_then(|c| c.brush);
            own.or(st.bg).map_or(0, |b| b.1 as isize)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN if st.bg.is_some() || st.ctrls.iter().any(|c| c.hwnd == lparam as HWND && c.back.is_some()) => SendMessageW(gui, msg, wparam, lparam),
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            if let Some(fg) = st.ctrls.iter().find(|c| c.hwnd == lparam as HWND).and_then(|c| c.fg) {
                SetTextColor(wparam as HDC, fg);
            }
            0
        }
        _ => 0,
    }
}

/// Background of a `Gui()` without `BackColor`, as `0xRRGGBB`.
pub fn default_back_color() -> u32 {
    colorref(unsafe { GetSysColor(COLOR_BTNFACE) })
}

/// `COLORREF` (0x00BBGGRR) from ARK's 0x00RRGGBB.
fn colorref(rgb: u32) -> u32 {
    ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF)
}

fn has(options: &str, word: &str) -> bool {
    options.split_whitespace().any(|t| t.eq_ignore_ascii_case(word) || t.eq_ignore_ascii_case(&format!("+{word}")))
}

fn has_off(options: &str, word: &str) -> bool {
    options.split_whitespace().any(|t| t.eq_ignore_ascii_case(&format!("-{word}")))
}

/// `w…` / `h…` given in the options (`w80`, `hp`, `w+10`), not `Wrap`/`Hidden`.
fn explicit_h(options: &str) -> bool {
    options.split_whitespace().any(|t| {
        let t = t.trim_start_matches('+').to_ascii_lowercase();
        t.starts_with('h') && t[1..].starts_with(|ch: char| ch.is_ascii_digit() || "p-".contains(ch))
    })
}

fn explicit_w(options: &str) -> bool {
    options.split_whitespace().any(|t| {
        t.trim_start_matches('+').strip_prefix(['w', 'W']).is_some_and(|n| n.starts_with(|ch: char| ch.is_ascii_digit() || "pP-".contains(ch)))
    })
}

fn several_rows(options: &str) -> bool {
    options.split_whitespace().any(|t| t.strip_prefix(['r', 'R']).and_then(|n| n.parse::<f32>().ok()).is_some_and(|n| n > 1.5))
}

fn explicit_size(options: &str) -> bool {
    options.split_whitespace().any(|t| {
        let t = t.trim_start_matches('+').to_ascii_lowercase();
        let mut chars = t.chars();
        matches!(chars.next(), Some('w' | 'h'))
            && matches!(chars.next(), Some('0'..='9' | 'p' | '+' | '-'))
            && !t.starts_with("hwnd")
    })
}

fn number_opt(options: &str, prefix: &str) -> Option<i32> {
    options.split_whitespace().find_map(|t| {
        let lower = t.to_ascii_lowercase();
        lower.strip_prefix(prefix)?.parse().ok()
    })
}

/// `+0x…` / `-0x…` / `+E0x…` / `-E0x…` style bits from `Gui.Add` options.
fn style_bits(options: &str) -> (u32, u32, u32, u32) {
    let (mut add, mut remove, mut ex_add, mut ex_remove) = (0, 0, 0, 0);
    for token in options.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        let (minus, rest) = match lower.as_bytes().first() {
            Some(b'-') => (true, &lower[1..]),
            Some(b'+') => (false, &lower[1..]),
            _ => (false, lower.as_str()),
        };
        let (ext, hex) = match rest.strip_prefix('e') {
            Some(h) => (true, h),
            None => (false, rest),
        };
        // `0x10` or `16`.
        let bits = hex.strip_prefix("0x").map_or(hex.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
        let Some(bits) = bits else { continue };
        match (ext, minus) {
            (false, false) => add |= bits,
            (false, true) => remove |= bits,
            (true, false) => ex_add |= bits,
            (true, true) => ex_remove |= bits,
        }
    }
    (add, remove, ex_add, ex_remove)
}

unsafe fn window_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    let mut buf = vec![0u16; len.max(0) as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    // `SysLink` counts the final NUL as text.
    ark_win::from_utf16(&buf[..n.max(0) as usize]).trim_end_matches('\0').to_string()
}

unsafe fn set_window_text(hwnd: HWND, text: &str) {
    let w = wide(text); // as given, like AHK's `.Text :=`
    SetWindowTextW(hwnd, w.as_ptr());
}

impl Native {
    fn emit(&self, id: &str, event: &'static str, info: i32, w: i32, h: i32) {
        let _ = self.events.send(GuiEvent {
            control_id: id.to_string(),
            event,
            min_max: info,
            width: w,
            height: h,
            x: 0,
            y: 0,
            delta: 0,
            key: 0,
        });
    }

    fn emit_at(&self, id: &str, event: &'static str, info: i32, x: i32, y: i32) {
        // `contextmenu`: the interpreter reads the point from width/height.
        let _ = self.events.send(GuiEvent {
            control_id: id.to_string(),
            event,
            min_max: info,
            width: x,
            height: y,
            x,
            y,
            delta: 0,
            key: 0,
        });
    }

    fn ctrl(&self, id: &str) -> Option<&NativeCtrl> {
        self.ctrls.iter().find(|c| c.id == id)
    }

    /// Width and height the frame (border, caption, menu) adds to the client.
    unsafe fn frame_extra(&self) -> (i32, i32) {
        let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
        let mut rc = RECT { left: 0, top: 0, right: 100, bottom: 100 };
        AdjustWindowRectEx(&mut rc, style, (!self.menu.is_null()) as BOOL, ex);
        (rc.right - rc.left - 100, rc.bottom - rc.top - 100)
    }

    /// Is `page` the selected one of its tab control? `true` outside any tab.
    unsafe fn page_on(&self, page: &Option<(String, usize)>) -> bool {
        let Some((tab, n)) = page else { return true };
        self.ctrl(tab).is_none_or(|t| SendMessageW(t.hwnd, TCM_GETCURSEL, 0, 0) == *n as isize)
    }

    /// Is the tab control that holds `page` itself on view?
    fn tab_seen(&self, page: &Option<(String, usize)>) -> bool {
        page.as_ref().and_then(|(tab, _)| self.ctrl(tab)).is_none_or(|t| t.visible)
    }

    /// After a page change, or once the tab control moved, hid or was
    /// disabled: put its dialog in place and show only the current page.
    unsafe fn sync_tab(&self, tab: &str) {
        let Some(t) = self.ctrl(tab) else { return };
        let mut rc = RECT::default();
        GetWindowRect(t.hwnd, &mut rc);
        let mut pt = POINT { x: rc.left, y: rc.top };
        ScreenToClient(self.hwnd, &mut pt);
        let area = RECT { left: pt.x, top: pt.y, right: pt.x + rc.right - rc.left, bottom: pt.y + rc.bottom - rc.top };
        if !t.dialog.is_null() {
            let mut inside = area;
            SendMessageW(t.hwnd, TCM_ADJUSTRECT, 0, &mut inside as *mut RECT as isize);
            let (w, h) = (inside.right - inside.left, inside.bottom - inside.top);
            SetWindowPos(t.dialog, std::ptr::null_mut(), inside.left, inside.top, w, h, 0x0004 | 0x0010);
            ShowWindow(t.dialog, if t.visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        let focus = GetFocus();
        // Hide first: two pages must never show at once.
        for show in [false, true] {
            for c in self.ctrls.iter().filter(|c| c.page.as_ref().is_some_and(|p| p.0 == tab)) {
                let on = self.page_on(&c.page);
                if (on && t.visible && c.visible) == show {
                    ShowWindow(c.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
                    EnableWindow(c.hwnd, (on && t.enabled && c.enabled) as BOOL);
                    if !show && (c.hwnd == focus || IsChild(c.hwnd, focus) != 0) {
                        SetFocus(t.hwnd);
                    }
                }
            }
        }
        InvalidateRect(self.hwnd, &area, 1);
    }

    /// Ctrl+Tab / Ctrl+PgDn (and Shift, PgUp) turn the page of the tab control
    /// that has the focus or holds the control that has it, else of the first
    /// one, as in AHK.
    unsafe fn page_key(&mut self, focus: HWND, key: WPARAM) -> bool {
        let down = |vk: i32| GetKeyState(vk) < 0;
        let step: isize = match key {
            0x09 if down(0x11) => if down(0x10) { -1 } else { 1 },
            0x21 if down(0x11) => -1,
            0x22 if down(0x11) => 1,
            _ => return false,
        };
        let holder = self.ctrls.iter().find(|c| c.hwnd == focus || IsChild(c.hwnd, focus) != 0);
        let tab = holder.and_then(|c| {
            if c.kind == ControlKind::Tab {
                Some(c)
            } else {
                c.page.as_ref().and_then(|(tab, _)| self.ctrl(tab))
            }
        });
        let Some(t) = tab.or_else(|| self.ctrls.iter().find(|c| c.kind == ControlKind::Tab)) else { return false };
        let (id, hwnd) = (t.id.clone(), t.hwnd);
        let count = SendMessageW(hwnd, TCM_GETITEMCOUNT, 0, 0);
        if count > 1 {
            let now = SendMessageW(hwnd, TCM_GETCURSEL, 0, 0);
            SendMessageW(hwnd, TCM_SETCURSEL, (now + step).rem_euclid(count) as usize, 0);
            self.sync_tab(&id);
            // The focus goes to the first control of the page.
            let first = self.ctrls.iter().find(|c| {
                c.page.as_ref().is_some_and(|p| p.0 == id)
                    && IsWindowVisible(c.hwnd) != 0
                    && IsWindowEnabled(c.hwnd) != 0
                    && GetWindowLongPtrW(c.hwnd, GWL_STYLE) as u32 & WS_TABSTOP != 0
            });
            SetFocus(first.map_or(hwnd, |c| c.hwnd));
            self.emit(&id, "change", 0, 0, 0);
        }
        true
    }

    unsafe fn font(&mut self, key: LogFont) -> *mut c_void {
        if let Some((_, f)) = self.fonts.iter().find(|(k, _)| *k == key) {
            return *f;
        }
        let font = key.create();
        self.fonts.push((key, font));
        font
    }

    unsafe fn drain(&mut self) {
        while !self.destroy {
            let Ok(cmd) = self.commands.try_recv() else { break };
            self.command(cmd);
        }
    }

    unsafe fn command(&mut self, cmd: GuiCmd) {
        match cmd {
            GuiCmd::AddControl { control, .. } => self.add(control),
            GuiCmd::RemoveControl { id } => {
                if let Some(i) = self.ctrls.iter().position(|c| c.id == id) {
                    let c = self.ctrls.remove(i);
                    DestroyWindow(c.hwnd);
                    if !c.dialog.is_null() {
                        DestroyWindow(c.dialog);
                    }
                    free_image(c.image);
                    lock(&CONTROLS).retain(|(_, cid, h)| !(cid == &id && *h == c.hwnd as isize));
                }
            }
            GuiCmd::SetText { id, text } => self.set_text(&id, &text),
            GuiCmd::SetValue { id, value } => self.set_value(&id, value),
            GuiCmd::SetChecked { id, checked } => {
                if let Some(c) = self.ctrl(&id) {
                    self.check(c.hwnd, checked as usize);
                }
            }
            GuiCmd::SetControlState { id, checked: Some(checked), .. } => {
                if let Some(c) = self.ctrl(&id) {
                    self.check(c.hwnd, checked as usize);
                }
            }
            GuiCmd::SetItems { id, items } => self.set_items(&id, &items),
            GuiCmd::List { id, action, reply } => {
                let _ = reply.send(self.list(&id, action));
            }
            GuiCmd::Tree { id, action, reply } => {
                let _ = reply.send(self.tree(&id, action));
            }
            GuiCmd::SetTitle { title } => set_window_text(self.hwnd, &title),
            GuiCmd::SetMenuBar { model, reply } => {
                let _ = reply.send(self.set_menu(model));
            }
            GuiCmd::Focus { id } => {
                if let Some(c) = self.ctrl(&id) {
                    // Windows clicks a radio that gets the focus; not an event.
                    let hwnd = c.hwnd;
                    self.quiet = true;
                    self.focus_as_dialog(hwnd);
                    self.quiet = false;
                }
            }
            GuiCmd::MoveWindow { x, y, w, h } => self.move_window(x, y, w, h),
            GuiCmd::ShowWindow { x, y, w, h, center, no_activate, state } => {
                self.show(x, y, w, h, center, no_activate, state)
            }
            GuiCmd::UpdateControl { id, update } => self.update(&id, update),
            GuiCmd::SetFont { id, font, fg } => {
                let font = self.font(font);
                let Some(c) = self.ctrls.iter_mut().find(|c| c.id == id) else { return };
                c.fg = fg.map(colorref);
                plain_theme(c.kind, c.hwnd, c.fg);
                SendMessageW(c.hwnd, WM_SETFONT, font as usize, 1);
                InvalidateRect(c.hwnd, std::ptr::null(), 1);
            }
            GuiCmd::SetControlBack { id, back } => self.set_back(&id, back),
            GuiCmd::WatchCommand { id, code, notify } => {
                if let Some(c) = self.ctrls.iter_mut().find(|c| c.id == id) {
                    if notify { &mut c.notify_codes } else { &mut c.codes }.push(code);
                }
            }
            GuiCmd::SetMinSize { w, h } => self.track[0] = [Some(w), Some(h)],
            GuiCmd::Track { max, size } => {
                self.track[max as usize] = size;
                if self.placed {
                    self.settle_track();
                }
            }
            GuiCmd::SetSelection { id, start, end } => {
                if let Some(c) = self.ctrl(&id) {
                    SendMessageW(c.hwnd, EM_SETSEL, start.max(0) as usize, end as isize);
                }
            }
            GuiCmd::QuerySelection { id, reply } => {
                let mut info = crate::SelectionInfo::default();
                if let Some(c) = self.ctrl(&id) {
                    let (mut s, mut e) = (0u32, 0u32);
                    SendMessageW(c.hwnd, EM_GETSEL, &mut s as *mut u32 as usize, &mut e as *mut u32 as isize);
                    let text: Vec<char> = window_text(c.hwnd).chars().collect();
                    info.start = s as usize;
                    info.end = e as usize;
                    info.text = text.get(info.start.min(text.len())..info.end.min(text.len())).map(|t| t.iter().collect()).unwrap_or_default();
                }
                let _ = reply.send(info);
            }
            GuiCmd::QueryText { id, reply } => {
                let _ = reply.send(self.text_of(&id));
            }
            GuiCmd::QueryValue { id, reply } => {
                let _ = reply.send(self.value_of(&id));
            }
            GuiCmd::QueryFocus { reply } => {
                let focus = GetFocus();
                let id = self
                    .ctrls
                    .iter()
                    .find(|c| c.hwnd == focus || IsChild(c.hwnd, focus) != 0)
                    .map(|c| c.id.clone());
                let _ = reply.send(id);
            }
            GuiCmd::QueryStamp { id, reply } => {
                let _ = reply.send(self.stamp_of(&id));
            }
            GuiCmd::SetStamp { id, stamp, format } => self.set_stamp(&id, stamp, format),
            GuiCmd::SetParts { id, parts } => self.set_parts(&id, &parts),
            GuiCmd::SetTheme(theme) => {
                if let Some((_, old)) = self.bg.take() {
                    DeleteObject(old);
                }
                let color = colorref(theme.bg);
                self.bg = Some((color, CreateSolidBrush(color)));
                for t in self.ctrls.iter().filter(|c| c.kind == ControlKind::Tab) {
                    tab_over_color(t.hwnd);
                }
                InvalidateRect(self.hwnd, std::ptr::null(), 1);
            }
            GuiCmd::SetConfirmClose(on) => self.confirm_close = on,
            GuiCmd::Close => self.destroy = true,
            // Skins, panels and sidebars are `.arkui` (GDI+) only. Commands
            // with a reply channel drop it: the caller sees "disconnected" at
            // once instead of waiting.
            _ => {}
        }
    }

    unsafe fn add(&mut self, c: Control) {
        use ControlKind as K;
        let o = c.options.as_str();
        let mut ex = 0u32;
        let mut style = WS_CHILD;
        let on = self.page_on(&c.native.page);
        if c.visible && on && self.tab_seen(&c.native.page) {
            style |= WS_VISIBLE;
        }
        if !c.enabled || !on {
            style |= WS_DISABLED;
        }
        let tab = WS_TABSTOP;
        let mut height = c.h;
        let class = match c.kind {
            K::Label => {
                if has(o, "center") {
                    style |= SS_CENTER;
                } else if has(o, "right") {
                    style |= SS_RIGHT;
                } else if has_off(o, "wrap") {
                    style |= SS_LEFTNOWORDWRAP;
                }
                "Static"
            }
            K::Picture => {
                "Static"
            }
            K::Button => {
                style |= tab;
                if has(o, "default") {
                    style |= BS_DEFPUSHBUTTON;
                }
                if wraps(&c.text, o) {
                    style |= BS_MULTILINE;
                }
                "Button"
            }
            K::CheckBox => {
                style |= tab | if has(o, "check3") { BS_AUTO3STATE } else { BS_AUTOCHECKBOX };
                if has(o, "wrap") || wraps(&c.text, o) {
                    style |= BS_MULTILINE;
                }
                "Button"
            }
            K::RadioButton => {
                style |= BS_AUTORADIOBUTTON;
                // A radio after a non-radio (or with `Group`) starts a group.
                if self.last_kind != Some(K::RadioButton) || has(o, "group") {
                    style |= WS_GROUP | tab;
                }
                if wraps(&c.text, o) {
                    style |= BS_MULTILINE;
                }
                "Button"
            }
            K::GroupBox => {
                style |= BS_GROUPBOX;
                "Button"
            }
            K::Edit => {
                ex |= WS_EX_CLIENTEDGE;
                style |= tab;
                // AHK: `r2`+, a newline in the text, or (without `r`) a height
                // over 1.5 lines once the 8 px of dead space are taken off.
                let tall = c.rows == 0 && {
                    let family = c.style.font_family.as_deref().unwrap_or("MS Shell Dlg");
                    let px = c.style.font_size.unwrap_or(11);
                    let tm = gdi_measure_text(family, px, c.style.font_bold.unwrap_or(false), false, "H", None).tm_height;
                    2 * (c.h - 8 - if has(o, "hscroll") { GetSystemMetrics(3) } else { 0 }) > 3 * tm
                };
                let multi = has(o, "multi") || style_bits(o).0 & ES_MULTILINE != 0 || c.rows > 1 || tall || c.text.contains('\n');
                if multi && !has_off(o, "multi") {
                    style |= ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL;
                    if !has_off(o, "vscroll") {
                        style |= WS_VSCROLL;
                    }
                    if has_off(o, "wrap") {
                        style |= ES_AUTOHSCROLL; // the bar only with `+HScroll` (AHK)
                    }
                    if has(o, "hscroll") {
                        style |= WS_HSCROLL;
                    }
                    if has_off(o, "wantreturn") {
                        style &= !ES_WANTRETURN;
                    }
                } else {
                    // `Limit`: to what fits.
                    if !has(o, "limit") && number_opt(o, "limit").is_none_or(|n| n >= 0) {
                        style |= ES_AUTOHSCROLL;
                    }
                    if has(o, "hscroll") {
                        style |= WS_HSCROLL;
                    }
                }
                if c.password.is_some() || o.to_ascii_lowercase().split_whitespace().any(|t| t.starts_with("password")) {
                    style |= ES_PASSWORD;
                }
                if has(o, "number") {
                    style |= ES_NUMBER;
                }
                if c.read_only {
                    style |= ES_READONLY;
                }
                if has(o, "center") {
                    style |= ES_CENTER;
                } else if has(o, "right") {
                    style |= ES_RIGHT;
                }
                match c.text_case {
                    1 => style |= ES_UPPERCASE,
                    -1 => style |= ES_LOWERCASE,
                    _ => {}
                }
                if has(o, "uppercase") {
                    style |= ES_UPPERCASE;
                }
                if has(o, "lowercase") {
                    style |= ES_LOWERCASE;
                }
                "Edit"
            }
            K::DropDownList | K::ComboBox => {
                style |= tab | WS_VSCROLL;
                style |= match c.kind {
                    K::DropDownList => CBS_DROPDOWNLIST,
                    _ if has(o, "simple") => CBS_SIMPLE | CBS_AUTOHSCROLL,
                    // `Limit`: no more text than what is seen.
                    _ if has(o, "limit") => CBS_DROPDOWN,
                    _ => CBS_DROPDOWN | CBS_AUTOHSCROLL,
                };
                if has(o, "uppercase") {
                    style |= CBS_UPPERCASE;
                }
                if has(o, "lowercase") {
                    style |= CBS_LOWERCASE;
                }
                if has(o, "sort") || has(o, "sortdesc") {
                    style |= CBS_SORT;
                }
                if explicit_h(o) || c.rows > 0 {
                    style |= CBS_NOINTEGRALHEIGHT;
                }
                // The height given is the closed part; Windows wants the list too.
                if style & 0x3 != CBS_SIMPLE {
                    height += 300;
                }
                "ComboBox"
            }
            K::ListBox => {
                ex |= WS_EX_CLIENTEDGE;
                style |= tab | WS_VSCROLL | LBS_NOTIFY | LBS_USETABSTOPS;
                if has(o, "multi") {
                    style |= LBS_EXTENDEDSEL;
                }
                if has(o, "sort") || has(o, "sortdesc") {
                    style |= LBS_SORT;
                }
                if c.read_only {
                    style |= LBS_NOSEL;
                }
                if number_opt(o, "hscroll").is_some() || has(o, "hscroll") {
                    style |= WS_HSCROLL;
                }
                if has_off(o, "vscroll") {
                    style &= !WS_VSCROLL;
                }
                "ListBox"
            }
            K::ListView => {
                ex |= WS_EX_CLIENTEDGE;
                style |= tab | LVS_REPORT | LVS_SHOWSELALWAYS;
                "SysListView32"
            }
            K::TreeView => {
                ex |= WS_EX_CLIENTEDGE;
                style |= tab | TVS_SHOWSELALWAYS;
                if has_off(o, "hscroll") {
                    style |= 0x8000; // TVS_NOHSCROLL
                }
                if !has_off(o, "buttons") {
                    style |= TVS_HASBUTTONS;
                }
                if !has_off(o, "lines") {
                    style |= TVS_HASLINES | TVS_LINESATROOT;
                }
                "SysTreeView32"
            }
            K::UpDown => {
                style |= UDS_SETBUDDYINT | UDS_AUTOBUDDY | UDS_ARROWKEYS;
                style |= if has(o, "left") { UDS_ALIGNLEFT } else { UDS_ALIGNRIGHT };
                if has(o, "horz") {
                    style = style & !UDS_AUTOBUDDY | UDS_HORZ;
                }
                if has(o, "wrap") {
                    style |= UDS_WRAP;
                }
                "msctls_updown32"
            }
            K::Slider => {
                style |= tab;
                // Only the two ends, unless `TickIntervalN` (AHK).
                if has(o, "noticks") {
                    style |= TBS_NOTICKS;
                } else if o.to_ascii_lowercase().contains("tickinterval") {
                    style |= TBS_AUTOTICKS;
                }
                for (word, bits) in [("vertical", TBS_VERT), ("center", TBS_BOTH), ("left", TBS_LEFT), ("tooltip", TBS_TOOLTIPS)] {
                    if has(o, word) {
                        style |= bits;
                    }
                }
                if o.split_whitespace().any(|w| w.trim_start_matches('+').to_ascii_lowercase().starts_with("thick")) {
                    style |= TBS_FIXEDLENGTH;
                }
                "msctls_trackbar32"
            }
            K::Progress => {
                if has(o, "smooth") {
                    style |= PBS_SMOOTH;
                }
                if has(o, "vertical") {
                    style |= PBS_VERTICAL;
                }
                "msctls_progress32"
            }
            K::Tab => {
                style |= tab | WS_CLIPSIBLINGS;
                if !has_off(o, "wrap") {
                    style |= TCS_MULTILINE;
                }
                if has(o, "bottom") {
                    style |= TCS_BOTTOM;
                } else if has(o, "left") {
                    style |= TCS_VERTICAL | TCS_MULTILINE;
                } else if has(o, "right") {
                    style |= TCS_VERTICAL | TCS_MULTILINE | TCS_BOTTOM;
                }
                if has(o, "buttons") {
                    style |= TCS_BUTTONS;
                }
                "SysTabControl32"
            }
            K::Link => {
                style |= tab;
                "SysLink"
            }
            K::Hotkey => {
                ex |= WS_EX_CLIENTEDGE;
                style |= tab;
                "msctls_hotkey32"
            }
            K::StatusBar => {
                style |= 0x800; // SBARS_TOOLTIPS
                "msctls_statusbar32"
            }
            K::DateTime => {
                style |= tab | match c.date_format.to_ascii_lowercase().as_str() {
                    "shortdate" => 0,
                    "longdate" => 0x4,
                    "time" => 0x9,
                    _ => 0xC, // DTS_SHORTDATECENTURYFORMAT
                };
                if has(o, "right") {
                    style |= 0x20;
                }
                if has(o, "choosenone") {
                    style |= 0x2; // DTS_SHOWNONE
                }
                "SysDateTimePick32"
            }
            K::MonthCal => {
                style |= tab;
                if has(o, "multi") {
                    style |= 0x2; // MCS_MULTISELECT
                }
                "SysMonthCal32"
            }
            K::Custom => {
                style |= tab;
                custom_class(o).unwrap_or_default()
            }
            K::ActiveX => {
                ark_win::com::start_active_x();
                style |= WS_CLIPSIBLINGS;
                "AtlAxWin"
            }
            // ARK-only kinds (Toggle, Sidebar, HtmlView…) never reach a native
            // window: the interpreter refuses them.
            _ => return,
        };
        if !c.tab_stop {
            style &= !WS_TABSTOP;
        }
        if has(o, "border") {
            style |= WS_BORDER;
        }
        // The control after the last radio of a group closes that group.
        if has(o, "group") {
            style |= WS_GROUP;
        }
        if self.last_kind == Some(K::RadioButton) && c.kind != K::RadioButton {
            style |= WS_GROUP;
        }
        style = crate::native_opt::sides(c.kind, o, style);
        let (add, remove, ex_add, ex_remove) = style_bits(o);
        style = (style | add) & !remove;
        ex = (ex | ex_add) & !ex_remove;
        let cid = self.next_cid;
        self.next_cid = self.next_cid.wrapping_add(1).max(3);
        let text = match c.kind {
            // Only an Edit gets `n as `r`n; the others keep the text as given.
            K::Edit => wide(&c.text.replace("\r\n", "\n").replace('\n', "\r\n")),
            K::Label | K::Button | K::CheckBox | K::RadioButton | K::GroupBox | K::Link | K::Custom | K::ActiveX => wide(&c.text),
            K::Picture => wide(&c.path), // AHK keeps the file name as its text
            _ => wide(""),
        };
        let class_w = wide(class);
        // On a `Tab3` page the parent is the dialog; the place given is
        // always the window's.
        let parent = c
            .native
            .page
            .as_ref()
            .and_then(|(tab, _)| self.ctrl(tab))
            .map(|t| t.dialog)
            .filter(|d| !d.is_null())
            .unwrap_or(self.hwnd);
        let mut at = POINT { x: c.x, y: c.y };
        MapWindowPoints(self.hwnd, parent, &mut at, 1);
        let hwnd = CreateWindowExW(
            ex,
            class_w.as_ptr(),
            text.as_ptr(),
            style,
            at.x,
            at.y,
            c.w,
            height,
            parent,
            cid as usize as *mut c_void,
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        let font = self.font(c.native.font.clone().unwrap_or_else(|| LogFont {
            family: c.style.font_family.clone().unwrap_or_else(|| "MS Shell Dlg".to_string()),
            px: c.style.font_size.unwrap_or(11),
            weight: if c.style.font_bold.unwrap_or(false) { 700 } else { 400 },
            italic: false,
            underline: false,
            strike: false,
            quality: 0,
        }));
        SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
        if c.kind == K::ListBox {
            // Its whole-row height was fitted to the system font at creation:
            // size it again for the real one (AHK does the same).
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, c.w, height, 0x0002 | 0x0004 | 0x0010);
        }
        let fg = c.style.fg.map(colorref);
        plain_theme(c.kind, hwnd, fg);
        if has_off(o, "theme") {
            no_theme(hwnd);
            if c.kind == K::StatusBar {
                SendMessageW(hwnd, WM_SIZE, 0, 0); // Its height changes with it.
            }
            if c.kind == K::Progress && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & PBS_SMOOTH == 0 && fg.is_none() {
                // The border that Windows gives it then: AHK takes it away.
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & !0x2_0000);
            }
        }
        let dialog = if c.kind == K::Tab && c.native.tab_dialog { tab_dialog(self.hwnd) } else { std::ptr::null_mut() };
        lock(&CONTROLS).push((self.hwnd as isize, c.id.clone(), hwnd as isize));
        self.ctrls.push(NativeCtrl {
            id: c.id.clone(),
            kind: c.kind,
            hwnd,
            fg,
            back: None,
            brush: None,
            image: (std::ptr::null_mut(), false),
            page: c.native.page.clone(),
            dialog,
            visible: c.visible,
            enabled: c.enabled,
            codes: Vec::new(),
            notify_codes: Vec::new(),
        });
        if let Some(back) = c.native.back {
            self.set_back(&c.id, back);
        }
        self.last_kind = Some(c.kind);
        if c.kind == K::Button && style & BS_DEFPUSHBUTTON != 0 {
            self.default_button = cid;
        }
        self.quiet = true;
        let range = o.split_whitespace().filter_map(crate::native_opt::range).last().unwrap_or((0, 100));
        match c.kind {
            K::CheckBox | K::RadioButton if c.checked => {
                SendMessageW(hwnd, BM_SETCHECK, if c.value == -1 { 2 } else { 1 }, 0);
            }
            K::ListBox | K::DropDownList | K::ComboBox => {
                self.set_items(&c.id, &c.items);
                if c.value > 0 {
                    self.set_value(&c.id, c.value);
                }
                if c.kind == K::ListBox {
                    let wide = number_opt(o, "hscroll").or(has(o, "hscroll").then_some(c.w * 3));
                    if let Some(wide) = wide {
                        SendMessageW(hwnd, 0x0194, wide.max(0) as usize, 0); // LB_SETHORIZONTALEXTENT
                    }
                }
                if c.kind == K::ComboBox && !c.text.is_empty() {
                    set_window_text(hwnd, &c.text);
                }
                if let Some(r) = (c.rows > 0).then_some(c.rows) {
                    SendMessageW(hwnd, CB_SETMINVISIBLE, r as usize, 0);
                }
            }
            K::ListView => {
                native_list::list_style(hwnd, o, true);
                for title in &c.columns {
                    let _ = native_list::insert_col(hwnd, None, "0", title);
                }
                // With all of them there: only the last one fills the control.
                for col in 1..=c.columns.len() {
                    let _ = native_list::modify_col(hwnd, col, "AutoHdr", None);
                }
            }
            K::TreeView => native_list::tree_style(hwnd, o),
            K::UpDown => {
                SendMessageW(hwnd, UDM_SETRANGE32, range.0 as usize, range.1 as isize);
                SendMessageW(hwnd, UDM_SETPOS32, 0, c.text.trim().parse().unwrap_or(0));
            }
            K::Slider => {
                SendMessageW(hwnd, TBM_SETRANGEMIN, 0, range.0 as isize);
                SendMessageW(hwnd, TBM_SETRANGEMAX, 1, range.1 as isize);
                for word in o.split_whitespace() {
                    let on = !word.starts_with('-');
                    crate::native_opt::slider(hwnd, &word.trim_start_matches(['+', '-']).to_ascii_lowercase(), on);
                }
                if let Ok(v) = c.text.trim().parse() {
                    SendMessageW(hwnd, TBM_SETPOS, 1, crate::native_opt::slider_value(hwnd, v) as isize);
                }
            }
            K::Progress => {
                SendMessageW(hwnd, PBM_SETRANGE32, range.0 as usize, range.1 as isize);
                if let Ok(v) = c.text.trim().parse::<i32>() {
                    SendMessageW(hwnd, PBM_SETPOS, v as usize, 0);
                }
            }
            K::Tab => {
                self.set_items(&c.id, &c.tabs);
                SendMessageW(hwnd, TCM_SETCURSEL, c.active, 0);
                SetWindowSubclass(hwnd, tab_proc, 1, 0);
                // The visual styles only draw tabs on top and in their own
                // colour; AHK also drops them for `Tab` and `Tab2`.
                if self.bg.is_some() || matches!(c.native.back, Some(Back::Color(_))) {
                    tab_over_color(hwnd);
                } else if style & TCS_VERTICAL != 0 || !c.native.tab_dialog {
                    no_theme(hwnd);
                }
                if style & (TCS_BOTTOM | TCS_VERTICAL) == TCS_BOTTOM {
                    // TCS_HOTTRACK, that the theme had added.
                    SetWindowLongPtrW(hwnd, GWL_STYLE, GetWindowLongPtrW(hwnd, GWL_STYLE) & !0x40);
                }
                self.sync_tab(&c.id);
            }
            K::Hotkey => {
                // `LimitN`: the combinations refused become Ctrl+Alt.
                if let Some(rules) = number_opt(o, "limit") {
                    SendMessageW(hwnd, HKM_SETRULES, rules as usize, 0x2 | 0x4);
                }
                SendMessageW(hwnd, HKM_SETHOTKEY, c.text.parse().unwrap_or(0), 0);
            }
            K::ActiveX => {
                if let Some(object) = ark_win::com::active_x_object(hwnd as usize) {
                    ACTIVE_X.with_borrow_mut(|all| all.push((hwnd as isize, object)));
                    if let Some(stream) = ark_win::com::hand_over(object) {
                        lock(&HANDED).push((hwnd as isize, stream));
                    }
                }
            }
            K::StatusBar => self.set_parts(&c.id, &c.items),
            K::DateTime => {
                if !matches!(c.date_format.to_ascii_lowercase().as_str(), "" | "shortdate" | "longdate" | "time") {
                    let f = wide(&c.date_format);
                    SendMessageW(hwnd, DTM_SETFORMATW, 0, f.as_ptr() as isize);
                }
            }
            K::Picture => {
                self.set_picture(&c.id, &c.native.image, false);
                // An icon had given it its own size.
                SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, c.w, c.h, 0x2 | 0x4 | 0x10);
            }
            K::MonthCal => {
                SendMessageW(hwnd, 0x1004, 366, 0); // MCM_SETMAXSELCOUNT
            }
            K::Edit => {
                SendMessageW(hwnd, EM_LIMITTEXT, number_opt(o, "limit").unwrap_or(0).max(0) as usize, 0);
            }
            _ => {}
        }
        self.fit_new(&c, hwnd);
        self.quiet = false;
    }

    /// Lists, trees and calendars given no size take it from the control
    /// itself, as in AHK: it depends on the theme, not only on the font.
    unsafe fn fit_new(&self, c: &Control, hwnd: HWND) {
        const LVM_APPROXIMATEVIEWRECT: u32 = 0x1040;
        const TVM_GETITEMHEIGHT: u32 = 0x111C;
        const MCM_GETMINREQRECT: u32 = 0x1009;
        let rows = c.options.split_whitespace().find_map(|t| t.strip_prefix(['r', 'R'])?.parse::<f32>().ok().filter(|r| *r > 0.0));
        if explicit_h(&c.options) && rows.is_none() {
            return;
        }
        let rows = rows.unwrap_or(5.0) as i32;
        let view = crate::native_list::list_view(&c.options).is_some_and(|v| v != "report");
        let (w, h) = match c.kind {
            ControlKind::ListView if view => return,
            ControlKind::ListView => {
                let size = SendMessageW(hwnd, LVM_APPROXIMATEVIEWRECT, (rows - 1).max(0) as usize, -1);
                (c.w, ((size >> 16) & 0xFFFF) as i32 + 4)
            }
            ControlKind::TreeView => (c.w, SendMessageW(hwnd, TVM_GETITEMHEIGHT, 0, 0) as i32 * rows + 4),
            ControlKind::MonthCal => {
                let mut rc = RECT::default();
                SendMessageW(hwnd, MCM_GETMINREQRECT, 0, &mut rc as *mut RECT as isize);
                // `r2`: what the geometry gave has only the size of a month wrong.
                let months = number_opt(&c.options, "r").unwrap_or(1).max(1);
                (if explicit_w(&c.options) { c.w } else { rc.right }, c.h + (rc.bottom - 160) * months)
            }
            _ => return,
        };
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, w, h, 0x0002 | 0x0004 | 0x0010);
    }

    unsafe fn set_text(&mut self, id: &str, text: &str) {
        let Some(c) = self.ctrl(id) else { return };
        let (hwnd, kind) = (c.hwnd, c.kind);
        self.quiet = true;
        match kind {
            ControlKind::DropDownList => {
                let w = wide(text);
                SendMessageW(hwnd, CB_SELECTSTRING, usize::MAX, w.as_ptr() as isize);
            }
            ControlKind::ListBox => {
                let w = wide(text);
                SendMessageW(hwnd, LB_SELECTSTRING, usize::MAX, w.as_ptr() as isize);
            }
            ControlKind::StatusBar => {
                let w = wide(text);
                SendMessageW(hwnd, SB_SETTEXTW, 0, w.as_ptr() as isize);
            }
            ControlKind::UpDown | ControlKind::Slider | ControlKind::Progress => {
                self.quiet = false;
                return self.set_value(id, text.trim().parse().unwrap_or(0));
            }
            ControlKind::Picture => self.set_picture(id, text, true),
            ControlKind::Hotkey => {
                SendMessageW(hwnd, HKM_SETHOTKEY, text.parse().unwrap_or(0), 0);
            }
            _ => set_window_text(hwnd, text),
        }
        self.quiet = false;
    }

    /// `.ico` and `.bmp` through `LoadImage`; PNG, JPG, GIF… through GDI+.
    /// `spec`: `handle kind own w h`, already loaded; empty: none.
    unsafe fn set_picture(&mut self, id: &str, spec: &str, resize: bool) {
        let Some(c) = self.ctrls.iter_mut().find(|c| c.id == id) else { return };
        let mut parts = spec.split(' ').map(|p| p.parse::<isize>().unwrap_or(0));
        let mut next = || parts.next().unwrap_or(0);
        let (image, kind, own, w, h) = (next(), next(), next() != 0, next() as i32, next() as i32);
        let icon = kind != 0;
        let style = GetWindowLongPtrW(c.hwnd, GWL_STYLE) as u32;
        let shape = if image == 0 { 0 } else if icon { SS_ICON } else { SS_BITMAP };
        if image != 0 || resize {
            // 0x1F: SS_TYPEMASK
            let shape = if image == 0 { style & 0x1F } else { shape };
            SetWindowLongPtrW(c.hwnd, GWL_STYLE, (style & !0x1F | shape) as isize);
        }
        SendMessageW(c.hwnd, STM_SETIMAGE, icon as usize, image);
        if image == 0 {
            SendMessageW(c.hwnd, STM_SETIMAGE, 1 - icon as usize, 0);
        }
        if resize {
            let edge = if style & WS_BORDER != 0 { 2 } else { 0 };
            // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
            SetWindowPos(c.hwnd, std::ptr::null_mut(), 0, 0, w + edge, h + edge, 0x2 | 0x4 | 0x10);
            InvalidateRect(c.hwnd, std::ptr::null(), 1);
        }
        free_image(c.image);
        c.image = (if own { image as *mut c_void } else { std::ptr::null_mut() }, icon);
    }

    /// Set the mark of a check box or radio; a radio clears the rest of its
    /// group, which Windows only does for a click.
    unsafe fn check(&self, hwnd: HWND, mark: usize) {
        SendMessageW(hwnd, BM_SETCHECK, mark, 0);
        let is_radio = |h: HWND| self.ctrls.iter().any(|c| c.hwnd == h && c.kind == ControlKind::RadioButton);
        if mark != 1 || !is_radio(hwnd) {
            return;
        }
        let parent = GetParent(hwnd);
        let mut other = GetNextDlgGroupItem(parent, hwnd, 0);
        // Bounded: Windows may cycle without coming back to `hwnd`.
        for _ in 0..self.ctrls.len() {
            if other.is_null() || other == hwnd {
                break;
            }
            if is_radio(other) {
                SendMessageW(other, BM_SETCHECK, 0, 0);
            }
            other = GetNextDlgGroupItem(parent, other, 0);
        }
    }

    unsafe fn set_value(&mut self, id: &str, value: i32) {
        let Some(c) = self.ctrl(id) else { return };
        let (hwnd, kind) = (c.hwnd, c.kind);
        self.quiet = true;
        match kind {
            ControlKind::CheckBox | ControlKind::RadioButton => {
                self.check(hwnd, if value == -1 { 2 } else { value.clamp(0, 2) as usize });
            }
            ControlKind::DropDownList | ControlKind::ComboBox => {
                SendMessageW(hwnd, CB_SETCURSEL, (value - 1) as isize as usize, 0);
            }
            ControlKind::ListBox => {
                if GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & LBS_EXTENDEDSEL != 0 {
                    SendMessageW(hwnd, LB_SETSEL, (value > 0) as usize, (value - 1) as isize);
                } else {
                    SendMessageW(hwnd, LB_SETCURSEL, (value - 1) as isize as usize, 0);
                }
            }
            ControlKind::Tab => {
                SendMessageW(hwnd, TCM_SETCURSEL, (value - 1) as isize as usize, 0);
                self.sync_tab(id);
            }
            ControlKind::UpDown => {
                SendMessageW(hwnd, UDM_SETPOS32, 0, value as isize);
            }
            ControlKind::Slider => {
                SendMessageW(hwnd, TBM_SETPOS, 1, crate::native_opt::slider_value(hwnd, value) as isize);
            }
            ControlKind::Progress => {
                SendMessageW(hwnd, PBM_SETPOS, value as usize, 0);
            }
            ControlKind::ListView => {
                let _ = native_list::modify_row(hwnd, 0, "-Select", &[]);
                if value > 0 {
                    let _ = native_list::modify_row(hwnd, value as usize, "Select Focus", &[]);
                }
            }
            _ => set_window_text(hwnd, &value.to_string()),
        }
        self.quiet = false;
    }

    unsafe fn set_items(&mut self, id: &str, items: &[String]) {
        let Some(c) = self.ctrl(id) else { return };
        let hwnd = c.hwnd;
        match c.kind {
            ControlKind::DropDownList | ControlKind::ComboBox => {
                SendMessageW(hwnd, CB_RESETCONTENT, 0, 0);
                for item in items {
                    let w = wide(item);
                    SendMessageW(hwnd, CB_ADDSTRING, 0, w.as_ptr() as isize);
                }
            }
            ControlKind::ListBox => {
                SendMessageW(hwnd, LB_RESETCONTENT, 0, 0);
                for item in items {
                    let w = wide(item);
                    SendMessageW(hwnd, LB_ADDSTRING, 0, w.as_ptr() as isize);
                }
            }
            ControlKind::Tab => {
                SendMessageW(hwnd, TCM_DELETEALLITEMS, 0, 0);
                tab_append(hwnd, items);
            }
            ControlKind::StatusBar => self.set_parts(id, items),
            _ => {}
        }
    }

    /// `StatusBar` sections. ARK keeps only their texts, so the widths are
    /// equal shares of the bar.
    unsafe fn set_back(&mut self, id: &str, back: Back) {
        const LVM_SETBKCOLOR: u32 = 0x1001;
        const LVM_SETTEXTBKCOLOR: u32 = 0x1026;
        const TVM_SETBKCOLOR: u32 = 0x111D;
        const PBM_SETBKCOLOR: u32 = 0x2001;
        const CLR_DEFAULT: u32 = 0xFF00_0000;
        let Some(c) = self.ctrls.iter_mut().find(|c| c.id == id) else { return };
        c.back = Some(back);
        if let Some((_, old)) = c.brush.take() {
            DeleteObject(old);
        }
        if let Back::Color(rgb) = back {
            c.brush = Some((colorref(rgb), CreateSolidBrush(colorref(rgb))));
        }
        let color = c.brush.map(|b| b.0);
        let window = color.unwrap_or_else(|| GetSysColor(COLOR_WINDOW)) as isize;
        match c.kind {
            ControlKind::ListView => {
                SendMessageW(c.hwnd, LVM_SETBKCOLOR, 0, window);
                SendMessageW(c.hwnd, LVM_SETTEXTBKCOLOR, 0, window);
            }
            ControlKind::TreeView => {
                SendMessageW(c.hwnd, TVM_SETBKCOLOR, 0, window);
            }
            ControlKind::Progress => {
                if color.is_some() {
                    no_theme(c.hwnd); // the themed one has its own colours
                }
                SendMessageW(c.hwnd, PBM_SETBKCOLOR, 0, color.unwrap_or(CLR_DEFAULT) as isize);
            }
            ControlKind::DropDownList if color.is_some() => no_theme(c.hwnd),
            ControlKind::Tab if color.is_some() => tab_over_color(c.hwnd),
            _ => {}
        }
        InvalidateRect(c.hwnd, std::ptr::null(), 1);
    }

    unsafe fn set_parts(&mut self, id: &str, parts: &[String]) {
        let Some(c) = self.ctrl(id) else { return };
        let mut rc = RECT::default();
        GetClientRect(self.hwnd, &mut rc);
        let n = parts.len().max(1);
        let step = (rc.right / n as i32).max(1);
        let edges: Vec<i32> = (1..=n).map(|i| if i == n { -1 } else { step * i as i32 }).collect();
        SendMessageW(c.hwnd, SB_SETPARTS, n, edges.as_ptr() as isize);
        for (i, text) in parts.iter().enumerate() {
            let w = wide(text);
            SendMessageW(c.hwnd, SB_SETTEXTW, i, w.as_ptr() as isize);
        }
    }

    unsafe fn text_of(&self, id: &str) -> String {
        let Some(c) = self.ctrl(id) else { return String::new() };
        let hwnd = c.hwnd;
        match c.kind {
            ControlKind::DropDownList => {
                let i = SendMessageW(hwnd, CB_GETCURSEL, 0, 0);
                if i < 0 {
                    String::new()
                } else {
                    combo_item(hwnd, i as usize)
                }
            }
            ControlKind::ListBox => {
                let i = SendMessageW(hwnd, LB_GETCURSEL, 0, 0);
                if i < 0 {
                    String::new()
                } else {
                    list_item(hwnd, i as usize)
                }
            }
            ControlKind::ListView => {
                let row = native_list::next_row(hwnd, 0, "").unwrap_or(0);
                if row == 0 { String::new() } else { native_list::text(hwnd, row, 1).unwrap_or_default() }
            }
            ControlKind::Tab => {
                let i = SendMessageW(hwnd, TCM_GETCURSEL, 0, 0);
                tab_text(hwnd, i)
            }
            ControlKind::Hotkey => (SendMessageW(hwnd, HKM_GETHOTKEY, 0, 0) & 0xFFFF).to_string(),
            ControlKind::UpDown | ControlKind::Slider | ControlKind::Progress => self.value_of(id).to_string(),
            ControlKind::DateTime | ControlKind::MonthCal => {
                let stamp = self.stamp_of(id);
                if stamp == 0 {
                    String::new()
                } else {
                    stamp.to_string()
                }
            }
            _ => window_text(hwnd), // raw: the runtime converts an Edit's `Value`
        }
    }

    unsafe fn value_of(&self, id: &str) -> i32 {
        let Some(c) = self.ctrl(id) else { return 0 };
        let hwnd = c.hwnd;
        match c.kind {
            ControlKind::CheckBox | ControlKind::RadioButton => match SendMessageW(hwnd, BM_GETCHECK, 0, 0) {
                2 => -1,
                n => n as i32,
            },
            ControlKind::DropDownList | ControlKind::ComboBox => SendMessageW(hwnd, CB_GETCURSEL, 0, 0) as i32 + 1,
            ControlKind::ListBox => SendMessageW(hwnd, LB_GETCURSEL, 0, 0) as i32 + 1,
            ControlKind::Tab => SendMessageW(hwnd, TCM_GETCURSEL, 0, 0) as i32 + 1,
            ControlKind::UpDown => SendMessageW(hwnd, UDM_GETPOS32, 0, 0) as i32,
            ControlKind::Slider => crate::native_opt::slider_value(hwnd, SendMessageW(hwnd, TBM_GETPOS, 0, 0) as i32),
            ControlKind::Progress => SendMessageW(hwnd, PBM_GETPOS, 0, 0) as i32,
            ControlKind::ListView => native_list::next_row(hwnd, 0, "").unwrap_or(0) as i32,
            _ => window_text(hwnd).trim().parse().unwrap_or(0),
        }
    }

    unsafe fn stamp_of(&self, id: &str) -> i64 {
        let Some(c) = self.ctrl(id) else { return 0 };
        let mut st = SystemTime::default();
        let msg = if c.kind == ControlKind::MonthCal { MCM_GETCURSEL } else { DTM_GETSYSTEMTIME };
        let r = SendMessageW(c.hwnd, msg, 0, &mut st as *mut SystemTime as isize);
        // DTM_GETSYSTEMTIME: 0 = GDT_VALID; MCM_GETCURSEL: nonzero = ok.
        let ok = if c.kind == ControlKind::MonthCal { r != 0 } else { r == 0 };
        if ok {
            st.stamp_i64()
        } else {
            0
        }
    }

    unsafe fn set_stamp(&mut self, id: &str, stamp: i64, format: Option<String>) {
        let Some(c) = self.ctrl(id) else { return };
        if let Some(f) = format {
            let w = wide(&f);
            SendMessageW(c.hwnd, DTM_SETFORMATW, 0, if f.is_empty() { 0 } else { w.as_ptr() as isize });
        }
        let s = stamp.to_string();
        let part = |a: usize, b: usize| s.get(a..b).and_then(|p| p.parse::<u16>().ok()).unwrap_or(0);
        let st = SystemTime {
            year: part(0, 4),
            month: part(4, 6).max(1),
            day_of_week: 0,
            day: part(6, 8).max(1),
            hour: part(8, 10),
            minute: part(10, 12),
            second: part(12, 14),
            milliseconds: 0,
        };
        if c.kind == ControlKind::MonthCal {
            SendMessageW(c.hwnd, MCM_SETCURSEL, 0, &st as *const SystemTime as isize);
        } else {
            // GDT_VALID (0) or GDT_NONE (1) for an empty stamp.
            SendMessageW(c.hwnd, DTM_SETSYSTEMTIME, (stamp == 0) as usize, &st as *const SystemTime as isize);
        }
    }

    unsafe fn update(&mut self, id: &str, u: ControlUpdate) {
        let Some(c) = self.ctrl(id) else { return };
        let hwnd = c.hwnd;
        if u.x.is_some() || u.y.is_some() || u.w.is_some() || u.h.is_some() {
            let mut rc = RECT::default();
            GetWindowRect(hwnd, &mut rc);
            let mut pt = POINT { x: rc.left, y: rc.top };
            ScreenToClient(self.hwnd, &mut pt);
            let w = u.w.unwrap_or(rc.right - rc.left);
            let mut h = u.h.unwrap_or(rc.bottom - rc.top);
            if matches!(c.kind, ControlKind::DropDownList | ControlKind::ComboBox) && u.h.is_some() {
                h += 300;
            }
            let mut at = POINT { x: u.x.unwrap_or(pt.x), y: u.y.unwrap_or(pt.y) };
            MapWindowPoints(self.hwnd, GetParent(hwnd), &mut at, 1);
            SetWindowPos(hwnd, std::ptr::null_mut(), at.x, at.y, w, h, 0x0004 | 0x0010);
            InvalidateRect(hwnd, std::ptr::null(), 1);
        }
        let on = self.page_on(&c.page);
        let seen = on && self.tab_seen(&c.page);
        let is_tab = c.kind == ControlKind::Tab;
        if let Some(c) = self.ctrls.iter_mut().find(|c| c.id == id) {
            c.visible = u.visible.unwrap_or(c.visible);
            c.enabled = u.enabled.unwrap_or(c.enabled);
        }
        if let Some(v) = u.visible {
            ShowWindow(hwnd, if v && seen { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        if let Some(e) = u.enabled {
            EnableWindow(hwnd, (e && on) as BOOL);
        }
        if is_tab {
            self.sync_tab(id);
        }
        if let Some(r) = u.read_only {
            SendMessageW(hwnd, EM_SETREADONLY, r as usize, 0);
        }
        // `Checked` only counts when the control is made, as in AHK.
        if let Some(t) = u.tab_stop {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let style = if t { style | WS_TABSTOP } else { style & !WS_TABSTOP };
            SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
        }
        if let Some(off) = u.no_header {
            const LVS_NOCOLUMNHEADER: u32 = 0x4000;
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let style = if off { style | LVS_NOCOLUMNHEADER } else { style & !LVS_NOCOLUMNHEADER };
            SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
        }
    }

    unsafe fn set_menu(&mut self, model: Option<menu::MenuModel>) -> bool {
        let bar = match model.as_ref() {
            Some(m) => match m.build_bar() {
                Some(bar) => bar,
                None => return false,
            },
            None => std::ptr::null_mut(),
        };
        // Keep the client size: the menu row takes room from the window.
        let mut rc = RECT::default();
        GetClientRect(self.hwnd, &mut rc);
        let old = self.menu;
        self.menu = bar;
        self.menu_model = model;
        SetMenu(self.hwnd, bar);
        if !old.is_null() {
            crate::menu::discard(old);
        }
        DrawMenuBar(self.hwnd);
        self.resize_client(rc.right, rc.bottom);
        true
    }

    /// The size of the window that was asked for, whatever Windows allows.
    unsafe fn resize_client(&self, w: i32, h: i32) -> (i32, i32) {
        let (fw, fh) = self.frame_extra();
        SetWindowPos(self.hwnd, std::ptr::null_mut(), 0, 0, w + fw, h + fh, 0x0002 | 0x0004 | 0x0010);
        (w + fw, h + fh)
    }

    /// `+MinSize` alone: the size that the window has.
    unsafe fn settle_track(&mut self) {
        let mut rc = RECT::default();
        GetClientRect(self.hwnd, &mut rc);
        for limit in self.track.iter_mut().flat_map(|t| t.iter_mut().zip([rc.right, rc.bottom])) {
            if *limit.0 == Some(CENTER) {
                *limit.0 = Some(limit.1);
            }
        }
    }

    /// `Gui.Move`: AHK v2 takes the **outer** window size here.
    unsafe fn move_window(&mut self, x: Option<i32>, y: Option<i32>, w: Option<i32>, h: Option<i32>) {
        let (left, top, wide, high) = ark_win::placed_rect(self.hwnd);
        SetWindowPos(
            self.hwnd,
            std::ptr::null_mut(),
            x.unwrap_or(left),
            y.unwrap_or(top),
            w.unwrap_or(wide),
            h.unwrap_or(high),
            0x0004 | 0x0010,
        );
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn show(
        &mut self,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<i32>,
        h: Option<i32>,
        center: bool,
        no_activate: bool,
        state: u8,
    ) {
        let first = !self.shown;
        let unplaced = !self.placed;
        let mut asked = None;
        if w.is_some() || h.is_some() {
            let mut rc = RECT::default();
            GetClientRect(self.hwnd, &mut rc);
            asked = Some(self.resize_client(w.unwrap_or(rc.right), h.unwrap_or(rc.bottom)));
        }
        self.settle_track();
        let (left, top, wide, high) = ark_win::placed_rect(self.hwnd);
        // Centred as asked for, though Windows has made it bigger.
        let (ww, wh) = asked.unwrap_or((wide, high));
        // AHK centres an axis it was not given on the first show (and always
        // with `Center`), inside the primary monitor's work area.
        let mut work = RECT::default();
        SystemParametersInfoW(0x0030, 0, &mut work as *mut RECT as *mut c_void, 0);
        if GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32 & WS_CHILD != 0 {
            GetClientRect(GetParent(self.hwnd), &mut work);
        }
        let cx = work.left + (work.right - work.left - ww) / 2;
        let cy = work.top + (work.bottom - work.top - wh) / 2;
        // `xCenter` and `yCenter`.
        let (x, y) = (x.map(|x| if x == CENTER { cx } else { x }), y.map(|y| if y == CENTER { cy } else { y }));
        let nx = x.or((center || unplaced).then_some(cx));
        let ny = y.or((center || unplaced).then_some(cy));
        if nx.is_some() || ny.is_some() {
            SetWindowPos(
                self.hwnd,
                std::ptr::null_mut(),
                nx.unwrap_or(left),
                ny.unwrap_or(top),
                0,
                0,
                0x0001 | 0x0004 | 0x0010,
            );
        }
        self.placed = true;
        if state == 4 {
            ShowWindow(self.hwnd, SW_HIDE);
            return;
        }
        let cmd = match state {
            1 => SW_SHOWMAXIMIZED,
            2 => SW_SHOWMINIMIZED,
            3 => SW_RESTORE,
            _ if no_activate => SW_SHOWNOACTIVATE,
            _ => SW_SHOW,
        };
        // The control that the script chose before showing the window.
        let chosen = ark_win::GetFocus();
        // A radio says it was clicked when it gets the first focus.
        let quiet = self.quiet;
        self.quiet |= first;
        ShowWindow(self.hwnd, cmd);
        // A window inside another leaves the focus where it is.
        let child = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32 & WS_CHILD != 0;
        if !no_activate && state != 2 && !child {
            SetForegroundWindow(self.hwnd);
            if first {
                let next = if !chosen.is_null() && IsChild(self.hwnd, chosen) != 0 {
                    chosen
                } else {
                    let next = GetNextDlgTabItem(self.hwnd, std::ptr::null_mut(), 0);
                    // From the tabs to the first control of the page, if that takes it.
                    let tab = self.ctrls.iter().find(|c| c.hwnd == next && c.kind == ControlKind::Tab);
                    let inner = tab.and_then(|t| {
                        self.ctrls.iter().find(|c| {
                            c.page.as_ref().is_some_and(|p| p.0 == t.id)
                                && self.page_on(&c.page)
                                && IsWindowEnabled(c.hwnd) != 0
                                && GetWindowLongPtrW(c.hwnd, GWL_STYLE) as u32 & (WS_TABSTOP | WS_VISIBLE) == WS_TABSTOP | WS_VISIBLE
                        })
                    });
                    inner.map_or(next, |c| c.hwnd)
                };
                if !next.is_null() {
                    SetFocus(next);
                    // Its text is selected, except on the page of a tab.
                    if self.ctrls.iter().any(|c| c.hwnd == next && c.kind == ControlKind::Edit && c.page.is_none()) {
                        SendMessageW(next, 0xB1, 0, -1); // EM_SETSEL
                    }
                }
            }
        }
        self.quiet = quiet;
        self.shown = true;
    }

    /// As a dialog gives the focus: the text of an `Edit` ends up selected.
    unsafe fn focus_as_dialog(&self, hwnd: HWND) {
        SetFocus(hwnd);
        if self.ctrls.iter().any(|c| c.hwnd == hwnd && c.kind == ControlKind::Edit) {
            SendMessageW(hwnd, 0xB1, 0, -1); // EM_SETSEL
        }
    }

    unsafe fn on_command(&mut self, from: HWND, code: u32) {
        // A combo's edit box reports through its parent combo.
        let Some(c) = self.ctrls.iter().find(|c| c.hwnd == from) else { return };
        let id = c.id.clone();
        if c.codes.contains(&code) && (!self.quiet || c.kind == ControlKind::Custom) {
            self.emit(&id, "command", code as i32, 0, 0);
        }
        let event: Option<&'static str> = match c.kind {
            ControlKind::RadioButton
                if code == 0 && (self.quiet || self.in_dialog_message && self.radio_clicked == from) =>
            {
                None
            }
            ControlKind::Button | ControlKind::CheckBox | ControlKind::RadioButton => match code {
                0 => Some("click"),
                5 => Some("doubleclick"),
                6 => Some("focus"),
                7 => Some("losefocus"),
                _ => None,
            },
            ControlKind::Label | ControlKind::Picture => match code {
                0 => Some("click"),
                1 => Some("doubleclick"),
                _ => None,
            },
            ControlKind::Edit => match code {
                0x300 if !self.quiet => Some("change"),
                0x100 => Some("focus"),
                0x200 => Some("losefocus"),
                _ => None,
            },
            ControlKind::Hotkey if code == 0x300 && !self.quiet => Some("change"),
            ControlKind::DropDownList | ControlKind::ComboBox => match code {
                1 if !self.quiet => Some("change"),
                5 if !self.quiet => Some("change"),
                2 => Some("doubleclick"),
                3 => Some("focus"),
                4 => Some("losefocus"),
                _ => None,
            },
            ControlKind::ListBox => match code {
                1 if !self.quiet => Some("change"),
                2 => Some("doubleclick"),
                4 => Some("focus"),
                5 => Some("losefocus"),
                _ => None,
            },
            _ => None,
        };
        if let Some(event) = event {
            if c.kind == ControlKind::RadioButton {
                self.radio_clicked = from;
            }
            let info = if event == "doubleclick" && c.kind == ControlKind::ListBox {
                SendMessageW(from, LB_GETCURSEL, 0, 0) as i32 + 1
            } else {
                0
            };
            self.emit(&id, event, info, 0, 0);
        }
    }

    unsafe fn on_notify(&mut self, hdr: &Nmhdr, lparam: LPARAM) -> LRESULT {
        let Some(c) = self.ctrls.iter().find(|c| c.hwnd == hdr.from) else { return 0 };
        let id = c.id.clone();
        let quiet = self.quiet || native_list::is_silent(hdr.from);
        match (c.kind, hdr.code) {
            (_, NM_SETFOCUS) => self.emit(&id, "focus", 0, 0, 0),
            (_, NM_KILLFOCUS) => self.emit(&id, "losefocus", 0, 0, 0),
            (ControlKind::TreeView, TVN_SELCHANGEDW) if !quiet => {
                let nm = &*(lparam as *const NmTreeView);
                self.emit(&id, "itemselect", nm.new.lparam as i32, 0, 0);
            }
            (ControlKind::TreeView, TVN_ITEMEXPANDEDW) if !quiet => {
                let nm = &*(lparam as *const NmTreeView);
                self.emit(&id, "itemexpand", nm.new.lparam as i32, (nm.action == TVE_EXPAND as u32) as i32, 0);
            }
            (ControlKind::TreeView, TVN_ITEMCHANGEDW) if !quiet => {
                let nm = &*(lparam as *const NmTreeChange);
                let (old, new) = (nm.old_state >> 12 & 0xF, nm.new_state >> 12 & 0xF);
                if old != 0 && new != 0 && old != new {
                    self.emit(&id, "itemcheck", nm.lparam as i32, (new == 2) as i32, 0);
                }
            }
            (ControlKind::TreeView, TVN_ENDLABELEDITW) => {
                let nm = &*(lparam as *const NmTreeEdit);
                if nm.item.text.is_null() {
                    return 0;
                }
                self.emit(&id, "itemedit", nm.item.lparam as i32, 0, 0);
                return 1;
            }
            (ControlKind::TreeView, NM_CLICK | NM_DBLCLK) => {
                let event = if hdr.code == NM_CLICK { "click" } else { "doubleclick" };
                self.emit(&id, event, tree_under_mouse(hdr.from), 0, 0);
            }
            (ControlKind::ListView, LVN_ITEMCHANGED) if !quiet => {
                let nm = &*(lparam as *const NmListView);
                if nm.changed & 0x8 != 0 {
                    let (row, changed) = (nm.item + 1, nm.new_state ^ nm.old_state);
                    if changed & LVIS_SELECTED != 0 {
                        self.emit(&id, "itemselect", row, (nm.new_state & LVIS_SELECTED != 0) as i32, 0);
                    }
                    if changed & nm.new_state & LVIS_FOCUSED != 0 {
                        self.emit(&id, "itemfocus", row, 0, 0);
                    }
                    let (old, new) = (nm.old_state >> 12 & 0xF, nm.new_state >> 12 & 0xF);
                    if old != 0 && new != 0 && old != new {
                        self.emit(&id, "itemcheck", row, (new == 2) as i32, 0);
                    }
                }
            }
            (ControlKind::ListView, LVN_ENDLABELEDITW) => {
                let nm = &*(lparam as *const NmListEdit);
                if nm.item.text.is_null() {
                    return 0;
                }
                self.emit(&id, "itemedit", nm.item.item + 1, 0, 0);
                return 1;
            }
            (ControlKind::ListView, NM_CLICK | NM_DBLCLK) => {
                let nm = &*(lparam as *const NmListView);
                let event = if hdr.code == NM_CLICK { "click" } else { "doubleclick" };
                self.emit(&id, event, nm.item + 1, 0, 0);
            }
            (ControlKind::ListView, LVN_COLUMNCLICK) => {
                let nm = &*(lparam as *const NmListView);
                native_list::click_header(hdr.from, nm.sub_item.max(0) as usize);
                self.emit(&id, "colclick", nm.sub_item + 1, 0, 0);
            }
            (ControlKind::Tab, TCN_SELCHANGE) => {
                self.sync_tab(&id);
                self.emit(&id, "change", 0, 0, 0);
            }
            (ControlKind::Link, NM_CLICK | NM_RETURN) => {
                // NMLINK: LITEM { mask, iLink, … } follows the header.
                let item = (lparam as *const u8).add(std::mem::size_of::<Nmhdr>()) as *const i32;
                self.emit(&id, "click", *item.add(1) + 1, 0, 0);
            }
            (ControlKind::DateTime, -759) | (ControlKind::MonthCal, -749) => {
                // DTN_DATETIMECHANGE / MCN_SELCHANGE
                self.emit(&id, "change", 0, 0, 0);
            }
            _ => {}
        }
        0
    }

    unsafe fn list(&mut self, id: &str, action: ListAction) -> ListReply {
        let Some(c) = self.ctrl(id) else { return ListReply::Number(0) };
        let (hwnd, kind) = (c.hwnd, c.kind);
        let num = ListReply::Number;
        let is_combo = matches!(kind, ControlKind::DropDownList | ControlKind::ComboBox);
        let (add, count, delete, reset) = if is_combo {
            (CB_ADDSTRING, CB_GETCOUNT, CB_DELETESTRING, CB_RESETCONTENT)
        } else {
            (LB_ADDSTRING, LB_GETCOUNT, LB_DELETESTRING, LB_RESETCONTENT)
        };
        if kind == ControlKind::Tab {
            return self.tab_list(id, hwnd, action);
        }
        self.quiet = true;
        let reply = match action {
            ListAction::SetItems(items) => {
                self.set_items(id, &items);
                num(items.len() as i32)
            }
            ListAction::AddItems(items) => {
                for item in &items {
                    let w = wide(item);
                    SendMessageW(hwnd, add, 0, w.as_ptr() as isize);
                }
                num(SendMessageW(hwnd, count, 0, 0) as i32)
            }
            ListAction::DeleteItem(None) => {
                let n = SendMessageW(hwnd, count, 0, 0);
                SendMessageW(hwnd, reset, 0, 0);
                num(n as i32)
            }
            ListAction::DeleteItem(Some(row)) => num((SendMessageW(hwnd, delete, row.saturating_sub(1), 0) >= 0) as i32),
            ListAction::ChooseIndex(i) => {
                self.set_value(id, i);
                num(i)
            }
            ListAction::ChooseText(prefix) => {
                let w = wide(&prefix);
                let msg = if is_combo { CB_SELECTSTRING } else { LB_SELECTSTRING };
                num(SendMessageW(hwnd, msg, usize::MAX, w.as_ptr() as isize) as i32 + 1)
            }
            ListAction::ItemCount => num(SendMessageW(hwnd, count, 0, 0) as i32),
            ListAction::ItemText(row) => ListReply::Text(if is_combo {
                combo_item(hwnd, row.saturating_sub(1))
            } else {
                list_item(hwnd, row.saturating_sub(1))
            }),
            // ---- ListView ----
            // Only for ARK's own methods and the `LV_…` functions; the
            // methods of AHK go straight to `native_list`.
            ListAction::SetColumns(cols) => {
                while native_list::delete_col(hwnd, 1) {}
                for title in &cols {
                    let _ = native_list::insert_col(hwnd, None, "", title);
                }
                num(cols.len() as i32)
            }
            ListAction::AddRow { options, cells } => {
                let cells: Vec<_> = cells.into_iter().map(Some).collect();
                num(native_list::insert_row(hwnd, None, &options, &cells).unwrap_or(0) as i32)
            }
            ListAction::InsertRow { row, options, cells } => {
                let cells: Vec<_> = cells.into_iter().map(Some).collect();
                num(native_list::insert_row(hwnd, Some(row), &options, &cells).unwrap_or(0) as i32)
            }
            ListAction::ModifyRow { row, options, cells } => {
                let _ = native_list::modify_row(hwnd, row, &options, &cells);
                num(row as i32)
            }
            ListAction::DeleteRow(row) => {
                native_list::delete_rows(hwnd, row);
                num(1)
            }
            ListAction::AddCol { col, title, width, .. } => {
                let width = if width > 0 { width.to_string() } else { String::new() };
                num(native_list::insert_col(hwnd, Some(col), &width, &title).unwrap_or(0) as i32)
            }
            ListAction::DeleteCol(col) => num(native_list::delete_col(hwnd, col) as i32),
            ListAction::ModifyCol { col: 0, .. } => {
                native_list::fit_cols(hwnd);
                num(0)
            }
            ListAction::ModifyCol { col, title, width, .. } => {
                let width = width.map_or("Auto".to_string(), |w| w.to_string());
                let _ = native_list::modify_col(hwnd, col, &width, title.as_deref());
                num(col as i32)
            }
            ListAction::SelectRow(row) => {
                let _ = native_list::modify_row(hwnd, 0, "-Select", &[]);
                if row > 0 {
                    let _ = native_list::modify_row(hwnd, row, "Select Focus", &[]);
                }
                num(row as i32)
            }
            ListAction::EnsureVisible(row) => {
                let _ = native_list::modify_row(hwnd, row, "Vis", &[]);
                num(1)
            }
            ListAction::RowCount => num(native_list::row_count(hwnd) as i32),
            ListAction::ColumnCount => num(native_list::col_count(hwnd) as i32),
            ListAction::SelectedCount => num(native_list::count(hwnd, "S").unwrap_or(0) as i32),
            ListAction::SelectedRow => num(native_list::next_row(hwnd, 0, "").unwrap_or(0) as i32),
            ListAction::ClickedCol => num(0),
            ListAction::CellText { row, col } => {
                ListReply::Text(if row >= 1 { native_list::text(hwnd, row, col) } else { None }.unwrap_or_default())
            }
            ListAction::GetCellColor { .. } => ListReply::Text(String::new()),
            // Cell colours are an `.arkui` (GDI+) extension.
            _ => num(0),
        };
        self.quiet = false;
        reply
    }

    /// `Add`, `Delete`, `Choose` and `UseTab` on the names of a tab control.
    unsafe fn tab_list(&mut self, id: &str, hwnd: HWND, action: ListAction) -> ListReply {
        let count = SendMessageW(hwnd, TCM_GETITEMCOUNT, 0, 0) as i32;
        let reply = match action {
            ListAction::AddItems(items) => {
                tab_append(hwnd, &items);
                ListReply::Number(count + items.len() as i32)
            }
            ListAction::DeleteItem(None) => {
                SendMessageW(hwnd, TCM_DELETEALLITEMS, 0, 0);
                ListReply::Number(count)
            }
            ListAction::DeleteItem(Some(n)) => {
                ListReply::Number(SendMessageW(hwnd, TCM_DELETEITEM, n.saturating_sub(1), 0) as i32)
            }
            ListAction::ChooseIndex(n) => {
                SendMessageW(hwnd, TCM_SETCURSEL, (n - 1) as isize as usize, 0);
                ListReply::Number(n)
            }
            ListAction::ItemText(n) => return ListReply::Text(tab_text(hwnd, n as isize - 1)),
            _ => return ListReply::Number(count),
        };
        self.sync_tab(id);
        reply
    }

    unsafe fn tree(&mut self, id: &str, action: TreeAction) -> TreeReply {
        let Some(i) = self.ctrls.iter().position(|c| c.id == id) else { return TreeReply::Num(0) };
        let hwnd = self.ctrls[i].hwnd;
        let id = |what: &str, id: u32| TreeReply::Id(native_list::tree_relative(hwnd, id, what));
        match action {
            TreeAction::Add { parent, text, options } => {
                TreeReply::Id(native_list::tree_add(hwnd, &text, parent, &options).unwrap_or(0))
            }
            TreeAction::Delete(item) => {
                native_list::tree_delete(hwnd, Some(item));
                TreeReply::Ok
            }
            TreeAction::DeleteAll => {
                native_list::tree_delete(hwnd, None);
                TreeReply::Ok
            }
            TreeAction::Modify { id, text, options } => {
                let _ = native_list::tree_modify(hwnd, id, &options, text.as_deref());
                TreeReply::Id(id)
            }
            TreeAction::GetText(item) => TreeReply::Text(native_list::tree_text(hwnd, item).unwrap_or_default()),
            TreeAction::GetParent(item) => id("getparent", item),
            TreeAction::GetChild(item) => id("getchild", item),
            TreeAction::GetPrev(item) => id("getprev", item),
            TreeAction::GetNext(item) => TreeReply::Id(native_list::tree_get_next(hwnd, item, None).unwrap_or(0)),
            TreeAction::GetCount => TreeReply::Num(native_list::tree_count(hwnd) as u32),
            TreeAction::GetSelected => id("getselection", 0),
            TreeAction::SetSelected(item) => {
                let _ = native_list::tree_modify(hwnd, item, "Select", None);
                TreeReply::Ok
            }
            TreeAction::Expand(item, open) => {
                let _ = native_list::tree_modify(hwnd, item, if open { "Expand" } else { "-Expand" }, None);
                TreeReply::Ok
            }
        }
    }
}

unsafe fn no_theme(hwnd: HWND) {
    let empty = wide("");
    SetWindowTheme(hwnd, empty.as_ptr(), empty.as_ptr());
}

/// Over a `BackColor` the tabs are drawn by us: Windows paints them grey.
unsafe fn tab_over_color(hwnd: HWND) {
    const TCS_OWNERDRAWFIXED: isize = 0x2000;
    no_theme(hwnd);
    SetWindowLongPtrW(hwnd, GWL_STYLE, GetWindowLongPtrW(hwnd, GWL_STYLE) | TCS_OWNERDRAWFIXED);
    InvalidateRect(hwnd, std::ptr::null(), 1);
}

/// A tab control over the `BackColor` of its window.
unsafe extern "system" fn tab_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if msg == WM_ERASEBKGND {
        let own = |st: &Native| st.ctrls.iter().find(|c| c.hwnd == hwnd).and_then(|c| c.brush);
        if let Some((_, brush)) = state(GetParent(hwnd)).and_then(|st| own(st).or(st.bg)) {
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            FillRect(wparam as HDC, &rc, brush);
            return 1;
        }
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

/// Themed buttons ignore WM_CTLCOLORBTN's text colour (AHK does the same).
unsafe fn plain_theme(kind: ControlKind, hwnd: HWND, fg: Option<u32>) {
    let smooth = || GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & PBS_SMOOTH != 0;
    let bottom = || GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & TCS_BOTTOM != 0;
    let plain = match kind {
        ControlKind::CheckBox | ControlKind::RadioButton | ControlKind::GroupBox => fg.is_some(),
        ControlKind::Progress => fg.is_some() || smooth(),
        ControlKind::Tab => bottom(),
        _ => false,
    };
    if plain {
        no_theme(hwnd);
    }
}

/// The empty dialog that holds the pages of a `Tab3`, painted as the tab.
unsafe fn tab_dialog(gui: HWND) -> HWND {
    const DS_CONTROL: u32 = 0x0400;
    const WS_EX_CONTROLPARENT: u32 = 0x0001_0000;
    const ETDT_ENABLETAB: u32 = 0x6;
    let template = DlgTemplate {
        // No `WS_CLIPSIBLINGS`: the tab control is above it and would hide it.
        style: DS_CONTROL | WS_CHILD | WS_VISIBLE,
        ex: WS_EX_CONTROLPARENT,
        rest: [0; 8],
    };
    let dlg = CreateDialogIndirectParamW(GetModuleHandleW(std::ptr::null()) as *mut c_void, &template, gui, tab_dialog_proc, 0);
    EnableThemeDialogTexture(dlg, ETDT_ENABLETAB);
    dlg
}

unsafe fn tab_append(hwnd: HWND, items: &[String]) {
    for item in items {
        let mut w = wide(item);
        let tc = TcItem { mask: 1, state: 0, state_mask: 0, text: w.as_mut_ptr(), text_max: 0, image: -1, lparam: 0 };
        let at = SendMessageW(hwnd, TCM_GETITEMCOUNT, 0, 0) as usize;
        SendMessageW(hwnd, TCM_INSERTITEMW, at, &tc as *const TcItem as isize);
    }
}

unsafe fn tab_text(hwnd: HWND, i: isize) -> String {
    let mut buf = [0u16; 260];
    let tc = TcItem { mask: 1, state: 0, state_mask: 0, text: buf.as_mut_ptr(), text_max: 260, image: 0, lparam: 0 };
    if SendMessageW(hwnd, TCM_GETITEMW, i as usize, &tc as *const TcItem as isize) == 0 {
        return String::new();
    }
    let n = buf.iter().position(|&ch| ch == 0).unwrap_or(0);
    ark_win::from_utf16(&buf[..n])
}

unsafe fn free_image((image, icon): (*mut c_void, bool)) {
    extern "system" {
        fn DestroyIcon(icon: *mut c_void) -> BOOL;
    }
    if image.is_null() {
        return;
    }
    if icon {
        DestroyIcon(image);
    } else {
        DeleteObject(image);
    }
}

unsafe fn combo_item(hwnd: HWND, i: usize) -> String {
    let len = SendMessageW(hwnd, CB_GETLBTEXTLEN, i, 0);
    if len < 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    SendMessageW(hwnd, CB_GETLBTEXT, i, buf.as_mut_ptr() as isize);
    ark_win::from_utf16(&buf[..len as usize])
}

unsafe fn list_item(hwnd: HWND, i: usize) -> String {
    let len = SendMessageW(hwnd, LB_GETTEXTLEN, i, 0);
    if len < 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    SendMessageW(hwnd, LB_GETTEXT, i, buf.as_mut_ptr() as isize);
    ark_win::from_utf16(&buf[..len as usize])
}

/// For `ContextMenu`: the item of the control, and with the keyboard also the
/// place in the window where the menu goes.
unsafe fn context_item(gui: HWND, c: &NativeCtrl, by_key: bool) -> (i32, Option<POINT>) {
    let ask = |msg: u32, w: usize, l: isize| SendMessageW(c.hwnd, msg, w, l);
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let rect = &mut rc as *mut RECT as isize;
    let mut item = 0;
    let mut found = false;
    match c.kind {
        ControlKind::ListBox => {
            let at = ask(0x019F, 0, 0); // LB_GETCARETINDEX
            item = if ask(0x0188, 0, 0) == -1 && ask(0x0190, 0, 0) <= 0 { 0 } else { at as i32 + 1 };
            found = ask(0x0198, at as usize, rect) != -1; // LB_GETITEMRECT
        }
        ControlKind::ListView if by_key => {
            let at = ask(0x100C, usize::MAX, 1); // LVM_GETNEXTITEM, LVNI_FOCUSED
            item = at as i32 + 1;
            rc.left = 2; // LVIR_LABEL
            found = at >= 0 && ask(0x100E, at as usize, rect) != 0; // LVM_GETITEMRECT
        }
        ControlKind::ListView => {
            let mut hit = [0i32; 6];
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            ScreenToClient(c.hwnd, &mut pt);
            (hit[0], hit[1]) = (pt.x, pt.y);
            item = ask(0x1012, 0, hit.as_mut_ptr() as isize) as i32 + 1; // LVM_HITTEST
        }
        ControlKind::TreeView if by_key => {
            let at = ask(0x110A, 9, 0); // TVM_GETNEXTITEM, TVGN_CARET
            if at != 0 {
                item = native_list::tree_id(c.hwnd, at) as i32;
                *(rect as *mut isize) = at;
                found = ask(0x1104, 1, rect) != 0; // TVM_GETITEMRECT
            }
        }
        ControlKind::TreeView => {
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            item = tree_at(c.hwnd, pt);
        }
        ControlKind::Slider => {
            ask(0x0419, 0, rect); // TBM_GETTHUMBRECT
            found = true;
        }
        _ => {}
    }
    if !by_key {
        return (item, None);
    }
    let mut at = POINT { x: rc.left, y: rc.top + 2 + (rc.bottom - rc.top) / 2 };
    if found {
        ClientToScreen(c.hwnd, &mut at);
    } else {
        GetWindowRect(c.hwnd, &mut rc);
        at = POINT { x: rc.left, y: rc.top + 2 + (rc.bottom - rc.top) / 2 };
    }
    ScreenToClient(gui, &mut at);
    (item, Some(at))
}

/// The item of a `TreeView` where the mouse was in the last message.
unsafe fn tree_under_mouse(hwnd: HWND) -> i32 {
    let pos = GetMessagePos();
    tree_at(hwnd, POINT { x: pos as i16 as i32, y: (pos >> 16) as i16 as i32 })
}

unsafe fn tree_at(hwnd: HWND, point: POINT) -> i32 {
    #[repr(C)]
    struct HitTest {
        point: POINT,
        flags: u32,
        item: isize,
    }
    let mut hit = HitTest { point, flags: 0, item: 0 };
    ScreenToClient(hwnd, &mut hit.point);
    let item = SendMessageW(hwnd, 0x1111, 0, &mut hit as *mut HitTest as isize); // TVM_HITTEST
    // TVHT_ONITEM and the check box
    if item != 0 && hit.flags & 0x46 != 0 { native_list::tree_id(hwnd, item) as i32 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_bits_from_add_options() {
        assert_eq!(style_bits("w100 +0x200 -0x10 +E0x20 -E0x4"), (0x200, 0x10, 0x20, 0x4));
        assert_eq!(style_bits("0x80"), (0x80, 0, 0, 0));
    }

    #[test]
    fn explicit_size_ignores_words() {
        assert!(explicit_size("x10 w80"));
        assert!(explicit_size("hp"));
        assert!(!explicit_size("Wrap Hidden Default"));
        assert!(explicit_h("x10 h30") && explicit_h("hp") && !explicit_h("hwnd Hidden w20"));
    }

    #[test]
    fn colorref_swaps_red_and_blue() {
        assert_eq!(colorref(0x112233), 0x332211);
    }
}
