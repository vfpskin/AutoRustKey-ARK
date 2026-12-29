//! Menús emergentes (`Menu()` de AHK v2) y bandeja del sistema.
//!
//! AutoRustKey no puede usar crates externos, así que los menús se construyen
//! con los `HMENU` de Win32 (`CreatePopupMenu` + `AppendMenuW`) y se muestran
//! con `TrackPopupMenu`. El modelo (`MenuModel`) vive en el intérprete y aquí
//! solo se **compila** a un `HMENU` cada vez que se abre: así el script puede
//! añadir, marcar o deshabilitar ítems entre dos aperturas sin tener que
//! reconstruir nada a mano.

use ark_win::Utf16;
use ark_win::{
    AppendMenuW, CreateMenu, CreatePopupMenu, DestroyMenu, CreateWindowExW, DestroyWindow, GetActiveWindow, GetCurrentThreadId, GetForegroundWindow, GetWindowThreadProcessId, SendMessageW, SetForegroundWindow, HWND, WS_EX_TOOLWINDOW, WS_POPUP, GetCursorPos,
    TrackPopupMenu, HMENU, MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    POINT, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
};

/// Un ítem del menú.
#[derive(Debug, Clone)]
pub struct MenuItem {
    /// Identificador estable dentro del menú (no cambia al borrar otros).
    pub id: u32,
    pub text: String,
    pub kind: MenuKind,
    pub checked: bool,
    pub enabled: bool,
    /// Archivo del icono, como lo pasó el script.
    pub icon: Option<String>,
    /// `Radio`, `Break`, `BarBreak`: the `MFT_…` bits of Windows.
    pub look: u32,
    /// `HBITMAP` 32bpp del icono (de [`icon_bitmap`], compartido: no se borra).
    pub bitmap: usize,
}

#[derive(Debug, Clone)]
pub enum MenuKind {
    Command,
    /// Submenú: un modelo anidado.
    Sub(Box<MenuModel>),
    /// Línea separadora (el texto se ignora).
    Separator,
}

/// Contador **global** de ids de ítem. Un submenú es un `MenuModel` anidado y
/// sus ids conviven con los del padre en el mismo `HMENU` raíz, así que tienen
/// que ser únicos en todo el proceso: si no, elegir un ítem de un submenú
/// dispararía el callback de otro menú.
static NEXT_ITEM_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// Un menú completo: lista ordenada de ítems.
#[derive(Debug, Clone, Default)]
pub struct MenuModel {
    pub items: Vec<MenuItem>,
    /// `Menu.SetColor`: `COLORREF`, and whether its submenus take it too.
    pub color: Option<(u32, bool)>,
    /// The `HMENU` the script asked for (`Menu.Handle`), or 0.
    pub handle: usize,
    /// The item in bold (`Default`).
    pub default: Option<u32>,
}

impl MenuModel {
    pub fn new() -> Self {
        MenuModel::default()
    }

    /// Añade un ítem y devuelve su id (único en todo el proceso).
    pub fn add(&mut self, text: &str, kind: MenuKind) -> u32 {
        let id = NEXT_ITEM_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.items.push(MenuItem {
            id,
            text: text.to_string(),
            kind,
            checked: false,
            enabled: true,
            icon: None,
            look: 0,
            bitmap: 0,
        });
        id
    }

    /// Index of an item by name (any case) or by position (`"2&"`), as in AHK.
    pub fn position(&self, text: &str) -> Option<usize> {
        if text.is_empty() {
            return None;
        }
        self.items.iter().position(|i| i.text.eq_ignore_ascii_case(text)).or_else(|| {
            let n = text.strip_suffix('&')?.parse::<usize>().ok()?;
            (1..=self.items.len()).contains(&n).then(|| n - 1)
        })
    }

    pub fn find(&self, text: &str) -> Option<&MenuItem> {
        self.position(text).map(|i| &self.items[i])
    }

    pub fn find_mut(&mut self, text: &str) -> Option<&mut MenuItem> {
        self.position(text).map(|i| &mut self.items[i])
    }

    /// `m.Delete("Item")` o `m.Delete()` (todo).
    pub fn delete(&mut self, text: Option<&str>) -> usize {
        match text {
            None => self.items.drain(..).count(),
            Some(t) => self.position(t).map(|i| self.items.remove(i)).iter().count(),
        }
    }

