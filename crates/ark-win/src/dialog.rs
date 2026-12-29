//! Diálogos nativos de archivo y carpeta (punto P-04 del informe).
//!
//! Se apoyan en las API clásicas —`GetOpenFileNameW`/`GetSaveFileNameW` y
//! `SHBrowseForFolderW`— en vez de `IFileDialog`: no hacen falta crates, no hay
//! que montar COM a mano y el aspecto es el mismo que el de AHK v2.
//!
//! Todo es bloqueante y modal: lo llama el hilo del script, igual que `MsgBox`.
//! Quien no quiera que se abra nada (arneses, CI, `--no-dialog`) debe ni
//! llamarlo; eso se decide en `ark-runtime`, no aquí.

use std::path::Path;

use crate::*;

/// What `FileSelect` asks for.
#[derive(Default)]
pub struct FileDialogOptions<'a> {
    /// The window that waits for it, or null.
    pub owner: Option<HWND>,
    /// `S`, `M` or `D`; 0 for none.
    pub kind: u8,
    /// The numbers of AHK: 1 the file must exist, 2 the folder must, 8 asks
    /// before a new file, 16 before replacing one, 32 gives shortcuts as they are.
    pub flags: i64,
    /// Where it starts: a folder, or one with the name of a file.
    pub initial: &'a str,
    pub title: &'a str,
    /// `Text (*.txt; *.log)`; `All Files (*.*)` is always there.
    pub filter: &'a str,
}

type Object = *mut c_void;

/// The function `at` of a COM object.
unsafe fn method<F: Copy>(object: Object, at: usize) -> F {
    std::mem::transmute_copy(&*(*(object as *const *const *const c_void)).add(at))
}

unsafe fn release(object: Object) {
    method::<unsafe extern "system" fn(Object) -> u32>(object, 2)(object);
}

/// `IShellItem::GetDisplayName` of a file.
unsafe fn item_path(item: Object) -> Option<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    let get: unsafe extern "system" fn(Object, u32, *mut *mut u16) -> i32 = method(item, 5);
    if get(item, 0x8005_8000, &mut text) < 0 || text.is_null() {
        return None; // SIGDN_FILESYSPATH
    }
    let len = (0..).take_while(|i| *text.add(*i) != 0).count();
    let path = crate::from_utf16(std::slice::from_raw_parts(text, len));
    CoTaskMemFree(text as _);
    Some(path)
}

