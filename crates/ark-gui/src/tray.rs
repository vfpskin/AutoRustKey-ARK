//! Icono de la bandeja del sistema (`A_TrayMenu`, `TraySetIcon`, `TrayTip`).
//!
//! Un icono de bandeja necesita una **ventana con cola de mensajes** que reciba
//! el callback de `Shell_NotifyIconW`. El intérprete de AutoRustKey es lineal
//! (no tiene bucle de mensajes propio), así que la ventana y su bucle viven en
//! un **hilo aparte**: el hilo solo atiende la bandeja y deja los ítems
//! pulsados en una cola que el intérprete recoge en `Sleep()`, en los timers y
//! en `g.Wait()`.
//!
//! Consecuencia honesta: si el script no duerme ni espera eventos, un clic en la
//! bandeja no se atiende hasta que lo haga. Está documentado en
//! `docs/MENUS.md`.

use ark_win::Utf16;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use ark_win::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DispatchMessageW, GetMessageW, GetModuleHandleW,
    NotifyIconDataW, PostMessageW, RegisterClassExW, SetForegroundWindow,
    Shell_NotifyIconW, TranslateMessage, DWORD, HANDLE, HWND,     MSG, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, UINT,
    WM_APP, WNDCLASSEXW,
};

use crate::menu::MenuModel;

/// `AHK_NOTIFYICON`, the message that scripts watch: callback del icono (el `lparam` trae el mensaje del ratón).
const WM_TRAY_CALLBACK: u32 = 0x0404;
/// `WM_APP + 2`: «recarga el icono y el tooltip» (lo manda el intérprete).
const WM_TRAY_REFRESH: u32 = WM_APP + 2;

const WM_LBUTTONUP: usize = 0x0202;
const WM_LBUTTONDBLCLK: usize = 0x0203;

/// `A_TrayMenu.ClickCount`: clicks that run the default item.
pub static CLICK_COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2);
const WM_RBUTTONUP: usize = 0x0205;
const WM_CONTEXTMENU: usize = 0x007B;
const WM_NULL: u32 = 0x0000;
const TRAY_ICON_ID: UINT = 0x0404;

/// The items of the standard menus, with the numbers of AHK: other programs
/// send them to the window.
pub const TRAY_OPEN: u32 = 65300;
pub const TRAY_HELP: u32 = 65301;
pub const TRAY_SPY: u32 = 65302;
pub const TRAY_RELOAD: u32 = 65303;
pub const TRAY_EDIT: u32 = 65304;
pub const TRAY_SUSPEND: u32 = 65305;
pub const TRAY_PAUSE: u32 = 65306;
pub const TRAY_EXIT: u32 = 65307;
pub const VIEW_LINES: u32 = 65406;
pub const VIEW_REFRESH: u32 = 65410;
/// The script must end: `Close`, `Single`, `Reload`, `Logoff`, `Shutdown`.
pub const END_CLOSE: u32 = 65501;
pub const END_SINGLE: u32 = 65502;
pub const END_RELOAD: u32 = 65503;
pub const END_LOGOFF: u32 = 65504;
pub const END_SHUTDOWN: u32 = 65505;

/// The menu bar of the main window; `""` is a line.
const MENUS: &[(&str, &[(u32, &str)])] = &[
    ("&File", &[
        (65400, "&Reload Script\tCtrl+R"), (65401, "&Edit Script\tCtrl+E"), (65402, "&Window Spy"), (0, ""),
        (65403, "&Pause Script\tPause"), (65404, "&Suspend Hotkeys"), (0, ""), (65405, "E&xit (Terminate Script)"),
    ]),
    ("&View", &[
        (65406, "&Lines most recently executed\tCtrl+L"), (65407, "&Variables and their contents\tCtrl+V"),
        (65408, "&Hotkeys and their methods\tCtrl+H"), (65409, "&Key history and script info\tCtrl+K"), (0, ""), (65410, "&Refresh\tF5"),
    ]),
    ("&Help", &[(65411, "&User Manual\tF1"), (65412, "&Web Site")]),
];