    /// `m.Rename("Viejo", "Nuevo")`.
    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        match self.find_mut(from) {
            Some(item) => {
                item.text = to.to_string();
                // A line is an item without a name.
                match item.kind {
                    MenuKind::Command if to.is_empty() => item.kind = MenuKind::Separator,
                    MenuKind::Separator if !to.is_empty() => item.kind = MenuKind::Command,
                    _ => {}
                }
                true
            }
            None => false,
        }
    }

    /// `m.SetIcon("Item", "ruta", n, ancho)`: `n` es el número de icono de
    /// AHK (1 = el primero; negativo = id de recurso), `ancho` `None` = el de
    /// un icono chico del sistema, `0` = tamaño original.
    pub fn set_icon(&mut self, text: &str, icon: Option<&str>, number: i32, width: Option<i32>) -> bool {
        match self.find_mut(text) {
            Some(item) => {
                item.icon = icon.map(str::to_string);
                item.bitmap = icon.and_then(|f| icon_bitmap(f, number, width)).unwrap_or(0);
                true
            }
            None => false,
        }
    }

    /// Compila el modelo a un `HMENU`. Los ids de Win32 son los `id` del
    /// modelo, así que el valor que devuelve `TrackPopupMenu` ya identifica el
    /// ítem y no hace falta tabla de traducción.
    ///
    /// `unwrap()` deliberado: un menú anidado en un ítem que no es `Sub` es un
    /// error de programación nuestro, no del script.
    fn build(&self) -> Option<HMENU> {
        Self::build_with_root(self, false)
    }

    /// Igual que [`MenuModel::build`], pero el nodo raíz se crea con
    /// `CreateMenu()` en vez de `CreatePopupMenu()`, de modo que el resultado se
    /// puede enganchar a una ventana con `SetMenu` como **barra de menú fija**
    /// (`Gui.MenuBar`). Los submenús siguen creándose como popups (`build`).
    pub fn build_bar(&self) -> Option<HMENU> {
        Self::build_with_root(self, true)
    }

    /// The `HMENU` of `Menu.Handle`: made once and kept, with what the menu has.
    pub fn keep(&self, menu: usize, is_bar: bool) -> usize {
        let menu = match menu as HMENU {
            m if m.is_null() => unsafe { if is_bar { CreateMenu() } else { CreatePopupMenu() } },
            m => m,
        };
        kept().insert(menu as usize);
        while unsafe { GetMenuItemCount(menu) } > 0 {
            remove_first(menu);
        }
        self.fill(menu);
        menu as usize
    }

    fn build_with_root(&self, is_bar: bool) -> Option<HMENU> {
        if self.handle != 0 {
            return Some(self.handle as HMENU);
        }
        let menu = if is_bar {
            unsafe { CreateMenu() }
        } else {
            unsafe { CreatePopupMenu() }
        };
        if menu.is_null() {
            return None;
        }
        self.fill(menu);
        Some(menu)
    }

    fn fill(&self, menu: HMENU) {
        for item in &self.items {
            let flags = match &item.kind {
                MenuKind::Separator => MF_SEPARATOR,
                MenuKind::Sub(sub) => {
                    let Some(child) = sub.build() else { continue };
                    let flags = MF_POPUP | if item.enabled { 0 } else { MF_GRAYED };
                    append(menu, flags, child as usize, &item.text);
                    set_item_look(menu, item.look);
            set_item_bitmap(menu, item.bitmap);
                    continue;
                }
                MenuKind::Command => MF_STRING,
            };
            let mut flags = flags;
            if item.checked {
                flags |= MF_CHECKED;
            }
            if !item.enabled {
                flags |= MF_GRAYED | MF_DISABLED;
            }
            append(menu, flags, item.id as usize, &item.text);
            set_item_look(menu, item.look);
            set_item_bitmap(menu, item.bitmap);
        }
        if let Some(id) = self.default {
            unsafe { SetMenuDefaultItem(menu, id, 0) };
        }
        if let Some((color, submenus)) = self.color {
            let info = ark_win::MENUINFO {
                cb_size: std::mem::size_of::<ark_win::MENUINFO>() as u32,
                f_mask: 0x2 | if submenus { 0x8000_0000 } else { 0 }, // MIM_BACKGROUND | MIM_APPLYTOSUBMENUS
                dw_style: 0,
                cy_max: 0,
                hbr_back: color_brush(color),
                dw_context_help_id: 0,
                dw_menu_data: 0,
            };
            unsafe { ark_win::SetMenuInfo(menu, &info) };
        }
        // With icons the check mark and the icon share one column, as AHK does.
        if self.items.iter().any(|i| i.bitmap != 0) {
            let info = ark_win::MENUINFO {
                cb_size: std::mem::size_of::<ark_win::MENUINFO>() as u32,
                f_mask: 0x10, // MIM_STYLE
                dw_style: 0x0400_0000, // MNS_CHECKORBMP
                cy_max: 0,
                hbr_back: std::ptr::null_mut(),
                dw_context_help_id: 0,
                dw_menu_data: 0,
            };
            unsafe { ark_win::SetMenuInfo(menu, &info) };
        }
    }

    /// Número de ítems que no son separadores (lo que devuelve `m.Count` en
    /// AutoRustKey; AHK no expone un contador).
    pub fn count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| !matches!(i.kind, MenuKind::Separator))
            .count()
    }
}

