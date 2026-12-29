//! Styled, skin-aware popups.
//!
//! AHK v2's `MsgBox` is a stock Win32 dialog and `ToolTip`/`TrayTip` are plain
//! grey rectangles. Here all four popups — message box, tooltip, tray toast and
//! splash screen — are drawn by us with the **same `Theme` + `Skin`** as the
//! windows, so they look like part of the application.
//!
//! Layout is computed once at creation time (measuring text with GDI+), then
//! painted with the very same helpers the GUI uses (`fill_box`, `stroke_box`,
//! `draw_text`), which is what makes a skin like `estilo-neon.arkskin` style a
//! dialog without extra work.
//!
//! Threading: the message box runs a modal loop on the calling thread (like
//! `MessageBoxW`); the other three live in their own thread with an auto-close
//! timer so the script keeps running.

use ark_win::gdiplus::{GpRectF, Graphics, HAlign, Image, VAlign};
use ark_win::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc;

use crate::{
    fill_box, get_font, stroke_box, Control, ControlKind, GuiWindow, RenderCache, Resolved, Skin,
    Theme,
};

// Extra Win32 constants only the popups need.
const WM_NCHITTEST: u32 = 0x0084;
const WM_KEYDOWN_MSG: u32 = 0x0100;
const HTCLIENT: isize = 1;
const HTCAPTION: isize = 2;
const SW_SHOWNOACTIVATE: i32 = 4;

/// Ids returned by [`message_box`]. They match AHK v2's button names.
pub const ID_OK: i32 = 1;
pub const ID_CANCEL: i32 = 2;
pub const ID_YES: i32 = 3;
pub const ID_NO: i32 = 4;
pub const ID_ABORT: i32 = 5;
pub const ID_RETRY: i32 = 6;
pub const ID_IGNORE: i32 = 7;
/// Nobody answered in time.
pub const ID_TIMEOUT: i32 = 32000;

// Layout metrics, in pixels. Chosen to match the GUI's rhythm.
const PAD: i32 = 26;
const BTN_H: i32 = 36;
const BTN_MIN: i32 = 92;
const BTN_GAP: i32 = 8;

// MsgBox (0.1.92): ícono en pastilla a la izquierda, título y texto alineados
// a su derecha, y un pie aparte con los botones a la derecha.
const MB_PAD: i32 = 24;
const BADGE: i32 = 40;
const BADGE_GAP: i32 = 16;
const MB_TITLE_H: i32 = 24;
const MB_TITLE_GAP: i32 = 4;
const MB_LINE: i32 = 21;
const FOOTER_H: i32 = 64;
const MB_W_MIN: i32 = 400;
const MB_W_MAX: i32 = 540;
/// Alfa del velo que oscurece la ventana de la aplicación detrás del MsgBox.
const SCRIM_ALPHA: u8 = 0x59;

/// Which buttons a message box shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
    RetryCancel,
    AbortRetryIgnore,
}

/// The badge above the title of a message box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Info,
    Warning,
    Error,
    Question,
    Success,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    MessageBox,
    Toast,
    Tip,
    Splash,
}

/// One drawn button: id, label and box.
#[derive(Clone, Debug)]
struct Btn {
    id: i32,
    label: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    primary: bool,
}

/// Resolves theme + skin rules the same way a `GuiWindow` does, so a dialog
/// inherits `text.card`, `button.primary`, `text.title`… from the `.arkskin`.
struct Look {
    win: GuiWindow,
    cache: RenderCache,
}

impl Look {
    fn new(theme: &Theme, skin: &Skin) -> Self {
        let mut win = GuiWindow::new("", 10, 10);
        win.theme = *theme;
        win.skin = skin.clone();
        Look {
            win,
            cache: RenderCache::default(),
        }
    }

    fn style(&self, kind: ControlKind, class: Option<&str>) -> Resolved {
        let mut c = Control::new(kind, "__dlg", "", 0, 0, 1, 1);
        if let Some(cl) = class {
            c.class = Some(cl.to_string());
        }
        self.win.resolve(&c)
    }

    fn style_state(&self, kind: ControlKind, class: Option<&str>, state: &str) -> Resolved {
        let mut c = Control::new(kind, "__dlg", "", 0, 0, 1, 1);
        if let Some(cl) = class {
            c.class = Some(cl.to_string());
        }
        c.hovered = state == "hover";
        c.pressed = state == "pressed";
        c.focused = state == "focus";
        self.win.resolve(&c)
    }

    /// `ToolTip` con el globo de la `sidebar`: el primer `tooltip-background`
    /// (y su `tooltip-color`) del skin, para que todos los avisos al pasar el
    /// mouse se vean iguales. `None` = tarjeta normal.
    fn tip_colors(&self) -> Option<(u32, u32)> {
        let rule = self.win.skin.rules.iter().find(|r| r.props.tooltip_bg.is_some())?;
        Some((rule.props.tooltip_bg?, rule.props.tooltip_fg.unwrap_or(0xFFF4_F4F2)))
    }

    /// The card the whole popup is painted on. `text.card` when the skin has
    /// it; otherwise a sane default built from the theme, so a script without
    /// any `.arkskin` still gets a panel with a border and rounded corners.
    fn card(&self) -> Resolved {
        let mut st = self.style(ControlKind::Label, Some("card"));
        // `text { background: transparent }` llega acá: sin opacidad, el pie y
        // los botones secundarios se mezclaban con negro.
        let clear = |c: Option<u32>| c.map_or(true, |c| c >> 24 == 0);
        // Sin `text.card`, el `window { … }` de la skin: una skin clara sobre el
        // tema base oscuro daba MsgBox y TrayTip oscuros.
        let window = self
            .win
            .skin
            .rules
            .iter()
            .filter(|r| {
                r.type_name.as_deref() == Some("window")
                    && r.class.is_none()
                    && r.id.is_none()
                    && r.state.is_none()
            })
            .max_by_key(|r| r.order)
            .map(|r| &r.props);
        if clear(st.bg) && clear(st.bg_start) {
            match window.filter(|p| !clear(p.bg) || !clear(p.bg_start)) {
                Some(p) => {
                    st.bg = p.bg.or(p.bg_start);
                    st.bg_start = p.bg_start;
                    st.bg_end = p.bg_end;
                }
                None => {
                    st.bg = Some(self.win.theme.panel);
                    st.bg_start = None;
                    st.bg_end = None;
                }
            }
        }
        if st.border.is_none() {
            st.border = Some(window.and_then(|p| p.border).unwrap_or(self.win.theme.border));
        }
        if st.radius <= 0 {
            st.radius = self.win.theme.border_radius + 4;
        }
        st
    }

    /// Button style for `primary` (the Enter-key target) or the plain one.
    ///
    /// If the skin has no `.primary` rule the button would be identical to the
    /// secondary ones, so we fall back to the accent colour.
    fn button(&self, primary: bool, state: &str) -> Resolved {
        let pick = |class: Option<&str>| {
            if state.is_empty() {
                self.style(ControlKind::Button, class)
            } else {
                self.style_state(ControlKind::Button, class, state)
            }
        };
        let plain = pick(None);
        if !primary {
            return plain;
        }
        let mut st = pick(Some("primary"));
        if st.bg == plain.bg && st.bg_start == plain.bg_start {
            st.bg = Some(st.accent);
            st.bg_start = None;
            st.bg_end = None;
            st.border = None;
            st.fg = st.accent_fg;
        }
        st
    }

    fn font(&mut self, st: &Resolved) -> *mut ark_win::gdiplus::GpFont {
        get_font(&mut self.cache, &st.font_family, st.font_size, st.font_bold)
    }

    fn measure(&mut self, text: &str, st: &Resolved) -> f32 {
        let font = self.font(st);
        self.measure_with(text, font)
    }

