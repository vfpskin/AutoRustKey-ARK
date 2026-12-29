//! UI Automation: los controles de otros programas (campos, botones, listas)
//! por nombre y tipo, sin coordenadas. Cliente propio de `IUIAutomation`
//! (Windows 7 en adelante), sin crates externos.
//!
//! Un proceso de integridad baja (los `.exe` de `target\` en el sandbox) ve las
//! ventanas pero no los controles de adentro.

use crate::Utf16;
use crate::com::{
    check, method, release, retry, start_com, CoCreateInstance, ComError, ComValue, Guid, Ptr,
    SysAllocStringLen, SysFreeString, Variant, VT_EMPTY,
};
use crate::{HWND, POINT, RECT};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const CLSID_UIA: Guid = Guid(0xff48dba4, 0x60ef, 0x4201, [0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef, 0x59, 0x4e]);
/// El de Windows 8 en adelante: si una ventana no contesta, da error a los
/// pocos segundos. El otro espera para siempre (menús del Explorador de
/// Windows 11, `PopupWindowSiteBridge`).
const CLSID_UIA8: Guid = Guid(0xe22ad333, 0xb25f, 0x460c, [0x83, 0xd0, 0x05, 0x81, 0x10, 0x73, 0x95, 0xc9]);
const IID_UIA: Guid = Guid(0x30cbe57d, 0xd9d0, 0x452a, [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee]);

pub const SCOPE_CHILDREN: i32 = 2;
pub const SCOPE_DESCENDANTS: i32 = 4;

pub const PROP_TYPE: i32 = 30003;
pub const PROP_NAME: i32 = 30005;
pub const PROP_FOCUSED: i32 = 30008;
pub const PROP_ENABLED: i32 = 30010;
pub const PROP_AUTOMATION_ID: i32 = 30011;
pub const PROP_CLASS: i32 = 30012;
pub const PROP_PASSWORD: i32 = 30019;
const PROP_HWND: i32 = 30020;
pub const PROP_OFFSCREEN: i32 = 30022;
const PROP_VALUE: i32 = 30045;
const PROP_LEGACY_VALUE: i32 = 30093;
const PROP_LEGACY_STATE: i32 = 30096;
/// Lo que se usa para buscar: `find_all` lo trae junto con los elementos.
const CACHED: [i32; 4] = [PROP_TYPE, PROP_NAME, PROP_AUTOMATION_ID, PROP_CLASS];

const PATTERN_INVOKE: i32 = 10000;
const PATTERN_VALUE: i32 = 10002;
const PATTERN_EXPAND: i32 = 10005;
const PATTERN_SELECTION_ITEM: i32 = 10010;
const PATTERN_TOGGLE: i32 = 10015;
const PATTERN_LEGACY: i32 = 10018;

/// Tipos de control, en el orden de sus números: 50000 es `Button`.
pub const TYPES: [&str; 41] = [
    "Button", "Calendar", "CheckBox", "ComboBox", "Edit", "Hyperlink", "Image", "ListItem", "List",
    "Menu", "MenuBar", "MenuItem", "ProgressBar", "RadioButton", "ScrollBar", "Slider", "Spinner",
    "StatusBar", "Tab", "TabItem", "Text", "ToolBar", "ToolTip", "Tree", "TreeItem", "Custom",
    "Group", "Thumb", "DataGrid", "DataItem", "Document", "SplitButton", "Window", "Pane", "Header",
    "HeaderItem", "Table", "TitleBar", "Separator", "SemanticZoom", "AppBar",
];

/// Llama al método `$i` de la tabla virtual de `$p`.
macro_rules! call {
    ($p:expr, $i:expr $(, $t:ty = $v:expr)*) => {{
        let f: unsafe extern "system" fn(Ptr $(, $t)*) -> i32 = std::mem::transmute(method($p, $i));
        f($p $(, $v)*)
    }};
}

/// Puntero COM con su referencia: se libera al soltarlo.
struct Com(Ptr);