/// One brush per colour for the whole process: a menu is rebuilt on every
/// open and Windows does not free its background.
fn kept() -> std::sync::MutexGuard<'static, std::collections::BTreeSet<usize>> {
    static KEPT: std::sync::Mutex<std::collections::BTreeSet<usize>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
    KEPT.lock().unwrap_or_else(|p| p.into_inner())
}

#[link(name = "user32")]
extern "system" {
    fn GetMenuItemCount(menu: HMENU) -> i32;
    fn GetSubMenu(menu: HMENU, at: i32) -> HMENU;
    fn SetMenuDefaultItem(menu: HMENU, item: u32, by_position: u32) -> i32;
    fn RemoveMenu(menu: HMENU, at: u32, flags: u32) -> i32;
}

/// Takes the first item away with its submenu, unless the script has it.
fn remove_first(menu: HMENU) {
    unsafe {
        let sub = GetSubMenu(menu, 0);
        RemoveMenu(menu, 0, 0x400); // MF_BYPOSITION
        if !sub.is_null() {
            discard(sub);
        }
    }
}

/// `DestroyMenu` for all but the menus whose handle the script asked for.
pub fn discard(menu: HMENU) {
    if menu.is_null() || kept().contains(&(menu as usize)) {
        return;
    }
    while unsafe { GetMenuItemCount(menu) } > 0 {
        remove_first(menu);
    }
    unsafe { DestroyMenu(menu) };
}

fn color_brush(color: u32) -> *mut std::ffi::c_void {
    use std::sync::Mutex;
    static BRUSHES: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());
    let mut brushes = BRUSHES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, brush)) = brushes.iter().find(|(c, _)| *c == color) {
        return *brush as *mut _;
    }
    let brush = unsafe { ark_win::CreateSolidBrush(color) };
    brushes.push((color, brush as usize));
    brush as *mut _
}

/// Icon of the item just appended (the last one of `menu`).
fn set_item_bitmap(menu: HMENU, bitmap: usize) {
    if bitmap == 0 {
        return;
    }
    unsafe {
        let last = ark_win::GetMenuItemCount(menu) - 1;
        let mut info: ark_win::MENUITEMINFOW = std::mem::zeroed();
        info.cb_size = std::mem::size_of::<ark_win::MENUITEMINFOW>() as u32;
        info.f_mask = 0x80; // MIIM_BITMAP
        info.hbmp_item = bitmap as *mut std::ffi::c_void;
        ark_win::SetMenuItemInfoW(menu, last as u32, 1, &info);
    }
}

/// Files Windows reads icons from (by number); anything else is a picture.
fn is_icon_file(path: &str) -> bool {
    let ext = std::path::Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "ico" | "cur" | "ani" | "exe" | "dll" | "icl" | "cpl" | "scr" | "ocx" | "mun")
}

/// A 32bpp premultiplied `HBITMAP` for a menu item, like AHK's
/// `Menu.SetIcon`: icons by number from `.ico`/`.dll`/`.exe`, any other
/// picture (PNG, JPG…) through GDI+. Cached per (file, number, width) for the
/// whole process, so rebuilding a menu on every open loads nothing twice and
/// leaks no GDI handles.
/// `HICON:n`, `HBITMAP:*n`: a picture that the script has.
fn given_handle(text: &str, kind: &str) -> Option<usize> {
    let rest = text.get(..kind.len()).filter(|k| k.eq_ignore_ascii_case(kind)).map(|_| &text[kind.len()..])?;
    rest.trim_start_matches('*').trim().parse().ok()
}

