//! Minimal GDI+ bindings (`gdiplus.dll`) used by `ark-gui`.
//!
//! GDI+ gives us what plain GDI lacks: anti-aliased shapes, gradients,
//! alpha blending and decent text rendering. No external crates: this is a
//! hand-written flat-API binding to the `Gdip*` entry points shipped with
//! Windows.
//!
//! Only the pieces the renderer needs are exposed. All colours are ARGB
//! (`0xAARRGGBB`).

#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

pub type GpGraphics = c_void;
pub type GpBrush = c_void;
pub type GpSolidFill = c_void;
pub type GpLineGradient = c_void;
pub type GpPen = c_void;
pub type GpPath = c_void;
pub type GpFont = c_void;
pub type GpFontFamily = c_void;
pub type GpStringFormat = c_void;
pub type GpImage = c_void;
pub type GpBitmap = c_void;

pub type ARGB = u32;
pub type REAL = f32;
pub type GpStatus = i32;

/// GDI+ `GpRectF`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct GpRectF {
    pub x: REAL,
    pub y: REAL,
    pub width: REAL,
    pub height: REAL,
}

impl GpRectF {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        GpRectF { x, y, width: w, height: h }
    }
}

/// `GdiplusStartupInput` (x64: 24 bytes, x86: 16 bytes).
#[repr(C)]
struct GdiplusStartupInput {
    version: u32,
    debug_event: *mut c_void,
    suppress_background: i32,
    suppress_external_codecs: i32,
}

// ---------------------------------------------------------------------------
// GDI+ flat API
// ---------------------------------------------------------------------------

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut c_void,
    ) -> GpStatus;
    #[allow(dead_code)]
    fn GdiplusShutdown(token: usize);

    fn GdipCreateFromHDC(hdc: *mut c_void, graphics: *mut *mut GpGraphics) -> GpStatus;
    fn GdipDeleteGraphics(graphics: *mut GpGraphics) -> GpStatus;
    fn GdipSetSmoothingMode(graphics: *mut GpGraphics, mode: i32) -> GpStatus;
    fn GdipSetTextRenderingHint(graphics: *mut GpGraphics, mode: i32) -> GpStatus;
    fn GdipSetInterpolationMode(graphics: *mut GpGraphics, mode: i32) -> GpStatus;
    fn GdipSetPixelOffsetMode(graphics: *mut GpGraphics, mode: i32) -> GpStatus;
    fn GdipTranslateWorldTransform(
        graphics: *mut GpGraphics,
        dx: REAL,
        dy: REAL,
        order: i32,
    ) -> GpStatus;
    fn GdipCreateMatrix2(
        m11: REAL,
        m12: REAL,
        m21: REAL,
        m22: REAL,
        dx: REAL,
        dy: REAL,
        matrix: *mut *mut c_void,
    ) -> GpStatus;
    fn GdipDeleteMatrix(matrix: *mut c_void) -> GpStatus;
    fn GdipGetDC(graphics: *mut GpGraphics, hdc: *mut *mut c_void) -> GpStatus;
    fn GdipReleaseDC(graphics: *mut GpGraphics, hdc: *mut c_void) -> GpStatus;
    fn GdipTransformPoints(
        graphics: *mut GpGraphics,
        to: i32,
        from: i32,
        points: *mut [f32; 2],
        count: i32,
    ) -> GpStatus;
    fn GdipMultiplyWorldTransform(graphics: *mut GpGraphics, matrix: *mut c_void, order: i32) -> GpStatus;
    fn GdipGraphicsClear(graphics: *mut GpGraphics, color: ARGB) -> GpStatus;
    fn GdipSetClipRect(
        graphics: *mut GpGraphics,
        x: REAL,
        y: REAL,
        w: REAL,
        h: REAL,
        combine: i32,
    ) -> GpStatus;
    fn GdipResetClip(graphics: *mut GpGraphics) -> GpStatus;
    fn GdipSaveGraphics(graphics: *mut GpGraphics, state: *mut *mut c_void) -> GpStatus;
    fn GdipRestoreGraphics(graphics: *mut GpGraphics, state: *mut c_void) -> GpStatus;

    fn GdipCreateSolidFill(color: ARGB, brush: *mut *mut GpSolidFill) -> GpStatus;
    fn GdipCreateLineBrushFromRect(
        rect: *const GpRectF,
        color1: ARGB,
        color2: ARGB,
        mode: i32,
        wrap: i32,
        brush: *mut *mut GpLineGradient,
    ) -> GpStatus;
    fn GdipDeleteBrush(brush: *mut GpBrush) -> GpStatus;
    fn GdipCreateLineBrush(
        from: *const [REAL; 2],
        to: *const [REAL; 2],
        color1: ARGB,
        color2: ARGB,
        wrap: i32,
        brush: *mut *mut GpLineGradient,
    ) -> GpStatus;
    fn GdipSetLinePresetBlend(
        brush: *mut GpLineGradient,
        colors: *const ARGB,
        positions: *const REAL,
        count: i32,
    ) -> GpStatus;
    fn GdipAddPathEllipse(path: *mut GpPath, x: REAL, y: REAL, w: REAL, h: REAL) -> GpStatus;
    fn GdipCreatePathGradientFromPath(path: *const GpPath, brush: *mut *mut GpBrush) -> GpStatus;
    fn GdipSetPathGradientCenterColor(brush: *mut GpBrush, color: ARGB) -> GpStatus;
    fn GdipSetPathGradientSurroundColorsWithCount(
        brush: *mut GpBrush,
        colors: *const ARGB,
        count: *mut i32,
    ) -> GpStatus;

    fn GdipFillRectangle(
        graphics: *mut GpGraphics,
        brush: *mut GpBrush,
        x: REAL,
        y: REAL,
        w: REAL,
        h: REAL,
    ) -> GpStatus;
    fn GdipFillPath(
        graphics: *mut GpGraphics,
        brush: *mut GpBrush,
        path: *mut GpPath,
    ) -> GpStatus;
    fn GdipFillEllipse(
        graphics: *mut GpGraphics,
        brush: *mut GpBrush,
        x: REAL,
        y: REAL,
        w: REAL,
        h: REAL,
    ) -> GpStatus;
    fn GdipDrawPath(graphics: *mut GpGraphics, pen: *mut GpPen, path: *mut GpPath) -> GpStatus;
    fn GdipDrawEllipse(
        graphics: *mut GpGraphics,
        pen: *mut GpPen,
        x: REAL,
        y: REAL,
        w: REAL,
        h: REAL,
    ) -> GpStatus;
    fn GdipDrawLine(
        graphics: *mut GpGraphics,
        pen: *mut GpPen,
        x1: REAL,
        y1: REAL,
        x2: REAL,
        y2: REAL,
    ) -> GpStatus;

    fn GdipDrawArc(
        graphics: *mut GpGraphics,
        pen: *mut GpPen,
        x: REAL,
        y: REAL,
        w: REAL,
        h: REAL,
        start: REAL,
        sweep: REAL,
    ) -> GpStatus;
    fn GdipSetPenStartCap(pen: *mut GpPen, cap: i32) -> GpStatus;
    fn GdipSetPenEndCap(pen: *mut GpPen, cap: i32) -> GpStatus;
    fn GdipCreatePen1(color: ARGB, width: REAL, unit: i32, pen: *mut *mut GpPen) -> GpStatus;
    fn GdipDeletePen(pen: *mut GpPen) -> GpStatus;

    fn GdipCreatePath(mode: i32, path: *mut *mut GpPath) -> GpStatus;
    fn GdipSetPathFillMode(path: *mut GpPath, mode: i32) -> GpStatus;
    fn GdipDeletePath(path: *mut GpPath) -> GpStatus;
    fn GdipAddPathArc(
        path: *mut GpPath,
        x: REAL,
        y: REAL,
        w: REAL,
        h: REAL,
        start: REAL,
        sweep: REAL,
    ) -> GpStatus;
    fn GdipAddPathRectangle(path: *mut GpPath, x: REAL, y: REAL, w: REAL, h: REAL) -> GpStatus;
    fn GdipAddPathLine(path: *mut GpPath, x1: REAL, y1: REAL, x2: REAL, y2: REAL) -> GpStatus;
    fn GdipClosePathFigure(path: *mut GpPath) -> GpStatus;
    fn GdipFlush(graphics: *mut GpGraphics, intention: i32) -> GpStatus;
    fn GdipStartPathFigure(path: *mut GpPath) -> GpStatus;
    #[allow(clippy::too_many_arguments)]
    fn GdipAddPathBezier(
        path: *mut GpPath,
        x1: REAL,
        y1: REAL,
        x2: REAL,
        y2: REAL,
        x3: REAL,
        y3: REAL,
        x4: REAL,
        y4: REAL,
    ) -> GpStatus;
    fn GdipSetPenLineJoin(pen: *mut GpPen, join: i32) -> GpStatus;
    fn GdipSetPathGradientPresetBlend(
        brush: *mut GpBrush,
        colors: *const ARGB,
        positions: *const REAL,
        count: i32,
    ) -> GpStatus;
    fn GdipCreateBitmapFromScan0(
        w: i32,
        h: i32,
        stride: i32,
        format: i32,
        scan0: *const u8,
        bitmap: *mut *mut GpBitmap,
    ) -> GpStatus;
    fn GdipGetImageGraphicsContext(image: *mut GpImage, graphics: *mut *mut GpGraphics) -> GpStatus;
    fn GdipCreateTexture(image: *mut GpImage, wrap: i32, brush: *mut *mut GpBrush) -> GpStatus;
    fn GdipTranslateTextureTransform(brush: *mut GpBrush, dx: REAL, dy: REAL, order: i32) -> GpStatus;

    fn GdipCreateFontFamilyFromName(
        name: *const u16,
        collection: *mut c_void,
        family: *mut *mut GpFontFamily,
    ) -> GpStatus;
    fn GdipGetGenericFontFamilySansSerif(family: *mut *mut GpFontFamily) -> GpStatus;
    fn GdipNewPrivateFontCollection(collection: *mut *mut c_void) -> GpStatus;
    fn GdipPrivateAddFontFile(collection: *mut c_void, file: *const u16) -> GpStatus;
    fn GdipDeleteFontFamily(family: *mut GpFontFamily) -> GpStatus;
    fn GdipCreateFont(
        family: *mut GpFontFamily,
        em_size: REAL,
        style: i32,
        unit: i32,
        font: *mut *mut GpFont,
    ) -> GpStatus;
    fn GdipDeleteFont(font: *mut GpFont) -> GpStatus;

    fn GdipCreateStringFormat(
        attributes: i32,
        language: u16,
        format: *mut *mut GpStringFormat,
    ) -> GpStatus;
    fn GdipDeleteStringFormat(format: *mut GpStringFormat) -> GpStatus;
    fn GdipStringFormatGetGenericTypographic(format: *mut *mut GpStringFormat) -> GpStatus;
    fn GdipCloneStringFormat(
        format: *const GpStringFormat,
        new_format: *mut *mut GpStringFormat,
    ) -> GpStatus;
    fn GdipSetStringFormatAlign(format: *mut GpStringFormat, align: i32) -> GpStatus;
    fn GdipSetStringFormatLineAlign(format: *mut GpStringFormat, align: i32) -> GpStatus;
    fn GdipSetStringFormatFlags(format: *mut GpStringFormat, flags: i32) -> GpStatus;
    fn GdipSetStringFormatTrimming(format: *mut GpStringFormat, trimming: i32) -> GpStatus;
    fn GdipDrawString(
        graphics: *mut GpGraphics,
        text: *const u16,
        length: i32,
        font: *mut GpFont,
        rect: *const GpRectF,
        format: *mut GpStringFormat,
        brush: *mut GpBrush,
    ) -> GpStatus;
    fn GdipMeasureString(
        graphics: *mut GpGraphics,
        text: *const u16,
        length: i32,
        font: *mut GpFont,
        rect: *const GpRectF,
        format: *mut GpStringFormat,
        bounding: *mut GpRectF,
        codepoints_fitted: *mut i32,
        lines_filled: *mut i32,
    ) -> GpStatus;

    fn GdipCreateBitmapFromFile(filename: *const u16, bitmap: *mut *mut GpBitmap) -> GpStatus;
    fn GdipCreateHBITMAPFromBitmap(
        bitmap: *mut GpBitmap,
        hbitmap: *mut *mut std::ffi::c_void,
        background: u32,
    ) -> GpStatus;
    fn GdipCreateBitmapFromStream(
        stream: *mut std::ffi::c_void,
        bitmap: *mut *mut GpBitmap,
    ) -> GpStatus;
    fn GdipGetImageWidth(image: *mut GpImage, width: *mut u32) -> GpStatus;
    fn GdipGetImageHeight(image: *mut GpImage, height: *mut u32) -> GpStatus;
    fn GdipDrawImageRectI(
        graphics: *mut GpGraphics,
        image: *mut GpImage,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> GpStatus;
    fn GdipDisposeImage(image: *mut GpImage) -> GpStatus;
    fn GdipCreateImageAttributes(attrs: *mut *mut c_void) -> GpStatus;
    fn GdipDisposeImageAttributes(attrs: *mut c_void) -> GpStatus;
    fn GdipSetImageAttributesColorMatrix(
        attrs: *mut c_void,
        adjust_type: i32,
        enable: i32,
        matrix: *const [REAL; 25],
        gray: *const c_void,
        flags: i32,
    ) -> GpStatus;
    #[allow(clippy::too_many_arguments)]
    fn GdipDrawImageRectRectI(
        graphics: *mut GpGraphics,
        image: *mut GpImage,
        dx: i32,
        dy: i32,
        dw: i32,
        dh: i32,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
        unit: i32,
        attrs: *mut c_void,
        callback: *mut c_void,
        data: *mut c_void,
    ) -> GpStatus;
    fn GdipBitmapGetPixel(bitmap: *mut GpBitmap, x: i32, y: i32, color: *mut ARGB) -> GpStatus;
    fn GdipCreateHICONFromBitmap(bitmap: *mut GpBitmap, icon: *mut *mut std::ffi::c_void) -> GpStatus;
}