impl Com {
    fn new(p: Ptr) -> Option<Com> {
        // Con `then_some` se armaría (y liberaría) un `Com` nulo.
        (!p.is_null()).then(|| Com(p))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

fn fail(message: impl Into<String>) -> ComError {
    ComError { code: 0, message: message.into() }
}

/// Programas que no siguen las reglas: un archivo local, si existe, los atiende
/// antes que el camino normal (ver `build.rs`).
#[cfg(ark_uia_local)]
#[path = "../../../privado/uia_local.rs"]
mod local;

/// Para leer o buscar: si el otro programa está ocupado, insiste.
fn patient(mut f: impl FnMut() -> i32) -> i32 {
    let mut hr = 0;
    for _ in 0..3 {
        hr = retry(&mut f);
        if hr != UIA_E_TIMEOUT {
            break;
        }
    }
    hr
}

const UIA_E_TIMEOUT: i32 = 0x8013_1505_u32 as i32;

/// Los códigos propios de UI Automation, que Windows traduce a otra cosa.
fn ok(hr: i32) -> Result<(), ComError> {
    match hr as u32 {
        0x8004_0200 => Err(fail("the control is disabled")),
        0x8013_1505 | 0x8007_05b4 => Err(fail("the program is not responding")),
        0x8004_0201 => Err(fail("the element no longer exists")),
        _ => check(hr),
    }
}

/// El objeto `IUIAutomation`, único en el proceso.
fn automation() -> Result<Ptr, ComError> {
    static OBJECT: OnceLock<Result<usize, i32>> = OnceLock::new();
    let made = OBJECT.get_or_init(|| {
        start_com();
        let mut p = std::ptr::null_mut();
        let mut create = |class| unsafe { CoCreateInstance(class, std::ptr::null_mut(), 1, &IID_UIA, &mut p) };
        let mut hr = create(&CLSID_UIA8);
        if hr < 0 {
            hr = create(&CLSID_UIA); // Windows 7
        }
        if hr < 0 { Err(hr) } else { Ok(p as usize) }
    });
    made.map(|p| p as Ptr).map_err(ComError::new)
}

/// Un elemento de la pantalla: ventana, botón, campo, fila…
pub struct Element(Com);

// Todos los hilos que lo usan están en el MTA (ver `com`).
unsafe impl Send for Element {}
unsafe impl Sync for Element {}

impl std::fmt::Debug for Element {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Element({:p})", self.0 .0)
    }
}

fn element(p: Ptr) -> Result<Element, ComError> {
    Com::new(p).map(Element).ok_or_else(|| fail("no element there"))
}

pub fn root() -> Result<Element, ComError> {
    let mut p = std::ptr::null_mut();
    ok(unsafe { call!(automation()?, 5, *mut Ptr = &mut p) })?;
    element(p)
}

pub fn from_handle(hwnd: HWND) -> Result<Element, ComError> {
    let mut p = std::ptr::null_mut();
    let uia = automation()?;
    ok(patient(|| unsafe { call!(uia, 6, HWND = hwnd, *mut Ptr = &mut p) }))?;
    element(p)
}

pub fn from_point(x: i32, y: i32) -> Result<Element, ComError> {
    let mut p = std::ptr::null_mut();
    ok(unsafe { call!(automation()?, 7, POINT = POINT { x, y }, *mut Ptr = &mut p) })?;
    let e = element(p)?;
    #[cfg(ark_uia_local)]
    if let Some(done) = local::from_point(&e, x, y) {
        return done;
    }
    Ok(e)
}

pub fn focused() -> Result<Element, ComError> {
    let mut p = std::ptr::null_mut();
    ok(unsafe { call!(automation()?, 8, *mut Ptr = &mut p) })?;
    let e = element(p)?;
    #[cfg(ark_uia_local)]
    if let Some(done) = local::focused(&e) {
        return done;
    }
    Ok(e)
}

/// Los enteros, también como `Num`: acá todos se comparan así.
fn number(v: ComValue) -> Result<ComValue, ComError> {
    Ok(match v {
        ComValue::Int(n) => ComValue::Num(n as f64),
        v => v,
    })
}

impl Element {
    fn ptr(&self) -> Ptr {
        self.0 .0
    }

    /// Lee una propiedad por su número de UI Automation.
    pub fn prop(&self, id: i32) -> Result<ComValue, ComError> {
        let mut v = Variant::new(VT_EMPTY, 0);
        ok(patient(|| unsafe { call!(self.ptr(), 10, i32 = id, *mut Variant = &mut v) }))?;
        number(v.to_value()?)
    }