pub fn icon_bitmap(file: &str, number: i32, width: Option<i32>) -> Option<usize> {
    if let Some(icon) = given_handle(file, "hicon:") {
        return unsafe { hicon_bitmap(icon as ark_win::HANDLE, icon_size(icon as ark_win::HANDLE).0) };
    }
    if let Some(bitmap) = given_handle(file, "hbitmap:") {
        return Some(bitmap);
    }
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(String, i32, i32), usize>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (file.to_ascii_lowercase(), number, width.unwrap_or(-1));
    if let Some(&bmp) = cache.lock().ok()?.get(&key) {
        return (bmp != 0).then_some(bmp);
    }
    let bmp = unsafe { load_icon_bitmap(file, number, width) }.unwrap_or(0);
    cache.lock().ok()?.insert(key, bmp);
    (bmp != 0).then_some(bmp)
}

/// What `Menu.Add` puts in its last parameter: the bits to turn on and off, or
/// the word that is wrong. The priority (`P5`) is accepted and does nothing.
pub fn parse_look(options: &str) -> Result<(u32, u32), String> {
    let (mut on, mut off) = (0, 0);
    for raw in options.split_whitespace() {
        let word = raw.trim_start_matches(['+', '-']);
        let bit = match word.to_ascii_lowercase().as_str() {
            "radio" => 0x200,
            "break" => 0x40,
            "barbreak" => 0x20,
            w if w.strip_prefix('p').is_some_and(|n| n.is_empty() || n.parse::<i32>().is_ok()) => continue,
            _ => return Err(word.to_string()),
        };
        if raw.starts_with('-') { off |= bit } else { on |= bit }
    }
    Ok((on, off))
}

/// The `MFT_…` bits of the item added last.
fn set_item_look(menu: HMENU, look: u32) {
    if look == 0 {
        return;
    }
    unsafe {
        let mut info: ark_win::MENUITEMINFOW = std::mem::zeroed();
        info.cb_size = std::mem::size_of::<ark_win::MENUITEMINFOW>() as u32;
        info.f_mask = 0x100; // MIIM_FTYPE
        info.f_type = look;
        ark_win::SetMenuItemInfoW(menu, (ark_win::GetMenuItemCount(menu) - 1) as u32, 1, &info);
    }
}

unsafe fn load_icon_bitmap(file: &str, number: i32, width: Option<i32>) -> Option<usize> {
    let (icon, size) = load_icon(file, number, width)?;
    hicon_bitmap(icon, size)
}

/// Turns an icon into a bitmap with alpha.
unsafe fn hicon_bitmap(icon: ark_win::HANDLE, size: i32) -> Option<usize> {
    let out = dib(size, size, |dc, bits| {
        ark_win::DrawIconEx(dc, 0, 0, icon, size, size, 0, std::ptr::null_mut(), 3); // DI_NORMAL
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        if px.iter().all(|p| p >> 24 == 0) {
            // Icon without alpha: the mask says which pixels are see-through.
            let mask = dib(size, size, |mdc, mbits| {
                ark_win::DrawIconEx(mdc, 0, 0, icon, size, size, 0, std::ptr::null_mut(), 1); // DI_MASK
                let m = std::slice::from_raw_parts(mbits as *const u32, (size * size) as usize);
                for (p, m) in px.iter_mut().zip(m) {
                    *p = if m & 0x00FF_FFFF == 0 { *p | 0xFF00_0000 } else { 0 };
                }
                true
            });
            if let Some(m) = mask {
                ark_win::DeleteObject(m as *mut std::ffi::c_void);
            }
        }
        true
    });
    ark_win::DestroyIcon(icon);
    out
}

/// A picture of any kind as an icon (to destroy), and its size.
pub unsafe fn load_icon(file: &str, number: i32, width: Option<i32>) -> Option<(ark_win::HANDLE, i32)> {
    // Like AHK: every picture becomes an icon that Windows scales and draws.
    Some(if is_icon_file(file) {
        let size = match width {
            None => ark_win::GetSystemMetrics(49), // SM_CXSMICON
            Some(0) => ark_win::GetSystemMetrics(11), // SM_CXICON
            Some(w) => w,
        };
        // AHK: 1 = first icon; a negative number is a resource id.
        let index = if number > 0 { number - 1 } else { number };
        let wide: Vec<u16> = file.utf16().chain(std::iter::once(0)).collect();
        let mut icon: ark_win::HANDLE = std::ptr::null_mut();
        let mut id = 0u32;
        let n = ark_win::PrivateExtractIconsW(wide.as_ptr(), index, size, size, &mut icon, &mut id, 1, 0);
        if n == 0 || n == u32::MAX || icon.is_null() {
            return None;
        }
        (icon, size)
    } else {
        let image = ark_win::gdiplus::Image::from_file(file)?;
        let size = match width {
            None => ark_win::GetSystemMetrics(49),
            Some(0) => image.size()?.0 as i32,
            Some(w) => w,
        };
        (image.to_hicon()?, size)
    })
}

