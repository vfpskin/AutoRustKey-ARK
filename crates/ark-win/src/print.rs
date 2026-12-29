//! Cuadro "Imprimir" de Windows y dibujo GDI en la impresora elegida.

use std::ffi::c_void;

use crate::{wide, CommDlgExtendedError, GetForegroundWindow, BOOL, HWND};

// En 32 bits `commdlg.h` declara esta estructura sin relleno.
#[cfg_attr(target_pointer_width = "32", repr(C, packed))]
#[cfg_attr(target_pointer_width = "64", repr(C))]
struct PrintDlgData {
    size: u32,
    owner: HWND,
    dev_mode: *mut c_void,
    dev_names: *mut c_void,
    dc: *mut c_void,
    flags: u32,
    from_page: u16,
    to_page: u16,
    min_page: u16,
    max_page: u16,
    copies: u16,
    /// `hInstance`, datos, ganchos y plantillas: no se usan.
    rest: [*mut c_void; 8],
}

#[repr(C)]
struct DocInfo {
    size: i32,
    name: *const u16,
    output: *const u16,
    datatype: *const u16,
    kind: u32,
}

#[repr(C)]
struct BitmapHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    image_size: u32,
    xppm: i32,
    yppm: i32,
    used: u32,
    important: u32,
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

const PD_PAGENUMS: u32 = 0x2;
const PD_NOSELECTION: u32 = 0x4;
const PD_RETURNDC: u32 = 0x100;
const PD_USEDEVMODECOPIESANDCOLLATE: u32 = 0x4_0000;
const PDERR_NODEFAULTPRN: u32 = 0x1008;

#[link(name = "comdlg32")]
extern "system" {
    fn PrintDlgW(data: *mut PrintDlgData) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalFree(mem: *mut c_void) -> *mut c_void;
}

#[link(name = "user32")]
extern "system" {
    fn FillRect(dc: *mut c_void, rc: *const Rect, brush: *mut c_void) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateDCW(driver: *const u16, device: *const u16, port: *const u16, mode: *const c_void) -> *mut c_void;
    fn DeleteDC(dc: *mut c_void) -> BOOL;
    fn GetDeviceCaps(dc: *mut c_void, index: i32) -> i32;
    fn StartDocW(dc: *mut c_void, info: *const DocInfo) -> i32;
    fn EndDoc(dc: *mut c_void) -> i32;
    fn AbortDoc(dc: *mut c_void) -> i32;
    fn StartPage(dc: *mut c_void) -> i32;
    fn EndPage(dc: *mut c_void) -> i32;
    fn SaveDC(dc: *mut c_void) -> i32;
    fn RestoreDC(dc: *mut c_void, saved: i32) -> BOOL;
    fn IntersectClipRect(dc: *mut c_void, l: i32, t: i32, r: i32, b: i32) -> i32;
    fn CreateSolidBrush(color: u32) -> *mut c_void;
    fn DeleteObject(obj: *mut c_void) -> BOOL;
    fn SelectObject(dc: *mut c_void, obj: *mut c_void) -> *mut c_void;
    fn SetBkMode(dc: *mut c_void, mode: i32) -> i32;
    fn SetTextAlign(dc: *mut c_void, align: u32) -> u32;
    fn SetTextColor(dc: *mut c_void, color: u32) -> u32;
    fn TextOutW(dc: *mut c_void, x: i32, y: i32, text: *const u16, len: i32) -> BOOL;
    fn CreateFontW(
        height: i32, width: i32, escapement: i32, orientation: i32, weight: i32, italic: u32, underline: u32,
        strike: u32, charset: u32, out_precision: u32, clip_precision: u32, quality: u32, pitch: u32, face: *const u16,
    ) -> *mut c_void;
    fn StretchDIBits(
        dc: *mut c_void, x: i32, y: i32, w: i32, h: i32, sx: i32, sy: i32, sw: i32, sh: i32, bits: *const c_void,
        info: *const BitmapHeader, usage: u32, rop: u32,
    ) -> i32;
}