// In-memory `IStream` used to decode PNGs embedded with `include_bytes!`
// (buttons with `Icon=` normally read a file).
#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(init: *const u8, size: u32) -> *mut std::ffi::c_void;
}

// Enum values used above.
const SMOOTHING_ANTIALIAS: i32 = 4;
/// `TextRenderingHint.AntiAliasGridFit` (3): antialiasing en escala de grises.
///
/// Antes se usaba `ClearTypeGridFit` (5), pero ClearType asume que pinta
/// directamente sobre la pantalla con los subpixeles RGB alineados. Aqui el
/// texto se dibuja en un buffer doble que luego se compone (y a veces se
/// escala), asi que los flecos de color de ClearType quedaban visibles como
/// un halo azul/naranja alrededor de cada letra. En escala de grises el texto
/// se ve limpio sobre cualquier fondo y con cualquier composicion.
const TEXT_HINT_ANTIALIAS_GRIDFIT: i32 = 3;
/// `TextRenderingHintAntiAlias`: sin ajuste a la grilla. Con él las letras de un
/// control girado o en movimiento no saltan de a un píxel.
const TEXT_HINT_ANTIALIAS: i32 = 4;
const INTERPOLATION_HIGH_QUALITY_BICUBIC: i32 = 7;
const PIXEL_OFFSET_HALF: i32 = 4;
const UNIT_PIXEL: i32 = 2;
const GRADIENT_VERTICAL: i32 = 1;
/// `WrapModeTile`. A line brush only accepts the four tile modes; `WrapModeClamp`
/// (4) is rejected by GDI+ with `InvalidParameter` (status 2) and the call fell
/// back to a solid fill, so every `linear-gradient()` painted as flat colour.
/// The brush covers exactly the rectangle it was built from, so the tile mode
/// never shows: there is nothing to repeat.
const WRAP_MODE_TILE: i32 = 0;
const FILL_WINDING: i32 = 1;
const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000E_200B;
const PIXEL_FORMAT_32BPP_RGB: i32 = 0x0002_2009;
const STRING_ALIGN_NEAR: i32 = 0;
const STRING_ALIGN_CENTER: i32 = 1;
const STRING_ALIGN_FAR: i32 = 2;
const STRING_FORMAT_NO_WRAP: i32 = 0x1000;
/// `StringFormatFlagsNoFitBlackBox`: glyphs may overhang the layout box, so
/// `MeasureString` returns the true advance instead of a padded bounding box.
const STRING_FORMAT_NO_FIT_BLACK_BOX: i32 = 0x0004;
/// Count trailing spaces (otherwise a caret after a space is measured wrong).
const STRING_FORMAT_MEASURE_TRAILING_SPACES: i32 = 0x0800;
const STRING_TRIMMING_NONE: i32 = 0;
const STRING_TRIMMING_ELLIPSIS_CHARACTER: i32 = 3;

/// String format shared by Edit **painting and measurement**. GDI+'s default
/// format adds ~1/6 em of side bearing and drops trailing spaces, which makes
/// `MeasureString` disagree with the glyphs `DrawString` actually places.
/// Using the same typographic-ish format for both keeps caret, selection and
/// mouse hit-test aligned with what the user sees.
const EDIT_FORMAT_FLAGS: i32 = STRING_FORMAT_NO_WRAP
    | STRING_FORMAT_NO_FIT_BLACK_BOX
    | STRING_FORMAT_MEASURE_TRAILING_SPACES;

fn edit_string_format() -> *mut GpStringFormat {
    unsafe {
        // GenericTypographic: the default format pads every measurement and
        // every draw with ~1/6 em, so `measure(prefix)` overshot the glyphs
        // and the caret sat right of the text (S81-02). Clone: callers delete it.
        let mut generic: *mut GpStringFormat = std::ptr::null_mut();
        let mut fmt: *mut GpStringFormat = std::ptr::null_mut();
        if GdipStringFormatGetGenericTypographic(&mut generic) != 0
            || generic.is_null()
            || GdipCloneStringFormat(generic, &mut fmt) != 0
            || fmt.is_null()
        {
            return std::ptr::null_mut();
        }
        GdipSetStringFormatAlign(fmt, STRING_ALIGN_NEAR);
        GdipSetStringFormatLineAlign(fmt, STRING_ALIGN_NEAR);
        GdipSetStringFormatFlags(fmt, EDIT_FORMAT_FLAGS);
        GdipSetStringFormatTrimming(fmt, STRING_TRIMMING_NONE);
        fmt
    }
}
/// `CombineMode.Replace`: el nuevo clip sustituye al anterior.
const COMBINE_REPLACE: i32 = 0;
const COMBINE_INTERSECT: i32 = 1;

use std::os::windows::ffi::OsStrExt;

static INIT: Once = Once::new();
static TOKEN: AtomicUsize = AtomicUsize::new(0);
/// Una colección privada de GDI+ por archivo de `fonts\` (ver `FontFamily::styled`).
static PRIVATE_FONTS: std::sync::OnceLock<Vec<PrivateFace>> = std::sync::OnceLock::new();

struct PrivateFace {
    family: String,
    bold: bool,
    coll: usize,
}