/// `LoadPicture`: the handle (0: it could not) and its kind (0 bitmap, 1 icon,
/// 2 cursor). `None` in a size: not told; `-1`: in proportion to the other.
pub fn load_picture(file: &str, number: Option<i32>, w: Option<i32>, h: Option<i32>, bitmap: bool) -> (usize, i64) {
    #[link(name = "user32")]
    extern "system" {
        fn CopyImage(image: ark_win::HANDLE, kind: u32, cx: i32, cy: i32, flags: u32) -> ark_win::HANDLE;
    }
    if file.is_empty() {
        return (0, -1);
    }
    let (w, h) = match (w, h) {
        (None, None) => (0, 0),
        (w, h) => (w.unwrap_or(-1), h.unwrap_or(-1)),
    };
    let wide = ark_win::wide(file);
    let lower = file.to_ascii_lowercase();
    unsafe {
        if is_icon_file(file) || number.is_some() {
            let kind = if lower.ends_with(".cur") || lower.ends_with(".ani") { 2 } else { 1 };
            // -1 is as the other. 0, what the icon has: the one that fits the width.
            let (w, h) = (if w == -1 { h } else { w }.max(0), if h == -1 { w } else { h }.max(0));
            let side = if w > 0 { w } else { h };
            let single = [".ico", ".cur", ".ani"].iter().any(|e| lower.ends_with(e));
            let icon = if single && number.unwrap_or(1) == 1 {
                ark_win::LoadImageW(std::ptr::null_mut(), wide.as_ptr(), kind, w, h, 0x10)
            } else if w != h {
                let own = own_side(&wide, number.unwrap_or(1), w);
                let (mut icon, mut id): (ark_win::HANDLE, u32) = (std::ptr::null_mut(), 0);
                let n = number.unwrap_or(1);
                let index = if n > 0 { n - 1 } else { n };
                ark_win::PrivateExtractIconsW(wide.as_ptr(), index, if w > 0 { w } else { own }, if h > 0 { h } else { own }, &mut icon, &mut id, 1, 0);
                icon
            } else {
                load_icon(file, number.unwrap_or(1), Some(side)).map_or(std::ptr::null_mut(), |i| i.0)
            };
            if icon.is_null() || !bitmap {
                return (icon as usize, kind as i64);
            }
            let side = if side > 0 { side } else { icon_size(icon).0 };
            let out = hicon_bitmap(icon, side).unwrap_or(0);
            return (out, 0);
        }
        let Some(image) = ark_win::gdiplus::Image::from_file(file) else { return (0, 0) };
        let Some(made) = image.to_hbitmap() else { return (0, 0) };
        let (iw, ih) = image.size().map_or((1, 1), |(a, b)| (a.max(1) as i32, b.max(1) as i32));
        let scale = |side: i32, of: i32, by: i32| (side as f64 * of as f64 / by as f64).round().max(1.0) as i32;
        let (w, h) = match (w, h) {
            (-1, h) if h > 0 => (scale(h, iw, ih), h),
            (w, -1) if w > 0 => (w, scale(w, ih, iw)),
            (w, h) => (if w > 0 { w } else { iw }, if h > 0 { h } else { ih }),
        };
        if (w, h) == (iw, ih) {
            return (made as usize, 0);
        }
        // LR_COPYDELETEORG | LR_CREATEDIBSECTION
        (CopyImage(made, 0, w, h, 0x8 | 0x2000) as usize, 0)
    }
}