/// Shows the dialog of files (`IFileDialog`, as AHK v2). Empty: cancelled.
pub fn file_dialog(o: &FileDialogOptions<'_>) -> Result<Vec<String>, String> {
    use crate::com::{CoCreateInstance, Guid};
    #[link(name = "shell32")]
    extern "system" {
        fn SHCreateItemFromParsingName(path: *const u16, context: Object, iid: *const Guid, out: *mut Object) -> i32;
    }
    const OPEN: Guid = Guid(0xDC1C5A9C, 0xE88A, 0x4DDE, [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7]);
    const SAVE: Guid = Guid(0xC0B4E2F3, 0xBA21, 0x4773, [0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B]);
    const IID_OPEN: Guid = Guid(0xD57C7288, 0xD4AD, 0x4768, [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60]);
    const IID_DIALOG: Guid = Guid(0x42F85136, 0xDB7E, 0x439C, [0x85, 0xF1, 0xE4, 0x07, 0x5D, 0x13, 0x5F, 0xC8]);
    const IID_ITEM: Guid = Guid(0x43826D1E, 0xE718, 0x42EE, [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);
    type Text = unsafe extern "system" fn(Object, *const u16) -> i32;
    type Take = unsafe extern "system" fn(Object, Object) -> i32;
    type Give = unsafe extern "system" fn(Object, *mut Object) -> i32;

    let has = |bit: i64| o.flags & bit != 0;
    let save = o.kind == b'S' || has(16) && !has(8);
    let mut options = 0x8 | 0x40; // FOS_NOCHANGEDIR, FOS_FORCEFILESYSTEM
    for (on, bit) in [
        (o.kind == b'D', 0x20),    // FOS_PICKFOLDERS
        (o.kind == b'M', 0x200),   // FOS_ALLOWMULTISELECT
        (has(1), 0x1000),          // FOS_FILEMUSTEXIST
        (has(2), 0x800),           // FOS_PATHMUSTEXIST
        (has(8), 0x2000),          // FOS_CREATEPROMPT
        (has(16), 0x2),            // FOS_OVERWRITEPROMPT
        (has(32), 0x10_0000),      // FOS_NODEREFERENCELINKS
    ] {
        options |= if on { bit } else { 0 };
    }
    unsafe {
        let com = CoInitializeEx(std::ptr::null_mut(), 2);
        let mut dialog: Object = std::ptr::null_mut();
        let made = CoCreateInstance(if save { &SAVE } else { &OPEN }, std::ptr::null_mut(), 1, if save { &IID_DIALOG } else { &IID_OPEN }, &mut dialog);
        if made < 0 || dialog.is_null() {
            return Err(format!("(0x{:08X})", made));
        }
        method::<unsafe extern "system" fn(Object, u32) -> i32>(dialog, 9)(dialog, options);
        method::<Text>(dialog, 17)(dialog, wide(o.title).as_ptr());
        if o.kind != b'D' {
            // From the parenthesis, without spaces; all of it if there is none.
            let pattern = match o.filter.split_once('(') {
                Some((_, p)) => p.rsplit_once(')').map_or(p, |(p, _)| p).replace(' ', ""),
                None => o.filter.to_string(),
            };
            let texts = [o.filter, &pattern, "All Files (*.*)", "*.*"].map(wide);
            let list = [0, 1, 2, 3].map(|i| texts[i].as_ptr());
            let skip = if o.filter.is_empty() { 2 } else { 0 };
            let set: unsafe extern "system" fn(Object, u32, *const *const u16) -> i32 = method(dialog, 4);
            set(dialog, (4 - skip) as u32 / 2, list[skip..].as_ptr());
        }
        let is_dir = Path::new(o.initial).is_dir();
        let (dir, name) = if is_dir { (o.initial, "") } else { o.initial.rsplit_once('\\').unwrap_or(("", o.initial)) };
        if !dir.is_empty() {
            let mut item: Object = std::ptr::null_mut();
            let dir = dir_text(Path::new(&format!("{dir}\\")));
            if SHCreateItemFromParsingName(wide(&dir).as_ptr(), std::ptr::null_mut(), &IID_ITEM, &mut item) >= 0 {
                method::<Take>(dialog, 12)(dialog, item);
                release(item);
            }
        }
        if !name.is_empty() {
            method::<Text>(dialog, 15)(dialog, wide(name).as_ptr());
        }
        let mut paths = Vec::new();
        if method::<Take>(dialog, 3)(dialog, o.owner.unwrap_or(std::ptr::null_mut())) >= 0 {
            let mut got: Object = std::ptr::null_mut();
            if save {
                if method::<Give>(dialog, 20)(dialog, &mut got) >= 0 {
                    paths.extend(item_path(got));
                    release(got);
                }
            } else if method::<Give>(dialog, 27)(dialog, &mut got) >= 0 {
                let mut count = 0u32;
                method::<unsafe extern "system" fn(Object, *mut u32) -> i32>(got, 7)(got, &mut count);
                for i in 0..count {
                    let mut item: Object = std::ptr::null_mut();
                    if method::<unsafe extern "system" fn(Object, u32, *mut Object) -> i32>(got, 8)(got, i, &mut item) >= 0 {
                        paths.extend(item_path(item));
                        release(item);
                    }
                }
                release(got);
            }
        }
        release(dialog);
        if com >= 0 {
            CoUninitialize();
        }
        Ok(paths)
    }
}

/// Texto de una carpeta para el diálogo.
///
/// Windows **ignora en silencio** ese parámetro si la ruta no está resuelta: un
/// `C:\repo\tools/../examples` (barras normales y `..`) hace que el diálogo se
/// abra en Documentos. Por eso se canonicaliza y se quita el prefijo `\\?\`.
fn dir_text(p: &Path) -> String {
    let raw = p.to_string_lossy().replace('/', "\\");
    match std::fs::canonicalize(&raw) {
        Ok(full) => {
            let text = full.to_string_lossy().to_string();
            match text.strip_prefix(r"\\?\") {
                Some(rest) => rest.to_string(),
                None => text,
            }
        }
        Err(_) => raw,
    }
}

/// Callback de `SHBrowseForFolderW`: en cuanto el diálogo existe, se le dice en
/// qué carpeta empezar (`BFFM_SETSELECTIONW`). Sin esto el diálogo clásico
/// ignora la carpeta inicial, porque no tiene parámetro para ella.
unsafe extern "system" fn browse_cb(hwnd: HWND, msg: UINT, _lp: LPARAM, data: LPARAM) -> i32 {
    if msg == BFFM_INITIALIZED && data != 0 {
        browse_set_selection(hwnd, data);
    }
    0
}

/// `Ok(None)` = el usuario canceló.
///
/// `initial` is where it starts, and nothing above it can be reached unless it
/// begins with `*`. `options`: 1 adds the button for a new folder, 2 a box to
/// type in, and 4 asks for the old look.
pub fn folder_dialog(owner: HWND, title: &str, initial: &str, options: i64) -> Result<Option<String>, String> {
    // `BIF_NEWDIALOGSTYLE` necesita COM en el hilo; si ya estaba inicializado
    // (`S_FALSE`) también hay que soltarlo al salir.
    let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 2) };
    let release = hr == 0 || hr == 1;

    let (top, initial) = match initial.strip_prefix('*') {
        Some(rest) => ("", rest),
        None => (initial, ""),
    };
    let mut root = std::ptr::null_mut();
    if !top.is_empty() {
        let path = wide(&dir_text(Path::new(top)));
        unsafe { SHParseDisplayName(path.as_ptr(), std::ptr::null_mut(), &mut root, 0, std::ptr::null_mut()) };
    }
    let mut display = vec![0u16; 260];
    let title_w = wide(title);
    let initial_w = if initial.is_empty() {
        Vec::new()
    } else {
        // Misma trampa que en `lpstrInitialDir`: `BFFM_SETSELECTIONW` ignora
        // una ruta sin resolver y el diálogo se queda en la carpeta por defecto.
        wide(&dir_text(Path::new(initial)))
    };

    let mut bi = BrowseInfoW {
        hwndOwner: owner,
        pidlRoot: root,
        pszDisplayName: display.as_mut_ptr(),
        lpszTitle: title_w.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS
            | if options & 4 == 0 { BIF_NEWDIALOGSTYLE } else { 0 }
            | if options & 2 != 0 { 0x10 } else { 0 }  // BIF_EDITBOX
            | if options & 1 == 0 { 0x200 } else { 0 }, // BIF_NONEWFOLDERBUTTON
        lpfn: Some(browse_cb),
        lParam: if initial_w.is_empty() {
            0
        } else {
            initial_w.as_ptr() as LPARAM
        },
        iImage: 0,
    };

    let pidl = unsafe { SHBrowseForFolderW(&mut bi) };
    if !root.is_null() {
        unsafe { CoTaskMemFree(root) };
    }
    let result = if pidl.is_null() {
        Ok(None)
    } else {
        let mut path = vec![0u16; 1024];
        let ok = unsafe { SHGetPathFromIDListW(pidl, path.as_mut_ptr()) };
        unsafe { CoTaskMemFree(pidl) };
        if ok == 0 {
            Ok(None)
        } else {
            let end = path.iter().position(|&c| c == 0).unwrap_or(0);
            Ok(Some(crate::from_utf16(&path[..end])))
        }
    };

    if release {
        unsafe { CoUninitialize() };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorref_roundtrips_argb_channels() {
        let argb = 0x8011_2233;
        assert_eq!(colorref(argb), 0x0033_2211);
        assert_eq!(argb_from_colorref(colorref(argb), 0x80), argb);
    }
}