    fn measure_with(&self, text: &str, font: *mut ark_win::gdiplus::GpFont) -> f32 {
        with_screen_dc(|g| g.measure_text(text, font)).unwrap_or(0.0)
    }
}

/// Run `f` with a `Graphics` backed by the desktop DC. Used to measure text
/// before the dialog window exists.
fn with_screen_dc<R>(f: impl FnOnce(&Graphics) -> R) -> Option<R> {
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return None;
        }
        let out = Graphics::from_hdc(hdc).map(|g| f(&g));
        ReleaseDC(std::ptr::null_mut(), hdc);
        out
    }
}

fn work_area() -> RECT {
    let mut rc = RECT::default();
    unsafe {
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rc as *mut RECT as *mut c_void, 0) == 0 {
            rc.right = GetSystemMetrics(SM_CXSCREEN);
            rc.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
    }
    rc
}

/// Greedy word wrap. Returns the lines and the widest one, so the caller can
/// size the window before creating it.
fn wrap(look: &mut Look, text: &str, st: &Resolved, max_w: f32) -> (Vec<String>, f32) {
    let font = look.font(st);
    let mut lines = Vec::new();
    let mut widest: f32 = 0.0;
    for para in text.split('\n') {
        if para.trim().is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in para.split(' ') {
            let cand = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            let w = look.measure_with(&cand, font);
            if line.is_empty() || w <= max_w {
                line = cand;
            } else {
                let lw = look.measure_with(&line, font);
                widest = widest.max(lw);
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
            }
        }
        let lw = look.measure_with(&line, font);
        widest = widest.max(lw);
        lines.push(line);
    }
    (lines, widest)
}

/// Width of a message box whose text column needs `content_w` pixels. The
/// dialog never gets narrower than the button row. Pure arithmetic so it can be
/// unit-tested without a device context.
fn message_box_width(content_w: i32, button_widths: &[i32]) -> i32 {
    let row_w: i32 = button_widths
        .iter()
        .map(|w| (*w).max(BTN_MIN))
        .sum::<i32>()
        + BTN_GAP * button_widths.len().saturating_sub(1) as i32;
    (content_w + MB_PAD * 2 + BADGE + BADGE_GAP)
        .clamp(MB_W_MIN, MB_W_MAX)
        .max(row_w + MB_PAD * 2)
}

/// Lay the buttons out right-aligned in the footer of a `total_w` wide dialog,
/// in the order of `specs` (Windows order: the affirmative one first).
fn layout_buttons(specs: &[(i32, String, bool)], widths: &[i32], total_w: i32, y: i32) -> Vec<Btn> {
    let mut out: Vec<Btn> = Vec::new();
    let row_w: i32 = specs
        .iter()
        .enumerate()
        .map(|(i, _)| widths.get(i).copied().unwrap_or(BTN_MIN).max(BTN_MIN))
        .sum::<i32>()
        + BTN_GAP * (specs.len().saturating_sub(1)) as i32;
    let mut x = (total_w - MB_PAD - row_w).max(MB_PAD);
    for (i, (id, label, primary)) in specs.iter().enumerate() {
        let w = widths.get(i).copied().unwrap_or(BTN_MIN).max(BTN_MIN);
        out.push(Btn {
            id: *id,
            label: label.clone(),
            x,
            y,
            w,
            h: BTN_H,
            primary: *primary,
        });
        x += w + BTN_GAP;
    }
    out
}

/// Colour that stands out in the current skin: the primary button's
/// background when the skin defines one, otherwise the theme accent. Used for
/// the toast stripe, the splash bar and the hairline of a message box, so they
/// match the accent the skin actually uses.
fn accent_of(look: &Look) -> u32 {
    let st = look.button(true, "");
    st.bg.or(st.bg_start).unwrap_or(st.accent)
}

fn mb_title_style(look: &Look) -> Resolved {
    let mut st = look.style(ControlKind::Label, Some("title"));
    st.font_size = st.font_size.clamp(16, 18);
    st.font_bold = true;
    st
}

fn mb_body_style(look: &Look) -> Resolved {
    let mut st = look.style(ControlKind::Label, None);
    st.font_size = 14;
    st.font_bold = false;
    st
}

/// `a` moved `t` (0..1) of the way towards `b`, channel by channel; alpha
/// stays opaque. Used for hairlines, footer and muted text that follow the
/// skin in light and dark themes alike.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| -> u32 {
        let x = ((a >> s) & 0xFF) as f32;
        let y = ((b >> s) & 0xFF) as f32;
        (x + (y - x) * t).round().clamp(0.0, 255.0) as u32
    };
    0xFF00_0000 | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Colour of each kind of message. A question is the app asking the user
/// something, so it wears the skin's own accent; the rest use the usual
/// semantic colours, in a lighter shade on a dark card so they keep contrast.
fn icon_tone(icon: Icon, accent: u32, dark: bool) -> u32 {
    match (icon, dark) {
        (Icon::Question, _) => accent,
        (Icon::Info, false) => 0xFF25_63EB,
        (Icon::Info, true) => 0xFF60_A5FA,
        (Icon::Success, false) => 0xFF16_A34A,
        (Icon::Success, true) => 0xFF4A_DE80,
        (Icon::Warning, false) => 0xFFD9_7706,
        (Icon::Warning, true) => 0xFFFB_BF24,
        (Icon::Error, false) => 0xFFDC_2626,
        (Icon::Error, true) => 0xFFF8_7171,
    }
}

/// `true` when `c` is a dark colour (relative luminance below one half).
fn is_dark(c: u32) -> bool {
    let ch = |s: u32| ((c >> s) & 0xFF) as f32 / 255.0;
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0) < 0.5
}

/// Vector glyph centred in the `size` square at `(x, y)`: crisp at any DPI and
/// independent of the fonts installed (Windows 7 has no emoji/symbol fonts we
/// can rely on).
fn draw_glyph(g: &Graphics, icon: Icon, x: f32, y: f32, size: f32, c: u32) {
    let cx = x + size / 2.0;
    let cy = y + size / 2.0;
    let s = size / 40.0;
    let pen = 2.4 * s;
    match icon {
        Icon::Info => {
            g.fill_ellipse(cx - 1.6 * s, cy - 8.5 * s, 3.2 * s, 3.2 * s, c);
            g.fill_round_rect(cx - 1.4 * s, cy - 2.5 * s, 2.8 * s, 11.0 * s, 1.4 * s, c);
        }
        Icon::Warning => {
            g.fill_round_rect(cx - 1.4 * s, cy - 9.0 * s, 2.8 * s, 12.0 * s, 1.4 * s, c);
            g.fill_ellipse(cx - 1.7 * s, cy + 5.2 * s, 3.4 * s, 3.4 * s, c);
        }
        Icon::Error => {
            let d = 6.5 * s;
            g.draw_line(cx - d, cy - d, cx + d, cy + d, pen, c);
            g.draw_line(cx - d, cy + d, cx + d, cy - d, pen, c);
        }
        Icon::Success => {
            g.draw_line(cx - 7.5 * s, cy + 0.5 * s, cx - 2.5 * s, cy + 5.5 * s, pen, c);
            g.draw_line(cx - 2.5 * s, cy + 5.5 * s, cx + 8.0 * s, cy - 6.0 * s, pen, c);
        }
        // The "?" curve looks best as the font's own glyph: drawn by the
        // caller with `Dialog::text`.
        Icon::Question => {}
    }
}

/// Index of the button under `(x, y)`, or `-1`. Pure so it can be tested.
fn hit_button(btns: &[Btn], x: i32, y: i32) -> i32 {
    for (i, b) in btns.iter().enumerate() {
        if x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h {
            return i as i32;
        }
    }
    -1
}

/// What Escape answers: Cancel when there is one (never "No" in Yes/No/Cancel,
/// that would discard changes), else No or Abort, else the last button.
fn escape_id(ids: &[i32]) -> i32 {
    [ID_CANCEL, ID_NO, ID_ABORT]
        .into_iter()
        .find(|id| ids.contains(id))
        .unwrap_or_else(|| ids.last().copied().unwrap_or(0))
}