/// How wide is the image of an icon of a program for a control `want` wide: the
/// smallest one that is not less, or the biggest.
unsafe fn own_side(file: &[u16], number: i32, want: i32) -> i32 {
    type Each = unsafe extern "system" fn(ark_win::HANDLE, *const u16, *const u16, isize) -> i32;
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(file: *const u16, reserved: ark_win::HANDLE, flags: u32) -> ark_win::HANDLE;
        fn EnumResourceNamesW(module: ark_win::HANDLE, kind: *const u16, each: Each, data: isize) -> i32;
        fn FindResourceW(module: ark_win::HANDLE, name: *const u16, kind: *const u16) -> ark_win::HANDLE;
        fn LoadResource(module: ark_win::HANDLE, resource: ark_win::HANDLE) -> ark_win::HANDLE;
        fn LockResource(resource: ark_win::HANDLE) -> *const u8;
        fn SizeofResource(module: ark_win::HANDLE, resource: ark_win::HANDLE) -> u32;
    }
    struct Search {
        left: i32,
        group: ark_win::HANDLE,
    }
    unsafe extern "system" fn each(module: ark_win::HANDLE, kind: *const u16, name: *const u16, data: isize) -> i32 {
        let search = &mut *(data as *mut Search);
        search.left -= 1;
        if search.left == 0 {
            search.group = FindResourceW(module, name, kind);
        }
        (search.left > 0) as i32
    }
    let want = if want > 0 { want } else { ark_win::GetSystemMetrics(11) }; // SM_CXICON
    let module = LoadLibraryExW(file.as_ptr(), std::ptr::null_mut(), 2); // LOAD_LIBRARY_AS_DATAFILE
    if module.is_null() {
        return want;
    }
    let kind = 14 as *const u16; // RT_GROUP_ICON
    let mut search = Search { left: number, group: std::ptr::null_mut() };
    if number > 0 {
        EnumResourceNamesW(module, kind, each, &mut search as *mut Search as isize);
    } else {
        search.group = FindResourceW(module, -number as usize as *const u16, kind);
    }
    let data = if search.group.is_null() { std::ptr::null() } else { LockResource(LoadResource(module, search.group)) };
    let mut sides = Vec::new();
    if !data.is_null() {
        let bytes = std::slice::from_raw_parts(data, SizeofResource(module, search.group) as usize);
        // A header of 6 bytes, and 14 for each image: the first is its width, 0 for 256.
        sides = bytes.get(6..).unwrap_or(&[]).chunks_exact(14).map(|e| if e[0] == 0 { 256 } else { e[0] as i32 }).collect();
    }
    ark_win::FreeLibrary(module);
    let fits = sides.iter().copied().filter(|n| *n >= want).min();
    fits.or(sides.iter().copied().max()).unwrap_or(want)
}

/// Size of a bitmap (kind 0) or an icon.
pub fn image_size(image: usize, kind: i64) -> (i32, i32) {
    #[repr(C)]
    #[derive(Default)]
    struct Bitmap {
        kind: i32,
        width: i32,
        height: i32,
        stride: i32,
        planes_bpp: u32,
        bits: usize,
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn GetObjectW(h: ark_win::HANDLE, size: i32, out: *mut Bitmap) -> i32;
    }
    unsafe {
        if kind != 0 {
            return icon_size(image as ark_win::HANDLE);
        }
        let mut bm = Bitmap::default();
        GetObjectW(image as ark_win::HANDLE, std::mem::size_of::<Bitmap>() as i32, &mut bm);
        (bm.width, bm.height.abs())
    }
}