/// Familia (nombre 1) y subfamilia (nombre 2) de una TTF/OTF, de la tabla
/// `name` (Windows, inglés EE. UU.).
fn ttf_family_and_style(data: &[u8]) -> Option<(String, String)> {
    let be16 = |o: usize| data.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize);
    let be32 = |o: usize| data.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let tables = be16(4)?;
    let name = (0..tables).find_map(|i| {
        let rec = 12 + 16 * i;
        (data.get(rec..rec + 4)? == b"name").then(|| be32(rec + 8)).flatten()
    })?;
    let (count, strings) = (be16(name + 2)?, name + be16(name + 4)?);
    let mut out = (None, None);
    for j in 0..count {
        let r = name + 6 + 12 * j;
        let (pid, lang, nid) = (be16(r)?, be16(r + 4)?, be16(r + 6)?);
        if pid != 3 || lang != 0x409 || !(nid == 1 || nid == 2) {
            continue;
        }
        let (len, off) = (be16(r + 8)?, be16(r + 10)?);
        let raw = data.get(strings + off..strings + off + len)?;
        let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        let text = crate::from_utf16(&units);
        if nid == 1 { out.0 = Some(text) } else { out.1 = Some(text) }
    }
    Some((out.0?, out.1?))
}

#[link(name = "gdi32")]
extern "system" {
    fn AddFontResourceW(file: *const u16) -> i32;
}

/// Registra para esta sesión los `.ttf`/`.otf` de la carpeta `fonts` junto al
/// ejecutable (el instalador deja ahí Inter). No pide administrador, así que
/// funciona también en Windows 7 con la instalación por usuario.
fn bundled_font_files() -> Vec<std::path::PathBuf> {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.join("fonts")))
    else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|path| {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            ext == "ttf" || ext == "otf"
        })
        .collect()
}

/// Además de registrarlas en la sesión (las ve GDI), cada fuente va a su
/// propia colección privada de GDI+. Recién registradas con `AddFontResource`,
/// GDI+ resolvía "Plus Jakarta Sans SemiBold" como la Regular en el primer
/// arranque, y con todas en una sola colección mezclaba pesos en un texto.
fn load_private_fonts() {
    let mut faces = Vec::new();
    for path in bundled_font_files() {
        let Some((family, style)) = std::fs::read(&path).ok().and_then(|d| ttf_family_and_style(&d)) else {
            continue;
        };
        let mut coll: *mut c_void = std::ptr::null_mut();
        if unsafe { GdipNewPrivateFontCollection(&mut coll) } != 0 || coll.is_null() {
            continue;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        if unsafe { GdipPrivateAddFontFile(coll, wide.as_ptr()) } == 0 {
            let bold = style.to_ascii_lowercase().starts_with("bold");
            faces.push(PrivateFace { family, bold, coll: coll as usize });
        }
    }
    let _ = PRIVATE_FONTS.set(faces);
}

fn load_bundled_fonts() {
    for path in bundled_font_files() {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe { AddFontResourceW(wide.as_ptr()) };
    }
}

/// Start GDI+ once per process. Returns `true` when it is ready.
pub fn ensure_started() -> bool {
    INIT.call_once(|| {
        load_bundled_fonts();
        let input = GdiplusStartupInput {
            version: 1,
            debug_event: std::ptr::null_mut(),
            suppress_background: 0,
            suppress_external_codecs: 0,
        };
        let mut token: usize = 0;
        let status = unsafe { GdiplusStartup(&mut token, &input, std::ptr::null_mut()) };
        if status == 0 {
            TOKEN.store(token, Ordering::SeqCst);
            load_private_fonts();
        }
    });
    TOKEN.load(Ordering::SeqCst) != 0
}

/// Text horizontal alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

impl HAlign {
    fn gp(self) -> i32 {
        match self {
            HAlign::Left => STRING_ALIGN_NEAR,
            HAlign::Center => STRING_ALIGN_CENTER,
            HAlign::Right => STRING_ALIGN_FAR,
        }
    }
}

/// Text vertical alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VAlign {
    Top,
    Middle,
    Bottom,
}

impl VAlign {
    fn gp(self) -> i32 {
        match self {
            VAlign::Top => STRING_ALIGN_NEAR,
            VAlign::Middle => STRING_ALIGN_CENTER,
            VAlign::Bottom => STRING_ALIGN_FAR,
        }
    }
}

/// RAII wrapper around `GpGraphics`.
pub struct Graphics {
    ptr: *mut GpGraphics,
    /// Saved GDI+ states of the active [`Graphics::clip_rect`] calls, so a
    /// nested clip (a chip inside a ListView, a control inside a panel)
    /// restores the outer rect instead of clearing all clipping.
    clips: std::cell::RefCell<Vec<*mut c_void>>,
    /// Pixels behind the context when it paints on a DIB section.
    canvas: Option<(*mut u32, i32, i32)>,
}

impl Graphics {
    /// Create a GDI+ graphics context from an HDC.
    pub fn from_hdc(hdc: *mut c_void) -> Option<Graphics> {
        if !ensure_started() {
            return None;
        }
        let mut ptr = std::ptr::null_mut();
        let status = unsafe { GdipCreateFromHDC(hdc, &mut ptr) };
        Self::set_up(status, ptr)
    }

    /// Draw into `image` (see [`Image::blank`]).
    pub fn from_image(image: &Image) -> Option<Graphics> {
        let mut ptr = std::ptr::null_mut();
        let status = unsafe { GdipGetImageGraphicsContext(image.as_ptr(), &mut ptr) };
        Self::set_up(status, ptr)
    }

    fn set_up(status: GpStatus, ptr: *mut GpGraphics) -> Option<Graphics> {
        if status != 0 || ptr.is_null() {
            return None;
        }
        unsafe {
            GdipSetSmoothingMode(ptr, SMOOTHING_ANTIALIAS);
            GdipSetTextRenderingHint(ptr, TEXT_HINT_ANTIALIAS_GRIDFIT);
            GdipSetInterpolationMode(ptr, INTERPOLATION_HIGH_QUALITY_BICUBIC);
            GdipSetPixelOffsetMode(ptr, PIXEL_OFFSET_HALF);
        }
        Some(Graphics { ptr, clips: std::cell::RefCell::new(Vec::new()), canvas: None })
    }

    /// `pixels`: the bits of the 32bpp top-down DIB section selected in the HDC.
    pub fn set_canvas(&mut self, pixels: *mut u32, w: i32, h: i32) {
        self.canvas = Some((pixels, w, h));
    }

    /// Pixels (`0x00RRGGBB`), width and height, with everything already drawn.
    pub fn canvas(&self) -> Option<(*mut u32, i32, i32)> {
        const FLUSH_SYNC: i32 = 1;
        let canvas = self.canvas?;
        unsafe {
            GdipFlush(self.ptr, FLUSH_SYNC);
            crate::GdiFlush();
        }
        Some(canvas)
    }

    pub fn clear(&self, argb: ARGB) {
        unsafe {
            GdipGraphicsClear(self.ptr, argb);
        }
    }

    /// Offset subsequent drawing coordinates in device pixels.
    pub fn translate(&self, dx: f32, dy: f32) {
        // MatrixOrderAppend = 1. The graphics context starts with an identity
        // transform, so appending keeps the requested offset in device space.
        unsafe {
            GdipTranslateWorldTransform(self.ptr, dx, dy, 1);
        }
    }