/// The text of a button in the language of Windows, without its access key.
pub fn button_text(id: i32) -> String {
    let (string, english) = match id {
        ID_OK => (800, "OK"),
        ID_ABORT => (802, "Abort"),
        ID_RETRY => (803, "Retry"),
        ID_IGNORE => (804, "Ignore"),
        ID_YES => (805, "Yes"),
        ID_NO => (806, "No"),
        _ => (801, "Cancel"),
    };
    without_access_key(&crate::input_box::system_text(string, english))
}

/// `&Yes` → `Yes`; Chinese, Japanese and Korean put it at the end: `はい(&Y)` → `はい`.
fn without_access_key(text: &str) -> String {
    match text.find("(&") {
        Some(at) => text[..at].trim_end().to_string(),
        None => text.replace('&', ""),
    }
}

fn button_specs(buttons: Buttons) -> Vec<(i32, String, bool)> {
    // Windows order: the affirmative button first (left), Cancel last. The first
    // one is the primary button, the one Enter triggers.
    let ids: &[i32] = match buttons {
        Buttons::Ok => &[ID_OK],
        Buttons::OkCancel => &[ID_OK, ID_CANCEL],
        Buttons::YesNo => &[ID_YES, ID_NO],
        Buttons::YesNoCancel => &[ID_YES, ID_NO, ID_CANCEL],
        Buttons::RetryCancel => &[ID_RETRY, ID_CANCEL],
        Buttons::AbortRetryIgnore => &[ID_ABORT, ID_RETRY, ID_IGNORE],
    };
    ids.iter().enumerate().map(|(i, id)| (*id, button_text(*id), i == 0)).collect()
}

/// Button labels in the order they are drawn. Used by the designer to name the
/// `DefaultN` options without duplicating the table.
pub fn button_labels(buttons: Buttons) -> Vec<String> {
    button_specs(buttons)
        .into_iter()
        .map(|(_, label, _)| label)
        .collect()
}

/// 0-based index of the button `Enter` activates by default.
pub fn default_button_index(buttons: Buttons) -> usize {
    button_specs(buttons)
        .iter()
        .position(|(_, _, primary)| *primary)
        .unwrap_or(0)
}

struct Ctx {
    dlg: *mut Dialog,
}

struct Dialog {
    hwnd: HWND,
    look: Look,
    kind: Kind,
    title: String,
    lines: Vec<String>,
    btns: Vec<Btn>,
    icon: Option<Icon>,
    logo: Option<Image>,
    mono: Option<String>,
    hover: i32,
    pressed: i32,
    focus: i32,
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    radius: i32,
    accent: u32,
    /// Clicking anywhere closes it (toast, tooltip, splash).
    closable: bool,
    /// `TrayTip` / splash: the coloured stripe down the left edge.
    stripe: bool,
    /// MsgBox: the focus ring shows only after Tab/arrows, like the web's
    /// `:focus-visible`; a mouse user never sees it.
    kb_focus: bool,
    done: bool,
    result: i32,
}

// `Look` owns GDI+ handles, which are not `Send` by signature but are only
// touched from the thread that created the popup (one thread per dialog).
unsafe impl Send for Dialog {}

impl Dialog {
    // -- construction -------------------------------------------------------

    fn message_box(
        look: &mut Look,
        text: &str,
        title: &str,
        buttons: Buttons,
        icon: Icon,
        default_index: usize,
    ) -> Dialog {
        let title_st = mb_title_style(look);
        let body_st = mb_body_style(look);

        // Text column: right of the badge. Measure at the widest the dialog may
        // get, then settle on the narrowest width that fits it.
        let col_max = (MB_W_MAX - MB_PAD * 2 - BADGE - BADGE_GAP) as f32;
        let (_, widest) = wrap(look, text, &body_st, col_max);
        let title_w = look.measure(title, &title_st);
        let col_need = widest.max(title_w).ceil() as i32;

        let specs = button_specs(buttons);
        let btn_st = look.button(true, "");
        let widths: Vec<i32> = specs
            .iter()
            .map(|(_, label, _)| (look.measure(label, &btn_st) as i32) + 40)
            .collect();
        let w = message_box_width(col_need, &widths);
        let col_w = (w - MB_PAD * 2 - BADGE - BADGE_GAP) as f32;
        let (lines, _) = wrap(look, text, &body_st, col_w);

        let title_h = if title.is_empty() { 0 } else { MB_TITLE_H + MB_TITLE_GAP };
        let body_h = (lines.len() as i32).max(1) * MB_LINE;
        let content_h = (title_h + body_h).max(BADGE);
        let footer_y = MB_PAD + content_h + MB_PAD;
        let h = footer_y + FOOTER_H;
        let btn_y = footer_y + (FOOTER_H - BTN_H) / 2;

        let btns = layout_buttons(&specs, &widths, w, btn_y);
        // The default button (the one Enter triggers) starts focused, like a
        // real dialog; the ring itself only shows after keyboard navigation.
        let focus = default_index.min(btns.len().saturating_sub(1)) as i32;

        let win_st = look.card();
        Dialog {
            hwnd: std::ptr::null_mut(),
            look: Look::new(&look.win.theme, &look.win.skin),
            kind: Kind::MessageBox,
            title: title.to_string(),
            lines,
            btns,
            icon: Some(icon),
            logo: None,
            mono: None,
            hover: -1,
            pressed: -1,
            focus,
            w,
            h,
            x: 0,
            y: 0,
            radius: win_st.radius.clamp(12, 16),
            accent: accent_of(look),
            closable: false,
            stripe: false,
            kb_focus: false,
            done: false,
            result: ID_CANCEL,
        }
    }

    fn toast(look: &mut Look, title: &str, text: &str) -> Dialog {
        let body_st = {
            let mut st = look.style(ControlKind::Label, None);
            st.font_size = 14;
            st
        };
        let w = 380;
        let inner = (w - 2 * PAD - 6) as f32;
        let (lines, _) = wrap(look, text, &body_st, inner);
        let h = PAD + 26 + 6 + (lines.len() as i32).max(1) * 20 + PAD;
        let win_st = look.card();
        Dialog {
            hwnd: std::ptr::null_mut(),
            look: Look::new(&look.win.theme, &look.win.skin),
            kind: Kind::Toast,
            title: title.to_string(),
            lines,
            btns: Vec::new(),
            icon: None,
            logo: None,
            mono: None,
            hover: -1,
            pressed: -1,
            focus: 0,
            w,
            h,
            x: 0,
            y: 0,
            radius: win_st.radius.max(10),
            accent: accent_of(look),
            closable: true,
            stripe: true,
            kb_focus: false,
            done: false,
            result: 0,
        }
    }

    fn tip(look: &mut Look, text: &str) -> Dialog {
        let st = {
            let mut st = look.style(ControlKind::Label, None);
            st.font_size = 13;
            st.font_bold = look.tip_colors().is_some();
            st
        };
        let max_w = 420.0;
        let (lines, widest) = wrap(look, text, &st, max_w);
        let w = (widest as i32 + 26).clamp(48, 460);
        let h = (lines.len() as i32).max(1) * 18 + 18;
        Dialog {
            hwnd: std::ptr::null_mut(),
            look: Look::new(&look.win.theme, &look.win.skin),
            kind: Kind::Tip,
            title: String::new(),
            lines,
            btns: Vec::new(),
            icon: None,
            logo: None,
            mono: None,
            hover: -1,
            pressed: -1,
            focus: 0,
            w,
            h,
            x: 0,
            y: 0,
            radius: look.card().radius.clamp(6, 10),
            accent: accent_of(look),
            closable: true,
            stripe: false,
            kb_focus: false,
            done: false,
            result: 0,
        }
    }