/// Impresora lista para dibujar. Las medidas van en px de 96 ppp desde la
/// esquina de la hoja, y los colores, en `0xRRGGBB`.
pub struct Printer {
    dc: *mut c_void,
    scale: (f32, f32),
    offset: (f32, f32),
    /// Tamaño de la hoja.
    pub page: (f32, f32),
    /// Primera y última hoja pedidas, si no son todas.
    pub range: Option<(usize, usize)>,
}

impl Printer {
    /// Abre el cuadro "Imprimir". `Ok(None)` = el usuario canceló.
    pub fn choose(pages: usize) -> Result<Option<Printer>, String> {
        let mut d = PrintDlgData {
            size: std::mem::size_of::<PrintDlgData>() as u32,
            owner: unsafe { GetForegroundWindow() },
            dev_mode: std::ptr::null_mut(),
            dev_names: std::ptr::null_mut(),
            dc: std::ptr::null_mut(),
            flags: PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE,
            from_page: 1,
            to_page: pages.clamp(1, 0xFFFF) as u16,
            min_page: 1,
            max_page: 0xFFFF,
            copies: 1,
            rest: [std::ptr::null_mut(); 8],
        };
        let ok = unsafe { PrintDlgW(&mut d) };
        let code = if ok == 0 { unsafe { CommDlgExtendedError() } } else { 0 };
        unsafe {
            GlobalFree(d.dev_mode);
            GlobalFree(d.dev_names);
        }
        match (ok, code) {
            (0, 0) => return Ok(None),
            (0, PDERR_NODEFAULTPRN) => return Err("no printer installed".into()),
            (0, _) => return Err(format!("print dialog failed (CommDlgExtendedError 0x{code:X})")),
            _ => {}
        }
        let range = (d.flags & PD_PAGENUMS != 0).then_some((d.from_page as usize, d.to_page as usize));
        Self::with_dc(d.dc, range).map(Some)
    }

    /// Impresora por nombre, sin preguntar.
    pub fn named(name: &str) -> Result<Printer, String> {
        let (driver, name) = (wide("WINSPOOL"), wide(name));
        Self::with_dc(
            unsafe { CreateDCW(driver.as_ptr(), name.as_ptr(), std::ptr::null(), std::ptr::null()) },
            None,
        )
    }

    fn with_dc(dc: *mut c_void, range: Option<(usize, usize)>) -> Result<Printer, String> {
        if dc.is_null() {
            return Err("cannot open the printer".into());
        }
        // LOGPIXELSX/Y, PHYSICALOFFSETX/Y y PHYSICALWIDTH/HEIGHT.
        let cap = |i| unsafe { GetDeviceCaps(dc, i) } as f32;
        let scale = (cap(88) / 96.0, cap(90) / 96.0);
        Ok(Printer {
            dc,
            scale,
            offset: (cap(112), cap(113)),
            page: (cap(110) / scale.0, cap(111) / scale.1),
            range,
        })
    }

    /// Imprime `pages` hojas, cada una con `draw`. `output`: a un archivo.
    pub fn print(&self, title: &str, output: Option<&str>, pages: &[usize], mut draw: impl FnMut(&Printer, usize)) -> Result<(), String> {
        let (name, output) = (wide(title), output.map(wide));
        let info = DocInfo {
            size: std::mem::size_of::<DocInfo>() as i32,
            name: name.as_ptr(),
            output: output.as_ref().map_or(std::ptr::null(), |o| o.as_ptr()),
            datatype: std::ptr::null(),
            kind: 0,
        };
        unsafe {
            if StartDocW(self.dc, &info) <= 0 {
                // Cancelar el nombre del archivo en "Print to PDF" no es un error.
                let e = std::io::Error::last_os_error();
                return if e.raw_os_error() == Some(1223) { Ok(()) } else { Err(format!("cannot start printing: {e}")) };
            }
            for &page in pages {
                if StartPage(self.dc) <= 0 {
                    AbortDoc(self.dc);
                    return Err("the printer rejected a page".into());
                }
                SetBkMode(self.dc, 1); // TRANSPARENT
                SetTextAlign(self.dc, 24); // TA_BASELINE
                draw(self, page);
                if EndPage(self.dc) <= 0 {
                    AbortDoc(self.dc);
                    return Err("the printer rejected a page".into());
                }
            }
            if EndDoc(self.dc) <= 0 {
                return Err("the printer did not finish the document".into());
            }
        }
        Ok(())
    }