    /// Restrict every subsequent drawing call to `x,y,w,h` (device pixels).
    ///
    /// Used by the internal panels: a control that pokes out of its panel is
    /// clipped instead of painting over the rest of the window. Inside another
    /// `clip_rect` (a cell inside a ListView) it intersects with the outer one,
    /// so a cell cut by the scroll does not paint outside the grid.
    pub fn clip_rect(&self, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            let nested = !self.clips.borrow().is_empty();
            let mut state: *mut c_void = std::ptr::null_mut();
            if GdipSaveGraphics(self.ptr, &mut state) == 0 && !state.is_null() {
                self.clips.borrow_mut().push(state);
            }
            let mode = if nested { COMBINE_INTERSECT } else { COMBINE_REPLACE };
            GdipSetClipRect(self.ptr, x, y, w.max(0.0), h.max(0.0), mode);
        }
    }

    /// Draw through `matrices` (`m11 m12 m21 m22 dx dy`, outermost first) until
    /// the matching [`Graphics::reset_clip`].
    pub fn push_transform(&self, matrices: &[[f32; 6]]) {
        unsafe {
            let mut state: *mut c_void = std::ptr::null_mut();
            if GdipSaveGraphics(self.ptr, &mut state) != 0 || state.is_null() {
                state = std::ptr::null_mut();
            }
            // Se apila siempre: `reset_clip` tiene que sacar este y no otro.
            self.clips.borrow_mut().push(state);
            for m in matrices {
                let mut matrix: *mut c_void = std::ptr::null_mut();
                if GdipCreateMatrix2(m[0], m[1], m[2], m[3], m[4], m[5], &mut matrix) == 0 {
                    // MatrixOrderPrepend = 0: primero la de adentro.
                    GdipMultiplyWorldTransform(self.ptr, matrix, 0);
                    GdipDeleteMatrix(matrix);
                }
            }
            GdipSetTextRenderingHint(self.ptr, TEXT_HINT_ANTIALIAS);
        }
    }

    /// Runs `draw` and leaves everything it painted inside `area` at `opacity`
    /// (0..1): saves what was underneath and blends it back on top. Works for
    /// any drawing (text, images, lists) because the target is opaque.
    pub fn with_opacity(&self, area: crate::RECT, opacity: f32, draw: impl FnOnce()) {
        let mut pts = [[area.left as f32, area.top as f32], [area.right as f32, area.bottom as f32]];
        // CoordinateSpaceDevice = 2, CoordinateSpaceWorld = 0.
        unsafe { GdipTransformPoints(self.ptr, 2, 0, pts.as_mut_ptr(), 2) };
        let x = (pts[0][0].floor() as i32).max(0);
        let y = (pts[0][1].floor() as i32).max(0);
        let (w, h) = (pts[1][0].ceil() as i32 - x, pts[1][1].ceil() as i32 - y);
        if w <= 0 || h <= 0 {
            return;
        }
        let with_dc = |f: &dyn Fn(*mut c_void)| unsafe {
            let mut dc = std::ptr::null_mut();
            if GdipGetDC(self.ptr, &mut dc) == 0 {
                f(dc);
                GdipReleaseDC(self.ptr, dc);
            }
        };
        let saved = std::cell::Cell::new((std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()));
        with_dc(&|dc| unsafe {
            let mem = crate::CreateCompatibleDC(dc);
            let bmp = crate::CreateCompatibleBitmap(dc, w, h);
            let old = crate::SelectObject(mem, bmp);
            crate::BitBlt(mem, 0, 0, w, h, dc, x, y, crate::SRCCOPY);
            saved.set((mem, bmp, old));
        });
        draw();
        let (mem, bmp, old) = saved.get();
        let under = ((1.0 - opacity.clamp(0.0, 1.0)) * 255.0).round() as u32;
        with_dc(&|dc| unsafe {
            crate::GdiAlphaBlend(dc, x, y, w, h, mem, 0, 0, w, h, under << 16);
        });
        unsafe {
            crate::SelectObject(mem, old);
            crate::DeleteObject(bmp);
            crate::DeleteDC(mem);
        }
    }

    /// Undo the last [`Graphics::clip_rect`] or [`Graphics::push_transform`].
    pub fn reset_clip(&self) {
        unsafe {
            if let Some(state) = self.clips.borrow_mut().pop() {
                GdipRestoreGraphics(self.ptr, state);
            } else {
                GdipResetClip(self.ptr);
            }
        }
    }

    pub fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, argb: ARGB) {
        unsafe {
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb, &mut brush) == 0 && !brush.is_null() {
                GdipFillRectangle(self.ptr, brush, x, y, w, h);
                GdipDeleteBrush(brush);
            }
        }
    }

    pub fn fill_round_rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, argb: ARGB) {
        self.fill_round_rect_tb(x, y, w, h, radius, radius, argb);
    }

    /// `fill_round_rect` with one radius on top and another at the bottom.
    pub fn fill_round_rect_tb(&self, x: f32, y: f32, w: f32, h: f32, top: f32, bottom: f32, argb: ARGB) {
        unsafe {
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb, &mut brush) != 0 || brush.is_null() {
                return;
            }
            let path = round_rect_path_tb(x, y, w, h, top, bottom);
            if !path.is_null() {
                GdipFillPath(self.ptr, brush, path);
                GdipDeletePath(path);
            }
            GdipDeleteBrush(brush);
        }
    }

    /// CSS `linear-gradient(<angle>, <stops>)` inside a rounded box. `stops` go
    /// from 0 to 1 in order.
    pub fn fill_round_rect_stops(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, angle: f32, stops: &[(f32, ARGB)]) {
        let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return };
        // The gradient line of CSS: the corners get exactly the end colours.
        let (sin, cos) = angle.to_radians().sin_cos();
        let half = ((w * sin).abs() + (h * cos).abs()) * 0.5 + 1.0;
        let (cx, cy) = (x + w * 0.5, y + h * 0.5);
        let from = [cx - sin * half, cy + cos * half];
        let to = [cx + sin * half, cy - cos * half];
        // GDI+ wants the first stop at 0 and the last one at 1.
        let mut colors = vec![first.1];
        let mut at = vec![0.0f32];
        for (pos, color) in stops {
            colors.push(*color);
            at.push(pos.clamp(0.0, 1.0));
        }
        colors.push(last.1);
        at.push(1.0);
        unsafe {
            let mut brush: *mut GpLineGradient = std::ptr::null_mut();
            if GdipCreateLineBrush(&from, &to, first.1, last.1, WRAP_MODE_TILE, &mut brush) != 0 || brush.is_null() {
                return;
            }
            GdipSetLinePresetBlend(brush, colors.as_ptr(), at.as_ptr(), colors.len() as i32);
            let path = round_rect_path_tb(x, y, w, h, radius, radius);
            if !path.is_null() {
                GdipFillPath(self.ptr, brush, path);
                GdipDeletePath(path);
            }
            GdipDeleteBrush(brush);
        }
    }

    /// Ellipse that fades from `inner` (centre) to `outer` (edge).
    pub fn fill_radial(&self, x: f32, y: f32, w: f32, h: f32, inner: ARGB, outer: ARGB) {
        unsafe {
            let mut path: *mut GpPath = std::ptr::null_mut();
            if GdipCreatePath(FILL_WINDING, &mut path) != 0 || path.is_null() {
                return;
            }
            GdipAddPathEllipse(path, x, y, w, h);
            let mut brush: *mut GpBrush = std::ptr::null_mut();
            if GdipCreatePathGradientFromPath(path, &mut brush) == 0 && !brush.is_null() {
                let mut count = 1;
                GdipSetPathGradientCenterColor(brush, inner);
                GdipSetPathGradientSurroundColorsWithCount(brush, &outer, &mut count);
                GdipFillPath(self.ptr, brush, path);
                GdipDeleteBrush(brush);
            }
            GdipDeletePath(path);
        }
    }

    /// Pestaña vertical pegada al contenido: esquinas izquierdas con radio
    /// `radius`, borde derecho recto y, si `flare > 0`, dos curvas cóncavas
    /// por fuera (arriba y abajo del borde derecho) que la funden con lo que
    /// está a la derecha.
    pub fn fill_tab_flared(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, flare: f32, argb: ARGB) {
        unsafe {
            let mut path: *mut GpPath = std::ptr::null_mut();
            if GdipCreatePath(FILL_WINDING, &mut path) != 0 || path.is_null() {
                return;
            }
            let r = radius.max(0.0).min(w / 2.0).min(h / 2.0);
            let f = flare.max(0.0);
            let right = x + w;
            if f >= 0.5 {
                // Curva de arriba: desde el borde derecho, `f` por encima.
                GdipAddPathArc(path, right - 2.0 * f, y - 2.0 * f, 2.0 * f, 2.0 * f, 0.0, 90.0);
            } else {
                GdipAddPathLine(path, right, y, right, y);
            }
            if r >= 0.5 {
                GdipAddPathArc(path, x, y, 2.0 * r, 2.0 * r, 270.0, -90.0);
                GdipAddPathArc(path, x, y + h - 2.0 * r, 2.0 * r, 2.0 * r, 180.0, -90.0);
            } else {
                GdipAddPathLine(path, x, y, x, y + h);
            }
            if f >= 0.5 {
                GdipAddPathArc(path, right - 2.0 * f, y + h, 2.0 * f, 2.0 * f, 270.0, 90.0);
            } else {
                GdipAddPathLine(path, right, y + h, right, y + h);
            }
            GdipClosePathFigure(path);
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb, &mut brush) == 0 && !brush.is_null() {
                GdipFillPath(self.ptr, brush, path);
                GdipDeleteBrush(brush);
            }
            GdipDeletePath(path);
        }
    }

    /// Polígono relleno (flechita de un tooltip).
    pub fn fill_polygon(&self, points: &[(f32, f32)], argb: ARGB) {
        if points.len() < 3 {
            return;
        }
        unsafe {
            let mut path: *mut GpPath = std::ptr::null_mut();
            if GdipCreatePath(FILL_WINDING, &mut path) != 0 || path.is_null() {
                return;
            }
            for pair in points.windows(2) {
                GdipAddPathLine(path, pair[0].0, pair[0].1, pair[1].0, pair[1].1);
            }
            GdipClosePathFigure(path);
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb, &mut brush) == 0 && !brush.is_null() {
                GdipFillPath(self.ptr, brush, path);
                GdipDeleteBrush(brush);
            }
            GdipDeletePath(path);
        }
    }

    /// Dibuja un ícono de un solo color (PNG con transparencia) teñido de
    /// `argb`: conserva la forma (alfa) y reemplaza el color.
    pub fn draw_image_tinted(&self, image: *mut GpImage, x: i32, y: i32, w: i32, h: i32, argb: ARGB) {
        if image.is_null() {
            return;
        }
        unsafe {
            let (mut iw, mut ih) = (0u32, 0u32);
            if GdipGetImageWidth(image, &mut iw) != 0 || GdipGetImageHeight(image, &mut ih) != 0 {
                return;
            }
            let mut attrs: *mut c_void = std::ptr::null_mut();
            if GdipCreateImageAttributes(&mut attrs) != 0 || attrs.is_null() {
                GdipDrawImageRectI(self.ptr, image, x, y, w, h);
                return;
            }
            let c = |shift: u32| ((argb >> shift) & 0xFF) as f32 / 255.0;
            // Fila 3 = alfa de origen * alfa del color; fila 4 = color fijo.
            let m: [REAL; 25] = [
                0.0, 0.0, 0.0, 0.0, 0.0,
                0.0, 0.0, 0.0, 0.0, 0.0,
                0.0, 0.0, 0.0, 0.0, 0.0,
                0.0, 0.0, 0.0, c(24), 0.0,
                c(16), c(8), c(0), 0.0, 1.0,
            ];
            GdipSetImageAttributesColorMatrix(attrs, 0, 1, &m, std::ptr::null(), 0);
            GdipDrawImageRectRectI(
                self.ptr, image, x, y, w, h, 0, 0, iw as i32, ih as i32, 2, attrs,
                std::ptr::null_mut(), std::ptr::null_mut(),
            );
            GdipDisposeImageAttributes(attrs);
        }
    }

    /// Vertical gradient (top -> bottom) inside a rounded rectangle.
    pub fn fill_round_rect_gradient(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        top: ARGB,
        bottom: ARGB,
    ) {
        self.fill_round_rect_gradient_tb(x, y, w, h, radius, radius, top, bottom);
    }

    /// `fill_round_rect_gradient` with separate top and bottom radii.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_round_rect_gradient_tb(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        radius_bottom: f32,
        top: ARGB,
        bottom: ARGB,
    ) {
        unsafe {
            let rect = GpRectF::new(x, y, w, h);
            let mut brush: *mut GpLineGradient = std::ptr::null_mut();
            let status = GdipCreateLineBrushFromRect(
                &rect,
                top,
                bottom,
                GRADIENT_VERTICAL,
                WRAP_MODE_TILE,
                &mut brush,
            );
            if status != 0 || brush.is_null() {
                // Fall back to a solid fill.
                self.fill_round_rect_tb(x, y, w, h, radius, radius_bottom, top);
                return;
            }
            let path = round_rect_path_tb(x, y, w, h, radius, radius_bottom);
            if !path.is_null() {
                GdipFillPath(self.ptr, brush, path);
                GdipDeletePath(path);
            }
            GdipDeleteBrush(brush);
        }
    }

    pub fn stroke_round_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        width: f32,
        argb: ARGB,
    ) {
        self.stroke_round_rect_tb(x, y, w, h, radius, radius, width, argb);
    }

    /// `stroke_round_rect` with separate top and bottom radii.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_round_rect_tb(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        radius_bottom: f32,
        width: f32,
        argb: ARGB,
    ) {
        if width <= 0.0 || (argb >> 24) == 0 {
            return;
        }
        unsafe {
            let mut pen: *mut GpPen = std::ptr::null_mut();
            if GdipCreatePen1(argb, width, UNIT_PIXEL, &mut pen) != 0 || pen.is_null() {
                return;
            }
            // Inset by half the stroke width so the stroke stays inside the box.
            let inset = width / 2.0;
            let path = round_rect_path_tb(
                x + inset,
                y + inset,
                (w - width).max(0.5),
                (h - width).max(0.5),
                (radius - inset).max(0.0),
                (radius_bottom - inset).max(0.0),
            );
            if !path.is_null() {
                GdipDrawPath(self.ptr, pen, path);
                GdipDeletePath(path);
            }
            GdipDeletePen(pen);
        }
    }

    pub fn fill_ellipse(&self, x: f32, y: f32, w: f32, h: f32, argb: ARGB) {
        unsafe {
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb, &mut brush) == 0 && !brush.is_null() {
                GdipFillEllipse(self.ptr, brush, x, y, w, h);
                GdipDeleteBrush(brush);
            }
        }
    }

    pub fn stroke_ellipse(&self, x: f32, y: f32, w: f32, h: f32, width: f32, argb: ARGB) {
        if width <= 0.0 {
            return;
        }
        unsafe {
            let mut pen: *mut GpPen = std::ptr::null_mut();
            if GdipCreatePen1(argb, width, UNIT_PIXEL, &mut pen) == 0 && !pen.is_null() {
                GdipDrawEllipse(self.ptr, pen, x, y, w, h);
                GdipDeletePen(pen);
            }
        }
    }

    /// Arc of the ellipse in `(x, y, w, h)` with round caps. Angles in
    /// degrees, 0 = 3 o'clock, positive sweep = clockwise.
    pub fn stroke_arc(&self, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32, width: f32, argb: ARGB) {
        if width <= 0.0 || sweep == 0.0 {
            return;
        }
        const LINE_CAP_ROUND: i32 = 2;
        unsafe {
            let mut pen: *mut GpPen = std::ptr::null_mut();
            if GdipCreatePen1(argb, width, UNIT_PIXEL, &mut pen) == 0 && !pen.is_null() {
                GdipSetPenStartCap(pen, LINE_CAP_ROUND);
                GdipSetPenEndCap(pen, LINE_CAP_ROUND);
                GdipDrawArc(self.ptr, pen, x, y, w, h, start, sweep);
                GdipDeletePen(pen);
            }
        }
    }

    pub fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, argb: ARGB) {
        unsafe {
            let mut pen: *mut GpPen = std::ptr::null_mut();
            if GdipCreatePen1(argb, width, UNIT_PIXEL, &mut pen) == 0 && !pen.is_null() {
                GdipDrawLine(self.ptr, pen, x1, y1, x2, y2);
                GdipDeletePen(pen);
            }
        }
    }

    /// A rounded box with a rectangular hole.
    fn fill_round_ring(&self, (x, y, w, h): (f32, f32, f32, f32), radius: f32, hole: (f32, f32, f32, f32), argb: ARGB) {
        const FILL_ALTERNATE: i32 = 0;
        unsafe {
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb, &mut brush) != 0 || brush.is_null() {
                return;
            }
            let path = round_rect_path_tb(x, y, w, h, radius, radius);
            if !path.is_null() {
                GdipSetPathFillMode(path, FILL_ALTERNATE);
                GdipAddPathRectangle(path, hole.0, hole.1, hole.2, hole.3);
                GdipFillPath(self.ptr, brush, path);
                GdipDeletePath(path);
            }
            GdipDeleteBrush(brush);
        }
    }

    /// Soft drop shadow built from stacked rounded rectangles.
    ///
    /// `blur` is the spread in pixels, `dy` pushes it down. Between six and
    /// twelve layers give a smooth halo without a real blur pass.
    pub fn shadow_round_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        blur: i32,
        dy: i32,
        argb: ARGB,
    ) {
        let base_alpha = ((argb >> 24) & 0xFF) as f32;
        if base_alpha <= 0.0 || blur <= 0 {
            return;
        }
        let rgb = argb & 0x00FF_FFFF;
        let layers = blur.clamp(3, 16);
        let per_layer = (base_alpha * 2.2 / layers as f32).min(255.0);
        // Every layer covers the middle: painted once, with what they add up
        // to, a big window costs little more than its edges.
        let m = radius.max(0.0).ceil() + 1.0;
        let (ix, iy, iw, ih) = ((x + m).ceil(), (y + dy as f32 + m).ceil(), (w - 2.0 * m).floor() - 1.0, (h - 2.0 * m).floor() - 1.0);
        let on_pixels = self.scale() == 1.0 && {
            let ((ox, oy), (ax, ay)) = (self.to_device(0.0, 0.0), self.to_device(1.0, 1.0));
            ox.fract() == 0.0 && oy.fract() == 0.0 && (ax - ox, ay - oy) == (1.0, 1.0)
        };
        let hollow = on_pixels && iw > 32.0 && ih > 32.0;
        let mut through = 1.0f32;
        for i in (0..layers).rev() {
            let t = i as f32 / layers as f32;
            // Outer layers are lighter; the inner ones pile up.
            let a = (per_layer * (1.0 - t).powi(2)).max(2.0) as u32;
            let e = i as f32 * 0.9;
            let color = (a << 24) | rgb;
            let (lx, ly, lw, lh) = (x - e, y - e + dy as f32, w + 2.0 * e, h + 2.0 * e);
            if !hollow {
                self.fill_round_rect(lx, ly, lw, lh, radius + e, color);
                continue;
            }
            through *= 1.0 - a.min(255) as f32 / 255.0;
            self.fill_round_ring((lx, ly, lw, lh), radius + e, (ix, iy, iw, ih), color);
        }
        if hollow {
            self.fill_rect(ix, iy, iw, ih, (((1.0 - through) * 255.0).round() as u32) << 24 | rgb);
        }
    }

    pub fn draw_text(
        &self,
        text: &str,
        rect: GpRectF,
        font: *mut GpFont,
        argb: ARGB,
        halign: HAlign,
        valign: VAlign,
    ) {
        self.draw_text_ex(text, rect, font, argb, halign, valign, true);
    }

    /// Like [`Graphics::draw_text`], but lets the caller allow word wrapping.
    ///
    /// AHK v2 multi-line Edit controls wrap by default and `-Wrap` turns it
    /// off, so the GUI layer needs a way to clear `StringFormatFlagsNoWrap`.
    /// Passing `no_wrap = true` keeps the original single-line behaviour.
    pub fn draw_text_ex(
        &self,
        text: &str,
        rect: GpRectF,
        font: *mut GpFont,
        argb: ARGB,
        halign: HAlign,
        valign: VAlign,
        no_wrap: bool,
    ) {
        self.draw_text_with_trimming(
            text,
            rect,
            font,
            argb,
            halign,
            valign,
            no_wrap,
            STRING_TRIMMING_NONE,
        );
    }

    /// Draw single-line text with an ellipsis when it does not fit its layout
    /// rectangle. Useful for table cells whose content must stay in its column.
    pub fn draw_text_trimmed(
        &self,
        text: &str,
        rect: GpRectF,
        font: *mut GpFont,
        argb: ARGB,
        halign: HAlign,
        valign: VAlign,
    ) {
        self.draw_text_with_trimming(
            text,
            rect,
            font,
            argb,
            halign,
            valign,
            true,
            STRING_TRIMMING_ELLIPSIS_CHARACTER,
        );
    }

    fn draw_text_with_trimming(
        &self,
        text: &str,
        rect: GpRectF,
        font: *mut GpFont,
        argb: ARGB,
        halign: HAlign,
        valign: VAlign,
        no_wrap: bool,
        trimming: i32,
    ) {
        if text.is_empty() || font.is_null() {
            return;
        }
        unsafe {
            let mut fmt: *mut GpStringFormat = std::ptr::null_mut();
            if GdipCreateStringFormat(0, 0, &mut fmt) != 0 || fmt.is_null() {
                return;
            }
            GdipSetStringFormatAlign(fmt, halign.gp());
            GdipSetStringFormatLineAlign(fmt, valign.gp());
            GdipSetStringFormatFlags(fmt, if no_wrap { STRING_FORMAT_NO_WRAP } else { 0 });
            GdipSetStringFormatTrimming(fmt, trimming);

            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb, &mut brush) == 0 && !brush.is_null() {
                let units = crate::wide(text);
                GdipDrawString(
                    self.ptr,
                    units.as_ptr(),
                    (units.len() as i32) - 1,
                    font,
                    &rect,
                    fmt,
                    brush,
                );
                GdipDeleteBrush(brush);
            }
            GdipDeleteStringFormat(fmt);
        }
    }

    /// Width, in pixels, of `text` rendered with `font`.
    pub fn measure_text(&self, text: &str, font: *mut GpFont) -> f32 {
        if text.is_empty() || font.is_null() {
            return 0.0;
        }
        unsafe {
            let mut fmt: *mut GpStringFormat = std::ptr::null_mut();
            if GdipCreateStringFormat(0, 0, &mut fmt) != 0 || fmt.is_null() {
                return 0.0;
            }
            GdipSetStringFormatFlags(fmt, STRING_FORMAT_NO_WRAP);
            let units = crate::wide(text);
            let rect = GpRectF::new(0.0, 0.0, 100000.0, 100000.0);
            let mut bounding = GpRectF::default();
            let mut fitted: i32 = 0;
            let mut lines: i32 = 0;
            let status = GdipMeasureString(
                self.ptr,
                units.as_ptr(),
                (units.len() as i32) - 1,
                font,
                &rect,
                fmt,
                &mut bounding,
                &mut fitted,
                &mut lines,
            );
            GdipDeleteStringFormat(fmt);
            if status == 0 {
                bounding.width
            } else {
                0.0
            }
        }
    }

    /// Exact horizontal advance of `text` for an Edit control. Unlike
    /// `measure_text`, this uses the SAME string format as
    /// `draw_text_exact`, so the caret and the selection highlight land on
    /// the real glyph boundaries (no GDI+ side-bearing padding, trailing
    /// spaces included).
    pub fn measure_text_exact(&self, text: &str, font: *mut GpFont) -> f32 {
        if text.is_empty() || font.is_null() {
            return 0.0;
        }
        unsafe {
            let fmt = edit_string_format();
            if fmt.is_null() {
                return self.measure_text(text, font);
            }
            let units = crate::wide(text);
            let rect = GpRectF::new(0.0, 0.0, 100000.0, 100000.0);
            let mut bounding = GpRectF::default();
            let mut fitted: i32 = 0;
            let mut lines: i32 = 0;
            let status = GdipMeasureString(
                self.ptr,
                units.as_ptr(),
                (units.len() as i32) - 1,
                font,
                &rect,
                fmt,
                &mut bounding,
                &mut fitted,
                &mut lines,
            );
            GdipDeleteStringFormat(fmt);
            if status == 0 {
                bounding.width
            } else {
                self.measure_text(text, font)
            }
        }
    }

    /// Draw one visual line of an Edit with the exact same format used by
    /// `measure_text_exact`. Text starts exactly at `(x, y)` (Near/Near),
    /// so `x + measure_text_exact(prefix)` is the caret's x coordinate.
    pub fn draw_text_exact(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        font: *mut GpFont,
        argb: ARGB,
    ) {
        if text.is_empty() || font.is_null() || w <= 0.0 || h <= 0.0 {
            return;
        }
        unsafe {
            let fmt = edit_string_format();
            if fmt.is_null() {
                return;
            }
            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb, &mut brush) == 0 && !brush.is_null() {
                let units = crate::wide(text);
                let rect = GpRectF::new(x, y, w, h);
                GdipDrawString(
                    self.ptr,
                    units.as_ptr(),
                    (units.len() as i32) - 1,
                    font,
                    &rect,
                    fmt,
                    brush,
                );
                GdipDeleteBrush(brush);
            }
            GdipDeleteStringFormat(fmt);
        }
    }

    /// Draw a bitmap previously created with [`create_bitmap_from_file`].
    pub fn draw_image(&self, image: *mut GpImage, x: i32, y: i32, w: i32, h: i32) {
        const INTERPOLATION_NEAREST: i32 = 5;
        if image.is_null() {
            return;
        }
        let (mut iw, mut ih) = (0u32, 0u32);
        unsafe {
            GdipGetImageWidth(image, &mut iw);
            GdipGetImageHeight(image, &mut ih);
            // Same size: no resampling, so a full-window picture stays cheap.
            let exact = (iw as i32, ih as i32) == (w, h) && self.scale() == 1.0;
            if exact {
                GdipSetInterpolationMode(self.ptr, INTERPOLATION_NEAREST);
            }
            GdipDrawImageRectI(self.ptr, image, x, y, w, h);
            if exact {
                GdipSetInterpolationMode(self.ptr, INTERPOLATION_HIGH_QUALITY_BICUBIC);
            }
        }
    }

    /// Device pixels per unit through the current transform.
    pub fn scale(&self) -> f32 {
        let (a, b) = (self.to_device(0.0, 0.0), self.to_device(1.0, 0.0));
        let s = (b.0 - a.0).hypot(b.1 - a.1);
        if (s - 1.0).abs() < 1e-3 { 1.0 } else { s }
    }

    /// Draw `image` 1:1 at the origin with its alpha multiplied by `opacity`.
    pub fn draw_layer(&self, image: &Image, opacity: f32) {
        let Some((w, h)) = image.size() else { return };
        let mut m: [REAL; 25] = [0.0; 25];
        for i in 0..5 {
            m[i * 6] = 1.0;
        }
        m[18] = opacity;
        unsafe {
            let mut attrs: *mut c_void = std::ptr::null_mut();
            if GdipCreateImageAttributes(&mut attrs) != 0 {
                return;
            }
            GdipSetImageAttributesColorMatrix(attrs, 0, 1, &m, std::ptr::null(), 0);
            let (w, h) = (w as i32, h as i32);
            GdipDrawImageRectRectI(
                self.ptr, image.as_ptr(), 0, 0, w, h, 0, 0, w, h, 2, attrs,
                std::ptr::null_mut(), std::ptr::null_mut(),
            );
            GdipDisposeImageAttributes(attrs);
        }
    }

    pub fn fill_path(&self, path: &Path, paint: &Paint) {
        unsafe {
            let brush = paint.brush(path);
            if !brush.is_null() {
                GdipFillPath(self.ptr, brush, path.ptr);
                GdipDeleteBrush(brush);
            }
        }
    }

    /// `round_cap` / `round_join`: round ends and corners; otherwise flat/miter.
    pub fn stroke_path(&self, path: &Path, argb: ARGB, width: f32, round_cap: bool, round_join: bool) {
        const UNIT_WORLD: i32 = 0;
        unsafe {
            let mut pen: *mut GpPen = std::ptr::null_mut();
            if width > 0.0 && GdipCreatePen1(argb, width, UNIT_WORLD, &mut pen) == 0 && !pen.is_null() {
                let cap = if round_cap { 2 } else { 0 };
                GdipSetPenStartCap(pen, cap);
                GdipSetPenEndCap(pen, cap);
                GdipSetPenLineJoin(pen, if round_join { 2 } else { 0 });
                GdipDrawPath(self.ptr, pen, path.ptr);
                GdipDeletePen(pen);
            }
        }
    }

    /// Fill a rounded box with `image` placed 1:1 at `(ix, iy)`.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_round_rect_image(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, image: &Image, ix: f32, iy: f32) {
        const WRAP_MODE_TILE_FLIP_XY: i32 = 3;
        unsafe {
            let mut brush: *mut GpBrush = std::ptr::null_mut();
            if GdipCreateTexture(image.as_ptr(), WRAP_MODE_TILE_FLIP_XY, &mut brush) != 0 || brush.is_null() {
                return;
            }
            GdipTranslateTextureTransform(brush, ix, iy, 0);
            let path = round_rect_path_tb(x, y, w, h, radius, radius);
            if !path.is_null() {
                GdipFillPath(self.ptr, brush, path);
                GdipDeletePath(path);
            }
            GdipDeleteBrush(brush);
        }
    }

    /// Where the point lands in device pixels, through the current transform.
    pub fn to_device(&self, x: f32, y: f32) -> (f32, f32) {
        let mut p = [[x, y]];
        unsafe { GdipTransformPoints(self.ptr, 2, 0, p.as_mut_ptr(), 1) };
        // GDI+ counts from pixel centres (`PIXEL_OFFSET_HALF`); we, from edges.
        (p[0][0] + 0.5, p[0][1] + 0.5)
    }
}