#[link(name = "user32")]
extern "system" {
    fn GetKeyState(vk: i32) -> i16;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn GetAncestor(hwnd: HWND, flags: u32) -> HWND;
    fn CheckMenuItem(menu: *mut std::ffi::c_void, id: u32, flags: u32) -> u32;
    fn GetMenu(hwnd: HWND) -> *mut std::ffi::c_void;
}

/// The keys of the menus of the main window.
unsafe fn menu_key(msg: &MSG, main: HWND) -> Option<u32> {
    if msg.message != 0x0100 && msg.message != 0x0104 || GetAncestor(msg.hwnd, 2) != main {
        return None;
    }
    let ctrl = GetKeyState(0x11) < 0;
    Some(match (msg.wParam as u32, ctrl) {
        (0x74, false) => 65410,
        (0x70, false) => 65411,
        (0x13, false) => 65403,
        (0x52, true) => 65400,
        (0x45, true) => 65401,
        (0x4C, true) => 65406,
        (0x56, true) => 65407,
        (0x48, true) => 65408,
        (0x4B, true) => 65409,
        _ => return None,
    })
}

/// The text of the main window.
unsafe fn make_edit(main: HWND, hinst: ark_win::HINSTANCE) -> HWND {
    let class = ark_win::wide("Edit");
    let style = 0x5020_0804; // WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_READONLY | ES_MULTILINE
    let edit = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), style, 0, 0, 0, 0, main, 1 as _, hinst, std::ptr::null_mut());
    let face = ark_win::wide("Consolas");
    let height = -((10 * ark_win::dpi() as i32 + 36) / 72);
    let font = ark_win::CreateFontW(height, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, face.as_ptr());
    ark_win::SendMessageW(edit, 0x0030, font as usize, 0);
    ark_win::SendMessageW(edit, 0x00C5, 0xFFFF_FFFF, 0); // EM_LIMITTEXT
    edit
}

/// Sent to all when the taskbar starts again: the icon has to go back.
static TASKBAR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Estado compartido entre el intérprete y el hilo de la bandeja.
pub struct TrayShared {
    title: Mutex<String>,
    /// The text of the main window.
    edit: AtomicIsize,
    /// Menú que se abre con el botón derecho.
    pub menu: Mutex<MenuModel>,
    /// Ids de ítem pulsados, pendientes de despachar.
    events: Mutex<Vec<u32>>,
    /// Ítem que se dispara con doble clic.
    default_item: Mutex<Option<u32>>,
    /// The script's icon (`HICON`), owned here.
    icon: Mutex<Option<isize>>,
    tip: Mutex<String>,
    hwnd: AtomicIsize,
    added: AtomicBool,
    /// `TrayRemoveIcon()`: un refresco que quedó en camino no lo vuelve a poner.
    removed: AtomicBool,
}

static TRAY: OnceLock<Arc<TrayShared>> = OnceLock::new();
/// `A_IconHidden` / `#NoTrayIcon`: may be set before the tray thread exists.
static HIDDEN: AtomicBool = AtomicBool::new(false);

pub fn is_hidden() -> bool {
    HIDDEN.load(Ordering::SeqCst)
}

/// `A_IconHidden := on`. Showing it starts the tray if nothing had.
pub fn set_hidden(on: bool) {
    let was = HIDDEN.swap(on, Ordering::SeqCst);
    if !on {
        let shared = TrayShared::start();
        if was || !shared.is_up() {
            shared.refresh();
        }
    } else if let Some(shared) = TRAY.get() {
        shared.post_refresh();
    }
}

/// A message that `OnMessage` watches, as the window received it.
#[derive(Clone, Copy, Debug)]
pub struct WindowMessage {
    pub hwnd: isize,
    pub msg: u32,
    pub wparam: usize,
    pub lparam: isize,
}