    fn at(&self, x: f32, y: f32) -> (i32, i32) {
        ((x * self.scale.0 - self.offset.0).round() as i32, (y * self.scale.1 - self.offset.1).round() as i32)
    }

    /// Dibuja con `draw` sin salir del tramo `top..bottom` de la hoja.
    pub fn clipped(&self, top: f32, bottom: f32, draw: impl FnOnce()) {
        let ((l, t), (r, b)) = (self.at(0.0, top), self.at(self.page.0, bottom));
        unsafe {
            let saved = SaveDC(self.dc);
            IntersectClipRect(self.dc, l, t, r, b);
            draw();
            RestoreDC(self.dc, saved);
        }
    }

    pub fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        let ((left, top), (r, b)) = (self.at(x, y), self.at(x + w, y + h));
        let rc = Rect { left, top, right: r.max(left + 1), bottom: b.max(top + 1) };
        unsafe {
            let brush = CreateSolidBrush(bgr(color));
            FillRect(self.dc, &rc, brush);
            DeleteObject(brush);
        }
    }

    /// `y` es la línea de base.
    pub fn text(&self, text: &str, x: f32, y: f32, face: &str, size: f32, bold: bool, italic: bool, color: u32) {
        let ((x, y), face, units) = (self.at(x, y), wide(face), wide(text));
        unsafe {
            let height = -(size * self.scale.1).round() as i32;
            let weight = if bold { 700 } else { 400 };
            let font = CreateFontW(height, 0, 0, 0, weight, italic as u32, 0, 0, 1, 0, 0, 0, 0, face.as_ptr());
            let old = SelectObject(self.dc, font);
            SetTextColor(self.dc, bgr(color));
            TextOutW(self.dc, x, y, units.as_ptr(), units.len() as i32 - 1);
            SelectObject(self.dc, old);
            DeleteObject(font);
        }
    }

    /// `pixels`: `size.0 * size.1` colores, de arriba hacia abajo.
    pub fn image(&self, size: (u32, u32), pixels: &[u32], x: f32, y: f32, w: f32, h: f32) {
        // De abajo hacia arriba: hay controladores que no aceptan lo contrario.
        let rows: Vec<u32> = pixels.chunks(size.0.max(1) as usize).rev().flatten().copied().collect();
        let (iw, ih) = (size.0 as i32, size.1 as i32);
        let info = BitmapHeader {
            size: 40, width: iw, height: ih, planes: 1, bits: 32, compression: 0, image_size: 0, xppm: 0, yppm: 0,
            used: 0, important: 0,
        };
        let ((l, t), (r, b)) = (self.at(x, y), self.at(x + w, y + h));
        unsafe {
            let bits = rows.as_ptr() as *const c_void;
            StretchDIBits(self.dc, l, t, r - l, b - t, 0, 0, iw, ih, bits, &info, 0, 0x00CC_0020);
        }
    }
}

impl Drop for Printer {
    fn drop(&mut self) {
        unsafe { DeleteDC(self.dc) };
    }
}

/// `0xRRGGBB` → `COLORREF`.
fn bgr(c: u32) -> u32 {
    (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16) & 0xFF
}

#[cfg(test)]
mod tests {
    #[test]
    fn print_dialog_struct_has_the_size_windows_expects() {
        let expected = if cfg!(target_pointer_width = "64") { 120 } else { 66 };
        assert_eq!(std::mem::size_of::<super::PrintDlgData>(), expected);
    }
}