/// How [`Graphics::fill_path`] paints. Gradient geometry is in the coordinates
/// of the path; stops go from 0 to 1 and the end colours extend outwards.
pub enum Paint<'a> {
    Solid(ARGB),
    Linear { from: (f32, f32), to: (f32, f32), stops: &'a [(f32, ARGB)] },
    Radial { cx: f32, cy: f32, rx: f32, ry: f32, stops: &'a [(f32, ARGB)] },
}

impl Paint<'_> {
    unsafe fn brush(&self, path: &Path) -> *mut GpBrush {
        let mut brush: *mut GpBrush = std::ptr::null_mut();
        let [l, t, r, b] = path.bounds;
        let corners = [(l, t), (r, t), (r, b), (l, b)];
        let solid = |argb: ARGB| {
            let mut brush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(argb, &mut brush);
            brush
        };
        // GDI+ repeats a gradient outside its ends: stretch it to cover the path.
        match *self {
            Paint::Solid(argb) => return solid(argb),
            Paint::Linear { from, to, stops } => {
                let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return brush };
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                let len2 = dx * dx + dy * dy;
                if len2 < 1e-9 {
                    return solid(last.1);
                }
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for (x, y) in corners {
                    let at = ((x - from.0) * dx + (y - from.1) * dy) / len2;
                    lo = lo.min(at);
                    hi = hi.max(at);
                }
                let (lo, hi) = (lo - 0.01, hi + 0.01);
                let a = [from.0 + dx * lo, from.1 + dy * lo];
                let b = [from.0 + dx * hi, from.1 + dy * hi];
                let mut colors = vec![first.1];
                let mut at = vec![0.0];
                for (pos, color) in stops {
                    colors.push(*color);
                    at.push((pos.clamp(0.0, 1.0) - lo) / (hi - lo));
                }
                colors.push(last.1);
                at.push(1.0);
                if GdipCreateLineBrush(&a, &b, first.1, last.1, WRAP_MODE_TILE, &mut brush) == 0 {
                    GdipSetLinePresetBlend(brush, colors.as_ptr(), at.as_ptr(), colors.len() as i32);
                }
            }
            Paint::Radial { cx, cy, rx, ry, stops } => {
                let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return brush };
                if rx <= 0.0 || ry <= 0.0 {
                    return solid(last.1);
                }
                let mut k = 1.0f32;
                for (x, y) in corners {
                    k = k.max((((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt());
                }
                let k = k * 1.01;
                // Here 0 is the edge and 1 the centre.
                let mut colors = vec![last.1];
                let mut at = vec![0.0];
                for (pos, color) in stops.iter().rev() {
                    colors.push(*color);
                    at.push(1.0 - pos.clamp(0.0, 1.0) / k);
                }
                colors.push(first.1);
                at.push(1.0);
                let Some(mut edge) = Path::new(false) else { return brush };
                edge.ellipse(cx, cy, rx * k, ry * k);
                if GdipCreatePathGradientFromPath(edge.ptr, &mut brush) == 0 {
                    GdipSetPathGradientPresetBlend(brush, colors.as_ptr(), at.as_ptr(), colors.len() as i32);
                }
            }
        }
        brush
    }
}

/// RAII wrapper around `GpPath`, with the bounds of what was added.
pub struct Path {
    ptr: *mut GpPath,
    at: (f32, f32),
    start: (f32, f32),
    /// left, top, right, bottom.
    pub bounds: [f32; 4],
}

impl Path {
    pub fn new(even_odd: bool) -> Option<Path> {
        if !ensure_started() {
            return None;
        }
        let mut ptr: *mut GpPath = std::ptr::null_mut();
        let mode = if even_odd { 0 } else { FILL_WINDING };
        let ok = unsafe { GdipCreatePath(mode, &mut ptr) } == 0 && !ptr.is_null();
        let empty = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        ok.then_some(Path { ptr, at: (0.0, 0.0), start: (0.0, 0.0), bounds: empty })
    }

    fn grow(&mut self, x: f32, y: f32) {
        let b = &mut self.bounds;
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        unsafe { GdipStartPathFigure(self.ptr) };
        self.at = (x, y);
        self.start = self.at;
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        self.grow(self.at.0, self.at.1);
        self.grow(x, y);
        unsafe { GdipAddPathLine(self.ptr, self.at.0, self.at.1, x, y) };
        self.at = (x, y);
    }

    pub fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x0, y0) = self.at;
        for i in 0..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.grow(a * x0 + b * x1 + c * x2 + d * x, a * y0 + b * y1 + c * y2 + d * y);
        }
        unsafe { GdipAddPathBezier(self.ptr, x0, y0, x1, y1, x2, y2, x, y) };
        self.at = (x, y);
    }

    pub fn close(&mut self) {
        unsafe { GdipClosePathFigure(self.ptr) };
        self.at = self.start;
    }

    pub fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) {
        self.grow(cx - rx, cy - ry);
        self.grow(cx + rx, cy + ry);
        unsafe { GdipAddPathEllipse(self.ptr, cx - rx, cy - ry, rx * 2.0, ry * 2.0) };
    }
}