    /// Una de las `CACHED` de un elemento de `find_all`, sin volver a
    /// preguntarle al otro programa.
    pub fn cached(&self, id: i32) -> Result<ComValue, ComError> {
        let mut v = Variant::new(VT_EMPTY, 0);
        ok(unsafe { call!(self.ptr(), 12, i32 = id, *mut Variant = &mut v) })?;
        number(v.to_value()?)
    }

    /// Rectángulo en pantalla.
    pub fn rect(&self) -> Result<RECT, ComError> {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        ok(unsafe { call!(self.ptr(), 43, *mut RECT = &mut r) })?;
        Ok(r)
    }

    /// Los hijos o todos los descendientes, en el orden del árbol.
    pub fn find_all(&self, scope: i32) -> Result<Vec<Element>, ComError> {
        // shortcut: trae todos y filtra ARK; en una página web enorme puede
        // tardar, pasar el filtro a Windows (`CreatePropertyCondition`) si pesa.
        unsafe {
            let uia = automation()?;
            let mut p = std::ptr::null_mut();
            ok(call!(uia, 21, *mut Ptr = &mut p))?;
            let all = Com(p);
            p = std::ptr::null_mut();
            ok(call!(uia, 20, *mut Ptr = &mut p))?;
            let cache = Com(p);
            for id in CACHED {
                ok(call!(cache.0, 3, i32 = id))?;
            }
            p = std::ptr::null_mut();
            ok(patient(|| call!(self.ptr(), 8, i32 = scope, Ptr = all.0, Ptr = cache.0, *mut Ptr = &mut p)))?;
            let Some(list) = Com::new(p) else { return Ok(Vec::new()) };
            let mut count = 0;
            ok(call!(list.0, 3, *mut i32 = &mut count))?;
            (0..count)
                .map(|i| {
                    let mut e = std::ptr::null_mut();
                    ok(call!(list.0, 4, i32 = i, *mut Ptr = &mut e))?;
                    element(e)
                })
                .collect()
        }
    }

    pub fn parent(&self) -> Result<Element, ComError> {
        unsafe {
            let mut p = std::ptr::null_mut();
            ok(call!(automation()?, 14, *mut Ptr = &mut p))?;
            let walker = Com(p);
            p = std::ptr::null_mut();
            ok(call!(walker.0, 3, Ptr = self.ptr(), *mut Ptr = &mut p))?;
            element(p)
        }
    }

    /// La ventana de Windows que contiene al elemento (puede ser un control).
    pub fn hwnd(&self) -> HWND {
        let mut h = num(self.prop(PROP_HWND)) as isize;
        let mut up = self.parent();
        while h == 0 {
            let Ok(e) = up else { break };
            h = num(e.prop(PROP_HWND)) as isize;
            up = e.parent();
        }
        h as HWND
    }

    fn pattern(&self, id: i32) -> Option<Com> {
        let mut p = std::ptr::null_mut();
        let hr = unsafe { call!(self.ptr(), 16, i32 = id, *mut Ptr = &mut p) };
        if hr < 0 { None } else { Com::new(p) }
    }

    fn ready(&self) -> Result<(), ComError> {
        match self.prop(PROP_ENABLED)? {
            ComValue::Bool(false) => Err(fail("the control is disabled")),
            _ => Ok(()),
        }
    }

    /// Acción propia del control, sin mover el ratón. Devuelve cuál usó, o `""`
    /// si el control no tiene ninguna.
    pub fn click(&self) -> Result<&'static str, ComError> {
        self.ready()?;
        #[cfg(ark_uia_local)]
        if let Some(done) = local::click(self) {
            return done;
        }
        if matches!(self.prop(PROP_CLASS), Ok(ComValue::Str(c)) if c == "Button")
            && self.pattern(PATTERN_TOGGLE).is_none()
            && self.pattern(PATTERN_SELECTION_ITEM).is_none()
        {
            // `Invoke` en un botón de Windows se pierde si su ventana no está
            // activa (el cartel que recién aparece). Se le avisa a la ventana lo
            // mismo que le avisa el botón; sin esperar, por si abre otra.
            let button = self.hwnd();
            unsafe {
                let id = crate::GetDlgCtrlID(button) as u16 as usize;
                crate::PostMessageW(crate::GetParent(button), 0x0111, id, button as isize);
            }
            return Ok("Invoke");
        }
        for (id, index, name) in [
            (PATTERN_INVOKE, 3, "Invoke"),
            (PATTERN_TOGGLE, 3, "Toggle"),
            (PATTERN_EXPAND, 3, "Expand"),
            (PATTERN_SELECTION_ITEM, 3, "Select"),
            (PATTERN_LEGACY, 4, "DoDefaultAction"),
        ] {
            let Some(p) = self.pattern(id) else { continue };
            let mut open = 0;
            if id == PATTERN_EXPAND {
                ok(unsafe { call!(p.0, 5, *mut i32 = &mut open) })?;
            }
            let (index, name) = if open == 0 { (index, name) } else { (4, "Collapse") };
            ok(unsafe { call!(p.0, index) })?;
            return Ok(name);
        }
        Ok("")
    }