/// Messages the script watches (`OnMessage`) and the ones that arrived.
static WATCHED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static ARRIVED: Mutex<Vec<WindowMessage>> = Mutex::new(Vec::new());

/// `OnMessage(msg, fn)`: start (`on`) or stop queuing `msg`.
pub fn watch_message(msg: u32, on: bool) {
    let mut list = WATCHED.lock().unwrap_or_else(|p| p.into_inner());
    list.retain(|m| *m != msg);
    if on {
        list.push(msg);
    }
}

/// Runs the functions of the script for a message; `Some`: what the window
/// answers instead of doing what it does with it.
pub type MessageHandler = fn(&WindowMessage) -> Option<isize>;
static HANDLER: OnceLock<MessageHandler> = OnceLock::new();

pub fn set_message_handler(run: MessageHandler) {
    let _ = HANDLER.set(run);
}

/// Give `msg` to the script if it watches it. Any window proc of the script
/// calls this first.
pub fn note_message(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> Option<isize> {
    let watched = WATCHED.lock().unwrap_or_else(|p| p.into_inner()).contains(&msg);
    if !watched {
        return None;
    }
    let message = WindowMessage { hwnd, msg, wparam, lparam };
    match HANDLER.get() {
        Some(run) => run(&message),
        None => {
            queue_message(message);
            None
        }
    }
}

/// The script could not see `message` now: it does when it can.
pub fn queue_message(message: WindowMessage) {
    ARRIVED.lock().unwrap_or_else(|p| p.into_inner()).push(message);
}

/// Watched messages received since the last call, oldest first.
pub fn take_messages() -> Vec<WindowMessage> {
    std::mem::take(&mut *ARRIVED.lock().unwrap_or_else(|p| p.into_inner()))
}

static TITLE: Mutex<String> = Mutex::new(String::new());
static NO_ICON: AtomicBool = AtomicBool::new(false);

/// The main window of a script, with its icon or not.
pub fn start_main_window(title: &str, icon: bool) {
    *TITLE.lock().unwrap() = title.into();
    NO_ICON.store(!icon, Ordering::Relaxed);
    TrayShared::start().hwnd();
}

impl TrayShared {
    /// Shows `text` in the main window, its end in sight or not.
    pub fn show_text(&self, text: &str, end: bool) {
        let hwnd = self.hwnd() as HWND;
        let edit = self.edit.load(Ordering::SeqCst) as HWND;
        let text = ark_win::wide(text);
        unsafe {
            ark_win::SendMessageW(edit, 0x000C, 0, text.as_ptr() as isize);
            if ark_win::IsWindowVisible(hwnd) == 0 || ark_win::IsIconic(hwnd) != 0 {
                ark_win::ShowWindow(hwnd, 9); // SW_RESTORE
            }
            SetForegroundWindow(hwnd);
            if end {
                ark_win::SendMessageW(edit, 0x00B6, 0, 999_999); // EM_LINESCROLL
            }
        }
    }

    /// The check marks of its menu.
    pub fn check_states(&self, paused: bool, suspended: bool) {
        let menu = unsafe { GetMenu(self.hwnd.load(Ordering::SeqCst) as HWND) };
        for (id, on) in [(65403, paused), (65404, suspended)] {
            unsafe { CheckMenuItem(menu, id, if on { 8 } else { 0 }) };
        }
    }

    /// Arranca el hilo la primera vez y devuelve el estado compartido.
    pub fn start() -> Arc<TrayShared> {
        TRAY.get_or_init(|| {
            let shared = Arc::new(TrayShared {
                title: Mutex::new(TITLE.lock().unwrap().clone()),
                edit: AtomicIsize::new(0),
                menu: Mutex::new(MenuModel::new()),
                events: Mutex::new(Vec::new()),
                default_item: Mutex::new(None),
                icon: Mutex::new(None),
                tip: Mutex::new("AutoRustKey".to_string()),
                hwnd: AtomicIsize::new(0),
                added: AtomicBool::new(false),
                removed: AtomicBool::new(NO_ICON.load(Ordering::Relaxed)),
            });
            let for_thread = shared.clone();
            std::thread::Builder::new()
                .name("ark-tray".into())
                .spawn(move || run_message_loop(for_thread))
                .ok();
            shared
        })
        .clone()
    }

    /// The hidden window (`A_ScriptHwnd`); waits for its thread to create it.
    pub fn hwnd(&self) -> isize {
        for _ in 0..200 {
            let h = self.hwnd.load(Ordering::SeqCst);
            if h != 0 {
                return h;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        0
    }

    /// `TraySetIcon(File, Number)`: `true` si el icono se cargó; `*` vuelve al
    /// oficial. `HICON:n` takes that handle over and `HICON:*n` copies it (AHK v2).
    pub fn set_icon(&self, path: &str, number: i32) -> bool {
        let icon = if path == "*" {
            None
        } else {
            let Some(icon) = load_icon(path, number) else { return false };
            Some(icon as isize)
        };
        if let Some(old) = std::mem::replace(&mut *self.icon.lock().unwrap(), icon) {
            unsafe { DestroyIcon(old as HANDLE) };
        }
        self.refresh();
        true
    }

    pub fn set_tip(&self, text: &str) {
        *self.tip.lock().unwrap() = text.to_string();
        self.refresh();
    }

    pub fn set_default(&self, id: Option<u32>) {
        *self.default_item.lock().unwrap() = id;
    }

    /// Ítems pulsados desde la última llamada. El intérprete los despacha.
    pub fn take_events(&self) -> Vec<u32> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    pub fn is_up(&self) -> bool {
        self.added.load(Ordering::Relaxed)
    }

    /// `TrayRemoveIcon()`: quita el icono de la bandeja (el hilo sigue vivo y
    /// puede volver a ponerlo con `set_icon`).
    pub fn remove(&self) {
        self.removed.store(true, Ordering::SeqCst);
        let hwnd = self.hwnd.load(Ordering::SeqCst) as HWND;
        if hwnd.is_null() {
            return;
        }
        // En el hilo de la bandeja: no se cruza con un alta que esté en camino.
        unsafe { ark_win::SendMessageW(hwnd, WM_TRAY_REFRESH, 0, 0) };
    }

    fn refresh(&self) {
        self.removed.store(false, Ordering::SeqCst);
        self.post_refresh();
    }

    fn post_refresh(&self) {
        let hwnd = self.hwnd.load(Ordering::Relaxed) as HWND;
        if !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, WM_TRAY_REFRESH, 0, 0) };
        }
    }

    /// Encola un ítem pulsado. Lo llama el `wndproc` de la bandeja; también
    /// los tests, para ejercitar el despacho sin un clic de verdad.
    pub fn push_event(&self, id: u32) {
        self.events.lock().unwrap().push(id);
        ark_win::script_thread::wake();
    }

    /// Añade o actualiza el icono con el estado actual.
    fn apply(&self) {
        let hwnd = self.hwnd.load(Ordering::Relaxed) as HWND;
        if hwnd.is_null() {
            return;
        }
        if self.removed.load(Ordering::SeqCst) || is_hidden() {
            let nid = NotifyIconDataW::new(hwnd, TRAY_ICON_ID);
            unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            self.added.store(false, Ordering::Relaxed);
            return;
        }
        // Held until Windows has taken its copy: `set_icon` destroys the old one.
        let icon = self.icon.lock().unwrap();
        let tip = self.tip.lock().unwrap().clone();
        let mut nid = NotifyIconDataW::new(hwnd, TRAY_ICON_ID).with_tip(&tip);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = icon.map_or_else(default_icon, |h| h as HANDLE);
        let was = self.added.load(Ordering::Relaxed);
        let msg: DWORD = if was { NIM_MODIFY } else { NIM_ADD };
        let ok = unsafe { Shell_NotifyIconW(msg, &nid) } != 0;
        self.added.store(ok, Ordering::Relaxed);
    }
}