impl Drop for Path {
    fn drop(&mut self) {
        unsafe { GdipDeletePath(self.ptr) };
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe {
            for state in self.clips.borrow_mut().drain(..).rev() {
                GdipRestoreGraphics(self.ptr, state);
            }
            GdipDeleteGraphics(self.ptr);
        }
    }
}

// ---------------------------------------------------------------------------
// Fonts
// ---------------------------------------------------------------------------

/// RAII wrapper around `GpFontFamily`.
pub struct FontFamily {
    ptr: *mut GpFontFamily,
}

impl FontFamily {
    /// Load a font family by face name, falling back to the generic sans serif.
    pub fn new(name: &str) -> Option<FontFamily> {
        Self::styled(name, false)
    }

    /// Como `new`, pero entre las fuentes de `fonts\` elige la cara del
    /// estilo pedido ("Plus Jakarta Sans" Regular o Bold son archivos distintos).
    pub fn styled(name: &str, bold: bool) -> Option<FontFamily> {
        if !ensure_started() {
            return None;
        }
        unsafe {
            let wide = crate::wide(name);
            let mut ptr: *mut GpFontFamily = std::ptr::null_mut();
            let faces = PRIVATE_FONTS.get().map(Vec::as_slice).unwrap_or(&[]);
            let same = |f: &&PrivateFace| f.family.eq_ignore_ascii_case(name.trim());
            // Orden: la cara propia del estilo pedido, la fuente de Windows y,
            // por último, otra cara propia de la familia. Antes la otra cara iba
            // antes que Windows: si el instalador no copió JetBrainsMono-Regular
            // (Windows ya la tenía), "JetBrains Mono" normal salía de la colección
            // que solo tiene la Bold, GdipCreateFont fallaba y el texto no se veía.
            let exact = faces.iter().filter(same).find(|f| f.bold == bold);
            let other = faces.iter().filter(same).find(|f| f.bold != bold);
            let from = |coll: *mut c_void, ptr: &mut *mut GpFontFamily| {
                *ptr = std::ptr::null_mut();
                GdipCreateFontFamilyFromName(wide.as_ptr(), coll, ptr) == 0 && !ptr.is_null()
            };
            let found = exact.is_some_and(|f| from(f.coll as *mut c_void, &mut ptr))
                || from(std::ptr::null_mut(), &mut ptr)
                || other.is_some_and(|f| from(f.coll as *mut c_void, &mut ptr));
            if !found {
                ptr = std::ptr::null_mut();
                if GdipGetGenericFontFamilySansSerif(&mut ptr) != 0 || ptr.is_null() {
                    return None;
                }
            }
            Some(FontFamily { ptr })
        }
    }