    pub fn focus(&self) -> Result<(), ComError> {
        self.ready()?;
        #[cfg(ark_uia_local)]
        if let Some(done) = local::focus(self) {
            return done;
        }
        ok(unsafe { call!(self.ptr(), 3) })
    }

    /// Casilla u opción: 0 sin marcar, 1 marcada, 2 a medias.
    pub fn toggle_state(&self) -> Result<i32, ComError> {
        let state = num(Ok(self.prop(PROP_LEGACY_STATE)?)) as i32;
        Ok(if state & 0x20 != 0 { 2 } else { (state & 0x10 != 0) as i32 })
    }

    pub fn value(&self) -> Result<String, ComError> {
        for id in [PROP_VALUE, PROP_LEGACY_VALUE] {
            if let ComValue::Str(s) = self.prop(id)? {
                if !s.is_empty() {
                    return Ok(s);
                }
            }
        }
        Ok(String::new())
    }

    pub fn set_value(&self, text: &str) -> Result<(), ComError> {
        self.ready()?;
        #[cfg(ark_uia_local)]
        if let Some(done) = local::set_value(self, text) {
            return done;
        }
        if let Some(p) = self.pattern(PATTERN_VALUE) {
            let w: Vec<u16> = text.utf16().collect();
            return ok(unsafe {
                let b = SysAllocStringLen(w.as_ptr(), w.len() as u32);
                let hr = call!(p.0, 3, *mut u16 = b);
                SysFreeString(b);
                hr
            });
        }
        let Some(p) = self.pattern(PATTERN_LEGACY) else {
            return Err(fail("the control does not accept text"));
        };
        let w = crate::wide(text);
        ok(unsafe { call!(p.0, 5, *const u16 = w.as_ptr()) })
    }
}

fn num(v: Result<ComValue, ComError>) -> f64 {
    match v {
        Ok(ComValue::Num(n)) => n,
        _ => 0.0,
    }
}

/// Prueba `done` cada poco hasta que se cumpla o pasen `ms`.
fn wait(ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done() {
            return true;
        }
        if start.elapsed() >= Duration::from_millis(ms) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Recuadro rojo alrededor del elemento durante `ms`, dibujado sobre la pantalla.
pub fn highlight(e: &Element, ms: u64) -> Result<(), ComError> {
    let r = e.rect()?;
    let (l, t, w, h) = (r.left - 3, r.top - 3, r.right + 3, r.bottom + 3);
    let sides = [(l, t, w, t + 3), (l, h - 3, w, h), (l, t, l + 3, h), (w - 3, t, w, h)]
        .map(|(left, top, right, bottom)| RECT { left, top, right, bottom });
    unsafe {
        let brush = crate::CreateSolidBrush(0x0000_00FF);
        // La ventana de abajo se vuelve a dibujar encima: repetir.
        wait(ms, || {
            let dc = crate::GetDC(std::ptr::null_mut());
            for side in &sides {
                crate::FillRect(dc, side, brush);
            }
            crate::ReleaseDC(std::ptr::null_mut(), dc);
            std::thread::sleep(Duration::from_millis(20));
            false
        });
        crate::DeleteObject(brush);
        crate::InvalidateRect(std::ptr::null_mut(), std::ptr::null(), 1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_has_children() {
        let root = root().unwrap();
        // El escritorio no se marca ni se elige: el patrón no está.
        assert!(root.pattern(PATTERN_TOGGLE).is_none());
        assert!(num(root.prop(PROP_TYPE)) >= 50000.0);
        assert!(root.find_all(SCOPE_CHILDREN).unwrap().iter().all(|e| e.cached(PROP_NAME).is_ok()));
    }
}