impl TrayShared {
    /// `TrayTip`: the notification of Windows; without texts, takes it away.
    pub fn notify(&self, title: &str, text: &str, flags: u32) {
        fn put<const N: usize>(to: &mut [u16; N], text: &str) {
            for (to, unit) in to[..N - 1].iter_mut().zip(text.encode_utf16()) {
                *to = unit;
            }
        }
        let mut nid = NotifyIconDataW::new(self.hwnd() as HWND, TRAY_ICON_ID);
        nid.uFlags = 0x10; // NIF_INFO
        put(&mut nid.szInfo, text);
        put(&mut nid.szInfoTitle, title);
        nid.dwInfoFlags = flags;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }
}

/// Se llama antes de cada `process::exit`: al morir el proceso la ventana oculta
/// no recibe `WM_DESTROY`, y Windows deja el icono hasta que el ratón lo pisa.
pub fn remove_on_exit() {
    let Some(shared) = TRAY.get() else { return };
    // Un alta en camino ve `removed` y no lo vuelve a poner.
    shared.removed.store(true, Ordering::SeqCst);
    let hwnd = shared.hwnd.load(Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        // Directo, sin pasar por el hilo de la bandeja: podría estar ocupado.
        let nid = NotifyIconDataW::new(hwnd, TRAY_ICON_ID);
        unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
    }
}