    pub fn as_ptr(&self) -> *mut GpFontFamily {
        self.ptr
    }

    /// La sans serif genérica de Windows: el último recurso para no dejar un
    /// texto sin dibujar.
    pub fn generic_sans() -> Option<FontFamily> {
        if !ensure_started() {
            return None;
        }
        let mut ptr: *mut GpFontFamily = std::ptr::null_mut();
        if unsafe { GdipGetGenericFontFamilySansSerif(&mut ptr) } != 0 || ptr.is_null() {
            return None;
        }
        Some(FontFamily { ptr })
    }
}

impl Drop for FontFamily {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteFontFamily(self.ptr);
        }
    }
}

/// RAII wrapper around `GpFont`.
pub struct Font {
    ptr: *mut GpFont,
}

impl Font {
    pub fn new(family: &FontFamily, size_px: f32, bold: bool) -> Option<Font> {
        Self::styled(family, size_px, bold, false)
    }

    pub fn styled(family: &FontFamily, size_px: f32, bold: bool, italic: bool) -> Option<Font> {
        unsafe {
            let style = bold as i32 | (italic as i32) << 1;
            let mut ptr: *mut GpFont = std::ptr::null_mut();
            let status = GdipCreateFont(family.as_ptr(), size_px, style, UNIT_PIXEL, &mut ptr);
            if status != 0 || ptr.is_null() {
                return None;
            }
            Some(Font { ptr })
        }
    }

    pub fn as_ptr(&self) -> *mut GpFont {
        self.ptr
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteFont(self.ptr);
        }
    }
}

/// RAII wrapper around a GDI+ bitmap loaded from disk.
pub struct Image {
    ptr: *mut GpBitmap,
}

impl Image {
    /// A GDI `HBITMAP` copy (alpha kept) for a native `Picture` control, like
    /// AHK's PNG/JPG/GIF support. The caller owns it (`DeleteObject`).
    pub fn to_hbitmap(&self) -> Option<*mut std::ffi::c_void> {
        let mut hbm = std::ptr::null_mut();
        let status = unsafe { GdipCreateHBITMAPFromBitmap(self.ptr, &mut hbm, 0) };
        (status == 0 && !hbm.is_null()).then_some(hbm)
    }

    /// An `HICON` of the whole image, alpha kept (`DestroyIcon` it).
    pub fn to_hicon(&self) -> Option<*mut std::ffi::c_void> {
        let mut icon = std::ptr::null_mut();
        let status = unsafe { GdipCreateHICONFromBitmap(self.ptr, &mut icon) };
        (status == 0 && !icon.is_null()).then_some(icon)
    }

    pub fn from_file(path: &str) -> Option<Image> {
        if !ensure_started() {
            return None;
        }
        unsafe {
            let wide = crate::wide(path);
            let mut ptr: *mut GpBitmap = std::ptr::null_mut();
            if GdipCreateBitmapFromFile(wide.as_ptr(), &mut ptr) != 0 || ptr.is_null() {
                return None;
            }
            Some(Image { ptr })
        }
    }