// ---------------------------------------------------------------------------
// Selector de color nativo
// ---------------------------------------------------------------------------

const CC_RGBINIT: u32 = 0x0000_0001;
const CC_FULLOPEN: u32 = 0x0000_0002;
const CC_ANYCOLOR: u32 = 0x0000_0100;

#[repr(C)]
struct ChooseColorW {
    l_struct_size: u32,
    hwnd_owner: HWND,
    h_instance: *mut std::ffi::c_void,
    rgb_result: u32,
    custom_colors: *mut u32,
    flags: u32,
    cust_data: isize,
    hook: *mut std::ffi::c_void,
    template_name: *const u16,
}

#[link(name = "comdlg32")]
extern "system" {
    fn ChooseColorW(choose: *mut ChooseColorW) -> BOOL;
}

/// Abre el selector de color de Windows. Devuelve el color elegido conservando
/// el alfa de `initial` (el diálogo solo edita RGB).
pub fn choose_color(owner: HWND, initial: u32) -> Option<u32> {
    let mut custom = [0u32; 16];
    let alpha = (initial >> 24) & 0xFF;
    let mut choose = ChooseColorW {
        l_struct_size: std::mem::size_of::<ChooseColorW>() as u32,
        hwnd_owner: owner,
        h_instance: std::ptr::null_mut(),
        rgb_result: colorref(initial),
        custom_colors: custom.as_mut_ptr(),
        flags: CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR,
        cust_data: 0,
        hook: std::ptr::null_mut(),
        template_name: std::ptr::null(),
    };
    let ok = unsafe { ChooseColorW(&mut choose) };
    if ok == 0 {
        None
    } else {
        Some(argb_from_colorref(choose.rgb_result, alpha as u8))
    }
}

fn colorref(argb: u32) -> u32 {
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    r | (g << 8) | (b << 16)
}

fn argb_from_colorref(colorref: u32, alpha: u8) -> u32 {
    let r = colorref & 0xFF;
    let g = (colorref >> 8) & 0xFF;
    let b = (colorref >> 16) & 0xFF;
    (u32::from(alpha) << 24) | (r << 16) | (g << 8) | b
}