/// How wide and high an icon is.
unsafe fn icon_size(icon: ark_win::HANDLE) -> (i32, i32) {
    #[repr(C)]
    struct IconInfo {
        icon: i32,
        x: u32,
        y: u32,
        mask: ark_win::HANDLE,
        color: ark_win::HANDLE,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Bitmap {
        kind: i32,
        width: i32,
        height: i32,
        stride: i32,
        planes_bpp: u32,
        bits: usize,
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetIconInfo(icon: ark_win::HANDLE, info: *mut IconInfo) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn GetObjectW(h: ark_win::HANDLE, size: i32, out: *mut Bitmap) -> i32;
    }
    let mut info = IconInfo { icon: 0, x: 0, y: 0, mask: std::ptr::null_mut(), color: std::ptr::null_mut() };
    if GetIconInfo(icon, &mut info) == 0 {
        return (32, 32);
    }
    let mut bm = Bitmap::default();
    GetObjectW(info.mask, std::mem::size_of::<Bitmap>() as i32, &mut bm);
    ark_win::DeleteObject(info.mask);
    ark_win::DeleteObject(info.color);
    // Without colours the mask holds two images.
    (bm.width.max(1), if info.color.is_null() { bm.height / 2 } else { bm.height }.max(1))
}

/// A zeroed top-down 32bpp DIB section, drawn by `paint` (given a memory DC
/// with it selected and its bits). Returns the `HBITMAP`.
unsafe fn dib(w: i32, h: i32, paint: impl FnOnce(ark_win::HDC, *mut std::ffi::c_void) -> bool) -> Option<usize> {
    let header = ark_win::BITMAPINFOHEADER {
        size: std::mem::size_of::<ark_win::BITMAPINFOHEADER>() as u32,
        width: w,
        height: -h,
        planes: 1,
        bit_count: 32,
        compression: 0,
        size_image: 0,
        x_ppm: 0,
        y_ppm: 0,
        clr_used: 0,
        clr_important: 0,
    };
    let mut bits = std::ptr::null_mut();
    let bmp = ark_win::CreateDIBSection(std::ptr::null_mut(), &header, 0, &mut bits, std::ptr::null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        return None;
    }
    let dc = ark_win::CreateCompatibleDC(std::ptr::null_mut());
    let old = ark_win::SelectObject(dc, bmp);
    let ok = paint(dc, bits);
    ark_win::SelectObject(dc, old);
    ark_win::DeleteDC(dc);
    if !ok {
        ark_win::DeleteObject(bmp);
        return None;
    }
    Some(bmp as usize)
}

fn append(menu: HMENU, flags: u32, id: usize, text: &str) {
    let wide: Vec<u16> = text.utf16().chain(std::iter::once(0)).collect();
    unsafe {
        AppendMenuW(menu, flags, id, wide.as_ptr());
    }
}

/// Muestra un menú y devuelve el `id` del ítem elegido (`None` si se cerró sin
/// elegir). `x`/`y` en coordenadas de pantalla; si se omiten, se usa la
/// posición del cursor.
///
/// `TrackPopupMenu` entra en su propio bucle modal (atiende él los mensajes),
/// así que se puede llamar desde el hilo del intérprete. Antes de abrirlo hay
/// que traer la ventana a primer plano: sin eso el menú se queda abierto al
/// hacer clic fuera (una rareza clásica de Win32).
///
/// `gui`: ventana del script que está adelante. El menú se abre en el hilo de
/// esa ventana y le pertenece, como en cualquier programa: así Windows le da el
/// teclado y lo cierra bien con un clic en cualquier lado.
pub fn show(model: &MenuModel, x: Option<i32>, y: Option<i32>, gui: Option<HWND>) -> Option<u32> {
    let (px, py) = match (x, y) {
        (Some(x), Some(y)) => (x, y),
        _ => {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut pt) };
            (pt.x, pt.y)
        }
    };
    let Some(gui) = gui else {
        return show_at(model, px, py);
    };
    // `SendMessageW` espera a que el menú se cierre (o a que la ventana
    // desaparezca, y entonces da 0), así que `model` sigue vivo.
    let id = unsafe { SendMessageW(gui, WM_SHOW_MENU, model as *const MenuModel as usize, pack_point(px, py)) };
    (id != 0).then_some(id as u32)
}

/// Pide a una ventana del script que abra un menú: ver [`show`].
pub(crate) const WM_SHOW_MENU: u32 = 0x0401;

fn pack_point(x: i32, y: i32) -> isize {
    ((y as u16 as u32) << 16 | x as u16 as u32) as i32 as isize
}

fn unpack_point(lparam: isize) -> (i32, i32) {
    (lparam as u16 as i16 as i32, (lparam >> 16) as u16 as i16 as i32)
}

/// Atiende [`WM_SHOW_MENU`] en el hilo de la ventana `hwnd`.
///
/// # Safety
/// `wparam` tiene que ser el `&MenuModel` que manda [`show`].
pub(crate) unsafe fn on_show_menu(hwnd: HWND, wparam: usize, lparam: isize) -> isize {
    let model = &*(wparam as *const MenuModel);
    let (x, y) = unpack_point(lparam);
    SetForegroundWindow(hwnd);
    track(model, x, y, hwnd).map_or(0, |id| id as isize)
}

/// Ventana dueña de un menú. `TrackPopupMenu` exige una del **mismo hilo**: el
/// intérprete no tiene ninguna (las del script viven en otro hilo) y con
/// `NULL` no abre nada, así que se crea una invisible mientras dura el menú.
struct MenuOwner {
    hwnd: HWND,
    /// Solo si la ventana es nuestra: la que hay que volver a activar.
    previous: Option<HWND>,
}

impl MenuOwner {
    fn new() -> Self {
        unsafe {
            let active = GetActiveWindow();
            if !active.is_null()
                && GetWindowThreadProcessId(active, std::ptr::null_mut()) == GetCurrentThreadId()
            {
                return MenuOwner { hwnd: active, previous: None };
            }
            let previous = GetForegroundWindow();
            let class = ark_win::wide("STATIC");
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            // Sin esto el menú no recibe el teclado ni se cierra al hacer clic
            // fuera (rareza clásica de `TrackPopupMenu`).
            SetForegroundWindow(hwnd);
            MenuOwner { hwnd, previous: Some(previous) }
        }
    }
}