    /// Decodes a PNG (or other GDI+ format) from memory: the designer palette
    /// icons compiled into the executable, and the pictures of an `HtmlView`.
    /// `SHCreateMemStream` copies the bytes, so they can be dropped right away.
    pub fn from_bytes(bytes: &[u8]) -> Option<Image> {
        if bytes.is_empty() || !ensure_started() {
            return None;
        }
        unsafe {
            let stream = SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32);
            if stream.is_null() {
                return None;
            }
            let mut ptr: *mut GpBitmap = std::ptr::null_mut();
            let status = GdipCreateBitmapFromStream(stream, &mut ptr);
            // GDI+ decodes immediately; release the COM stream right away.
            let vtable = *(stream as *mut *mut usize);
            if !vtable.is_null() {
                let release: extern "system" fn(*mut std::ffi::c_void) -> u32 =
                    std::mem::transmute(*vtable.add(2));
                release(stream);
            }
            if status != 0 || ptr.is_null() {
                return None;
            }
            Some(Image { ptr })
        }
    }

    /// Transparent bitmap to draw into with [`Graphics::from_image`].
    pub fn blank(w: i32, h: i32) -> Option<Image> {
        Self::from_scan0(w, h, 0, PIXEL_FORMAT_32BPP_PARGB, std::ptr::null())
    }

    /// Opaque bitmap over `pixels` (`0x00RRGGBB`, top row first), used in place.
    ///
    /// # Safety
    /// `pixels` must hold `w * h` values and outlive the image.
    pub unsafe fn from_rgb(w: i32, h: i32, pixels: *const u32) -> Option<Image> {
        Self::from_scan0(w, h, w * 4, PIXEL_FORMAT_32BPP_RGB, pixels as *const u8)
    }

    fn from_scan0(w: i32, h: i32, stride: i32, format: i32, scan0: *const u8) -> Option<Image> {
        if w <= 0 || h <= 0 || !ensure_started() {
            return None;
        }
        let mut ptr: *mut GpBitmap = std::ptr::null_mut();
        let status = unsafe { GdipCreateBitmapFromScan0(w, h, stride, format, scan0, &mut ptr) };
        (status == 0 && !ptr.is_null()).then_some(Image { ptr })
    }

    pub fn as_ptr(&self) -> *mut GpImage {
        self.ptr as *mut GpImage
    }

    /// Ancho, alto y píxeles ARGB, achicando (por salto) a `max` px de lado.
    pub fn argb_pixels(&self, max: u32) -> Option<(u32, u32, Vec<ARGB>)> {
        let (w, h) = self.size()?;
        let step = w.max(h).div_ceil(max.max(1)).max(1);
        let (ow, oh) = (w.div_ceil(step), h.div_ceil(step));
        let mut out = Vec::with_capacity((ow * oh) as usize);
        for y in 0..oh {
            for x in 0..ow {
                let mut c: ARGB = 0;
                unsafe { GdipBitmapGetPixel(self.ptr, (x * step) as i32, (y * step) as i32, &mut c) };
                out.push(c);
            }
        }
        Some((ow, oh, out))
    }

    /// Pixel dimensions of the image.
    pub fn size(&self) -> Option<(u32, u32)> {
        unsafe {
            let mut w: u32 = 0;
            let mut h: u32 = 0;
            if GdipGetImageWidth(self.ptr as *mut GpImage, &mut w) != 0
                || GdipGetImageHeight(self.ptr as *mut GpImage, &mut h) != 0
            {
                return None;
            }
            Some((w, h))
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.ptr as *mut GpImage);
        }
    }
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// Rounded rectangle with one radius for the two top corners and another for
/// the two bottom ones (`radius: 10 10 0 0`, tabs glued to what is below).
unsafe fn round_rect_path_tb(x: f32, y: f32, w: f32, h: f32, top: f32, bottom: f32) -> *mut GpPath {
    let mut path: *mut GpPath = std::ptr::null_mut();
    if GdipCreatePath(FILL_WINDING, &mut path) != 0 || path.is_null() {
        return std::ptr::null_mut();
    }
    let clamp = |r: f32| r.max(0.0).min(w / 2.0).min(h / 2.0);
    let (rt, rb) = (clamp(top), clamp(bottom));
    if rt < 0.5 && rb < 0.5 {
        GdipAddPathRectangle(path, x, y, w, h);
        return path;
    }
    // Clockwise, starting at the top-left corner (9 o'clock). A corner under
    // half a pixel is a straight line to the corner point.
    let corner = |cx: f32, cy: f32, r: f32, start: f32| {
        if r < 0.5 {
            let (px, py) = match start as i32 {
                180 => (cx, cy),
                270 => (cx + w, cy),
                0 => (cx + w, cy + h),
                _ => (cx, cy + h),
            };
            GdipAddPathLine(path, px, py, px, py);
        } else {
            let d = r * 2.0;
            let (ax, ay) = match start as i32 {
                180 => (cx, cy),
                270 => (cx + w - d, cy),
                0 => (cx + w - d, cy + h - d),
                _ => (cx, cy + h - d),
            };
            GdipAddPathArc(path, ax, ay, d, d, start, 90.0);
        }
    };
    corner(x, y, rt, 180.0);
    corner(x, y, rt, 270.0);
    corner(x, y, rb, 0.0);
    corner(x, y, rb, 90.0);
    GdipClosePathFigure(path);
    path
}


#[cfg(test)]
mod edit_metric_tests {
    use super::*;

    /// S81-02: the advance of "MM" must be twice that of "M". With GDI+'s
    /// default format every measurement carries ~1/6 em of padding, so the
    /// caret landed that many pixels right of the last glyph.
    #[test]
    fn edit_measure_is_additive_without_padding() {
        let dc = unsafe { crate::CreateCompatibleDC(std::ptr::null_mut()) };
        let g = Graphics::from_hdc(dc).expect("gdi+");
        let fam = FontFamily::new("Segoe UI").expect("family");
        let font = Font::new(&fam, 20.0, false).expect("font");
        for ch in ["M", "I", "a"] {
            let one = g.measure_text_exact(ch, font.as_ptr());
            let eight = g.measure_text_exact(&ch.repeat(8), font.as_ptr());
            assert!(one > 0.0);
            assert!((eight - one * 8.0).abs() <= 1.5, "{ch}: 1={one} 8={eight}");
        }
        drop(g);
        unsafe { crate::DeleteDC(dc) };
    }

    /// The ink drawn by `draw_text_exact` must end where the caret goes:
    /// `x + measure_text_exact(text)`. Before S81-02 it ended ~3 px earlier.
    #[test]
    fn caret_x_matches_the_drawn_glyphs() {
        unsafe {
            let screen = crate::GetDC(std::ptr::null_mut());
            let dc = crate::CreateCompatibleDC(screen);
            let bmp = crate::CreateCompatibleBitmap(screen, 400, 60);
            let old = crate::SelectObject(dc, bmp);
            let fam = FontFamily::new("Segoe UI").expect("family");
            let font = Font::new(&fam, 20.0, false).expect("font");
            let x0 = 10.0;
            let end = {
                let g = Graphics::from_hdc(dc).expect("gdi+");
                g.clear(0xFFFF_FFFF);
                g.draw_text_exact("MMMM", x0, 10.0, 380.0, 40.0, font.as_ptr(), 0xFF00_0000);
                x0 + g.measure_text_exact("MMMM", font.as_ptr())
            };
            let ink = |x: i32| (5..55).any(|y| crate::GetPixel(dc, x, y) & 0xFF < 0x80);
            let left = (0..400).find(|&x| ink(x)).expect("ink");
            let right = (0..400).rev().find(|&x| ink(x)).expect("ink") as f32 + 1.0;
            crate::SelectObject(dc, old);
            crate::DeleteObject(bmp);
            crate::DeleteDC(dc);
            crate::ReleaseDC(std::ptr::null_mut(), screen);
            assert!((left as f32 - x0).abs() <= 2.0, "left ink {left}, origin {x0}");
            assert!((right - end).abs() <= 2.0, "right ink {right}, caret {end}");
        }
    }
}

#[cfg(test)]
mod clip_tests {
    use super::*;

    /// A cell clip that pokes out of the grid clip must not paint outside the
    /// grid, and closing it must bring back the grid clip (not clear it).
    #[test]
    fn nested_clip_intersects_and_restores_the_outer_one() {
        unsafe {
            let screen = crate::GetDC(std::ptr::null_mut());
            let dc = crate::CreateCompatibleDC(screen);
            let bmp = crate::CreateCompatibleBitmap(screen, 100, 40);
            let old = crate::SelectObject(dc, bmp);
            {
                let g = Graphics::from_hdc(dc).expect("gdi+");
                g.clear(0xFFFF_FFFF);
                g.clip_rect(10.0, 10.0, 50.0, 20.0); // la grilla
                g.clip_rect(40.0, 5.0, 40.0, 30.0); // una celda cortada por el borde
                g.fill_rect(0.0, 0.0, 100.0, 40.0, 0xFFFF_0000);
                g.reset_clip();
                g.fill_rect(0.0, 0.0, 40.0, 40.0, 0xFF00_00FF); // no tapa la celda
                g.reset_clip();
            }
            // COLORREF es 0x00BBGGRR.
            let px = |x, y| crate::GetPixel(dc, x, y) & 0x00FF_FFFF;
            let (red, blue, white) = (0x0000_00FF, 0x00FF_0000, 0x00FF_FFFF);
            let got = [px(50, 20), px(70, 20), px(20, 20), px(5, 5)];
            crate::SelectObject(dc, old);
            crate::DeleteObject(bmp);
            crate::DeleteDC(dc);
            crate::ReleaseDC(std::ptr::null_mut(), screen);
            // celda dentro de la grilla, celda fuera, grilla, fuera de todo
            assert_eq!(got, [red, white, blue, white], "{got:06X?}");
        }
    }
}

#[cfg(test)]
mod font_name_tests {
    use super::ttf_family_and_style;

    #[test]
    fn reads_family_and_style_of_bundled_fonts() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installer/fonts");
        let read = |f: &str| ttf_family_and_style(&std::fs::read(dir.join(f)).unwrap()).unwrap();
        assert_eq!(read("PlusJakartaSans-SemiBold.ttf"), ("Plus Jakarta Sans SemiBold".into(), "Regular".into()));
        assert_eq!(read("PlusJakartaSans-Bold.ttf"), ("Plus Jakarta Sans".into(), "Bold".into()));
        assert_eq!(read("JetBrainsMono-Regular.ttf"), ("JetBrains Mono".into(), "Regular".into()));
        assert!(ttf_family_and_style(b"no es una fuente").is_none());
    }
}