/// Icono de la bandeja cuando el script no pone uno: el oficial de AutoRustKey
/// (recurso 1 del `.exe`), no el genérico de Windows.
fn default_icon() -> HANDLE {
    ark_win::app_icon()
}

fn load_icon(path: &str, number: i32) -> Option<HANDLE> {
    if let Some(handle) = path.get(..6).filter(|p| p.eq_ignore_ascii_case("hicon:")).map(|_| &path[6..]) {
        let (copy, number) = handle.strip_prefix('*').map_or((false, handle), |n| (true, n));
        let icon = number.trim().parse::<isize>().ok()? as HANDLE;
        let icon = if copy { unsafe { ark_win::CopyIcon(icon) } } else { icon };
        return (!icon.is_null()).then_some(icon);
    }
    unsafe { crate::menu::load_icon(path, number, None) }.map(|(icon, _)| icon)
}

/// Hilo de la bandeja: crea la ventana oculta, pone el icono y bombea mensajes.
fn run_message_loop(shared: Arc<TrayShared>) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class: Vec<u16> = "AutoHotkey\0".utf16().collect();
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cb_size = std::mem::size_of::<WNDCLASSEXW>() as UINT;
        wc.lpfn_wnd_proc = Some(tray_proc);
        wc.h_instance = hinst;
        wc.lpsz_class_name = class.as_ptr();
        RegisterClassExW(&wc);

        // Ventana normal **sin** `WS_VISIBLE`: nunca se ve, pero tiene cola de
        // mensajes y puede ser dueña del menú contextual.
        let title = ark_win::wide(&shared.title.lock().unwrap());
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0x00CF_0000, // WS_OVERLAPPEDWINDOW
            i32::MIN,
            i32::MIN,
            720,
            540,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        let bar = ark_win::CreateMenu();
        for (title, items) in MENUS {
            let menu = ark_win::CreatePopupMenu();
            for (id, text) in *items {
                let kind = if text.is_empty() { 0x800 } else { 0 };
                ark_win::AppendMenuW(menu, kind, *id as usize, ark_win::wide(text).as_ptr());
            }
            ark_win::AppendMenuW(bar, 0x10, menu as usize, ark_win::wide(title).as_ptr());
        }
        ark_win::SetMenu(hwnd, bar);
        shared.edit.store(make_edit(hwnd, hinst) as isize, Ordering::SeqCst);
        TASKBAR.store(RegisterWindowMessageW(ark_win::wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
        shared.hwnd.store(hwnd as isize, Ordering::SeqCst);
        shared.apply();

        let mut msg: MSG = std::mem::zeroed();
        loop {
            if GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) == 0 {
                shared.push_event(END_CLOSE); // `WM_QUIT` from another program
            } else if let Some(id) = menu_key(&msg, hwnd) {
                shared.push_event(id);
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    if msg != WM_TRAY_REFRESH {
        if let Some(answer) = note_message(hwnd as isize, msg, wparam, lparam) {
            return answer;
        }
    }
    match msg {
        WM_TRAY_CALLBACK => {
            // El `lparam` bajo trae el mensaje del ratón.
            let mouse = (lparam as usize) & 0xFFFF;
            if let Some(shared) = TRAY.get() {
                match mouse {
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        // Sin esto el menú no se cierra al hacer clic fuera
                        // (rareza clásica de `TrackPopupMenu`).
                        SetForegroundWindow(hwnd);
                        let id = {
                            let model = shared.menu.lock().unwrap();
                            crate::menu::show(&model, None, None, None)
                        };
                        PostMessageW(hwnd, WM_NULL, 0, 0);
                        if let Some(id) = id {
                            shared.push_event(id);
                        }
                    }
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK
                        if mouse == WM_LBUTTONDBLCLK || CLICK_COUNT.load(Ordering::Relaxed) == 1 =>
                    {
                        if let Some(id) = *shared.default_item.lock().unwrap() {
                            shared.push_event(id);
                        }
                    }
                    _ => {}
                }
            }
            0
        }
        WM_TRAY_REFRESH => {
            if let Some(shared) = TRAY.get() {
                shared.apply();
            }
            0
        }
        // Closed by its button it hides; closed by a program the script ends.
        0x0112 if wparam & 0xFFF0 == 0xF060 => {
            ark_win::ShowWindow(hwnd, 0);
            0
        }
        0x0010 => {
            if let Some(shared) = TRAY.get() {
                shared.push_event(END_CLOSE);
            }
            0
        }
        // The session ends: the script has some seconds for its `OnExit`.
        0x0011 => 1,
        0x0016 if wparam != 0 => {
            if let Some(shared) = TRAY.get() {
                shared.push_event(if lparam as usize & 0x8000_0000 != 0 { END_LOGOFF } else { END_SHUTDOWN });
                std::thread::sleep(std::time::Duration::from_secs(4));
            }
            0
        }
        0x0111 if matches!(wparam & 0xFFFF, 65300..=65307 | 65400..=65412) && lparam == 0 => {
            if let Some(shared) = TRAY.get() {
                shared.push_event((wparam & 0xFFFF) as u32);
            }
            0
        }
        0x0005 => {
            if let Some(shared) = TRAY.get() {
                let edit = shared.edit.load(Ordering::SeqCst) as HWND;
                ark_win::SetWindowPos(edit, std::ptr::null_mut(), 0, 0, (lparam & 0xFFFF) as i32, (lparam >> 16 & 0xFFFF) as i32, 0x14);
            }
            0
        }
        0x0007 => {
            if let Some(shared) = TRAY.get() {
                ark_win::SetFocus(shared.edit.load(Ordering::SeqCst) as HWND);
            }
            0
        }
        _ if msg != 0 && msg == TASKBAR.load(Ordering::Relaxed) => {
            if let Some(shared) = TRAY.get() {
                shared.added.store(false, Ordering::Relaxed);
                shared.apply();
            }
            0
        }
        0x0002 /* WM_DESTROY */ => {
            if let Some(shared) = TRAY.get() {
                let hwnd = shared.hwnd.load(Ordering::Relaxed) as HWND;
                let nid = NotifyIconDataW::new(hwnd, TRAY_ICON_ID);
                unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
                shared.added.store(false, Ordering::Relaxed);
                shared.push_event(END_CLOSE);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Libera un icono cargado con `LoadImageW` (lo llama el intérprete al cambiar
/// de icono si quiere ser estricto; hoy el proceso vive poco y no se usa).
#[allow(dead_code)]
pub fn free_icon(icon: HANDLE) {
    if !icon.is_null() {
        unsafe { DestroyIcon(icon) };
    }
}