impl Drop for MenuOwner {
    fn drop(&mut self) {
        if let Some(previous) = self.previous {
            unsafe {
                // Si el clic que cerró el menú activó otra ventana, queda esa.
                if GetForegroundWindow() == self.hwnd {
                    SetForegroundWindow(previous);
                }
                DestroyWindow(self.hwnd);
            }
        }
    }
}

/// Opens a popup at an explicit screen position and returns its selected item
/// id. Used by ARK's custom title bar to open a `MenuBar` submenu under its
/// label; regular `Menu.Show()` delegates here after reading the cursor.
pub fn show_at(model: &MenuModel, px: i32, py: i32) -> Option<u32> {
    let owner = MenuOwner::new();
    track(model, px, py, owner.hwnd)
}

/// `owner` tiene que ser una ventana de este mismo hilo.
fn track(model: &MenuModel, px: i32, py: i32, owner: HWND) -> Option<u32> {
    let menu = model.build()?;
    let cmd = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            px,
            py,
            0,
            owner,
            std::ptr::null(),
        )
    };
    discard(menu);
    if cmd == 0 {
        None
    } else {
        Some(cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_position_keeps_negative_coordinates() {
        // Un monitor a la izquierda o arriba del principal.
        for p in [(0, 0), (1887, 61), (-1920, 5), (30, -700), (-1, -1)] {
            assert_eq!(unpack_point(pack_point(p.0, p.1)), p);
        }
    }

    #[test]
    fn ids_are_stable_and_deletion_does_not_renumber() {
        let mut m = MenuModel::new();
        let a = m.add("Abrir", MenuKind::Command);
        let b = m.add("Cerrar", MenuKind::Command);
        assert_ne!(a, b);
        assert_eq!(m.delete(Some("Abrir")), 1);
        let c = m.add("Salir", MenuKind::Command);
        assert!(c > b, "el id nuevo no reutiliza el hueco");
        assert_eq!(m.count(), 2);
    }

    #[test]
    fn names_match_case_insensitively_and_rename_works() {
        let mut m = MenuModel::new();
        m.add("Abrir", MenuKind::Command);
        assert!(m.find("abrir").is_some());
        assert!(m.rename("ABRIR", "Open"));
        assert!(m.find("Open").is_some());
        assert!(!m.rename("no existe", "x"));
        // By position, and never the separators for an empty name.
        assert_eq!(m.position("1&"), Some(0));
        assert_eq!((m.position("0&"), m.position("99&"), m.position("")), (None, None, None));
        assert!(m.set_icon("open", Some("a.ico"), 1, None));
        assert_eq!(m.find("open").unwrap().icon.as_deref(), Some("a.ico"));
    }

    #[test]
    fn separators_do_not_count_but_stay_in_order() {
        let mut m = MenuModel::new();
        m.add("A", MenuKind::Command);
        m.add("", MenuKind::Separator);
        m.add("B", MenuKind::Command);
        assert_eq!(m.items.len(), 3);
        assert_eq!(m.count(), 2);
        assert!(matches!(m.items[1].kind, MenuKind::Separator));
    }

    /// Un `HMENU` real: si Win32 devuelve un puntero, el árbol se construyó.
    #[test]
    fn build_produces_a_real_menu_handle() {
        let mut m = MenuModel::new();
        m.add("A", MenuKind::Command);
        let mut sub = MenuModel::new();
        sub.add("B", MenuKind::Command);
        m.add("Sub", MenuKind::Sub(Box::new(sub)));
        m.add("", MenuKind::Separator);
        let h = m.build().expect("HMENU");
        assert!(!h.is_null());
        unsafe { DestroyMenu(h) };
    }

    /// Una barra (`CreateMenu`) también produce un `HMENU` válido y preserva los
    /// ítems de primer nivel (incluido un submenú popup anidado).
    #[test]
    fn build_bar_produces_a_real_menu_handle() {
        let mut m = MenuModel::new();
        m.add("Archivo", MenuKind::Command);
        let mut sub = MenuModel::new();
        sub.add("Salir", MenuKind::Command);
        m.add("Ayuda", MenuKind::Sub(Box::new(sub)));
        let h = m.build_bar().expect("HMENU de barra");
        assert!(!h.is_null());
        unsafe { DestroyMenu(h) };
    }
}