    fn splash(look: &mut Look, title: &str, text: &str, logo: Option<&str>) -> Dialog {
        let body_st = {
            let mut st = look.style(ControlKind::Label, Some("muted"));
            st.font_size = 14;
            st
        };
        let w = 520;
        let has_logo = logo.is_some();
        let text_x = if has_logo { 136 } else { 40 };
        let (lines, _) = wrap(look, text, &body_st, (w - text_x - 40) as f32);
        let h = 240;
        let win_st = look.card();
        let image = logo.and_then(Image::from_file);
        let mono = if image.is_none() {
            Some(
                title
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_else(|| "A".into()),
            )
        } else {
            None
        };
        Dialog {
            hwnd: std::ptr::null_mut(),
            look: Look::new(&look.win.theme, &look.win.skin),
            kind: Kind::Splash,
            title: title.to_string(),
            lines,
            btns: Vec::new(),
            icon: None,
            logo: image,
            mono,
            hover: -1,
            pressed: -1,
            focus: 0,
            w,
            h,
            x: 0,
            y: 0,
            radius: win_st.radius.max(14),
            accent: accent_of(look),
            closable: true,
            stripe: false,
            kb_focus: false,
            done: false,
            result: 0,
        }
    }

    // -- window -------------------------------------------------------------

    fn create(&mut self, topmost: bool, no_activate: bool) -> HWND {
        let class_name = wide("ArkPopupWindow");
        let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
        let cursor = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: CS_DROPSHADOW,
            lpfn_wnd_proc: Some(popup_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: cursor,
            h_brush: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        unsafe { RegisterClassExW(&wc) };

        let mut ex = WS_EX_TOOLWINDOW;
        if topmost {
            ex |= WS_EX_TOPMOST;
        }
        if no_activate {
            ex |= WS_EX_NOACTIVATE;
        }
        let title = wide(&self.title);
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                self.x,
                self.y,
                self.w,
                self.h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null_mut(),
            )
        };
        self.hwnd = hwnd;
        // Rounded outline: the same radius the card is painted with.
        let r = self.radius * 2;
        let rgn = unsafe { CreateRoundRectRgn(0, 0, self.w + 1, self.h + 1, r, r) };
        if !rgn.is_null() {
            unsafe { SetWindowRgn(hwnd, rgn, 1) };
        }
        hwnd
    }

    fn center(&mut self, wa: RECT) {
        self.x = wa.left + ((wa.right - wa.left) - self.w) / 2;
        self.y = wa.top + ((wa.bottom - wa.top) - self.h) / 2;
    }

    fn anchor_bottom_right(&mut self, wa: RECT) {
        self.x = wa.right - self.w - 18;
        self.y = wa.bottom - self.h - 18;
    }

    // -- painting -----------------------------------------------------------

    fn paint(&mut self) {
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        let hdc = unsafe { GetDC(self.hwnd) };
        if hdc.is_null() {
            return;
        }
        unsafe {
            let mem = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, w, h);
            if !mem.is_null() && !bmp.is_null() {
                let old = SelectObject(mem, bmp);
                if let Some(g) = Graphics::from_hdc(mem) {
                    self.draw(&g, w, h);
                }
                BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old);
                DeleteObject(bmp);
                DeleteDC(mem);
            } else if let Some(g) = Graphics::from_hdc(hdc) {
                self.draw(&g, w, h);
            }
            ReleaseDC(self.hwnd, hdc);
        }
    }

    /// Paint the dialog centred on a plain canvas, for the designer preview.
    /// The card itself is drawn by [`Dialog::draw`], so the preview cannot
    /// drift from the real popup.
    fn paint_preview(&mut self) {
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        let ox = ((w - self.w) / 2).max(0) as f32;
        let oy = ((h - self.h) / 2).max(0) as f32;
        let backdrop = self.look.win.theme.bg;
        let hdc = unsafe { GetDC(self.hwnd) };
        if hdc.is_null() {
            return;
        }
        unsafe {
            let mem = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, w, h);
            if !mem.is_null() && !bmp.is_null() {
                let old = SelectObject(mem, bmp);
                if let Some(g) = Graphics::from_hdc(mem) {
                    g.clear(backdrop);
                    g.translate(ox, oy);
                    self.draw(&g, self.w, self.h);
                    g.translate(-ox, -oy);
                }
                BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old);
                DeleteObject(bmp);
                DeleteDC(mem);
            } else if let Some(g) = Graphics::from_hdc(hdc) {
                g.clear(backdrop);
                g.translate(ox, oy);
                self.draw(&g, self.w, self.h);
            }
            ReleaseDC(self.hwnd, hdc);
        }
    }

    fn draw(&mut self, g: &Graphics, w: i32, h: i32) {
        let win_st = self.look.style(ControlKind::Window, None);
        // Outer surface: the skin's window gradient, so the shaped corners
        // never show a foreign colour.
        fill_box(g, 0.0, 0.0, w as f32, h as f32, 0.0, &win_st);

        let r = self.radius as f32;
        if self.kind == Kind::Tip {
            if let Some((bg, _)) = self.look.tip_colors() {
                g.fill_round_rect(0.0, 0.0, w as f32, h as f32, r, bg);
                self.draw_tip(g, w, h);
                return;
            }
        }
        let card = self.look.card();
        fill_box(g, 0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0, r, &card);
        stroke_box(g, 0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0, r, &card);

        if self.stripe {
            // Left accent stripe, clipped by the rounded corner.
            g.fill_round_rect(0.5, 0.5, 5.0, h as f32 - 1.0, 2.0, self.accent);
        }

        match self.kind {
            Kind::MessageBox => self.draw_message_box(g, w, h),
            Kind::Toast => self.draw_toast(g, w, h),
            Kind::Tip => self.draw_tip(g, w, h),
            Kind::Splash => self.draw_splash(g, w, h),
        }
    }

    fn draw_message_box(&mut self, g: &Graphics, w: i32, h: i32) {
        let card = self.look.card();
        let card_bg = card.bg.or(card.bg_start).unwrap_or(self.look.win.theme.panel);
        let r = self.radius as f32;
        let (wf, hf) = (w as f32, h as f32);

        // Footer band: a hair darker than the card, under a hairline. Drawn as
        // a rounded rect and then squared off at the top.
        let footer_y = (self.btns.first().map(|b| b.y).unwrap_or(h) - (FOOTER_H - BTN_H) / 2) as f32;
        let fg = card.fg;
        let footer_bg = mix(card_bg, fg, 0.035);
        g.fill_round_rect(1.0, footer_y, wf - 2.0, hf - footer_y - 1.0, (r - 1.0).max(0.0), footer_bg);
        g.fill_rect(1.0, footer_y, wf - 2.0, r, footer_bg);
        g.fill_rect(1.0, footer_y, wf - 2.0, 1.0, mix(card_bg, fg, 0.10));
        // The card outline goes on top so the footer never covers it.
        stroke_box(g, 0.5, 0.5, wf - 1.0, hf - 1.0, r, &card);

        // Badge: tinted rounded square with a vector glyph.
        let dark = is_dark(card_bg);
        let tone = self.icon.map(|i| icon_tone(i, self.accent, dark)).unwrap_or(self.accent);
        let (bx, by) = (MB_PAD as f32, MB_PAD as f32);
        if let Some(icon) = self.icon {
            g.fill_round_rect(bx, by, BADGE as f32, BADGE as f32, 11.0, (0x26 << 24) | (tone & 0x00FF_FFFF));
            draw_glyph(g, icon, bx, by, BADGE as f32, tone);
            if icon == Icon::Question {
                let mut st = mb_title_style(&self.look);
                st.font_size = 22;
                self.text(g, "?", bx, by, BADGE as f32, BADGE as f32, &st, tone, HAlign::Center, VAlign::Middle);
            }
        }

        let tx = (MB_PAD + BADGE + BADGE_GAP) as f32;
        let tw = wf - tx - MB_PAD as f32;
        let mut y = MB_PAD as f32;
        if !self.title.is_empty() {
            let title_st = mb_title_style(&self.look);
            let title = self.title.clone();
            self.text(g, &title, tx, y, tw, MB_TITLE_H as f32, &title_st, title_st.fg, HAlign::Left, VAlign::Middle);
            y += (MB_TITLE_H + MB_TITLE_GAP) as f32;
        } else if self.lines.len() == 1 {
            y += ((BADGE - MB_LINE) / 2) as f32;
        }
        let body_st = mb_body_style(&self.look);
        let body_fg = mix(body_st.fg, card_bg, 0.22);
        for line in self.lines.clone() {
            self.text(g, &line, tx, y, tw, MB_LINE as f32, &body_st, body_fg, HAlign::Left, VAlign::Middle);
            y += MB_LINE as f32;
        }

        for i in 0..self.btns.len() {
            let b = self.btns[i].clone();
            let hovered = self.hover == i as i32;
            let pressed = self.pressed == i as i32;
            let state = if pressed {
                "pressed"
            } else if hovered {
                "hover"
            } else {
                ""
            };
            let mut st = self.look.button(b.primary, state);
            st.radius = st.radius.clamp(8, 10);
            st.font_bold = b.primary || st.font_bold;
            if !b.primary {
                // Secondary: card-coloured with a visible outline, so the one
                // filled button reads as the recommended action.
                st.bg_start = None;
                st.bg_end = None;
                st.bg = Some(if pressed {
                    mix(card_bg, fg, 0.10)
                } else if hovered {
                    mix(card_bg, fg, 0.05)
                } else {
                    card_bg
                });
                st.border = Some(mix(card_bg, fg, 0.20));
                st.border_width = 1;
                st.fg = fg;
            }
            let (x, y, bw, bh) = (b.x as f32, b.y as f32, b.w as f32, b.h as f32);
            if self.kb_focus && self.focus == i as i32 {
                g.stroke_round_rect(x - 3.0, y - 3.0, bw + 6.0, bh + 6.0, st.radius as f32 + 3.0, 2.0, self.accent);
            }
            fill_box(g, x, y, bw, bh, st.radius as f32, &st);
            stroke_box(g, x, y, bw, bh, st.radius as f32, &st);
            let label = b.label.clone();
            self.text(g, &label, x, y, bw, bh, &st, st.fg, HAlign::Center, VAlign::Middle);
        }
    }

    fn draw_toast(&mut self, g: &Graphics, _w: i32, _h: i32) {
        let mut title_st = self.look.style(ControlKind::Label, Some("title"));
        title_st.font_size = 16;
        title_st.font_bold = true;
        let title = self.title.clone();
        self.text(
            g,
            &title,
            (PAD + 6) as f32,
            PAD as f32,
            (self.w - PAD * 2) as f32,
            24.0,
            &title_st,
            title_st.fg,
            HAlign::Left,
            VAlign::Middle,
        );
        let body_st = {
            let mut st = self.look.style(ControlKind::Label, None);
            st.font_size = 14;
            st
        };
        let mut y = (PAD + 30) as f32;
        for line in self.lines.clone() {
            self.text(
                g,
                &line,
                (PAD + 6) as f32,
                y,
                (self.w - PAD * 2) as f32,
                20.0,
                &body_st,
                body_st.fg,
                HAlign::Left,
                VAlign::Middle,
            );
            y += 20.0;
        }
    }

    fn draw_tip(&mut self, g: &Graphics, _w: i32, _h: i32) {
        let dark = self.look.tip_colors();
        let st = {
            let mut st = self.look.style(ControlKind::Label, None);
            st.font_size = 13;
            st.font_bold = dark.is_some();
            st
        };
        let fg = dark.map_or(st.fg, |(_, fg)| fg);
        let mut y = 9.0;
        for line in self.lines.clone() {
            self.text(
                g,
                &line,
                13.0,
                y,
                (self.w - 26) as f32,
                18.0,
                &st,
                fg,
                HAlign::Left,
                VAlign::Middle,
            );
            y += 18.0;
        }
    }

    fn draw_splash(&mut self, g: &Graphics, _w: i32, _h: i32) {
        let has_logo = self.logo.is_some();
        if let Some(img) = &self.logo {
            let ptr = img.as_ptr();
            g.draw_image(ptr, 40, 62, 76, 76);
        } else if let Some(mono) = self.mono.clone() {
            g.fill_ellipse(40.0, 62.0, 76.0, 76.0, self.accent);
            let mut st = self.look.style(ControlKind::Label, None);
            st.font_size = 38;
            st.font_bold = true;
            let st = st;
            let fg = self.look.win.theme.accent_fg;
            self.text(
                g,
                &mono,
                40.0,
                61.0,
                76.0,
                76.0,
                &st,
                fg,
                HAlign::Center,
                VAlign::Middle,
            );
        }

        let text_x = if has_logo { 136 } else { 40 };
        let mut title_st = self.look.style(ControlKind::Label, Some("title"));
        title_st.font_size = 24;
        title_st.font_bold = true;
        let title = self.title.clone();
        self.text(
            g,
            &title,
            text_x as f32,
            70.0,
            (self.w - text_x - 40) as f32,
            34.0,
            &title_st,
            title_st.fg,
            HAlign::Left,
            VAlign::Middle,
        );

        let body_st = {
            let mut st = self.look.style(ControlKind::Label, Some("muted"));
            st.font_size = 14;
            st
        };
        let mut y = 110.0;
        for line in self.lines.clone() {
            self.text(
                g,
                &line,
                text_x as f32,
                y,
                (self.w - text_x - 40) as f32,
                20.0,
                &body_st,
                body_st.fg,
                HAlign::Left,
                VAlign::Middle,
            );
            y += 20.0;
        }

        // Thin progress-ish bar at the bottom: accent fading out.
        g.fill_round_rect(
            40.0,
            (self.h - 34) as f32,
            (self.w - 80) as f32,
            4.0,
            2.0,
            0x22FF_FFFF,
        );
        g.fill_round_rect(40.0, (self.h - 34) as f32, 120.0, 4.0, 2.0, self.accent);
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        g: &Graphics,
        s: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        st: &Resolved,
        color: u32,
        ha: HAlign,
        va: VAlign,
    ) {
        if s.is_empty() || w <= 1.0 {
            return;
        }
        let font = self.look.font(st);
        if font.is_null() {
            return;
        }
        g.draw_text_ex(s, GpRectF::new(x, y, w, h), font, color, ha, va, true);
    }

    // -- input --------------------------------------------------------------

    fn hit_button(&self, x: i32, y: i32) -> i32 {
        hit_button(&self.btns, x, y)
    }

    fn finish(&mut self, id: i32) {
        self.result = id;
        self.done = true;
        // Destruir aqui y no `PostMessageW(WM_CLOSE)`: el bucle comprueba
        // `done` justo despues de despachar el clic/tecla, asi que un WM_CLOSE
        // encolado no llegaria a despacharse nunca y la ventana quedaria viva
        // (sin bucle de mensajes: no repinta ni responde).
        unsafe { DestroyWindow(self.hwnd) };
    }
}

unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ctx = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ctx;
    if ctx.is_null() || (*ctx).dlg.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let dlg = &mut *(*ctx).dlg;
    let mx = (lparam & 0xFFFF) as i16 as i32;
    let my = ((lparam >> 16) & 0xFFFF) as i16 as i32;
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            dlg.paint();
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => {
            // Drag the message box by its header; popups are click-to-close.
            // lparam trae coordenadas de pantalla: pasarlas a la ventana.
            let mut wr = RECT::default();
            GetWindowRect(hwnd, &mut wr);
            if dlg.kind == Kind::MessageBox && dlg.hit_button(mx - wr.left, my - wr.top) < 0 {
                return HTCAPTION;
            }
            HTCLIENT
        }
        WM_MOUSEMOVE => {
            let h = dlg.hit_button(mx, my);
            if h != dlg.hover {
                dlg.hover = h;
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let h = dlg.hit_button(mx, my);
            dlg.pressed = h;
            if h >= 0 {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            let h = dlg.hit_button(mx, my);
            let pressed = dlg.pressed;
            dlg.pressed = -1;
            if h >= 0 && h == pressed {
                let id = dlg.btns[h as usize].id;
                dlg.finish(id);
            } else if h < 0 && dlg.closable {
                dlg.finish(0);
            } else {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_KEYDOWN_MSG => {
            match wparam as i32 {
                VK_ESCAPE => {
                    let ids: Vec<i32> = dlg.btns.iter().map(|b| b.id).collect();
                    dlg.finish(escape_id(&ids));
                }
                VK_RETURN => {
                    // Enter activates the focused button; it starts on the
                    // default one, so plain Enter keeps the usual meaning.
                    let id = dlg
                        .btns
                        .get(dlg.focus.max(0) as usize)
                        .map(|b| b.id)
                        .or_else(|| dlg.btns.iter().find(|b| b.primary).map(|b| b.id))
                        .unwrap_or(ID_OK);
                    dlg.finish(id);
                }
                VK_TAB | VK_LEFT | VK_RIGHT => {
                    if !dlg.btns.is_empty() {
                        let n = dlg.btns.len() as i32;
                        let key = wparam as i32;
                        let back = key == VK_LEFT
                            || (key == VK_TAB && (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0);
                        dlg.focus = if back { (dlg.focus - 1 + n) % n } else { (dlg.focus + 1) % n };
                        dlg.kb_focus = true;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            if dlg.kind == Kind::MessageBox {
                dlg.finish(ID_TIMEOUT);
            } else {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            0
        }
        WM_CLOSE => {
            dlg.done = true;
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => 0,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Modal, themed message box. Returns one of `ID_OK` / `ID_CANCEL` / `ID_YES`
/// / `ID_NO` / `ID_ABORT` / `ID_RETRY` / `ID_IGNORE` / `ID_TIMEOUT`.
///
/// `default_index` is 0-based and only decides which button starts focused
/// (Enter). `timeout_ms > 0` closes it after that long and returns
/// `ID_TIMEOUT`, like AHK's `T` option.
pub fn message_box(
    theme: &Theme,
    skin: &Skin,
    text: &str,
    title: &str,
    buttons: Buttons,
    icon: Icon,
    default_index: usize,
    timeout_ms: u32,
) -> i32 {
    let mut look = Look::new(theme, skin);
    let mut dlg = Dialog::message_box(&mut look, text, title, buttons, icon, default_index);
    // Modal sobre la ventana de la aplicación: velo encima y el MsgBox
    // centrado sobre ella. Sin ventana propia en primer plano (script sin
    // GUI), centrado en la pantalla como siempre.
    let owner = app_foreground_window();
    let scrim = owner.map(create_scrim).unwrap_or(std::ptr::null_mut());
    match owner.map(|o| {
        let mut rc = RECT::default();
        unsafe { GetWindowRect(o, &mut rc) };
        rc
    }) {
        Some(rc) => {
            let wa = work_area();
            dlg.center(rc);
            // Que no quede fuera del escritorio si la ventana está en un borde.
            dlg.x = dlg.x.clamp(wa.left, (wa.right - dlg.w).max(wa.left));
            dlg.y = dlg.y.clamp(wa.top, (wa.bottom - dlg.h).max(wa.top));
        }
        None => dlg.center(work_area()),
    }
    dlg.hwnd = dlg.create(true, false);
    let hwnd = dlg.hwnd;
    unsafe {
        if timeout_ms > 0 {
            SetTimer(hwnd, 1, timeout_ms, std::ptr::null_mut());
        }
        let ctx = Box::into_raw(Box::new(Ctx {
            dlg: &mut dlg as *mut Dialog,
        }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx as isize);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        UpdateWindow(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if dlg.done {
                break;
            }
        }
        // Si el boton cerro la ventana desde dentro del despacho, el bucle sale
        // antes de que se despache el WM_CLOSE: asegurarse de que no queda viva.
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = Box::from_raw(ctx);
        if !scrim.is_null() {
            DestroyWindow(scrim);
        }
        if let Some(o) = owner {
            SetForegroundWindow(o);
        }
    }
    dlg.result
}

/// La ventana en primer plano si es de este proceso (la GUI del script).
fn app_foreground_window() -> Option<HWND> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() || IsWindowVisible(fg) == 0 {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        (pid == GetCurrentProcessId()).then_some(fg)
    }
}

unsafe extern "system" fn scrim_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    const WM_MOUSEACTIVATE: u32 = 0x0021;
    const MA_NOACTIVATE: LRESULT = 3;
    if msg == WM_MOUSEACTIVATE {
        // Un clic en el velo no le quita el foco al MsgBox.
        return MA_NOACTIVATE;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Velo negro semitransparente sobre el área cliente de `owner`: marca que
/// el MsgBox es modal y se come los clics a la ventana de atrás.
fn create_scrim(owner: HWND) -> HWND {
    unsafe {
        let mut rc = RECT::default();
        GetClientRect(owner, &mut rc);
        let mut tl = POINT { x: 0, y: 0 };
        ClientToScreen(owner, &mut tl);
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        if w <= 0 || h <= 0 {
            return std::ptr::null_mut();
        }
        let class_name = wide("ArkScrimWindow");
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: 0,
            lpfn_wnd_proc: Some(scrim_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            h_brush: CreateSolidBrush(0x0011_0F0F) as _,
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            tl.x,
            tl.y,
            w,
            h,
            owner,
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return hwnd;
        }
        SetLayeredWindowAttributes(hwnd, 0, SCRIM_ALPHA, LWA_ALPHA);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        hwnd
    }
}

// ---------------------------------------------------------------------------
// Embedded preview
// ---------------------------------------------------------------------------

/// Update sent to the preview thread. The dialog is rebuilt from scratch so it
/// always sizes itself exactly like the real `MsgBox` would.
enum PreviewMsg {
    Update {
        theme: Theme,
        skin: Skin,
        text: String,
        title: String,
        buttons: Buttons,
        icon: Icon,
        default_index: usize,
    },
    SetRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
}

struct PreviewCtx {
    dlg: Dialog,
    rx: mpsc::Receiver<PreviewMsg>,
}

const WM_PREVIEW: u32 = WM_APP + 1;

/// A live, non-interactive message box drawn inside another window (the
/// designer's preview pane). It reuses the exact `Dialog` painting code, so
/// what the editor shows is what `MsgBox` opens. Dropping it closes the child.
pub struct MsgBoxPreview {
    hwnd: HWND,
    tx: mpsc::Sender<PreviewMsg>,
}

impl MsgBoxPreview {
    pub fn update(
        &self,
        theme: &Theme,
        skin: &Skin,
        text: &str,
        title: &str,
        buttons: Buttons,
        icon: Icon,
        default_index: usize,
    ) {
        let _ = self.tx.send(PreviewMsg::Update {
            theme: *theme,
            skin: skin.clone(),
            text: text.to_string(),
            title: title.to_string(),
            buttons,
            icon,
            default_index,
        });
        unsafe { PostMessageW(self.hwnd, WM_PREVIEW, 0, 0) };
    }

    pub fn set_rect(&self, x: i32, y: i32, w: i32, h: i32) {
        let _ = self.tx.send(PreviewMsg::SetRect { x, y, w, h });
        unsafe { PostMessageW(self.hwnd, WM_PREVIEW, 0, 0) };
    }
}

impl Drop for MsgBoxPreview {
    fn drop(&mut self) {
        if !self.hwnd.is_null() {
            unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
        }
    }
}

/// Create a preview child inside `parent` at `(x, y, w, h)` (client px).
pub fn preview_message_box(
    parent: HWND,
    (x, y, w, h): (i32, i32, i32, i32),
    theme: &Theme,
    skin: &Skin,
    text: &str,
    title: &str,
    buttons: Buttons,
    icon: Icon,
    default_index: usize,
) -> MsgBoxPreview {
    let initial = (
        *theme,
        skin.clone(),
        text.to_string(),
        title.to_string(),
        buttons,
        icon,
        default_index,
    );
    let (tx, rx) = mpsc::channel();
    let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();
    let parent = parent as isize;
    std::thread::spawn(move || unsafe {
        let class_name = wide("ArkMsgBoxPreview");
        let hinst = GetModuleHandleW(std::ptr::null());
        let cursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: 0,
            lpfn_wnd_proc: Some(preview_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: cursor,
            h_brush: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide("MsgBox preview").as_ptr(),
            WS_CHILD | WS_VISIBLE,
            x,
            y,
            w,
            h,
            parent as HWND,
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        let (theme, skin, text, title, buttons, icon, default_index) = initial;
        let mut look = Look::new(&theme, &skin);
        let mut dlg = Dialog::message_box(&mut look, &text, &title, buttons, icon, default_index);
        dlg.hwnd = hwnd;
        let ctx = Box::into_raw(Box::new(PreviewCtx { dlg, rx }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx as isize);
        let _ = hwnd_tx.send(hwnd as isize);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = Box::from_raw(ctx);
    });
    let hwnd = hwnd_rx.recv().unwrap_or(0) as HWND;
    MsgBoxPreview { hwnd, tx }
}

unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ctx = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PreviewCtx;
    if ctx.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ctx = &mut *ctx;
    if msg == WM_PREVIEW {
        while let Ok(cmd) = ctx.rx.try_recv() {
            match cmd {
                PreviewMsg::Update {
                    theme,
                    skin,
                    text,
                    title,
                    buttons,
                    icon,
                    default_index,
                } => {
                    let mut look = Look::new(&theme, &skin);
                    let mut dlg = Dialog::message_box(
                        &mut look,
                        &text,
                        &title,
                        buttons,
                        icon,
                        default_index,
                    );
                    dlg.hwnd = hwnd;
                    ctx.dlg = dlg;
                }
                PreviewMsg::SetRect { x, y, w, h } => {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        x,
                        y,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
        InvalidateRect(hwnd, std::ptr::null(), 0);
        return 0;
    }
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            ctx.dlg.paint_preview();
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

static TOOLTIP_HWND: AtomicIsize = AtomicIsize::new(0);
static TOAST_HWND: AtomicIsize = AtomicIsize::new(0);
static SPLASH_HWND: AtomicIsize = AtomicIsize::new(0);

fn close_handle(slot: &AtomicIsize) {
    let h = slot.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, WM_CLOSE, 0, 0) };
    }
}

/// Work area of the monitor nearest to `pt`.
fn work_area_at(pt: POINT) -> RECT {
    let mut info = MonitorInfo {
        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
        rc_monitor: RECT::default(),
        rc_work: RECT::default(),
        dw_flags: 0,
    };
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    if unsafe { GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut info) } == 0 {
        return work_area();
    }
    info.rc_work
}

/// Where a `w`x`h` tooltip fits whole in `wa`: moved left at the right edge,
/// and above the cursor (never under it) at the bottom one.
fn tip_position(at: POINT, cursor: Option<POINT>, w: i32, h: i32, wa: RECT) -> (i32, i32) {
    let x = at.x.min(wa.right - w).max(wa.left);
    let mut y = at.y.min(wa.bottom - h).max(wa.top);
    if let Some(cursor) = cursor {
        if at.y + h > wa.bottom {
            y = (cursor.y - h - 8).max(wa.top);
        }
    }
    (x, y)
}

/// Show a tooltip at `(x, y)` in **screen** coordinates. `x < 0` follows the
/// mouse cursor, which is AHK's default. Replaces any previous tooltip.
pub fn tooltip(theme: &Theme, skin: &Skin, text: &str, x: i32, y: i32) -> isize {
    close_handle(&TOOLTIP_HWND);
    if text.trim().is_empty() {
        return 0;
    }
    let mut look = Look::new(theme, skin);
    let mut dlg = Dialog::tip(&mut look, text);
    let (at, cursor) = if x < 0 || y < 0 {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) };
        (POINT { x: pt.x + 16, y: pt.y + 22 }, Some(pt))
    } else {
        (POINT { x, y }, None)
    };
    (dlg.x, dlg.y) = tip_position(at, cursor, dlg.w, dlg.h, work_area_at(cursor.unwrap_or(at)));
    let hwnd = spawn_popup(dlg, 0, false);
    TOOLTIP_HWND.store(hwnd as isize, Ordering::SeqCst);
    hwnd as isize
}

/// Remove the tooltip shown by [`tooltip`], if any.
pub fn close_tooltip() {
    close_handle(&TOOLTIP_HWND);
}

/// Toast in the bottom-right corner of the work area, like `TrayTip`.
/// `ms = 0` keeps the default of 5 seconds.
pub fn tray_tip(theme: &Theme, skin: &Skin, title: &str, text: &str, ms: u32) {
    close_handle(&TOAST_HWND);
    let mut look = Look::new(theme, skin);
    let mut dlg = Dialog::toast(&mut look, title, text);
    let wa = work_area();
    dlg.anchor_bottom_right(wa);
    let hwnd = spawn_popup(dlg, if ms == 0 { 5000 } else { ms }, false);
    TOAST_HWND.store(hwnd as isize, Ordering::SeqCst);
}

/// Centred splash window. `ms = 0` leaves it open until [`close_splash`].
pub fn splash(theme: &Theme, skin: &Skin, title: &str, text: &str, logo: Option<&str>, ms: u32) {
    close_handle(&SPLASH_HWND);
    let mut look = Look::new(theme, skin);
    let mut dlg = Dialog::splash(&mut look, title, text, logo);
    let wa = work_area();
    dlg.center(wa);
    let hwnd = spawn_popup(dlg, ms, true);
    SPLASH_HWND.store(hwnd as isize, Ordering::SeqCst);
}

/// Close the splash opened with `ms = 0`.
pub fn close_splash() {
    close_handle(&SPLASH_HWND);
}

/// Create the popup in its own thread and run its message loop there, so the
/// script keeps running. Returns the HWND once the window exists.
fn spawn_popup(dlg: Dialog, ms: u32, activate: bool) -> HWND {
    let (tx, rx) = mpsc::channel::<isize>();
    std::thread::spawn(move || {
        let mut dlg = dlg;
        let hwnd = dlg.create(true, !activate);
        let _ = tx.send(hwnd as isize);
        unsafe {
            let ctx = Box::into_raw(Box::new(Ctx {
                dlg: &mut dlg as *mut Dialog,
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx as isize);
            ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
            if ms > 0 {
                SetTimer(hwnd, 1, ms, std::ptr::null_mut());
            }
            UpdateWindow(hwnd);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if dlg.done {
                    break;
                }
            }
            if IsWindow(hwnd) != 0 {
                DestroyWindow(hwnd);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = Box::from_raw(ctx);
        }
    });
    rx.recv().unwrap_or(0) as HWND
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unanswered_message_box_never_picks_a_button() {
        let (theme, skin) = (Theme::dark(), Skin::new());
        let id = message_box(&theme, &skin, "?", "ark test", Buttons::YesNo, Icon::Question, 0, 200);
        assert_eq!(id, ID_TIMEOUT);
    }

    #[test]
    fn button_texts_lose_their_access_key() {
        assert_eq!(without_access_key("&Yes"), "Yes");
        assert_eq!(without_access_key("Om&itir"), "Omitir");
        assert_eq!(without_access_key("はい(&Y)"), "はい");
        assert_eq!(without_access_key("OK"), "OK");
        for id in ID_OK..=ID_IGNORE {
            let text = button_text(id);
            assert!(!text.is_empty() && !text.contains('&'), "{id}: {text}");
        }
    }

    #[test]
    fn tooltip_takes_the_sidebar_balloon_colors() {
        let plain = Look::new(&crate::Theme::light(), &crate::Skin::parse("text { color: #111111; }"));
        assert_eq!(plain.tip_colors(), None);
        let skin = crate::Skin::parse("sidebar.nav { tooltip-background: #0D0F10; tooltip-color: #F4F4F2; }");
        let (bg, fg) = Look::new(&crate::Theme::light(), &skin).tip_colors().unwrap();
        assert_eq!((bg & 0xFF_FFFF, fg & 0xFF_FFFF), (0x0D0F10, 0xF4F4F2));
    }

    #[test]
    fn transparent_label_skin_keeps_an_opaque_card() {
        let look = Look::new(&crate::Theme::light(), &crate::Skin::parse("text { background: transparent; }"));
        let card = look.card();
        assert_eq!(card.bg.map(|c| c >> 24), Some(0xFF));
    }

    #[test]
    fn a_light_window_skin_gives_a_light_popup_over_the_dark_theme() {
        let skin = crate::Skin::parse(
            "window { background: #F4F5F7; border-color: #E6E8EC; }\nwindow.otra { background: #000000; }",
        );
        let card = Look::new(&crate::Theme::dark(), &skin).card();
        assert_eq!(card.bg, crate::parse_color("#F4F5F7"));
        assert_eq!(card.border, crate::parse_color("#E6E8EC"));
        // Sin regla `window` sigue el panel del tema.
        let card = Look::new(&crate::Theme::dark(), &crate::Skin::new()).card();
        assert_eq!(card.bg, Some(crate::Theme::dark().panel));
    }

    use super::*;

    #[test]
    fn a_tooltip_always_fits_in_its_monitor() {
        let wa = RECT { left: 0, top: 0, right: 1366, bottom: 728 };
        let near = |x, y| {
            let cursor = POINT { x, y };
            tip_position(POINT { x: x + 16, y: y + 22 }, Some(cursor), 200, 40, wa)
        };
        assert_eq!(near(100, 100), (116, 122));
        assert_eq!(near(1300, 100), (1166, 122));
        assert_eq!(near(1360, 700), (1166, 652));
        assert_eq!(tip_position(POINT { x: 1300, y: 720 }, None, 200, 40, wa), (1166, 688));
    }

    #[test]
    fn escape_prefers_cancel_over_no() {
        assert_eq!(escape_id(&[ID_YES, ID_NO, ID_CANCEL]), ID_CANCEL);
        assert_eq!(escape_id(&[ID_YES, ID_NO]), ID_NO);
        assert_eq!(escape_id(&[ID_OK]), ID_OK);
    }

    #[test]
    fn message_box_grows_to_fit_three_buttons() {
        let widths = vec![100, 110, 120];
        let content_w = 320;
        let w = message_box_width(content_w, &widths);
        let row_w = widths.iter().sum::<i32>() + BTN_GAP * 2;
        assert!(
            w >= row_w + MB_PAD * 2,
            "el MsgBox debe crecer para que la fila de botones no se corte: {w} < {}",
            row_w + MB_PAD * 2
        );
        let specs = button_specs(Buttons::AbortRetryIgnore);
        let btns = layout_buttons(&specs, &widths, w, 200);
        assert_eq!(btns.len(), 3);
        assert!(btns.last().unwrap().x + btns.last().unwrap().w <= w - MB_PAD);
        assert!(btns[0].x >= MB_PAD);
    }

    #[test]
    fn message_box_width_stays_between_min_and_max_unless_buttons_need_more() {
        assert_eq!(message_box_width(10, &[92]), MB_W_MIN);
        assert_eq!(message_box_width(5000, &[92]), MB_W_MAX);
        let wide = vec![200, 200, 200];
        assert_eq!(message_box_width(10, &wide), 600 + BTN_GAP * 2 + MB_PAD * 2);
    }

    #[test]
    fn dark_cards_get_the_light_icon_shades() {
        assert!(is_dark(0xFF1E_1E2E));
        assert!(!is_dark(0xFFFF_FFFF));
        assert_ne!(icon_tone(Icon::Info, 0, true), icon_tone(Icon::Info, 0, false));
        assert_eq!(icon_tone(Icon::Question, 0xFF12_3456, true), 0xFF12_3456);
    }

    #[test]
    fn mix_blends_each_channel_and_keeps_alpha_opaque() {
        assert_eq!(mix(0xFF00_0000, 0xFFFF_FFFF, 0.0), 0xFF00_0000);
        assert_eq!(mix(0xFF00_0000, 0xFFFF_FFFF, 1.0), 0xFFFF_FFFF);
        assert_eq!(mix(0x0000_0000, 0xFF64_C8FF, 0.5), 0xFF32_6480);
    }

    #[test]
    fn buttons_are_right_aligned_without_overlap() {
        let specs = button_specs(Buttons::YesNoCancel);
        let widths = vec![100, 90, 92];
        let btns = layout_buttons(&specs, &widths, 400, 200);
        assert_eq!(btns.len(), 3);
        // Right edge on the dialog padding.
        let last = btns.last().unwrap();
        assert_eq!(last.x + last.w, 400 - MB_PAD);
        // No overlap, left to right, and the order matches the spec.
        for pair in btns.windows(2) {
            assert!(
                pair[0].x + pair[0].w + BTN_GAP <= pair[1].x,
                "los botones se solapan: {:?} vs {:?}",
                pair[0],
                pair[1]
            );
        }
        assert_eq!(btns[0].id, ID_YES);
        assert_eq!(btns[2].id, ID_CANCEL);
        assert!(btns[0].primary);
        assert!(btns.iter().all(|b| b.h == BTN_H));
    }

    #[test]
    fn clicking_a_button_maps_to_its_index() {
        let specs = button_specs(Buttons::YesNoCancel);
        let widths = vec![100, 90, 92];
        let btns = layout_buttons(&specs, &widths, 400, 200);
        for (i, b) in btns.iter().enumerate() {
            // Centro del botón, y las cuatro esquinas.
            let cx = b.x + b.w / 2;
            let cy = b.y + b.h / 2;
            assert_eq!(hit_button(&btns, cx, cy), i as i32);
            assert_eq!(hit_button(&btns, b.x, b.y), i as i32);
            assert_eq!(hit_button(&btns, b.x + b.w - 1, b.y + b.h - 1), i as i32);
        }
        // Fuera de los botones: el hueco entre dos y el borde del diálogo.
        let gap_x = btns[0].x + btns[0].w + BTN_GAP / 2;
        assert_eq!(hit_button(&btns, gap_x, btns[0].y + 4), -1);
        assert_eq!(hit_button(&btns, 4, 4), -1);
        assert_eq!(hit_button(&btns, 4, 400), -1);
    }

    #[test]
    fn button_sets_match_their_ids() {
        assert_eq!(button_specs(Buttons::Ok).len(), 1);
        assert_eq!(button_specs(Buttons::OkCancel).len(), 2);
        assert_eq!(button_specs(Buttons::YesNo).len(), 2);
        assert_eq!(button_specs(Buttons::YesNoCancel).len(), 3);
        assert_eq!(button_specs(Buttons::RetryCancel).len(), 2);
        assert_eq!(button_specs(Buttons::AbortRetryIgnore).len(), 3);
        // Exactly one primary button per dialog (the Enter key target).
        for b in [
            Buttons::Ok,
            Buttons::OkCancel,
            Buttons::YesNo,
            Buttons::YesNoCancel,
            Buttons::RetryCancel,
            Buttons::AbortRetryIgnore,
        ] {
            assert_eq!(button_specs(b).iter().filter(|s| s.2).count(), 1);
        }
    }
}
