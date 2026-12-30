//! Skinnable GUI drawn entirely by us with GDI+ (no Win32 common controls).
//!
//! Everything is anti-aliased and double buffered, so controls look smooth and
//! modern: rounded corners, gradients, very soft drop shadows and hover /
//! pressed states.
//!
//! ## Skin format (`.arkskin`)
//!
//! CSS-inspired, both dialects work:
//!
//! ```css
//! button {
//!     background: linear-gradient(#45475a, #313244);
//!     color: #cdd6f4;
//!     border-color: #585b70;
//!     border-width: 1;
//!     radius: 10;
//!     shadow: 10;              /* blur in px (enabled) */
//!     shadow-color: #55000000; /* AARRGGBB */
//!     shadow-offset: 3;
//!     padding: 10;
//! }
//!
//! button.primary:hover { background: #89b4fa; color: #11111b; }
//! [button.primary] { ... }     /* legacy bracket form */
//! ```
//!
//! Selectors: `type`, `#id`, `.class`, `:hover`, `:pressed`, `:checked`,
//! `:focus`. Properties: `background`/`bg` (solid or `linear-gradient(a, b)`),
//! `background-start`, `background-end`, `color`/`fg`, `border-color`,
//! `border-width`, `radius`, `shadow`, `shadow-color`, `shadow-blur`,
//! `shadow-offset`, `padding`, `text-align`, `font-family`, `font-size`,
//! `font-weight`, `accent-color`.
//!
//! Colours accept `#RGB`, `#RRGGBB`, `#AARRGGBB`, `rgb(r,g,b)`, `rgba(r,g,b,a)`
//! and `transparent`. All colours are stored as GDI+ ARGB (`0xAARRGGBB`).

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use ark_win::gdiplus::{self, Font, FontFamily, Graphics, HAlign, Image, VAlign};
use ark_win::*;

/// Styled, skin-aware popups: `MsgBox`, `ToolTip`, `TrayTip` and the splash.
pub mod dialogs;
pub mod edit;
mod desk;
mod effects;
mod glass;
pub mod svg;
pub mod html;
pub mod error_box;
pub mod input_box;
pub mod menu;
/// Items in one text, `a|b`. An Array whose items have a `|` comes as
/// `\u{1}a|1\u{1}b` (see `join_items`).
pub fn split_items(text: &str) -> Vec<String> {
    match text.strip_prefix('\u{1}') {
        Some(rest) => rest.split('\u{1}').map(str::to_string).collect(),
        None => text.split('|').map(str::to_string).collect(),
    }
}

pub fn join_items(items: &[String]) -> String {
    if items.iter().any(|i| i.contains('|')) {
        return format!("\u{1}{}", items.join("\u{1}"));
    }
    items.join("|")
}

pub mod native;
pub mod native_list;
pub mod native_opt;
pub mod native_tip;
pub mod pdf;
pub mod print;
pub mod skin_doc;
pub mod tray;

pub use dialogs::{Buttons as DialogButtons, Icon as DialogIcon};

// ---------------------------------------------------------------------------
// Colour helpers
// ---------------------------------------------------------------------------

pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    argb(255, r, g, b)
}

fn with_alpha(c: u32, a: u8) -> u32 {
    (c & 0x00FF_FFFF) | ((a as u32) << 24)
}

fn alpha_of(c: u32) -> u8 {
    ((c >> 24) & 0xFF) as u8
}

fn blend(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let chan = |shift: u32| {
        let x = ((a >> shift) & 0xFF) as f32;
        let y = ((b >> shift) & 0xFF) as f32;
        ((x + (y - x) * t).round() as u32) & 0xFF
    };
    (chan(24) << 24) | (chan(16) << 16) | (chan(8) << 8) | chan(0)
}

fn lighten(c: u32, t: f32) -> u32 {
    blend(c, 0xFFFF_FFFF, t)
}

fn darken(c: u32, t: f32) -> u32 {
    blend(c, 0xFF00_0000, t)
}

fn is_light(c: u32) -> bool {
    let r = ((c >> 16) & 0xFF) as f32;
    let g = ((c >> 8) & 0xFF) as f32;
    let b = (c & 0xFF) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) > 150.0
}

/// WCAG relative luminance (0 = black, 1 = white). Used by the skin tests.
#[cfg(test)]
fn luminance(c: u32) -> f32 {
    let lin = |shift: u32| {
        let v = ((c >> shift) & 0xFF) as f32 / 255.0;
        if v <= 0.039_28 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(16) + 0.7152 * lin(8) + 0.0722 * lin(0)
}

/// WCAG contrast ratio between two colours (1..21).
#[cfg(test)]
fn contrast(a: u32, b: u32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Parse a colour string into ARGB.
pub fn parse_color(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("transparent") {
        return Some(0);
    }
    if let Some(rest) = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))
        .or_else(|| s.strip_prefix("RGBA("))
        .or_else(|| s.strip_prefix("RGB("))
    {
        let inner = rest.trim_end_matches(')');
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
        if parts.len() < 3 {
            return None;
        }
        let r: u8 = parts[0].parse().ok()?;
        let g: u8 = parts[1].parse().ok()?;
        let b: u8 = parts[2].parse().ok()?;
        let a = if parts.len() > 3 {
            let raw = parts[3];
            let f: f32 = raw.trim_end_matches('%').parse().ok()?;
            let v = if raw.contains('%') {
                f * 2.55
            } else {
                f * 255.0
            };
            v.round().clamp(0.0, 255.0) as u8
        } else {
            255
        };
        return Some(argb(a, r, g, b));
    }
    let hex = s.trim_start_matches('#');
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(rgb(r, g, b))
        }
        6 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            Some(0xFF00_0000 | v)
        }
        8 => u32::from_str_radix(hex, 16).ok(),
        _ => None,
    }
}

/// Named colours shared by AHK v2 font options, skins and the ListView
/// colour API. Values are opaque ARGB (see [`rgb`]).
pub fn parse_named_color(s: &str) -> Option<u32> {
    let (r, g, b) = match s.trim().to_ascii_lowercase().as_str() {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "gray" | "grey" => (128, 128, 128),
        "silver" => (192, 192, 192),
        "maroon" => (128, 0, 0),
        "olive" => (128, 128, 0),
        "navy" => (0, 0, 128),
        "purple" => (128, 0, 128),
        "teal" => (0, 128, 128),
        "lime" => (0, 255, 0),
        "orange" => (255, 165, 0),
        "lightyellow" => (255, 255, 224),
        "lightgreen" => (144, 238, 144),
        "lightblue" => (173, 216, 230),
        "lightgray" | "lightgrey" => (211, 211, 211),
        _ => return None,
    };
    Some(rgb(r, g, b))
}

/// Colour syntax accepted by the ListView colour API (an AutoRustKey
/// extension: AHK v2 has no per-cell colours). In addition to the forms in
/// [`parse_color`] (`#RGB`, `#RRGGBB`, `rgb(...)`, `rgba(...)`) this accepts
/// `cRRGGBB` / `0xRRGGBB` / bare `RRGGBB` and the names in
/// [`parse_named_color`]. **Hex is RGB**, not AHK's BGR `COLORREF`.
/// `""`, `Default`, `None`, `Clear`, `-` and `transparent` mean «no override».
pub fn parse_list_color(s: &str) -> Option<u32> {
    let t = s.trim();
    if t.is_empty()
        || t.eq_ignore_ascii_case("default")
        || t.eq_ignore_ascii_case("none")
        || t.eq_ignore_ascii_case("clear")
        || t == "-"
    {
        return None;
    }
    let bare = t
        .strip_prefix('#')
        .or_else(|| t.strip_prefix("0x"))
        .or_else(|| t.strip_prefix("0X"))
        .or_else(|| t.strip_prefix('c'))
        .or_else(|| t.strip_prefix('C'))
        .unwrap_or(t);
    let parsed = parse_color(bare)
        .or_else(|| parse_named_color(bare))
        .or_else(|| parse_color(t))
        .or_else(|| parse_named_color(t));
    // `transparent` returns ARGB 0: treat it as «drop the override» instead
    // of painting a 0-alpha rectangle that GDI+ would ignore anyway.
    parsed.filter(|c| *c != 0)
}

/// Background/text colour pair attached to a ListView cell, row or column.
/// `None` on a channel means «inherit from the layer below / the theme».
///
/// A channel can be a **fixed** colour (`#FFCCCC`, `Red`, …) or a **symbolic**
/// one (`ok`, `error`, `sel`, …) that follows the current theme, so a row
/// painted with `ok` keeps looking right after `LoadSkin` switches from dark to
/// light (P-35). The fixed ones are dropped on `LoadSkin`; the symbolic ones
/// survive because they are re-resolved against the new theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellColors {
    pub back: Option<Ink>,
    pub text: Option<Ink>,
}

/// A colour as written by the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// `#RRGGBB` / `Red` / `cFF0000`: does not change with the theme.
    Fixed(u32),
    /// `ok` / `error` / `sel`: resolved against the theme every time it paints.
    Slot(Slot),
}

impl Ink {
    pub fn resolve(self, theme: &Theme) -> u32 {
        match self {
            Ink::Fixed(c) => c,
            Ink::Slot(s) => s.resolve(theme),
        }
    }
}

/// Semantic colour names accepted by the ListView colour API (and by any other
/// place that reads a colour from a script). They are **not** fixed values: the
/// same name is a pale green on the dark themes and a deep green on the light
/// ones, which is what makes them survive a skin change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Ok,
    Error,
    Warn,
    Info,
    OkBg,
    ErrorBg,
    WarnBg,
    InfoBg,
    Sel,
    Accent,
    AccentFg,
    Muted,
    Bg,
    Fg,
    Panel,
    Input,
    Border,
}

impl Slot {
    /// `None` when `name` is not a token (the caller then tries a literal
    /// colour).
    pub fn from_name(name: &str) -> Option<Slot> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "ok" | "good" | "success" => Slot::Ok,
            "error" | "bad" | "danger" => Slot::Error,
            "warn" | "warning" => Slot::Warn,
            "info" => Slot::Info,
            "okbg" | "ok-bg" | "goodbg" | "successbg" => Slot::OkBg,
            "errorbg" | "badbg" | "dangerbg" => Slot::ErrorBg,
            "warnbg" | "warningbg" => Slot::WarnBg,
            "infobg" => Slot::InfoBg,
            "sel" | "selection" => Slot::Sel,
            "accent" => Slot::Accent,
            "accentfg" | "accent-fg" => Slot::AccentFg,
            "muted" => Slot::Muted,
            "bg" | "background" => Slot::Bg,
            "fg" | "foreground" | "text" => Slot::Fg,
            "panel" => Slot::Panel,
            "input" => Slot::Input,
            "border" => Slot::Border,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Slot::Ok => "ok",
            Slot::Error => "error",
            Slot::Warn => "warn",
            Slot::Info => "info",
            Slot::OkBg => "okbg",
            Slot::ErrorBg => "errorbg",
            Slot::WarnBg => "warnbg",
            Slot::InfoBg => "infobg",
            Slot::Sel => "sel",
            Slot::Accent => "accent",
            Slot::AccentFg => "accentfg",
            Slot::Muted => "muted",
            Slot::Bg => "bg",
            Slot::Fg => "fg",
            Slot::Panel => "panel",
            Slot::Input => "input",
            Slot::Border => "border",
        }
    }

    /// Theme-aware value. `ok`/`error`/… are readable on top of the theme
    /// background; `okbg`/… are readable *under* the theme foreground.
    pub fn resolve(self, t: &Theme) -> u32 {
        let dark = is_dark(t.bg);
        match self {
            Slot::Ok => {
                if dark {
                    rgb(0x81, 0xC7, 0x84)
                } else {
                    rgb(0x2E, 0x7D, 0x32)
                }
            }
            Slot::Error => {
                if dark {
                    rgb(0xEF, 0x9A, 0x9A)
                } else {
                    rgb(0xC6, 0x28, 0x28)
                }
            }
            Slot::Warn => {
                if dark {
                    rgb(0xFF, 0xD5, 0x4F)
                } else {
                    rgb(0x8D, 0x6E, 0x00)
                }
            }
            Slot::Info => {
                if dark {
                    rgb(0x81, 0xD4, 0xFA)
                } else {
                    rgb(0x01, 0x57, 0x9B)
                }
            }
            Slot::OkBg => {
                if dark {
                    rgb(0x1B, 0x33, 0x20)
                } else {
                    rgb(0xE3, 0xF2, 0xE5)
                }
            }
            Slot::ErrorBg => {
                if dark {
                    rgb(0x3A, 0x1C, 0x1C)
                } else {
                    rgb(0xFD, 0xE4, 0xE4)
                }
            }
            Slot::WarnBg => {
                if dark {
                    rgb(0x3A, 0x31, 0x16)
                } else {
                    rgb(0xFF, 0xF6, 0xD6)
                }
            }
            Slot::InfoBg => {
                if dark {
                    rgb(0x16, 0x2C, 0x3A)
                } else {
                    rgb(0xE1, 0xF2, 0xFD)
                }
            }
            Slot::Sel | Slot::Accent => t.accent,
            Slot::AccentFg => t.accent_fg,
            Slot::Muted => t.muted,
            Slot::Bg => t.bg,
            Slot::Fg => t.fg,
            Slot::Panel => t.panel,
            Slot::Input => t.input,
            Slot::Border => t.border,
        }
    }
}

/// Is this background colour dark? Decides which variant of the semantic
/// colours applies.
pub fn is_dark(color: u32) -> bool {
    let r = ((color >> 16) & 0xFF) as f32;
    let g = ((color >> 8) & 0xFF) as f32;
    let b = (color & 0xFF) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) < 128.0
}

impl CellColors {
    pub fn parse(back: &str, text: &str) -> Self {
        CellColors {
            back: parse_ink(back),
            text: parse_ink(text),
        }
    }
    pub fn is_empty(self) -> bool {
        self.back.is_none() && self.text.is_none()
    }
    /// `true` when any channel is a fixed colour: those are the ones a skin
    /// change invalidates.
    pub fn has_fixed(self) -> bool {
        matches!(self.back, Some(Ink::Fixed(_))) || matches!(self.text, Some(Ink::Fixed(_)))
    }
    /// Drop the fixed channels, keep the symbolic ones.
    pub fn keep_symbolic(self) -> Self {
        let keep = |i: Option<Ink>| match i {
            Some(Ink::Slot(s)) => Some(Ink::Slot(s)),
            _ => None,
        };
        CellColors {
            back: keep(self.back),
            text: keep(self.text),
        }
    }
    /// Layer `over` on top of `self`, channel by channel.
    pub fn over(self, over: Self) -> Self {
        CellColors {
            back: over.back.or(self.back),
            text: over.text.or(self.text),
        }
    }
    /// Resolved `(background, text)` for the given theme.
    pub fn resolved(self, theme: &Theme) -> (Option<u32>, Option<u32>) {
        (
            self.back.map(|c| c.resolve(theme)),
            self.text.map(|c| c.resolve(theme)),
        )
    }
    /// `"#RRGGBB|#RRGGBB"` (background|text); an empty side means default.
    /// Symbolic channels print as their token name (`ok`, `error`, …).
    pub fn describe(self) -> String {
        let f = |c: Option<Ink>| match c {
            Some(Ink::Fixed(v)) => format!("#{:06X}", v & 0x00FF_FFFF),
            Some(Ink::Slot(s)) => s.name().to_string(),
            None => String::new(),
        };
        format!("{}|{}", f(self.back), f(self.text))
    }
}

/// Like [`parse_list_color`] but also accepts the semantic tokens of
/// [`Slot`]. Tokens win over names, so `text` means `Theme::fg` and not the
/// `Text` colour of the old AHK GUI options.
pub fn parse_ink(s: &str) -> Option<Ink> {
    if let Some(slot) = Slot::from_name(s) {
        // `Text` / `Background` as *tokens* only when they are not a colour
        // keyword the user could have meant; both are theme channels anyway.
        return Some(Ink::Slot(slot));
    }
    parse_list_color(s).map(Ink::Fixed)
}

/// Expand `"1,3,5-7"` into 1-based indices <= `max`. `""`, `"0"`, `"*"` and
/// `"All"` mean «every index». Used by all the ListView colour setters so a
/// single call can paint several rows / columns / cells at once.
fn parse_index_spec(spec: &str, max: usize) -> Vec<usize> {
    let t = spec.trim();
    if t.is_empty() || t == "*" || t.eq_ignore_ascii_case("all") || t.parse::<usize>() == Ok(0) {
        return (1..=max).collect();
    }
    let mut out = Vec::new();
    for part in t.split(',') {
        let p = part.trim();
        if let Some((a, b)) = p.split_once('-') {
            let lo = a.trim().parse::<usize>().unwrap_or(0);
            let hi = b.trim().parse::<usize>().unwrap_or(0);
            if lo > 0 && hi >= lo {
                out.extend(lo..=hi);
            }
        } else if let Ok(i) = p.parse::<usize>() {
            out.push(i);
        }
    }
    out.retain(|i| *i >= 1 && *i <= max);
    out.sort_unstable();
    out.dedup();
    out
}

/// Colour tokens inside `lv.Add` / `lv.Insert` / `lv.Modify` option strings:
/// `Back#FFCCCC`, `Back:#FFCCCC`, `TextRed`, `cFF0000`, `Clear`.
/// `None` = no colour token at all; `Some(CellColors::default())` = explicit
/// clear (used by `Modify` to remove a previously assigned row colour).
fn parse_row_color_options(options: &str) -> Option<CellColors> {
    let mut colors = CellColors::default();
    let mut seen = false;
    for token in options.split_whitespace() {
        let (key, val) =
            if let Some((k, v)) = token.split_once(':').or_else(|| token.split_once('=')) {
                (k.to_string(), v)
            } else {
                let low = token.to_ascii_lowercase();
                // Longest keys first: `c` would otherwise swallow `Clear`,
                // `Color` and `Colour` before they can be recognised.
                let keys = [
                    "background",
                    "back",
                    "bg",
                    "text",
                    "fore",
                    "fg",
                    "colour",
                    "color",
                    "clear",
                    "default",
                    "c",
                ];
                let mut found = None;
                for k in keys {
                    if low.starts_with(k) {
                        found = Some((k.to_string(), &token[k.len()..]));
                        break;
                    }
                }
                match found {
                    Some(pair) => pair,
                    None => continue,
                }
            };
        let parsed = parse_ink(val);
        let key = key.to_ascii_lowercase();
        // AHK's `c` prefix is ambiguous with `Checked` / `Center`: only treat
        // it as a colour when the remainder actually parses as one.
        if key == "c" && parsed.is_none() && !val.is_empty() {
            continue;
        }
        match key.as_str() {
            "back" | "bg" | "background" => {
                colors.back = parsed;
                seen = true;
            }
            "text" | "fore" | "fg" | "colour" | "color" | "c" => {
                colors.text = parsed;
                seen = true;
            }
            "clear" | "default" => {
                colors = CellColors::default();
                seen = true;
            }
            _ => {}
        }
    }
    seen.then_some(colors)
}

/// Comparison used by `ColorIf`. Numbers compare numerically when both sides
/// parse as f64; otherwise the comparison is case-insensitive lexicographic.
fn color_if_matches(cell: &str, op: &str, value: &str) -> bool {
    use std::cmp::Ordering;
    let a = cell.trim();
    let b = value.trim();
    let eq = match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a.eq_ignore_ascii_case(b),
    };
    let ord = match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        _ => a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()),
    };
    let contains = a.to_ascii_lowercase().contains(&b.to_ascii_lowercase());
    match op.trim().to_ascii_lowercase().as_str() {
        "!=" | "<>" | "ne" | "noteq" => !eq,
        "contains" | "has" => contains,
        ">" | "gt" => ord == Ordering::Greater,
        ">=" | "ge" => ord != Ordering::Less,
        "<" | "lt" => ord == Ordering::Less,
        "<=" | "le" => ord != Ordering::Greater,
        // "" | "=" | "==" | "eq" and any unknown operator: equality.
        _ => eq,
    }
}

fn assign_colors(slot: &mut Option<CellColors>, colors: CellColors) {
    *slot = (!colors.is_empty()).then_some(colors);
}

// ---------------------------------------------------------------------------
// Style properties
// ---------------------------------------------------------------------------

/// A set of style properties. Used for skin rules and inline control styles.
#[derive(Clone, Debug, Default)]
pub struct StyleProps {
    pub bg: Option<u32>,
    pub bg_start: Option<u32>,
    pub bg_end: Option<u32>,
    pub fg: Option<u32>,
    pub border: Option<u32>,
    pub border_width: Option<i32>,
    pub radius: Option<i32>,
    pub shadow: Option<u32>,
    pub shadow_blur: Option<i32>,
    pub shadow_offset: Option<i32>,
    pub shadow_enabled: Option<bool>,
    pub padding: Option<i32>,
    pub align: Option<HAlign>,
    pub accent: Option<u32>,
    /// Toggle-specific disabled colours. When present they are used verbatim
    /// instead of blending the enabled colours towards the window background.
    pub disabled_bg: Option<u32>,
    pub disabled_accent: Option<u32>,
    pub disabled_fg: Option<u32>,
    /// Scrollbar of the list controls. Four separate knobs so a `.arkskin` can
    /// paint the track, the thumb and the arrow triangles independently; when
    /// one is missing it falls back to the text colour of the control, which is
    /// what every skin got before these existed.
    pub scroll_track: Option<u32>,
    pub scroll_thumb: Option<u32>,
    pub scroll_arrow: Option<u32>,
    pub scroll_arrow_bg: Option<u32>,
    pub font_family: Option<String>,
    pub font_size: Option<i32>,
    pub font_bold: Option<bool>,
    /// Opt-in automatic line wrapping for `Text` controls. Off by default so
    /// existing layouts keep their single-line labels. Distinct from
    /// `Control.wrap`, which is the AHK v2 option for multi-line Edits.
    pub wrap: Option<bool>,
    /// `Edit`: texto guía cuando está vacío, prefijo (`$`), sufijo apagado
    /// (`auto`) y tecla-hint dibujada como tecla (`F2`). `hint` vale también
    /// para `Button` (`Enter ↵`).
    pub placeholder: Option<String>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub hint: Option<String>,
    /// `Edit`: botón × para vaciar el campo mientras tiene texto.
    pub clearable: Option<bool>,
    pub placeholder_color: Option<u32>,
    /// Color de los textos secundarios (`muted-color`).
    pub muted: Option<u32>,
    /// Halo de foco (`focus-ring`): anillo de 3 px por fuera del borde.
    pub ring: Option<u32>,
    /// `ListView`: métricas y colores de cabecera, selección y separadores.
    pub row_height: Option<i32>,
    pub header_height: Option<i32>,
    pub header_bg: Option<u32>,
    pub header_fg: Option<u32>,
    pub header_font_family: Option<String>,
    pub header_font_size: Option<i32>,
    /// `header-font-weight: bold` (cabecera en negrita).
    pub header_bold: Option<bool>,
    pub selection_bg: Option<u32>,
    pub selection_fg: Option<u32>,
    pub selection_bar: Option<u32>,
    pub stripe: Option<bool>,
    pub row_line: Option<u32>,
    pub cell_padding: Option<i32>,
    /// `ListView`: estilos de columna (`ModifyCol(n, "Chip")`, `Badge`,
    /// `Boxes`, `Strong`, `Muted`).
    pub chip_bg: Option<u32>,
    pub chip_fg: Option<u32>,
    pub chip_font_family: Option<String>,
    pub chip_font_size: Option<i32>,
    /// `chip-palette: #bg #fg, #bg #fg, ...`: cada valor del `Chip` toma un par
    /// según su primera palabra (ver [`chip_palette_index`]).
    pub chip_palette: Option<Vec<(u32, u32)>>,
    /// `chip-map: PAG #bg #fg, PEN #bg #fg`: colores fijos por palabra. Gana a
    /// `chip-palette` cuando alguna palabra de la celda coincide.
    pub chip_map: Option<Vec<(String, u32, u32)>>,
    /// Punto de aviso de un chip cuya celda termina en ` •`.
    pub chip_dot: Option<u32>,
    /// Ancho mínimo de cada píldora de una columna `Chip` (`chip-min-width`).
    pub chip_min_w: Option<i32>,
    /// `ListView`: filas de grupo (`lv.Modify(n, "Group")`).
    pub group_bg: Option<u32>,
    pub group_fg: Option<u32>,
    /// Panel: velo que oscurece la ventana detrás del panel visible.
    pub backdrop: Option<u32>,
    /// `sidebar`: badge de aviso (el texto del badge empieza con `*`).
    pub badge_alert_bg: Option<u32>,
    pub badge_bg: Option<u32>,
    pub badge_fg: Option<u32>,
    pub box_bg: Option<u32>,
    pub box_fg: Option<u32>,
    pub strong_font_family: Option<String>,
    /// `window`: barra de título propia (`title-background`, `title-color`).
    pub title_bg: Option<u32>,
    pub title_fg: Option<u32>,
    /// `ListView` columna `Chip`: alto y radio de la píldora (avatar 24×24).
    pub chip_height: Option<i32>,
    pub chip_radius: Option<i32>,
    /// `DropDownList`/`ComboBox`: punto de color antes del texto (selector
    /// tipo chip) y flecha simple de ese color, sin separador.
    pub dot_color: Option<u32>,
    pub arrow_color: Option<u32>,
    /// Contenedor: imagen decorativa a tamaño natural, recortada a la caja.
    pub bg_image: Option<String>,
    /// `background-position: right top` (por defecto `left top`).
    pub bg_image_pos: Option<String>,
    /// Tecla-hint (`F9`) rellena de este color en lugar de contorneada.
    pub hint_bg: Option<u32>,
    /// `ProgressRing`: color de la pista, grosor del anillo y subtitulo.
    pub track_color: Option<u32>,
    pub thickness: Option<i32>,
    pub subtitle: Option<String>,
    /// `ProgressRing`: dibuja lo que falta (arranca lleno y se vacia).
    pub countdown: Option<bool>,
    /// `ProgressRing`: tamaño del subtitulo (por defecto 30 % de `font-size`).
    pub subtitle_size: Option<i32>,
    /// `radius: 10 10 0 0`: radio de las dos esquinas de abajo (el de arriba
    /// es `radius`). `None` = las cuatro iguales.
    pub radius_bottom: Option<i32>,
    /// `border-top: 4 #0E9F8E`: franja de color arriba de la caja (tarjetas).
    pub border_top: Option<u32>,
    pub border_top_width: Option<i32>,
    /// Tecla-hint de un botón: color del texto y radio (`999` = píldora).
    pub hint_fg: Option<u32>,
    pub hint_radius: Option<i32>,
    /// `ListView`: fondo de la fila que está bajo el mouse.
    pub hover_bg: Option<u32>,
    /// `ListView`: `suffix-map: ▲ #15803D, ▼ #C2410C`. Una celda que termina
    /// en " ▲" dibuja ese signo más chico y de ese color.
    pub suffix_map: Option<Vec<(String, u32)>>,
    /// `ListView` columna `Tags`: el tramo con una ruta (`\\`) va como código.
    pub code_bg: Option<u32>,
    pub code_fg: Option<u32>,
    pub code_font_family: Option<String>,
    /// `ListView` columna `Tags`: radio de cada etiqueta (por defecto 6).
    pub tag_radius: Option<i32>,
    /// `fit: content`: un botón pinta su caja solo alrededor del ícono y el
    /// texto (alineada según `text-align`); el resto del lugar queda vacío.
    pub fit_content: Option<bool>,
    /// `sidebar`: `selection-style: tab` = el ítem elegido es una pestaña
    /// pegada al borde derecho (curvas cóncavas de `tab-radius`).
    pub tab_selection: Option<bool>,
    pub tab_radius: Option<i32>,
    /// `sidebar`: `icon-tint: true` tiñe los íconos (PNG de un color) con el
    /// color del texto del ítem (normal, hover o elegido).
    pub icon_tint: Option<bool>,
    /// `text-overflow: ellipsis`: a `Text` that does not fit ends in "…".
    pub ellipsis: Option<bool>,
    /// `sidebar` angosta: globo con el nombre y el contador del ítem bajo el
    /// mouse (`tooltip-background`, `tooltip-color`).
    pub tooltip_bg: Option<u32>,
    pub tooltip_fg: Option<u32>,
    /// `sidebar`: color del ícono/texto del ítem bajo el mouse.
    pub hover_fg: Option<u32>,
    /// `backdrop-filter`: desenfoque (px) y saturación de lo que hay detrás.
    pub glass: Option<(i32, f32)>,
    /// `pointer-events: none`: el mouse lo atraviesa.
    pub inert: Option<bool>,
    /// `tooltip`: globo con este texto al dejar el mouse encima.
    pub tooltip: Option<String>,
    /// Contenedor con `magnify: 1.4`: los botones que tiene adentro crecen
    /// hasta esa escala al acercar el mouse (dock).
    pub magnify: Option<f32>,
    /// `focus-ring: tab`: a button shows its ring only when Tab got there.
    pub ring_on_tab: Option<bool>,
    /// `ListView` columna `Tags`: `tag-map: MAIL #bg #fg, PRESENTACION PDF #bg #fg`.
    /// Un tramo igual a la clave va como etiqueta de esos colores.
    pub tag_map: Option<Vec<(String, u32, u32)>>,
    /// `transform` / `transition` (ver `effects.rs`).
    pub transform: Option<effects::Transform>,
    pub transition: Option<Vec<effects::Transition>>,
    pub animation: Option<Vec<effects::Animation>>,
    /// `animation-*` / `transition-*` sin la propiedad corta en la misma regla.
    pub longhands: Vec<(String, String)>,
    pub origin: Option<(effects::Len, effects::Len)>,
    pub opacity: Option<f32>,
    /// `overflow: hidden`: `::before` / `::after` no se salen de la caja.
    pub clip: Option<bool>,
    /// `box-shadow: inset`: difuminado y color.
    pub inset: Option<(i32, u32)>,
    /// `top right bottom left width height` de `::before` / `::after`.
    pub edges: [Option<effects::Len>; 6],
    /// Degradado con ángulo, varios pasos o radial (solo `::before`/`::after`).
    pub gradient: Option<effects::Gradient>,
}

/// Backwards-compatible alias: inline styles are just style properties.
pub type InlineStyle = StyleProps;

impl StyleProps {
    /// Una sola declaración (`placeholder`, `hint`…): el valor puede tener
    /// espacios, a diferencia de `parse`.
    pub fn set(&mut self, key: &str, val: &str) {
        let _ = apply_declaration(self, key, val);
    }

    /// Parse a whitespace separated inline style, e.g.
    /// `bg=#89b4fa color=#111 radius=12 shadow=14`.
    pub fn parse(options: &str) -> Self {
        let mut s = StyleProps::default();
        // Accept both `key=value` (script syntax) and `key: value` (CSS).
        let normalized = options.replace(':', "=");
        for token in normalized.split_whitespace() {
            if token.is_empty() {
                continue;
            }
            if let Some((key, val)) = token.split_once('=') {
                let _ = apply_declaration(&mut s, key, val);
            }
        }
        s
    }
}

/// Applies one `key: value`. Returns what is wrong with it (unknown property,
/// not a number), so `.arkskin` checks can report it.
fn apply_declaration(props: &mut StyleProps, key: &str, val: &str) -> Result<(), String> {
    let key = key.trim().to_ascii_lowercase();
    let val = val.trim().trim_end_matches(';').trim();
    if val.is_empty() {
        return Ok(());
    }
    let lower = val.to_ascii_lowercase();
    match key.as_str() {
        "background" | "background-color" | "bg" => {
            props.gradient = effects::parse_gradient(&lower);
            if let Some((a, b)) = parse_gradient(val) {
                props.bg_start = Some(a);
                props.bg_end = Some(b);
                props.bg = Some(a);
            } else if let Some(c) = parse_color(val) {
                props.bg = Some(c);
                props.bg_start = None;
                props.bg_end = None;
            }
        }
        "background-start" | "bg-start" | "background-from" => {
            if let Some(c) = parse_color(val) {
                props.bg_start = Some(c);
                if props.bg.is_none() {
                    props.bg = Some(c);
                }
            }
        }
        "background-end" | "bg-end" | "background-to" => {
            if let Some(c) = parse_color(val) {
                props.bg_end = Some(c);
            }
        }
        "color" | "fg" | "foreground" | "foreground-color" => {
            props.fg = parse_color(val);
        }
        "border" | "border-color" => {
            if lower == "none" {
                props.border = Some(0);
                props.border_width = Some(0);
            } else if let Some(c) = parse_color(val) {
                props.border = Some(c);
            } else {
                // `border: 2px solid #2098d1`, en cualquier orden.
                props.border = None;
                for part in effects::split_outside(val, char::is_whitespace) {
                    if let Ok(n) = px(part) {
                        props.border_width = Some(n);
                    } else if let Some(c) = parse_color(part) {
                        props.border = Some(c);
                    }
                }
            }
        }
        "border-width" => {
            props.border_width = Some(px(val)?);
        }
        "border-style" if lower != "none" => {}
        // En porcentaje solo se usa para lo todo redondo.
        "border-radius" | "radius" if val.ends_with('%') => props.radius = Some(if lower == "0%" { 0 } else { 999 }),
        "border-radius" | "radius" => {
            // `radius: 10 10 0 0` (como CSS: arriba-izq, arriba-der, abajo-der,
            // abajo-izq): arriba toma el primero y abajo el tercero.
            let parts: Vec<&str> = val.split_whitespace().collect();
            match parts.as_slice() {
                [one] => props.radius = Some(px(one)?),
                [tl, _, br, _] => {
                    props.radius = Some(px(tl)?);
                    props.radius_bottom = Some(px(br)?);
                }
                _ => return Err(format!("`{val}`: radius takes 1 or 4 values")),
            }
        }
        "radius-bottom" => props.radius_bottom = Some(px(val)?),
        "border-top" => {
            for part in val.split_whitespace() {
                let low = part.to_ascii_lowercase();
                if low == "none" {
                    props.border_top_width = Some(0);
                } else if low == "solid" {
                } else if let Ok(n) = px(part) {
                    props.border_top_width = Some(n);
                } else if let Some(c) = parse_color(part) {
                    props.border_top = Some(c);
                } else {
                    return Err(format!("`{part}` is not a width or a colour"));
                }
            }
        }
        "border-top-color" => props.border_top = parse_color(val),
        "border-top-width" => props.border_top_width = Some(px(val)?),
        "shadow" => {
            if lower == "none" || lower == "off" || val == "0" {
                props.shadow_enabled = Some(false);
            } else if let Some(c) = parse_color(val) {
                props.shadow = Some(c);
                props.shadow_enabled = Some(true);
            } else {
                let n = px(val)?;
                props.shadow_blur = Some(n);
                props.shadow_enabled = Some(n > 0);
            }
        }
        "shadow-color" => {
            if lower == "none" {
                props.shadow_enabled = Some(false);
            } else {
                props.shadow = parse_color(val);
            }
        }
        "shadow-blur" => {
            props.shadow_blur = Some(px(val)?);
            if props.shadow_enabled.is_none() {
                props.shadow_enabled = props.shadow_blur.map(|b| b > 0);
            }
        }
        "shadow-offset" | "shadow-y" | "shadow-dy" => {
            props.shadow_offset = Some(px(val)?);
        }
        "padding" => {
            // shortcut: `8 14` (vertical horizontal) keeps the horizontal one,
            // a control has a single padding; split it if a list ever needs both.
            let mut sides = val.split_whitespace();
            let first = sides.next().unwrap_or(val);
            props.padding = Some(px(sides.next().unwrap_or(first))?);
        }
        "text-align" | "align" => {
            props.align = match lower.as_str() {
                "center" | "centre" => Some(HAlign::Center),
                "right" | "end" => Some(HAlign::Right),
                _ => Some(HAlign::Left),
            };
        }
        "accent-color" | "accent" => {
            props.accent = parse_color(val);
        }
        "disabled-background" | "disabled-bg" => {
            props.disabled_bg = parse_color(val);
        }
        "disabled-accent-color" | "disabled-accent" => {
            props.disabled_accent = parse_color(val);
        }
        "disabled-color" | "disabled-fg" => {
            props.disabled_fg = parse_color(val);
        }
        // --- barra de desplazamiento de las listas -------------------------
        // Se aceptan los nombres con guiones (CSS) y sin ellos (opciones
        // inline), porque el mismo parser sirve para `.arkskin` y para
        // `g.Add("ListView", "ScrollThumb=#ff0")`.
        "scrollbar" | "scrollbar-track" | "scroll-track" | "scrollbg" | "scroll-bg" => {
            props.scroll_track = parse_color(val);
        }
        "scrollbar-thumb" | "scroll-thumb" | "scrollthumb" => {
            props.scroll_thumb = parse_color(val);
        }
        "scrollbar-arrow" | "scroll-arrow" | "scrollarrow" => {
            props.scroll_arrow = parse_color(val);
        }
        "scrollbar-arrow-bg" | "scroll-arrow-bg" | "scrollarrowbg" => {
            props.scroll_arrow_bg = parse_color(val);
        }
        "font-family" => {
            props.font_family = Some(val.trim_matches('"').trim_matches('\'').to_string());
        }
        "font-size" => {
            props.font_size = Some(px(val)?);
        }
        "font-weight" => {
            props.font_bold = Some(lower == "bold" || lower == "600" || lower == "700");
        }
        "font-style" => {
            // Italic not supported yet; ignore silently.
        }
        "wrap" | "word-wrap" | "text-wrap" => {
            props.wrap = Some(matches!(lower.as_str(), "true" | "on" | "yes" | "1"));
        }
        "placeholder" => props.placeholder = Some(unquote(val)),
        "prefix" => props.prefix = Some(unquote(val)),
        "suffix" => props.suffix = Some(unquote(val)),
        "hint" => props.hint = Some(unquote(val)),
        "clearable" => {
            props.clearable = Some(matches!(unquote(val).to_ascii_lowercase().as_str(), "true" | "on" | "yes" | "1"));
        }
        "placeholder-color" => props.placeholder_color = parse_color(val),
        "muted-color" => props.muted = parse_color(val),
        // As `:focus-visible`: a click does not draw the ring, Tab does.
        "focus-ring" if lower == "tab" => props.ring_on_tab = Some(true),
        "focus-ring" | "ring" => props.ring = parse_color(val),
        "row-height" => props.row_height = Some(px(val)?),
        "header-height" => props.header_height = Some(px(val)?),
        "header-background" => props.header_bg = parse_color(val),
        "header-color" => props.header_fg = parse_color(val),
        "header-font-family" => props.header_font_family = Some(unquote(val)),
        "header-font-size" => props.header_font_size = Some(px(val)?),
        "header-font-weight" => {
            props.header_bold = Some(lower == "bold" || lower == "600" || lower == "700")
        }
        "selection-background" => props.selection_bg = parse_color(val),
        "selection-color" => props.selection_fg = parse_color(val),
        "selection-bar" => props.selection_bar = parse_color(val),
        "stripe" | "zebra" => {
            props.stripe = Some(matches!(lower.as_str(), "true" | "on" | "yes" | "1"))
        }
        "row-line-color" => props.row_line = parse_color(val),
        "cell-padding" => props.cell_padding = Some(px(val)?),
        "chip-background" => props.chip_bg = parse_color(val),
        "chip-color" => props.chip_fg = parse_color(val),
        "chip-font-family" => props.chip_font_family = Some(unquote(val)),
        "chip-font-size" => props.chip_font_size = Some(px(val)?),
        "chip-palette" => props.chip_palette = parse_chip_palette(val),
        "chip-map" => props.chip_map = parse_chip_map(val),
        "chip-dot-color" => props.chip_dot = parse_color(val),
        "chip-min-width" => props.chip_min_w = Some(px(val)?),
        "track-color" => props.track_color = parse_color(val),
        "thickness" => props.thickness = Some(px(val)?),
        "subtitle" => props.subtitle = Some(unquote(val)),
        "subtitle-size" | "subtitle-font-size" => props.subtitle_size = Some(px(val)?),
        "countdown" => {
            props.countdown = Some(matches!(lower.as_str(), "true" | "on" | "yes" | "1"))
        }
        "group-background" => props.group_bg = parse_color(val),
        "group-color" => props.group_fg = parse_color(val),
        "backdrop" => props.backdrop = parse_color(val),
        "badge-alert-background" => props.badge_alert_bg = parse_color(val),
        "badge-background" => props.badge_bg = parse_color(val),
        "badge-color" => props.badge_fg = parse_color(val),
        "box-background" => props.box_bg = parse_color(val),
        "box-color" => props.box_fg = parse_color(val),
        "strong-font-family" => props.strong_font_family = Some(unquote(val)),
        "title-background" => props.title_bg = parse_color(val),
        "title-color" => props.title_fg = parse_color(val),
        "chip-height" => props.chip_height = Some(px(val)?),
        "chip-radius" => props.chip_radius = Some(px(val)?),
        "dot-color" => props.dot_color = parse_color(val),
        "arrow-color" => props.arrow_color = parse_color(val),
        "background-image" => {
            let v = unquote(val);
            let v = v.strip_prefix("url(").and_then(|s| s.strip_suffix(')')).unwrap_or(&v);
            props.bg_image = Some(unquote(v));
        }
        "background-position" => props.bg_image_pos = Some(lower.clone()),
        "hint-background" => props.hint_bg = parse_color(val),
        "hint-color" => props.hint_fg = parse_color(val),
        "hint-radius" => props.hint_radius = Some(px(val)?),
        "hover-background" => props.hover_bg = parse_color(val),
        "suffix-map" => props.suffix_map = parse_suffix_map(val),
        "code-background" => props.code_bg = parse_color(val),
        "code-color" => props.code_fg = parse_color(val),
        "code-font-family" => props.code_font_family = Some(unquote(val)),
        "tag-radius" => props.tag_radius = Some(px(val)?),
        "tag-map" => props.tag_map = parse_chip_map(val),
        "fit" => props.fit_content = Some(val.trim().eq_ignore_ascii_case("content")),
        "selection-style" => props.tab_selection = Some(val.trim().eq_ignore_ascii_case("tab")),
        "tab-radius" => props.tab_radius = Some(px(val)?),
        "icon-tint" => props.icon_tint = Some(matches!(val.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1" | "on")),
        "text-overflow" => props.ellipsis = Some(lower == "ellipsis"),
        "tooltip-background" => props.tooltip_bg = parse_color(val),
        "tooltip-color" => props.tooltip_fg = parse_color(val),
        "hover-color" => props.hover_fg = parse_color(val),
        "backdrop-filter" => props.glass = Some(glass::parse(&lower)?),
        "pointer-events" => props.inert = Some(lower == "none"),
        "tooltip" => props.tooltip = Some(unquote(val)),
        "magnify" => {
            let v = lower.parse::<f32>().ok().filter(|v| (1.0..=3.0).contains(v));
            props.magnify = Some(v.ok_or_else(|| format!("magnify: expected 1 to 3, got `{val}`"))?);
        }
        "transform" | "transition" | "transition-property" | "transition-duration" | "transition-delay"
        | "transition-timing-function" | "transform-origin" | "opacity" | "overflow" | "box-shadow"
        | "animation" | "animation-name" | "animation-duration" | "animation-delay"
        | "animation-timing-function" | "animation-iteration-count" | "animation-direction"
        | "animation-fill-mode" => effects::apply(props, &key, &lower)?,
        // Prefijos de navegador del CSS copiado: la línea sin prefijo es la que vale.
        k if ["-webkit-", "-moz-", "-ms-", "-o-"].iter().any(|p| k.starts_with(p)) => {}
        _ => return Err(format!("unknown property `{key}`")),
    }
    Ok(())
}

fn unquote(val: &str) -> String {
    val.trim().trim_matches('"').trim_matches('\'').to_string()
}

/// Pixels, with or without `px`; decimals are rounded (`1.5` is 2).
fn px(val: &str) -> Result<i32, String> {
    let number = val.trim().trim_end_matches("px").trim().parse::<f64>();
    match number {
        Ok(n) if n.is_finite() => Ok(n.round() as i32),
        _ => Err(format!("`{val}` is not a number")),
    }
}

fn parse_gradient(val: &str) -> Option<(u32, u32)> {
    let lower = val.to_ascii_lowercase();
    if !(lower.starts_with("linear-gradient(") || lower.starts_with("gradient(")) {
        return None;
    }
    let open = val.find('(')?;
    let inner = val[open + 1..].trim_end_matches(')');
    let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
    let colors: Vec<u32> = parts.iter().filter_map(|p| parse_color(p)).collect();
    match colors.len() {
        0 => None,
        1 => Some((colors[0], colors[0])),
        _ => Some((colors[0], colors[colors.len() - 1])),
    }
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

/// Base palette for a window. Skin rules layer on top of it.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub bg: u32,
    pub bg_end: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_fg: u32,
    pub panel: u32,
    pub panel_hover: u32,
    pub panel_pressed: u32,
    pub input: u32,
    pub border: u32,
    pub border_width: i32,
    pub border_radius: i32,
    pub shadow: u32,
    pub shadow_blur: i32,
    pub shadow_dy: i32,
    pub font_size: i32,
    pub font_family: &'static str,
}

impl Theme {
    pub fn dark() -> Self {
        Theme {
            bg: rgb(0x1E, 0x1E, 0x2E),
            bg_end: rgb(0x16, 0x16, 0x22),
            fg: rgb(0xCD, 0xD6, 0xF4),
            muted: rgb(0xA6, 0xAD, 0xC8),
            accent: rgb(0x89, 0xB4, 0xFA),
            accent_fg: rgb(0x11, 0x11, 0x1B),
            panel: rgb(0x31, 0x32, 0x44),
            panel_hover: rgb(0x45, 0x47, 0x5A),
            panel_pressed: rgb(0x58, 0x5B, 0x70),
            input: rgb(0x18, 0x18, 0x25),
            border: rgb(0x45, 0x47, 0x5A),
            border_width: 1,
            border_radius: 10,
            shadow: argb(0x50, 0x00, 0x00, 0x00),
            shadow_blur: 10,
            shadow_dy: 3,
            font_size: 15,
            font_family: "Segoe UI",
        }
    }

    pub fn light() -> Self {
        Theme {
            bg: rgb(0xEF, 0xF1, 0xF5),
            bg_end: rgb(0xE6, 0xE9, 0xEF),
            fg: rgb(0x4C, 0x4F, 0x69),
            muted: rgb(0x7C, 0x7F, 0x93),
            accent: rgb(0x1E, 0x66, 0xF5),
            accent_fg: rgb(0xFF, 0xFF, 0xFF),
            panel: rgb(0xE6, 0xE9, 0xEF),
            panel_hover: rgb(0xDC, 0xE0, 0xE8),
            panel_pressed: rgb(0xCC, 0xD0, 0xDA),
            input: rgb(0xFF, 0xFF, 0xFF),
            border: rgb(0xC4, 0xC8, 0xD4),
            border_width: 1,
            border_radius: 10,
            shadow: argb(0x33, 0x00, 0x00, 0x00),
            shadow_blur: 10,
            shadow_dy: 3,
            font_size: 15,
            font_family: "Segoe UI",
        }
    }

    pub fn blue() -> Self {
        Theme {
            bg: rgb(0x0B, 0x1B, 0x2B),
            bg_end: rgb(0x08, 0x14, 0x21),
            fg: rgb(0xE3, 0xF2, 0xFD),
            muted: rgb(0x90, 0xCA, 0xF9),
            accent: rgb(0x4F, 0xC3, 0xF7),
            accent_fg: rgb(0x06, 0x18, 0x26),
            panel: rgb(0x14, 0x2F, 0x49),
            panel_hover: rgb(0x1B, 0x3E, 0x5E),
            panel_pressed: rgb(0x25, 0x50, 0x76),
            input: rgb(0x08, 0x16, 0x24),
            border: rgb(0x1C, 0x44, 0x66),
            border_width: 1,
            border_radius: 12,
            shadow: argb(0x66, 0x00, 0x00, 0x00),
            shadow_blur: 12,
            shadow_dy: 4,
            font_size: 15,
            font_family: "Segoe UI",
        }
    }

    pub fn red() -> Self {
        Theme {
            bg: rgb(0x2A, 0x11, 0x14),
            bg_end: rgb(0x1B, 0x0A, 0x0C),
            fg: rgb(0xFF, 0xE4, 0xE6),
            muted: rgb(0xF0, 0xA6, 0xAE),
            accent: rgb(0xFF, 0x6B, 0x6B),
            accent_fg: rgb(0x2A, 0x0B, 0x0D),
            panel: rgb(0x4A, 0x1D, 0x22),
            panel_hover: rgb(0x63, 0x27, 0x2E),
            panel_pressed: rgb(0x7C, 0x31, 0x39),
            input: rgb(0x1D, 0x0C, 0x0F),
            border: rgb(0x6B, 0x2B, 0x32),
            border_width: 1,
            border_radius: 12,
            shadow: argb(0x66, 0x00, 0x00, 0x00),
            shadow_blur: 12,
            shadow_dy: 4,
            font_size: 15,
            font_family: "Segoe UI",
        }
    }

    pub fn green() -> Self {
        Theme {
            bg: rgb(0x0E, 0x1F, 0x16),
            bg_end: rgb(0x08, 0x15, 0x0E),
            fg: rgb(0xDD, 0xFF, 0xE9),
            muted: rgb(0x9C, 0xD6, 0xB2),
            accent: rgb(0x6E, 0xE7, 0xA8),
            accent_fg: rgb(0x08, 0x1A, 0x11),
            panel: rgb(0x1B, 0x3A, 0x28),
            panel_hover: rgb(0x24, 0x4D, 0x36),
            panel_pressed: rgb(0x30, 0x62, 0x45),
            input: rgb(0x0A, 0x18, 0x10),
            border: rgb(0x27, 0x55, 0x3A),
            border_width: 1,
            border_radius: 12,
            shadow: argb(0x66, 0x00, 0x00, 0x00),
            shadow_blur: 12,
            shadow_dy: 4,
            font_size: 15,
            font_family: "Segoe UI",
        }
    }

    pub fn nord() -> Self {
        Theme {
            bg: rgb(0x2E, 0x34, 0x40),
            bg_end: rgb(0x27, 0x2C, 0x36),
            fg: rgb(0xEC, 0xEF, 0xF4),
            muted: rgb(0xA8, 0xB1, 0xC2),
            accent: rgb(0x88, 0xC0, 0xD0),
            accent_fg: rgb(0x2E, 0x34, 0x40),
            panel: rgb(0x3B, 0x42, 0x52),
            panel_hover: rgb(0x46, 0x4F, 0x62),
            panel_pressed: rgb(0x52, 0x5C, 0x70),
            input: rgb(0x24, 0x29, 0x33),
            border: rgb(0x4C, 0x56, 0x6A),
            border_width: 1,
            border_radius: 10,
            shadow: argb(0x55, 0x00, 0x00, 0x00),
            shadow_blur: 11,
            shadow_dy: 3,
            font_size: 15,
            font_family: "Segoe UI",
        }
    }

    pub fn sunset() -> Self {
        Theme {
            bg: rgb(0x24, 0x1B, 0x33),
            bg_end: rgb(0x18, 0x12, 0x24),
            fg: rgb(0xFF, 0xE8, 0xD6),
            muted: rgb(0xD9, 0xAE, 0xB8),
            accent: rgb(0xFF, 0x9E, 0x64),
            accent_fg: rgb(0x2B, 0x14, 0x0C),
            panel: rgb(0x3D, 0x2A, 0x4F),
            panel_hover: rgb(0x50, 0x37, 0x66),
            panel_pressed: rgb(0x63, 0x45, 0x7D),
            input: rgb(0x1C, 0x13, 0x28),
            border: rgb(0x58, 0x3D, 0x70),
            border_width: 1,
            border_radius: 12,
            shadow: argb(0x66, 0x00, 0x00, 0x00),
            shadow_blur: 12,
            shadow_dy: 4,
            font_size: 15,
            font_family: "Segoe UI",
        }
    }
}

pub fn theme_by_name(name: &str) -> Option<Theme> {
    match name.to_ascii_lowercase().as_str() {
        "dark" => Some(Theme::dark()),
        "light" => Some(Theme::light()),
        "blue" => Some(Theme::blue()),
        "red" => Some(Theme::red()),
        "green" => Some(Theme::green()),
        "nord" => Some(Theme::nord()),
        "sunset" => Some(Theme::sunset()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Skin rules
// ---------------------------------------------------------------------------

/// One parsed skin rule: selector + properties.
#[derive(Clone, Debug, Default)]
pub struct SkinRule {
    pub selector: String,
    pub type_name: Option<String>,
    pub id: Option<String>,
    pub class: Option<String>,
    pub state: Option<String>,
    /// `::before` = 1, `::after` = 2; 0 = el control.
    pub pseudo: u8,
    pub props: StyleProps,
    pub order: usize,
}

impl SkinRule {
    fn specificity(&self) -> i32 {
        (self.id.is_some() as i32) * 100
            // `.tab.activa` cuenta dos clases, como en CSS.
            + self.class.as_deref().map_or(0, |c| c.split('.').count() as i32) * 10
            + (self.state.is_some() as i32) * 10
            + (self.type_name.is_some() as i32)
    }

    fn matches(&self, ctl: &Control) -> bool {
        self.pseudo == 0 && self.fits(ctl)
    }

    /// Igual que `matches`, también para `::before` / `::after` del control.
    fn fits(&self, ctl: &Control) -> bool {
        if let Some(t) = &self.type_name {
            if ctl.kind.name() != t {
                return false;
            }
        }
        if let Some(id) = &self.id {
            if ctl.id != *id && ctl.name.as_deref() != Some(id.as_str()) {
                return false;
            }
        }
        if let Some(required) = &self.class {
            // `.tab.activa`: el control tiene que llevar todas las clases.
            match &ctl.class {
                Some(c) if required.split('.').all(|r| c.split_whitespace().any(|token| token == r)) => {}
                _ => return false,
            }
        }
        true
    }

    fn state_matches(&self, ctl: &Control) -> bool {
        match &self.state {
            None => true,
            Some(s) => ctl.has_state(s),
        }
    }
}

fn parse_selector(sel: &str, order: usize) -> SkinRule {
    let mut rule = SkinRule {
        selector: sel.trim().to_string(),
        order,
        ..SkinRule::default()
    };
    let mut rest = sel.trim();
    for (name, pseudo) in [("before", 1), ("after", 2)] {
        if let Some(base) = rest.strip_suffix(name).and_then(|s| s.strip_suffix(':')) {
            rest = base.trim_end_matches(':');
            rule.pseudo = pseudo;
        }
    }
    // State pseudo class (only one is tracked per rule).
    if let Some(idx) = rest.find(':') {
        rule.state = Some(rest[idx + 1..].trim().to_ascii_lowercase());
        rest = &rest[..idx];
    }
    if let Some(idx) = rest.find('#') {
        let after = &rest[idx + 1..];
        let end = after
            .find(|c: char| c == '.' || c == ':' || c == '[')
            .unwrap_or(after.len());
        rule.id = Some(after[..end].trim().to_string());
        rest = &rest[..idx];
    }
    if let Some(idx) = rest.find('.') {
        let after = &rest[idx + 1..];
        let end = after
            .find(|c: char| c == '#' || c == ':')
            .unwrap_or(after.len());
        rule.class = Some(after[..end].trim().to_string());
        rest = &rest[..idx];
    }
    let t = rest.trim().to_ascii_lowercase();
    if !t.is_empty() {
        rule.type_name = Some(t);
    }
    rule
}

/// A collection of rules, in file order.
#[derive(Clone, Debug, Default)]
pub struct Skin {
    pub rules: Vec<SkinRule>,
    /// `@keyframes`: por nombre (en minúsculas), los pasos de 0 a 1 en orden.
    pub keyframes: HashMap<String, Vec<(f32, StyleProps)>>,
}

impl Skin {
    pub fn new() -> Self {
        Self::default()
    }

    /// `background-image` relativa → contra la carpeta del `.arkskin`.
    pub fn resolve_paths(mut self, skin_file: &str) -> Self {
        let dir = std::path::Path::new(skin_file).parent().unwrap_or(std::path::Path::new(""));
        for rule in &mut self.rules {
            if let Some(p) = rule.props.bg_image.as_mut() {
                if std::path::Path::new(p.as_str()).is_relative() {
                    *p = dir.join(p.as_str()).to_string_lossy().into_owned();
                }
            }
        }
        self
    }

    /// Parse `.arkskin` text (CSS blocks and/or `[selector]` blocks).
    pub fn parse(text: &str) -> Self {
        Self::parse_with_warnings(text).0
    }

    /// Like `parse`, plus one warning per unknown property
    /// (`button.primary: unknown property `colr``). Unknown ones are ignored.
    pub fn parse_with_warnings(text: &str) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let text = strip_comments(text);
        let mut rules = Vec::new();
        let mut keyframes = HashMap::new();
        let mut order = 0usize;
        let bytes = text.as_bytes();
        let mut i = 0usize;
        let len = bytes.len();

        while i < len {
            while i < len && (bytes[i] as char).is_whitespace() {
                i += 1;
            }
            if i >= len {
                break;
            }
            if bytes[i] == b'[' {
                // Legacy `[selector]` block: declarations run to the next
                // `[...]` selector or to EOF.
                let start = i + 1;
                let Some(close) = text[start..].find(']').map(|p| start + p) else {
                    break;
                };
                let selector = &text[start..close];
                i = close + 1;
                let next = find_next_legacy_selector(&text[i..]);
                let end = i + next;
                let body = &text[i..end];
                order += 1;
                let mut rule = parse_selector(selector, order);
                parse_declarations(body, selector, &mut rule.props, &mut warnings);
                rules.push(rule);
                i = end;
            } else {
                // CSS `selector { ... }`.
                let Some(open) = text[i..].find('{').map(|p| i + p) else {
                    break;
                };
                let selector = &text[i..open];
                if selector.starts_with('@') {
                    let mut depth = 0i32;
                    let end = text[open..].find(|c: char| {
                        depth += (c == '{') as i32 - (c == '}') as i32;
                        depth == 0
                    });
                    let Some(close) = end.map(|p| open + p) else { break };
                    let rule = selector.trim().to_ascii_lowercase();
                    if let Some(name) = rule.strip_prefix("@keyframes ") {
                        let frames = effects::parse_keyframes(&text[open + 1..close], name, &mut warnings);
                        keyframes.insert(name.trim().to_string(), frames);
                    } else if !rule.starts_with("@-") {
                        warnings.push(format!("{rule}: not supported"));
                    }
                    i = close + 1;
                    continue;
                }
                let Some(close) = text[open..].find('}').map(|p| open + p) else {
                    break;
                };
                let body = &text[open + 1..close];
                // `.a:hover, .b:hover { }`: una regla por selector.
                for (n, one) in selector.split(',').filter(|s| !s.trim().is_empty()).enumerate() {
                    order += 1;
                    let mut rule = parse_selector(one, order);
                    let mut found = Vec::new();
                    let rest = match rule.pseudo {
                        0 => body.to_string(),
                        _ => effects::take_box(body, &mut rule.props, one, &mut found),
                    };
                    parse_declarations(&rest, one, &mut rule.props, &mut found);
                    if n == 0 {
                        warnings.append(&mut found);
                    }
                    rules.push(rule);
                }
                i = close + 1;
            }
        }
        (Skin { rules, keyframes }, warnings)
    }

    fn find_rule(&self, selector: &str) -> Option<&SkinRule> {
        self.rules
            .iter()
            .find(|r| r.selector == selector || r.selector.replace(' ', "") == selector)
    }

    /// Built-in theme as a skin (rarely needed; `Theme` already covers it).
    pub fn theme(name: &str) -> Option<Self> {
        let theme = theme_by_name(name)?;
        let mut skin = Skin::new();
        let mut base = SkinRule {
            selector: "window".into(),
            type_name: Some("window".into()),
            order: 1,
            ..SkinRule::default()
        };
        base.props.bg = Some(theme.bg);
        base.props.bg_end = Some(theme.bg_end);
        skin.rules.push(base);
        let mut button = SkinRule {
            selector: "button".into(),
            type_name: Some("button".into()),
            order: 2,
            ..SkinRule::default()
        };
        button.props.bg = Some(theme.panel);
        button.props.fg = Some(theme.fg);
        button.props.border = Some(theme.border);
        button.props.radius = Some(theme.border_radius);
        skin.rules.push(button);
        Some(skin)
    }
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(c2) = chars.next() {
                if c2 == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
        } else if c == '/' && chars.peek() == Some(&'/') {
            while let Some(c2) = chars.next() {
                if c2 == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else if c == ';' && out.trim_end().ends_with('\n') || (c == ';' && out.trim().is_empty())
        {
            // ';' at the very start of a line is a comment, not a terminator.
            while let Some(c2) = chars.next() {
                if c2 == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn find_next_legacy_selector(text: &str) -> usize {
    // Find the start of a line whose first non-space char is '['.
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            let indent = line.len() - trimmed.len();
            return offset + indent;
        }
        offset += line.len();
    }
    text.len()
}

fn parse_declarations(
    body: &str,
    selector: &str,
    props: &mut StyleProps,
    warnings: &mut Vec<String>,
) {
    // Split on ';' and newlines; ignore empty fragments.
    for part in body.split([';', '\n']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((key, val)) = part.split_once(':').or_else(|| part.split_once('=')) {
            if let Err(problem) = apply_declaration(props, key, val) {
                let problem = match problem.starts_with("unknown") {
                    true => problem,
                    false => format!("{}: {problem}", key.trim()),
                };
                warnings.push(format!("{}: {problem}", selector.trim()));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Controls
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    Window,
    Label,
    Button,
    Edit,
    CheckBox,
    /// Interruptor on/off con pista y pomo, skinable como `toggle`.
    Toggle,
    RadioButton,
    ListBox,
    ListView,
    Picture,
    Progress,
    /// AutoRustKey: anillo de progreso circular con texto y subtitulo en el
    /// centro (`track-color`, `accent`, `thickness`, `subtitle`).
    ProgressRing,
    /// AutoRustKey: muestra HTML dibujado por ARK, sin navegador (`html.rs`).
    HtmlView,
    /// Barra entre dos hermanos de un `stack` de `.arkui`: se arrastra.
    Splitter,
    Slider,
    Tab,
    /// AHK v2 `DropDownList`: una linea con la opcion elegida y una lista que se
    /// despliega al pulsarla. No editable.
    DropDownList,
    /// AHK v2 `ComboBox`: como `DropDownList` pero el texto se puede escribir.
    ComboBox,
    /// AHK v2 `GroupBox`: solo dibujo (marco + título), sin interacción.
    GroupBox,
    /// AHK v2 `StatusBar`: franja de texto abajo, con varias secciones.
    StatusBar,
    /// AHK v2 `DateTime`: un campo con fecha/hora y un desplegable de
    /// calendario (`DTS_SHOWNONE`, formato configurable).
    DateTime,
    /// AHK v2 `MonthCal`: calendario siempre visible.
    MonthCal,
    /// AHK v2 `TreeView`: árbol con jerarquía, expandir/colapsar y selección.
    TreeView,
    /// AHK v2 `Link` (`SysLink`): only in a native `Gui()`.
    Link,
    /// AHK v2 `Custom`: a control of any class. Only in a native `Gui()`.
    Custom,
    /// AHK v2 `ActiveX`: an object of COM. Only in a native `Gui()`.
    ActiveX,
    /// AHK v2 `Hotkey` (`msctls_hotkey32`): only in a native `Gui()`.
    Hotkey,
    /// AutoRustKey: narrow icon rail that expands on hover.
    Sidebar,
    /// AHK v2 `UpDown`: two arrows that step the number of the control
    /// before it (its *buddy*, usually an `Edit`).
    UpDown,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SidebarItem {
    pub text: String,
    pub icon: String,
    pub badge: String,
    pub link: String,
    pub handler: String,
    pub on_change: String,
    pub height: i32,
    pub section: bool,
    pub divider: bool,
}

impl ControlKind {
    pub fn name(self) -> &'static str {
        match self {
            ControlKind::Window => "window",
            ControlKind::Label => "text",
            ControlKind::Button => "button",
            ControlKind::Edit => "edit",
            ControlKind::CheckBox => "checkbox",
            ControlKind::Toggle => "toggle",
            ControlKind::RadioButton => "radio",
            ControlKind::ListBox => "listbox",
            ControlKind::ListView => "listview",
            ControlKind::Picture => "picture",
            ControlKind::Progress => "progress",
            ControlKind::ProgressRing => "progressring",
            ControlKind::HtmlView => "htmlview",
            ControlKind::Slider => "slider",
            ControlKind::UpDown => "updown",
            ControlKind::Splitter => "splitter",
            ControlKind::Tab => "tab",
            ControlKind::Link => "link",
            ControlKind::Custom => "custom",
            ControlKind::ActiveX => "activex",
            ControlKind::Hotkey => "hotkey",
            ControlKind::DropDownList => "dropdownlist",
            ControlKind::ComboBox => "combobox",
            ControlKind::GroupBox => "groupbox",
            ControlKind::StatusBar => "statusbar",
            ControlKind::DateTime => "datetime",
            ControlKind::MonthCal => "monthcal",
            ControlKind::TreeView => "treeview",
            ControlKind::Sidebar => "sidebar",
        }
    }

    /// `DropDownList` / `ComboBox`: comparten el desplegable y la API de lista.
    pub fn is_combo(self) -> bool {
        matches!(self, ControlKind::DropDownList | ControlKind::ComboBox)
    }

    /// Controles cuyo texto se escribe con el teclado (mismo motor de edicion).
    pub fn is_editable_text(self) -> bool {
        matches!(self, ControlKind::Edit | ControlKind::ComboBox)
    }

    pub fn default_size(self) -> (i32, i32) {
        match self {
            ControlKind::Window => (560, 420),
            ControlKind::Label => (240, 24),
            ControlKind::Button => (140, 38),
            ControlKind::Edit => (220, 34),
            ControlKind::CheckBox => (220, 26),
            ControlKind::Toggle => (220, 32),
            ControlKind::RadioButton => (220, 26),
            ControlKind::ListBox => (220, 140),
            ControlKind::ListView => (360, 180),
            ControlKind::Picture => (180, 120),
            ControlKind::Progress => (220, 12),
            ControlKind::ProgressRing => (200, 200),
            ControlKind::HtmlView => (420, 320),
            ControlKind::Slider => (220, 28),
            ControlKind::UpDown => (18, 28),
            ControlKind::Splitter => (10, 200),
            ControlKind::Tab => (320, 200),
            ControlKind::Link | ControlKind::Hotkey => (120, 21),
            ControlKind::Custom => (240, 73),
            ControlKind::ActiveX => (0, 0),
            ControlKind::DropDownList => (200, 34),
            ControlKind::ComboBox => (220, 34),
            ControlKind::GroupBox => (300, 140),
            ControlKind::StatusBar => (400, 26),
            ControlKind::DateTime => (200, 32),
            ControlKind::MonthCal => (240, 200),
            ControlKind::TreeView => (260, 200),
            ControlKind::Sidebar => (64, 320),
        }
    }

    fn interactive(self) -> bool {
        matches!(
            self,
            ControlKind::Button
                | ControlKind::Edit
                | ControlKind::CheckBox
                | ControlKind::Toggle
                | ControlKind::RadioButton
                | ControlKind::Picture
                | ControlKind::HtmlView
                | ControlKind::ListBox
                | ControlKind::ListView
                | ControlKind::Slider
                | ControlKind::Splitter
                | ControlKind::Tab
                | ControlKind::DropDownList
                | ControlKind::ComboBox
                | ControlKind::DateTime
                | ControlKind::MonthCal
                | ControlKind::TreeView
                | ControlKind::Sidebar
        )
    }
}

/// Row height shared by `ListBox` and `ListView` painting / hit-testing.
pub const LIST_ROW_H: i32 = 26;
/// Paso del desplazamiento de un `HtmlView`: usa la misma barra que las
/// listas, con "filas" de este alto.
pub const HTML_ROW_H: i32 = 20;
/// Height of the `ListView` column header.
pub const LV_HEADER_H: i32 = 28;
/// Default height of the draggable strip of a `-Caption` window.
///
/// It is a *default*, not a law: `DragStrip=N` overrides it and `DragStrip=0`
/// removes the strip entirely. Controls placed under the strip always win the
/// click (see `GuiWindow::hit_blocking`).
pub const DRAG_STRIP_DEFAULT: i32 = 40;
/// Default width of the list scrollbar. The old 4 px bar was decorative: too
/// thin to grab, and nothing listened for the drag.
pub const SCROLL_W_DEFAULT: i32 = 12;
/// Gap between the scrollbar and the right edge of the control.
pub const SCROLL_INSET: i32 = 2;
/// Padding of the unfolded `DropDownList` / `ComboBox` list.
pub const DROPDOWN_PAD: i32 = 4;
/// Height of each arrow button (the little triangles at the top and bottom of
/// the list scrollbar). They step **one row** per click, which is what the user
/// reaches for when the wheel is not precise enough.
///
/// In a very short bar the arrows shrink (and never eat the thumb's minimum),
/// so `ScrollW` keeps working at any height.
pub const SCROLL_ARROW_H: i32 = 14;

/// Shared geometry for every vertical scrollbar ARK paints: list controls and
/// unfolded dropdowns. `x`/`y`/`w`/`h` describe the content box; the bar itself
/// is glued to its right edge. Painter and hit-test both use this function, so
/// the triangles and the thumb a user sees are exactly the ones that receive
/// clicks.
fn scroll_geom_in(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    bar_w: i32,
    total: usize,
    visible: usize,
    scroll: usize,
) -> Option<ScrollGeom> {
    if bar_w <= 0 || total <= visible || visible == 0 {
        return None;
    }
    let full_h = h.max(0) as f32;
    if full_h <= 0.0 {
        return None;
    }
    // Los triangulitos se comen su alto arriba y abajo. En una barra corta se
    // encogen para no dejar el thumb sin su mínimo de 16 px.
    let want = SCROLL_ARROW_H as f32;
    let arrow_h = if full_h >= want * 2.0 + 16.0 + 8.0 {
        want
    } else {
        ((full_h - 16.0 - 8.0).max(0.0) / 2.0).min(want)
    };
    let track_h = (full_h - arrow_h * 2.0).max(0.0);
    if track_h <= 0.0 {
        return None;
    }
    let max_scroll = total - visible;
    let thumb_h = (track_h * visible as f32 / total as f32)
        .max(16.0)
        .min(track_h);
    let travel = (track_h - thumb_h).max(0.0);
    let t = (scroll.min(max_scroll) as f32 / max_scroll as f32).clamp(0.0, 1.0);
    Some(ScrollGeom {
        x: (x + w - bar_w - SCROLL_INSET) as f32,
        y: y as f32,
        w: bar_w as f32,
        h: full_h,
        thumb_y: y as f32 + arrow_h + travel * t,
        thumb_h,
        arrow_h,
        max_scroll,
    })
}

// ---------------------------------------------------------------------------
// Multi-line Edit: ONE layout + ONE scroll geometry for painter and input
// ---------------------------------------------------------------------------

/// Everything needed to paint or hit-test a multi-line Edit.
///
/// Built by [`build_edit_view`] from the **visual** line layout (wrapped lines
/// included), never from `text.lines()`. Before this existed every caller
/// recomputed `total`/`visible`/`vscroll` with a slightly different formula:
/// the painter counted wrapped lines, the mouse handler counted `\n`, and the
/// wheel used the control height instead of the text viewport. That is why
/// the scrollbar flickered (its hover state oscillated between two different
/// rectangles), the thumb landed in the wrong place and, worst of all, the
/// caret walked off the bottom of the box while typing: `vscroll` was never
/// advanced because the "does it overflow?" test used logical lines.
#[derive(Clone)]
struct EditView {
    layout: edit::EditLayout,
    /// Effective text width: the scrollbar's column is reserved when the bar
    /// is visible, so a long line never hides underneath the thumb.
    inner_w: f32,
    pad: f32,
    line_h: f32,
    top_y: f32,
    text_h: f32,
    total: usize,
    visible: usize,
    vscroll: usize,
    geom: Option<ScrollGeom>,
    /// `(x, y, w, h, bar_w)` of the scrollbar when there is one. Kept so a
    /// cached view can be repositioned for a new `vscroll` without measuring
    /// a single glyph again.
    bar: Option<(i32, i32, i32, i32, i32)>,
}

impl EditView {
    /// Cheap re-scroll of a cached view (no GDI+ measurement).
    fn with_vscroll(&self, vscroll: usize) -> EditView {
        let mut v = self.clone();
        v.vscroll = self.layout.clamp_scroll(vscroll, self.visible);
        if let Some((x, y, w, h, bw)) = self.bar {
            v.geom = scroll_geom_in(x, y, w, h, bw, self.total, self.visible, v.vscroll);
        }
        v
    }

    /// Y of visual line `li`, already offset by the vertical scroll.
    fn line_y(&self, li: usize) -> f32 {
        self.top_y + li.saturating_sub(self.vscroll) as f32 * self.line_h
    }

    fn visible_range(&self) -> std::ops::Range<usize> {
        self.vscroll..(self.vscroll + self.visible).min(self.total)
    }

    fn caret_line(&self, caret: usize) -> usize {
        self.layout.line_for_caret_visual(caret)
    }

    /// Scroll offset that keeps the caret inside the viewport.
    fn caret_scroll(&self, caret: usize) -> usize {
        self.layout
            .scroll_for_caret(caret, self.vscroll, self.visible)
    }

    /// Visual line under a window Y coordinate, accounting for the scroll.
    fn line_at_y(&self, y: f32) -> usize {
        self.layout.line_at_y(y - self.top_y, self.vscroll)
    }
}

/// Build the view using the same measurement callback as the painter.
///
/// Two passes: the first uses the full text width to decide whether the
/// content overflows; if it does, the second rebuilds the layout with the
/// scrollbar column reserved. Narrowing the width can only *add* wrapped
/// lines, so one extra pass always converges (the bar never disappears
/// because it was drawn).
/// Tamaño de letra de los adornos chicos de un Edit (sufijo y tecla-hint).
fn small_font_size(st: &Resolved) -> i32 {
    (st.font_size - 3).clamp(9, 12)
}

/// Ancho que ocupan los adornos de un Edit: `(izquierda, derecha)`.
/// `measure` mide con la fuente del campo; los adornos chicos se escalan.
fn edit_adornments<F>(ctl: &Control, st: &Resolved, measure: &F) -> (f32, f32)
where
    F: Fn(&str) -> f32,
{
    let gap = 8.0;
    let scale = small_font_size(st) as f32 / st.font_size.max(1) as f32;
    let lead = if !ctl.path.is_empty() && !ctl.icon_right {
        edit_icon_side(st) + gap
    } else if let Some(p) = st.ext.prefix.as_deref().filter(|p| !p.is_empty()) {
        measure(p) + gap
    } else {
        0.0
    };
    let mut trail = 0.0;
    if !ctl.path.is_empty() && ctl.icon_right {
        trail += edit_icon_side(st) + gap;
    }
    if let Some(t) = st.ext.suffix.as_deref().filter(|t| !t.is_empty()) {
        trail += measure(t) * scale + gap;
    }
    if edit_shows_clear(ctl, st) {
        trail += edit_icon_side(st) + gap;
    } else if let Some(t) = st.ext.hint.as_deref().filter(|t| !t.is_empty()) {
        trail += measure(t) * scale + 12.0 + gap;
    }
    (lead, trail)
}

/// `clearable`: la × se ve sólo con texto y en un Edit de una línea editable;
/// mientras está, ocupa el lugar de la tecla-hint.
fn edit_shows_clear(ctl: &Control, st: &Resolved) -> bool {
    st.ext.clearable == Some(true)
        && ctl.kind == ControlKind::Edit
        && !ctl.text.is_empty()
        && !ctl.multiline()
        && ctl.accepts_input()
        && !ctl.read_only
}

/// Caja de la × (`x, y, lado`): pegada al borde derecho, después del ícono
/// derecho si lo hay. La comparten el pintor y el clic.
fn edit_clear_box(ctl: &Control, st: &Resolved) -> Option<(f32, f32, f32)> {
    if !edit_shows_clear(ctl, st) {
        return None;
    }
    let side = edit_icon_side(st);
    let mut right = ctl.x as f32 + ctl.w as f32 - st.padding as f32;
    if !ctl.path.is_empty() && ctl.icon_right {
        right -= side + 8.0;
    }
    Some((right - side, ctl.y as f32 + (ctl.h as f32 - side) / 2.0, side))
}

fn edit_icon_side(st: &Resolved) -> f32 {
    (st.font_size as f32 + 2.0).clamp(12.0, 20.0)
}

fn build_edit_view<F>(ctl: &Control, st: &Resolved, measure: &F) -> EditView
where
    F: Fn(&str) -> f32,
{
    let base_pad = st.padding as f32;
    // Ícono/prefijo a la izquierda y sufijo/tecla a la derecha le quitan
    // sitio al texto. Lo mismo calcula el pintor (`edit_adornments`).
    let (lead, trail) = edit_adornments(ctl, st, measure);
    let pad = base_pad + lead;
    let line_h = (st.font_size as f32 * 1.35).max(14.0);
    let multiline = ctl.multiline();
    let wrap = multiline && ctl.wrap;
    let top_y = ctl.y as f32 + if multiline { base_pad * 0.5 } else { 0.0 };
    let text_h = if multiline {
        (ctl.h as f32 - base_pad).max(1.0)
    } else {
        ctl.h as f32
    };
    let full_w = (ctl.w as f32 - base_pad * 2.0 - lead - trail).max(1.0);

    let mut inner_w = full_w;
    let mut shown = ctl.shown_text();
    // Un Edit de una línea dibuja todo a la misma altura: con saltos adentro se
    // encimaban los renglones. Un espacio por salto conserva las posiciones.
    if !multiline && shown.contains(['\r', '\n']) {
        shown = shown.replace(['\r', '\n'], " ").into();
    }
    let mut layout = edit::build_layout(&shown, inner_w, wrap, line_h, measure);
    let mut visible = layout.visible_lines(text_h);
    let mut geom = None;
    let mut bar = None;

    if multiline && layout.lines.len() > visible {
        let bar_w = ctl.scroll_w.max(1);
        inner_w = (full_w - bar_w as f32 - SCROLL_INSET as f32).max(1.0);
        layout = edit::build_layout(&shown, inner_w, wrap, line_h, measure);
        visible = layout.visible_lines(text_h);
        let total = layout.lines.len();
        bar = Some((ctl.x, ctl.y, ctl.w, ctl.h, bar_w));
        geom = scroll_geom_in(
            ctl.x,
            ctl.y,
            ctl.w,
            ctl.h,
            bar_w,
            total,
            visible,
            layout.clamp_scroll(ctl.vscroll, visible),
        );
    }

    let total = layout.lines.len();
    let vscroll = if multiline {
        layout.clamp_scroll(ctl.vscroll, visible)
    } else {
        0
    };
    EditView {
        layout,
        inner_w,
        pad,
        line_h,
        top_y,
        text_h,
        total,
        visible,
        vscroll,
        geom,
        bar,
    }
}

/// Cache key: everything `build_edit_view` reads. A wrapped layout measures
/// every character prefix through GDI+, so rebuilding it on every
/// `WM_MOUSEMOVE` is what made the scrollbar strobe at mouse-move frequency.
#[derive(Clone, PartialEq)]
struct EditViewKey {
    text: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font_family: String,
    font_size: i32,
    font_bold: bool,
    padding: i32,
    wrap: bool,
    rows: i32,
    scroll_w: i32,
    hovered: bool,
    focused: bool,
}

/// Tamaño del calendario que despliega un `DateTime` (y mínimo de un
/// `MonthCal` para que la rejilla no se aplaste).
pub const CAL_W: i32 = 240;
pub const CAL_H: i32 = 210;

// ---------------------------------------------------------------------------
// AutoRustKey extension: anchors (auto-resize on window resize)
// ---------------------------------------------------------------------------
//
// A control remembers the box it was authored with (`base`) plus the client
// size at that moment (`base_cw`/`base_ch`). On `WM_SIZE` the new box is
// derived from that base and the growth of the client area, so repeated
// resizes never accumulate rounding drift.

/// Glued to the left edge: `x` stays, `w` only grows with a `right` anchor.
pub const ANCHOR_LEFT: u8 = 1;
/// Glued to the top edge.
pub const ANCHOR_TOP: u8 = 2;
/// Glued to the right edge: `x` follows the growth, or `w` grows if `left` too.
pub const ANCHOR_RIGHT: u8 = 4;
/// Glued to the bottom edge.
pub const ANCHOR_BOTTOM: u8 = 8;
/// Default for every control: top-left corner, so nothing moves or stretches
/// unless the script asks for it (buttons, checkboxes, labels…).
pub const ANCHOR_DEFAULT: u8 = ANCHOR_LEFT | ANCHOR_TOP;

/// Parse an anchor description into a bitmask.
///
/// Accepted: `"ltrb"`, `"lr"`, `"left,top,right,bottom"`, `"left right"`,
/// `"all"`, `"none"` (or `""`), case-insensitive, separators `, | + ;` and
/// spaces. Returns `None` for an unknown word so the caller can report it.
pub fn parse_anchors(text: &str) -> Option<u8> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Some(0);
    }
    let mut bits = 0u8;
    for token in
        lower.split(|c: char| c == ',' || c == '|' || c == '+' || c == ';' || c.is_whitespace())
    {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        match token {
            "all" | "todo" | "todos" | "*" => {
                bits |= ANCHOR_LEFT | ANCHOR_TOP | ANCHOR_RIGHT | ANCHOR_BOTTOM
            }
            "none" | "nada" | "-" | "0" => {}
            "left" => bits |= ANCHOR_LEFT,
            "right" => bits |= ANCHOR_RIGHT,
            "top" => bits |= ANCHOR_TOP,
            "bottom" => bits |= ANCHOR_BOTTOM,
            other => {
                // `ltrb`, `lr`, `tb`…: every char must be a known edge letter.
                let mut ok = true;
                for ch in other.chars() {
                    match ch {
                        'l' => bits |= ANCHOR_LEFT,
                        'r' => bits |= ANCHOR_RIGHT,
                        't' => bits |= ANCHOR_TOP,
                        'b' => bits |= ANCHOR_BOTTOM,
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    return None;
                }
            }
        }
    }
    Some(bits)
}

/// Canonical text form of an anchor mask (`"ltrb"`, `"none"`).
pub fn anchors_str(bits: u8) -> String {
    if bits & (ANCHOR_LEFT | ANCHOR_TOP | ANCHOR_RIGHT | ANCHOR_BOTTOM) == 0 {
        return "none".to_string();
    }
    let mut out = String::new();
    if bits & ANCHOR_LEFT != 0 {
        out.push('l');
    }
    if bits & ANCHOR_TOP != 0 {
        out.push('t');
    }
    if bits & ANCHOR_RIGHT != 0 {
        out.push('r');
    }
    if bits & ANCHOR_BOTTOM != 0 {
        out.push('b');
    }
    out
}

/// Horizontal alignment of a `ListView` column (header and cells).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColumnAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl ColumnAlign {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "left" | "start" => Some(Self::Left),
            "center" | "centre" => Some(Self::Center),
            "right" | "end" => Some(Self::Right),
            _ => None,
        }
    }

    /// Column alignment with the control's global `text-align` as fallback.
    /// `Left` is the default and has no explicit marker, so an explicit
    /// `ModifyCol(..., "Left")` also follows the control default; `Center` and
    /// `Right` always win.
    fn halign_or(self, fallback: HAlign) -> HAlign {
        match self {
            Self::Left => fallback,
            Self::Center => HAlign::Center,
            Self::Right => HAlign::Right,
        }
    }
}

/// Cómo se dibuja el contenido de una columna de `ListView`
/// (`ModifyCol(n, "Chip")`). Los colores salen de la skin (`chip-*`,
/// `badge-*`, `box-*`, `strong-font-family`, `muted-color`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnStyle {
    #[default]
    Plain,
    /// Texto con `strong-font-family`.
    Strong,
    /// Texto en `muted-color`.
    Muted,
    /// Píldora suave alrededor del texto.
    Chip,
    /// Píldora llena (etiqueta tipo "NUEVA").
    Badge,
    /// Cada palabra en su cajita.
    Boxes,
    /// Tramos separados por `|`: el que está en `tag-map` va como etiqueta,
    /// el que lleva una ruta (`\\`) como código y el resto como texto.
    Tags,
}

/// Opciones de columna de ARK que se suman al estilo (`ModifyCol`):
/// `Sep` (línea a la izquierda), `Dot` (punto antes del texto de la píldora),
/// `Round6` (radio de la píldora), `HB#EDEFF6` / `HC#4A5270` (fondo y texto
/// de la cabecera de esa columna).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColumnExtra {
    pub sep: bool,
    pub dot: bool,
    pub radius: Option<i32>,
    pub head_bg: Option<u32>,
    pub head_fg: Option<u32>,
}

impl ColumnExtra {
    /// Lee un token; `false` si no es de los suyos.
    fn apply(&mut self, token: &str) -> bool {
        let lower = token.to_ascii_lowercase();
        if lower == "sep" {
            self.sep = true;
        } else if lower == "dot" {
            self.dot = true;
        } else if let Some(n) = lower.strip_prefix("round").and_then(|n| n.parse::<i32>().ok()) {
            self.radius = Some(n.max(0));
        } else if let Some(c) = lower.strip_prefix("hb").and_then(parse_color) {
            self.head_bg = Some(c);
        } else if let Some(c) = lower.strip_prefix("hc").and_then(parse_color) {
            self.head_fg = Some(c);
        } else {
            return false;
        }
        true
    }

    /// Si `token` es una opción de columna de ARK (para validar `ModifyCol`).
    pub fn is_token(token: &str) -> bool {
        Self::default().apply(token)
    }

    /// Las opciones de columna de ARK de `options`; `None` si no hay ninguna.
    pub fn from_options(options: &str) -> Option<Self> {
        let mut e = Self::default();
        let mut any = false;
        for t in options.split_whitespace() {
            any |= e.apply(t);
        }
        any.then_some(e)
    }
}

impl ColumnStyle {
    pub fn parse(token: &str) -> Option<Self> {
        match token.to_ascii_lowercase().as_str() {
            "plain" => Some(Self::Plain),
            "strong" => Some(Self::Strong),
            "muted" => Some(Self::Muted),
            "chip" => Some(Self::Chip),
            "badge" => Some(Self::Badge),
            "boxes" => Some(Self::Boxes),
            "tags" => Some(Self::Tags),
            _ => None,
        }
    }

    /// Tamaño de letra de la columna: `s11` en las opciones de `ModifyCol`
    /// (la misma forma que la opción de fuente de AHK). `s0` = el del control.
    pub fn font_size(options: &str) -> Option<i32> {
        options
            .split_whitespace()
            .filter_map(|t| {
                let t = t.strip_prefix('s').or_else(|| t.strip_prefix('S'))?;
                t.parse::<i32>().ok()
            })
            .last()
    }

    /// El último estilo nombrado en las opciones de `ModifyCol`.
    pub fn from_options(options: &str) -> Option<Self> {
        options.split_whitespace().filter_map(Self::parse).last()
    }
}

/// A control. One flat struct keeps state-based skin matching simple.
#[derive(Clone, Debug)]
pub struct Control {
    pub id: String,
    /// `vName` del script / id del `.arkui`. Las reglas `#id` de la skin lo
    /// aceptan igual que `id` (que es interno: `c12`).
    pub name: Option<String>,
    pub kind: ControlKind,
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub class: Option<String>,
    pub style: InlineStyle,
    pub rule: Option<SkinRule>,
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub checked: bool,
    pub items: Vec<String>,
    pub tabs: Vec<String>,
    /// `ListView` column headers (from the `Col1|Col2` header string).
    pub columns: Vec<String>,
    /// `ListView` rows; each row is padded/truncated to `columns.len()` cells.
    pub grid: Vec<Vec<String>>,
    /// Explicit `ListView` column widths; `0` means auto-distribute.
    pub col_widths: Vec<i32>,
    /// Per-column `ListView` alignment, aligned with `columns`/`col_widths`.
    pub col_align: Vec<ColumnAlign>,
    pub col_style: Vec<ColumnStyle>,
    /// Tamaño de letra por columna (`ModifyCol(n, "s11")`); `0` = el del control.
    pub col_font: Vec<i32>,
    /// Opciones de ARK por columna (`Sep`, `Dot`, `Round6`, `HB#…`, `HC#…`).
    pub col_extra: Vec<ColumnExtra>,
    /// `ListView`: fila bajo el mouse (`usize::MAX` = ninguna), para
    /// `hover-background`.
    pub lv_hover: usize,
    /// `ListView`: alto de fila y de cabecera tomados de la skin
    /// (`row-height`, `header-height`). `0` = valores por defecto.
    pub lv_row_h: i32,
    pub lv_head_h: i32,
    /// `HtmlView`: diseño de `text` al ancho actual. `None` = hay que rehacerlo.
    pub html_doc: Option<std::sync::Arc<html::Doc>>,
    /// `HtmlView`: `id` que `ScrollTo` pidió mostrar, pendiente del diseño.
    pub html_goto: Option<String>,
    /// AHK v2 `Grid` option: draw cell borders.
    pub grid_lines: bool,
    /// AHK v2 `-Hdr` option: ListView sin fila de encabezados.
    pub no_header: bool,
    /// Sidebar rows. `sidebar_selected` is 0-based; `usize::MAX` = none.
    pub sidebar_items: Vec<SidebarItem>,
    pub sidebar_collapsed_w: i32,
    pub sidebar_expanded_w: i32,
    pub sidebar_expand_on_hover: bool,
    pub sidebar_always_expanded: bool,
    pub sidebar_selected: usize,
    pub sidebar_hover: usize,
    /// `UpDown`: id of the control whose text it steps.
    pub buddy: Option<String>,
    /// Raw `Gui.Add` options (`Multi`, `Password`, `+0x…`): the native
    /// backend (`native.rs`) reads the Win32 styles from them.
    pub options: String,
    /// Vertical scroll of the items area (px); header/footer remain fixed.
    pub sidebar_scroll: i32,
    pub sidebar_float: bool,
    pub sidebar_right: bool,
    pub sidebar_offset_x: i32,
    pub sidebar_offset_y: i32,
    /// Layout position before applying offsets (non-floating sidebars).
    pub sidebar_base_x: i32,
    pub sidebar_base_y: i32,
    pub sidebar_animation_ms: i32,
    pub sidebar_header: String,
    pub sidebar_footer: String,
    /// Height of the header/footer container (0 = text compatibility / none).
    pub sidebar_header_height: i32,
    pub sidebar_footer_height: i32,
    pub sidebar_header_fixed: bool,
    pub sidebar_footer_fixed: bool,
    /// Children of a sidebar header/footer are clipped to the sidebar.
    pub clip_parent: Option<String>,
    pub clip_part: Option<String>,
    pub clip_base_y: i32,
    /// Desired width while the animation is running.
    pub sidebar_target_w: i32,
    /// AutoRustKey extension: per-cell colour overrides, aligned with `grid`.
    pub cell_colors: Vec<Vec<Option<CellColors>>>,
    /// AutoRustKey extension: per-row colour overrides, aligned with `grid`.
    pub row_colors: Vec<Option<CellColors>>,
    /// `ListView`: filas de grupo (`lv.Modify(n, "Group")`), alineadas con
    /// `grid`. Se pintan como cabecera de sección a todo el ancho.
    pub row_groups: Vec<bool>,
    /// AutoRustKey extension: per-column overrides, aligned with `columns`.
    pub col_colors: Vec<Option<CellColors>>,
    /// First visible row (0-based) for `ListBox` / `ListView` scrolling.
    pub scroll: usize,
    /// `ListView`: píxeles desplazados a la izquierda cuando las columnas no
    /// entran (ver `hscroll_geom`). Se recorta al pintar y al usarlo.
    pub hscroll: i32,
    pub active: usize,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub path: String,
    /// Embedded image (PNG bytes) painted like `path`; used by the designer
    /// palette so the icons travel inside the executable.
    pub image_bytes: Option<&'static [u8]>,
    pub group: String,
    pub cursor: usize,
    /// Other end of the edit selection; `cursor` is the moving end.
    pub sel_anchor: usize,
    /// When true, pressing Enter in an Edit box advances focus to the next control.
    pub enter_next: bool,
    /// When true, the control is eligible to receive focus via Tab/Enter navigation.
    pub tab_stop: bool,
    /// AHK v2 `Hidden`: not drawn, not hit-tested, not focusable.
    pub visible: bool,
    /// AHK v2 `Disabled`: dimmed, ignores input, not focusable.
    pub enabled: bool,
    /// Design-mode control (the `.arkui` designer). It paints exactly like the
    /// real control but never takes focus, types, presses, opens a dropdown or
    /// scrolls: the designer selects it with its own hit-test instead of
    /// letting the control behave as if the app were running.
    pub design_only: bool,
    /// AHK v2 `ReadOnly`: Edit text cannot be modified (selection/copy still work).
    pub read_only: bool,
    /// AHK v2 `Uppercase` (`1`) / `Lowercase` (`-1`): lo que se escribe o pega
    /// en el Edit cambia de caja; `0` lo deja como viene.
    pub text_case: i8,
    /// AutoRustKey extension (`SelectedOnEntry`): when the control gains focus
    /// and has text, select the whole text so typing replaces it. Opt-in:
    /// without it, focus never changes the selection.
    pub selected_on_entry: bool,
    /// AHK v2 `Password` / `Password*`: el Edit muestra este caracter en lugar
    /// de cada letra y no deja copiar ni cortar.
    pub password: Option<char>,
    /// AHK v2 multi-line Edit wraps by default; `-Wrap` clears this.
    pub wrap: bool,
    /// AHK v2 `Right`: right-align the text inside the control.
    pub right: bool,
    /// AHK v2 `rN`: number of rows of a multi-line Edit (0 = single-line).
    pub rows: i32,
    /// First visible line (0-based) for multi-line Edit vertical scrolling.
    pub vscroll: usize,
    /// Sticky column while navigating with Up/Down: `(visual line, x offset)`.
    /// `None` as soon as the caret is moved by anything else (typing, click,
    /// Left/Right, Home/End), like a real editor's "goal column".
    pub caret_goal: Option<(usize, f32)>,
    /// AutoRustKey extension: edges the control is glued to (`ANCHOR_*`).
    pub anchor: u8,
    /// Box the control was authored with; anchors are computed from here.
    pub base: [i32; 4],
    /// Client size when `base` was captured.
    pub base_cw: i32,
    pub base_ch: i32,
    /// AutoRustKey extension: `ListView` scales its explicit column widths to
    /// fill the control when it is resized (see `column_bounds`).
    pub stretch_cols: bool,
    /// AutoRustKey extension (`ScrollW=N`): width in px of the vertical
    /// scrollbar of a list. `0` hides it. Defaults to
    /// [`SCROLL_W_DEFAULT`] — the old hardcoded 4 px bar was too thin to grab.
    pub scroll_w: i32,
    /// AutoRustKey extension: id of the internal panel this control lives in
    /// (`None` = a normal control of the window). Coordinates stay **absolute**
    /// inside the window: `Panel::move` shifts them.
    pub panel: Option<String>,
    /// True while the owning panel is hidden: not painted, not hit-tested and
    /// not focusable, without touching the control's own `visible` flag.
    pub panel_hidden: bool,
    /// `DropDownList` / `ComboBox`: the list is unfolded right now.
    pub dropdown_open: bool,
    /// Item (0-based) under the mouse in the unfolded list, painted with a
    /// soft background like Windows' hot item.
    pub dropdown_hover: Option<usize>,
    /// First row shown by the unfolded list. Independent from `scroll` so
    /// scrolling the popup never moves the closed control's selection.
    pub dropdown_scroll: usize,
    /// `Button` icon (`Icon=archivo.png`). Empty means "no icon"; the path is
    /// reused from `path`, which `Picture` already uses.
    pub icon_size: i32,
    /// `IconAlign=Right`: icon after the label instead of before it.
    pub icon_right: bool,
    /// `IconAlign=Center`: icon centered in the button.
    pub icon_center: bool,
    /// 1-based column of the last click in the **cell area** of a `ListView`
    /// (0 = header, empty area, scrollbar or no click yet). Unlike the
    /// window-level `col_click`, this belongs to each list.
    pub clicked_col: i32,
    /// A `.arkui` layout container (rendered as a `GroupBox` internally).
    /// Without a class it must not paint a surface: layout containers are
    /// invisible by default, unlike a classic AHK `GroupBox`.
    pub arkui_container: bool,
    /// `DateTime` / `MonthCal`: fecha como sello AHK `YYYYMMDDHHMMSS`
    /// (`0` = sin fecha, que es lo que muestra `-DateTime` vacío).
    pub stamp: i64,
    /// `DateTime`: patrón de visualización. Vacío = `yyyy-MM-dd HH:mm:ss`.
    pub date_format: String,
    /// Only read by a native `Gui()` window.
    pub native: native::Extra,
    /// `TreeView`: nodos en orden de inserción. El `id` es el que devuelve
    /// `TV.Add` y el que usan `parent` y la selección; así borrar un nodo no
    /// invalida las referencias de los demás.
    pub nodes: Vec<TreeNode>,
    /// `TreeView`: `id` del nodo seleccionado.
    pub selected_node: Option<u32>,
    /// `MonthCal`: mes que se está viendo (`view_y = 0` → el del sello o hoy).
    /// Las flechas cambian la vista sin tocar la fecha elegida, como en AHK.
    pub view_y: i32,
    pub view_m: i32,
}

/// Una fila de un `TreeView`.
#[derive(Debug, Clone)]
pub struct TreeNode {
    pub id: u32,
    pub parent: Option<u32>,
    pub text: String,
    pub expanded: bool,
}

impl Control {
    pub fn new(kind: ControlKind, id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Control {
            id: id.to_string(),
            name: None,
            kind,
            text: text.to_string(),
            x,
            y,
            w,
            h,
            class: None,
            style: InlineStyle::default(),
            rule: None,
            hovered: false,
            pressed: false,
            focused: false,
            checked: false,
            items: Vec::new(),
            tabs: Vec::new(),
            columns: Vec::new(),
            grid: Vec::new(),
            col_widths: Vec::new(),
            col_align: Vec::new(),
            col_style: Vec::new(),
            col_font: Vec::new(),
            col_extra: Vec::new(),
            lv_hover: usize::MAX,
            lv_row_h: 0,
            lv_head_h: 0,
            html_doc: None,
            html_goto: None,
            grid_lines: false,
            no_header: false,
            sidebar_items: Vec::new(),
            sidebar_collapsed_w: 0,
            sidebar_expanded_w: 0,
            sidebar_expand_on_hover: false,
            sidebar_always_expanded: false,
            sidebar_selected: usize::MAX,
            buddy: None,
            options: String::new(),
            sidebar_hover: usize::MAX,
            sidebar_scroll: 0,
            sidebar_float: false,
            sidebar_right: false,
            sidebar_offset_x: 0,
            sidebar_offset_y: 0,
            sidebar_base_x: 0,
            sidebar_base_y: 0,
            sidebar_animation_ms: 0,
            sidebar_header: String::new(),
            sidebar_footer: String::new(),
            sidebar_header_height: 0,
            sidebar_footer_height: 0,
            sidebar_header_fixed: true,
            sidebar_footer_fixed: true,
            clip_parent: None,
            clip_part: None,
            clip_base_y: 0,
            sidebar_target_w: 0,
            cell_colors: Vec::new(),
            row_colors: Vec::new(),
            row_groups: Vec::new(),
            col_colors: Vec::new(),
            scroll: 0,
            hscroll: 0,
            active: 0,
            value: 0,
            min: 0,
            max: 100,
            path: String::new(),
            image_bytes: None,
            group: "default".to_string(),
            cursor: 0,
            sel_anchor: 0,
            enter_next: false,
            tab_stop: true,
            visible: true,
            enabled: true,
            design_only: false,
            read_only: false,
            text_case: 0,
            selected_on_entry: false,
            password: None,
            wrap: true,
            right: false,
            rows: 0,
            vscroll: 0,
            caret_goal: None,
            anchor: ANCHOR_DEFAULT,
            base: [x, y, w, h],
            base_cw: 0,
            base_ch: 0,
            stretch_cols: false,
            scroll_w: SCROLL_W_DEFAULT,
            panel: None,
            panel_hidden: false,
            dropdown_open: false,
            dropdown_hover: None,
            dropdown_scroll: 0,
            icon_size: 0,
            icon_right: false,
            icon_center: false,
            clicked_col: 0,
            arkui_container: false,
            stamp: 0,
            date_format: String::new(),
            native: native::Extra::default(),
            nodes: Vec::new(),
            selected_node: None,
            view_y: 0,
            view_m: 0,
        }
    }

    pub fn button(id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::Button, id, text, x, y, w, h)
    }
    pub fn label(id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::Label, id, text, x, y, w, h)
    }
    pub fn edit(id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut c = Self::new(ControlKind::Edit, id, text, x, y, w, h);
        c.cursor = c.text.chars().count();
        c.sel_anchor = c.cursor;
        c
    }
    pub fn dropdownlist(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::DropDownList, id, "", x, y, w, h)
    }
    pub fn combobox(id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut c = Self::new(ControlKind::ComboBox, id, text, x, y, w, h);
        c.cursor = c.text.chars().count();
        c.sel_anchor = c.cursor;
        c
    }
    pub fn checkbox(id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::CheckBox, id, text, x, y, w, h)
    }
    pub fn toggle(id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::Toggle, id, text, x, y, w, h)
    }
    pub fn sidebar(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::Sidebar, id, "", x, y, w, h)
    }
    pub fn radio(id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::RadioButton, id, text, x, y, w, h)
    }
    pub fn listbox(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::ListBox, id, "", x, y, w, h)
    }
    pub fn listview(id: &str, headers: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut c = Self::new(ControlKind::ListView, id, headers, x, y, w, h);
        c.columns = if headers.trim().is_empty() {
            vec!["Columna 1".to_string()]
        } else {
            split_items(headers)
        };
        c.col_widths = vec![0; c.columns.len()];
        c.col_colors = vec![None; c.columns.len()];
        c
    }
    pub fn picture(id: &str, path: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut c = Self::new(ControlKind::Picture, id, "", x, y, w, h);
        c.path = path.to_string();
        c
    }
    pub fn progress(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::Progress, id, "", x, y, w, h)
    }
    pub fn slider(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::Slider, id, "", x, y, w, h)
    }
    pub fn tab(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::Tab, id, "", x, y, w, h)
    }
    pub fn groupbox(id: &str, title: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::GroupBox, id, title, x, y, w, h)
    }
    /// `StatusBar` sin secciones: el texto inicial va a la primera. Las
    /// secciones se separan con `|`, igual que en AHK.
    pub fn statusbar(id: &str, text: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut c = Self::new(ControlKind::StatusBar, id, text, x, y, w, h);
        c.items = split_items(text);
        c.text = c.items.first().cloned().unwrap_or_default();
        c
    }
    pub fn datetime(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::DateTime, id, "", x, y, w, h)
    }
    pub fn monthcal(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::MonthCal, id, "", x, y, w, h)
    }
    pub fn treeview(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self::new(ControlKind::TreeView, id, "", x, y, w, h)
    }

    pub fn with_class(mut self, class: &str) -> Self {
        self.class = Some(class.to_string());
        self
    }
    pub fn with_style(mut self, style: InlineStyle) -> Self {
        self.style = style;
        self
    }
    /// Embedded PNG bytes for a button/picture icon (no file needed).
    pub fn with_image_bytes(mut self, bytes: &'static [u8]) -> Self {
        self.image_bytes = Some(bytes);
        self
    }

    /// Set the background in place: `bottom = None` is a solid fill, `Some` is
    /// a vertical gradient from `top` to `bottom`.
    ///
    /// A solid fill is stored as a *degenerate* gradient (`bg_end = top`)
    /// instead of clearing `bg_end`. Clearing it would let the `bg_end` of the
    /// skin survive — `Resolved::apply` only clears both ends when the rule
    /// carries `bg` alone — and the control would keep painting the old
    /// gradient with its lower half unchanged. Two equal stops paint a flat
    /// colour, so this overrides whatever the skin declared.
    pub fn set_background(&mut self, top: u32, bottom: Option<u32>) {
        self.style.bg = Some(top);
        self.style.bg_start = Some(top);
        self.style.bg_end = Some(bottom.unwrap_or(top));
    }
    pub fn with_text(mut self, text: &str) -> Self {
        self.text = text.to_string();
        self.cursor = self.text.chars().count();
        self.sel_anchor = self.cursor;
        self
    }

    /// Ordered selection bounds in chars (`start`, `end`); empty when equal.
    fn selection(&self) -> (usize, usize) {
        let n = self.text.chars().count();
        let a = self.sel_anchor.min(self.cursor).min(n);
        let b = self.sel_anchor.max(self.cursor).min(n);
        (a, b)
    }

    /// AutoRustKey extension backing `GuiCtrl.SelectAll()` / `SetSel(a, b)`.
    /// Indices are 0-based **chars** (not UTF-16 units, which is what the
    /// native `EM_SETSEL` would use); `end < 0` means "to the end of the
    /// text". Returns false for anything that is not an `Edit`.
    pub fn set_selection(&mut self, start: i32, end: i32) -> bool {
        if self.kind != ControlKind::Edit {
            return false;
        }
        let n = self.text.chars().count();
        let s = start.max(0) as usize;
        let e = if end < 0 { n } else { end.max(0) as usize };
        // `sel_anchor` is the fixed end and `cursor` the moving one, so a
        // reversed range (as `EM_SETSEL` allows) is preserved by `selection()`.
        self.sel_anchor = s.min(n);
        self.cursor = e.min(n);
        self.caret_goal = None;
        true
    }

    /// Text currently selected, sliced by chars so non-BMP characters survive.
    pub fn selection_text(&self) -> String {
        let (a, b) = self.selection();
        self.text
            .chars()
            .skip(a)
            .take(b.saturating_sub(a))
            .collect()
    }

    /// Replace the selected range with `text`. Single-line edits drop newlines;
    /// `rN` multi-line edits keep `\n` (WM_CHAR sends `\r` for Enter, so it is
    /// normalised here from the explicit newline inserted by `on_key`).
    /// Caja de un carácter tecleado o pegado según `text_case`. Si la
    /// conversión da más de un carácter (ß → SS) se deja el original.
    fn cased(&self, c: char) -> char {
        let mut it: Box<dyn Iterator<Item = char>> = match self.text_case {
            1 => Box::new(c.to_uppercase()),
            -1 => Box::new(c.to_lowercase()),
            _ => return c,
        };
        match (it.next(), it.next()) {
            (Some(one), None) => one,
            _ => c,
        }
    }

    fn insert_at_selection(&mut self, text: &str) -> bool {
        if self.kind != ControlKind::Edit {
            return false;
        }
        let text: String = text.chars().map(|c| self.cased(c)).collect();
        let text = text.as_str();
        let mut chars: Vec<char> = self.text.chars().collect();
        let (start, end) = self.selection();
        chars.drain(start..end);
        let insert: Vec<char> = if self.multiline() {
            text.chars().filter(|c| *c != '\r').collect()
        } else {
            text.chars().filter(|c| *c != '\r' && *c != '\n').collect()
        };
        let pos = start.min(chars.len());
        let n = insert.len();
        for (k, ch) in insert.into_iter().enumerate() {
            chars.insert(pos + k, ch);
        }
        self.text = chars.into_iter().collect();
        self.cursor = pos + n;
        self.sel_anchor = self.cursor;
        self.caret_goal = None;
        true
    }

    /// Remove the selected range; returns true when something was removed.
    /// `on_key` inlines this logic over its local char buffer, so this helper
    /// exists for the selection/deletion unit tests only.
    #[cfg(test)]
    fn delete_selection(&mut self) -> bool {
        let (start, end) = self.selection();
        if end <= start {
            return false;
        }
        let mut chars: Vec<char> = self.text.chars().collect();
        chars.drain(start..end);
        self.text = chars.into_iter().collect();
        self.cursor = start;
        self.sel_anchor = start;
        true
    }
    pub fn with_checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    pub fn with_group(mut self, group: &str) -> Self {
        self.group = group.to_string();
        self
    }
    pub fn with_items(mut self, items: Vec<String>) -> Self {
        self.items = items;
        self
    }
    pub fn with_tabs(mut self, tabs: Vec<String>) -> Self {
        self.tabs = tabs;
        self
    }
    pub fn with_range(mut self, min: i32, max: i32, value: i32) -> Self {
        self.min = min;
        self.max = max;
        self.value = value;
        self
    }
    pub fn with_value(mut self, value: i32) -> Self {
        self.value = value;
        self
    }
    pub fn with_enter_next(mut self, enter_next: bool) -> Self {
        self.enter_next = enter_next;
        self
    }
    pub fn with_tab_stop(mut self, tab_stop: bool) -> Self {
        self.tab_stop = tab_stop;
        self
    }
    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }
    pub fn with_password(mut self, mask: Option<char>) -> Self {
        self.password = mask;
        self
    }
    /// Texto tal como se ve: con `password`, un caracter de mascara por letra
    /// (mismo largo, asi el caret y la seleccion no se mueven).
    pub fn shown_text(&self) -> std::borrow::Cow<'_, str> {
        match self.password {
            Some(mask) => self.text.chars().map(|_| mask).collect::<String>().into(),
            None => std::borrow::Cow::Borrowed(&self.text),
        }
    }
    pub fn with_selected_on_entry(mut self, on: bool) -> Self {
        self.selected_on_entry = on;
        self
    }
    pub fn with_wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }
    pub fn with_right(mut self, right: bool) -> Self {
        self.right = right;
        self
    }
    pub fn with_rows(mut self, rows: i32) -> Self {
        self.rows = rows.max(0);
        self
    }

    /// `rN` turns an Edit into a multi-line control.
    pub fn multiline(&self) -> bool {
        self.kind == ControlKind::Edit && self.rows > 0
    }

    /// A control that can receive mouse/keyboard input.
    pub fn accepts_input(&self) -> bool {
        self.visible && self.enabled && !self.panel_hidden && !self.design_only
    }

    /// Design-mode: paints normally but never reacts to the user. Used by the
    /// `.arkui` designer so clicking a control only selects it.
    pub fn with_design_only(mut self, on: bool) -> Self {
        self.design_only = on;
        self
    }

    /// Classless `.arkui` layout containers are invisible: they arrange
    /// children but must not paint a fill, border or shadow. A classic
    /// `GroupBox` (even without a class) keeps its normal appearance.
    pub fn has_invisible_arkui_surface(&self) -> bool {
        self.arkui_container && self.class.is_none()
    }

    /// Normalise the column/row-derived layers to the current shape.
    /// Called before and after every structural `ListAction`; the mutations
    /// that *shift* indices (insert/delete of rows or columns) do that
    /// explicitly in `GuiWindow::list_action`.
    fn sync_list_colors(&mut self) {
        let n = self.columns.len().max(1);
        self.row_colors.truncate(self.grid.len());
        self.row_colors.resize(self.grid.len(), None);
        self.row_groups.resize(self.grid.len(), false);
        self.cell_colors.truncate(self.grid.len());
        self.cell_colors.resize_with(self.grid.len(), Vec::new);
        for row in self.cell_colors.iter_mut() {
            row.truncate(n);
            row.resize(n, None);
        }
        self.col_colors.truncate(n);
        self.col_colors.resize(n, None);
        self.col_widths.truncate(n);
        self.col_widths.resize(n, 0);
        self.col_align.truncate(n);
        self.col_align.resize(n, ColumnAlign::Left);
    }

    /// Effective colour of a 0-based cell: **cell > row > column > theme**.
    pub fn effective_colors(&self, row: usize, col: usize) -> CellColors {
        let cell = self
            .cell_colors
            .get(row)
            .and_then(|r| r.get(col))
            .copied()
            .flatten()
            .unwrap_or_default();
        let rowc = self
            .row_colors
            .get(row)
            .copied()
            .flatten()
            .unwrap_or_default();
        let colc = self
            .col_colors
            .get(col)
            .copied()
            .flatten()
            .unwrap_or_default();
        colc.over(rowc).over(cell)
    }

    /// True when a custom background will cover this row, so the painter can
    /// still draw a small accent bar for the selected row.
    fn row_has_custom_back(&self, row: usize) -> bool {
        self.row_colors
            .get(row)
            .copied()
            .flatten()
            .is_some_and(|c| c.back.is_some())
            || self
                .col_colors
                .iter()
                .copied()
                .flatten()
                .any(|v| v.back.is_some())
            || self
                .cell_colors
                .get(row)
                .is_some_and(|r| r.iter().copied().flatten().any(|v| v.back.is_some()))
    }

    /// Alto de fila: el de la skin en un `ListView`, si no el de siempre.
    pub fn row_h(&self) -> i32 {
        if self.kind == ControlKind::ListView && self.lv_row_h > 0 {
            self.lv_row_h
        } else if self.kind == ControlKind::HtmlView {
            HTML_ROW_H
        } else {
            LIST_ROW_H
        }
    }

    /// Alto de la cabecera de un `ListView` (`0` en las demás listas).
    pub fn head_h(&self) -> i32 {
        match self.kind {
            ControlKind::ListView if self.no_header => 0,
            ControlKind::ListView if self.lv_head_h > 0 => self.lv_head_h,
            ControlKind::ListView => LV_HEADER_H,
            _ => 0,
        }
    }

    /// How many rows fit in the client area (ListBox / ListView).
    pub fn visible_rows(&self) -> usize {
        if self.kind.is_combo() {
            return self.dropdown_rows();
        }
        let inner = self.h - 12 - self.head_h() - self.hbar_h();
        ((inner.max(0) / self.row_h()) as usize).max(1)
    }

    /// Rows the unfolded list of a `DropDownList` / `ComboBox` shows: the `rN`
    /// option, else 8, never more than the item count (and never less than 1).
    pub fn dropdown_rows(&self) -> usize {
        let want = if self.rows > 0 { self.rows as usize } else { 8 };
        want.min(self.items.len().max(1))
    }

    /// A `DateTime` whose format shows a time and no date.
    pub fn time_only(&self) -> bool {
        self.kind == ControlKind::DateTime
            && self.date_format.contains(['H', 'm', 's'])
            && !self.date_format.contains(['y', 'M', 'd'])
    }

    /// Box of the unfolded list in window-client coordinates. It opens
    /// downwards unless it would fall out of the client area, in which case it
    /// flips above the control (a combo sitting at the bottom of the window).
    pub fn dropdown_rect(&self, client_h: i32) -> (i32, i32, i32, i32) {
        // Un `DateTime` despliega un calendario, no una lista de filas.
        let h = if self.kind == ControlKind::DateTime {
            CAL_H
        } else {
            self.dropdown_rows() as i32 * LIST_ROW_H + 8
        };
        let below = self.y + self.h;
        let y = if below + h <= client_h.max(1) {
            below
        } else {
            (self.y - h).max(0)
        };
        let w = if self.kind == ControlKind::DateTime {
            self.w.max(CAL_W)
        } else {
            self.w
        };
        (self.x, y, w, h)
    }

    pub fn row_count(&self) -> usize {
        match self.kind {
            ControlKind::ListView => self.grid.len(),
            ControlKind::ListBox => self.items.len(),
            ControlKind::HtmlView => {
                self.html_doc.as_ref().map_or(0, |d| (d.height / HTML_ROW_H as f32).ceil() as usize)
            }
            ControlKind::DropDownList | ControlKind::ComboBox => self.items.len(),
            _ => 0,
        }
    }

    /// Keep `scroll` inside the valid range.
    pub fn clamp_scroll(&mut self) {
        let max_scroll = self.row_count().saturating_sub(self.visible_rows());
        self.scroll = self.scroll.min(max_scroll);
    }

    /// Scroll just enough to show the selected row (`value` is 1-based, 0 = none).
    pub fn ensure_selected_visible(&mut self) {
        if self.value <= 0 {
            return;
        }
        self.ensure_row_visible(self.value as usize - 1);
    }

    /// Scroll just enough to show `row` (**0-based**) without touching the
    /// selection. This is what `ListView.EnsureVisible(n)` calls.
    pub fn ensure_row_visible(&mut self, row: usize) {
        let n = self.visible_rows();
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll + n {
            self.scroll = row + 1 - n;
        }
        self.clamp_scroll();
    }

    /// Geometry of the vertical scrollbar of this list, or `None` when it is
    /// not shown (everything fits, or `ScrollW=0`).
    ///
    /// **One** source of truth: the painter and the mouse hit-test both call
    /// this, so the bar the user grabs is exactly the bar that was drawn. The
    /// old code computed the rectangle inline in the painter and had no
    /// hit-test at all, which is why the drag did nothing.
    pub fn scroll_geom(&self, pad: i32, header: i32) -> Option<ScrollGeom> {
        scroll_geom_in(
            self.x,
            self.y + pad + header,
            self.w,
            self.h - pad * 2 - header - self.hbar_h(),
            self.scroll_w,
            self.row_count(),
            self.visible_rows(),
            self.scroll,
        )
    }

    /// Geometry of the scrollbar of the **unfolded** `DropDownList` /
    /// `ComboBox`. Same arrows, track and thumb math as a list control, but the
    /// box is the popup and the offset is `dropdown_scroll`.
    pub fn dropdown_scroll_geom(&self, client_h: i32) -> Option<ScrollGeom> {
        let (dx, dy, dw, dh) = self.dropdown_rect(client_h);
        scroll_geom_in(
            dx,
            dy + DROPDOWN_PAD,
            dw,
            dh - DROPDOWN_PAD * 2,
            self.scroll_w,
            self.items.len(),
            self.dropdown_rows(),
            self.dropdown_scroll,
        )
    }

    /// Keep the selected row inside the unfolded list when it opens.
    pub fn ensure_dropdown_selected_visible(&mut self) {
        let rows = self.dropdown_rows();
        let max = self.items.len().saturating_sub(rows);
        if self.value > 0 && rows > 0 {
            let selected = self.value as usize - 1;
            if selected < self.dropdown_scroll {
                self.dropdown_scroll = selected;
            } else if selected >= self.dropdown_scroll + rows {
                self.dropdown_scroll = selected + 1 - rows;
            }
        }
        self.dropdown_scroll = self.dropdown_scroll.min(max);
    }

    /// Horizontal space the scrollbar reserves from the content area, or 0
    /// when the bar is not drawn (no overflow, or `ScrollW=0`). The painter
    /// and the hit-test must subtract the same amount or the last column
    /// slides under the bar.
    fn sidebar_header_h(&self) -> i32 {
        if self.sidebar_header_height > 0 {
            self.sidebar_header_height
        } else if self.sidebar_header.is_empty() {
            0
        } else {
            36
        }
    }

    fn sidebar_footer_h(&self) -> i32 {
        if self.sidebar_footer_height > 0 {
            self.sidebar_footer_height
        } else if self.sidebar_footer.is_empty() {
            0
        } else {
            36
        }
    }

    fn sidebar_fixed_top(&self) -> i32 {
        if self.sidebar_header_fixed {
            self.sidebar_header_h()
        } else {
            0
        }
    }

    fn sidebar_fixed_bottom(&self) -> i32 {
        if self.sidebar_footer_fixed {
            self.sidebar_footer_h()
        } else {
            0
        }
    }

    fn sidebar_viewport_h(&self) -> i32 {
        (self.h - self.sidebar_fixed_top() - self.sidebar_fixed_bottom()).max(1)
    }

    fn sidebar_rows_height(&self) -> i32 {
        let scrolled_header = if !self.sidebar_header_fixed {
            self.sidebar_header_h()
        } else {
            0
        };
        let scrolled_footer = if !self.sidebar_footer_fixed {
            self.sidebar_footer_h()
        } else {
            0
        };
        self.sidebar_items
            .iter()
            .map(|item| {
                if item.height > 0 {
                    item.height
                } else if item.divider {
                    9
                } else if item.section {
                    26
                } else {
                    36
                }
            })
            .sum::<i32>()
            + scrolled_header
            + scrolled_footer
    }

    fn sidebar_max_scroll(&self) -> i32 {
        (self.sidebar_rows_height() + 16 - self.sidebar_viewport_h()).max(0)
    }

    fn sidebar_row_at(&self, y: i32) -> Option<usize> {
        let viewport_y = self.y + self.sidebar_fixed_top();
        if y < viewport_y || y >= viewport_y + self.sidebar_viewport_h() {
            return None;
        }
        let mut top = viewport_y + 8 - self.sidebar_scroll;
        if !self.sidebar_header_fixed {
            top += self.sidebar_header_h();
        }
        for (i, item) in self.sidebar_items.iter().enumerate() {
            let h = if item.height > 0 {
                item.height
            } else if item.divider {
                9
            } else if item.section {
                26
            } else {
                36
            };
            if y >= top && y < top + h {
                return Some(i);
            }
            top += h;
        }
        None
    }

    /// Arriba y alto (en coordenadas de la ventana) de la fila `index`, con las
    /// mismas cuentas que `sidebar_row_at`.
    fn sidebar_row_rect(&self, index: usize) -> Option<(i32, i32)> {
        let mut top = self.y + self.sidebar_fixed_top() + 8 - self.sidebar_scroll;
        if !self.sidebar_header_fixed {
            top += self.sidebar_header_h();
        }
        for (i, item) in self.sidebar_items.iter().enumerate() {
            let h = if item.height > 0 {
                item.height
            } else if item.divider {
                9
            } else if item.section {
                26
            } else {
                36
            };
            if i == index {
                return Some((top, h));
            }
            top += h;
        }
        None
    }

    /// Keep the active item inside the items viewport after `Value` changes.
    fn sidebar_ensure_visible(&mut self) -> bool {
        if self.sidebar_selected == usize::MAX {
            return false;
        }
        let mut top = 8i32;
        if !self.sidebar_header_fixed {
            top += self.sidebar_header_h();
        }
        let mut target = None;
        for (i, item) in self.sidebar_items.iter().enumerate() {
            let h = if item.height > 0 {
                item.height
            } else if item.divider {
                9
            } else if item.section {
                26
            } else {
                36
            };
            if i == self.sidebar_selected {
                target = Some((top, top + h));
                break;
            }
            top += h;
        }
        let Some((top, bottom)) = target else {
            return false;
        };
        let before = self.sidebar_scroll;
        if top - self.sidebar_scroll < 8 {
            self.sidebar_scroll = (top - 8).max(0);
        } else if bottom + 8 - self.sidebar_scroll > self.sidebar_viewport_h() {
            self.sidebar_scroll = (bottom + 8 - self.sidebar_viewport_h()).max(0);
        }
        self.sidebar_scroll = self.sidebar_scroll.min(self.sidebar_max_scroll());
        self.sidebar_scroll != before
    }

    pub fn bar_reserve(&self, pad: i32, header: i32) -> i32 {
        if self.scroll_geom(pad, header).is_some() {
            self.scroll_w + SCROLL_INSET
        } else {
            0
        }
    }

    /// Pad/truncate a `ListView` row to the current column count.
    pub fn fit_row(&self, mut cells: Vec<String>) -> Vec<String> {
        let n = self.columns.len().max(1);
        cells.truncate(n);
        cells.resize(n, String::new());
        cells
    }

    /// Ancho total de las columnas de un `ListView` cuando se respetan los
    /// anchos pedidos: sin `Stretch` y sin columnas automáticas (ancho 0, que
    /// se reparten el sobrante y por eso siempre entran). 0 = no desborda nunca.
    fn lv_content_w(&self) -> i32 {
        if self.kind != ControlKind::ListView || self.stretch_cols {
            return 0;
        }
        let n = self.columns.len().max(1);
        let mut total = 0;
        for i in 0..n {
            let w = self.col_widths.get(i).copied().unwrap_or(0);
            if w <= 0 {
                return 0;
            }
            total += w;
        }
        total
    }

    /// Alto que reserva la barra horizontal (0 si no hay). Se decide con el
    /// ancho del control menos el padding por defecto y la barra vertical,
    /// como `visible_rows`: así no depende del skin ni de cuántas filas hay,
    /// y pintor, ratón y `visible_rows` ven siempre la misma respuesta.
    pub fn hbar_h(&self) -> i32 {
        if self.scroll_w > 0
            && self.lv_content_w() > self.w - 12 - self.scroll_w - SCROLL_INSET
        {
            self.scroll_w
        } else {
            0
        }
    }

    /// Barra horizontal de un `ListView` cuyas columnas no entran: canal a lo
    /// ancho del contenido, abajo. Pintor y ratón usan esta misma geometría.
    pub fn hscroll_geom(&self, pad: i32, header: i32) -> Option<HScrollGeom> {
        let bar_h = self.hbar_h();
        if bar_h == 0 {
            return None;
        }
        let view = self.w - pad * 2 - self.bar_reserve(pad, header);
        if view <= 0 {
            return None;
        }
        let content = self.lv_content_w().max(view);
        let max = content - view;
        let thumb_w = (view as f32 * view as f32 / content as f32)
            .max(24.0)
            .min(view as f32);
        let travel = view as f32 - thumb_w;
        let t = if max > 0 {
            self.hscroll.clamp(0, max) as f32 / max as f32
        } else {
            0.0
        };
        Some(HScrollGeom {
            x: (self.x + pad) as f32,
            y: (self.y + self.h - pad - bar_h) as f32,
            w: view as f32,
            h: bar_h as f32,
            thumb_x: (self.x + pad) as f32 + travel * t,
            thumb_w,
            max,
        })
    }

    /// Desplazamiento horizontal vigente, ya recortado a lo que se puede mover.
    pub fn hscroll_off(&self, pad: i32, header: i32) -> i32 {
        self.hscroll_geom(pad, header)
            .map(|g| self.hscroll.clamp(0, g.max))
            .unwrap_or(0)
    }

    /// Columnas como las ve el usuario: `column_bounds` corridas por el
    /// desplazamiento horizontal. La usan el pintor y los clics.
    pub fn visible_column_bounds(&self, pad: i32, header: i32) -> Vec<(f32, f32)> {
        let off = self.hscroll_off(pad, header) as f32;
        self.column_bounds((self.w - pad * 2 - self.bar_reserve(pad, header)) as f32)
            .into_iter()
            .map(|(dx, dw)| (dx - off, dw))
            .collect()
    }

    /// `(offset, width)` of each `ListView` column. Unspecified widths share
    /// the remaining space equally; with `stretch_cols` every explicit width is
    /// scaled so the columns keep their proportions and fill the control.
    pub fn column_bounds(&self, w: f32) -> Vec<(f32, f32)> {
        let n = self.columns.len().max(1);
        let mut widths: Vec<f32> = (0..n)
            .map(|i| self.col_widths.get(i).copied().unwrap_or(0).max(0) as f32)
            .collect();
        let fixed: f32 = widths.iter().sum();
        let autos: Vec<usize> = (0..n).filter(|&i| widths[i] <= 0.0).collect();
        if autos.is_empty() {
            // `Stretch`: scale the authored widths to the current width so the
            // grid follows the window instead of leaving a gap on the right.
            if self.stretch_cols && fixed > 0.0 && (w - fixed).abs() > 0.5 {
                let factor = w / fixed;
                if factor > 0.0 {
                    for cw in widths.iter_mut() {
                        *cw *= factor;
                    }
                }
            }
        } else {
            let each = (w - fixed).max(0.0) / autos.len() as f32;
            for i in autos {
                widths[i] = each;
            }
        }
        let mut out = Vec::with_capacity(n);
        let mut cx = 0.0;
        for cw in widths {
            out.push((cx, cw));
            cx += cw;
        }
        out
    }

    pub fn id_str(&self) -> &str {
        &self.id
    }

    pub fn class_str(&self) -> &'static str {
        self.kind.name()
    }

    pub fn has_state(&self, state: &str) -> bool {
        match state {
            "hover" | "hovered" => self.hovered,
            "pressed" | "active" => self.pressed,
            "checked" | "selected" => self.checked,
            "focus" | "focused" => self.focused,
            "disabled" => !self.enabled,
            "enabled" => self.enabled,
            "readonly" => self.read_only,
            "hidden" => !self.visible,
            _ => false,
        }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// Remember the current box as the reference for anchors. Called when the
    /// control is added and whenever the script moves or resizes it, so a later
    /// window resize grows from the geometry the script actually asked for.
    pub fn capture_base(&mut self, client_w: i32, client_h: i32) {
        self.base = [self.x, self.y, self.w, self.h];
        self.base_cw = client_w.max(1);
        self.base_ch = client_h.max(1);
    }

    /// Recompute the box for a client area of `cw`×`ch` from `base`.
    ///
    /// - `l` + `r` → the width grows with the window (the control stretches).
    /// - only `r` → the control moves so its right edge stays glued.
    /// - `l`, or **no** horizontal anchor → the box does not move horizontally.
    /// - vertical is the same with `t`/`b`.
    ///
    /// A missing anchor on an axis means "stay put", not "move proportionally"
    /// (WinForms moves proportionally; here that surprised the user: a `Tab`
    /// with `lr` slid down and ended up over the `ListView`).
    pub fn relayout(&mut self, cw: i32, ch: i32) {
        if self.base_cw <= 0 || self.base_ch <= 0 {
            return;
        }
        let cw = cw.max(1);
        let ch = ch.max(1);
        let dw = cw - self.base_cw;
        let dh = ch - self.base_ch;
        let [bx, by, bw, bh] = self.base;

        let (mut x, mut w) = (bx, bw);
        let has_l = self.anchor & ANCHOR_LEFT != 0;
        let has_r = self.anchor & ANCHOR_RIGHT != 0;
        if has_l && has_r {
            w = (bw + dw).max(1);
        } else if has_r && !has_l {
            x = bx + dw;
        }

        let (mut y, mut h) = (by, bh);
        let has_t = self.anchor & ANCHOR_TOP != 0;
        let has_b = self.anchor & ANCHOR_BOTTOM != 0;
        if has_t && has_b {
            h = (bh + dh).max(1);
        } else if has_b && !has_t {
            y = by + dh;
        }

        self.x = x;
        self.y = y;
        self.w = w.max(1);
        self.h = h.max(1);
    }

    fn tab_widths(&self) -> Vec<i32> {
        self.tabs
            .iter()
            .map(|t| {
                let approx = (t.chars().count() as i32) * 8 + 36;
                approx.max(88)
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Resolved style
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Resolved {
    bg: Option<u32>,
    bg_start: Option<u32>,
    bg_end: Option<u32>,
    fg: u32,
    border: Option<u32>,
    border_width: i32,
    radius: i32,
    shadow: bool,
    shadow_color: u32,
    shadow_blur: i32,
    shadow_dy: i32,
    padding: i32,
    align: HAlign,
    accent: u32,
    accent_fg: u32,
    disabled_bg: Option<u32>,
    disabled_accent: Option<u32>,
    disabled_fg: Option<u32>,
    /// Colours of the list scrollbar (track, thumb, triangles, and the button
    /// background behind the triangles). `None` = derive from `fg`.
    scroll_track: Option<u32>,
    scroll_thumb: Option<u32>,
    scroll_arrow: Option<u32>,
    scroll_arrow_bg: Option<u32>,
    muted: u32,
    font_family: String,
    font_size: i32,
    font_bold: bool,
    wrap: bool,
    /// Propiedades nuevas (placeholder, cabecera del ListView, chips…): se
    /// guardan tal cual y quien dibuja aplica su valor por defecto.
    ext: StyleProps,
}

fn default_style(theme: &Theme, ctl: &Control) -> Resolved {
    let mut s = Resolved {
        bg: None,
        bg_start: None,
        bg_end: None,
        fg: theme.fg,
        border: None,
        border_width: theme.border_width,
        radius: 0,
        shadow: false,
        shadow_color: theme.shadow,
        shadow_blur: theme.shadow_blur,
        shadow_dy: theme.shadow_dy,
        padding: 12,
        align: HAlign::Left,
        accent: theme.accent,
        accent_fg: theme.accent_fg,
        disabled_bg: None,
        disabled_accent: None,
        disabled_fg: None,
        scroll_track: None,
        scroll_thumb: None,
        scroll_arrow: None,
        scroll_arrow_bg: None,
        muted: theme.muted,
        font_family: theme.font_family.to_string(),
        font_size: theme.font_size,
        font_bold: false,
        wrap: false,
        ext: StyleProps::default(),
    };
    match ctl.kind {
        // `Link` / `Hotkey` never reach a GDI+ window.
        ControlKind::Window | ControlKind::Link | ControlKind::Hotkey | ControlKind::Custom | ControlKind::ActiveX => {
            if ctl
                .class
                .as_deref()
                .map_or(false, |c| c.split_whitespace().any(|token| token == "panel"))
            {
                // Internal panel: a card lifted off the window surface. A skin
                // can restyle it with `window.panel { … }` or `#panelId { … }`.
                s.bg = Some(theme.panel);
                s.bg_start = None;
                s.bg_end = None;
                s.border = Some(theme.border);
                s.radius = theme.border_radius + 4;
                s.shadow = true;
                s.shadow_blur = theme.shadow_blur + 8;
                s.shadow_dy = theme.shadow_dy + 4;
                s.padding = 0;
            } else {
                s.bg = Some(theme.bg);
                s.bg_start = Some(theme.bg);
                s.bg_end = Some(theme.bg_end);
            }
        }
        ControlKind::Button => {
            s.bg = Some(if ctl.pressed {
                theme.panel_pressed
            } else if ctl.hovered {
                theme.panel_hover
            } else {
                theme.panel
            });
            s.border = Some(theme.border);
            s.radius = theme.border_radius;
            s.shadow = true;
            s.align = HAlign::Center;
            s.padding = 10;
        }
        ControlKind::Label => {
            s.padding = 0;
        }
        ControlKind::Edit => {
            s.bg = Some(theme.input);
            s.border = Some(if ctl.focused {
                theme.accent
            } else {
                theme.border
            });
            s.radius = theme.border_radius - 2;
            s.shadow = true;
            s.padding = 12;
        }
        ControlKind::Toggle => {
            s.padding = 8;
            s.bg = Some(theme.border);
            s.accent = theme.accent;
            s.radius = 999;
            s.shadow = false;
        }
        ControlKind::Sidebar => {
            s.bg = Some(theme.panel);
            s.fg = theme.fg;
            s.accent = theme.accent;
            s.border = Some(theme.border);
            s.radius = theme.border_radius;
            s.padding = 8;
            s.shadow = true;
        }
        ControlKind::CheckBox | ControlKind::RadioButton => {
            s.padding = 10;
        }
        ControlKind::DropDownList | ControlKind::ComboBox => {
            // Mismo aspecto que un campo de texto: es lo que parece cerrado.
            s.bg = Some(theme.input);
            s.border = Some(if ctl.focused {
                theme.accent
            } else {
                theme.border
            });
            s.radius = theme.border_radius - 2;
            s.shadow = true;
            s.padding = 10;
        }
        ControlKind::ListBox | ControlKind::ListView => {
            s.bg = Some(theme.input);
            s.border = Some(theme.border);
            s.radius = theme.border_radius;
            s.shadow = true;
            s.padding = 6;
        }
        ControlKind::Picture => {
            s.bg = Some(theme.input);
            s.border = Some(theme.border);
            s.radius = theme.border_radius;
            s.shadow = true;
            s.padding = 4;
        }
        // Una hoja de papel, también con un tema oscuro.
        ControlKind::HtmlView => {
            s.bg = Some(rgb(0xFF, 0xFF, 0xFF));
            s.fg = rgb(0x40, 0x40, 0x40);
            s.border = Some(theme.border);
            s.padding = 6;
        }
        ControlKind::Progress => {
            s.bg = Some(theme.input);
            s.radius = 999;
            s.padding = 0;
        }
        // Sin fondo: solo el anillo. El numero central va grande y en negrita.
        ControlKind::ProgressRing => {
            s.padding = 0;
            s.font_size = theme.font_size * 3;
            s.font_bold = true;
        }
        ControlKind::Splitter => {
            s.border = Some(theme.border);
            s.padding = 0;
        }
        ControlKind::Slider => {
            s.radius = 999;
            s.padding = 0;
        }
        ControlKind::UpDown => {
            s.padding = 0;
        }
        ControlKind::Tab => {
            s.bg = Some(theme.panel);
            s.border = Some(theme.border);
            s.radius = theme.border_radius;
            s.shadow = true;
            s.padding = 12;
        }
        // `GroupBox` solo pinta el marco: sin fondo (deja ver la ventana) y el
        // título en el color normal.
        ControlKind::GroupBox => {
            s.bg = None;
            s.border = Some(theme.border);
            s.border_width = 1;
            s.radius = theme.border_radius;
            s.padding = 12;
        }
        ControlKind::StatusBar => {
            s.bg = Some(theme.panel);
            s.border = Some(theme.border);
            s.radius = 0;
            s.padding = 10;
            s.font_size = (theme.font_size - 1).max(9);
        }
        // `DateTime` se ve como un campo de texto; `MonthCal` y `TreeView` como
        // un panel de lista.
        ControlKind::DateTime => {
            s.bg = Some(theme.input);
            s.border = Some(if ctl.focused {
                theme.accent
            } else {
                theme.border
            });
            s.radius = theme.border_radius - 2;
            s.shadow = true;
            s.padding = 10;
        }
        ControlKind::MonthCal | ControlKind::TreeView => {
            s.bg = Some(theme.input);
            s.border = Some(theme.border);
            s.radius = theme.border_radius;
            s.shadow = true;
            s.padding = 6;
        }
    }
    s
}

impl Resolved {
    /// Background and text of the chosen item: `selection-background` and
    /// `selection-color`, or the accent.
    fn selection(&self) -> (u32, u32) {
        match self.ext.selection_bg {
            Some(bg) => (bg, self.ext.selection_fg.unwrap_or(self.fg)),
            None => (self.accent, self.ext.selection_fg.unwrap_or(self.accent_fg)),
        }
    }

    fn apply(&mut self, p: &StyleProps) {
        if let Some(v) = p.bg {
            self.bg = Some(v);
        }
        if let Some(v) = p.bg_start {
            self.bg_start = Some(v);
            self.bg = Some(v);
        }
        if let Some(v) = p.bg_end {
            self.bg_end = Some(v);
        }
        if p.bg.is_some() && p.bg_start.is_none() && p.bg_end.is_none() {
            self.bg_start = None;
            self.bg_end = None;
        }
        if let Some(v) = p.fg {
            self.fg = v;
        }
        if let Some(v) = p.border {
            self.border = Some(v);
        }
        if let Some(v) = p.border_width {
            self.border_width = v;
        }
        if let Some(v) = p.radius {
            self.radius = v;
        }
        if let Some(v) = p.shadow {
            self.shadow_color = v;
        }
        if let Some(v) = p.shadow_blur {
            self.shadow_blur = v;
            self.shadow = v > 0;
        }
        if let Some(v) = p.shadow_offset {
            self.shadow_dy = v;
        }
        if let Some(v) = p.shadow_enabled {
            self.shadow = v;
        }
        if let Some(v) = p.padding {
            self.padding = v;
        }
        if let Some(v) = p.align {
            self.align = v;
        }
        if let Some(v) = p.accent {
            self.accent = v;
        }
        if let Some(v) = p.disabled_bg {
            self.disabled_bg = Some(v);
        }
        if let Some(v) = p.disabled_accent {
            self.disabled_accent = Some(v);
        }
        if let Some(v) = p.disabled_fg {
            self.disabled_fg = Some(v);
        }
        if let Some(v) = p.scroll_track {
            self.scroll_track = Some(v);
        }
        if let Some(v) = p.scroll_thumb {
            self.scroll_thumb = Some(v);
        }
        if let Some(v) = p.scroll_arrow {
            self.scroll_arrow = Some(v);
        }
        if let Some(v) = p.scroll_arrow_bg {
            self.scroll_arrow_bg = Some(v);
        }
        if let Some(v) = &p.font_family {
            self.font_family = v.clone();
        }
        if let Some(v) = p.font_size {
            self.font_size = v;
        }
        if let Some(v) = p.font_bold {
            self.font_bold = v;
        }
        if let Some(v) = p.wrap {
            self.wrap = v;
        }
        if let Some(v) = p.muted {
            self.muted = v;
        }
        macro_rules! ext {
            ($($f:ident),*) => { $( if p.$f.is_some() { self.ext.$f = p.$f.clone(); } )* };
        }
        ext!(
            placeholder, prefix, suffix, hint, clearable, placeholder_color, ring, row_height,
            header_height, header_bg, header_fg, header_font_family, header_font_size, header_bold,
            selection_bg, selection_fg, selection_bar, stripe, row_line, cell_padding,
            chip_bg, chip_fg, chip_font_family, chip_font_size, chip_palette, chip_map, chip_dot, chip_min_w,
            group_bg, group_fg, backdrop, badge_alert_bg, badge_bg, badge_fg, box_bg,
            box_fg, strong_font_family, title_bg, title_fg, chip_height, chip_radius, dot_color,
            arrow_color, bg_image, bg_image_pos, hint_bg, track_color, thickness, subtitle,
            countdown, subtitle_size, radius_bottom, border_top, border_top_width, hint_fg,
            hint_radius, hover_bg, suffix_map, code_bg, code_fg, code_font_family, tag_radius,
            tag_map, fit_content, tab_selection, tab_radius, icon_tint, tooltip_bg, tooltip_fg, ellipsis,
            hover_fg, transform, origin, opacity, clip, inset, glass, inert, tooltip, magnify, ring_on_tab
        );
        self.ext.cascade_effects(p);
        if p.bg.is_some() || p.gradient.is_some() {
            self.ext.gradient = p.gradient.clone();
        }
        for (mine, new) in self.ext.edges.iter_mut().zip(p.edges) {
            *mine = new.or(*mine);
        }
    }
}

// ---------------------------------------------------------------------------
// Commands and events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct GuiEvent {
    pub control_id: String,
    pub event: &'static str,
    /// `Size`: 0 restaurada, 1 maximizada, 2 minimizada (los mismos valores que
    /// `MinMax` en AHK v2, que **no** coinciden con los de `WM_SIZE`). `0` en
    /// cualquier otro evento.
    pub min_max: i32,
    /// En `contextmenu`, `min_max` es la fila (1-based, 0 fuera de las filas) y
    /// `width`/`height` son X/Y: lo que recibe el handler.
    /// `Size`: tamaño del área cliente tras el cambio. `0` en el resto.
    pub width: i32,
    pub height: i32,
    /// Client coordinates for opt-in pointer events; zero for other events.
    pub x: i32,
    pub y: i32,
    /// `pointerwheel`: wheel delta in Windows units (multiples of ±120).
    /// Zero for every other event.
    pub delta: i32,
    /// `key`: virtual-key code of the pressed key (`VK_DELETE` = 0x2E, …).
    /// Emitted once per key press (auto-repeat is filtered). Zero otherwise.
    pub key: i32,
}

/// Sparse update of a control's geometry and AHK v2 flags.
///
/// `GuiCtrl.Move`, `GuiCtrl.Opt` and the hot `Enabled` / `Visible` properties
/// all funnel through this: `None` means "leave the current value alone",
/// which is how AHK v2 treats omitted arguments and options not mentioned.
#[derive(Debug, Clone, Default)]
pub struct ControlUpdate {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub w: Option<i32>,
    pub h: Option<i32>,
    pub rows: Option<i32>,
    pub read_only: Option<bool>,
    /// AutoRustKey extension: `ctrl.SelectedOnEntry := true`.
    pub selected_on_entry: Option<bool>,
    /// `ctrl.EnterNext` / `ctrl.TabOnEnter := true` (S80-03).
    pub enter_next: Option<bool>,
    pub wrap: Option<bool>,
    pub right: Option<bool>,
    pub visible: Option<bool>,
    pub enabled: Option<bool>,
    pub checked: Option<bool>,
    pub tab_stop: Option<bool>,
    /// AutoRustKey extension: new `ANCHOR_*` mask.
    pub anchor: Option<u8>,
    /// AutoRustKey extension: `ListView` columns follow the control width.
    pub stretch_cols: Option<bool>,
    /// `ctrl.Class := "seg on"`: clases de skin en caliente (`""` = ninguna).
    pub class: Option<String>,
    /// `ListView.Opt("-Hdr")`: sin fila de encabezados.
    pub no_header: Option<bool>,
}

/// Operations on `ListBox` / `ListView`. One command covers both mutations
/// and queries: every action returns a `ListReply` so the interpreter can
/// implement the AHK v2 return values without mirroring the data itself.
#[derive(Debug, Clone)]
pub enum ListAction {
    // ---- ListBox ---------------------------------------------------------
    /// Replace all items (AHK v2 `GuiCtrl.SetItems` / classic `GuiSetItems`).
    SetItems(Vec<String>),
    /// Append items (`LB.Add`).
    AddItems(Vec<String>),
    /// Delete one 1-based item, or all of them when `None` (`LB.Delete`).
    DeleteItem(Option<usize>),
    /// Select by 1-based index; `0` clears the selection (`LB.Choose(N)`).
    ChooseIndex(i32),
    /// Select the first item whose text starts with the given prefix.
    ChooseText(String),
    ItemCount,
    /// Text of a 1-based item.
    ItemText(usize),
    // ---- ListView --------------------------------------------------------
    SetColumns(Vec<String>),
    /// Append a row; `options` may contain `Select` / `Focus` / `Vis`.
    AddRow {
        options: String,
        cells: Vec<String>,
    },
    InsertRow {
        row: usize,
        options: String,
        cells: Vec<String>,
    },
    /// Modify cells of a 1-based row; empty strings keep the old value.
    /// A `None` cell keeps its text.
    ModifyRow {
        row: usize,
        options: String,
        cells: Vec<Option<String>>,
    },
    /// Delete one 1-based row, or all of them when `None`.
    DeleteRow(Option<usize>),
    AddCol {
        col: usize,
        title: String,
        width: i32,
        align: Option<ColumnAlign>,
    },
    DeleteCol(usize),
    ModifyCol {
        col: usize,
        title: Option<String>,
        width: Option<i32>,
        align: Option<ColumnAlign>,
        style: Option<ColumnStyle>,
        font_size: Option<i32>,
        /// Opciones de ARK (`Sep`, `Dot`…); reemplazan las anteriores.
        extra: Option<ColumnExtra>,
    },
    /// Select a 1-based row; `0` clears the selection.
    SelectRow(usize),
    /// Scroll so the 1-based row is visible **without** selecting it
    /// (`ListView.EnsureVisible(n)`). Returns the resulting scroll offset.
    EnsureVisible(usize),
    RowCount,
    ColumnCount,
    SelectedCount,
    SelectedRow,
    CellText {
        row: usize,
        col: usize,
    },
    /// 1-based column of the last header click (`ColClick` event).
    ClickedCol,
    // ---- ListView colours (AutoRustKey extension, 8-nov-2026) -----------
    /// Colour the cartesian product of the row/column specs. An empty
    /// `CellColors` clears the override instead of setting one.
    SetCellColor {
        rows: String,
        cols: String,
        colors: CellColors,
    },
    SetRowColor {
        rows: String,
        colors: CellColors,
    },
    SetColumnColor {
        cols: String,
        colors: CellColors,
    },
    /// `""`/`All`/`Rows`/`Columns`/`Cells`: bulk reset of one or all layers.
    ClearColors {
        target: String,
    },
    /// Colour rows (default), the matching cells or the whole column when the
    /// value in `col` satisfies `op` against `value`. Returns the match count.
    ColorIf {
        col: usize,
        op: String,
        value: String,
        colors: CellColors,
        scope: String,
    },
    /// Effective colour of a 1-based cell as `"#RRGGBB|#RRGGBB"`.
    GetCellColor {
        row: usize,
        col: usize,
    },
}

/// Result of a `ListAction`. Mutations return `Number` (new row index, count
/// or a 1/0 success flag); queries return `Number` or `Text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListReply {
    Number(i32),
    Text(String),
}

impl ListReply {
    pub fn as_number(&self) -> i32 {
        match self {
            ListReply::Number(n) => *n,
            ListReply::Text(s) => s.parse().unwrap_or(0),
        }
    }
    pub fn as_text(&self) -> String {
        match self {
            ListReply::Number(n) => n.to_string(),
            ListReply::Text(s) => s.clone(),
        }
    }
}

/// Live state of an `Edit` selection, returned by `GuiCmd::QuerySelection`.
/// All offsets are 0-based **chars**, matching `Control::set_selection`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionInfo {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Debug)]
pub enum GuiCmd {
    SetText {
        id: String,
        text: String,
    },
    /// Change the icon path of a button without recreating it.
    SetImage {
        id: String,
        path: String,
    },
    /// Populate a `Sidebar` after creation (the `.arkui` items use `|`).
    SetSidebar {
        id: String,
        items: Vec<SidebarItem>,
        expanded_width: i32,
        expand_on_hover: bool,
        always_expanded: bool,
        float: bool,
        right: bool,
        offset_x: i32,
        offset_y: i32,
        animation_ms: i32,
        header: String,
        footer: String,
        header_height: i32,
        footer_height: i32,
        header_fixed: bool,
        footer_fixed: bool,
    },
    AddSidebarItem {
        id: String,
        item: SidebarItem,
    },
    SetClipParent {
        id: String,
        parent: String,
        part: String,
    },
    /// `sidebar.SetBadge(n, "13")`: contador del ítem `index` (0-based).
    SetSidebarBadge {
        id: String,
        index: usize,
        badge: String,
    },
    ClearSidebar {
        id: String,
    },
    QuerySidebarHandler {
        id: String,
        event: String,
        reply: std::sync::mpsc::Sender<String>,
    },
    SetTheme(Theme),
    SetDesignGrid(Option<(i32, i32, i32, i32, i32)>),
    SetDesignSelection(Option<(i32, i32, i32, i32)>),
    LoadSkin {
        skin: Skin,
    },
    AddControl {
        control: Control,
        panel: Option<String>,
    },
    RemoveControl {
        id: String,
    },
    /// AutoRustKey extension: create an internal panel (a floating region that
    /// lives inside the window, see [`Panel`]).
    AddPanel {
        id: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        visible: bool,
        dismiss: bool,
        radius: Option<i32>,
        anchor: u8,
        /// Extra skin class (e.g. `dialog`). `panel` is always kept so
        /// `window.panel` rules keep working.
        class: Option<String>,
        drag: i32,
    },
    MovePanel {
        id: String,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<i32>,
        h: Option<i32>,
    },
    /// Center a panel in the current script content area, with a synchronous
    /// reply carrying the new `(x, y, w, h)`. The size is read on the GUI
    /// thread (`client_size()`), so it reflects a maximized window and
    /// excludes ARK's client-side title bar.
    CenterPanel {
        id: String,
        reply: mpsc::Sender<(i32, i32, i32, i32)>,
    },
    /// Resolve a declarative panel placement on the GUI thread (the live
    /// client size is only known there) and reply with its new rectangle.
    PlacePanel {
        id: String,
        top_left: bool,
        dx: i32,
        dy: i32,
        reply: mpsc::Sender<(i32, i32, i32, i32)>,
    },
    SetPanelVisible {
        id: String,
        visible: bool,
    },
    DestroyPanel {
        id: String,
    },
    SetControlStyle {
        id: String,
        style: InlineStyle,
    },
    /// `HtmlView.ScrollTo(id)`: muestra el elemento con ese `id`.
    HtmlScrollTo {
        id: String,
        anchor: String,
    },
    /// `ProgressRing`: cambia solo el subtitulo, conservando el resto del estilo.
    SetSubtitle {
        id: String,
        text: String,
    },
    /// Change only the background, keeping the rest of the inline style.
    /// `bottom = None` paints a solid fill; `Some` paints a vertical gradient
    /// from `top` (upper edge) to `bottom` (lower edge).
    SetControlBackground {
        id: String,
        top: u32,
        bottom: Option<u32>,
    },
    /// Same as `SetControlBackground`, for an internal panel. Panels are not
    /// controls: their surface is the panel geometry, so it needs its own arm.
    SetPanelBackground {
        id: String,
        top: u32,
        bottom: Option<u32>,
    },
    ApplySkin {
        id: String,
        rule_key: String,
    },
    SetChecked {
        id: String,
        checked: bool,
    },
    /// Forces the paint state of a control without real input. The skin
    /// designer uses it to preview `:hover`/`:pressed`/`:checked`/`:focus`.
    SetControlState {
        id: String,
        hovered: Option<bool>,
        pressed: Option<bool>,
        checked: Option<bool>,
        focused: Option<bool>,
    },
    SetValue {
        id: String,
        value: i32,
    },
    SetItems {
        id: String,
        items: Vec<String>,
    },
    /// `ListBox` / `ListView` operation with a synchronous reply.
    List {
        id: String,
        action: ListAction,
        reply: mpsc::Sender<ListReply>,
    },
    SetTitle {
        title: String,
    },
    /// Build and attach the native menu on the GUI thread, never send HMENU.
    SetMenuBar {
        model: Option<menu::MenuModel>,
        reply: mpsc::Sender<bool>,
    },
    SetRadius {
        radius: i32,
    },
    Focus {
        id: String,
    },
    SetEnterNext {
        id: String,
        enabled: bool,
    },
    /// AHK v2 `Gui.Move(X, Y, W, H)`: `None` keeps the current value.
    /// `W`/`H` are client-area sizes, like the ones passed to `Gui()`.
    MoveWindow {
        x: Option<i32>,
        y: Option<i32>,
        w: Option<i32>,
        h: Option<i32>,
    },
    /// AHK v2 `Gui.Show(Options)`: geometría inicial, `Center`, `NoActivate` y
    /// el estado (`Maximize`/`Minimize`/`Restore`/`Hide`). Se resuelve en el
    /// hilo de la GUI porque es el único que conoce la pantalla y el marco.
    ShowWindow {
        x: Option<i32>,
        y: Option<i32>,
        w: Option<i32>,
        h: Option<i32>,
        center: bool,
        no_activate: bool,
        /// 0 normal, 1 maximizada, 2 minimizada, 3 restaurar, 4 ocultar.
        state: u8,
    },
    /// AHK v2 `GuiCtrl.Move` / `GuiCtrl.Opt` / `Enabled` / `Visible`.
    UpdateControl {
        id: String,
        update: ControlUpdate,
    },
    /// `GuiCtrl.SetFont` of a native `Gui()` control; `fg` `None` = default.
    SetFont {
        id: String,
        font: native::LogFont,
        fg: Option<u32>,
    },
    /// `BackgroundRed` of a native `Gui()` control.
    SetControlBack {
        id: String,
        back: native::Back,
    },
    /// `GuiCtrl.OnCommand`: report this `WM_COMMAND` code as a `command` event.
    WatchCommand {
        id: String,
        code: u32,
        /// For `OnNotify` (`WM_NOTIFY`) instead of `OnCommand`.
        notify: bool,
    },
    /// `+MinSize300x200`, `+MaxSizex400`, `-MinSize` of a native window: the
    /// client area. `native::CENTER`: the size that it has.
    Track { max: bool, size: [Option<i32>; 2] },
    /// `MinSize=` at runtime (`g.MinWidth := 900`): client-area minimum.
    SetMinSize {
        w: i32,
        h: i32,
    },
    /// `GuiCtrl.SelectAll()` / `SetSel(start, end)`; `end < 0` selects to the
    /// end of the text. Only `Edit` controls are affected.
    SetSelection {
        id: String,
        start: i32,
        end: i32,
    },
    /// `GuiCtrl.SelStart`, `SelLength`, `SelectedText`, `GetSel()`.
    QuerySelection {
        id: String,
        reply: mpsc::Sender<SelectionInfo>,
    },
    QueryText {
        id: String,
        reply: mpsc::Sender<String>,
    },
    /// Id del control con el foco, `None` si no hay (S11/S17).
    QueryFocus {
        reply: mpsc::Sender<Option<String>>,
    },
    QueryValue {
        id: String,
        reply: mpsc::Sender<i32>,
    },
    /// Fecha de un `DateTime` / `MonthCal`, que no cabe en un `i32`.
    QueryStamp {
        id: String,
        reply: mpsc::Sender<i64>,
    },
    /// `StatusBar`: reemplaza las secciones (`sb.SetParts(...)`).
    SetParts {
        id: String,
        parts: Vec<String>,
    },
    /// `DateTime` / `MonthCal`: fecha elegida y, opcionalmente, su formato.
    SetStamp {
        id: String,
        stamp: i64,
        format: Option<String>,
    },
    /// Operación de `TreeView` con respuesta síncrona.
    Tree {
        id: String,
        action: TreeAction,
        reply: mpsc::Sender<TreeReply>,
    },
    Close,
    /// See [`GuiWindow::confirm_close`].
    SetConfirmClose(bool),
}

/// Operaciones de un `TreeView`. Los nodos se identifican por `id` (el número
/// que devolvió `Add`), así que borrar no invalida los demás.
#[derive(Debug, Clone)]
pub enum TreeAction {
    /// `Add(texto, padre, opciones)`; `padre = 0` cuelga de la raíz.
    Add {
        parent: u32,
        text: String,
        options: String,
    },
    Delete(u32),
    DeleteAll,
    Modify {
        id: u32,
        text: Option<String>,
        options: String,
    },
    GetText(u32),
    GetParent(u32),
    GetChild(u32),
    GetNext(u32),
    GetPrev(u32),
    GetCount,
    SetSelected(u32),
    GetSelected,
    /// Expandir (`true`) o contraer (`false`) un nodo.
    Expand(u32, bool),
}

/// Respuesta de una operación de `TreeView`.
#[derive(Debug, Clone)]
pub enum TreeReply {
    Id(u32),
    Text(String),
    Num(u32),
    Ok,
}

impl TreeReply {
    pub fn as_number(&self) -> u32 {
        match self {
            TreeReply::Id(n) | TreeReply::Num(n) => *n,
            TreeReply::Text(s) => s.parse().unwrap_or(0),
            TreeReply::Ok => 0,
        }
    }
    pub fn as_text(&self) -> String {
        match self {
            TreeReply::Id(n) | TreeReply::Num(n) => n.to_string(),
            TreeReply::Text(s) => s.clone(),
            TreeReply::Ok => String::new(),
        }
    }
}

const WM_USER: u32 = 0x0400;
const HTCLIENT: isize = 1;
const IMAGE_ICON: u32 = 1;
const LR_LOADFROMFILE: u32 = 0x0010;

/// Id of the one-shot timer that coalesces repaints (see `GuiWindow::invalidate`).
const PAINT_TIMER_ID: usize = 0x4152;
/// Sidebar expand/collapse animation timer (~16 ms, 60 fps).
const SIDEBAR_TIMER_ID: usize = 0x4153;
const SIDEBAR_FRAME_MS: u32 = 16;
/// Cuadros de `transition` (ver `effects.rs`).
const EFFECTS_TIMER_ID: usize = 0x4155;
const EFFECTS_FRAME_MS: u32 = 16;
/// Repetición de la barra de desplazamiento mientras se mantiene el botón:
/// primera pausa como Windows y después un paso cada `SCROLL_REPEAT_MS`.
const SCROLL_REPEAT_TIMER_ID: usize = 0x4154;
const SCROLL_REPEAT_DELAY_MS: u32 = 400;
const SCROLL_REPEAT_MS: u32 = 50;

/// Parte de la barra apretada que se repite (el thumb se arrastra, no se repite).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollPart {
    Up,
    Down,
    PageUp,
    PageDown,
}

impl ScrollPart {
    fn at(geom: &ScrollGeom, x: i32, y: i32) -> Option<ScrollPart> {
        if geom.on_arrow_up(x, y) {
            Some(ScrollPart::Up)
        } else if geom.on_arrow_down(x, y) {
            Some(ScrollPart::Down)
        } else if !geom.contains(x, y) || geom.on_thumb(y) {
            None
        } else if (y as f32) < geom.thumb_y {
            Some(ScrollPart::PageUp)
        } else {
            Some(ScrollPart::PageDown)
        }
    }

    /// El desplazamiento nuevo para un paso de esta parte.
    fn step(self, cur: usize, page: usize, max: usize) -> usize {
        match self {
            ScrollPart::Up => cur.saturating_sub(1),
            ScrollPart::Down => (cur + 1).min(max),
            ScrollPart::PageUp => cur.saturating_sub(page.max(1)),
            ScrollPart::PageDown => (cur + page.max(1)).min(max),
        }
    }
}

#[derive(Clone, Debug)]
struct ScrollRepeat {
    id: String,
    part: ScrollPart,
    /// La lista desplegada de un combo (si no, la barra del propio control).
    dropdown: bool,
    x: i32,
    y: i32,
    started: bool,
}
/// Delay of that timer: long enough for a burst of blocking calls (`LB.Add`,
/// `LV.GetText`, `Ctrl.SetText`) to collapse into a single repaint, short
/// enough to stay imperceptible.
const PAINT_COALESCE_MS: u32 = 15;
/// Height of ARK's own non-client title bar. The client area remains the size
/// requested by `Gui()`: this extra height belongs to the outer frame.
pub const CUSTOM_TITLE_BAR_HEIGHT: i32 = 36;

/// `true` when a MenuBar label draws no glyph: empty, only whitespace, or only
/// zero-width characters (`U+200B..U+200D`, BOM, word joiner). Scripts use the
/// latter as invisible names, and `trim()` alone does not recognise them.
fn menu_text_is_bare(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200d}' | '\u{feff}' | '\u{2060}')
    })
}

/// Width reserved by an item of the custom title bar. An icon-only access is a
/// square button: the visible button is `CUSTOM_TITLE_BAR_HEIGHT - 10` (26) px
/// high, so the item reserves those 26 + the 6 px of side margins.
fn menu_item_width(text: &str, has_icon: bool) -> i32 {
    if has_icon && menu_text_is_bare(text) {
        CUSTOM_TITLE_BAR_HEIGHT - 10 + 6
    } else {
        let icon_width = if has_icon { 20 } else { 0 };
        (text.chars().count() as i32 * 8 + 20 + icon_width).max(36)
    }
}

fn custom_title_bar_height(caption: bool, native_title_bar: bool) -> i32 {
    if caption && !native_title_bar {
        CUSTOM_TITLE_BAR_HEIGHT
    } else {
        0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TitleBarPart {
    Menu(usize),
    Minimize,
    Maximize,
    Close,
}

/// Non-client overhead of our window style: `(dx, dy)` you must add to a
/// **client** size to get the **window** size. Borders + title bar.
///
/// `WM_GETMINMAXINFO` works in window coordinates, while `MinSize=` and the
/// `w`/`h` of `Gui()` are client sizes, so the two must be converted. Values
/// come from `AdjustWindowRectEx`, the same call used to create the window, so
/// they stay correct with any DPI / theme.
#[cfg(test)]
fn frame_extra(style: DWORD, has_menu: bool, ex_style: DWORD) -> (i32, i32) {
    frame_extra_with_title_bar(style, has_menu, ex_style, 0)
}

fn frame_extra_with_title_bar(
    style: DWORD,
    has_menu: bool,
    ex_style: DWORD,
    title_bar_height: i32,
) -> (i32, i32) {
    const PROBE: i32 = 100;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: PROBE,
        bottom: PROBE,
    };
    unsafe { AdjustWindowRectEx(&mut rc, style, has_menu as BOOL, ex_style) };
    (
        (rc.right - rc.left) - PROBE,
        (rc.bottom - rc.top) - PROBE + title_bar_height.max(0),
    )
}

/// Maximized window bounds that leave **no** non-client frame on any Windows
/// version. `bx`/`by` are the real borders of this window, measured as
/// `client origin - window origin`; they differ between Windows 7 and 10/11
/// and no single `SM_*` metric describes them. Shifting by the border and
/// growing by twice it puts the client exactly on the monitor work area.
fn borderless_max_bounds(work: RECT, monitor: RECT, bx: i32, by: i32) -> (POINT, POINT) {
    (
        POINT {
            x: work.left - monitor.left - bx,
            y: work.top - monitor.top - by,
        },
        POINT {
            x: work.right - work.left + 2 * bx,
            y: work.bottom - work.top + 2 * by,
        },
    )
}

/// Number of GUI windows currently alive in this process.
static OPEN_WINDOWS: AtomicUsize = AtomicUsize::new(0);

/// How many GUI windows are still open. Useful for keeping a script alive
/// while it has a GUI but no hotkeys/timers.
pub fn open_window_count() -> usize {
    OPEN_WINDOWS.load(Ordering::SeqCst)
}

struct Ctx {
    window: *mut GuiWindow,
}

// ---------------------------------------------------------------------------
// Render cache
// ---------------------------------------------------------------------------

#[derive(Default)]
struct RenderCache {
    families: HashMap<String, FontFamily>,
    fonts: HashMap<(String, i32, bool), Font>,
    images: HashMap<String, Option<Image>>,
    /// Embedded PNGs, keyed by the address of their `&'static [u8]`.
    embedded: HashMap<usize, Option<Image>>,
    /// Drawn SVGs, one per size, with the last time each was used.
    svgs: HashMap<(String, i32, i32), (Option<Image>, std::time::Instant)>,
}

impl RenderCache {
    /// Image for a control that paints it `w` x `h`: embedded bytes take
    /// precedence over `path`.
    fn image_for(&mut self, g: &Graphics, ctl: &Control, w: f32, h: f32) -> Option<&Image> {
        if let Some(bytes) = ctl.image_bytes {
            if bytes.is_empty() {
                return None;
            }
            let key = bytes.as_ptr() as usize;
            if !self.embedded.contains_key(&key) {
                self.embedded.insert(key, Image::from_bytes(bytes));
            }
            return self.embedded.get(&key).and_then(|image| image.as_ref());
        }
        self.image_for_path(g, &ctl.path, w, h)
    }

    /// Picture file, `.svg` file or inline `<svg>`. An SVG is drawn at the size
    /// it takes on screen; the others keep their own.
    fn image_for_path(&mut self, g: &Graphics, path: &str, w: f32, h: f32) -> Option<&Image> {
        if path.is_empty() {
            return None;
        }
        if svg::is_svg(path) {
            let scale = g.scale();
            let key = (path.to_string(), (w * scale).round() as i32, (h * scale).round() as i32);
            if !self.svgs.contains_key(&key) {
                // A clock makes a new SVG every second: drop the ones that were
                // not painted for longest until the rest fit in 48 MB.
                const MAX_PIXELS: i64 = 12_000_000;
                let pixels = |k: &(String, i32, i32)| i64::from(k.1) * i64::from(k.2);
                let mut total: i64 = self.svgs.keys().map(pixels).sum();
                while total > MAX_PIXELS {
                    let old = self.svgs.iter().filter(|(_, (_, used))| used.elapsed().as_secs() > 2);
                    let Some(old) = old.min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else { break };
                    total -= pixels(&old);
                    self.svgs.remove(&old);
                }
                let image = svg::render(path, key.1, key.2);
                self.svgs.insert(key.clone(), (image, std::time::Instant::now()));
            }
            let entry = self.svgs.get_mut(&key)?;
            entry.1 = std::time::Instant::now();
            return entry.0.as_ref();
        }
        if !self.images.contains_key(path) {
            self.images.insert(path.to_string(), Image::from_file(path));
        }
        self.images.get(path).and_then(|image| image.as_ref())
    }
}

/// Bitmap en memoria donde se arma la ventana, con acceso a sus píxeles.
pub(crate) struct Canvas {
    dc: HDC,
    bmp: *mut c_void,
    old: *mut c_void,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl Canvas {
    pub(crate) fn new(hdc: HDC, w: i32, h: i32) -> Option<Canvas> {
        let info = BITMAPINFOHEADER {
            size: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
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
        unsafe {
            let dc = CreateCompatibleDC(hdc);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(hdc, &info, 0, &mut bits, std::ptr::null_mut(), 0);
            if dc.is_null() || bmp.is_null() || bits.is_null() {
                DeleteObject(bmp);
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp);
            Some(Canvas { dc, bmp, old, bits: bits as *mut u32, w, h })
        }
    }

    pub(crate) fn graphics(&self) -> Option<Graphics> {
        let mut g = Graphics::from_hdc(self.dc)?;
        g.set_canvas(self.bits, self.w, self.h);
        Some(g)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// `"Inter Bold"` no es una familia: en las TTF estáticas la negrita es la
/// familia base con el estilo Bold. Sin esto GDI+ cae a la genérica.
fn split_bold_suffix(family: &str) -> (&str, bool) {
    let t = family.trim_end();
    match t.len().checked_sub(5) {
        Some(i) if t.is_char_boundary(i) && t[i..].eq_ignore_ascii_case(" bold") => (&t[..i], true),
        _ => (family, false),
    }
}

fn get_font(cache: &mut RenderCache, family: &str, size: i32, bold: bool) -> *mut c_void {
    let (family, forced) = split_bold_suffix(family);
    let bold = bold || forced;
    let key = (family.to_string(), size, bold);
    if !cache.fonts.contains_key(&key) {
        // La negrita puede ser otro archivo de la misma familia: cache por estilo.
        let fam_key = format!("{family}\u{1}{bold}");
        if !cache.families.contains_key(&fam_key) {
            if let Some(f) = FontFamily::styled(family, bold) {
                cache.families.insert(fam_key.clone(), f);
            }
        }
        // Si la familia no tiene ese estilo, el otro estilo; si tampoco, la
        // sans de Windows: un texto con otra fuente es mejor que uno invisible.
        let created = cache
            .families
            .get(&fam_key)
            .and_then(|f| Font::new(f, size as f32, bold).or_else(|| Font::new(f, size as f32, !bold)))
            .or_else(|| FontFamily::generic_sans().and_then(|f| Font::new(&f, size as f32, bold)));
        if let Some(font) = created {
            cache.fonts.insert(key, font);
        }
    }
    cache
        .fonts
        .get(&(family.to_string(), size, bold))
        .map(|f| f.as_ptr())
        .unwrap_or(std::ptr::null_mut())
}

fn draw_text(
    g: &Graphics,
    cache: &mut RenderCache,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &Resolved,
    color: u32,
    halign: HAlign,
    valign: VAlign,
) {
    draw_text_ex(g, cache, text, x, y, w, h, st, color, halign, valign, true);
}

fn draw_text_trimmed(
    g: &Graphics,
    cache: &mut RenderCache,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &Resolved,
    color: u32,
    halign: HAlign,
    valign: VAlign,
) {
    if text.is_empty() || w <= 1.0 || h <= 1.0 {
        return;
    }
    let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
    if font.is_null() {
        return;
    }
    g.draw_text_trimmed(
        text,
        gdiplus::GpRectF::new(x, y, w, h),
        font,
        color,
        halign,
        valign,
    );
}

/// Una tecla (`Enter ↵`, `F2`, `Esc`): texto chico dentro de un borde
/// redondeado, centrada en vertical en `cy`.
#[allow(clippy::too_many_arguments)]
fn draw_keycap(
    g: &Graphics,
    cache: &mut RenderCache,
    text: &str,
    x: f32,
    cy: f32,
    w: f32,
    st: &Resolved,
    border: u32,
    fg: u32,
) {
    let kh = st.font_size as f32 + 8.0;
    let radius = st.ext.hint_radius.map(|r| r as f32);
    match st.ext.hint_bg {
        Some(fill) => g.fill_round_rect(x, cy - kh * 0.5, w, kh, radius.unwrap_or(5.0), fill),
        None => g.stroke_round_rect(x, cy - kh * 0.5, w, kh, radius.unwrap_or(4.0), 1.0, border),
    }
    let fg = st.ext.hint_fg.unwrap_or(fg);
    draw_text(g, cache, text, x, cy - kh * 0.5, w, kh, st, fg, HAlign::Center, VAlign::Middle);
}

/// Píldoras (chips/cajitas) en fila dentro de `x..x+w`, centradas en
/// vertical en `y..y+h` y alineadas en horizontal según `halign`.
#[allow(clippy::too_many_arguments)]
/// `"#E6F2EA #2E6B47, #E5EEF8 #2F5F8F"` -> pares (fondo, texto). Un par
/// incompleto o un color inválido invalida toda la paleta.
fn parse_chip_palette(val: &str) -> Option<Vec<(u32, u32)>> {
    val.split(',')
        .map(|pair| {
            let mut it = pair.split_whitespace().map(parse_color);
            match (it.next(), it.next(), it.next()) {
                (Some(Some(b)), Some(Some(f)), None) => Some((b, f)),
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>()
        .filter(|v| !v.is_empty())
}

/// `chip-map: PAG #E3F6EE #0E8A5D, PEN #FDF2DC #B26F00`.
fn parse_chip_map(val: &str) -> Option<Vec<(String, u32, u32)>> {
    val.split(',')
        .map(|entry| {
            // La clave puede tener espacios ("PRESENTACION PDF #bg #fg"): los
            // dos últimos tramos son los colores.
            let parts: Vec<&str> = entry.split_whitespace().collect();
            match parts.as_slice() {
                [key @ .., b, f] if !key.is_empty() => {
                    Some((key.join(" "), parse_color(b)?, parse_color(f)?))
                }
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>()
        .filter(|v| !v.is_empty())
}

/// `"▲ #15803D, ▼ #C2410C"` -> (signo, color). Una entrada mala anula todo.
fn parse_suffix_map(val: &str) -> Option<Vec<(String, u32)>> {
    val.split(',')
        .map(|entry| {
            let parts: Vec<&str> = entry.split_whitespace().collect();
            match parts.as_slice() {
                [key, c] => Some((key.to_string(), parse_color(c)?)),
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>()
        .filter(|v| !v.is_empty())
}

/// `suffix-map`: la celda termina en " ▲" (signo de la tabla) -> (resto, signo, color).
fn suffix_of<'a>(map: Option<&'a [(String, u32)]>, cell: &'a str) -> Option<(&'a str, &'a str, u32)> {
    let cell = cell.trim_end();
    map?.iter().find_map(|(sign, color)| {
        let main = cell.strip_suffix(sign.as_str())?;
        main.ends_with(' ').then(|| (main.trim_end(), sign.as_str(), *color))
    })
}

/// Celda de una columna `Tags`: tramos separados por `|`, de izquierda a
/// derecha. Un tramo que es una clave de `tag-map` va como etiqueta, la ruta
/// de una imagen (`.png`, `.ico`...) como ícono del alto de una etiqueta, otra
/// ruta (`\\`) como código y el resto como texto; lo que no entra se corta.
#[allow(clippy::too_many_arguments)]
fn draw_tag_cell(
    g: &Graphics,
    cache: &mut RenderCache,
    cell: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    tag_st: &Resolved,
    st: &Resolved,
    fg: u32,
    radius: Option<i32>,
) {
    let ex = &st.ext;
    let right = x + w;
    let mut cur = x;
    let mut tag_bold = tag_st.clone();
    tag_bold.font_bold = true;
    let tag_font = get_font(cache, &tag_bold.font_family, tag_bold.font_size, true);
    let mut code_st = st.clone();
    code_st.font_family = ex.code_font_family.clone().unwrap_or_else(|| "Consolas".to_string());
    code_st.font_size = (st.font_size - 1).max(7);
    code_st.font_bold = false;
    let code_font = get_font(cache, &code_st.font_family, code_st.font_size, false);
    let text_font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
    if tag_font.is_null() || code_font.is_null() || text_font.is_null() {
        return;
    }
    let icon_side = tag_bold.font_size as f32 + 9.0;
    g.clip_rect(x, y, w, h);
    for seg in cell.split('|').map(str::trim).filter(|t| !t.is_empty()) {
        if cur >= right - 8.0 {
            break;
        }
        let tag = ex
            .tag_map
            .as_deref()
            .and_then(|m| m.iter().find(|(k, _, _)| k.eq_ignore_ascii_case(seg)));
        if let Some((_, bg, tfg)) = tag {
            let tw = g.measure_text(seg, tag_font) + 10.0;
            let ph = tag_bold.font_size as f32 + 9.0;
            let r = radius.or(ex.tag_radius).unwrap_or(6) as f32;
            g.fill_round_rect(cur, y + (h - ph) * 0.5, tw, ph, r, *bg);
            draw_text(g, cache, seg, cur, y + (h - ph) * 0.5, tw, ph, &tag_bold, *tfg, HAlign::Center, VAlign::Middle);
            cur += tw + 6.0;
        } else if let Some(img) =
            is_image_path(seg).then(|| cache.image_for_path(g, seg, icon_side, icon_side)).flatten()
        {
            let side = icon_side;
            g.draw_image(img.as_ptr(), cur.round() as i32, (y + (h - side) * 0.5).round() as i32, side as i32, side as i32);
            cur += side + 6.0;
        } else if seg.contains('\\') {
            let ph = code_st.font_size as f32 + 9.0;
            let tw = (g.measure_text(seg, code_font) + 12.0).min(right - cur);
            g.fill_round_rect(cur, y + (h - ph) * 0.5, tw, ph, 4.0, ex.code_bg.unwrap_or(blend(st.bg.unwrap_or(0xFFFF_FFFF), st.fg, 0.06)));
            draw_text_trimmed(
                g, cache, seg, cur + 6.0, y + (h - ph) * 0.5, (tw - 12.0).max(1.0), ph, &code_st,
                ex.code_fg.unwrap_or(fg), HAlign::Left, VAlign::Middle,
            );
            cur += tw + 6.0;
        } else {
            let tw = g.measure_text(seg, text_font);
            draw_text_trimmed(g, cache, seg, cur, y, (right - cur).max(1.0), h - 2.0, st, fg, HAlign::Left, VAlign::Middle);
            cur += tw + 6.0;
        }
    }
    g.reset_clip();
}

/// Si un tramo de una celda `Tags` es la ruta de una imagen.
fn is_image_path(seg: &str) -> bool {
    let l = seg.to_ascii_lowercase();
    [".png", ".ico", ".bmp", ".jpg", ".jpeg", ".gif", ".svg"].iter().any(|e| l.ends_with(e))
}

/// Par de `chip-map` para una celda: la primera palabra que coincide.
fn chip_map_colors(map: &[(String, u32, u32)], cell: &str) -> Option<(u32, u32)> {
    cell.split_whitespace().find_map(|word| {
        map.iter()
            .find(|(k, _, _)| k.eq_ignore_ascii_case(word))
            .map(|(_, b, f)| (*b, *f))
    })
}

/// Qué par de `chip-palette` toma una celda: por su primera palabra. Un código
/// numérico (`22 · Peluquería`) va por `n % len`, así códigos seguidos nunca
/// comparten color; un texto, por un hash FNV-1a estable entre sesiones.
pub fn chip_palette_index(cell: &str, len: usize) -> usize {
    let key = cell.split_whitespace().next().unwrap_or("");
    let n = key.parse::<u64>().unwrap_or_else(|_| {
        key.to_lowercase()
            .bytes()
            .fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
    });
    (n % len.max(1) as u64) as usize
}

/// Parte `text` en dos líneas si no entra en `max_w`: por un `\n` explícito o
/// por el espacio que deja la línea más ancha lo más angosta posible.
fn split_label(text: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> Vec<String> {
    if let Some((a, b)) = text.split_once('\n') {
        return vec![a.to_string(), b.to_string()];
    }
    if measure(text) <= max_w {
        return vec![text.to_string()];
    }
    text.match_indices(' ')
        .map(|(i, _)| (text[..i].trim_end(), text[i + 1..].trim_start()))
        .min_by(|p, q| {
            let wp = measure(p.0).max(measure(p.1));
            let wq = measure(q.0).max(measure(q.1));
            wp.partial_cmp(&wq).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(a, b)| vec![a.to_string(), b.to_string()])
        .unwrap_or_else(|| vec![text.to_string()])
}

/// `Group` / `+Group` / `-Group` en las opciones de una fila del `ListView`.
fn group_flag(options: &str) -> Option<bool> {
    options.split_whitespace().rev().find_map(|t| {
        let (on, word) = match t.strip_prefix('-') {
            Some(w) => (false, w),
            None => (true, t.strip_prefix('+').unwrap_or(t)),
        };
        word.eq_ignore_ascii_case("group").then_some(on)
    })
}

fn draw_pills(
    g: &Graphics,
    cache: &mut RenderCache,
    words: &[&str],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    ph: f32,
    st: &Resolved,
    bg: u32,
    fg: u32,
    halign: HAlign,
    radius: f32,
    min_w: f32,
    hpad: f32,
    dot: bool,
) -> Option<(f32, f32, f32, f32)> {
    let words: Vec<&str> = words.iter().copied().filter(|t| !t.is_empty()).collect();
    if words.is_empty() {
        return None;
    }
    let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
    if font.is_null() {
        return None;
    }
    let gap = 6.0;
    // `Dot`: punto de 6 px del color del texto antes de la palabra ("● OK").
    let dot_w = if dot { 11.0 } else { 0.0 };
    // Si no entra (contando el aire de la celda) se achica el relleno lateral
    // antes de cortar el texto ("● Sin marcar" en una columna angosta).
    let avail = w + 14.0;
    let natural: f32 = words.iter().map(|t| g.measure_text(t, font) + hpad + dot_w).sum::<f32>()
        + gap * (words.len() - 1) as f32;
    let hpad = if natural > avail {
        (hpad - (natural - avail) / words.len() as f32).max(6.0)
    } else {
        hpad
    };
    let widths: Vec<f32> = words
        .iter()
        .map(|t| (g.measure_text(t, font) + hpad + dot_w).max(ph).max(min_w))
        .collect();
    let total = widths.iter().sum::<f32>() + gap * (widths.len() - 1) as f32;
    let mut px = match halign {
        HAlign::Left => x,
        HAlign::Center => x + (w - total) * 0.5,
        HAlign::Right => x + w - total,
    };
    let py = y + (h - ph) * 0.5;
    // Puede invadir el aire de la celda (el `cell-padding`), no la vecina.
    g.clip_rect(x - 8.0, y, w + 16.0, h);
    let mut last = None;
    for (t, pw) in words.iter().zip(widths) {
        g.fill_round_rect(px, py, pw, ph, radius, bg);
        if dot {
            let tw = pw - dot_w;
            let dx = px + (tw - g.measure_text(t, font)) * 0.5 + 1.0;
            g.fill_ellipse(dx, py + ph * 0.5 - 3.0, 6.0, 6.0, fg);
            draw_text(g, cache, t, px + dot_w, py, tw, ph, st, fg, HAlign::Center, VAlign::Middle);
        } else {
            draw_text(g, cache, t, px, py, pw, ph, st, fg, HAlign::Center, VAlign::Middle);
        }
        last = Some((px, py, pw, ph));
        px += pw + gap;
    }
    g.reset_clip();
    last
}

/// `no_wrap = false` allows GDI+ to wrap text inside the rect. Used by
/// multi-line Edit controls (`rN` + default wrap); AHK v2 `-Wrap` passes true.
fn draw_text_ex(
    g: &Graphics,
    cache: &mut RenderCache,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &Resolved,
    color: u32,
    halign: HAlign,
    valign: VAlign,
    no_wrap: bool,
) {
    if text.is_empty() || w <= 1.0 || h <= 1.0 {
        return;
    }
    let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
    if font.is_null() {
        return;
    }
    g.draw_text_ex(
        text,
        gdiplus::GpRectF::new(x, y, w, h),
        font,
        color,
        halign,
        valign,
        no_wrap,
    );
}

// ---------------------------------------------------------------------------
// Internal panels
// ---------------------------------------------------------------------------

/// A **panel**: a floating region *inside* a window that owns its own controls.
///
/// It is the "ventana secundaria interna" of AutoRustKey: a search box, a
/// calendar, a colour picker… They open, you interact with them and they close,
/// but they never leave the main window and they never become a second taskbar
/// entry.
///
/// Implementation notes:
///
/// - It is **not** a Win32 child window. Everything happens inside the same
///   `GuiWindow`: same message loop, same skin, same focus ring, same event
///   channel. That is what makes the panel inherit the theme, the rounded
///   corners and the keyboard handling for free, and what keeps a second
///   window from appearing in the taskbar or stealing the focus.
/// - Its children live in `GuiWindow::controls` with **absolute** coordinates
///   and `Control::panel = Some(id)`. Painting and hit-testing clip them to the
///   panel rect, so a child can never paint over the rest of the window.
/// - The geometry is a `Control` (kind `Window`, class `panel`) so `Anchor=`
///   and the relayout math are shared with normal controls.
#[derive(Debug, Clone)]
pub struct Panel {
    pub id: String,
    /// Rect + `Anchor=` bookkeeping. `relayout` is reused from `Control`.
    geom: Control,
    pub visible: bool,
    /// `Dismiss`: hide the panel when the user clicks outside it (a dropdown,
    /// a search popup). The click that closes it is consumed.
    pub dismiss: bool,
    /// `drag-strip`: alto de la franja de arriba que lo mueve con el mouse. Un
    /// clic pasa al frente al panel que la tiene. `0` = fijo.
    pub drag: i32,
    /// Explicit corner radius; `None` uses the skin.
    pub radius: Option<i32>,
    /// Ids of the controls that belong to the panel, in creation order.
    pub controls: Vec<String>,
}

impl Panel {
    pub fn new(id: &str, x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut geom = Control::new(ControlKind::Window, id, "", x, y, w.max(1), h.max(1));
        // `window.panel` / `.panel` selectors in a `.arkskin` target this.
        geom.class = Some("panel".to_string());
        Panel {
            id: id.to_string(),
            geom,
            visible: true,
            dismiss: false,
            drag: 0,
            radius: None,
            controls: Vec::new(),
        }
    }

    pub fn x(&self) -> i32 {
        self.geom.x
    }
    pub fn y(&self) -> i32 {
        self.geom.y
    }
    pub fn w(&self) -> i32 {
        self.geom.w
    }
    pub fn h(&self) -> i32 {
        self.geom.h
    }
    pub fn rect(&self) -> (i32, i32, i32, i32) {
        (self.geom.x, self.geom.y, self.geom.w, self.geom.h)
    }

    /// Add the `class:` of the `panel` block. The base class is always
    /// `panel`, so `window.panel` and `.mi_clase` both match.
    pub fn with_class(mut self, class: &str) -> Self {
        let class = class.trim();
        if class.is_empty() {
            return self;
        }
        let base = self.geom.class.clone().unwrap_or_else(|| "panel".to_string());
        if !base.split_whitespace().any(|token| token == class) {
            self.geom.class = Some(format!("{base} {class}"));
        }
        self
    }

    /// Point test in **window client** coordinates.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.geom.x
            && x < self.geom.x + self.geom.w
            && y >= self.geom.y
            && y < self.geom.y + self.geom.h
    }
}

// ---------------------------------------------------------------------------
// Window
// ---------------------------------------------------------------------------

/// Arrastre de un `Splitter`; las posiciones son de su esquina superior izquierda.
struct SplitDrag {
    id: String,
    /// Del divisor al puntero.
    grab: (i32, i32),
    start: (i32, i32),
    want: (i32, i32),
    sent: (i32, i32),
    waiting: bool,
    cursor: *const u16,
}

fn split_cursor(c: &Control) -> *const u16 {
    if c.w <= c.h { ark_win::IDC_SIZEWE } else { ark_win::IDC_SIZENS }
}

pub struct GuiWindow {
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub theme: Theme,
    pub skin: Skin,
    pub controls: Vec<Control>,
    /// Internal panels, painted above the normal controls in creation order.
    pub panels: Vec<Panel>,
    pub visible: bool,
    /// Emit pointermove/down/up events in addition to normal control events.
    /// Disabled by default so existing GUI scripts keep their event behavior.
    pub pointer_events: bool,
    /// Optional design-surface grid `(x, y, width, height, step)` in client px.
    pub design_grid: Option<(i32, i32, i32, i32, i32)>,
    /// Optional design-time selection outline `(x, y, width, height)`.
    pub design_selection: Option<(i32, i32, i32, i32)>,
    /// Forces every control's corner radius (0 = square corners).
    pub radius_override: Option<i32>,
    hwnd: HWND,
    /// Owned while attached; DestroyWindow destroys it, not GuiWindow's drop.
    menu_bar: HMENU,
    /// Model retained for ARK's own caption; native windows use `menu_bar`.
    menu_model: Option<menu::MenuModel>,
    event_tx: Option<mpsc::Sender<GuiEvent>>,
    cmd_rx: Option<mpsc::Receiver<GuiCmd>>,
    cache: Option<RenderCache>,
    canvas: Option<Canvas>,
    /// `invalidate()` no hace nada: quien lo prende repinta solo su zona.
    quiet: std::cell::Cell<bool>,
    /// The focus got where it is with Tab, not with a click.
    tabbed: bool,
    docks: Vec<desk::Dock>,
    panel_drag: Option<desk::PanelDrag>,
    /// Control con `tooltip` bajo el mouse y desde cuándo se ve el globo.
    tip: Option<(String, Option<std::time::Instant>)>,
    /// Controles con `transition`/`transform`, por id.
    effects: HashMap<String, effects::Slots>,
    effects_timer: bool,
    /// Zona que se está repintando: lo que queda afuera no se dibuja.
    paint_clip: Option<RECT>,
    /// Cached multi-line Edit views, keyed by control index. Rebuilt only when
    /// the text, geometry, style or scroll offset changes (see `EditViewKey`).
    edit_view_cache: HashMap<usize, (EditViewKey, EditView)>,
    pressed_id: Option<String>,
    /// Active scrollbar drag: `(control id, grab offset)` where the offset is
    /// the distance in px between the pointer and the top of the thumb, so the
    /// thumb does not jump under the cursor when the drag starts.
    scroll_drag: Option<(String, f32)>,
    /// Arrastre del thumb horizontal de un `ListView`: `(id, agarre en x)`.
    hscroll_drag: Option<(String, f32)>,
    /// Same as `scroll_drag`, but for the scrollbar of an open ComboBox /
    /// DropDownList popup.
    dropdown_scroll_drag: Option<(String, f32)>,
    /// The list was unfolded by the button press still held: releasing it
    /// over a row chooses that row (press, drag, release, as in Windows).
    dropdown_drag_pick: bool,
    split_drag: Option<SplitDrag>,
    /// Flecha o canal de una barra que sigue apretado (ver `ScrollRepeat`).
    scroll_repeat: Option<ScrollRepeat>,
    /// In-memory clipboard. `None` = the real Windows clipboard; `Some` makes
    /// `Ctrl+C` / `Ctrl+V` stay inside the window.
    ///
    /// Exists so the copy/paste tests are deterministic and cannot clobber what
    /// the user has copied. Production never sets it.
    clipboard_mem: Option<String>,
    focus_id: Option<String>,
    tracking_leave: bool,
    title_hover: Option<TitleBarPart>,
    title_pressed: Option<TitleBarPart>,
    maximized: bool,
    /// Last click on an edit: `(when, x, y)` for double-click select-all.
    last_click: Option<(std::time::Instant, i32, i32)>,
    /// 1-based column of the last `ListView` `ColClick` event (0 = none).
    pub col_click: i32,
    /// Minimum **client** size the user may shrink the window to (`MinSize=`).
    /// `0` on an axis means "no limit on that axis". Defaults to the size the
    /// window was created with, so a design can never be squashed by accident.
    pub min_w: i32,
    pub min_h: i32,
    /// AHK v2 `-Caption`: window without a title bar.
    pub caption: bool,
    /// ARK's custom title bar is the default. `true` keeps the native Windows
    /// caption instead; `-Caption` still removes both kinds of title bar.
    pub native_title_bar: bool,
    /// AutoRustKey extension: height in pixels of the top strip that behaves
    /// like a title bar on a `-Caption` window (`DragStrip=N`).
    ///
    /// `0` disables it: no dragging **and no double-click
    /// maximise/restore**, which is what a window pinned to the work area
    /// needs. A control under the strip always keeps its clicks, whatever this
    /// is set to.
    pub drag_strip: i32,
    /// AHK v2 `ToolWindow`: no taskbar button, thin frame.
    pub tool_window: bool,
    /// AHK v2 `+0x…` / `-0x…` and `+E0x…` / `-E0x…`: raw style bits the
    /// script adds or removes, applied last (e.g. `+E0x80000`, layered).
    pub style_add: DWORD,
    pub style_remove: DWORD,
    pub ex_style_add: DWORD,
    pub ex_style_remove: DWORD,
    /// `-Resize`: fixed size, without the sizing frame.
    pub resizable: bool,
    /// AHK v2 `AlwaysOnTop`: window pinned above every other via
    /// `HWND_TOPMOST` (set after creation so the `-Caption` restyle, which
    /// calls `SetWindowPos` with `SWP_NOZORDER`, preserves it).
    pub always_on_top: bool,
    /// Closing this window only hides it (tool windows that must be reopened
    /// from the main toolbar instead of being destroyed).
    pub hide_on_close: bool,
    /// The script has a `Close` handler: the X only asks (`closequery`) and the
    /// interpreter destroys the window with `GuiCmd::Close` if the handler
    /// does not return true (AHK v2: `return true` cancels the close).
    pub confirm_close: bool,
    /// Optional owner HWND. Owned popups stay above the owner without being
    /// clipped to its client area (floating tool palettes).
    owner_hwnd: HWND,
    /// Optional parent HWND. Parent-owned windows are clipped to the parent's
    /// client area, which is useful for dockable designer panes.
    pub parent_hwnd: HWND,
    initial_x: i32,
    initial_y: i32,
}

unsafe impl Send for GuiWindow {}
unsafe impl Sync for GuiWindow {}

/// Window styles derived from `-Caption` / `ToolWindow`, kept out of
/// `CreateWindowExW` so the bits can be asserted without opening a window.
///
/// `-Caption` keeps the thick frame (the window is still resizable) but drops
/// `WS_CAPTION`; `WM_NCHITTEST` then answers `HTCAPTION` on the top strip so
/// the window can still be dragged. `ToolWindow` only adds
/// `WS_EX_TOOLWINDOW` (no taskbar button).
#[cfg(test)]
fn window_styles(caption: bool, tool_window: bool, visible: bool) -> (DWORD, DWORD) {
    let mut style = if caption {
        WS_OVERLAPPEDWINDOW
    } else {
        WS_OVERLAPPEDWINDOW & !WS_CAPTION
    };
    if visible {
        style |= WS_VISIBLE;
    }
    let ex_style = if tool_window {
        ark_win::WS_EX_TOOLWINDOW
    } else {
        0
    };
    (style, ex_style)
}

fn window_styles_for(
    caption: bool,
    native_title_bar: bool,
    tool_window: bool,
    visible: bool,
    child: bool,
) -> (DWORD, DWORD) {
    let mut style = if caption && native_title_bar {
        WS_OVERLAPPEDWINDOW
    } else {
        WS_OVERLAPPEDWINDOW & !WS_CAPTION
    };
    if visible {
        style |= WS_VISIBLE;
    }
    if child {
        // No sizing frame: on a child it is a visible 7 px border that makes
        // the window 14 px bigger than asked and overlaps its neighbours.
        style = (style & WS_VISIBLE) | ark_win::WS_CHILD | ark_win::WS_CLIPSIBLINGS;
    } else {
        // The designer embeds child windows (preview, catalog). Without this,
        // every parent repaint paints over them and they look blank.
        style |= ark_win::WS_CLIPCHILDREN;
    }
    let ex_style = if tool_window {
        ark_win::WS_EX_TOOLWINDOW
    } else {
        0
    };
    (style, ex_style)
}

impl GuiWindow {
    pub fn new(title: &str, w: i32, h: i32) -> Self {
        GuiWindow {
            title: title.to_string(),
            width: w,
            height: h,
            theme: Theme::dark(),
            skin: Skin::new(),
            controls: Vec::new(),
            panels: Vec::new(),
            visible: true,
            pointer_events: false,
            design_grid: None,
            design_selection: None,
            radius_override: None,
            hwnd: std::ptr::null_mut(),
            menu_bar: std::ptr::null_mut(),
            menu_model: None,
            effects: HashMap::new(),
            effects_timer: false,
            paint_clip: None,
            event_tx: None,
            cmd_rx: None,
            cache: None,
            canvas: None,
            quiet: std::cell::Cell::new(false),
            tabbed: false,
            docks: Vec::new(),
            panel_drag: None,
            tip: None,
            edit_view_cache: HashMap::new(),
            pressed_id: None,
            scroll_drag: None,
            hscroll_drag: None,
            dropdown_scroll_drag: None,
            dropdown_drag_pick: false,
            split_drag: None,
            scroll_repeat: None,
            clipboard_mem: None,
            focus_id: None,
            tracking_leave: false,
            title_hover: None,
            title_pressed: None,
            maximized: false,
            last_click: None,
            col_click: 0,
            min_w: w.max(1),
            min_h: h.max(1),
            caption: true,
            native_title_bar: false,
            drag_strip: DRAG_STRIP_DEFAULT,
            tool_window: false,
            style_add: 0,
            style_remove: 0,
            ex_style_add: 0,
            ex_style_remove: 0,
            resizable: true,
            always_on_top: false,
            hide_on_close: false,
            confirm_close: false,
            owner_hwnd: std::ptr::null_mut(),
            parent_hwnd: std::ptr::null_mut(),
            initial_x: 0,
            initial_y: 0,
        }
    }

    /// Create a window clipped to and owned by `parent`. Its coordinates are
    /// relative to the parent's client area rather than the desktop.
    /// Top-level popup owned by `owner`: stays above it, is not clipped and is
    /// destroyed with it.
    pub fn new_owned(title: &str, w: i32, h: i32, owner: HWND) -> Self {
        let mut window = Self::new(title, w, h);
        window.owner_hwnd = owner;
        window
    }

    pub fn new_child(title: &str, w: i32, h: i32, parent: HWND, x: i32, y: i32) -> Self {
        let mut window = Self::new(title, w, h);
        window.parent_hwnd = parent;
        window.initial_x = x;
        window.initial_y = y;
        window.native_title_bar = true;
        window
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Route `Ctrl+C` / `Ctrl+V` through an in-memory clipboard instead of the
    /// system one.
    ///
    /// The tests use it to copy between two edits without touching (or
    /// depending on) what the user has in the real clipboard, which also lets
    /// them run in parallel.
    pub fn use_memory_clipboard(&mut self) {
        self.clipboard_mem = Some(String::new());
    }

    fn clipboard_read(&self) -> String {
        match &self.clipboard_mem {
            Some(text) => text.clone(),
            None => ark_win::clipboard_get(),
        }
    }

    fn clipboard_write(&mut self, text: &str) {
        match &mut self.clipboard_mem {
            Some(slot) => *slot = text.to_string(),
            None => {
                let _ = ark_win::clipboard_set(text);
            }
        }
    }

    pub fn load_skin(&mut self, text: &str) {
        self.skin = Skin::parse(text);
    }

    pub fn add_control(&mut self, control: Control) {
        self.add_control_in(None, control);
    }

    /// Add a control, optionally inside an internal panel.
    ///
    /// `control` arrives with **panel-relative** coordinates when `panel` is
    /// set; they are converted to absolute here, so the rest of the renderer
    /// (painting, hit-testing, anchors) does not need to know about panels.
    /// Its anchor baseline becomes the panel size, so `Anchor=ltrb` inside a
    /// panel follows the panel, not the window.
    fn remove_control(&mut self, id: &str) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        self.controls.remove(index);
        for panel in &mut self.panels {
            panel.controls.retain(|control_id| control_id != id);
        }
        if self.focus_id.as_deref() == Some(id) {
            self.focus_id = None;
        }
        if self.pressed_id.as_deref() == Some(id) {
            self.pressed_id = None;
        }
        if matches!(self.scroll_drag.as_ref(), Some((control_id, _)) if control_id == id) {
            self.scroll_drag = None;
            self.hscroll_drag = None;
        }
        self.invalidate();
    }

    pub fn add_control_in(&mut self, panel: Option<&str>, mut control: Control) {
        if let Some(pid) = panel {
            if let Some(p) = self.panels.iter().find(|p| p.id == pid) {
                let (px, py, pw, ph) = p.rect();
                control.x += px;
                control.y += py;
                control.panel = Some(pid.to_string());
                control.panel_hidden = !p.visible;
                control.capture_base(pw, ph);
            }
        } else {
            let (cw, ch) = self.client_size();
            control.capture_base(cw, ch);
        }
        let id = control.id.clone();
        let updown = (control.kind == ControlKind::UpDown).then_some(control.value);
        if let Some(pos) = self.controls.iter().position(|c| c.id == id) {
            self.controls[pos] = control;
        } else {
            self.controls.push(control);
        }
        if let Some(value) = updown {
            self.set_value(&id, value);
        }
        if let Some(pid) = panel {
            if let Some(p) = self.panels.iter_mut().find(|p| p.id == pid) {
                if !p.controls.contains(&id) {
                    p.controls.push(id.clone());
                }
            }
        }
        // A `.arkui` document may declare a long initial text. Bring the
        // viewport to the caret's line instead of leaving it at line 0 with
        // the caret (which `Control::edit` puts at the end) off screen.
        if let Some(index) = self.index_of(&id) {
            self.sync_edit_caret(index);
        }
    }

    pub fn panel_index(&self, id: &str) -> Option<usize> {
        self.panels.iter().position(|p| p.id == id)
    }

    /// Create (or reset) a panel. Returns `false` when the id is already taken
    /// by a *control*, which would make `index_of` ambiguous.
    pub fn add_panel(&mut self, panel: Panel) -> bool {
        if self.controls.iter().any(|c| c.id == panel.id) {
            return false;
        }
        let (cw, ch) = self.client_size();
        let mut panel = panel;
        panel.geom.capture_base(cw, ch);
        // Children already added before the panel existed (script order is
        // free) must learn their owner and the panel origin.
        if let Some(pos) = self.panels.iter().position(|p| p.id == panel.id) {
            self.panels[pos] = panel;
        } else {
            self.panels.push(panel);
        }
        true
    }

    /// Re-anchor a panel (same semantics as `Control::relayout`).
    pub fn set_panel_anchor(&mut self, id: &str, anchor: u8) {
        let (cw, ch) = self.client_size();
        if let Some(p) = self.panels.iter_mut().find(|p| p.id == id) {
            p.geom.anchor = anchor;
            p.geom.capture_base(cw, ch);
        }
    }

    /// `Panel.Show()` / `Panel.Hide()`. Hiding also drops the focus and the
    /// hover state of the controls inside, so a hidden panel cannot be typed
    /// into.
    pub fn set_panel_visible(&mut self, id: &str, visible: bool) {
        if visible {
            self.raise_panel(id);
        }
        let Some(pos) = self.panel_index(id).filter(|&i| self.panels[i].visible != visible) else {
            return;
        };
        self.panels[pos].visible = visible;
        for c in &mut self.controls {
            if c.panel.as_deref() == Some(id) {
                c.panel_hidden = !visible;
                if !visible {
                    c.hovered = false;
                    c.pressed = false;
                    c.focused = false;
                }
            }
        }
        if !visible {
            let lost = self
                .focus_id
                .as_deref()
                .map(|fid| {
                    self.controls
                        .iter()
                        .any(|c| c.id == fid && c.panel.as_deref() == Some(id))
                })
                .unwrap_or(false);
            if lost {
                self.focus_id = None;
            }
            self.pressed_id = None;
        }
        self.invalidate();
    }

    pub fn panel_is_visible(&self, id: &str) -> bool {
        self.panels
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.visible)
            .unwrap_or(false)
    }

    /// `Panel.Move(X, Y, W, H)`: `None` keeps the current value. The children
    /// follow the panel and re-run their anchors against the new size.
    pub fn move_panel(
        &mut self,
        id: &str,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<i32>,
        h: Option<i32>,
    ) {
        let Some(pos) = self.panel_index(id) else {
            return;
        };
        let (ox, oy, ow, oh) = self.panels[pos].rect();
        let nx = x.unwrap_or(ox);
        let ny = y.unwrap_or(oy);
        let nw = w.unwrap_or(ow).max(1);
        let nh = h.unwrap_or(oh).max(1);
        let (dx, dy) = (nx - ox, ny - oy);
        let (cw, ch) = self.client_size();
        {
            let p = &mut self.panels[pos];
            p.geom.x = nx;
            p.geom.y = ny;
            p.geom.w = nw;
            p.geom.h = nh;
            // `Move` re-baselines, exactly like `GuiCtrl.Move`: a later
            // window resize anchors from the new box.
            p.geom.capture_base(cw, ch);
        }
        for c in &mut self.controls {
            if c.panel.as_deref() != Some(id) {
                continue;
            }
            c.x += dx;
            c.y += dy;
            c.base[0] += dx;
            c.base[1] += dy;
            // Anchors inside the panel are relative to the panel, and the
            // baseline stays the authoring size (same rule as the window).
            c.relayout(nw, nh);
        }
        self.invalidate();
    }

    /// Center a visible (or hidden) panel in the **current** content area.
    ///
    /// `client_size()` asks Win32 for the live client rect and removes ARK's
    /// client-side title bar, so this works both at the authored window size
    /// and after the user maximized/resized the window. The panel keeps its
    /// size; only `x`/`y` change. Returns the new rect for the script object.
    pub fn center_panel(&mut self, id: &str) -> (i32, i32, i32, i32) {
        self.place_panel(id, false, 0, 0)
    }

    /// Place a panel against the live content area, with an optional offset.
    /// `top_left` anchors to the content origin instead of the center.
    pub fn place_panel(
        &mut self,
        id: &str,
        top_left: bool,
        dx: i32,
        dy: i32,
    ) -> (i32, i32, i32, i32) {
        let Some(pos) = self.panel_index(id) else {
            return (0, 0, 0, 0);
        };
        let (_, _, w, h) = self.panels[pos].rect();
        let (cw, ch) = self.client_size();
        let (x, y) = if top_left {
            (dx, dy)
        } else {
            (((cw - w) / 2).max(0) + dx, ((ch - h) / 2).max(0) + dy)
        };
        self.move_panel(id, Some(x), Some(y), None, None);
        (x, y, w, h)
    }

    /// Remove a panel and every control inside it.
    pub fn destroy_panel(&mut self, id: &str) {
        let Some(pos) = self.panel_index(id) else {
            return;
        };
        let ids = self.panels[pos].controls.clone();
        self.panels.remove(pos);
        self.controls
            .retain(|c| !ids.iter().any(|i| i == &c.id) && c.panel.as_deref() != Some(id));
        if let Some(fid) = self.focus_id.clone() {
            if ids.iter().any(|i| i == &fid) {
                self.focus_id = None;
            }
        }
        self.invalidate();
    }

    /// `Panel` ids, topmost first (creation order reversed).
    pub fn panel_ids(&self) -> Vec<String> {
        self.panels.iter().rev().map(|p| p.id.clone()).collect()
    }

    /// Close every visible `Dismiss` panel that does not contain `x,y`.
    ///
    /// Returns `true` when at least one closed, which means the click belongs
    /// to the panel system and must not reach the controls underneath. Each
    /// closed panel emits a `close` event with its own id, so the script can
    /// react (`panel.OnEvent("Close", …)`).
    pub fn dismiss_panels(&mut self, x: i32, y: i32) -> bool {
        let closing: Vec<String> = self
            .panels
            .iter()
            .filter(|p| p.visible && p.dismiss && !p.contains(x, y))
            .map(|p| p.id.clone())
            .collect();
        if closing.is_empty() {
            return false;
        }
        for id in &closing {
            self.set_panel_visible(id, false);
            self.emit(id, "close");
        }
        self.invalidate();
        true
    }

    /// Script content area, excluding ARK's client-side title bar. Falls back
    /// to the requested size when the window has no `HWND` yet (tests/probes).
    pub fn client_size(&self) -> (i32, i32) {
        if self.hwnd.is_null() {
            return (self.width.max(1), self.height.max(1));
        }
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        let title_bar_height = custom_title_bar_height(self.caption, self.native_title_bar);
        (
            (rc.right - rc.left).max(1),
            (rc.bottom - rc.top - title_bar_height).max(1),
        )
    }

    /// Re-run the anchor math for every control (`WM_SIZE`).
    ///
    /// Panels move/resize first (they anchor to the window), then the controls
    /// inside each panel anchor to the **panel** size, and finally the normal
    /// controls anchor to the window.
    pub fn apply_anchors(&mut self, cw: i32, ch: i32) {
        for pi in 0..self.panels.len() {
            let (ox, oy, ow, oh) = self.panels[pi].rect();
            self.panels[pi].geom.relayout(cw, ch);
            let (nx, ny, nw, nh) = self.panels[pi].rect();
            if (ox, oy, ow, oh) == (nx, ny, nw, nh) {
                continue;
            }
            let (dx, dy) = (nx - ox, ny - oy);
            let pid = self.panels[pi].id.clone();
            for c in &mut self.controls {
                if c.panel.as_deref() != Some(pid.as_str()) {
                    continue;
                }
                c.x += dx;
                c.y += dy;
                c.base[0] += dx;
                c.base[1] += dy;
                c.relayout(nw, nh);
            }
        }
        for c in &mut self.controls {
            if c.panel.is_none() {
                c.relayout(cw, ch);
            }
        }
    }

    /// `WM_SIZE`: remember the new client area and re-layout the controls.
    pub fn on_size(&mut self) {
        let (cw, ch) = self.client_size();
        self.width = cw;
        self.height = ch;
        self.apply_anchors(cw, ch);
        self.invalidate();
    }

    /// Minimum client size the user may drag the window down to.
    ///
    /// `0` on an axis lifts the limit for that axis (`MinSize=0`). Negative
    /// values are treated as `0`.
    pub fn set_min_size(&mut self, w: i32, h: i32) {
        self.min_w = w.max(0);
        self.min_h = h.max(0);
    }

    /// `WM_GETMINMAXINFO`: translate the client-area minimum into a *window*
    /// (frame included) minimum, which is what the message wants. Returns
    /// `(0, 0)` when no limit is configured.
    pub fn min_track_size(&self) -> (i32, i32) {
        if self.min_w <= 0 && self.min_h <= 0 {
            return (0, 0);
        }
        let (style, ex_style) = if self.hwnd.is_null() {
            window_styles_for(
                self.caption,
                self.native_title_bar,
                self.tool_window,
                false,
                !self.parent_hwnd.is_null(),
            )
        } else {
            unsafe {
                (
                    GetWindowLongPtrW(self.hwnd, GWL_STYLE) as DWORD,
                    GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as DWORD,
                )
            }
        };
        let custom_title_bar = custom_title_bar_height(self.caption, self.native_title_bar);
        let (dx, dy) =
            frame_extra_with_title_bar(style, !self.menu_bar.is_null(), ex_style, custom_title_bar);
        (
            if self.min_w > 0 { self.min_w + dx } else { 0 },
            if self.min_h > 0 { self.min_h + dy } else { 0 },
        )
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.controls.iter().position(|c| c.id == id)
    }

    pub fn set_text(&mut self, id: &str, text: &str) {
        let Some(pos) = self.index_of(id) else { return };
        // AHK v2 `DropDownList.Text := "x"` **selecciona** la opcion que
        // coincide (no cambia el texto a mano): si no hay ninguna igual,
        // la seleccion queda vacia.
        if self.controls[pos].kind == ControlKind::DropDownList {
            let lower = text.to_ascii_lowercase();
            let c = &mut self.controls[pos];
            c.value = c
                .items
                .iter()
                .position(|s| s.to_ascii_lowercase() == lower)
                .map(|i| i as i32 + 1)
                .unwrap_or(0);
            c.ensure_selected_visible();
            return;
        }
        {
            let c = &mut self.controls[pos];
            c.text = text.to_string();
            c.html_doc = None;
            // `pic.Value := archivo`, como en AHK v2.
            if c.kind == ControlKind::Picture {
                c.path = c.text.clone();
            }
            if c.kind.is_editable_text() {
                // Como `SetWindowText` en Win32: sin foco, el texto se ve
                // desde el comienzo (antes un nombre largo mostraba el final).
                c.cursor = if c.focused { c.text.chars().count() } else { 0 };
                c.sel_anchor = c.cursor;
            }
            c.caret_goal = None;
        }
        // A script replacing the text must not leave a stale scroll offset
        // pointing past the end of the new (possibly shorter) content.
        self.sync_edit_caret(pos);
    }

    pub fn set_control_style(&mut self, id: &str, style: InlineStyle) {
        if let Some(pos) = self.index_of(id) {
            self.controls[pos].style = style;
        }
    }

    /// Recolor a control's background without touching the rest of its inline
    /// style. `bottom = None` is a solid fill; `Some` is a vertical gradient.
    ///
    /// `bg_start` is always set (and `bg_end` cleared for a solid fill) because
    /// `fill_box` only takes the gradient path when **both** ends are present.
    pub fn set_control_background(&mut self, id: &str, top: u32, bottom: Option<u32>) {
        if let Some(pos) = self.index_of(id) {
            self.controls[pos].set_background(top, bottom);
        }
    }

    /// Recolor a panel surface. Panels are drawn from their geometry, so this
    /// writes into `geom.style` instead of a control.
    pub fn set_panel_background(&mut self, id: &str, top: u32, bottom: Option<u32>) {
        if let Some(panel) = self.panels.iter_mut().find(|p| p.id == id) {
            panel.geom.set_background(top, bottom);
        }
    }

    pub fn apply_skin_rule(&mut self, id: &str, rule_key: &str) {
        let rule = self.skin.find_rule(rule_key).cloned();
        if let (Some(pos), Some(rule)) = (self.index_of(id), rule) {
            self.controls[pos].rule = Some(rule);
        }
    }

    /// Clave de grupo de un `RadioButton` para la exclusividad.
    ///
    /// AHK v2 agrupa los radios por **contigüidad**: una tirada de
    /// `RadioButton` seguidos es un solo grupo y la tirada termina en cuanto
    /// aparece un control de otro tipo. Los radios de paneles distintos nunca
    /// comparten grupo. Extension propia: `Group=nombre` agrupa radios que no
    /// son adyacentes (ver `Control::with_group`).
    fn radio_group_key(&self, index: usize) -> String {
        let c = &self.controls[index];
        if !c.group.is_empty() && !c.group.eq_ignore_ascii_case("default") {
            return format!("n:{}", c.group.to_ascii_lowercase());
        }
        let mut first = index;
        while first > 0
            && self.controls[first - 1].kind == ControlKind::RadioButton
            && self.controls[first - 1].panel == c.panel
        {
            first -= 1;
        }
        format!("i:{}", first)
    }

    /// Marca el radio `index` y desmarca el resto de su grupo (semantica de
    /// AHK v2 para `Radio.Value := 1` y para el clic).
    fn check_radio(&mut self, index: usize) {
        let key = self.radio_group_key(index);
        for i in 0..self.controls.len() {
            if self.controls[i].kind != ControlKind::RadioButton {
                continue;
            }
            if self.radio_group_key(i) != key {
                continue;
            }
            let on = i == index;
            self.controls[i].checked = on;
            // `value` se mantiene en sincronia para que cualquier lectura que
            // pase por `Control::value` (no solo por `checked`) coincida.
            self.controls[i].value = i32::from(on);
        }
    }

    /// `true` si el control es un `RadioButton` (atajo de lectura).
    fn is_radio(&self, index: usize) -> bool {
        self.controls[index].kind == ControlKind::RadioButton
    }

    /// Abre o cierra la lista desplegable de un `DropDownList` / `ComboBox`.
    /// Solo puede haber una abierta a la vez, como en Windows.
    fn toggle_dropdown(&mut self, index: usize) {
        let open = !self.controls[index].dropdown_open;
        for c in &mut self.controls {
            c.dropdown_open = false;
            c.dropdown_hover = None;
        }
        if open {
            self.controls[index].dropdown_open = true;
            self.controls[index].ensure_selected_visible();
            self.controls[index].ensure_dropdown_selected_visible();
        }
        self.invalidate();
    }

    /// Cierra cualquier lista desplegable abierta. `true` si habia alguna.
    fn close_dropdowns(&mut self) -> bool {
        let mut any = false;
        for c in &mut self.controls {
            if c.dropdown_open {
                c.dropdown_open = false;
                c.dropdown_hover = None;
                any = true;
            }
        }
        if any {
            self.invalidate();
        }
        any
    }

    /// Mouse over an unfolded list: the row under it gets the hover color and
    /// the controls painted behind the list get no hover (nor their cursor).
    /// `true` when the pointer is over the list.
    fn dropdown_hover_at(&mut self, x: i32, y: i32) -> bool {
        let client_h = self.client_size().1;
        let Some(index) = self
            .controls
            .iter()
            .position(|c| c.dropdown_open && c.visible && !c.panel_hidden)
        else {
            return false;
        };
        let (dx, dy, dw, dh) = self.controls[index].dropdown_rect(client_h);
        let inside = x >= dx && x < dx + dw && y >= dy && y < dy + dh;
        let c = &self.controls[index];
        let on_bar = c
            .dropdown_scroll_geom(client_h)
            .is_some_and(|g| x as f32 >= g.x);
        let row = ((y - dy - DROPDOWN_PAD) / LIST_ROW_H).max(0) as usize;
        let hover = (inside && !on_bar && c.kind != ControlKind::DateTime && row < c.dropdown_rows())
            .then_some(c.dropdown_scroll + row)
            .filter(|&i| i < c.items.len());
        if self.controls[index].dropdown_hover != hover {
            self.controls[index].dropdown_hover = hover;
            self.invalidate();
        }
        if inside {
            self.set_hover(None);
            unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW)) };
        }
        inside
    }

    /// Clic sobre una lista desplegable abierta.
    ///
    /// Devuelve `true` si el clic lo consumio la lista (se eligio una fila o se
    /// cerro). Un clic fuera la cierra pero **sigue su camino normal**, para no
    /// tragarse el boton que habia debajo.
    fn dropdown_click(&mut self, x: i32, y: i32) -> bool {
        let client_h = self.client_size().1;
        let Some(index) = self
            .controls
            .iter()
            .position(|c| c.dropdown_open && c.visible && !c.panel_hidden)
        else {
            return false;
        };
        let (dx, dy, dw, dh) = self.controls[index].dropdown_rect(client_h);
        let inside = x >= dx && x < dx + dw && y >= dy && y < dy + dh;
        if !inside {
            self.close_dropdowns();
            return false;
        }
        let id = self.controls[index].id.clone();
        // A time-only `DateTime`: the minute closes the popup, the hour and the
        // arrows leave it open.
        if self.controls[index].time_only() {
            if let Some(hit) = time_hit(dw as f32, dh as f32, (x - dx) as f32, (y - dy) as f32) {
                let c = &mut self.controls[index];
                c.stamp = time_pick(c.stamp, hit);
                c.dropdown_open = !matches!(hit, TimeHit::Minute(_));
                self.emit(&id, "change");
            }
            self.invalidate();
            return true;
        }
        // `DateTime`: el desplegable es un calendario. Elegir un día cierra y
        // emite `Change`; las flechas solo cambian el mes que se ve.
        if self.controls[index].kind == ControlKind::DateTime {
            let (vy, vm) = month_cal_view(&self.controls[index]);
            let head = (self.theme.font_size as f32 + 12.0).max(24.0);
            let hit = calendar_hit(
                vy,
                vm,
                dw as f32,
                dh as f32,
                head,
                (x - dx) as f32,
                (y - dy) as f32,
            );
            match hit {
                Some(CalHit::Prev) => {
                    let (ny, nm) = shift_month(vy, vm, -1);
                    let c = &mut self.controls[index];
                    c.view_y = ny;
                    c.view_m = nm as i32;
                }
                Some(CalHit::Next) => {
                    let (ny, nm) = shift_month(vy, vm, 1);
                    let c = &mut self.controls[index];
                    c.view_y = ny;
                    c.view_m = nm as i32;
                }
                Some(CalHit::Day(stamp)) => {
                    let c = &mut self.controls[index];
                    // Se conserva la hora: solo cambia la parte de fecha.
                    let (_, _, _, hh, mi, ss) = split_stamp(c.stamp);
                    let (y2, m2, d2, _, _, _) = split_stamp(stamp);
                    c.stamp = make_stamp(y2, m2, d2, hh, mi, ss);
                    c.dropdown_open = false;
                    self.emit(&id, "change");
                }
                None => {}
            }
            self.invalidate();
            return true;
        }
        // La barra del desplegable cobra el clic antes que la fila: un
        // triangulito mueve una fila, el canal pasa una página y el thumb se
        // arrastra. Igual que en un ListBox, pero sin tocar `scroll`.
        if let Some(geom) = self.controls[index].dropdown_scroll_geom(client_h) {
            if let Some(part @ (ScrollPart::Up | ScrollPart::Down)) = ScrollPart::at(&geom, x, y) {
                let c = &mut self.controls[index];
                c.dropdown_scroll = part.step(c.dropdown_scroll, 1, geom.max_scroll);
                self.start_scroll_repeat(&id, part, true, x, y);
                self.invalidate();
                return true;
            }
            // Only inside the bar's column: the thumb's rows span most of
            // the list, and a click on an item there used to start a drag.
            if geom.contains(x, y) && geom.on_thumb(y) {
                self.dropdown_scroll_drag =
                    Some((id.clone(), y as f32 - geom.thumb_y));
                self.invalidate();
                return true;
            }
            if let Some(part) = ScrollPart::at(&geom, x, y) {
                let page = self.controls[index].dropdown_rows();
                let c = &mut self.controls[index];
                c.dropdown_scroll = part.step(c.dropdown_scroll, page, geom.max_scroll);
                self.start_scroll_repeat(&id, part, true, x, y);
                self.invalidate();
                return true;
            }
        }
        let row = ((y - dy - DROPDOWN_PAD) / LIST_ROW_H).max(0) as usize;
        let c = &self.controls[index];
        if row >= c.dropdown_rows() {
            return true;
        }
        let new_value = (c.dropdown_scroll + row) as i32 + 1;
        let total = self.controls[index].row_count() as i32;
        self.controls[index].dropdown_open = false;
        if new_value >= 1 && new_value <= total {
            let changed = self.controls[index].value != new_value;
            // `set_value` keeps `text`/caret in sync with the selection.
            self.set_value(&id, new_value);
            self.emit(&id, "click");
            if changed {
                self.emit(&id, "change");
            }
        }
        self.invalidate();
        true
    }

    pub fn set_checked(&mut self, id: &str, checked: bool) {
        if let Some(pos) = self.index_of(id) {
            if self.is_radio(pos) {
                if checked {
                    self.check_radio(pos);
                } else {
                    self.controls[pos].checked = false;
                    self.controls[pos].value = 0;
                }
                return;
            }
            self.controls[pos].checked = checked;
            self.controls[pos].value = i32::from(checked);
        }
    }

    pub fn set_value(&mut self, id: &str, value: i32) {
        if let Some(pos) = self.index_of(id) {
            if self.controls[pos].kind == ControlKind::UpDown {
                let c = &mut self.controls[pos];
                let (lo, hi) = (c.min.min(c.max), c.min.max(c.max));
                c.value = value.clamp(lo, hi);
                let (value, buddy) = (c.value, c.buddy.clone());
                if let Some(b) = buddy {
                    self.set_text(&b, &value.to_string());
                }
                self.invalidate();
                return;
            }
            // AHK v2: `Radio.Value := 1` marca el boton **y desmarca el resto
            // del grupo**; `CheckBox.Value` es solo su estado marcado.
            if self.is_radio(pos) {
                if value != 0 {
                    self.check_radio(pos);
                } else {
                    self.controls[pos].checked = false;
                    self.controls[pos].value = 0;
                }
                return;
            }
            if self.controls[pos].kind == ControlKind::Sidebar {
                let index = value.max(0) as usize;
                self.controls[pos].sidebar_selected = if index == 0
                    || index > self.controls[pos].sidebar_items.len()
                {
                    usize::MAX
                } else {
                    index - 1
                };
                self.controls[pos].sidebar_ensure_visible();
                self.relayout_sidebars();
                self.invalidate();
                return;
            }
            if matches!(
                self.controls[pos].kind,
                ControlKind::CheckBox | ControlKind::Toggle
            ) {
                self.controls[pos].checked = value != 0;
                self.controls[pos].value = i32::from(value != 0);
                return;
            }
            if self.controls[pos].kind == ControlKind::Tab {
                let count = self.controls[pos].tabs.len().max(1) as i32;
                let clamped = value.clamp(1, count);
                let c = &mut self.controls[pos];
                c.value = clamped;
                c.active = (clamped - 1) as usize;
                self.invalidate();
                return;
            }
            let c = &mut self.controls[pos];
            c.value = value;
            // List controls use a 1-based selection; keep it in range and
            // scroll it into view (AHK v2 `LB.Value := n` / `LV.Value := n`).
            if c.kind.is_combo() {
                c.value = c.value.clamp(0, c.row_count() as i32);
                c.ensure_selected_visible();
                // `ComboBox.Text` / `DropDownList.Text` siguen a la seleccion.
                if let Some(text) = c.items.get(c.value.max(1) as usize - 1).cloned() {
                    c.text = text;
                    c.cursor = c.text.chars().count();
                    c.sel_anchor = c.cursor;
                }
            } else if matches!(c.kind, ControlKind::ListBox | ControlKind::ListView) {
                c.value = c.value.clamp(0, c.row_count() as i32);
                c.ensure_selected_visible();
            }
            // AHK v2 `Tab.Value := n` selecciona la pestana n (1-based).
            if c.kind == ControlKind::Tab && !c.tabs.is_empty() {
                let last = c.tabs.len() - 1;
                c.active = (value.max(1) as usize - 1).min(last);
            }
        }
    }

    pub fn set_items(&mut self, id: &str, items: Vec<String>) {
        if let Some(pos) = self.index_of(id) {
            let c = &mut self.controls[pos];
            if c.kind == ControlKind::Tab {
                c.tabs = items;
                c.active = c.active.min(c.tabs.len().saturating_sub(1));
            } else {
                c.items = items;
                c.clamp_scroll();
            }
        }
    }

    /// Descarta los colores **fijos** del `ListView` y conserva los simbólicos
    /// (P-35). Se llama al cargar una skin: los fijos se eligieron para el tema
    /// anterior, los simbólicos se resuelven contra el nuevo. Devuelve `true`
    /// si cambió algo (para repintar).
    pub fn keep_symbolic_colors(&mut self) -> bool {
        let mut changed = false;
        for ctl in self.controls.iter_mut() {
            let mut clean = |cc: &mut Option<CellColors>| {
                if let Some(c) = *cc {
                    let keep = c.keep_symbolic();
                    if keep != c {
                        changed = true;
                    }
                    *cc = if keep.is_empty() { None } else { Some(keep) };
                }
            };
            for row in ctl.row_colors.iter_mut() {
                clean(row);
            }
            for cols in ctl.cell_colors.iter_mut() {
                for cell in cols.iter_mut() {
                    clean(cell);
                }
            }
            for col in ctl.col_colors.iter_mut() {
                clean(col);
            }
        }
        changed
    }

    /// Apply a `ListBox` / `ListView` action and produce its AHK v2 result.
    /// `value` is the 1-based selected row (0 = none) for both controls.
    /// Operaciones de `TreeView`. Igual que `list_action`: todo pasa por aquí
    /// para que el intérprete no tenga que duplicar el árbol.
    pub fn tree_action(&mut self, id: &str, action: &TreeAction) -> TreeReply {
        let Some(pos) = self.index_of(id) else {
            return TreeReply::Num(0);
        };
        if self.controls[pos].kind != ControlKind::TreeView {
            return TreeReply::Num(0);
        }
        let next_id = |c: &Control| c.nodes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        match action {
            TreeAction::Add {
                parent,
                text,
                options,
            } => {
                let new_id = next_id(&self.controls[pos]);
                let parent = if *parent == 0 { None } else { Some(*parent) };
                let expanded = !options.to_ascii_lowercase().contains("collapsed");
                // `Expand` abre también a los padres, o el nodo nuevo nacería
                // escondido dentro de una rama cerrada.
                if options.to_ascii_lowercase().contains("expand") {
                    let mut cur = parent;
                    while let Some(p) = cur {
                        if let Some(n) = self.controls[pos].nodes.iter_mut().find(|n| n.id == p) {
                            n.expanded = true;
                            cur = n.parent;
                        } else {
                            break;
                        }
                    }
                }
                self.controls[pos].nodes.push(TreeNode {
                    id: new_id,
                    parent,
                    text: text.clone(),
                    expanded,
                });
                TreeReply::Id(new_id)
            }
            TreeAction::Delete(node) => {
                // Borrar un nodo se lleva a sus descendientes: si no, quedarían
                // huérfanos apuntando a un padre que ya no existe.
                let mut doomed = vec![*node];
                let mut i = 0;
                while i < doomed.len() {
                    let parent = doomed[i];
                    for n in &self.controls[pos].nodes {
                        if n.parent == Some(parent) && !doomed.contains(&n.id) {
                            doomed.push(n.id);
                        }
                    }
                    i += 1;
                }
                self.controls[pos].nodes.retain(|n| !doomed.contains(&n.id));
                if let Some(sel) = self.controls[pos].selected_node {
                    if doomed.contains(&sel) {
                        self.controls[pos].selected_node = None;
                    }
                }
                TreeReply::Ok
            }
            TreeAction::DeleteAll => {
                self.controls[pos].nodes.clear();
                self.controls[pos].selected_node = None;
                self.controls[pos].scroll = 0;
                TreeReply::Ok
            }
            TreeAction::Modify { id, text, options } => {
                let lower = options.to_ascii_lowercase();
                if let Some(n) = self.controls[pos].nodes.iter_mut().find(|n| n.id == *id) {
                    if let Some(t) = text {
                        n.text = t.clone();
                    }
                    if lower.contains("expand") {
                        n.expanded = true;
                    }
                    if lower.contains("collapse") {
                        n.expanded = false;
                    }
                }
                TreeReply::Ok
            }
            TreeAction::GetText(node) => TreeReply::Text(
                self.controls[pos]
                    .nodes
                    .iter()
                    .find(|n| n.id == *node)
                    .map(|n| n.text.clone())
                    .unwrap_or_default(),
            ),
            TreeAction::GetParent(node) => TreeReply::Num(
                self.controls[pos]
                    .nodes
                    .iter()
                    .find(|n| n.id == *node)
                    .and_then(|n| n.parent)
                    .unwrap_or(0),
            ),
            TreeAction::GetChild(node) => TreeReply::Num(
                self.controls[pos]
                    .nodes
                    .iter()
                    .find(|n| n.parent == Some(*node))
                    .map(|n| n.id)
                    .unwrap_or(0),
            ),
            TreeAction::GetPrev(node) => {
                let nodes = &self.controls[pos].nodes;
                let at = nodes.iter().position(|n| n.id == *node);
                let before = at.and_then(|at| nodes[..at].iter().rev().find(|n| n.parent == nodes[at].parent));
                TreeReply::Id(before.map_or(0, |n| n.id))
            }
            TreeAction::GetNext(node) => {
                // Siguiente hermano (mismo padre) o 0 si es el último.
                let parent = self.controls[pos]
                    .nodes
                    .iter()
                    .find(|n| n.id == *node)
                    .and_then(|n| n.parent);
                let mut seen = false;
                let mut next = 0;
                for n in &self.controls[pos].nodes {
                    if n.id == *node {
                        seen = true;
                        continue;
                    }
                    if seen && n.parent == parent {
                        next = n.id;
                        break;
                    }
                }
                TreeReply::Num(next)
            }
            TreeAction::GetCount => TreeReply::Num(self.controls[pos].nodes.len() as u32),
            TreeAction::SetSelected(node) => {
                let exists = self.controls[pos].nodes.iter().any(|n| n.id == *node);
                self.controls[pos].selected_node = if exists && *node != 0 {
                    Some(*node)
                } else {
                    None
                };
                if exists && *node != 0 {
                    let mut parent = self.controls[pos]
                        .nodes
                        .iter()
                        .find(|candidate| candidate.id == *node)
                        .and_then(|candidate| candidate.parent);
                    while let Some(parent_id) = parent {
                        if let Some(ancestor) = self.controls[pos]
                            .nodes
                            .iter_mut()
                            .find(|candidate| candidate.id == parent_id)
                        {
                            parent = ancestor.parent;
                            ancestor.expanded = true;
                        } else {
                            break;
                        }
                    }
                    let rows = visible_tree_rows(&self.controls[pos]);
                    let visible = (self.controls[pos].h / LIST_ROW_H).max(1) as usize;
                    if let Some(row) = rows
                        .iter()
                        .position(|(index, _)| self.controls[pos].nodes[*index].id == *node)
                    {
                        let scroll = self.controls[pos].scroll;
                        if row < scroll {
                            self.controls[pos].scroll = row;
                        } else if row >= scroll + visible {
                            self.controls[pos].scroll = row + 1 - visible;
                        }
                    }
                }
                TreeReply::Ok
            }
            TreeAction::GetSelected => {
                TreeReply::Num(self.controls[pos].selected_node.unwrap_or(0))
            }
            TreeAction::Expand(node, open) => {
                if let Some(n) = self.controls[pos].nodes.iter_mut().find(|n| n.id == *node) {
                    n.expanded = *open;
                }
                TreeReply::Ok
            }
        }
    }

    pub fn list_action(&mut self, id: &str, action: &ListAction) -> ListReply {
        let Some(pos) = self.index_of(id) else {
            return ListReply::Number(0);
        };
        let kind = self.controls[pos].kind;
        let clicked_col = self.controls[pos].clicked_col;
        if !matches!(kind, ControlKind::ListBox | ControlKind::ListView) && !kind.is_combo() {
            return ListReply::Number(0);
        }
        let c = &mut self.controls[pos];
        c.sync_list_colors();
        let n = c.columns.len().max(1);
        let fit = |cells: &[String]| -> Vec<String> {
            let mut v: Vec<String> = cells.iter().take(n).cloned().collect();
            while v.len() < n {
                v.push(String::new());
            }
            v
        };
        let has_flag = |opts: &str, flag: &str| {
            opts.split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|t| t.eq_ignore_ascii_case(flag))
        };
        let reply = match action {
            // ---- ListBox -------------------------------------------------
            ListAction::SetItems(items) => {
                if kind == ControlKind::ListView {
                    c.columns = if items.is_empty() {
                        vec!["Columna 1".to_string()]
                    } else {
                        items.clone()
                    };
                    c.col_widths = vec![0; c.columns.len()];
                    c.col_align = vec![ColumnAlign::Left; c.columns.len()];
                    let cols = c.columns.len().max(1);
                    for row in c.grid.iter_mut() {
                        row.truncate(cols);
                        row.resize(cols, String::new());
                    }
                    ListReply::Number(c.columns.len() as i32)
                } else {
                    c.items = items.clone();
                    c.value = 0;
                    c.scroll = 0;
                    ListReply::Number(c.items.len() as i32)
                }
            }
            ListAction::AddItems(items) => {
                c.items.extend(items.iter().cloned());
                ListReply::Number(c.items.len() as i32)
            }
            ListAction::DeleteItem(row) => match row {
                None => {
                    let had = !c.items.is_empty();
                    c.items.clear();
                    c.value = 0;
                    c.scroll = 0;
                    ListReply::Number(had as i32)
                }
                Some(r) if *r >= 1 && *r <= c.items.len() => {
                    c.items.remove(r - 1);
                    if c.value == *r as i32 {
                        c.value = 0;
                    } else if c.value > *r as i32 {
                        c.value -= 1;
                    }
                    ListReply::Number(1)
                }
                Some(_) => ListReply::Number(0),
            },
            ListAction::ChooseIndex(index) => {
                let i = (*index).clamp(0, c.items.len() as i32);
                c.value = i;
                c.ensure_selected_visible();
                ListReply::Number(i)
            }
            ListAction::ChooseText(prefix) => {
                let found = c.items.iter().position(|s| {
                    s.to_ascii_lowercase()
                        .starts_with(&prefix.to_ascii_lowercase())
                });
                c.value = found.map(|i| i as i32 + 1).unwrap_or(0);
                c.ensure_selected_visible();
                ListReply::Number(c.value)
            }
            ListAction::ItemCount => ListReply::Number(c.items.len() as i32),
            ListAction::ItemText(row) => ListReply::Text(
                c.items
                    .get(row.saturating_sub(1))
                    .cloned()
                    .unwrap_or_default(),
            ),
            // ---- ListView ------------------------------------------------
            ListAction::SetColumns(cols) => {
                c.columns = if cols.is_empty() {
                    vec!["Columna 1".to_string()]
                } else {
                    cols.clone()
                };
                c.col_widths = vec![0; c.columns.len()];
                c.col_align = vec![ColumnAlign::Left; c.columns.len()];
                let count = c.columns.len().max(1);
                for row in c.grid.iter_mut() {
                    row.truncate(count);
                    row.resize(count, String::new());
                }
                ListReply::Number(c.columns.len() as i32)
            }
            ListAction::AddRow { options, cells } => {
                c.grid.push(fit(cells));
                c.row_colors.push(None);
                c.row_groups.push(group_flag(options).unwrap_or(false));
                c.cell_colors.push(vec![None; n]);
                if let Some(cc) = parse_row_color_options(options) {
                    assign_colors(c.row_colors.last_mut().unwrap(), cc);
                }
                let idx = c.grid.len() as i32;
                if has_flag(options, "Select")
                    || has_flag(options, "Focus")
                    || has_flag(options, "Vis")
                {
                    c.value = idx;
                    c.ensure_selected_visible();
                }
                ListReply::Number(idx)
            }
            ListAction::InsertRow {
                row,
                options,
                cells,
            } => {
                let at = (*row).clamp(1, c.grid.len() + 1) - 1;
                c.grid.insert(at, fit(cells));
                c.row_colors.insert(at, None);
                c.row_groups.insert(at, group_flag(options).unwrap_or(false));
                c.cell_colors.insert(at, vec![None; n]);
                if let Some(cc) = parse_row_color_options(options) {
                    assign_colors(&mut c.row_colors[at], cc);
                }
                if c.value > at as i32 {
                    c.value += 1;
                }
                if has_flag(options, "Select") || has_flag(options, "Focus") {
                    c.value = at as i32 + 1;
                    c.ensure_selected_visible();
                }
                ListReply::Number(at as i32 + 1)
            }
            ListAction::ModifyRow {
                row,
                options,
                cells,
            } => {
                if *row == 0 || *row > c.grid.len() {
                    return ListReply::Number(0);
                }
                for (i, text) in cells.iter().enumerate().take(n) {
                    if let Some(text) = text {
                        c.grid[*row - 1][i] = text.clone();
                    }
                }
                if let Some(cc) = parse_row_color_options(options) {
                    assign_colors(&mut c.row_colors[*row - 1], cc);
                }
                if let Some(on) = group_flag(options) {
                    c.row_groups[*row - 1] = on;
                }
                if has_flag(options, "Select") || has_flag(options, "Focus") {
                    c.value = *row as i32;
                    c.ensure_selected_visible();
                }
                ListReply::Number(*row as i32)
            }
            ListAction::DeleteRow(row) => match row {
                None => {
                    let had = !c.grid.is_empty();
                    c.grid.clear();
                    c.row_colors.clear();
                    c.row_groups.clear();
                    c.cell_colors.clear();
                    c.value = 0;
                    c.scroll = 0;
                    ListReply::Number(had as i32)
                }
                Some(r) if *r >= 1 && *r <= c.grid.len() => {
                    c.grid.remove(r - 1);
                    c.row_colors.remove(r - 1);
                    c.row_groups.remove(r - 1);
                    c.cell_colors.remove(r - 1);
                    if c.value == *r as i32 {
                        c.value = 0;
                    } else if c.value > *r as i32 {
                        c.value -= 1;
                    }
                    ListReply::Number(1)
                }
                Some(_) => ListReply::Number(0),
            },
            ListAction::AddCol {
                col,
                title,
                width,
                align,
            } => {
                let at = (*col).clamp(1, c.columns.len() + 1) - 1;
                c.columns.insert(at, title.clone());
                c.col_widths.insert(at.min(c.col_widths.len()), *width);
                c.col_align
                    .insert(at.min(c.col_align.len()), align.unwrap_or_default());
                c.col_colors.insert(at.min(c.col_colors.len()), None);
                // Estilo, letra y opciones siguen a su columna (antes quedaban
                // en el índice y pasaban a la columna nueva).
                if at < c.col_style.len() {
                    c.col_style.insert(at, ColumnStyle::Plain);
                }
                if at < c.col_font.len() {
                    c.col_font.insert(at, 0);
                }
                if at < c.col_extra.len() {
                    c.col_extra.insert(at, ColumnExtra::default());
                }
                for row in c.grid.iter_mut() {
                    row.insert(at, String::new());
                }
                // Keep per-cell colours attached to their original column.
                for row in c.cell_colors.iter_mut() {
                    row.insert(at.min(row.len()), None);
                }
                ListReply::Number(at as i32 + 1)
            }
            ListAction::DeleteCol(col) => {
                if *col == 0 || *col > c.columns.len() {
                    return ListReply::Number(0);
                }
                c.columns.remove(col - 1);
                if *col <= c.col_widths.len() {
                    c.col_widths.remove(col - 1);
                }
                if *col <= c.col_align.len() {
                    c.col_align.remove(col - 1);
                }
                if *col <= c.col_colors.len() {
                    c.col_colors.remove(col - 1);
                }
                if *col <= c.col_style.len() {
                    c.col_style.remove(col - 1);
                }
                if *col <= c.col_font.len() {
                    c.col_font.remove(col - 1);
                }
                if *col <= c.col_extra.len() {
                    c.col_extra.remove(col - 1);
                }
                for row in c.grid.iter_mut() {
                    if *col <= row.len() {
                        row.remove(col - 1);
                    }
                }
                for row in c.cell_colors.iter_mut() {
                    if *col <= row.len() {
                        row.remove(col - 1);
                    }
                }
                if c.columns.is_empty() {
                    c.columns.push("Columna 1".to_string());
                    c.col_widths.push(0);
                    c.col_align.push(ColumnAlign::Left);
                    c.col_colors.push(None);
                    for row in c.grid.iter_mut() {
                        row.push(String::new());
                    }
                    for row in c.cell_colors.iter_mut() {
                        row.push(None);
                    }
                }
                ListReply::Number(1)
            }
            ListAction::ModifyCol {
                col,
                title,
                width,
                align,
                style,
                font_size,
                extra,
            } => {
                if *col == 0 || *col > c.columns.len() {
                    return ListReply::Number(0);
                }
                if let Some(t) = title {
                    c.columns[col - 1] = t.clone();
                }
                if let Some(px) = width {
                    if *col > c.col_widths.len() {
                        c.col_widths.resize(*col, 0);
                    }
                    c.col_widths[col - 1] = (*px).max(0);
                }
                if let Some(a) = align {
                    if *col > c.col_align.len() {
                        c.col_align.resize(*col, ColumnAlign::Left);
                    }
                    c.col_align[col - 1] = *a;
                }
                if let Some(st) = style {
                    if *col > c.col_style.len() {
                        c.col_style.resize(*col, ColumnStyle::Plain);
                    }
                    c.col_style[col - 1] = *st;
                }
                if let Some(sz) = font_size {
                    if *col > c.col_font.len() {
                        c.col_font.resize(*col, 0);
                    }
                    c.col_font[col - 1] = (*sz).max(0);
                }
                if let Some(e) = extra {
                    if *col > c.col_extra.len() {
                        c.col_extra.resize(*col, ColumnExtra::default());
                    }
                    c.col_extra[col - 1] = *e;
                }
                ListReply::Number(*col as i32)
            }
            ListAction::SelectRow(row) => {
                c.value = (*row as i32).min(c.grid.len() as i32);
                c.ensure_selected_visible();
                ListReply::Number(c.value)
            }
            ListAction::EnsureVisible(row) => {
                if *row >= 1 {
                    c.ensure_row_visible(*row - 1);
                }
                ListReply::Number(c.scroll as i32)
            }
            ListAction::RowCount => ListReply::Number(c.grid.len() as i32),
            ListAction::ColumnCount => ListReply::Number(c.columns.len() as i32),
            ListAction::SelectedCount => {
                ListReply::Number((c.value > 0 && c.value as usize <= c.grid.len()) as i32)
            }
            ListAction::SelectedRow => ListReply::Number(c.value),
            ListAction::ClickedCol => ListReply::Number(clicked_col),
            ListAction::CellText { row, col } => ListReply::Text(if *row >= 1 && *col >= 1 {
                c.grid
                    .get(row - 1)
                    .and_then(|r| r.get(col - 1))
                    .cloned()
                    .unwrap_or_default()
            } else {
                String::new()
            }),
            // ---- ListView colours (AutoRustKey extension) ----------------
            ListAction::SetCellColor { rows, cols, colors } => {
                if kind != ControlKind::ListView {
                    return ListReply::Number(0);
                }
                let rs = parse_index_spec(rows, c.grid.len());
                let cs = parse_index_spec(cols, c.columns.len());
                let mut touched = 0;
                for r in rs {
                    for col in &cs {
                        assign_colors(&mut c.cell_colors[r - 1][*col - 1], *colors);
                        touched += 1;
                    }
                }
                ListReply::Number(touched)
            }
            ListAction::SetRowColor { rows, colors } => {
                if kind != ControlKind::ListView {
                    return ListReply::Number(0);
                }
                let rs = parse_index_spec(rows, c.grid.len());
                for r in &rs {
                    assign_colors(&mut c.row_colors[*r - 1], *colors);
                }
                ListReply::Number(rs.len() as i32)
            }
            ListAction::SetColumnColor { cols, colors } => {
                if kind != ControlKind::ListView {
                    return ListReply::Number(0);
                }
                let cs = parse_index_spec(cols, c.columns.len());
                for col in &cs {
                    assign_colors(&mut c.col_colors[*col - 1], *colors);
                }
                ListReply::Number(cs.len() as i32)
            }
            ListAction::ClearColors { target } => {
                let (rows_, cols_, cells_) = match target.trim().to_ascii_lowercase().as_str() {
                    "rows" | "row" | "filas" | "fila" => (true, false, false),
                    "columns" | "column" | "cols" | "columnas" => (false, true, false),
                    "cells" | "cell" | "celdas" | "celda" => (false, false, true),
                    // "" | "all" and anything unknown: reset everything.
                    _ => (true, true, true),
                };
                if rows_ {
                    c.row_colors.fill(None);
                }
                if cols_ {
                    c.col_colors.fill(None);
                }
                if cells_ {
                    for row in c.cell_colors.iter_mut() {
                        row.fill(None);
                    }
                }
                ListReply::Number(1)
            }
            ListAction::ColorIf {
                col,
                op,
                value,
                colors,
                scope,
            } => {
                if kind != ControlKind::ListView || *col == 0 || *col > c.columns.len() {
                    return ListReply::Number(0);
                }
                let matched: Vec<usize> = (0..c.grid.len())
                    .filter(|r| {
                        color_if_matches(
                            c.grid[*r].get(*col - 1).map(String::as_str).unwrap_or(""),
                            op,
                            value,
                        )
                    })
                    .collect();
                let scope = scope.trim().to_ascii_lowercase();
                if scope == "column" || scope == "columns" {
                    if !matched.is_empty() {
                        assign_colors(&mut c.col_colors[*col - 1], *colors);
                    }
                } else if scope == "cell" || scope == "cells" || scope == "celda" {
                    for r in &matched {
                        assign_colors(&mut c.cell_colors[*r][*col - 1], *colors);
                    }
                } else {
                    for r in &matched {
                        assign_colors(&mut c.row_colors[*r], *colors);
                    }
                }
                ListReply::Number(matched.len() as i32)
            }
            ListAction::GetCellColor { row, col } => {
                let effective =
                    if *row >= 1 && *col >= 1 && *row <= c.grid.len() && *col <= c.columns.len() {
                        c.effective_colors(*row - 1, *col - 1)
                    } else {
                        CellColors::default()
                    };
                ListReply::Text(effective.describe())
            }
        };
        c.sync_list_colors();
        c.clamp_scroll();
        // `DropDownList` / `ComboBox`: el texto visible sigue a la seleccion
        // despues de cualquier cambio en la lista (`Add`, `Delete`, `Choose`…).
        if c.kind.is_combo() {
            if c.value > 0 && (c.value as usize) <= c.items.len() {
                c.text = c.items[c.value as usize - 1].clone();
            } else if c.value == 0 && c.kind == ControlKind::DropDownList {
                c.text.clear();
            }
            c.cursor = c.text.chars().count();
            c.sel_anchor = c.cursor;
        }
        reply
    }

    /// Apply a sparse `GuiCtrl.Move` / `GuiCtrl.Opt` update on the GUI thread.
    /// Origin of a panel in client coordinates (`(0,0)` for normal controls).
    pub fn panel_origin(&self, panel: Option<&str>) -> (i32, i32) {
        panel
            .and_then(|pid| self.panels.iter().find(|p| p.id == pid))
            .map(|p| (p.x(), p.y()))
            .unwrap_or((0, 0))
    }

    /// Size an `Anchor=` baseline is measured against: the panel for its
    /// children, the client area for everything else.
    fn base_size_for(&self, panel: Option<&str>) -> (i32, i32) {
        match panel.and_then(|pid| self.panels.iter().find(|p| p.id == pid)) {
            Some(p) => (p.w(), p.h()),
            None => self.client_size(),
        }
    }

    pub fn update_control(&mut self, id: &str, u: ControlUpdate) {
        let Some(pos) = self.index_of(id) else {
            return;
        };
        if let Some(drag) = self.split_drag.as_mut().filter(|drag| drag.id == id) {
            drag.waiting = false;
            self.push_split();
        }
        let panel = self.controls[pos].panel.clone();
        let (bw, bh) = self.base_size_for(panel.as_deref());
        // `GuiCtrl.Move` speaks panel-relative coordinates inside a panel.
        let (ox, oy) = self.panel_origin(panel.as_deref());
        let c = &mut self.controls[pos];
        let mut moved = false;
        if let Some(v) = u.x {
            c.x = v + ox;
            moved = true;
        }
        if let Some(v) = u.y {
            c.y = v + oy;
            // Inside a sidebar's header or footer, `relayout_sidebars` starts here.
            c.clip_base_y = c.y;
            moved = true;
        }
        // A floating sidebar is re-placed from its offsets on every paint:
        // keep them in step so `Move` sticks.
        // shortcut: right-anchored floats keep offset-x, move them via `.arkui` if needed.
        if c.kind == ControlKind::Sidebar && c.sidebar_float {
            if u.y.is_some() {
                c.sidebar_offset_y = c.y;
            }
            if u.x.is_some() && !c.sidebar_right {
                c.sidebar_offset_x = c.x;
            }
        }
        if let Some(v) = u.w {
            // A size-event reflow sends the collapsed width from the `.arkui`;
            // `expanded: true` must not be pulled back to that width.
            let width = if c.sidebar_always_expanded && c.sidebar_expanded_w > 0 {
                c.sidebar_expanded_w
            } else {
                v
            };
            c.w = width.max(1);
            if c.sidebar_always_expanded {
                c.sidebar_target_w = c.w;
            }
            moved = true;
        }
        if let Some(v) = u.h {
            c.h = v.max(1);
            moved = true;
        }
        if let Some(v) = u.anchor {
            c.anchor = v;
            // A new anchor set takes the current box as the reference.
            c.capture_base(bw, bh);
        }
        if let Some(v) = u.stretch_cols {
            c.stretch_cols = v;
        }
        if let Some(v) = &u.class {
            let v = v.trim();
            c.class = (!v.is_empty()).then(|| v.to_string());
        }
        if moved {
            // `Move`/`Opt` re-baseline so a later resize grows from here.
            c.capture_base(bw, bh);
        }
        if let Some(v) = u.rows {
            c.rows = v.max(0);
        }
        if let Some(v) = u.read_only {
            c.read_only = v;
        }
        if let Some(v) = u.no_header {
            c.no_header = v;
        }
        if let Some(v) = u.enter_next {
            c.enter_next = v;
        }
        if let Some(v) = u.selected_on_entry {
            c.selected_on_entry = v;
        }
        if let Some(v) = u.wrap {
            c.wrap = v;
        }
        if let Some(v) = u.right {
            c.right = v;
        }
        if let Some(v) = u.checked {
            c.checked = v;
        }
        if let Some(v) = u.tab_stop {
            c.tab_stop = v;
        }
        if let Some(v) = u.visible {
            c.visible = v;
            if !v {
                c.hovered = false;
                c.pressed = false;
                c.focused = false;
            }
        }
        if let Some(v) = u.enabled {
            c.enabled = v;
            if !v {
                c.hovered = false;
                c.pressed = false;
                c.focused = false;
            }
        }
    }

    /// Replace or detach the menu bar. Native handles never leave the GUI thread.
    pub fn set_menu_bar(&mut self, model: Option<menu::MenuModel>) -> bool {
        if self.hwnd.is_null() {
            return false;
        }
        if self.has_custom_title_bar() {
            // ARK chrome draws the root labels inline in its title bar and
            // opens each submenu as a popup. No native menu row is attached.
            if let Some(ref model) = model {
                let Some(probe) = model.build_bar() else {
                    return false;
                };
                menu::discard(probe);
            }
            self.menu_model = model;
            self.invalidate();
            return true;
        }
        let new_menu = match model.as_ref() {
            Some(model) => match model.build_bar() {
                Some(menu) => menu,
                None => return false,
            },
            None => std::ptr::null_mut(),
        };
        let old_menu = self.menu_bar;
        // SetMenu/DrawMenuBar/SetWindowPos can synchronously send WM_SIZE.
        // Save the requested client size and publish menu presence first.
        let (cw, ch) = (self.width, self.height);
        self.menu_bar = new_menu;
        self.menu_model = model;
        unsafe {
            if SetMenu(self.hwnd, new_menu) == 0 {
                self.menu_bar = old_menu;
                if !new_menu.is_null() {
                    menu::discard(new_menu);
                }
                return false;
            }
            if DrawMenuBar(self.hwnd) == 0 || !self.position_window(None, None, Some(cw), Some(ch))
            {
                if SetMenu(self.hwnd, old_menu) != 0 {
                    self.menu_bar = old_menu;
                    DrawMenuBar(self.hwnd);
                    self.position_window(None, None, Some(cw), Some(ch));
                    if !new_menu.is_null() {
                        menu::discard(new_menu);
                    }
                } else {
                    // A failed rollback must not destroy a still-attached menu.
                    // Windows owns the new root; the old root is now detached.
                    if !old_menu.is_null() {
                        menu::discard(old_menu);
                    }
                }
                return false;
            }
            // SetMenu does not destroy the root it detaches (or its submenus).
            if !old_menu.is_null() {
                menu::discard(old_menu);
            }
        }
        true
    }

    /// AHK v2 `Gui.Move`: screen X/Y plus client-area W/H. Omitted values keep
    /// the current ones. `width`/`height` stay in sync so repaints use the
    /// right surface size.
    pub fn move_window(&mut self, x: Option<i32>, y: Option<i32>, w: Option<i32>, h: Option<i32>) {
        self.position_window(x, y, w, h);
    }

    fn position_window(
        &mut self,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<i32>,
        h: Option<i32>,
    ) -> bool {
        if self.hwnd.is_null() {
            return false;
        }
        let mut outer = RECT::default();
        unsafe {
            if GetWindowRect(self.hwnd, &mut outer) == 0 {
                return false;
            }
        }
        let px = x.unwrap_or(outer.left);
        let py = y.unwrap_or(outer.top);
        let cw = w.unwrap_or(self.width).max(1);
        let ch = h.unwrap_or(self.height).max(1);
        let title_bar_height = custom_title_bar_height(self.caption, self.native_title_bar);
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: cw,
            bottom: ch,
        };
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as DWORD;
            let ex_style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as DWORD;
            if AdjustWindowRectEx(
                &mut frame,
                style,
                (!self.menu_bar.is_null()) as BOOL,
                ex_style,
            ) == 0
            {
                return false;
            }
            frame.bottom += title_bar_height;
            if SetWindowPos(
                self.hwnd,
                std::ptr::null_mut(),
                px,
                py,
                frame.right - frame.left,
                frame.bottom - frame.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) == 0
            {
                return false;
            }
            // AdjustWindowRectEx assumes one menu row; measure to account for
            // wrapped (or empty) bars without changing the requested client box.
            let mut client = RECT::default();
            if GetClientRect(self.hwnd, &mut client) == 0 {
                return false;
            }
            let dx = cw - (client.right - client.left);
            let dy = ch + title_bar_height - (client.bottom - client.top);
            if dx != 0 || dy != 0 {
                if GetWindowRect(self.hwnd, &mut outer) == 0
                    || SetWindowPos(
                        self.hwnd,
                        std::ptr::null_mut(),
                        0,
                        0,
                        outer.right - outer.left + dx,
                        outer.bottom - outer.top + dy,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    ) == 0
                    || GetClientRect(self.hwnd, &mut client) == 0
                    || client.right - client.left != cw
                    || client.bottom - client.top != ch + title_bar_height
                {
                    return false;
                }
            }
        }
        self.width = cw;
        self.height = ch;
        true
    }

    /// `Gui.Show(Options)`: primero la caja (como `Move`), luego el centrado y
    /// por último el estado de la ventana. El orden importa: centrar antes de
    /// redimensionar dejaría la ventana descentrada.
    pub fn show_window(
        &mut self,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<i32>,
        h: Option<i32>,
        center: bool,
        no_activate: bool,
        state: u8,
    ) {
        if x.is_some() || y.is_some() || w.is_some() || h.is_some() {
            self.move_window(x, y, w, h);
        }
        if center && !self.hwnd.is_null() {
            let mut outer = RECT::default();
            if unsafe { GetWindowRect(self.hwnd, &mut outer) } != 0 {
                let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
                let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
                let win_w = outer.right - outer.left;
                let win_h = outer.bottom - outer.top;
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        std::ptr::null_mut(),
                        (sw - win_w) / 2,
                        (sh - win_h) / 2,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
        if self.hwnd.is_null() {
            return;
        }
        let cmd = match state {
            1 => SW_SHOWMAXIMIZED,
            2 => SW_SHOWMINIMIZED,
            3 => SW_RESTORE,
            4 => SW_HIDE,
            _ if no_activate => SW_SHOWNOACTIVATE,
            _ => SW_SHOW,
        };
        unsafe { ShowWindow(self.hwnd, cmd) };
        // AHK's `Show` activates; Windows' focus lock would otherwise leave the
        // keyboard in the previous window until the user clicks.
        if !no_activate && matches!(state, 0 | 1 | 3) {
            unsafe { ark_win::force_foreground(self.hwnd) };
            // AHK v2: showing a window focuses its first tab-stop control, so
            // typing works without a click.
            if self.focus_id.is_none() {
                self.focus_next(false);
                self.invalidate();
            }
        }
    }

    /// Selection state for the script-side `GuiCtrl` properties. A missing or
    /// non-Edit control yields an empty, zero-length selection.
    fn selection_of(&self, id: &str) -> SelectionInfo {
        let Some(c) = self.controls.iter().find(|c| c.id == id) else {
            return SelectionInfo::default();
        };
        if c.kind != ControlKind::Edit {
            return SelectionInfo::default();
        }
        let (start, end) = c.selection();
        SelectionInfo {
            start,
            end,
            text: c.selection_text(),
        }
    }

    fn text_of(&self, id: &str) -> String {
        let Some(c) = self.controls.iter().find(|c| c.id == id) else {
            return String::new();
        };
        match c.kind {
            // `value` is the 1-based selection for both list controls.
            ControlKind::ListBox | ControlKind::ListView => {
                if c.value > 0 {
                    let row = c.value as usize - 1;
                    match c.kind {
                        ControlKind::ListView => c
                            .grid
                            .get(row)
                            .and_then(|r| r.first())
                            .cloned()
                            .unwrap_or_default(),
                        _ => c.items.get(row).cloned().unwrap_or_default(),
                    }
                } else {
                    String::new()
                }
            }
            ControlKind::Tab => c.tabs.get(c.active).cloned().unwrap_or_default(),
            ControlKind::Progress | ControlKind::Slider => c.value.to_string(),
            ControlKind::CheckBox | ControlKind::Toggle | ControlKind::RadioButton => c.text.clone(),
            // `ComboBox.Text` es lo que se ha escrito; `DropDownList.Text` es
            // siempre la opcion elegida (no es editable).
            ControlKind::ComboBox => c.text.clone(),
            ControlKind::DropDownList => {
                if c.value <= 0 {
                    String::new()
                } else {
                    c.items
                        .get(c.value as usize - 1)
                        .cloned()
                        .unwrap_or_default()
                }
            }
            ControlKind::Sidebar => c
                .sidebar_items
                .get(c.sidebar_selected)
                .map(|item| item.text.clone())
                .unwrap_or_default(),
            _ => c.text.clone(),
        }
    }

    fn value_of(&self, id: &str) -> i32 {
        let Some(c) = self.controls.iter().find(|c| c.id == id) else {
            return 0;
        };
        match c.kind {
            ControlKind::CheckBox | ControlKind::Toggle | ControlKind::RadioButton => {
                c.checked as i32
            }
            // Like Win32: the number is whatever the buddy says now (it may
            // have been typed), kept inside the range.
            ControlKind::UpDown => {
                let typed = c.buddy.as_ref().and_then(|b| {
                    let t = self.controls.iter().find(|o| &o.id == b)?.text.trim().replace(',', "");
                    t.parse::<i32>().ok()
                });
                typed
                    .unwrap_or(c.value)
                    .clamp(c.min.min(c.max), c.min.max(c.max))
            }
            ControlKind::Sidebar => {
                if c.sidebar_selected == usize::MAX {
                    0
                } else {
                    c.sidebar_selected as i32 + 1
                }
            }
            // AHK v2: `Tab.Value` es el indice (1-based) de la pestana activa.
            ControlKind::Tab => c.active as i32 + 1,
            _ => c.value,
        }
    }

    fn resolve(&self, ctl: &Control) -> Resolved {
        let mut st = default_style(&self.theme, ctl);
        let mut matches: Vec<&SkinRule> = self
            .skin
            .rules
            .iter()
            .filter(|r| r.matches(ctl) && r.state_matches(ctl))
            .collect();
        matches.sort_by_key(|r| (r.specificity(), r.order));
        for rule in &matches {
            st.apply(&rule.props);
        }
        if let Some(rule) = &ctl.rule {
            if rule.state_matches(ctl) {
                st.apply(&rule.props);
            }
        }
        st.apply(&ctl.style);
        if let Some(r) = self.radius_override {
            if ctl.kind != ControlKind::Window {
                st.radius = r.max(0);
            }
        }

        // Auto hover/pressed feedback when the skin does not define it.
        let has_hover_rule = matches.iter().any(|r| r.state.as_deref() == Some("hover"));
        let has_pressed_rule = matches
            .iter()
            .any(|r| r.state.as_deref() == Some("pressed"));
        if ctl.kind == ControlKind::Button {
            if ctl.pressed && !has_pressed_rule {
                if let Some(bg) = st.bg {
                    st.bg = Some(darken(bg, 0.10));
                    st.bg_start = st.bg_start.map(|c| darken(c, 0.10));
                    st.bg_end = st.bg_end.map(|c| darken(c, 0.10));
                }
            } else if ctl.hovered && !has_hover_rule {
                if let Some(bg) = st.bg {
                    st.bg = Some(lighten(bg, 0.10));
                    st.bg_start = st.bg_start.map(|c| lighten(c, 0.10));
                    st.bg_end = st.bg_end.map(|c| lighten(c, 0.10));
                }
            }
        }
        // Keep the default button label readable on light backgrounds. A
        // theme's accent foreground is intended for accent-colored controls;
        // on the light theme it is white, which disappears on pale buttons.
        if ctl.kind == ControlKind::Button && st.fg == self.theme.fg {
            if let Some(bg) = st.bg {
                if is_light(bg) {
                    st.fg = self.theme.fg;
                }
            }
        }
        // AHK v2 `Disabled`: fade the whole control towards the window bg.
        // Doing it here (after skin + inline style) keeps the skin pipeline
        // intact and applies to every ControlKind uniformly.
        if !ctl.enabled {
            let bg = self.theme.bg;
            st.fg = st.disabled_fg.unwrap_or_else(|| blend(st.fg, bg, 0.60));
            st.muted = blend(st.muted, bg, 0.60);
            st.bg = if let Some(c) = st.disabled_bg {
                Some(c)
            } else {
                st.bg.map(|c| blend(c, bg, 0.35))
            };
            st.bg_start = st.bg_start.map(|c| blend(c, bg, 0.35));
            st.bg_end = st.bg_end.map(|c| blend(c, bg, 0.35));
            st.border = st.border.map(|c| blend(c, bg, 0.50));
            st.accent = st
                .disabled_accent
                .unwrap_or_else(|| blend(st.accent, bg, 0.50));
            st.shadow = false;
        }
        st
    }

    fn draw(&self, g: &Graphics, cache: &mut RenderCache, w: i32, h: i32) {
        // Window background.
        let win = Control::new(ControlKind::Window, "__window", "", 0, 0, w, h);
        let ws = self.resolve(&win);
        fill_box(g, 0.0, 0.0, w as f32, h as f32, 0.0, &ws);
        g.draw_line(0.0, 0.5, w as f32, 0.5, 1.0, with_alpha(0xFFFF_FFFF, 14));

        if let Some((x, y, grid_w, grid_h, step)) = self.design_grid {
            let step = step.max(1);
            let grid_color = with_alpha(ws.muted, 55);
            let right = x.saturating_add(grid_w.max(0));
            let bottom = y.saturating_add(grid_h.max(0));
            let mut gx = x;
            while gx <= right {
                g.draw_line(
                    gx as f32,
                    y as f32,
                    gx as f32,
                    bottom as f32,
                    1.0,
                    grid_color,
                );
                gx = gx.saturating_add(step);
            }
            let mut gy = y;
            while gy <= bottom {
                g.draw_line(
                    x as f32,
                    gy as f32,
                    right as f32,
                    gy as f32,
                    1.0,
                    grid_color,
                );
                gy = gy.saturating_add(step);
            }
        }

        for ctl in &self.controls {
            // An expanded sidebar is an overlay: paint it after the content so
            // its labels are not covered by the controls it overlaps.
            let overlay_sidebar = ctl.kind == ControlKind::Sidebar
                && (ctl.sidebar_always_expanded || ctl.w > ctl.sidebar_collapsed_w.max(1));
            let clipped_by_overlay = self.clipped_by_expanded_sidebar(ctl);
            if ctl.panel.is_none()
                && !overlay_sidebar
                && !clipped_by_overlay
                && self.sidebar_child_visible(ctl)
            {
                self.draw_control_clipped(g, cache, ctl);
            }
        }

        if let Some((x, y, width, height)) = self.design_selection {
            let left = x as f32;
            let top = y as f32;
            let right = (x + width) as f32;
            let bottom = (y + height) as f32;
            let color = ws.accent;
            g.draw_line(left, top, right, top, 2.0, color);
            g.draw_line(right, top, right, bottom, 2.0, color);
            g.draw_line(right, bottom, left, bottom, 2.0, color);
            g.draw_line(left, bottom, left, top, 2.0, color);
            let handle = 8.0;
            g.draw_line(right - handle, bottom - handle, right, bottom, 2.0, color);
            g.draw_line(right - handle, bottom, right, bottom - handle, 2.0, color);
        }

        // An expanded sidebar is an overlay over the content, but below the
        // panels: a modal panel must cover it too.
        for ctl in &self.controls {
            if ctl.kind == ControlKind::Sidebar
                && ctl.visible
                && !ctl.panel_hidden
                && (ctl.sidebar_always_expanded || ctl.w > ctl.sidebar_collapsed_w.max(1))
            {
                self.draw_control_clipped(g, cache, ctl);
                for child in &self.controls {
                    if child.clip_parent.as_deref() == Some(ctl.id.as_str())
                        && self.sidebar_child_visible(child)
                    {
                        self.draw_control_clipped(g, cache, child);
                    }
                }
            }
        }

        // Globo de la `sidebar` angosta (`tooltip-background`): nombre y
        // contador del ítem bajo el mouse, a la derecha de la barra.
        for ctl in &self.controls {
            if ctl.kind == ControlKind::Sidebar && ctl.visible && !ctl.panel_hidden && ctl.hovered {
                self.draw_sidebar_tooltip(g, cache, ctl);
            }
        }

        // Internal panels float above the window content, in creation order.
        for (index, p) in self.panels.iter().enumerate() {
            if !p.visible {
                continue;
            }
            let (px, py, pw, ph) = p.rect();
            let mut st = self.resolve(&p.geom);
            let area = self.panel_area(index);
            let away = |c: RECT| {
                area.right <= c.left || area.left >= c.right || area.bottom <= c.top || area.top >= c.bottom
            };
            if st.ext.backdrop.is_none() && self.paint_clip.is_some_and(away) {
                continue;
            }
            // `backdrop`: velo sobre toda la ventana detrás del panel (modal).
            if let Some(veil) = st.ext.backdrop {
                g.fill_rect(0.0, 0.0, w as f32, h as f32, veil);
            }
            if let Some(r) = p.radius {
                st.radius = r.max(0);
            }
            // `transform` / `opacity` / `animation` mueven el panel entero.
            let look = self.panel_look(p);
            if let Some((_, matrix)) = look {
                g.push_transform(&matrix.map_or(Vec::new(), |m| vec![m]));
            }
            let mut body = || {
            let r = st.radius as f32;
            if st.shadow && st.shadow_blur > 0 {
                g.shadow_round_rect(
                    px as f32,
                    py as f32,
                    pw as f32,
                    ph as f32,
                    r,
                    st.shadow_blur,
                    st.shadow_dy,
                    st.shadow_color,
                );
            }
            fill_box(g, px as f32, py as f32, pw as f32, ph as f32, r, &st);
            stroke_box(g, px as f32, py as f32, pw as f32, ph as f32, r, &st);
            // Clip the children to the card: a control that pokes out of the
            // panel is cut instead of painting over the rest of the window.
            g.clip_rect(px as f32, py as f32, pw as f32, ph as f32);
            for ctl in &self.controls {
                if ctl.panel.as_deref() == Some(p.id.as_str()) {
                    self.draw_control(g, cache, ctl);
                }
            }
            g.reset_clip();
            };
            match look {
                Some((opacity, _)) if opacity <= 0.0 => {}
                Some((opacity, _)) if opacity < 1.0 => g.with_opacity(area, opacity, body),
                _ => body(),
            }
            if look.is_some() {
                g.reset_clip();
            }
        }

        // Unfolded `DropDownList` / `ComboBox` lists paint last: they float
        // above panels and above every other control, like a Win32 combo box.
        for ctl in &self.controls {
            if ctl.dropdown_open && ctl.visible && !ctl.panel_hidden {
                self.draw_dropdown(g, cache, ctl, h);
            }
        }
        self.draw_tip(g, cache, w);
    }

    fn draw_sidebar_tooltip(&self, g: &Graphics, cache: &mut RenderCache, ctl: &Control) {
        let st = self.resolve(ctl);
        let Some(bg) = st.ext.tooltip_bg else { return };
        let expanded = ctl.sidebar_always_expanded || ctl.w > ctl.sidebar_collapsed_w.max(1);
        let Some(item) = ctl.sidebar_items.get(ctl.sidebar_hover) else { return };
        if expanded || item.section || item.divider || item.text.is_empty() {
            return;
        }
        let Some((top, row_h)) = ctl.sidebar_row_rect(ctl.sidebar_hover) else { return };
        let mut tst = st.clone();
        tst.font_size = 13;
        tst.font_bold = true;
        let font = get_font(cache, &tst.font_family, tst.font_size, true);
        if font.is_null() {
            return;
        }
        let badge = item.badge.trim_start_matches('*');
        let mut bst = tst.clone();
        bst.font_size = 11;
        let bfont = get_font(cache, &bst.font_family, bst.font_size, true);
        let tw = g.measure_text_exact(&item.text, font);
        let bw = if badge.is_empty() || bfont.is_null() { 0.0 } else { g.measure_text_exact(badge, bfont) + 14.0 };
        let (pad, gap, h) = (12.0, 8.0, 30.0);
        let w = pad * 2.0 + tw + if bw > 0.0 { gap + bw } else { 0.0 };
        let x = (ctl.x + ctl.w) as f32 + 10.0;
        let cy = top as f32 + row_h as f32 * 0.5;
        let y = cy - h * 0.5;
        g.shadow_round_rect(x, y, w, h, 8.0, 18, 6, 0x4000_0000);
        g.fill_round_rect(x, y, w, h, 8.0, bg);
        g.fill_polygon(&[(x - 5.0, cy), (x + 1.0, cy - 6.0), (x + 1.0, cy + 6.0)], bg);
        let fg = st.ext.tooltip_fg.unwrap_or(0xFFF4_F4F2);
        draw_text(g, cache, &item.text, x + pad, y, tw + 2.0, h, &tst, fg, HAlign::Left, VAlign::Middle);
        if bw > 0.0 {
            let bx = x + pad + tw + gap;
            let bh = 18.0;
            g.fill_round_rect(bx, cy - bh * 0.5, bw, bh, bh * 0.5, st.ext.badge_bg.unwrap_or(with_alpha(fg, 40)));
            draw_text(g, cache, badge, bx, cy - bh * 0.5, bw, bh, &bst, st.ext.badge_fg.unwrap_or(fg), HAlign::Center, VAlign::Middle);
        }
    }

    /// Header/footer children follow the sidebar state: open shows everything;
    /// collapsed shows only the first picture/icon of that region. A region
    /// without a picture renders nothing when collapsed.
    fn sidebar_child_visible(&self, control: &Control) -> bool {
        let Some(parent_id) = &control.clip_parent else {
            return true;
        };
        let Some(parent) = self.controls.iter().find(|c| &c.id == parent_id) else {
            return true;
        };
        if parent.kind != ControlKind::Sidebar {
            return true;
        }
        if parent.sidebar_always_expanded || parent.w > parent.sidebar_collapsed_w.max(1) {
            return true;
        }
        let part = control.clip_part.as_deref();
        let first_picture = self.controls.iter().find(|c| {
            c.clip_parent.as_deref() == Some(parent_id.as_str())
                && c.clip_part.as_deref() == part
                && c.kind == ControlKind::Picture
        });
        first_picture.is_some_and(|picture| picture.id == control.id)
    }

    fn clipped_by_expanded_sidebar(&self, control: &Control) -> bool {
        let Some(parent_id) = &control.clip_parent else {
            return false;
        };
        self.controls.iter().any(|parent| {
            &parent.id == parent_id
                && parent.kind == ControlKind::Sidebar
                && (parent.sidebar_always_expanded || parent.w > parent.sidebar_collapsed_w.max(1))
        })
    }

    /// The unfolded list of a `DropDownList` / `ComboBox`, drawn as an opaque
    /// floating card so the window content behind it does not bleed through.
    fn draw_dropdown(&self, g: &Graphics, cache: &mut RenderCache, ctl: &Control, client_h: i32) {
        let (dx, dy, dw, dh) = ctl.dropdown_rect(client_h);
        let st = self.dropdown_style(ctl);
        let r = st.radius as f32;
        if st.shadow && st.shadow_blur > 0 {
            g.shadow_round_rect(
                dx as f32,
                dy as f32,
                dw as f32,
                dh as f32,
                r,
                st.shadow_blur,
                st.shadow_dy,
                st.shadow_color,
            );
        }
        fill_box(g, dx as f32, dy as f32, dw as f32, dh as f32, r, &st);
        stroke_box(g, dx as f32, dy as f32, dw as f32, dh as f32, r, &st);

        if ctl.time_only() {
            self.draw_time_picker(
                g, cache, &st, ctl.stamp, dx as f32, dy as f32, dw as f32, dh as f32,
            );
            return;
        }
        // `DateTime`: el desplegable es un calendario, no una lista.
        if ctl.kind == ControlKind::DateTime {
            let (vy, vm) = month_cal_view(ctl);
            self.draw_calendar(
                g, cache, &st, ctl.stamp, vy, vm, dx as f32, dy as f32, dw as f32, dh as f32,
            );
            return;
        }

        let row_h = LIST_ROW_H as f32;
        let pad = DROPDOWN_PAD as f32;
        let rows = ctl.dropdown_rows();
        let bar = if ctl.dropdown_scroll_geom(client_h).is_some() {
            ctl.scroll_w + SCROLL_INSET
        } else {
            0
        } as f32;
        for (i, item) in ctl
            .items
            .iter()
            .skip(ctl.dropdown_scroll)
            .take(rows)
            .enumerate()
        {
            let iy = dy as f32 + pad + i as f32 * row_h;
            let selected = ctl.dropdown_scroll + i + 1 == ctl.value.max(0) as usize;
            if !selected && ctl.dropdown_hover == Some(ctl.dropdown_scroll + i) {
                g.fill_round_rect(
                    dx as f32 + 4.0,
                    iy,
                    dw as f32 - 8.0 - bar,
                    row_h - 4.0,
                    6.0,
                    with_alpha(st.accent, 0x38),
                );
            }
            if selected {
                g.fill_round_rect(
                    dx as f32 + 4.0,
                    iy,
                    dw as f32 - 8.0 - bar,
                    row_h - 4.0,
                    6.0,
                    st.selection().0,
                );
            }
            draw_text(
                g,
                cache,
                item,
                dx as f32 + 12.0,
                iy,
                dw as f32 - 24.0 - bar,
                row_h - 4.0,
                &st,
                if selected { st.selection().1 } else { st.fg },
                HAlign::Left,
                VAlign::Middle,
            );
        }
        if let Some(geom) = ctl.dropdown_scroll_geom(client_h) {
            draw_scrollbar(g, &geom, &st);
        }
    }

    /// The popup shares the control's skin, including background and border.
    /// Keeping this resolution separate prevents painting from replacing user
    /// colors with the base theme.
    fn dropdown_style(&self, ctl: &Control) -> Resolved {
        let mut st = self.resolve(ctl);
        // Without a skin background the calendar popup uses the theme panel. With
        // one it keeps it: the text color comes from the same skin.
        if ctl.kind == ControlKind::DateTime && st.bg == Some(self.theme.input) {
            st.bg = Some(self.theme.panel);
            st.border = Some(self.theme.border);
        }
        st.shadow = true;
        // Un chip con `radius: 999` haría de la lista un óvalo.
        st.radius = st.radius.min(12);
        st
    }

    /// Popup of a time-only `DateTime`: the time with an arrow at each side (one
    /// minute), the 24 hours, and the minutes in steps of five.
    #[allow(clippy::too_many_arguments)]
    fn draw_time_picker(
        &self,
        g: &Graphics,
        cache: &mut RenderCache,
        st: &Resolved,
        stamp: i64,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        let (_, _, _, hh, mi, _) = split_stamp(stamp);
        draw_text(
            g,
            cache,
            &format!("{hh:02}:{mi:02}"),
            x + 24.0,
            y + 2.0,
            w - 48.0,
            TIME_HEAD - 2.0,
            st,
            st.fg,
            HAlign::Center,
            VAlign::Middle,
        );
        let cy = y + 2.0 + (TIME_HEAD - 2.0) * 0.5;
        for (cx, dir) in [(x + 14.0, -3.0_f32), (x + w - 14.0, 3.0)] {
            g.draw_line(cx - dir, cy - 5.0, cx + dir, cy, 1.5, st.muted);
            g.draw_line(cx - dir, cy + 5.0, cx + dir, cy, 1.5, st.muted);
        }
        let line_y = y + time_cell(24, w, h).1 - TIME_GAP * 0.5;
        g.draw_line(x + 10.0, line_y, x + w - 10.0, line_y, 1.0, with_alpha(st.muted, 0x60));
        for i in 0..36u32 {
            let (cx, cy, cw, ch) = time_cell(i, w, h);
            let (label, chosen) = if i < 24 {
                (format!("{i:02}"), i == hh)
            } else {
                let m = (i - 24) * 5;
                (format!(":{m:02}"), m == mi)
            };
            let mut color = st.fg;
            if chosen {
                let (back, fore) = st.selection();
                g.fill_round_rect(x + cx + 1.0, y + cy + 1.0, cw - 2.0, ch - 2.0, 6.0, back);
                color = fore;
            }
            draw_text(
                g,
                cache,
                &label,
                x + cx,
                y + cy,
                cw,
                ch,
                st,
                color,
                HAlign::Center,
                VAlign::Middle,
            );
        }
    }

    /// Rejilla de mes con cabecera y flechas. La vista (`view_y` / `view_m`) es
    /// independiente de la fecha elegida (`stamp`). La usan `MonthCal` y el
    /// desplegable de `DateTime`, para que los dos se vean igual.
    #[allow(clippy::too_many_arguments)]
    fn draw_calendar(
        &self,
        g: &Graphics,
        cache: &mut RenderCache,
        st: &Resolved,
        stamp: i64,
        year: i32,
        month: u32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        fill_box(g, x, y, w, h, st.radius as f32, st);
        stroke_box(g, x, y, w, h, st.radius as f32, st);
        let head = (st.font_size as f32 + 12.0).max(24.0);
        let title = format!("{} {}", month_name(month), year);
        draw_text(
            g,
            cache,
            &title,
            x + 24.0,
            y + 2.0,
            w - 48.0,
            head,
            st,
            st.fg,
            HAlign::Center,
            VAlign::Middle,
        );
        // Flechas de mes anterior / siguiente.
        let cy = y + 2.0 + head * 0.5;
        for (dir, cx) in [(0.0_f32, x + 14.0), (1.0_f32, x + w - 14.0)] {
            let tip = if dir == 0.0 { cx - 3.0 } else { cx + 3.0 };
            let back = if dir == 0.0 { cx + 3.0 } else { cx - 3.0 };
            g.draw_line(back, cy - 5.0, tip, cy, 1.5, st.muted);
            g.draw_line(back, cy + 5.0, tip, cy, 1.5, st.muted);
        }
        // Días de la semana (lunes primero, como AHK).
        let week_y = y + 2.0 + head;
        let cw = (w - 8.0) / 7.0;
        for i in 0..7u32 {
            draw_text(
                g,
                cache,
                &weekday_short(i),
                x + 4.0 + cw * i as f32,
                week_y,
                cw,
                18.0,
                st,
                st.muted,
                HAlign::Center,
                VAlign::Middle,
            );
        }
        // Rejilla: 6 semanas fijas para que el alto no baile al cambiar de mes.
        let grid_y = week_y + 18.0;
        let ch = ((y + h - 4.0 - grid_y) / 6.0).max(10.0);
        let first = days_from_civil(year, month, 1);
        let lead = weekday_from_days(first) as i64;
        let dim = days_in_month(year, month) as i64;
        let today = SystemTime::local();
        let today_stamp = today.stamp_i64();
        let sel = split_stamp(stamp);
        let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
        let _ = font;
        for cell in 0..42i64 {
            let day = cell - lead + 1;
            if day < 1 || day > dim {
                continue;
            }
            let row = cell / 7;
            let col = cell % 7;
            let cx = x + 4.0 + cw * col as f32;
            let cyy = grid_y + ch * row as f32;
            let stamp = make_stamp(year, month, day as u32, 0, 0, 0);
            let is_sel = sel.0 == year && sel.1 == month && sel.2 == day as u32;
            let is_today = (today_stamp / 1_000_000) == (stamp / 1_000_000);
            if is_sel {
                g.fill_round_rect(cx + 1.0, cyy + 1.0, cw - 2.0, ch - 2.0, 4.0, st.selection().0);
            } else if is_today {
                g.stroke_round_rect(cx + 1.0, cyy + 1.0, cw - 2.0, ch - 2.0, 4.0, 1.0, st.accent);
            }
            draw_text(
                g,
                cache,
                &day.to_string(),
                cx,
                cyy,
                cw,
                ch,
                st,
                if is_sel { st.selection().1 } else { st.fg },
                HAlign::Center,
                VAlign::Middle,
            );
        }
    }

    /// `TreeView`: filas visibles con sangría, triángulo de despliegue y
    /// resaltado de la selección.
    fn draw_tree(
        &self,
        g: &Graphics,
        cache: &mut RenderCache,
        ctl: &Control,
        st: &Resolved,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        fill_box(g, x, y, w, h, st.radius as f32, st);
        stroke_box(g, x, y, w, h, st.radius as f32, st);
        g.clip_rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0);
        let row_h = LIST_ROW_H as f32;
        let rows = visible_tree_rows(ctl);
        let visible = ((h / row_h).floor() as usize).max(1);
        for (k, (idx, depth)) in rows.iter().enumerate().skip(ctl.scroll).take(visible) {
            let ry = y + (k - ctl.scroll) as f32 * row_h;
            let node = &ctl.nodes[*idx];
            if ctl.selected_node == Some(node.id) {
                let back = st.ext.selection_bg.unwrap_or(with_alpha(st.accent, 90));
                g.fill_rect(x + 1.0, ry, w - 2.0, row_h, back);
            }
            let indent = 8.0 + *depth as f32 * 16.0;
            let cy = ry + row_h * 0.5;
            if ctl.nodes.iter().any(|n| n.parent == Some(node.id)) {
                let cx = x + indent;
                if node.expanded {
                    g.draw_line(cx - 4.0, cy - 2.0, cx + 4.0, cy - 2.0, 1.5, st.muted);
                    g.draw_line(cx - 4.0, cy - 2.0, cx, cy + 2.0, 1.5, st.muted);
                    g.draw_line(cx + 4.0, cy - 2.0, cx, cy + 2.0, 1.5, st.muted);
                } else {
                    g.draw_line(cx - 2.0, cy - 4.0, cx + 2.0, cy, 1.5, st.muted);
                    g.draw_line(cx - 2.0, cy + 4.0, cx + 2.0, cy, 1.5, st.muted);
                    g.draw_line(cx - 2.0, cy - 4.0, cx - 2.0, cy + 4.0, 1.5, st.muted);
                }
            }
            draw_text(
                g,
                cache,
                &node.text,
                x + indent + 10.0,
                ry,
                (w - indent - 14.0).max(4.0),
                row_h,
                st,
                if ctl.selected_node == Some(node.id) {
                    st.ext.selection_fg.unwrap_or(st.fg)
                } else {
                    st.fg
                },
                HAlign::Left,
                VAlign::Middle,
            );
        }
        if rows.len() > visible {
            let track_y = y + 4.0;
            let track_h = (h - 8.0).max(1.0);
            let thumb_h = (track_h * visible as f32 / rows.len() as f32)
                .max(16.0)
                .min(track_h);
            let max_scroll = rows.len() - visible;
            let thumb_y = track_y
                + (track_h - thumb_h) * ctl.scroll.min(max_scroll) as f32 / max_scroll as f32;
            g.fill_round_rect(
                x + w - 6.0,
                track_y,
                3.0,
                track_h,
                1.5,
                with_alpha(st.muted, 45),
            );
            g.fill_round_rect(
                x + w - 6.0,
                thumb_y,
                3.0,
                thumb_h,
                1.5,
                with_alpha(st.muted, 180),
            );
        }
        g.reset_clip();
    }

    fn draw_control_clipped(&self, g: &Graphics, cache: &mut RenderCache, ctl: &Control) {
        if let Some(parent_id) = &ctl.clip_parent {
            if let Some(parent) = self.controls.iter().find(|c| &c.id == parent_id) {
                g.clip_rect(
                    parent.x as f32,
                    parent.y as f32,
                    parent.w as f32,
                    parent.h as f32,
                );
                self.draw_control(g, cache, ctl);
                g.reset_clip();
                return;
            }
        }
        self.draw_control(g, cache, ctl);
    }

    /// Fila de grupo de un `ListView`: franja a todo el ancho con el ícono y
    /// el título de la primera celda (`"icono.png>EDELAR"`) en negrita y la
    /// segunda celda apagada a continuación ("53 cuentas").
    #[allow(clippy::too_many_arguments)]
    fn draw_group_row(
        &self,
        g: &Graphics,
        cache: &mut RenderCache,
        row: &[String],
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        cp: f32,
        st: &Resolved,
    ) {
        let ex = &st.ext;
        let bg = st.bg.unwrap_or(self.theme.input);
        g.fill_rect(x, y, w, h, ex.group_bg.unwrap_or_else(|| blend(bg, st.fg, 0.04)));
        let first = row.first().map(String::as_str).unwrap_or("");
        let (icon, title) = match first.split_once('>') {
            Some((i, t)) if !i.trim().is_empty() => (Some(i.trim()), t.trim()),
            _ => (None, first.trim()),
        };
        let mut tx = x + cp;
        if let Some(path) = icon {
            let side = (h - 12.0).clamp(12.0, 28.0);
            if let Some(img) = cache.image_for_path(g, path, side, side) {
                g.draw_image(img.as_ptr(), tx as i32, (y + (h - side) / 2.0) as i32, side as i32, side as i32);
                tx += side + 9.0;
            }
        }
        let mut bold = st.clone();
        bold.font_bold = true;
        let font = get_font(cache, &bold.font_family, bold.font_size, true);
        let tw = if font.is_null() { 0.0 } else { g.measure_text(title, font) + 6.0 };
        draw_text_trimmed(
            g, cache, title, tx, y, tw.min(x + w - tx).max(1.0), h, &bold,
            ex.group_fg.unwrap_or(st.fg), HAlign::Left, VAlign::Middle,
        );
        let extra = row.get(1).map(String::as_str).unwrap_or("").trim();
        let ex_x = tx + tw + 8.0;
        if !extra.is_empty() && ex_x < x + w {
            draw_text_trimmed(
                g, cache, extra, ex_x, y, x + w - ex_x, h, st, st.muted, HAlign::Left,
                VAlign::Middle,
            );
        }
    }

    /// Ícono o prefijo a la izquierda; sufijo apagado y tecla-hint a la
    /// derecha. Mismas medidas que `edit_adornments` (hit-test).
    fn draw_edit_adornments(&self, g: &Graphics, cache: &mut RenderCache, ctl: &Control, st: &Resolved) {
        let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
        if font.is_null() {
            return;
        }
        let (x, y, w, h) = (ctl.x as f32, ctl.y as f32, ctl.w as f32, ctl.h as f32);
        let pad = st.padding as f32;
        let muted = st.ext.placeholder_color.unwrap_or(st.muted);
        let mut right = x + w - pad;
        if !ctl.path.is_empty() {
            let side = edit_icon_side(st);
            // `icon-align: right`: el ícono va al final del campo (calendario,
            // reloj, tilde de validado).
            let ix = if ctl.icon_right { right - side } else { x + pad };
            if ctl.icon_right {
                right -= side + 8.0;
            }
            if let Some(img) = cache.image_for(g, ctl, side, side) {
                g.draw_image(img.as_ptr(), ix as i32, (y + (h - side) / 2.0) as i32, side as i32, side as i32);
            }
        }
        // El prefijo ocupa la izquierda salvo que la tenga el ícono.
        let icon_left = !ctl.path.is_empty() && !ctl.icon_right;
        if let Some(p) = st.ext.prefix.as_deref().filter(|p| !p.is_empty() && !icon_left) {
            draw_text(g, cache, p, x + pad, y, g.measure_text_exact(p, font) + 2.0, h, st, muted, HAlign::Left, VAlign::Middle);
        }
        let mut small = st.clone();
        small.font_size = small_font_size(st);
        let scale = small.font_size as f32 / st.font_size.max(1) as f32;
        if let Some((bx, by, side)) = edit_clear_box(ctl, st) {
            g.fill_ellipse(bx, by, side, side, with_alpha(muted, 40));
            let (cx, cy, r) = (bx + side / 2.0, by + side / 2.0, side * 0.2);
            g.draw_line(cx - r, cy - r, cx + r, cy + r, 1.6, muted);
            g.draw_line(cx - r, cy + r, cx + r, cy - r, 1.6, muted);
            right = bx - 8.0;
        } else if let Some(t) = st.ext.hint.as_deref().filter(|t| !t.is_empty()) {
            let kw = g.measure_text_exact(t, font) * scale + 12.0;
            draw_keycap(g, cache, t, right - kw, y + h * 0.5, kw, &small, with_alpha(muted, 150), muted);
            right -= kw + 8.0;
        }
        if let Some(t) = st.ext.suffix.as_deref().filter(|t| !t.is_empty()) {
            let tw = g.measure_text_exact(t, font) * scale + 2.0;
            draw_text(g, cache, t, right - tw, y, tw, h, &small, muted, HAlign::Right, VAlign::Middle);
        }
    }

    fn draw_control(&self, g: &Graphics, cache: &mut RenderCache, ctl: &Control) {
        if self.paint_clip.is_some_and(|clip| self.outside(ctl, clip)) {
            return;
        }
        let chain = self.effect_chain(ctl);
        if chain.iter().any(effects::flat) {
            return; // `scale(0)`: no se ve
        }
        let opacity = self.group_opacity(ctl);
        if opacity <= 0.0 {
            return;
        }
        let mut body = || {
            if chain.is_empty() {
                return self.draw_control_body(g, cache, ctl);
            }
            g.push_transform(&chain);
            self.draw_control_body(g, cache, ctl);
            g.reset_clip();
        };
        if opacity >= 1.0 {
            return body();
        }
        let mut area = self.painted_bounds(ctl);
        if let Some(clip) = self.paint_clip {
            area = RECT {
                left: area.left.max(clip.left),
                top: area.top.max(clip.top),
                right: area.right.min(clip.right),
                bottom: area.bottom.min(clip.bottom),
            };
        }
        g.with_opacity(area, opacity, body);
    }

    fn draw_control_body(&self, g: &Graphics, cache: &mut RenderCache, ctl: &Control) {
        // AHK v2 `Hidden`: the control exists (Value/SetText still work) but is
        // not painted, hit-tested or focusable. A hidden panel hides its
        // children the same way (`panel_hidden`).
        if !ctl.visible || ctl.panel_hidden {
            return;
        }
        // `.arkui` layout containers are invisible unless they carry a class.
        // Painting them made a ghost rounded rectangle appear around the
        // first child instead of around the container itself.
        if ctl.kind == ControlKind::GroupBox && ctl.has_invisible_arkui_surface() {
            return;
        }
        let mut st = self.resolve(ctl);
        self.show_effect(ctl, &mut st);
        let x = ctl.x as f32;
        let y = ctl.y as f32;
        let w = ctl.w as f32;
        let h = ctl.h as f32;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = st.radius as f32;
        // AHK v2 `Right` overrides the horizontal text alignment.
        let label_align = if ctl.right { HAlign::Right } else { st.align };

        if st.shadow && st.shadow_blur > 0 {
            g.shadow_round_rect(x, y, w, h, r, st.shadow_blur, st.shadow_dy, st.shadow_color);
        }
        // Halo de foco (`focus-ring`): 3 px por fuera del borde.
        if ctl.focused {
            if let Some(ring) = st.ext.ring {
                g.stroke_round_rect(x - 1.5, y - 1.5, w + 3.0, h + 3.0, r + 1.5, 3.0, ring);
            }
        }

        match ctl.kind {
            ControlKind::Window | ControlKind::Link | ControlKind::Hotkey | ControlKind::Custom | ControlKind::ActiveX => {}
            // `GroupBox`: solo dibujo. El marco se abre para dejar sitio al
            // título, que se pinta encima del borde sobre un trozo de fondo.
            ControlKind::GroupBox => {
                let pad = st.padding as f32;
                let band = groupbox_caption_band(&ctl.text, st.font_size);
                if st.bg.is_some() || st.bg_start.is_some() || st.bg_end.is_some() {
                    fill_box(g, x, y, w, h, r, &st);
                }
                if let Some(path) = st.ext.bg_image.as_deref() {
                    let pos = st.ext.bg_image_pos.as_deref().unwrap_or("");
                    if let Some((img, (iw, ih))) = cache.image_for_path(g, path, w, h).and_then(|i| i.size().map(|s| (i, s))) {
                        let (iw, ih) = (iw as f32, ih as f32);
                        let ix = if pos.contains("right") { x + w - iw } else if pos.contains("center") && !pos.contains("left") { x + (w - iw) / 2.0 } else { x };
                        let iy = if pos.contains("bottom") { y + h - ih } else { y };
                        g.clip_rect(x, y, w, h);
                        g.draw_image(img.as_ptr(), ix as i32, iy as i32, iw as i32, ih as i32);
                        g.reset_clip();
                    }
                }
                let border = st.border.unwrap_or(st.muted);
                // Con `border-top` el borde ya salió como capa en `fill_box`.
                if st.border_width > 0 && border_top(&st).is_none() {
                    g.stroke_round_rect_tb(
                        x,
                        y + band * 0.5,
                        w,
                        (h - band * 0.5).max(1.0),
                        r.max(4.0),
                        st.ext.radius_bottom.map(|v| v as f32).unwrap_or(r.max(4.0)),
                        st.border_width as f32,
                        border,
                    );
                }
                self.draw_layers(g, ctl, x, y, w, h, r);
                if !ctl.text.is_empty() {
                    let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
                    let tw = g.measure_text(&ctl.text, font);
                    let bg = st.bg_start.or(st.bg).unwrap_or(self.theme.bg);
                    g.fill_rect(x + pad, y + band * 0.5 - 8.0, tw + 8.0, 16.0, bg);
                    draw_text(
                        g,
                        cache,
                        &ctl.text,
                        x + pad + 4.0,
                        y + band * 0.5 - 10.0,
                        tw + 4.0,
                        20.0,
                        &st,
                        st.fg,
                        HAlign::Left,
                        VAlign::Middle,
                    );
                }
            }
            // `StatusBar`: franja con secciones. La primera se come el espacio
            // libre (texto a la izquierda) y las demás se ajustan a su texto,
            // que es como reparte AHK.
            ControlKind::StatusBar => {
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                let pad = st.padding as f32;
                let parts: Vec<&str> = if ctl.items.is_empty() {
                    vec![ctl.text.as_str()]
                } else {
                    ctl.items.iter().map(|s| s.as_str()).collect()
                };
                let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
                let mut widths: Vec<f32> = Vec::with_capacity(parts.len());
                let mut used = 0.0;
                for (i, p) in parts.iter().enumerate() {
                    if i == 0 {
                        widths.push(0.0);
                        continue;
                    }
                    let need = g.measure_text(p, font) + pad * 2.0 + 8.0;
                    widths.push(need);
                    used += need;
                }
                widths[0] = (w - used).max(20.0);
                let mut cx = x;
                for (i, p) in parts.iter().enumerate() {
                    if i > 0 {
                        g.draw_line(cx, y + 4.0, cx, y + h - 4.0, 1.0, with_alpha(st.muted, 90));
                    }
                    draw_text(
                        g,
                        cache,
                        p,
                        cx + pad,
                        y,
                        (widths[i] - pad * 2.0).max(4.0),
                        h,
                        &st,
                        st.fg,
                        HAlign::Left,
                        VAlign::Middle,
                    );
                    cx += widths[i];
                }
            }
            // `DateTime`: campo de solo lectura con el sello formateado y un
            // glifo de calendario que despliega el mes.
            ControlKind::DateTime => {
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                let pad = st.padding as f32;
                let glyph = (h - 10.0).clamp(10.0, 20.0);
                let shown = format_stamp(ctl.stamp, &ctl.date_format);
                draw_text(
                    g,
                    cache,
                    &shown,
                    x + pad,
                    y,
                    (w - pad * 2.0 - glyph - 6.0).max(4.0),
                    h,
                    &st,
                    if shown.is_empty() { st.muted } else { st.fg },
                    HAlign::Left,
                    VAlign::Middle,
                );
                let gx = x + w - glyph - pad * 0.5;
                let gy = y + (h - glyph) / 2.0;
                if ctl.time_only() {
                    let (cx, cy, r) = (gx + glyph / 2.0, gy + glyph / 2.0, glyph / 2.0);
                    g.stroke_ellipse(gx, gy, glyph, glyph, 1.5, st.muted);
                    g.draw_line(cx, cy, cx, cy - r * 0.6, 1.5, st.muted);
                    g.draw_line(cx, cy, cx + r * 0.45, cy, 1.5, st.muted);
                    return;
                }
                g.stroke_round_rect(gx, gy, glyph, glyph, 3.0, 1.0, st.muted);
                g.fill_rect(gx, gy, glyph, glyph * 0.30, with_alpha(st.muted, 130));
                let dot = (glyph * 0.12).max(1.5);
                for row in 0..2 {
                    for col in 0..3 {
                        g.fill_rect(
                            gx + glyph * (0.22 + col as f32 * 0.26),
                            gy + glyph * (0.48 + row as f32 * 0.26),
                            dot,
                            dot,
                            with_alpha(st.muted, 200),
                        );
                    }
                }
            }
            ControlKind::MonthCal => {
                let (vy, vm) = month_cal_view(ctl);
                self.draw_calendar(g, cache, &st, ctl.stamp, vy, vm, x, y, w, h);
            }
            ControlKind::TreeView => {
                self.draw_tree(g, cache, ctl, &st, x, y, w, h);
            }
            ControlKind::Label => {
                if st.bg.is_some() {
                    fill_box(g, x, y, w, h, r, &st);
                    stroke_box(g, x, y, w, h, r, &st);
                }
                self.draw_layers(g, ctl, x, y, w, h, r);
                // "↑ +5\tvs 5.887 el mes anterior" con `chip-background`: lo de
                // antes del tabulador va en una píldora y el resto a su lado.
                if let (Some((head, tail)), Some(cb)) = (ctl.text.split_once('\t'), st.ext.chip_bg) {
                    let mut cst = st.clone();
                    cst.font_size = st.ext.chip_font_size.unwrap_or(st.font_size);
                    cst.font_bold = true;
                    if let Some(f) = st.ext.chip_font_family.clone() {
                        cst.font_family = f;
                    }
                    let cfont = get_font(cache, &cst.font_family, cst.font_size, true);
                    if !cfont.is_null() {
                        let left = x + st.padding as f32;
                        let ph = cst.font_size as f32 + 9.0;
                        let pw = g.measure_text(head, cfont) + 14.0;
                        let cr = st.ext.chip_radius.map(|v| v as f32).unwrap_or(ph * 0.5);
                        g.fill_round_rect(left, y + (h - ph) * 0.5, pw, ph, cr, cb);
                        draw_text(
                            g, cache, head, left, y + (h - ph) * 0.5, pw, ph, &cst,
                            st.ext.chip_fg.unwrap_or(st.fg), HAlign::Center, VAlign::Middle,
                        );
                        let tx = left + pw + 8.0;
                        draw_text(
                            g, cache, tail, tx, y, (x + w - tx).max(1.0), h, &st,
                            st.muted, HAlign::Left, VAlign::Middle,
                        );
                        return;
                    }
                }
                if st.ext.ellipsis == Some(true) && !st.wrap {
                    draw_text_trimmed(
                        g, cache, &ctl.text, x + st.padding as f32, y,
                        (w - (st.padding * 2) as f32).max(1.0), h, &st, st.fg,
                        label_align, VAlign::Middle,
                    );
                    return;
                }
                // Opt-in wrapping. The default stays `no_wrap` so existing
                // single-line labels are never reflowed by a skin update.
                draw_text_ex(
                    g,
                    cache,
                    &ctl.text,
                    x + st.padding as f32,
                    y,
                    (w - (st.padding * 2) as f32).max(1.0),
                    h,
                    &st,
                    st.fg,
                    label_align,
                    VAlign::Middle,
                    !st.wrap,
                );
            }
            ControlKind::Button => {
                // "Cobradores\t19": lo de después del tabulador es la tecla-hint
                // (badge de una pestaña) y reemplaza al `hint` de la skin.
                let (label, badge) = match ctl.text.split_once('\t') {
                    Some((a, b)) => (a, Some(b)),
                    None => (ctl.text.as_str(), None),
                };
                let hint_text = badge.or(st.ext.hint.as_deref()).filter(|t| !t.is_empty());
                let has_icon = !ctl.path.is_empty() || ctl.image_bytes.is_some();
                let (x, w) = if st.ext.fit_content == Some(true) {
                    let pad = st.padding as f32;
                    let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
                    let mut cw = pad * 2.0 + if font.is_null() { 0.0 } else { g.measure_text(label, font) + 2.0 };
                    if has_icon {
                        cw += if ctl.icon_size > 0 { ctl.icon_size as f32 } else { (h - pad * 2.0).clamp(8.0, 24.0) } + 6.0;
                    }
                    if let Some(t) = hint_text {
                        let sfont = get_font(cache, &st.font_family, (st.font_size - 3).clamp(9, 12), false);
                        cw += 10.0 + g.measure_text_exact(t, sfont) + 14.0;
                    }
                    let cw = cw.min(w);
                    match st.align {
                        HAlign::Left => (x, cw),
                        HAlign::Right => (x + w - cw, cw),
                        HAlign::Center => (x + (w - cw) * 0.5, cw),
                    }
                } else {
                    (x, w)
                };
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                self.draw_layers(g, ctl, x, y, w, h, r);
                if ctl.focused && (self.tabbed || st.ext.ring_on_tab != Some(true)) {
                    let focus_ring = if let Some(bg) = st.bg {
                        if is_light(bg) {
                            0xFFFF_FFFF // Blanco brillante para contrastar en fondos claros (primary, danger)
                        } else {
                            st.accent
                        }
                    } else {
                        st.accent
                    };
                    // Las esquinas siguen a la caja (`radius: 10 10 0 0` de una pestaña).
                    let rb = st.ext.radius_bottom.map(|v| v as f32).unwrap_or(r);
                    // Anillo exterior nítido (focus ring de alto contraste)
                    g.stroke_round_rect_tb(
                        x - 2.0,
                        y - 2.0,
                        w + 4.0,
                        h + 4.0,
                        r + 2.0,
                        if rb > 0.0 { rb + 2.0 } else { 0.0 },
                        2.0,
                        focus_ring,
                    );
                    // Resplandor interior
                    g.stroke_round_rect_tb(
                        x + 1.0,
                        y + 1.0,
                        w - 2.0,
                        h - 2.0,
                        (r - 1.0).max(0.0),
                        (rb - 1.0).max(0.0),
                        1.0,
                        with_alpha(focus_ring, 140),
                    );
                }
                let off = if ctl.pressed { 1.0 } else { 0.0 };
                let pad = st.padding as f32;
                let mut text_x = x + pad;
                let mut text_w = w - pad * 2.0;
                // `icon-align: center` con texto: ícono arriba y texto abajo
                // (botones de una barra de navegación vertical).
                if ctl.icon_center && !ctl.text.is_empty() && !ctl.path.is_empty() {
                    let side = if ctl.icon_size > 0 { ctl.icon_size as f32 } else { 20.0 };
                    // Un rótulo que no entra se parte en dos líneas por el espacio
                    // que deja las dos mitades más parejas ("Cambiar / talonario").
                    let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
                    let lines = if font.is_null() {
                        vec![ctl.text.clone()]
                    } else {
                        split_label(&ctl.text, w - 6.0, |t| g.measure_text(t, font))
                    };
                    let line_h = st.font_size as f32 * if lines.len() > 1 { 1.25 } else { 1.4 };
                    let text_h = line_h * lines.len() as f32;
                    let top = y + (h - side - 4.0 - text_h) * 0.5 + off;
                    if let Some(img) = cache.image_for(g, ctl, side, side) {
                        g.draw_image(img.as_ptr(), (x + (w - side) * 0.5) as i32, top as i32, side as i32, side as i32);
                    }
                    for (i, line) in lines.iter().enumerate() {
                        let ly = top + side + 4.0 + line_h * i as f32;
                        draw_text(g, cache, line, x + 2.0, ly, w - 4.0, line_h, &st, st.fg, HAlign::Center, VAlign::Middle);
                    }
                    return;
                }
                // `hint`: tecla dibujada a la derecha del texto; el par se
                // centra (o se alinea) como un solo bloque.
                if let Some(hint) = hint_text {
                    let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
                    if !font.is_null() {
                        let mut small = st.clone();
                        small.font_size = (st.font_size - 3).clamp(9, 12);
                        small.font_bold = false;
                        let sfont = get_font(cache, &small.font_family, small.font_size, false);
                        let tw = g.measure_text_exact(label, font);
                        let kw = g.measure_text_exact(hint, sfont) + 14.0;
                        let total = tw + 10.0 + kw;
                        let left = match st.align {
                            HAlign::Left => x + pad,
                            HAlign::Right => x + w - pad - total,
                            HAlign::Center => x + (w - total) * 0.5,
                        };
                        draw_text(g, cache, label, left, y + off, tw + 2.0, h, &st, st.fg, HAlign::Left, VAlign::Middle);
                        draw_keycap(g, cache, hint, left + tw + 10.0, y + h * 0.5 + off, kw, &small, with_alpha(st.fg, 150), st.fg);
                        return;
                    }
                }
                // `Icon=` on a button: a PNG/ICO drawn next to the label.
                // The picture cache is shared with `Picture`, so a button that
                // uses the same file as an image control decodes it once.
                if has_icon {
                    // `icon-size: fill`: an SVG takes the whole button.
                    if ctl.icon_size >= 9999 && svg::is_svg(&ctl.path) {
                        let (iw, ih) = ((w - pad * 2.0).round(), (h - pad * 2.0).round());
                        if let Some(img) = cache.image_for(g, ctl, iw, ih) {
                            let (ix, iy) = ((x + pad).round(), (y + pad + off).round());
                            if r > pad && g.scale() == 1.0 {
                                g.fill_round_rect_image(ix, iy, iw, ih, r - pad, img, ix, iy);
                            } else {
                                g.draw_image(img.as_ptr(), ix as i32, iy as i32, iw as i32, ih as i32);
                            }
                        }
                        return;
                    }
                    let side = if ctl.icon_size >= 9999 {
                        w.min(h) - pad * 2.0
                    } else if ctl.icon_size > 0 {
                        ctl.icon_size as f32
                    } else {
                        (h - pad * 2.0).clamp(8.0, 24.0)
                    };
                    let gap = 6.0;
                    let iy = y + (h - side) / 2.0 + off;
                    let ix = if ctl.icon_right {
                        x + w - pad - side
                    } else if ctl.icon_center || ctl.text.is_empty() {
                        x + (w - side) * 0.5
                    } else {
                        x + pad
                    };
                    if let Some(img) = cache.image_for(g, ctl, side, side) {
                        g.draw_image(img.as_ptr(), ix.round() as i32, iy.round() as i32, side as i32, side as i32);
                        if ctl.icon_right {
                            text_w -= side + gap;
                        } else {
                            text_x += side + gap;
                            text_w -= side + gap;
                        }
                    }
                }
                draw_text(
                    g,
                    cache,
                    label,
                    text_x,
                    y + off,
                    text_w.max(1.0),
                    h,
                    &st,
                    st.fg,
                    if ctl.right {
                        HAlign::Right
                    } else {
                        st.align
                    },
                    VAlign::Middle,
                );
            }
            ControlKind::Edit => {
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                self.draw_edit_adornments(g, cache, ctl, &st);
                let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
                let multiline = ctl.multiline();
                // ONE view drives text, selection, caret and scrollbar. The
                // input handlers call `GuiWindow::edit_view`, which runs this
                // same `build_edit_view`, so the bar that is painted is the
                // bar that receives hover/clicks/wheel.
                let view = if font.is_null() {
                    None
                } else {
                    let m = |s: &str| g.measure_text_exact(s, font);
                    Some(build_edit_view(ctl, &st, &m))
                };
                if let Some(view) = view {
                    let pad = view.pad;
                    let inner_w = view.inner_w;
                    let layout = &view.layout;
                    let line_h = view.line_h;
                    // Horizontal scroll: same rule the hit-tester uses.
                    let ci = layout.line_for_caret_visual(ctl.cursor);
                    let scroll = edit::EditLayout::scroll_for(
                        layout.lines[ci].x_at(ctl.cursor),
                        inner_w,
                    );
                    let frame = edit::EditFrame {
                        base_x: x + pad,
                        inner_w,
                        scroll,
                        right: ctl.right || st.align == HAlign::Right,
                        center: !ctl.right
                            && st.align == HAlign::Center,
                        top_y: view.top_y,
                        height: h,
                    };
                    let (sel_start, sel_end) = ctl.selection();

                    g.clip_rect(x + pad, view.top_y, inner_w, view.text_h);
                    if ctl.text.is_empty() {
                        if let Some(ph) = st.ext.placeholder.as_deref() {
                            let ly = if multiline { view.top_y } else { y + ((h - line_h) * 0.5).max(0.0) };
                            let pw = g.measure_text_exact(ph, font);
                            let px = if frame.right { x + pad + inner_w - pw } else { x + pad };
                            g.draw_text_exact(
                                ph,
                                px,
                                ly,
                                inner_w.max(g.measure_text_exact(ph, font)),
                                line_h,
                                font,
                                st.ext.placeholder_color.unwrap_or(st.muted),
                            );
                        }
                    }
                    for li in view.visible_range() {
                        let line = &layout.lines[li];
                        let ly = if multiline {
                            view.line_y(li)
                        } else {
                            y + ((h - line_h) * 0.5).max(0.0)
                        };
                        let origin = frame.origin(line);
                        // Sin foco no se pinta, como en los Edit de Windows.
                        if ctl.focused && sel_end > sel_start {
                            let a = sel_start.max(line.start);
                            let b = sel_end.min(line.end);
                            if b > a {
                                let x1 = origin + line.x_at(a);
                                let x2 = origin + line.x_at(b);
                                g.fill_rect(
                                    x1,
                                    ly,
                                    (x2 - x1).max(1.0),
                                    line_h,
                                    with_alpha(st.accent, 130),
                                );
                            }
                        }
                        if line.end > line.start {
                            let text = ctl
                                .shown_text()
                                .chars()
                                .skip(line.start)
                                .take(line.end - line.start)
                                .collect::<String>();
                            // Draw the WHOLE line and let `clip_rect` decide
                            // what is visible. Using `inner_w` here made the
                            // draw rect move left with the scroll, so a long
                            // no-wrap line could slide out of the clip.
                            g.draw_text_exact(
                                &text,
                                origin,
                                ly,
                                line.width().max(inner_w),
                                line_h,
                                font,
                                st.fg,
                            );
                        }
                    }
                    // The caret MUST be painted inside the clip and only when
                    // its visual line is on screen. It used to be drawn after
                    // `reset_clip()` with no bounds check, so once the text
                    // grew past the viewport it wandered off the bottom of
                    // the control (and onto whatever was below it).
                    if ctl.focused && sel_end == sel_start {
                        let ci = view.caret_line(ctl.cursor);
                        if view.visible_range().contains(&ci) {
                            let line = &layout.lines[ci];
                            let cx = frame.origin(line) + line.x_at(ctl.cursor);
                            let cy = if multiline {
                                view.line_y(ci)
                            } else {
                                y + ((h - line_h) * 0.5).max(0.0)
                            };
                            g.fill_rect(cx, cy, 1.5, line_h.max(8.0), st.accent);
                        }
                    }
                    g.reset_clip();

                    if let Some(geom) = view.geom {
                        draw_scrollbar(g, &geom, &st);
                    }
                } else {
                    // GDI+ font unavailable: keep the control readable.
                    let pad = st.padding as f32;
                    draw_text_ex(
                        g,
                        cache,
                        &ctl.text,
                        x + pad,
                        y,
                        (w - pad * 2.0).max(1.0),
                        h,
                        &st,
                        st.fg,
                        if ctl.right {
                            HAlign::Right
                        } else {
                            st.align
                        },
                        if multiline { VAlign::Top } else { VAlign::Middle },
                        !(multiline && ctl.wrap),
                    );
                }
            }
            ControlKind::DropDownList | ControlKind::ComboBox => {
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                let arrow = 26.0;
                let pad0 = st.padding as f32;
                // `dot-color`: punto de 8 px antes del texto (selector tipo chip).
                let pad = if let Some(dot) = st.ext.dot_color {
                    g.fill_ellipse(x + pad0, y + h * 0.5 - 4.0, 8.0, 8.0, dot);
                    pad0 + 14.0
                } else {
                    pad0
                };
                let inner_w = (w - pad - pad0 - arrow).max(1.0);
                let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
                if ctl.kind == ControlKind::ComboBox && st.align == HAlign::Left && !font.is_null() {
                    // Same format the caret is measured with (S81-02).
                    let line_h = (st.font_size as f32 * 1.35).max(14.0);
                    g.clip_rect(x + pad, y, inner_w, h);
                    g.draw_text_exact(
                        &ctl.text,
                        x + pad,
                        y + ((h - line_h) * 0.5).max(0.0),
                        g.measure_text_exact(&ctl.text, font).max(inner_w),
                        line_h,
                        font,
                        st.fg,
                    );
                    g.reset_clip();
                } else {
                    draw_text(
                        g,
                        cache,
                        &ctl.text,
                        x + pad,
                        y,
                        inner_w,
                        h,
                        &st,
                        st.fg,
                        st.align,
                        VAlign::Middle,
                    );
                }
                // Caret only for the editable one (`ComboBox`).
                if ctl.kind == ControlKind::ComboBox && ctl.focused {
                    let font = get_font(cache, &st.font_family, st.font_size, st.font_bold);
                    if !font.is_null() {
                        let before: String = ctl.text.chars().take(ctl.cursor).collect();
                        let off = g.measure_text_exact(&before, font);
                        let cx = (x + pad + off).min(x + pad + inner_w - 1.0);
                        g.fill_rect(cx, y + h * 0.24, 1.5, h * 0.52, st.accent);
                    }
                }
                // Separator + chevron. The chevron turns accent while open so
                // the state is readable without moving the mouse.
                // `arrow-color`: flecha simple de ese color, sin separador.
                if st.ext.arrow_color.is_none() {
                    g.fill_rect(
                        x + w - arrow,
                        y + 3.0,
                        1.0,
                        (h - 6.0).max(1.0),
                        with_alpha(st.border.unwrap_or(self.theme.border), 140),
                    );
                }
                let cx = x + w - arrow * 0.5;
                let cy = y + h * 0.5;
                let col = if ctl.dropdown_open { st.accent } else { st.ext.arrow_color.unwrap_or(st.fg) };
                if ctl.dropdown_open {
                    g.draw_line(cx - 4.0, cy + 2.0, cx, cy - 2.0, 1.6, col);
                    g.draw_line(cx, cy - 2.0, cx + 4.0, cy + 2.0, 1.6, col);
                } else {
                    g.draw_line(cx - 4.0, cy - 2.0, cx, cy + 2.0, 1.6, col);
                    g.draw_line(cx, cy + 2.0, cx + 4.0, cy - 2.0, 1.6, col);
                }
            }
            ControlKind::CheckBox => {
                let (size, gap) = ((h - 6.0).clamp(16.0, 22.0), 10.0);
                let by = y + (h - size) / 2.0;
                // AHK v2 `Right` moves the checkbox to the right edge and
                // right-aligns its label in the remaining space.
                let bx = if ctl.right { x + w - size } else { x };
                let tx = if ctl.right { x } else { x + size + gap };
                let ta = if ctl.right {
                    HAlign::Right
                } else {
                    st.align
                };
                let box_color = if ctl.checked {
                    st.accent
                } else {
                    // La skin puede definir el fondo del control (`background`
                    // en `checkbox`); si no, se usa el color de entrada del tema.
                    st.bg.unwrap_or(self.theme.input)
                };
                let box_color = if ctl.hovered && !ctl.checked {
                    lighten(box_color, 0.08)
                } else {
                    box_color
                };
                g.fill_round_rect(bx, by, size, size, size * 0.28, box_color);
                g.stroke_round_rect(
                    bx + 0.5,
                    by + 0.5,
                    size - 1.0,
                    size - 1.0,
                    size * 0.28,
                    1.0,
                    if ctl.checked {
                        st.accent
                    } else {
                        st.border.unwrap_or(self.theme.border)
                    },
                );
                if ctl.focused {
                    g.stroke_round_rect(
                        bx - 2.5,
                        by - 2.5,
                        size + 5.0,
                        size + 5.0,
                        size * 0.35,
                        1.5,
                        st.accent,
                    );
                }
                if ctl.checked {
                    let check = if is_light(st.accent) {
                        self.theme.accent_fg
                    } else {
                        0xFFFF_FFFF
                    };
                    g.draw_line(
                        bx + size * 0.26,
                        by + size * 0.52,
                        bx + size * 0.44,
                        by + size * 0.70,
                        2.2,
                        check,
                    );
                    g.draw_line(
                        bx + size * 0.44,
                        by + size * 0.70,
                        bx + size * 0.76,
                        by + size * 0.30,
                        2.2,
                        check,
                    );
                }
                draw_text(
                    g,
                    cache,
                    &ctl.text,
                    tx,
                    y,
                    (w - size - 10.0).max(1.0),
                    h,
                    &st,
                    st.fg,
                    ta,
                    VAlign::Middle,
                );
            }
            ControlKind::Toggle => {
                // Label on the left, track + knob on the right. Track height is
                // independent from the control height so a 32 px row looks like
                // the switch in the Toggle reference.
                let track_h = (h - 8.0).clamp(18.0, 28.0);
                let track_w = (track_h * 1.9).min(w.max(32.0)).max(34.0);
                let track_x = x + w - track_w;
                let track_y = y + (h - track_h) * 0.5;
                let track_color = if ctl.checked {
                    st.accent
                } else {
                    st.bg.unwrap_or(self.theme.border)
                };
                let track_color = if ctl.hovered {
                    lighten(track_color, 0.06)
                } else {
                    track_color
                };
                // `radius: 999` is the default (fully rounded); a concrete
                // skin value clamps to half the track height so the switch
                // never paints outside its own row.
                let track_r = if st.radius >= 999 {
                    track_h * 0.5
                } else {
                    (st.radius as f32).clamp(0.0, track_h * 0.5)
                };
                g.fill_round_rect(
                    track_x,
                    track_y,
                    track_w,
                    track_h,
                    track_r,
                    track_color,
                );
                if st.border_width > 0 {
                    g.stroke_round_rect(
                        track_x + 0.5,
                        track_y + 0.5,
                        track_w - 1.0,
                        track_h - 1.0,
                        track_r,
                        st.border_width as f32,
                        st.border.unwrap_or(self.theme.border),
                    );
                }
                if ctl.focused {
                    g.stroke_round_rect(
                        track_x - 2.0,
                        track_y - 2.0,
                        track_w + 4.0,
                        track_h + 4.0,
                        track_r + 2.0,
                        1.5,
                        st.accent,
                    );
                }
                let knob = (track_h - 6.0).max(10.0);
                let knob_x = if ctl.checked {
                    track_x + track_w - knob - 3.0
                } else {
                    track_x + 3.0
                };
                g.fill_ellipse(
                    knob_x,
                    track_y + (track_h - knob) * 0.5,
                    knob,
                    knob,
                    0xFFFF_FFFF,
                );
                draw_text(
                    g,
                    cache,
                    &ctl.text,
                    x,
                    y,
                    (w - track_w - 12.0).max(1.0),
                    h,
                    &st,
                    st.fg,
                    label_align,
                    VAlign::Middle,
                );
            }
            ControlKind::RadioButton => {
                let (size, gap) = ((h - 6.0).clamp(16.0, 22.0), 10.0);
                let cy = y + h / 2.0;
                let bx = if ctl.right { x + w - size } else { x };
                let tx = if ctl.right { x } else { x + size + gap };
                let ta = if ctl.right {
                    HAlign::Right
                } else {
                    st.align
                };
                let border = if ctl.checked {
                    st.accent
                } else {
                    st.border.unwrap_or(self.theme.border)
                };
                // Fondo del circulo: el de la skin si lo define, si no el del
                // tema. Con `theme.input` fijo, una skin clara dejaba un disco
                // oscuro y el punto de "marcado" no se distinguia.
                let inner = st.bg.unwrap_or(self.theme.input);
                g.fill_ellipse(bx, cy - size / 2.0, size, size, inner);
                g.stroke_ellipse(
                    bx + 0.75,
                    cy - size / 2.0 + 0.75,
                    size - 1.5,
                    size - 1.5,
                    1.5,
                    border,
                );
                if ctl.focused {
                    g.stroke_ellipse(
                        bx - 2.5,
                        cy - size / 2.0 - 2.5,
                        size + 5.0,
                        size + 5.0,
                        1.5,
                        st.accent,
                    );
                }
                if ctl.checked {
                    let d = size * 0.46;
                    g.fill_ellipse(bx + (size - d) / 2.0, cy - d / 2.0, d, d, st.accent);
                }
                draw_text(
                    g,
                    cache,
                    &ctl.text,
                    tx,
                    y,
                    (w - size - 10.0).max(1.0),
                    h,
                    &st,
                    st.fg,
                    ta,
                    VAlign::Middle,
                );
            }
            ControlKind::ListBox => {
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                let row_h = LIST_ROW_H as f32;
                let pad = st.padding as f32;
                // Igual que en el ListView: la barra resta sitio al contenido.
                let bar = ctl.bar_reserve(pad as i32, 0) as f32;
                let visible =
                    (((h - pad * 2.0) / row_h).floor().max(0.0) as usize).min(ctl.visible_rows());
                for (i, item) in ctl.items.iter().skip(ctl.scroll).take(visible).enumerate() {
                    let iy = y + pad + i as f32 * row_h;
                    // `value` is 1-based; 0 means nothing is selected.
                    let selected = ctl.scroll + i + 1 == ctl.value.max(0) as usize;
                    if selected {
                        g.fill_round_rect(
                            x + 4.0,
                            iy,
                            (w - 8.0 - bar).max(1.0),
                            row_h - 4.0,
                            6.0,
                            st.selection().0,
                        );
                    }
                    draw_text(
                        g,
                        cache,
                        item,
                        x + 12.0,
                        iy,
                        (w - 24.0 - bar).max(1.0),
                        row_h - 4.0,
                        &st,
                        if selected { st.selection().1 } else { st.fg },
                        st.align,
                        VAlign::Middle,
                    );
                }
                if let Some(geom) = ctl.scroll_geom(pad as i32, 0) {
                    draw_scrollbar(g, &geom, &st);
                }
            }
            ControlKind::ListView => {
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                let ex = &st.ext;
                let row_h = ctl.row_h() as f32;
                let head = ctl.head_h() as f32;
                let pad = st.padding as f32;
                // Aire a cada lado del texto de una celda (`cell-padding`).
                let cp = ex.cell_padding.unwrap_or(6) as f32;
                // La barra resta sitio al contenido: sin esto la última
                // columna se pintaba DEBAJO de la barra (visible en cuanto
                // una celda lleva color de fondo, como en el ejemplo 09).
                let bar = ctl.bar_reserve(pad as i32, ctl.head_h()) as f32;
                let inner_w = (w - pad * 2.0 - bar).max(1.0);
                // Columnas ya corridas por el scroll horizontal; con la barra
                // horizontal se recorta para que no se salgan por los lados.
                let bounds = ctl.visible_column_bounds(pad as i32, ctl.head_h());
                let hgeom = ctl.hscroll_geom(pad as i32, ctl.head_h());
                if hgeom.is_some() {
                    g.clip_rect(x + pad, y + pad, inner_w, h - pad * 2.0 - ctl.hbar_h() as f32);
                }
                let line = with_alpha(st.border.unwrap_or(self.theme.border), 110);
                let row_line = ex.row_line;
                let bg = st.bg.unwrap_or(self.theme.input);
                // Con `header-background` la cabecera es una franja plana sin
                // divisores; sin ella, el aspecto clásico de siempre.
                let classic_head = ex.header_bg.is_none();
                let mut head_st = st.clone();
                if let Some(f) = &ex.header_font_family {
                    head_st.font_family = f.clone();
                }
                if let Some(sz) = ex.header_font_size {
                    head_st.font_size = sz;
                }
                if let Some(b) = ex.header_bold {
                    head_st.font_bold = b;
                }

                // `ok`, `errorbg`… se leen sobre el fondo que dio la skin, no
                // sobre el del `theme` de la ventana.
                let cell_theme = Theme { bg, ..self.theme };

                // Column header band (none with `-Hdr`).
                if head > 0.0 {
                    g.fill_rect(
                        x + pad,
                        y + pad,
                        inner_w,
                        if classic_head { head - 2.0 } else { head },
                        ex.header_bg.unwrap_or_else(|| blend(bg, st.fg, 0.08)),
                    );
                    // Una cabecera con dos líneas ("MES ACTUAL`nSocios") apoya
                    // todas las cabeceras abajo, como `vertical-align: bottom`.
                    let two_line = ctl.columns.iter().any(|t| t.contains('\n'));
                    let mut group_st = head_st.clone();
                    group_st.font_size = (head_st.font_size - 1).max(7);
                    group_st.font_bold = false;
                    // Rótulos de grupo: se pintan al final, encima de los fondos
                    // de las columnas que abarcan.
                    let mut groups: Vec<(String, f32, f32, f32, f32, u32)> = Vec::new();
                    for (i, (dx, dw)) in bounds.iter().enumerate() {
                        if dx + dw <= 0.0 || *dx >= inner_w {
                            continue;
                        }
                        let extra = ctl.col_extra.get(i).copied().unwrap_or_default();
                        // A column colour also tints its header, so the column is
                        // recognisable at a glance. Cell/row colours never do.
                        // `HB#…` da a la cabecera un fondo propio.
                        let head_col = ctl.col_colors.get(i).copied().flatten().unwrap_or_default();
                        let head_back = extra.head_bg.or(head_col.back.map(|c| c.resolve(&cell_theme)));
                        if let Some(back) = head_back {
                            let fh = if classic_head { head - 2.0 } else { head };
                            g.fill_rect(x + pad + dx, y + pad, dw.max(1.0), fh, back);
                        }
                        if extra.sep && i > 0 {
                            g.fill_rect(x + pad + dx, y + pad, 1.0, head, row_line.unwrap_or(line));
                        }
                        if i > 0 && (classic_head || ctl.grid_lines) {
                            g.draw_line(
                                x + pad + dx,
                                y + pad,
                                x + pad + dx,
                                y + pad + head,
                                1.0,
                                line,
                            );
                        }
                        let title = ctl.columns.get(i).map(String::as_str).unwrap_or("");
                        let align = ctl
                            .col_align
                            .get(i)
                            .copied()
                            .unwrap_or_default()
                            .halign_or(st.align);
                        let head_fg = extra
                            .head_fg
                            .or(head_col.text.map(|c| c.resolve(&cell_theme)))
                            .or(ex.header_fg)
                            .unwrap_or(st.muted);
                        let (tx, tw) = (x + pad + dx + cp, (dw - cp * 2.0).max(1.0));
                        if two_line {
                            let (top, main) = title.split_once('\n').unwrap_or(("", title));
                            let main_h = head_st.font_size as f32 * 1.35;
                            let top_h = group_st.font_size as f32 * 1.35;
                            let main_y = y + pad + head - 9.0 - main_h;
                            if !top.trim().is_empty() {
                                // El grupo ("MES ANTERIOR") abarca sus columnas: hasta
                                // la próxima que abre otro grupo.
                                let span_end = bounds
                                    .iter()
                                    .enumerate()
                                    .skip(i + 1)
                                    .find(|(j, _)| ctl.columns.get(*j).is_some_and(|t| t.contains('\n')))
                                    .map(|(_, (jx, _))| *jx)
                                    .unwrap_or(inner_w);
                                groups.push((
                                    top.to_string(), tx, main_y - top_h,
                                    (span_end - dx - cp * 2.0).max(1.0), top_h, with_alpha(head_fg, 205),
                                ));
                            }
                            // Un título que no entra pasa a dos líneas ("PADRÓN Y / RECIBO").
                            let font = get_font(cache, &head_st.font_family, head_st.font_size, head_st.font_bold);
                            let split = (top.trim().is_empty() && !font.is_null() && g.measure_text(main, font) > tw)
                                .then(|| main.rsplit_once(' '))
                                .flatten();
                            if let Some((l1, l2)) = split {
                                draw_text_trimmed(g, cache, l1, tx, main_y - main_h, tw, main_h, &head_st, head_fg, align, VAlign::Middle);
                                draw_text_trimmed(g, cache, l2, tx, main_y, tw, main_h, &head_st, head_fg, align, VAlign::Middle);
                            } else {
                                draw_text_trimmed(
                                    g, cache, main, tx, main_y, tw, main_h, &head_st, head_fg,
                                    align, VAlign::Middle,
                                );
                            }
                        } else {
                            draw_text_trimmed(
                                g, cache, title, tx, y + pad, tw, head - 2.0, &head_st, head_fg,
                                align, VAlign::Middle,
                            );
                        }
                    }
                    for (text, gx, gy, gw, gh, gc) in &groups {
                        draw_text_trimmed(g, cache, text, *gx, *gy, *gw, *gh, &group_st, *gc, HAlign::Left, VAlign::Middle);
                    }
                    g.draw_line(
                        x + pad,
                        y + pad + head,
                        x + pad + inner_w,
                        y + pad + head,
                        1.0,
                        row_line.unwrap_or(line),
                    );
                }

                // Fuentes de las columnas con estilo (se clonan una vez).
                let mut strong_st = st.clone();
                if let Some(f) = &ex.strong_font_family {
                    strong_st.font_family = f.clone();
                }
                let mut chip_st = st.clone();
                if let Some(f) = &ex.chip_font_family {
                    chip_st.font_family = f.clone();
                }
                chip_st.font_size = ex.chip_font_size.unwrap_or((st.font_size - 2).max(8));
                let sel_bg = ex.selection_bg.unwrap_or(st.accent);
                // Selección suave (con `selection-background`): el texto
                // conserva su color salvo que la skin diga otro.
                let sel_fg = ex.selection_fg.unwrap_or(if ex.selection_bg.is_some() {
                    st.fg
                } else {
                    st.accent_fg
                });
                let stripe = ex.stripe.unwrap_or(true);

                // Rows.
                let body_y = y + pad + head;
                let visible = (((h - pad * 2.0 - head) / row_h).floor().max(0.0) as usize)
                    .min(ctl.visible_rows());
                for (k, row) in ctl.grid.iter().skip(ctl.scroll).take(visible).enumerate() {
                    let r0 = ctl.scroll + k;
                    let iy = body_y + k as f32 * row_h;
                    let selected = r0 + 1 == ctl.value.max(0) as usize;
                    let row_col = ctl
                        .row_colors
                        .get(r0)
                        .copied()
                        .flatten()
                        .unwrap_or_default();
                    // Con separadores de fila las filas van pegadas.
                    let fill_h = if row_line.is_some() { row_h } else { row_h - 2.0 };
                    // `hover-background`: la fila bajo el mouse tapa también
                    // los colores de columna (como `tr:hover td` en CSS).
                    let hover_bg = ex.hover_bg.filter(|_| ctl.lv_hover == r0 && ctl.hovered && !selected);
                    // Layer 1: whole row (custom > selection > hover > zebra stripe).
                    if let Some(back) = row_col.back.map(|c| c.resolve(&cell_theme)) {
                        g.fill_rect(x + pad, iy, inner_w, fill_h, back);
                    } else if selected {
                        g.fill_rect(x + pad, iy, inner_w, fill_h, sel_bg);
                    } else if let Some(hb) = hover_bg {
                        g.fill_rect(x + pad, iy, inner_w, fill_h, hb);
                    } else if stripe && k % 2 == 1 {
                        g.fill_rect(x + pad, iy, inner_w, fill_h, blend(bg, st.fg, 0.04));
                    }
                    if ctl.row_groups.get(r0).copied().unwrap_or(false) {
                        self.draw_group_row(g, cache, row, x + pad, iy, inner_w, fill_h, cp, &st);
                        if let Some(c) = row_line {
                            g.fill_rect(x + pad, iy + row_h - 1.0, inner_w, 1.0, c);
                        }
                        continue;
                    }
                    for (i, (dx, dw)) in bounds.iter().enumerate() {
                        if dx + dw <= 0.0 || *dx >= inner_w {
                            continue;
                        }
                        // Layer 2: effective colour = cell > row > column.
                        let eff = ctl.effective_colors(r0, i);
                        let (mut eff_back, eff_text) = eff.resolved(&cell_theme);
                        // La selección se ve también sobre una columna
                        // coloreada (p. ej. el mes actual); un color de
                        // celda o de fila sí la tapa.
                        if selected
                            && row_col.back.is_none()
                            && ctl
                                .cell_colors
                                .get(r0)
                                .and_then(|r| r.get(i))
                                .copied()
                                .flatten()
                                .is_none_or(|c| c.back.is_none())
                        {
                            eff_back = None;
                        }
                        if hover_bg.is_some() && row_col.back.is_none() {
                            eff_back = None;
                        }
                        let extra = ctl.col_extra.get(i).copied().unwrap_or_default();
                        if let Some(back) = eff_back {
                            // La cebra se nota también sobre una columna con color.
                            let back = if stripe && k % 2 == 1 && !selected && row_col.back.is_none() {
                                blend(back, st.fg, 0.025)
                            } else {
                                back
                            };
                            let fw = if row_line.is_some() { dw.max(1.0) } else { (dw - 1.0).max(1.0) };
                            g.fill_rect(x + pad + dx, iy, fw, fill_h, back);
                        }
                        if extra.sep && i > 0 {
                            g.fill_rect(x + pad + dx, iy, 1.0, row_h, row_line.unwrap_or(line));
                        }
                        if ctl.grid_lines && i > 0 {
                            g.draw_line(
                                x + pad + dx,
                                iy,
                                x + pad + dx,
                                iy + row_h - 2.0,
                                1.0,
                                line,
                            );
                        }
                        let cell = row.get(i).map(String::as_str).unwrap_or("");
                        let align = ctl
                            .col_align
                            .get(i)
                            .copied()
                            .unwrap_or_default()
                            .halign_or(st.align);
                        let style = ctl.col_style.get(i).copied().unwrap_or_default();
                        let base_fg = if style == ColumnStyle::Muted { st.muted } else { st.fg };
                        let fg = eff_text.unwrap_or_else(|| {
                            if selected && eff_back.is_none() && ex.selection_bg.is_none() {
                                sel_fg
                            } else if selected && ex.selection_fg.is_some() {
                                sel_fg
                            } else {
                                base_fg
                            }
                        });
                        let (cx, cw) = (x + pad + dx + cp, (dw - cp * 2.0).max(1.0));
                        // `ModifyCol(n, "s11")`: la columna con otro tamaño.
                        let col_font = ctl.col_font.get(i).copied().unwrap_or(0);
                        let mut sized;
                        let (st, strong_st) = if col_font > 0 {
                            sized = (st.clone(), strong_st.clone());
                            sized.0.font_size = col_font;
                            sized.1.font_size = col_font;
                            (&sized.0, &sized.1)
                        } else {
                            (&st, &strong_st)
                        };
                        match style {
                            // Una celda sin letras ni números ("·", "-") no
                            // es un valor: va como texto apagado, sin píldora.
                            ColumnStyle::Chip
                                if !cell.chars().any(char::is_alphanumeric) =>
                            {
                                draw_text_trimmed(
                                    g, cache, cell.trim(), cx, iy, cw, row_h - 2.0, st,
                                    with_alpha(st.muted, 150), align, VAlign::Middle,
                                );
                            }
                            ColumnStyle::Chip | ColumnStyle::Badge => {
                                // `PAG •`: el punto final es un aviso dibujado
                                // sobre la esquina de la píldora.
                                let (cell, dot) = match cell.trim_end().strip_suffix('•') {
                                    Some(t) => (t.trim_end(), true),
                                    None => (cell, false),
                                };
                                let pal = ex.chip_palette.as_deref().unwrap_or(&[]);
                                let mapped = ex
                                    .chip_map
                                    .as_deref()
                                    .filter(|_| style == ColumnStyle::Chip)
                                    .and_then(|m| chip_map_colors(m, cell));
                                let (pb, pf) = if let Some(pair) = mapped {
                                    pair
                                } else if style == ColumnStyle::Chip && !pal.is_empty() {
                                    pal[chip_palette_index(cell, pal.len())]
                                } else if style == ColumnStyle::Chip {
                                    (ex.chip_bg.unwrap_or(with_alpha(st.accent, 40)),
                                     ex.chip_fg.unwrap_or(st.accent))
                                } else {
                                    (ex.badge_bg.unwrap_or(st.accent),
                                     ex.badge_fg.unwrap_or(st.accent_fg))
                                };
                                // El badge ("NUEVA") va dos puntos más chico que el chip.
                                let mut pill_st = chip_st.clone();
                                if style == ColumnStyle::Badge {
                                    pill_st.font_size = (chip_st.font_size - 2).max(8);
                                }
                                let chip_h = ex.chip_height.filter(|_| style == ColumnStyle::Chip);
                                let ph = chip_h
                                    .map(|v| v as f32)
                                    .unwrap_or(pill_st.font_size as f32 + 10.0)
                                    .min(row_h - 6.0);
                                let pill = draw_pills(
                                    g, cache, &[cell], cx, iy, cw, row_h, ph, &pill_st, pb, pf,
                                    align,
                                    match (style, extra.radius, ex.chip_radius) {
                                        (_, Some(r), _) => r as f32,
                                        (ColumnStyle::Chip, _, Some(r)) => r as f32,
                                        (ColumnStyle::Badge, _, _) => 4.0,
                                        _ => 6.0,
                                    },
                                    ex.chip_min_w.unwrap_or(0) as f32,
                                    // Con `chip-height` el chip es un avatar: cuadrado si el texto entra.
                                    if chip_h.is_some() { 4.0 } else { ph * 0.75 },
                                    extra.dot,
                                );
                                if let (true, Some((px, py, pw, _))) = (dot, pill) {
                                    let (dx, dy) = (px + pw - 4.0, py - 4.0);
                                    g.fill_ellipse(dx - 1.0, dy - 1.0, 10.0, 10.0, bg);
                                    g.fill_ellipse(dx, dy, 8.0, 8.0, ex.chip_dot.unwrap_or(st.accent));
                                }
                            }
                            ColumnStyle::Boxes => {
                                let words: Vec<&str> = cell.split_whitespace().collect();
                                let ph = (chip_st.font_size as f32 + 9.0).min(row_h - 6.0);
                                draw_pills(
                                    g,
                                    cache,
                                    &words,
                                    cx,
                                    iy,
                                    cw,
                                    row_h,
                                    ph,
                                    &chip_st,
                                    ex.box_bg.unwrap_or(blend(bg, st.fg, 0.08)),
                                    ex.box_fg.unwrap_or(st.fg),
                                    align,
                                    4.0,
                                    0.0,
                                    ph * 0.75,
                                    false,
                                );
                            }
                            ColumnStyle::Tags => {
                                draw_tag_cell(g, cache, cell, cx, iy, cw, row_h, &chip_st, st, fg, extra.radius);
                            }
                            // `suffix-map`: "$ 4.997.500 ▼" con el signo más
                            // chico y de su color.
                            _ if suffix_of(ex.suffix_map.as_deref(), cell).is_some() => {
                                let (main, sign, color) = suffix_of(ex.suffix_map.as_deref(), cell).unwrap();
                                let main_st = if style == ColumnStyle::Strong { strong_st } else { st };
                                let mut small = main_st.clone();
                                small.font_size = (main_st.font_size - 2).max(7);
                                let font = get_font(cache, &main_st.font_family, main_st.font_size, main_st.font_bold);
                                let sfont = get_font(cache, &small.font_family, small.font_size, small.font_bold);
                                if !font.is_null() && !sfont.is_null() {
                                    let mw = g.measure_text(main, font);
                                    let sw = g.measure_text(sign, sfont);
                                    let total = mw + sw;
                                    let left = match align {
                                        HAlign::Left => cx,
                                        HAlign::Center => cx + (cw - total) * 0.5,
                                        HAlign::Right => cx + cw - total,
                                    }
                                    .max(cx);
                                    draw_text(g, cache, main, left, iy, mw + 1.0, row_h - 2.0, main_st, fg, HAlign::Left, VAlign::Middle);
                                    draw_text(g, cache, sign, left + mw, iy, sw + 1.0, row_h - 2.0, &small, color, HAlign::Left, VAlign::Middle);
                                }
                            }
                            // `"CASA CENTRAL\tNIS 1000339"`: lo que sigue al
                            // tabulador va apagado y más chico, pegado al texto.
                            _ if cell.contains('\t') => {
                                let (main, extra) = cell.split_once('\t').unwrap_or((cell, ""));
                                let main_st = if style == ColumnStyle::Strong { strong_st } else { st };
                                let font = get_font(cache, &main_st.font_family, main_st.font_size, main_st.font_bold);
                                let mw = if font.is_null() { 0.0 } else { g.measure_text(main, font) + 6.0 };
                                draw_text_trimmed(
                                    g, cache, main, cx, iy, mw.min(cw), row_h - 2.0, main_st, fg,
                                    HAlign::Left, VAlign::Middle,
                                );
                                let mut small = st.clone();
                                small.font_size = (st.font_size - 2).max(8);
                                let ex_x = cx + mw + 6.0;
                                if ex_x < cx + cw {
                                    draw_text_trimmed(
                                        g, cache, extra.trim(), ex_x, iy, cx + cw - ex_x, row_h - 2.0,
                                        &small, st.muted, HAlign::Left, VAlign::Middle,
                                    );
                                }
                            }
                            _ => draw_text_trimmed(
                                g,
                                cache,
                                cell,
                                cx,
                                iy,
                                cw,
                                row_h - 2.0,
                                if style == ColumnStyle::Strong { strong_st } else { st },
                                fg,
                                align,
                                VAlign::Middle,
                            ),
                        }
                    }
                    if ctl.grid_lines {
                        g.draw_line(
                            x + pad,
                            iy + row_h - 2.0,
                            x + pad + inner_w,
                            iy + row_h - 2.0,
                            1.0,
                            line,
                        );
                    }
                    if let Some(c) = row_line {
                        g.fill_rect(x + pad, iy + row_h - 1.0, inner_w, 1.0, c);
                    }
                    // Barra de acento a la izquierda: siempre con
                    // `selection-bar`; si no, sólo cuando un fondo propio
                    // tapa la selección.
                    if selected {
                        if let Some(c) = ex.selection_bar {
                            g.fill_rect(x + pad, iy, 3.0, fill_h, c);
                        } else if ctl.row_has_custom_back(r0) {
                            g.fill_rect(x + pad, iy, 3.0, row_h - 2.0, st.accent);
                        }
                    }
                }
                if let Some(hg) = hgeom {
                    g.reset_clip();
                    draw_hscrollbar(g, &hg, &st);
                }
                if let Some(geom) = ctl.scroll_geom(pad as i32, ctl.head_h()) {
                    draw_scrollbar(g, &geom, &st);
                }
            }
            ControlKind::Picture => {
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                let pad = st.padding as f32;
                let iw = w - pad * 2.0;
                let ih = h - pad * 2.0;
                let mut drawn = false;
                if let Some(img) = cache.image_for(g, ctl, iw, ih) {
                    // Preserve aspect ratio (letterbox).
                    let (dw, dh) = match img.size() {
                        Some((sw, sh)) if sw > 0 && sh > 0 => {
                            let scale = (iw / sw as f32).min(ih / sh as f32);
                            (sw as f32 * scale, sh as f32 * scale)
                        }
                        _ => (iw, ih),
                    };
                    let dx = x + pad + (iw - dw) / 2.0;
                    let dy = y + pad + (ih - dh) / 2.0;
                    g.draw_image(img.as_ptr(), dx as i32, dy as i32, dw as i32, dh as i32);
                    drawn = true;
                }
                if !drawn {
                    // Simple picture placeholder (sun + mountains).
                    let cx = x + w / 2.0;
                    let cy = y + h / 2.0;
                    let icon = st.muted;
                    g.fill_ellipse(
                        cx + iw * 0.18,
                        cy - ih * 0.22,
                        8.0,
                        8.0,
                        with_alpha(icon, 160),
                    );
                    g.draw_line(
                        cx - iw * 0.26,
                        cy + ih * 0.18,
                        cx - iw * 0.02,
                        cy - ih * 0.10,
                        2.0,
                        with_alpha(icon, 160),
                    );
                    g.draw_line(
                        cx - iw * 0.02,
                        cy - ih * 0.10,
                        cx + iw * 0.20,
                        cy + ih * 0.18,
                        2.0,
                        with_alpha(icon, 160),
                    );
                    g.draw_line(
                        cx - iw * 0.26,
                        cy + ih * 0.18,
                        cx + iw * 0.26,
                        cy + ih * 0.18,
                        2.0,
                        with_alpha(icon, 160),
                    );
                    let name = std::path::Path::new(&ctl.path)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| ctl.path.clone());
                    draw_text(
                        g,
                        cache,
                        &name,
                        x + pad,
                        y + h - 24.0,
                        iw,
                        20.0,
                        &st,
                        st.muted,
                        HAlign::Center,
                        VAlign::Middle,
                    );
                }
            }
            ControlKind::Progress => {
                fill_box(g, x, y, w, h, r, &st);
                let max = if ctl.max > ctl.min { ctl.max } else { 100 };
                let pct = ((ctl.value - ctl.min) as f32 / (max - ctl.min) as f32).clamp(0.0, 1.0);
                if pct > 0.0 {
                    let fw = (w * pct).max(2.0);
                    g.fill_round_rect_gradient(x, y, fw, h, r, st.accent, lighten(st.accent, 0.28));
                }
                if h >= 18.0 {
                    let label = format!("{}%", (pct * 100.0).round() as i32);
                    draw_text(
                        g,
                        cache,
                        &label,
                        x,
                        y,
                        w,
                        h,
                        &st,
                        0xFFFF_FFFF,
                        HAlign::Center,
                        VAlign::Middle,
                    );
                }
            }
            ControlKind::HtmlView => {
                fill_box(g, x, y, w, h, r, &st);
                let pad = st.padding as f32;
                if let Some(doc) = &ctl.html_doc {
                    let (vw, vh) = ((w - pad * 2.0).max(1.0), (h - pad * 2.0).max(1.0));
                    g.clip_rect(x + pad, y + pad, vw, vh);
                    html::paint(g, doc, x + pad, y + pad, (ctl.scroll as i32 * HTML_ROW_H) as f32, vh);
                    g.reset_clip();
                }
                stroke_box(g, x, y, w, h, r, &st);
                if let Some(geom) = ctl.scroll_geom(pad as i32, 0) {
                    draw_scrollbar(g, &geom, &st);
                }
            }
            ControlKind::ProgressRing => {
                if st.bg.is_some() || st.border.is_some() {
                    fill_box(g, x, y, w, h, r, &st);
                }
                let max = if ctl.max > ctl.min { ctl.max } else { 100 };
                let pct = ((ctl.value - ctl.min) as f32 / (max - ctl.min) as f32).clamp(0.0, 1.0);
                let side = w.min(h);
                let t = st.ext.thickness.map_or((side * 0.06).max(4.0), |v| v.max(1) as f32);
                // El trazo se centra en el borde de la elipse: se encoge t/2 por lado.
                let d = (side - t - 2.0).max(1.0);
                let (rx, ry) = (x + (w - d) / 2.0, y + (h - d) / 2.0);
                let track = st.ext.track_color.unwrap_or(self.theme.border);
                g.stroke_ellipse(rx, ry, d, d, t, track);
                // Desde las 12 en sentido horario. `countdown`: el tramo lleno es
                // lo que falta, y el vacio avanza desde las 12.
                let (start, fill) = if st.ext.countdown == Some(true) {
                    (360.0 * pct, 1.0 - pct)
                } else {
                    (0.0, pct)
                };
                if fill > 0.0 {
                    g.stroke_arc(rx, ry, d, d, start - 90.0, 360.0 * fill, t, st.accent);
                }
                let label = if ctl.text.is_empty() {
                    let shown = if st.ext.countdown == Some(true) { 1.0 - pct } else { pct };
                    format!("{}%", (shown * 100.0).round() as i32)
                } else {
                    ctl.text.clone()
                };
                let main_h = st.font_size as f32 * 1.35;
                let mut sub = st.clone();
                sub.font_family = self.theme.font_family.to_string();
                sub.font_bold = false;
                sub.font_size = st.ext.subtitle_size.unwrap_or(st.font_size * 3 / 10).max(6);
                let subtitle = st.ext.subtitle.clone().unwrap_or_default();
                let sub_h = if subtitle.is_empty() { 0.0 } else { sub.font_size as f32 * 1.5 };
                let top = y + (h - main_h - sub_h) / 2.0;
                draw_text(g, cache, &label, x, top, w, main_h, &st, st.fg, HAlign::Center, VAlign::Middle);
                if sub_h > 0.0 {
                    draw_text(g, cache, &subtitle, x, top + main_h, w, sub_h, &sub, st.muted, HAlign::Center, VAlign::Middle);
                }
            }
            ControlKind::UpDown => {
                let border = st.border.unwrap_or(self.theme.border);
                let half = (h / 2.0).floor();
                for (i, top) in [y, y + half].into_iter().enumerate() {
                    g.fill_round_rect(x, top, w, half, 2.0, st.bg.unwrap_or(self.theme.input));
                    g.stroke_round_rect(x + 0.5, top + 0.5, w - 1.0, half - 1.0, 2.0, 1.0, border);
                    // Chevron: `^` on top, `v` below.
                    let (cx, cy) = (x + w / 2.0, top + half / 2.0);
                    let d = (w.min(half) / 4.0).max(2.0);
                    let dy = if i == 0 { d / 2.0 } else { -d / 2.0 };
                    g.draw_line(cx - d, cy + dy, cx, cy - dy, 1.5, st.fg);
                    g.draw_line(cx, cy - dy, cx + d, cy + dy, 1.5, st.fg);
                }
            }
            ControlKind::Splitter => {
                let active = ctl.hovered
                    || self.split_drag.as_ref().is_some_and(|drag| drag.id == ctl.id);
                let (t, color) = if active {
                    (3.0, st.accent)
                } else {
                    (1.0, st.border.unwrap_or(self.theme.border))
                };
                if ctl.w <= ctl.h {
                    g.fill_round_rect((x + (w - t) / 2.0).floor(), y, t, h, 0.0, color);
                } else {
                    g.fill_round_rect(x, (y + (h - t) / 2.0).floor(), w, t, 0.0, color);
                }
            }
            ControlKind::Slider => {
                let track_h = 6.0;
                let ty = y + h / 2.0 - track_h / 2.0;
                let pad = 8.0;
                let track_w = w - pad * 2.0;
                let range = if ctl.max > ctl.min {
                    ctl.max - ctl.min
                } else {
                    100
                };
                let pct = ((ctl.value - ctl.min) as f32 / range as f32).clamp(0.0, 1.0);
                g.fill_round_rect(
                    x + pad,
                    ty,
                    track_w,
                    track_h,
                    track_h / 2.0,
                    st.ext.track_color.unwrap_or(self.theme.input),
                );
                g.fill_round_rect(
                    x + pad,
                    ty,
                    (track_w * pct).max(track_h),
                    track_h,
                    track_h / 2.0,
                    st.accent,
                );
                let cx = x + pad + track_w * pct;
                let thumb_r = if ctl.hovered || ctl.pressed { 9.0 } else { 8.0 };
                g.shadow_round_rect(
                    cx - thumb_r,
                    y + h / 2.0 - thumb_r,
                    thumb_r * 2.0,
                    thumb_r * 2.0,
                    thumb_r,
                    6,
                    2,
                    with_alpha(0x0000_0000, 90),
                );
                g.fill_ellipse(
                    cx - thumb_r,
                    y + h / 2.0 - thumb_r,
                    thumb_r * 2.0,
                    thumb_r * 2.0,
                    st.accent,
                );
                g.stroke_ellipse(
                    cx - thumb_r,
                    y + h / 2.0 - thumb_r,
                    thumb_r * 2.0,
                    thumb_r * 2.0,
                    2.0,
                    with_alpha(0xFFFF_FFFF, 120),
                );
            }
            ControlKind::Sidebar => {
                fill_box(g, x, y, w, h, r, &st);
                stroke_box(g, x, y, w, h, r, &st);
                let pad = st.padding as f32;
                let expanded = ctl.sidebar_always_expanded || ctl.w > ctl.sidebar_collapsed_w.max(1);
                let icon_side = if ctl.icon_size > 0 {
                    ctl.icon_size.clamp(12, 36) as f32
                } else {
                    20.0
                };
                // Header/footer are separate from the items area. When fixed
                // they are painted outside the clip; otherwise they scroll
                // with the item list.
                let header_h = ctl.sidebar_header_h() as f32;
                let footer_h = ctl.sidebar_footer_h() as f32;
                let fixed_top = ctl.sidebar_fixed_top() as f32;
                let fixed_bottom = ctl.sidebar_fixed_bottom() as f32;
                let viewport_y = y + fixed_top;
                let viewport_h = (h - fixed_top - fixed_bottom).max(1.0);
                let scroll = ctl.sidebar_scroll.clamp(0, ctl.sidebar_max_scroll());
                let content_h = ctl.sidebar_rows_height() + 16;
                if !ctl.sidebar_header.is_empty() && ctl.sidebar_header_fixed {
                    g.fill_rect(x + 1.0, y, w - 2.0, header_h, with_alpha(st.fg, 8));
                    g.clip_rect(x + 1.0, y, w - 2.0, header_h);
                    draw_text(
                        g,
                        cache,
                        &ctl.sidebar_header,
                        x + pad,
                        y,
                        (w - pad * 2.0).max(1.0),
                        header_h,
                        &st,
                        st.fg,
                        HAlign::Left,
                        VAlign::Middle,
                    );
                    g.reset_clip();
                }
                if !ctl.sidebar_footer.is_empty() && ctl.sidebar_footer_fixed {
                    g.fill_rect(
                        x + 1.0,
                        y + h - footer_h,
                        w - 2.0,
                        footer_h,
                        with_alpha(st.fg, 8),
                    );
                    g.clip_rect(x + 1.0, y + h - footer_h, w - 2.0, footer_h);
                    draw_text(
                        g,
                        cache,
                        &ctl.sidebar_footer,
                        x + pad,
                        y + h - footer_h,
                        (w - pad * 2.0).max(1.0),
                        footer_h,
                        &st,
                        st.muted,
                        HAlign::Left,
                        VAlign::Middle,
                    );
                    g.reset_clip();
                }
                // Modo pestañas: la pestaña elegida llega al borde derecho y sus
                // curvas salen por arriba y por abajo, así que no se recorta el
                // último píxel.
                let tab_mode = st.ext.tab_selection == Some(true);
                let tab_r = st.ext.tab_radius.unwrap_or(14).max(0) as f32;
                if tab_mode {
                    g.clip_rect(x, viewport_y, w, viewport_h);
                } else {
                    g.clip_rect(x + 1.0, viewport_y + 1.0, w - 2.0, viewport_h - 2.0);
                }
                let mut top = viewport_y + pad - scroll as f32;
                if !ctl.sidebar_header.is_empty() && !ctl.sidebar_header_fixed {
                    g.fill_rect(x + 1.0, top, w - 2.0, header_h, with_alpha(st.fg, 8));
                    draw_text(
                        g,
                        cache,
                        &ctl.sidebar_header,
                        x + pad,
                        top,
                        (w - pad * 2.0).max(1.0),
                        header_h,
                        &st,
                        st.fg,
                        HAlign::Left,
                        VAlign::Middle,
                    );
                    top += header_h;
                }
                for (index, item) in ctl.sidebar_items.iter().enumerate() {
                    let row_h = if item.height > 0 {
                        item.height as f32
                    } else if item.divider {
                        9.0
                    } else if item.section {
                        26.0
                    } else {
                        36.0
                    };
                    if item.divider {
                        g.draw_line(
                            x + pad + 4.0,
                            top + row_h * 0.5,
                            x + w - pad - 4.0,
                            top + row_h * 0.5,
                            1.0,
                            with_alpha(st.muted, 90),
                        );
                        top += row_h;
                        continue;
                    }
                    let selected = ctl.sidebar_selected == index;
                    let hovered = ctl.sidebar_hover == index && ctl.hovered;
                    if item.section {
                        if expanded {
                            // `header-font-size`/`header-color` dan a los
                            // títulos de sección su propio tamaño (en negrita).
                            let mut sec_st = st.clone();
                            if let Some(sz) = st.ext.header_font_size {
                                sec_st.font_size = sz;
                                sec_st.font_bold = true;
                            }
                            draw_text(
                                g,
                                cache,
                                &item.text.to_uppercase(),
                                x + pad + 4.0,
                                top,
                                (w - pad * 2.0 - 8.0).max(1.0),
                                row_h,
                                &sec_st,
                                st.ext.header_fg.unwrap_or(st.muted),
                                HAlign::Left,
                                if st.ext.header_font_size.is_some() {
                                    VAlign::Bottom
                                } else {
                                    VAlign::Middle
                                },
                            );
                        }
                        top += row_h;
                        continue;
                    }
                    if tab_mode && (selected || hovered) {
                        // Pestaña: de `padding` al borde derecho, 4 px de aire
                        // arriba y abajo; la elegida con curvas cóncavas.
                        let (ty, th) = (top + 4.0, (row_h - 8.0).max(1.0));
                        let fill = if selected {
                            st.ext.selection_bg.unwrap_or(st.accent)
                        } else {
                            st.ext.hover_bg.unwrap_or(with_alpha(0xFFFF_FFFF, 26))
                        };
                        g.fill_tab_flared(x + pad, ty, x + w - (x + pad), th, tab_r, if selected { tab_r } else { 0.0 }, fill);
                        // `selection-bar`: marca de 4 x 24 px pegada al borde izquierdo.
                        if let (true, Some(c)) = (selected, st.ext.selection_bar) {
                            // Medio óvalo: la mitad izquierda queda fuera del recorte.
                            g.fill_round_rect(x - 4.0, ty + th * 0.5 - 12.0, 8.0, 24.0, 4.0, c);
                        }
                    } else if selected || hovered {
                        g.fill_round_rect(
                            x + pad,
                            top + 2.0,
                            (w - pad * 2.0).max(1.0),
                            row_h - 4.0,
                            8.0,
                            if selected {
                                st.ext.selection_bg.unwrap_or(with_alpha(st.accent, 210))
                            } else {
                                with_alpha(st.fg, 32)
                            },
                        );
                        // `selection-bar`: acento de 3 px a la izquierda.
                        if let (true, Some(c)) = (selected, st.ext.selection_bar) {
                            g.fill_round_rect(x + pad, top + 2.0, 3.0, row_h - 4.0, 1.5, c);
                        }
                    }
                    let fg = if selected {
                        st.ext.selection_fg.unwrap_or(if st.ext.selection_bg.is_some() {
                            st.fg
                        } else {
                            st.accent_fg
                        })
                    } else if hovered {
                        st.ext.hover_fg.unwrap_or(st.fg)
                    } else {
                        st.fg
                    };
                    let icon_x = if tab_mode && !expanded {
                        // Centrado en la pestaña (de `padding` al borde, menos 8 px).
                        x + pad + ((w - pad - 8.0) - icon_side) * 0.5
                    } else if expanded {
                        x + pad + 10.0
                    } else {
                        x + (w - icon_side) * 0.5
                    };
                    let icon_y = top + (row_h - icon_side) * 0.5;
                    let mut drew_icon = false;
                    if !item.icon.is_empty() {
                        if let Some(image) = cache.image_for_path(g, &item.icon, icon_side, icon_side) {
                            if st.ext.icon_tint == Some(true) {
                                g.draw_image_tinted(
                                    image.as_ptr(),
                                    icon_x.round() as i32,
                                    icon_y.round() as i32,
                                    icon_side as i32,
                                    icon_side as i32,
                                    fg,
                                );
                            } else {
                                g.draw_image(
                                    image.as_ptr(),
                                    icon_x as i32,
                                    icon_y as i32,
                                    icon_side as i32,
                                    icon_side as i32,
                                );
                            }
                            drew_icon = true;
                        }
                    }
                    if !drew_icon {
                        let letter = item.text.chars().next().unwrap_or('•');
                        draw_text(
                            g,
                            cache,
                            &letter.to_string(),
                            icon_x,
                            icon_y,
                            icon_side,
                            icon_side,
                            &st,
                            fg,
                            HAlign::Center,
                            VAlign::Middle,
                        );
                    }
                    if expanded {
                        let text_x = x + pad + 10.0 + icon_side + 10.0;
                        // `*3` = badge de aviso (`badge-alert-background`).
                        let (badge, alert) = match item.badge.strip_prefix('*') {
                            Some(b) => (b, true),
                            None => (item.badge.as_str(), false),
                        };
                        let mut badge_st = st.clone();
                        badge_st.font_size = (st.font_size - 2).max(8);
                        let bfont = get_font(cache, &badge_st.font_family, badge_st.font_size, false);
                        let bw = if badge.is_empty() || bfont.is_null() {
                            0.0
                        } else {
                            (g.measure_text_exact(badge, bfont) + 14.0).max(22.0)
                        };
                        let badge_w = if badge.is_empty() { 0.0 } else { bw + 2.0 };
                        draw_text(
                            g,
                            cache,
                            &item.text,
                            text_x,
                            top,
                            (w - (text_x - x) - pad - badge_w - 6.0).max(1.0),
                            row_h,
                            &st,
                            fg,
                            HAlign::Left,
                            VAlign::Middle,
                        );
                        if !badge.is_empty() {
                            let bh = 18.0;
                            let bx = x + w - pad - bw - 6.0;
                            let by = top + (row_h - bh) * 0.5;
                            // Seleccionado o de aviso: badge lleno; el resto
                            // usa `badge-background`/`badge-color` (si están).
                            let (bbg, bfg) = if alert {
                                (st.ext.badge_alert_bg.unwrap_or(st.accent), st.accent_fg)
                            } else if selected {
                                (st.accent, st.accent_fg)
                            } else {
                                (
                                    st.ext.badge_bg.unwrap_or(st.accent),
                                    st.ext.badge_fg.unwrap_or(st.accent_fg),
                                )
                            };
                            g.fill_round_rect(bx, by, bw, bh, 9.0, bbg);
                            draw_text(
                                g,
                                cache,
                                badge,
                                bx,
                                by,
                                bw,
                                bh,
                                &badge_st,
                                bfg,
                                HAlign::Center,
                                VAlign::Middle,
                            );
                        }
                    }
                    top += row_h;
                }
                if !ctl.sidebar_footer.is_empty() && !ctl.sidebar_footer_fixed {
                    g.fill_rect(x + 1.0, top, w - 2.0, footer_h, with_alpha(st.fg, 8));
                    draw_text(
                        g,
                        cache,
                        &ctl.sidebar_footer,
                        x + pad,
                        top,
                        (w - pad * 2.0).max(1.0),
                        footer_h,
                        &st,
                        st.muted,
                        HAlign::Left,
                        VAlign::Middle,
                    );
                }
                g.reset_clip();
                let content_hf = content_h as f32;
                if content_hf > viewport_h {
                    let track_x = x + w - 7.0;
                    let track_y = viewport_y + 6.0;
                    let track_h = (viewport_h - 12.0).max(20.0);
                    g.fill_round_rect(
                        track_x,
                        track_y,
                        4.0,
                        track_h,
                        2.0,
                        with_alpha(st.fg, 18),
                    );
                    let thumb_h = (track_h * viewport_h / content_hf).max(24.0).min(track_h);
                    let thumb_y = track_y
                        + (track_h - thumb_h)
                            * (scroll as f32 / (content_hf - viewport_h).max(1.0)).clamp(0.0, 1.0);
                    g.fill_round_rect(
                        track_x,
                        thumb_y,
                        4.0,
                        thumb_h,
                        2.0,
                        with_alpha(st.fg, 110),
                    );
                }
            }
            ControlKind::Tab => {
                let header_h = 36.0;
                let widths = ctl.tab_widths();
                let mut tx = x;
                for (i, tab) in ctl.tabs.iter().enumerate() {
                    let tw = *widths.get(i).unwrap_or(&90) as f32;
                    let active = i == ctl.active;
                    if active {
                        g.fill_round_rect(
                            tx,
                            y,
                            tw,
                            header_h + 4.0,
                            r * 0.7,
                            st.bg.unwrap_or(self.theme.panel),
                        );
                        g.fill_rect(tx, y + header_h - 2.0, tw, 3.0, st.accent);
                    }
                    draw_text(
                        g,
                        cache,
                        tab,
                        tx + 8.0,
                        y,
                        tw - 16.0,
                        header_h,
                        &st,
                        if active { st.fg } else { st.muted },
                        HAlign::Center,
                        VAlign::Middle,
                    );
                    tx += tw;
                }
                // Content panel.
                let cy = y + header_h;
                let ch = h - header_h;
                if ch > 0.0 {
                    fill_box(g, x, cy, w, ch, r, &st);
                    stroke_box(g, x, cy, w, ch, r, &st);
                }
            }
        }
    }

    unsafe fn run_message_loop(
        &mut self,
        hwnd_tx: mpsc::Sender<isize>,
        cmd_rx: mpsc::Receiver<GuiCmd>,
    ) {
        self.cmd_rx = Some(cmd_rx);
        let class_name = wide("ArkGuiWindow");
        let hinst = GetModuleHandleW(std::ptr::null());
        let cursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        // Icono oficial de la aplicación (recurso 1 del `.exe`): es el que sale
        // en la barra de título, en la barra de tareas y en Alt+Tab.
        let icon = ark_win::app_icon();
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfn_wnd_proc: Some(wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: icon,
            h_cursor: cursor,
            h_brush: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: icon,
        };
        RegisterClassExW(&wc);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        // `width`/`height` are client-area sizes (like AHK's GUI size), so ask
        // Windows for the full window rect that yields that client rect.
        let (style, ex_style) = window_styles_for(
            self.caption,
            self.native_title_bar,
            self.tool_window,
            self.visible,
            !self.parent_hwnd.is_null(),
        );
        let style = if self.resizable {
            style
        } else {
            style & !(WS_THICKFRAME | ark_win::WS_MAXIMIZEBOX)
        };
        let style = (style | self.style_add) & !self.style_remove;
        let ex_style = (ex_style | self.ex_style_add) & !self.ex_style_remove;
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        AdjustWindowRectEx(
            &mut frame,
            style,
            (!self.menu_bar.is_null()) as BOOL,
            ex_style,
        );
        let win_w = frame.right - frame.left;
        let win_h =
            frame.bottom - frame.top + custom_title_bar_height(self.caption, self.native_title_bar);
        let (px, py) = if self.parent_hwnd.is_null() {
            (
                ((screen_w - win_w) / 2).max(40),
                ((screen_h - win_h) / 2).max(40),
            )
        } else {
            (self.initial_x, self.initial_y)
        };
        let title = wide(&self.title);
        OPEN_WINDOWS.fetch_add(1, Ordering::SeqCst);
        let hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            px,
            py,
            win_w,
            win_h,
            if self.owner_hwnd.is_null() {
                self.parent_hwnd
            } else {
                self.owner_hwnd
            },
            self.menu_bar,
            hinst,
            std::ptr::null_mut(),
        );
        self.hwnd = hwnd;
        // El icono va también por `WM_SETICON`: el de la clase basta casi
        // siempre, pero si `RegisterClassExW` encontró la clase ya registrada
        // (segunda ventana del proceso) el `hIcon` de este registro se ignora.
        if !icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG, icon as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL, ark_win::small_app_icon() as isize);
        }
        // Windows vuelve a poner `WS_CAPTION` en cualquier ventana superpuesta
        // que conserve `WS_THICKFRAME`, así que quitarlo antes de crear no
        // sirve: hay que hacerlo después y pedir que recalcule el marco. El
        // alto adicional reservado para la barra propia queda dentro del área
        // cliente; las coordenadas/tamaño del script siguen excluyéndolo.
        if (!self.caption || !self.native_title_bar) && self.style_add & WS_CAPTION != WS_CAPTION {
            let current = GetWindowLongPtrW(hwnd, GWL_STYLE) as DWORD;
            SetWindowLongPtrW(hwnd, GWL_STYLE, (current & !WS_CAPTION) as isize);
            frame = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            AdjustWindowRectEx(
                &mut frame,
                current & !WS_CAPTION,
                (!self.menu_bar.is_null()) as BOOL,
                ex_style,
            );
            frame.bottom += custom_title_bar_height(self.caption, self.native_title_bar);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                frame.right - frame.left,
                frame.bottom - frame.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        // `AlwaysOnTop` (`Gui("AlwaysOnTop …")`) pin the window above every
        // other. Done after the caption restyle, which repaints the frame with
        // `SWP_NOZORDER` and would otherwise drop the topmost state.
        if self.always_on_top {
            SetWindowPos(
                hwnd,
                ark_win::HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let ctx = Box::into_raw(Box::new(Ctx {
            window: self as *mut GuiWindow,
        }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx as isize);
        if self.has_custom_title_bar() {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        // A window born visible (`.arkui`) never goes through `Show`: activate
        // it here, or the keyboard stays in the window that launched the script.
        if self.visible && self.parent_hwnd.is_null() && !self.tool_window {
            ark_win::force_foreground(hwnd);
        }
        set_dark_title_bar(hwnd, !is_light(self.theme.bg));
        let _ = hwnd_tx.send(hwnd as isize);
        UpdateWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        OPEN_WINDOWS.fetch_sub(1, Ordering::SeqCst);
        let _ = Box::from_raw(ctx);
    }

    fn drain_commands(&mut self) {
        let cmds: Vec<GuiCmd> = if let Some(rx) = &self.cmd_rx {
            let mut v = Vec::new();
            while let Ok(cmd) = rx.try_recv() {
                v.push(cmd);
            }
            v
        } else {
            Vec::new()
        };
        let was_dark = !is_light(self.theme.bg);
        // Si solo cambió el contenido de algunos controles (un reloj, un
        // progreso) se repintan ellos y no toda la ventana.
        let light: Option<Vec<String>> = cmds
            .iter()
            .map(|cmd| match cmd {
                GuiCmd::SetText { id, .. } | GuiCmd::SetImage { id, .. } | GuiCmd::SetValue { id, .. } => {
                    self.index_of(id).map(|_| id.clone())
                }
                _ => None,
            })
            .collect();
        self.quiet.set(light.is_some());
        self.dock_rest();
        for cmd in cmds {
            match cmd {
                // Native `Gui()` windows only (`native.rs`).
                GuiCmd::SetFont { .. } | GuiCmd::SetControlBack { .. } | GuiCmd::WatchCommand { .. } => {}
                GuiCmd::SetText { id, text } => self.set_text(&id, &text),
                GuiCmd::SetImage { id, path } => {
                    if let Some(index) = self.index_of(&id) {
                        self.controls[index].path = path;
                        self.invalidate();
                    }
                }
                GuiCmd::SetClipParent { id, parent, part } => {
                    if let Some(index) = self.index_of(&id) {
                        self.controls[index].clip_parent = Some(parent);
                        self.controls[index].clip_part = Some(part);
                        self.controls[index].clip_base_y = self.controls[index].y;
                        self.relayout_sidebars();
                        self.invalidate();
                    }
                }
                GuiCmd::AddSidebarItem { id, item } => {
                    if let Some(index) = self.index_of(&id) {
                        self.controls[index].sidebar_items.push(item);
                        self.invalidate();
                    }
                }
                GuiCmd::SetSidebarBadge { id, index, badge } => {
                    if let Some(i) = self.index_of(&id) {
                        if let Some(item) = self.controls[i].sidebar_items.get_mut(index) {
                            item.badge = badge;
                            self.invalidate();
                        }
                    }
                }
                GuiCmd::ClearSidebar { id } => {
                    if let Some(index) = self.index_of(&id) {
                        self.controls[index].sidebar_items.clear();
                        self.controls[index].sidebar_selected = usize::MAX;
                        self.controls[index].sidebar_hover = usize::MAX;
                        self.invalidate();
                    }
                }
                GuiCmd::QuerySidebarHandler { id, event, reply } => {
                    let handler = self
                        .index_of(&id)
                        .and_then(|index| {
                            let item = self.controls[index]
                                .sidebar_items
                                .get(self.controls[index].sidebar_selected)?;
                            Some(if event == "change" {
                                item.on_change.clone()
                            } else {
                                item.handler.clone()
                            })
                        })
                        .unwrap_or_default();
                    let _ = reply.send(handler);
                }
                GuiCmd::SetSidebar {
                    id,
                    items,
                    expanded_width,
                    expand_on_hover,
                    always_expanded,
                    float,
                    right,
                    offset_x,
                    offset_y,
                    animation_ms,
                    header,
                    footer,
                    header_height,
                    footer_height,
                    header_fixed,
                    footer_fixed,
                } => {
                    if let Some(index) = self.index_of(&id) {
                        let c = &mut self.controls[index];
                        c.sidebar_base_x = c.x;
                        c.sidebar_base_y = c.y;
                        c.sidebar_collapsed_w = c.w;
                        c.sidebar_expanded_w = expanded_width.max(c.w);
                        c.sidebar_expand_on_hover = expand_on_hover;
                        c.sidebar_always_expanded = always_expanded;
                        c.sidebar_items = items;
                        c.sidebar_selected = usize::MAX;
                        c.sidebar_scroll = 0;
                        c.sidebar_float = float;
                        c.sidebar_right = right;
                        c.sidebar_offset_x = offset_x;
                        c.sidebar_offset_y = offset_y;
                        c.sidebar_animation_ms = animation_ms.max(0);
                        c.sidebar_header = header;
                        c.sidebar_footer = footer;
                        c.sidebar_header_height = header_height.max(0);
                        c.sidebar_footer_height = footer_height.max(0);
                        c.sidebar_header_fixed = header_fixed;
                        c.sidebar_footer_fixed = footer_fixed;
                        if c.sidebar_always_expanded {
                            c.w = c.sidebar_expanded_w;
                        }
                        c.sidebar_target_w = c.w;
                        self.relayout_sidebars();
                        self.invalidate();
                    }
                }
                GuiCmd::SetTheme(t) => self.theme = t,
                GuiCmd::SetDesignGrid(grid) => self.design_grid = grid,
                GuiCmd::SetDesignSelection(selection) => self.design_selection = selection,
                GuiCmd::LoadSkin { skin } => {
                    self.skin = skin;
                    // P-35: un color fijo puesto por el script (`#FFCCCC`) se
                    // eligió *para el tema anterior*; al cambiar de skin se
                    // queda desentonando. Se descarta. Los simbólicos (`ok`,
                    // `error`, `sel`) se conservan: se resuelven contra el tema
                    // nuevo cada vez que se pintan.
                    if self.keep_symbolic_colors() {
                        self.invalidate();
                    }
                }
                GuiCmd::AddControl { control, panel } => {
                    self.add_control_in(panel.as_deref(), control)
                }
                GuiCmd::RemoveControl { id } => self.remove_control(&id),
                GuiCmd::AddPanel {
                    id,
                    x,
                    y,
                    w,
                    h,
                    visible,
                    dismiss,
                    radius,
                    anchor,
                    class,
                    drag,
                } => {
                    let mut panel = Panel::new(&id, x, y, w, h);
                    panel.visible = visible;
                    panel.dismiss = dismiss;
                    panel.radius = radius;
                    panel.drag = drag.max(0);
                    panel.geom.anchor = anchor;
                    let panel = panel.with_class(&class.unwrap_or_default());
                    if !self.add_panel(panel) {
                        // The id collides with a control: ignore it rather than
                        // creating an ambiguous target for `SetText` & co.
                    }
                }
                GuiCmd::MovePanel { id, x, y, w, h } => self.move_panel(&id, x, y, w, h),
                GuiCmd::CenterPanel { id, reply } => {
                    let rect = self.center_panel(&id);
                    let _ = reply.send(rect);
                }
                GuiCmd::PlacePanel {
                    id,
                    top_left,
                    dx,
                    dy,
                    reply,
                } => {
                    let rect = self.place_panel(&id, top_left, dx, dy);
                    let _ = reply.send(rect);
                }
                GuiCmd::SetPanelVisible { id, visible } => self.set_panel_visible(&id, visible),
                GuiCmd::DestroyPanel { id } => self.destroy_panel(&id),
                GuiCmd::SetControlStyle { id, style } => self.set_control_style(&id, style),
                GuiCmd::HtmlScrollTo { id, anchor } => {
                    if let Some(pos) = self.index_of(&id) {
                        self.controls[pos].html_goto = Some(anchor);
                    }
                }
                GuiCmd::SetSubtitle { id, text } => {
                    if let Some(pos) = self.index_of(&id) {
                        self.controls[pos].style.subtitle = Some(text);
                    }
                }
                GuiCmd::SetControlBackground { id, top, bottom } => {
                    self.set_control_background(&id, top, bottom)
                }
                GuiCmd::SetPanelBackground { id, top, bottom } => {
                    self.set_panel_background(&id, top, bottom)
                }
                GuiCmd::ApplySkin { id, rule_key } => self.apply_skin_rule(&id, &rule_key),
                GuiCmd::SetChecked { id, checked } => self.set_checked(&id, checked),
                GuiCmd::SetControlState {
                    id,
                    hovered,
                    pressed,
                    checked,
                    focused,
                } => {
                    if let Some(index) = self.index_of(&id) {
                        if let Some(value) = hovered {
                            self.controls[index].hovered = value;
                        }
                        if let Some(value) = pressed {
                            self.controls[index].pressed = value;
                        }
                        if let Some(value) = checked {
                            self.controls[index].checked = value;
                        }
                        if let Some(value) = focused {
                            self.controls[index].focused = value;
                            if value {
                                self.focus_id = Some(id.clone());
                            } else if self.focus_id.as_deref() == Some(id.as_str()) {
                                self.focus_id = None;
                            }
                        }
                        self.invalidate();
                    }
                }
                GuiCmd::SetValue { id, value } => self.set_value(&id, value),
                GuiCmd::SetItems { id, items } => self.set_items(&id, items),
                GuiCmd::SetParts { id, parts } => {
                    if let Some(i) = self.index_of(&id) {
                        self.controls[i].text = parts.first().cloned().unwrap_or_default();
                        self.controls[i].items = parts;
                    }
                }
                GuiCmd::SetStamp { id, stamp, format } => {
                    if let Some(i) = self.index_of(&id) {
                        self.controls[i].stamp = stamp;
                        if let Some(f) = format {
                            self.controls[i].date_format = f;
                        }
                    }
                }
                GuiCmd::Tree { id, action, reply } => {
                    let result = self.tree_action(&id, &action);
                    let _ = reply.send(result);
                }
                GuiCmd::List { id, action, reply } => {
                    let result = self.list_action(&id, &action);
                    let _ = reply.send(result);
                }
                GuiCmd::SetRadius { radius } => {
                    self.radius_override = if radius < 0 { None } else { Some(radius) }
                }
                GuiCmd::Focus { id } => {
                    if id.is_empty() {
                        self.set_focus(None);
                    } else {
                        self.set_focus(Some(&id));
                    }
                }
                GuiCmd::SetEnterNext { id, enabled } => {
                    if let Some(i) = self.index_of(&id) {
                        self.controls[i].enter_next = enabled;
                    }
                }
                GuiCmd::SetTitle { title } => {
                    self.title = title.clone();
                    let wide = wide(&title);
                    unsafe { SetWindowTextW(self.hwnd, wide.as_ptr()) };
                }
                GuiCmd::SetMenuBar { model, reply } => {
                    let _ = reply.send(self.set_menu_bar(model));
                }
                GuiCmd::MoveWindow { x, y, w, h } => self.move_window(x, y, w, h),
                GuiCmd::ShowWindow {
                    x,
                    y,
                    w,
                    h,
                    center,
                    no_activate,
                    state,
                } => self.show_window(x, y, w, h, center, no_activate, state),
                GuiCmd::UpdateControl { id, update } => self.update_control(&id, update),
                GuiCmd::SetMinSize { w, h } => self.set_min_size(w, h),
                GuiCmd::Track { .. } => {}
                GuiCmd::SetSelection { id, start, end } => {
                    if let Some(i) = self.index_of(&id) {
                        self.controls[i].set_selection(start, end);
                    }
                }
                GuiCmd::QuerySelection { id, reply } => {
                    let _ = reply.send(self.selection_of(&id));
                }
                GuiCmd::QueryText { id, reply } => {
                    let _ = reply.send(self.text_of(&id));
                }
                GuiCmd::QueryFocus { reply } => {
                    let _ = reply.send(self.focus_id.clone());
                }
                GuiCmd::QueryValue { id, reply } => {
                    let _ = reply.send(self.value_of(&id));
                }
                GuiCmd::QueryStamp { id, reply } => {
                    let stamp = self
                        .index_of(&id)
                        .map(|i| self.controls[i].stamp)
                        .unwrap_or(0);
                    let _ = reply.send(stamp);
                }
                GuiCmd::Close => {
                    unsafe { DestroyWindow(self.hwnd) };
                }
                GuiCmd::SetConfirmClose(v) => self.confirm_close = v,
            }
        }
        let is_dark = !is_light(self.theme.bg);
        if was_dark != is_dark {
            set_dark_title_bar(self.hwnd, is_dark);
        }
        self.dock_resume();
        self.quiet.set(false);
        match light {
            Some(ids) => ids.iter().for_each(|id| self.invalidate_control(id)),
            None => self.invalidate(),
        }
    }

    /// Render the whole window into an arbitrary device context. Used by the
    /// offscreen render probe; the normal path goes through `paint`.
    pub fn render_to(&mut self, hdc: HDC, w: i32, h: i32) {
        self.sync_list_metrics();
        self.sync_effects(std::time::Instant::now());
        // Sin ventana no hay timer: el cuadro avanza con cada llamada.
        self.tick_effects(std::time::Instant::now());
        let mut cache = self.cache.take().unwrap_or_default();
        if let Some(g) = Graphics::from_hdc(hdc) {
            self.draw(&g, &mut cache, w, h);
        }
        self.cache = Some(cache);
    }

    /// Copia `row-height` / `header-height` de la skin a cada `ListView`: el
    /// hit-test y el scroll leen esas alturas sin resolver el estilo.
    fn sync_list_metrics(&mut self) {
        for i in 0..self.controls.len() {
            if self.controls[i].kind == ControlKind::HtmlView {
                self.sync_html(i);
            }
            if self.controls[i].kind != ControlKind::ListView {
                continue;
            }
            let st = self.resolve(&self.controls[i]);
            let c = &mut self.controls[i];
            c.lv_row_h = st.ext.row_height.unwrap_or(0).max(0);
            c.lv_head_h = st.ext.header_height.unwrap_or(0).max(0);
        }
    }

    /// Rehace el diseño de un `HtmlView` si cambió el texto, el ancho o llegó
    /// una imagen, y atiende el `ScrollTo` pendiente.
    fn sync_html(&mut self, i: usize) {
        let pad = self.resolve(&self.controls[i]).padding;
        let hwnd = self.hwnd as usize;
        let c = &mut self.controls[i];
        // El lugar de la barra se reserva siempre: así el texto no salta
        // cuando aparece.
        let width = (c.w - pad * 2 - c.scroll_w - SCROLL_INSET).max(1) as f32;
        let fresh = c.html_doc.as_ref().is_some_and(|d| d.width == width && d.epoch == html::image_epoch());
        if !fresh {
            c.html_doc = Some(std::sync::Arc::new(html::layout(&c.text, width, html::Media::Screen, hwnd)));
        }
        let target = c.html_goto.take().and_then(|id| c.html_doc.as_ref()?.anchors.get(&id).copied());
        if let Some((top, bottom)) = target {
            let row = |y: f32| (y.max(0.0) / HTML_ROW_H as f32) as usize;
            c.ensure_row_visible(row(bottom) + 1);
            c.ensure_row_visible(row(top));
        }
        c.clamp_scroll();
    }

    /// Pinta la zona `dirty` (coordenadas de cliente) de la ventana.
    fn paint(&mut self, hdc: HDC, dirty: RECT) {
        self.sync_list_metrics();
        self.sync_effects(std::time::Instant::now());
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        let title_bar_height = if self.has_custom_title_bar() {
            CUSTOM_TITLE_BAR_HEIGHT.min(h.saturating_sub(1))
        } else {
            0
        };
        let update = dirty;
        // La ventana ya tiene el tamaño del lienzo salvo que haya cambiado.
        let canvas = self.canvas.take().filter(|c| (c.w, c.h) == (w, h)).or_else(|| Canvas::new(hdc, w, h));
        let Some(canvas) = canvas else {
            self.paint_fallback(hdc, w, h);
            return;
        };
        let mem = canvas.dc;
        let dirty = self.cover_glass(canvas.bits as usize, dirty, title_bar_height, w, h);
        let mut cache = self.cache.take().unwrap_or_default();
        {
            if let Some(g) = canvas.graphics() {
                g.clip_rect(
                    dirty.left as f32,
                    dirty.top as f32,
                    (dirty.right - dirty.left) as f32,
                    (dirty.bottom - dirty.top) as f32,
                );
                self.paint_clip = Some(RECT {
                    top: dirty.top - title_bar_height,
                    bottom: dirty.bottom - title_bar_height,
                    ..dirty
                });
                if title_bar_height > 0 {
                    if dirty.top < title_bar_height {
                        self.draw_custom_title_bar(&g, &mut cache, mem, w);
                    }
                    g.translate(0.0, title_bar_height as f32);
                    self.draw(&g, &mut cache, w, h - title_bar_height);
                } else {
                    self.draw(&g, &mut cache, w, h);
                }
                self.paint_clip = None;
            } else {
                paint_bg_fallback(mem, w, h, self.theme.bg);
            }
            // The Graphics context is dropped here, flushing GDI+ output.
        }
        self.cache = Some(cache);
        glass::end();
        unsafe {
            let (x, y) = (dirty.left, dirty.top);
            // El HDC de WM_PAINT recorta a la zona pedida: lo que creció por un
            // vidrio va directo a la ventana.
            let grew = (dirty.left, dirty.top, dirty.right, dirty.bottom)
                != (update.left, update.top, update.right, update.bottom);
            let target = if grew { GetDC(self.hwnd) } else { hdc };
            BitBlt(target, x, y, dirty.right - x, dirty.bottom - y, mem, x, y, SRCCOPY);
            if grew {
                ReleaseDC(self.hwnd, target);
            }
        }
        self.canvas = Some(canvas);
    }

    /// Un vidrio muestra lo que hay a su alrededor: la zona a pintar crece
    /// hasta donde llega el cambio en cada caja con `backdrop-filter`.
    fn cover_glass(&self, canvas: usize, dirty: RECT, title: i32, w: i32, h: i32) -> RECT {
        if !self.skin.rules.iter().any(|r| r.props.glass.is_some()) {
            return dirty;
        }
        // De atrás hacia adelante, como se pintan.
        let inside = |p: Option<&str>| {
            let own: Vec<&Control> =
                self.controls.iter().filter(|c| c.visible && !c.panel_hidden && c.panel.as_deref() == p).collect();
            own
        };
        let mut boxes = inside(None);
        for p in self.panels.iter().filter(|p| p.visible) {
            boxes.push(&p.geom);
            boxes.extend(inside(Some(&p.id)));
        }
        let glasses: Vec<_> = boxes
            .iter()
            .filter_map(|c| {
                let (blur, _) = self.resolve(c).ext.glass.filter(|f| f.0 > 0)?;
                Some(([c.x, c.y + title, c.x + c.w, c.y + c.h + title], blur))
            })
            .collect();
        let [left, top, right, bottom] =
            glass::begin(canvas, (w, h), [dirty.left, dirty.top, dirty.right, dirty.bottom], &glasses);
        RECT { left, top, right, bottom }
    }

    fn paint_fallback(&mut self, hdc: HDC, w: i32, h: i32) {
        paint_bg_fallback(hdc, w, h, self.theme.bg);
    }

    fn has_custom_title_bar(&self) -> bool {
        self.caption && !self.native_title_bar && !self.hwnd.is_null()
    }

    fn custom_menu_bounds(&self) -> Vec<(usize, i32, i32)> {
        let Some(model) = &self.menu_model else {
            return Vec::new();
        };
        let mut x = 38;
        let right = self.width - 46 * 3 - 96;
        let mut bounds = Vec::new();
        for (index, item) in model.items.iter().enumerate() {
            if matches!(&item.kind, menu::MenuKind::Separator) {
                continue;
            }
            let label_width = menu_item_width(&item.text, item.icon.is_some());
            if x + label_width > right {
                break;
            }
            bounds.push((index, x, x + label_width));
            x += label_width;
        }
        bounds
    }

    fn title_menu_hit(&self, x: i32) -> Option<usize> {
        self.custom_menu_bounds()
            .into_iter()
            .find_map(|(index, left, right)| {
                let enabled = self
                    .menu_model
                    .as_ref()
                    .and_then(|model| model.items.get(index))
                    .map(|item| item.enabled)
                    .unwrap_or(false);
                (enabled && x >= left && x < right).then_some(index)
            })
    }

    fn title_bar_part_at(&self, x: i32, y: i32) -> Option<TitleBarPart> {
        if !self.has_custom_title_bar() || !(0..CUSTOM_TITLE_BAR_HEIGHT).contains(&y) {
            return None;
        }
        let right = self.width;
        if x >= right - 46 {
            return Some(TitleBarPart::Close);
        }
        if x >= right - 46 * 2 {
            return Some(TitleBarPart::Maximize);
        }
        if x >= right - 46 * 3 {
            return Some(TitleBarPart::Minimize);
        }
        self.title_menu_hit(x).map(TitleBarPart::Menu)
    }

    fn activate_title_bar_part(&mut self, part: TitleBarPart) {
        match part {
            TitleBarPart::Minimize => unsafe {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            TitleBarPart::Maximize => unsafe {
                ShowWindow(
                    self.hwnd,
                    if self.maximized {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            },
            TitleBarPart::Close => unsafe {
                SendMessageW(self.hwnd, WM_CLOSE, 0, 0);
            },
            TitleBarPart::Menu(index) => self.activate_title_menu(index),
        }
    }

    fn activate_title_menu(&mut self, index: usize) {
        let Some(model) = &self.menu_model else {
            return;
        };
        let Some(item) = model.items.get(index).cloned() else {
            return;
        };
        match item.kind {
            menu::MenuKind::Sub(sub) => {
                let mut popup = POINT {
                    x: self
                        .custom_menu_bounds()
                        .into_iter()
                        .find(|(i, _, _)| *i == index)
                        .map(|(_, left, _)| left)
                        .unwrap_or(0),
                    y: CUSTOM_TITLE_BAR_HEIGHT,
                };
                if unsafe { ClientToScreen(self.hwnd, &mut popup) } != 0 {
                    if let Some(id) = menu::show_at(&sub, popup.x, popup.y) {
                        self.emit(&id.to_string(), "menuselect");
                    }
                }
            }
            menu::MenuKind::Command => self.emit(&item.id.to_string(), "menuselect"),
            menu::MenuKind::Separator => {}
        }
    }

    fn update_title_hover(&mut self, x: i32, y: i32) {
        let hover = self.title_bar_part_at(x, y);
        if hover != self.title_hover {
            self.title_hover = hover;
            self.invalidate();
        }
        let cursor = if hover.is_some() { IDC_HAND } else { IDC_ARROW };
        unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), cursor)) };
    }

    fn reset_title_hover(&mut self) {
        if self.title_hover.take().is_some() {
            self.invalidate();
        }
    }

    fn draw_custom_title_bar(&self, g: &Graphics, cache: &mut RenderCache, hdc: HDC, width: i32) {
        if !self.has_custom_title_bar() {
            return;
        }
        let mut menu_icons = Vec::new();
        let title_control = Control::new(ControlKind::Window, "__title_bar", "", 0, 0, width, 1);
        let style = self.resolve(&title_control);
        // `title-background` / `title-color` separan la barra del fondo.
        let bar_bg_start = style
            .ext
            .title_bg
            .or(style.bg_start)
            .or(style.bg)
            .unwrap_or(self.theme.panel);
        let bar_bg_end = if style.ext.title_bg.is_some() {
            bar_bg_start
        } else {
            style.bg_end.or(style.bg).unwrap_or(bar_bg_start)
        };
        let bar_bg = blend(bar_bg_start, bar_bg_end, 0.5);
        let bar_fg = if let Some(c) = style.ext.title_fg {
            c
        } else if style.fg != self.theme.fg {
            style.fg
        } else if is_light(bar_bg) {
            rgb(0x24, 0x24, 0x33)
        } else {
            self.theme.fg
        };
        let bar_border = style
            .border
            .unwrap_or_else(|| blend(bar_bg_end, bar_fg, 0.24));
        g.fill_round_rect_gradient(
            0.0,
            0.0,
            width.max(1) as f32,
            CUSTOM_TITLE_BAR_HEIGHT as f32,
            0.0,
            bar_bg_start,
            bar_bg_end,
        );
        g.draw_line(
            0.0,
            (CUSTOM_TITLE_BAR_HEIGHT - 1) as f32,
            width as f32,
            (CUSTOM_TITLE_BAR_HEIGHT - 1) as f32,
            1.0,
            bar_border,
        );

        let right = width;
        let menu_bounds = self.custom_menu_bounds();
        for (index, left, menu_right) in &menu_bounds {
            if let Some(item) = self
                .menu_model
                .as_ref()
                .and_then(|model| model.items.get(*index))
            {
                let hovered = self.title_hover == Some(TitleBarPart::Menu(*index));
                if matches!(&item.kind, menu::MenuKind::Command) || hovered {
                    let button_x = (*left + 3) as f32;
                    let button_y = 5.0;
                    let button_w = (*menu_right - *left - 6) as f32;
                    let button_h = (CUSTOM_TITLE_BAR_HEIGHT - 10) as f32;
                    g.fill_round_rect(
                        button_x,
                        button_y,
                        button_w,
                        button_h,
                        5.0,
                        if hovered {
                            blend(bar_bg, bar_fg, 0.20)
                        } else {
                            blend(bar_bg, bar_fg, 0.10)
                        },
                    );
                    if matches!(&item.kind, menu::MenuKind::Command) {
                        g.stroke_round_rect(
                            button_x,
                            button_y,
                            button_w,
                            button_h,
                            5.0,
                            1.0,
                            blend(bar_bg_end, bar_fg, 0.30),
                        );
                    }
                }
                let label = item.text.replace('&', "");
                let bare = menu_text_is_bare(&label);
                let text_x = if let Some(path) = item.icon.as_deref() {
                    let item_w = *menu_right - *left;
                    let icon_x = if bare {
                        *left + (item_w - 16) / 2
                    } else {
                        *left + 6
                    };
                    menu_icons.push((
                        path.to_string(),
                        icon_x,
                        (CUSTOM_TITLE_BAR_HEIGHT - 16) / 2,
                    ));
                    if bare { *menu_right } else { *left + 28 }
                } else {
                    *left + 8
                };
                draw_text(
                    g,
                    cache,
                    &label,
                    text_x as f32,
                    0.0,
                    (*menu_right - text_x - 8).max(1) as f32,
                    CUSTOM_TITLE_BAR_HEIGHT as f32,
                    &style,
                    if item.enabled {
                        bar_fg
                    } else {
                        blend(bar_bg_end, bar_fg, 0.48)
                    },
                    HAlign::Left,
                    VAlign::Middle,
                );
            }
        }
        let title_x = menu_bounds
            .last()
            .map(|(_, _, right)| right + 8)
            .unwrap_or(38);
        let title_right = right - 46 * 3;
        draw_text(
            g,
            cache,
            &self.title,
            title_x as f32,
            0.0,
            (title_right - title_x - 8).max(0) as f32,
            CUSTOM_TITLE_BAR_HEIGHT as f32,
            &style,
            bar_fg,
            HAlign::Left,
            VAlign::Middle,
        );

        let min_x = (right - 46 * 3) as f32;
        let max_x = (right - 46 * 2) as f32;
        let close_x = (right - 46) as f32;
        let hover_bg = blend(bar_fg, bar_bg, 0.82);
        for (part, x) in [
            (TitleBarPart::Minimize, min_x),
            (TitleBarPart::Maximize, max_x),
            (TitleBarPart::Close, close_x),
        ] {
            if self.title_hover == Some(part) {
                g.fill_rect(
                    x,
                    0.0,
                    46.0,
                    CUSTOM_TITLE_BAR_HEIGHT as f32,
                    if part == TitleBarPart::Close {
                        0xFFE81123
                    } else {
                        hover_bg
                    },
                );
            }
        }
        let button_y = 0.0;
        let button_h = CUSTOM_TITLE_BAR_HEIGHT as f32;
        g.draw_line(
            min_x + 20.0,
            button_y + button_h * 0.58,
            min_x + 27.0,
            button_y + button_h * 0.58,
            1.4,
            bar_fg,
        );
        if self.maximized {
            g.stroke_round_rect(max_x + 20.0, button_y + 12.0, 10.0, 10.0, 0.0, 1.2, bar_fg);
            g.draw_line(
                max_x + 22.0,
                button_y + 10.0,
                max_x + 32.0,
                button_y + 10.0,
                1.2,
                bar_fg,
            );
        } else {
            g.stroke_round_rect(max_x + 20.0, button_y + 12.0, 11.0, 11.0, 0.0, 1.2, bar_fg);
        }
        g.draw_line(
            close_x + 20.0,
            button_y + 12.0,
            close_x + 30.0,
            button_y + 22.0,
            1.4,
            bar_fg,
        );
        g.draw_line(
            close_x + 30.0,
            button_y + 12.0,
            close_x + 20.0,
            button_y + 22.0,
            1.4,
            bar_fg,
        );

        for (path, x, y) in menu_icons {
            let icon_path = wide(&path);
            let icon = unsafe {
                LoadImageW(
                    std::ptr::null_mut(),
                    icon_path.as_ptr(),
                    IMAGE_ICON,
                    16,
                    16,
                    LR_LOADFROMFILE,
                )
            };
            if !icon.is_null() {
                unsafe {
                    DrawIconEx(hdc, x, y, icon, 16, 16, 0, std::ptr::null_mut(), 0x0003);
                    DestroyIcon(icon);
                }
            }
        }
        let icon = ark_win::small_app_icon();
        if !icon.is_null() {
            unsafe {
                DrawIconEx(
                    hdc,
                    9,
                    (CUSTOM_TITLE_BAR_HEIGHT - 16) / 2,
                    icon,
                    16,
                    16,
                    0,
                    std::ptr::null_mut(),
                    0x0003,
                );
            }
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        // Expanded sidebars are painted on top; they must also win the hit
        // test over the content they overlap.
        if let Some(index) = self.controls.iter().position(|c| {
            c.kind == ControlKind::Sidebar
                && c.visible
                && !c.panel_hidden
                && (c.sidebar_always_expanded || c.w > c.sidebar_collapsed_w.max(1))
                && c.contains(x, y)
                && self.reachable(c, x, y)
        }) {
            // Los controles del header/footer de la barra (p. ej. un
            // dropdown de tema) van por encima de la barra misma.
            let bar = self.controls[index].id.as_str();
            let child = self.controls.iter().enumerate().rev().find(|(_, k)| {
                k.clip_parent.as_deref() == Some(bar)
                    && k.accepts_input()
                    && k.kind.interactive()
                    && k.contains(x, y)
                    && self.sidebar_child_visible(k)
            });
            return Some(child.map_or(index, |(i, _)| i));
        }
        self.controls
            .iter()
            .enumerate()
            .rev()
            .find(|(_, c)| {
                c.accepts_input()
                    && c.kind.interactive()
                    && c.contains(x, y)
                    && self.sidebar_child_visible(c)
                    && self.clip_parent_contains(c, x, y)
                    && self.reachable(c, x, y)
                    && !self.inert(c)
            })
            .map(|(i, _)| i)
    }

    /// Like [`hit`](Self::hit), but a **disabled** control still counts.
    ///
    /// Used by the `-Caption` drag strip: clicking a disabled button must do
    /// nothing at all, never drag the window. `hit` skips those controls
    /// (`accepts_input` requires `enabled`), so using it here would turn every
    /// disabled control under the strip into a second title bar.
    ///
    /// Decorative kinds (`Text`, `Picture`, `Progress`…) are still ignored, so
    /// a label painted as a fake title does not freeze the whole strip.
    fn hit_blocking(&self, x: i32, y: i32) -> Option<usize> {
        self.controls
            .iter()
            .enumerate()
            .rev()
            .find(|(_, c)| {
                c.visible
                    && !c.panel_hidden
                    && c.kind.interactive()
                    && c.contains(x, y)
                    && self.sidebar_child_visible(c)
                    && self.clip_parent_contains(c, x, y)
                    && self.reachable(c, x, y)
                    && !self.inert(c)
            })
            .map(|(i, _)| i)
    }

    fn clip_parent_contains(&self, c: &Control, x: i32, y: i32) -> bool {
        let Some(parent_id) = &c.clip_parent else {
            return true;
        };
        self.controls
            .iter()
            .find(|parent| &parent.id == parent_id)
            .is_some_and(|parent| parent.contains(x, y))
    }

    /// Can the pointer at `x,y` reach this control?
    ///
    /// A visible panel is opaque: the topmost panel under the pointer owns the
    /// click, so the controls *behind* it are not reachable even though they
    /// still exist.
    fn reachable(&self, c: &Control, x: i32, y: i32) -> bool {
        if let Some(top) = self.panel_at(x, y).map(|i| &self.panels[i]) {
            return c.panel.as_deref() == Some(top.id.as_str());
        }
        match &c.panel {
            None => true,
            Some(pid) => self
                .panels
                .iter()
                .any(|p| &p.id == pid && p.visible && p.contains(x, y)),
        }
    }

    fn hit_tab(&self, c: &Control, x: i32) -> Option<usize> {
        let mut tx = c.x;
        for (i, tw) in c.tab_widths().iter().enumerate() {
            if x >= tx && x < tx + tw {
                return Some(i);
            }
            tx += tw;
        }
        None
    }

    fn relayout_sidebars(&mut self) {
        let (cw, ch) = self.client_size();
        for c in &mut self.controls {
            if c.kind != ControlKind::Sidebar {
                continue;
            }
            if c.sidebar_float {
                c.x = if c.sidebar_right {
                    (cw - c.w - c.sidebar_offset_x).max(0)
                } else {
                    c.sidebar_offset_x.max(0)
                };
                c.y = c.sidebar_offset_y.max(0);
            } else {
                // Docked: glued to top, left/right and bottom edges.
                c.x = if c.sidebar_right {
                    (cw - c.w).max(0)
                } else {
                    0
                };
                c.y = 0;
                if ch > 0 {
                    c.h = ch;
                }
            }
            // Floating sidebars keep the height configured by the `.arkui`
            // (40%, 70%, fixed…); docked sidebars use the full client height.
            let _ = ch;
            c.sidebar_scroll = c.sidebar_scroll.min(c.sidebar_max_scroll());
        }
        let updates: Vec<(usize, i32)> = self
            .controls
            .iter()
            .enumerate()
            .filter_map(|(index, child)| {
                let parent_id = child.clip_parent.as_ref()?;
                let parent = self.controls.iter().find(|c| &c.id == parent_id)?;
                let part = child.clip_part.as_deref().unwrap_or("");
                let scrolls = match part {
                    "header" => !parent.sidebar_header_fixed,
                    "footer" => !parent.sidebar_footer_fixed,
                    _ => false,
                };
                let y = if scrolls {
                    child.clip_base_y - parent.sidebar_scroll
                } else {
                    child.clip_base_y
                };
                Some((index, y))
            })
            .collect();
        for (index, y) in updates {
            self.controls[index].y = y;
        }
    }

    /// One animation frame. Returns `true` while a sidebar still has to move.
    fn tick_sidebar_animation(&mut self) -> bool {
        let mut moving = false;
        for c in &mut self.controls {
            if c.kind != ControlKind::Sidebar || c.sidebar_target_w == c.w {
                continue;
            }
            let frames = (c.sidebar_animation_ms as f32 / SIDEBAR_FRAME_MS as f32).max(1.0);
            let distance = (c.sidebar_target_w - c.w).abs() as f32;
            let step = (distance / frames).ceil().max(1.0) as i32;
            if c.sidebar_target_w > c.w {
                c.w = (c.w + step).min(c.sidebar_target_w);
            } else {
                c.w = (c.w - step).max(c.sidebar_target_w);
            }
            moving |= c.w != c.sidebar_target_w;
        }
        self.relayout_sidebars();
        self.invalidate();
        moving
    }

    fn set_hover(&mut self, id: Option<&str>) {
        let mut changed = false;
        let mut animate = false;
        let mut entered = Vec::new();
        let mut left = Vec::new();
        for c in &mut self.controls {
            let want = id == Some(c.id.as_str());
            if !want && !c.kind.interactive() {
                continue; // lo lleva `hover_effects`
            }
            if c.hovered != want {
                c.hovered = want;
                changed = true;
                if want {
                    entered.push(c.id.clone());
                } else {
                    left.push(c.id.clone());
                }
            }
            if c.kind == ControlKind::Sidebar
                && c.sidebar_expand_on_hover
                && !c.sidebar_always_expanded
            {
                let collapsed = if c.sidebar_collapsed_w > 0 {
                    c.sidebar_collapsed_w
                } else {
                    c.w
                };
                let expanded = if c.sidebar_expanded_w > collapsed {
                    c.sidebar_expanded_w
                } else {
                    collapsed
                };
                let target = if want { expanded } else { collapsed };
                if c.sidebar_target_w != target {
                    c.sidebar_target_w = target;
                    animate = true;
                }
                if c.sidebar_animation_ms <= 0 && c.w != target {
                    c.w = target;
                    changed = true;
                    animate = false;
                }
            }
        }
        if animate && !self.hwnd.is_null() {
            unsafe {
                SetTimer(
                    self.hwnd,
                    SIDEBAR_TIMER_ID,
                    SIDEBAR_FRAME_MS,
                    std::ptr::null_mut(),
                );
            }
        }
        if changed {
            self.relayout_sidebars();
        }
        if changed {
            for id in &entered {
                self.emit(id, "mouseover");
            }
            for id in &left {
                self.emit(id, "mouseleave");
            }
            // Solo cambia lo que se pinta de esos controles; una barra
            // lateral puede mover todo.
            for id in entered.iter().chain(&left) {
                self.invalidate_control(id);
            }
            if animate || self.controls.iter().any(|c| c.kind == ControlKind::Sidebar) {
                self.invalidate();
            }
            self.tip_hover(id);
        }
    }

    /// Returns `true` when the focus actually moved to a different control.
    /// The caller (mouse click) needs that to decide whether a
    /// `SelectedOnEntry` auto-selection must survive the click.
    fn set_focus(&mut self, id: Option<&str>) -> bool {
        // Hidden/Disabled controls are never focusable (AHK v2).
        if let Some(target) = id {
            if self
                .controls
                .iter()
                .find(|c| c.id == target)
                .map(|c| !c.accepts_input())
                .unwrap_or(false)
            {
                return false;
            }
        }
        let prev = self.focus_id.clone();
        if prev.as_deref() == id {
            return false;
        }
        if let Some(old_id) = &prev {
            self.emit(old_id, "losefocus");
            self.emit(old_id, "lostfocus");
        }
        for c in &mut self.controls {
            let want = id == Some(c.id.as_str());
            if c.focused != want {
                c.focused = want;
            }
            // A combo that loses the focus folds its list: the dropdown is
            // part of the control, not a free-floating window.
            if c.dropdown_open && !want {
                c.dropdown_open = false;
            }
        }
        self.focus_id = id.map(|s| s.to_string());
        if let Some(new_id) = id {
            // `SelectedOnEntry`: selecting the whole text on entry lets the
            // user either type over it or leave it untouched. It is OPT-IN:
            // before this change Tab focus always selected everything and a
            // click had no way to opt out.
            if let Some(i) = self.index_of(new_id) {
                if self.controls[i].kind.is_editable_text() {
                    let c = &mut self.controls[i];
                    let n = c.text.chars().count();
                    if c.selected_on_entry && n > 0 {
                        c.sel_anchor = 0;
                        c.cursor = n;
                    } else {
                        // Gaining focus alone must never create a selection.
                        let caret = c.cursor.min(n);
                        c.cursor = caret;
                        c.sel_anchor = caret;
                    }
                }
            }
            self.emit(new_id, "focus");
            self.emit(new_id, "gotfocus");
        }
        self.invalidate();
        true
    }

    /// Enter en un `Edit` de una línea. Sin `EnterNext` emite `submit`; con
    /// él (alias `TabOnEnter`) salta al siguiente control interactivo, no
    /// emite `submit` para no duplicar el salto y en el último no envuelve.
    fn enter_in_edit(&mut self, i: usize, id: &str) {
        if !self.controls[i].enter_next {
            self.emit(id, "submit");
            return;
        }
        if self.focusable_ids().last().map(|s| s.as_str()) != Some(id) {
            self.focus_next(false);
        }
    }

    fn focusable_ids(&self) -> Vec<String> {
        // Con un panel visible (modal, diálogo, menú), Tab y Enter recorren
        // sólo sus controles: no se escapan a la ventana de atrás.
        // De una ventana interna (`drag-strip`) tampoco se sale con Tab,
        // aunque tenga encima una barra o un dock.
        let focused = self.focus_id.as_deref().and_then(|id| self.index_of(id)).and_then(|i| self.controls[i].panel.clone());
        let own = focused.filter(|id| self.panels.iter().any(|p| p.id == *id && p.visible && p.drag > 0));
        let scope = own.or_else(|| self.panels.iter().rev().find(|p| p.visible).map(|p| p.id.clone()));
        self
            .controls
            .iter()
            .filter(|c| {
                c.accepts_input()
                    && (scope.is_none() || c.panel == scope)
                    && c.tab_stop
                    && matches!(
                        c.kind,
                        ControlKind::Edit
                            | ControlKind::Button
                            | ControlKind::CheckBox
                            | ControlKind::Toggle
                            | ControlKind::RadioButton
                            | ControlKind::ListBox
                            | ControlKind::ListView
                            | ControlKind::Slider
                            | ControlKind::Tab
                    )
            })
            .map(|c| c.id.clone())
            .collect()
    }

    pub fn focus_next(&mut self, reverse: bool) {
        let focusable = self.focusable_ids();
        if focusable.is_empty() {
            return;
        }

        let next_id = match &self.focus_id {
            Some(curr) => {
                if let Some(pos) = focusable.iter().position(|id| id == curr) {
                    if reverse {
                        let prev_pos = if pos == 0 {
                            focusable.len() - 1
                        } else {
                            pos - 1
                        };
                        focusable[prev_pos].clone()
                    } else {
                        let next_pos = (pos + 1) % focusable.len();
                        focusable[next_pos].clone()
                    }
                } else if reverse {
                    focusable.last().unwrap().clone()
                } else {
                    focusable[0].clone()
                }
            }
            None => {
                if reverse {
                    focusable.last().unwrap().clone()
                } else {
                    focusable[0].clone()
                }
            }
        };

        // `set_focus` applies `SelectedOnEntry` (opt-in) and otherwise just
        // collapses the selection. Tab no longer forces select-all on every
        // Edit: that was the behaviour the new property is meant to control.
        self.set_focus(Some(&next_id));
    }

    fn emit(&self, id: &str, event: &'static str) {
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(GuiEvent {
                control_id: id.to_string(),
                event,
                min_max: 0,
                width: 0,
                height: 0,
                x: 0,
                y: 0,
                delta: 0,
                key: 0,
            });
        }
    }

    fn emit_pointer(&self, event: &'static str, x: i32, y: i32) {
        if !self.pointer_events {
            return;
        }
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(GuiEvent {
                control_id: String::new(),
                event,
                min_max: 0,
                width: 0,
                height: 0,
                x,
                y,
                delta: 0,
                key: 0,
            });
        }
    }

    /// Opt-in wheel event. The designer needs it to scroll the canvas; the
    /// controls there are `design_only`, so `on_wheel` has nothing to do.
    fn emit_pointer_wheel(&self, x: i32, y: i32, delta: i32) {
        if !self.pointer_events {
            return;
        }
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(GuiEvent {
                control_id: String::new(),
                event: "pointerwheel",
                min_max: 0,
                width: 0,
                height: 0,
                x,
                y,
                delta,
                key: 0,
            });
        }
    }

    /// `WM_SIZE` -> evento `Size` de AHK v2. El `control_id` va vacío porque es
    /// un evento de ventana, no de un control.
    ///
    /// `WM_SIZE` dice 1 = minimizada y 2 = maximizada; `MinMax` de AHK v2 dice
    /// 1 = maximizada y 2 = minimizada, así que se cruzan.
    fn emit_size(&self, min_max: i32, width: i32, height: i32) {
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(GuiEvent {
                control_id: String::new(),
                event: "size",
                min_max,
                width,
                height,
                x: 0,
                y: 0,
                delta: 0,
                key: 0,
            });
        }
    }

    /// Opt-in `key` event for the designer (`Delete` removes the selection).
    /// `WM_KEYDOWN` auto-repeats; only the first press is forwarded.
    fn emit_key(&self, key: i32) {
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(GuiEvent {
                control_id: self.focus_id.clone().unwrap_or_default(),
                event: "key",
                min_max: 0,
                width: 0,
                height: 0,
                x: 0,
                y: 0,
                delta: 0,
                key,
            });
        }
    }

    fn on_mouse_move(&mut self, x: i32, y: i32, lbutton: bool) {
        if let Some(r) = self.scroll_repeat.as_mut() {
            if lbutton {
                (r.x, r.y) = (x, y);
            }
        }
        if let Some(drag) = self.split_drag.as_mut() {
            if lbutton {
                drag.want = (x - drag.grab.0, y - drag.grab.1);
                let cursor = drag.cursor;
                unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), cursor)) };
                self.push_split();
                return;
            }
            // El botón se soltó fuera de la ventana o se perdió la captura.
            self.end_split();
        }
        if self.panel_drag.is_some() {
            if lbutton {
                return self.panel_drag_to(x, y);
            }
            self.end_panel_drag();
        }
        if self.dropdown_scroll_drag.is_none() && self.dropdown_hover_at(x, y) {
            return;
        }
        self.dock_mouse(Some((x, y)));
        let hit_idx = self.hit(x, y);
        // The Edit KEEPS its hover while the pointer is over its own
        // scrollbar. Clearing it made `set_hover` invalidate on every
        // WM_MOUSEMOVE; combined with two disagreeing scrollbar rectangles
        // (painter counted wrapped lines, this handler counted `\n`) the
        // hover state oscillated and the bar strobed several times a second.
        // Only the cursor changes over the bar now.
        let over_edit_bar = match hit_idx {
            Some(i)
                if self.controls[i].kind == ControlKind::Edit
                    && self.controls[i].multiline() =>
            {
                self.edit_view(i)
                    .and_then(|v| v.geom)
                    .map(|geom| geom.contains(x, y))
                    .unwrap_or(false)
            }
            _ => false,
        };
        let hover = hit_idx.map(|i| self.controls[i].id.clone());
        self.set_hover(hover.as_deref());
        self.hover_effects(Some((x, y)));
        let mut sidebar_repaint = false;
        // `hover-background` del ListView: qué fila está bajo el mouse.
        let lv_hit = hit_idx.filter(|&i| self.controls[i].kind == ControlKind::ListView);
        for i in 0..self.controls.len() {
            if self.controls[i].kind != ControlKind::ListView {
                continue;
            }
            let next = if Some(i) == lv_hit {
                let st = self.resolve(&self.controls[i]);
                let c = &self.controls[i];
                let (pad, head, row_h) = (st.padding, c.head_h(), c.row_h().max(1));
                let rel = y - c.y - pad - head;
                let row = c.scroll + (rel.max(0) / row_h) as usize;
                if rel >= 0 && row < c.row_count() && st.ext.hover_bg.is_some() {
                    row
                } else {
                    usize::MAX
                }
            } else {
                usize::MAX
            };
            if self.controls[i].lv_hover != next {
                self.controls[i].lv_hover = next;
                sidebar_repaint = true;
            }
        }
        // La fila bajo el mouse de cada sidebar; las demás quedan sin hover
        // (también al pasar de la barra a otro control: el tooltip se va).
        let hit_sidebar = hit_idx.filter(|&i| self.controls[i].kind == ControlKind::Sidebar);
        for i in 0..self.controls.len() {
            if self.controls[i].kind != ControlKind::Sidebar {
                continue;
            }
            let next = if Some(i) == hit_sidebar {
                self.controls[i].sidebar_row_at(y).unwrap_or(usize::MAX)
            } else {
                usize::MAX
            };
            if self.controls[i].sidebar_hover != next {
                self.controls[i].sidebar_hover = next;
                sidebar_repaint = true;
            }
        }
        if sidebar_repaint {
            self.invalidate();
        }
        unsafe {
            let cursor = match hover.as_deref().and_then(|id| self.index_of(id)) {
                // La × de `clearable` es un botón: mano, no el cursor de texto.
                Some(i) if self.over_edit_clear(i, x, y) => {
                    LoadCursorW(std::ptr::null_mut(), IDC_HAND)
                }
                Some(i)
                    if self.controls[i].kind == ControlKind::Edit && !over_edit_bar =>
                {
                    LoadCursorW(std::ptr::null_mut(), IDC_IBEAM)
                }
                Some(_) if over_edit_bar => {
                    LoadCursorW(std::ptr::null_mut(), IDC_ARROW)
                }
                Some(i) if self.controls[i].kind == ControlKind::Splitter => {
                    LoadCursorW(std::ptr::null_mut(), split_cursor(&self.controls[i]))
                }
                Some(_) => LoadCursorW(std::ptr::null_mut(), IDC_HAND),
                None => LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            };
            SetCursor(cursor);
            if !self.tracking_leave {
                let mut tme = TRACKMOUSEEVENT {
                    cb_size: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    flags: TME_LEAVE,
                    hwnd: self.hwnd,
                    hover_time: 0,
                };
                if TrackMouseEvent(&mut tme) != 0 {
                    self.tracking_leave = true;
                }
            }
        }
        if lbutton {
            // Arrastre de la barra: manda sobre cualquier otro control.
            // ONE branch for both list and Edit scrollbars. There used to be
            // a second `scroll_drag` block for Edits below, but this one
            // returned unconditionally, so the Edit thumb could never move.
            if let Some((drag_id, grab)) = self.scroll_drag.clone() {
                if let Some(i) = self.index_of(&drag_id) {
                    if self.controls[i].kind == ControlKind::Edit
                        && self.controls[i].multiline()
                    {
                        if let Some(view) = self.edit_view(i) {
                            if let Some(geom) = view.geom {
                                let target = geom.scroll_for_thumb(y as f32 - grab);
                                if self.controls[i].vscroll != target {
                                    self.controls[i].vscroll = target;
                                    self.invalidate();
                                }
                            }
                        }
                    } else {
                        let pad = self.resolve(&self.controls[i]).padding;
                        let header = self.controls[i].head_h();
                        if let Some(geom) = self.controls[i].scroll_geom(pad, header) {
                            let target = geom.scroll_for_thumb(y as f32 - grab);
                            if self.controls[i].scroll != target {
                                self.controls[i].scroll = target;
                                self.invalidate();
                            }
                        }
                    }
                }
                return;
            }
            if let Some((drag_id, grab)) = self.hscroll_drag.clone() {
                if let Some(i) = self.index_of(&drag_id) {
                    let pad = self.resolve(&self.controls[i]).padding;
                    let header = self.controls[i].head_h();
                    if let Some(geom) = self.controls[i].hscroll_geom(pad, header) {
                        let target = geom.scroll_for_thumb(x as f32 - grab);
                        if self.controls[i].hscroll != target {
                            self.controls[i].hscroll = target;
                            self.invalidate();
                        }
                    }
                }
                return;
            }
            if let Some((drag_id, grab)) = self.dropdown_scroll_drag.clone() {
                if let Some(i) = self.index_of(&drag_id) {
                    let client_h = self.client_size().1;
                    if let Some(geom) = self.controls[i].dropdown_scroll_geom(client_h) {
                        let target = geom.scroll_for_thumb(y as f32 - grab);
                        if self.controls[i].dropdown_scroll != target {
                            self.controls[i].dropdown_scroll = target;
                            self.invalidate();
                        }
                    }
                }
                return;
            }
            if let Some(pid) = self.pressed_id.clone() {
                if let Some(i) = self.index_of(&pid) {
                    match self.controls[i].kind {
                        ControlKind::Slider => self.set_slider_from_x(i, x),
                        ControlKind::Edit => {
                            let pos = self.edit_index_at(i, x, y);
                            self.controls[i].cursor = pos;
                            self.invalidate();
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// Pide la última posición del divisor. El diseño lo calcula el intérprete:
    /// se espera su respuesta (`update_control`) antes de pedir otra, para que
    /// un arrastre rápido no encole cientos de reacomodos.
    fn push_split(&mut self) {
        let Some(drag) = self.split_drag.as_mut() else {
            return;
        };
        if drag.waiting || drag.want == drag.sent {
            return;
        }
        drag.waiting = true;
        drag.sent = drag.want;
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(GuiEvent {
                control_id: drag.id.clone(),
                event: "splitdrag",
                min_max: 0,
                width: drag.want.0,
                height: drag.want.1,
                x: 0,
                y: 0,
                delta: 0,
                key: 0,
            });
        }
    }

    /// Suelta el divisor: última posición y un solo `change`.
    fn end_split(&mut self) {
        let Some(drag) = self.split_drag.as_mut() else {
            return;
        };
        drag.waiting = false;
        self.push_split();
        if let Some(drag) = self.split_drag.take() {
            if drag.sent != drag.start {
                self.emit(&drag.id, "change");
            }
        }
        self.pressed_id = None;
        self.invalidate();
    }

    fn set_slider_from_x(&mut self, index: usize, mx: i32) {
        let c = &mut self.controls[index];
        let pad = 8.0;
        let track = (c.w as f32 - pad * 2.0).max(1.0);
        let t = ((mx - c.x) as f32 - pad) / track;
        let range = if c.max > c.min { c.max - c.min } else { 100 };
        let value = c.min + (t.clamp(0.0, 1.0) * range as f32).round() as i32;
        if value != c.value {
            c.value = value;
            let id = c.id.clone();
            self.invalidate();
            self.emit(&id, "change");
        }
    }

    /// Character index under the mouse in an edit (clamped to the text).
    ///
    /// Uses the SAME view as the painter, so a click lands exactly under the
    /// glyph the user sees — including when the text is horizontally or
    /// vertically scrolled. The vertical offset used to be ignored, so after
    /// scrolling, clicking on line 10 selected a character on line 1.
    fn edit_index_at(&mut self, index: usize, mx: i32, my: i32) -> usize {
        let align = self.resolve(&self.controls[index]).align;
        let right = self.controls[index].right || align == HAlign::Right;
        let center = !right && align == HAlign::Center;
        let Some(view) = self.edit_view(index) else {
            return self.controls[index]
                .cursor
                .min(self.controls[index].text.chars().count());
        };
        let c = &self.controls[index];
        let li = view.line_at_y(my as f32);
        let ci = view.caret_line(c.cursor);
        let scroll = edit::EditLayout::scroll_for(
            view.layout.lines[ci].x_at(c.cursor),
            view.inner_w,
        );
        let frame = edit::EditFrame {
            base_x: c.x as f32 + view.pad,
            inner_w: view.inner_w,
            scroll,
            right,
            center,
            top_y: view.top_y,
            height: c.h as f32,
        };
        let origin = frame.origin(&view.layout.lines[li]);
        view.layout.index_at(li, mx as f32 - origin)
    }

    /// The ONE view of an Edit used by mouse, wheel and keyboard input.
    ///
    /// Cached: a wrapped layout measures every character prefix through
    /// GDI+, so recomputing it on each `WM_MOUSEMOVE` made the scrollbar
    /// repaint (and flicker) at mouse-move frequency.
    fn edit_view(&mut self, index: usize) -> Option<EditView> {
        let (key, st) = {
            let c = &self.controls[index];
            let st = self.resolve(c);
            (
                EditViewKey {
                    text: c.text.clone(),
                    x: c.x,
                    y: c.y,
                    w: c.w,
                    h: c.h,
                    font_family: st.font_family.clone(),
                    font_size: st.font_size,
                    font_bold: st.font_bold,
                    padding: st.padding,
                    wrap: c.wrap,
                    rows: c.rows,
                    scroll_w: c.scroll_w,
                    hovered: c.hovered,
                    focused: c.focused,
                },
                st,
            )
        };
        let vscroll = self.controls[index].vscroll;
        if let Some((k, v)) = self.edit_view_cache.get(&index) {
            if *k == key {
                return Some(v.with_vscroll(vscroll));
            }
        }

        let mut cache = self.cache.take().unwrap_or_default();
        let built = {
            let hdc = unsafe { GetDC(self.hwnd) };
            let out = Graphics::from_hdc(hdc).and_then(|gfx| {
                let font = get_font(&mut cache, &st.font_family, st.font_size, st.font_bold);
                if font.is_null() {
                    None
                } else {
                    let m = |s: &str| gfx.measure_text_exact(s, font);
                    Some(build_edit_view(&self.controls[index], &st, &m))
                }
            });
            unsafe { ReleaseDC(self.hwnd, hdc) };
            out
        };
        self.cache = Some(cache);
        if let Some(ref v) = built {
            self.edit_view_cache.insert(index, (key, v.clone()));
        }
        built
    }

    /// After ANY text or caret mutation: clamp the scroll offset and move it
    /// the minimum needed to keep the caret visible. Typing used to skip this
    /// entirely, so after a few lines the caret was drawn outside the box.
    fn sync_edit_caret(&mut self, index: usize) {
        if !self.controls[index].multiline() {
            return;
        }
        let caret = self.controls[index].cursor;
        if let Some(view) = self.edit_view(index) {
            let v = view.caret_scroll(caret);
            if self.controls[index].vscroll != v {
                self.controls[index].vscroll = v;
            }
        }
    }

    fn on_lbutton_down(&mut self, x: i32, y: i32) {
        self.tabbed = false;
        // An unfolded combo list is painted above everything (panels
        // included), so it gets the click first.
        if self.dropdown_click(x, y) {
            return;
        }
        // `Dismiss` panels (a search popup, a dropdown) close on an outside
        // click, and that click is consumed so the control underneath does not
        // fire by accident.
        if self.dismiss_panels(x, y) {
            return;
        }
        unsafe { SetCapture(self.hwnd) };
        self.tip_hover(None);
        if self.panel_down(x, y) {
            self.set_focus(None);
            return;
        }
        let Some(index) = self.hit(x, y) else {
            self.set_focus(None);
            return;
        };
        let id = self.controls[index].id.clone();
        self.pressed_id = Some(id.clone());
        match self.controls[index].kind {
            ControlKind::Edit => {
                // `clearable`: la × vacía el campo, deja el foco y avisa `change`.
                if self.over_edit_clear(index, x, y) {
                    self.pressed_id = None;
                    self.set_focus(Some(&id));
                    let c = &mut self.controls[index];
                    c.text.clear();
                    c.cursor = 0;
                    c.sel_anchor = 0;
                    self.sync_edit_caret(index);
                    self.invalidate();
                    self.emit(&id, "change");
                    return;
                }
                // The scrollbar gets the click BEFORE the text hit-test, using
                // the very same geometry the painter drew (visual lines and a
                // reserved bar column), so the thumb is where the user sees it.
                if self.controls[index].multiline() {
                    if let Some(view) = self.edit_view(index) {
                        if let Some(geom) = view.geom {
                            if geom.contains(x, y) {
                                let Some(part) = ScrollPart::at(&geom, x, y) else {
                                    self.scroll_drag = Some((id.clone(), y as f32 - geom.thumb_y));
                                    self.set_focus(Some(&id));
                                    return;
                                };
                                let cur = self.controls[index].vscroll;
                                self.controls[index].vscroll = part.step(cur, view.visible, geom.max_scroll);
                                self.start_scroll_repeat(&id, part, false, x, y);
                                self.invalidate();
                                return;
                            }
                        }
                    }
                }
                let gained = self.set_focus(Some(&id));
                // S80-03: el clic que da el foco no debe borrar la selección
                // de `SelectedOnEntry`; tampoco un arrastre mínimo posterior.
                if gained
                    && self.controls[index].selected_on_entry
                    && !self.controls[index].text.is_empty()
                {
                    self.pressed_id = None;
                    // El 2.º clic de un doble clic debe mantener todo seleccionado.
                    self.last_click = Some((std::time::Instant::now(), x, y));
                    self.sync_edit_caret(index);
                    self.invalidate();
                    return;
                }
                let pos = self.edit_index_at(index, x, y);
                let now = std::time::Instant::now();
                let double = matches!(
                    self.last_click,
                    Some((t, lx, ly))
                        if now.duration_since(t).as_millis() < 500
                            && (lx - x).abs() < 4
                            && (ly - y).abs() < 4
                );
                let c = &mut self.controls[index];
                c.caret_goal = None;
                if double {
                    c.sel_anchor = 0;
                    c.cursor = c.text.chars().count();
                    self.last_click = None;
                } else {
                    c.cursor = pos;
                    c.sel_anchor = pos;
                    self.last_click = Some((now, x, y));
                }
                self.sync_edit_caret(index);
            }
            ControlKind::Button | ControlKind::Picture | ControlKind::Sidebar => {
                self.controls[index].pressed = true;
                self.set_focus(Some(&id));
            }
            ControlKind::DropDownList | ControlKind::ComboBox => {
                self.set_focus(Some(&id));
                let (cx, cw) = (self.controls[index].x, self.controls[index].w);
                let on_arrow = x >= cx + cw - 26;
                if on_arrow || self.controls[index].kind == ControlKind::DropDownList {
                    self.toggle_dropdown(index);
                    self.dropdown_drag_pick = self.controls[index].dropdown_open;
                    if self.dropdown_drag_pick {
                        // Without capture the release outside the window is lost.
                        unsafe { SetCapture(self.hwnd) };
                    }
                } else {
                    // `ComboBox`: la parte de texto se comporta como un Edit.
                    let pos = self.edit_index_at(index, x, y);
                    let c = &mut self.controls[index];
                    c.cursor = pos;
                    c.sel_anchor = pos;
                    self.close_dropdowns();
                }
            }
            ControlKind::UpDown => {
                let current = self.value_of(&id);
                let c = &self.controls[index];
                // Range `lo-hi` with lo > hi is inverted, as in AHK.
                let step = if c.min > c.max { -1 } else { 1 };
                let up = y < c.y + c.h / 2;
                self.set_value(&id, current + if up { step } else { -step });
                if let Some(b) = self.controls[index].buddy.clone() {
                    self.emit(&b, "change");
                }
                self.emit(&id, "change");
            }
            ControlKind::CheckBox | ControlKind::Toggle | ControlKind::RadioButton => {
                self.controls[index].pressed = true;
                // Un clic en un radio marca ese y desmarca su grupo; el
                // `CheckBox` se marca/desmarca mas tarde, al soltar.
                if self.is_radio(index) {
                    self.check_radio(index);
                }
                self.set_focus(Some(&id));
            }
            ControlKind::ListBox | ControlKind::ListView | ControlKind::HtmlView => {
                // El padding REAL del estilo, no un 6 fijo: el pintor usa
                // `st.padding`, así que un 6 hardcodeado desplazaba la fila
                // bajo el cursor 6 px (se seleccionaba la de al lado).
                let pad = self.resolve(&self.controls[index]).padding;
                let header = self.controls[index].head_h();
                let row_h = self.controls[index].row_h();
                // La barra cobra el clic antes que la fila. Sin esto, agarrar
                // el thumb seleccionaba la fila que había debajo.
                if let Some(geom) = self.controls[index].scroll_geom(pad, header) {
                    if geom.contains(x, y) {
                        // Triangulito = una fila (el ajuste fino que la rueda
                        // no da); canal = una página. Mantener apretado repite.
                        if let Some(part) = ScrollPart::at(&geom, x, y) {
                            let c = &mut self.controls[index];
                            let page = c.visible_rows();
                            c.scroll = part.step(c.scroll, page, geom.max_scroll);
                            self.start_scroll_repeat(&id, part, false, x, y);
                        } else {
                            // Se guarda dónde se agarró para que el thumb no
                            // salte bajo el cursor al empezar a arrastrar.
                            self.scroll_drag = Some((id.clone(), y as f32 - geom.thumb_y));
                        }
                        self.set_focus(Some(&id));
                        self.invalidate();
                        return;
                    }
                }
                if self.controls[index].kind == ControlKind::HtmlView {
                    return;
                }
                if let Some(geom) = self.controls[index].hscroll_geom(pad, header) {
                    if geom.contains(x, y) {
                        if geom.on_thumb(x) {
                            self.hscroll_drag = Some((id.clone(), x as f32 - geom.thumb_x));
                        } else {
                            // Canal: una página hacia el lado del clic.
                            let c = &mut self.controls[index];
                            let cur = c.hscroll.clamp(0, geom.max);
                            let page = geom.w as i32;
                            c.hscroll = if (x as f32) < geom.thumb_x {
                                (cur - page).max(0)
                            } else {
                                (cur + page).min(geom.max)
                            };
                        }
                        self.set_focus(Some(&id));
                        self.invalidate();
                        return;
                    }
                    // Debajo de las filas, a la altura de la barra pero fuera de
                    // ella (la esquina): no es una fila.
                    if y >= geom.y as i32 {
                        return;
                    }
                }
                let (is_lv, cx, cy, scroll, total, bounds) = {
                    let c = &self.controls[index];
                    let is_lv = c.kind == ControlKind::ListView;
                    let bounds = if is_lv {
                        // Las mismas columnas que pinta el pintor: la barra
                        // resta sitio y el scroll horizontal las corre.
                        c.visible_column_bounds(pad, header)
                    } else {
                        Vec::new()
                    };
                    (is_lv, c.x, c.y, c.scroll, c.row_count(), bounds)
                };
                if is_lv && y >= cy + pad && y < cy + pad + header {
                    // AHK v2 `ColClick`: the handler can inspect `Value`
                    // through `GetCount("Col")` / the column number here.
                    let relx = (x - cx - pad) as f32;
                    let col = bounds
                        .iter()
                        .position(|(dx, dw)| relx >= *dx && relx < dx + dw)
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    self.col_click = col as i32;
                    self.controls[index].clicked_col = col as i32;
                    self.emit(&id, "colclick");
                } else {
                    let relx = (x - cx - pad) as f32;
                    let col = bounds
                        .iter()
                        .position(|(dx, dw)| relx >= *dx && relx < dx + dw)
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    let rel = y - cy - pad - header;
                    let row = if rel >= 0 {
                        Some(scroll + (rel / row_h) as usize)
                    } else {
                        None
                    };
                    let inside_cell = row.is_some_and(|row| row < total) && col > 0;
                    self.controls[index].clicked_col = if inside_cell { col as i32 } else { 0 };
                    if let Some(row) = row {
                        if row < total {
                            let new_value = row as i32 + 1;
                            let changed = self.controls[index].value != new_value;
                            self.controls[index].value = new_value;
                            self.controls[index].ensure_selected_visible();
                            if changed {
                                self.emit(&id, "change");
                                self.emit(&id, "itemselect");
                            }
                        }
                    }
                }
                self.set_focus(Some(&id));
            }
            ControlKind::Slider => {
                self.set_focus(Some(&id));
                self.set_slider_from_x(index, x);
            }
            // No toma el foco: el campo que se estaba escribiendo lo conserva.
            ControlKind::Splitter => {
                let c = &self.controls[index];
                let start = (c.x, c.y);
                self.split_drag = Some(SplitDrag {
                    id,
                    grab: (x - c.x, y - c.y),
                    start,
                    want: start,
                    sent: start,
                    waiting: false,
                    cursor: split_cursor(c),
                });
                self.invalidate();
            }
            ControlKind::Tab => {
                if y < self.controls[index].y + 36 {
                    if let Some(tab) = self.hit_tab(&self.controls[index], x) {
                        let changed = self.controls[index].active != tab;
                        self.controls[index].active = tab;
                        self.invalidate();
                        // AHK v2 avisa con `Change`; `click` queda por los scripts que ya lo usan.
                        if changed {
                            self.emit(&id, "change");
                        }
                        self.emit(&id, "click");
                    }
                }
            }
            // `DateTime`: al pulsar se despliega el calendario (igual que el
            // desplegable de un `DropDownList`).
            ControlKind::DateTime => {
                self.set_focus(Some(&id));
                let open = !self.controls[index].dropdown_open;
                self.close_dropdowns();
                self.controls[index].dropdown_open = open;
            }
            ControlKind::MonthCal => {
                self.set_focus(Some(&id));
                let (c, head) = {
                    let c = &self.controls[index];
                    let head = (self.theme.font_size as f32 + 12.0).max(24.0);
                    (c.clone(), head)
                };
                let (vy, vm) = month_cal_view(&c);
                let hit = calendar_hit(
                    vy,
                    vm,
                    c.w as f32,
                    c.h as f32,
                    head,
                    (x - c.x) as f32,
                    (y - c.y) as f32,
                );
                match hit {
                    Some(CalHit::Prev) => {
                        let (ny, nm) = shift_month(vy, vm, -1);
                        self.controls[index].view_y = ny;
                        self.controls[index].view_m = nm as i32;
                    }
                    Some(CalHit::Next) => {
                        let (ny, nm) = shift_month(vy, vm, 1);
                        self.controls[index].view_y = ny;
                        self.controls[index].view_m = nm as i32;
                    }
                    Some(CalHit::Day(stamp)) => {
                        let (_, _, _, hh, mi, ss) = split_stamp(c.stamp);
                        let (y2, m2, d2, _, _, _) = split_stamp(stamp);
                        self.controls[index].stamp = make_stamp(y2, m2, d2, hh, mi, ss);
                        self.emit(&id, "change");
                        self.emit(&id, "click");
                    }
                    None => {}
                }
            }
            ControlKind::TreeView => {
                self.set_focus(Some(&id));
                let row_h = LIST_ROW_H;
                let (cy, scroll, rows) = {
                    let c = &self.controls[index];
                    (c.y, c.scroll, visible_tree_rows(c))
                };
                let rel = y - cy - 1;
                if rel >= 0 {
                    let row = scroll + (rel / row_h) as usize;
                    if let Some((node_idx, depth)) = rows.get(row).copied() {
                        let indent = 8.0 + depth as f32 * 16.0;
                        let node_id = self.controls[index].nodes[node_idx].id;
                        let has_children = self.controls[index]
                            .nodes
                            .iter()
                            .any(|n| n.parent == Some(node_id));
                        // El triángulo despliega; el resto de la fila selecciona.
                        if has_children && (x - self.controls[index].x) as f32 <= indent + 8.0 {
                            let expanded = self.controls[index].nodes[node_idx].expanded;
                            self.controls[index].nodes[node_idx].expanded = !expanded;
                            self.emit(&id, "itemexpand");
                        } else {
                            let changed = self.controls[index].selected_node != Some(node_id);
                            self.controls[index].selected_node = Some(node_id);
                            self.emit(&id, "click");
                            if changed {
                                self.emit(&id, "change");
                            }
                            self.emit(&id, "itemselect");
                        }
                    }
                }
            }
            _ => {}
        }
        self.invalidate();
    }

    fn start_scroll_repeat(&mut self, id: &str, part: ScrollPart, dropdown: bool, x: i32, y: i32) {
        self.scroll_repeat = Some(ScrollRepeat { id: id.to_string(), part, dropdown, x, y, started: false });
        if !self.hwnd.is_null() {
            unsafe {
                SetCapture(self.hwnd);
                SetTimer(self.hwnd, SCROLL_REPEAT_TIMER_ID, SCROLL_REPEAT_DELAY_MS, std::ptr::null_mut());
            }
        }
    }

    fn stop_scroll_repeat(&mut self) {
        if self.scroll_repeat.take().is_some() && !self.hwnd.is_null() {
            unsafe { KillTimer(self.hwnd, SCROLL_REPEAT_TIMER_ID) };
        }
    }

    /// Un paso de la flecha o del canal que sigue apretado. Como en Windows,
    /// solo avanza mientras el puntero sigue sobre esa parte: el canal se
    /// detiene cuando el thumb llega al puntero. Devuelve `false` si ya no hay
    /// nada que repetir.
    fn scroll_repeat_step(&mut self) -> bool {
        let Some(rep) = self.scroll_repeat.clone() else { return false };
        let Some(index) = self.index_of(&rep.id) else { return false };
        let client_h = self.client_size().1;
        let kind = self.controls[index].kind;
        let (geom, page) = if rep.dropdown {
            let c = &self.controls[index];
            if !c.dropdown_open {
                return false;
            }
            match c.dropdown_scroll_geom(client_h) {
                Some(g) => (g, c.dropdown_rows()),
                None => return false,
            }
        } else if kind == ControlKind::Edit {
            match self.edit_view(index).and_then(|v| v.geom.map(|g| (g, v.visible))) {
                Some(x) => x,
                None => return false,
            }
        } else {
            let pad = self.resolve(&self.controls[index]).padding;
            let c = &self.controls[index];
            match c.scroll_geom(pad, c.head_h()) {
                Some(g) => (g, c.visible_rows()),
                None => return false,
            }
        };
        if ScrollPart::at(&geom, rep.x, rep.y) != Some(rep.part) {
            return true;
        }
        let c = &mut self.controls[index];
        let field = if rep.dropdown {
            &mut c.dropdown_scroll
        } else if kind == ControlKind::Edit {
            &mut c.vscroll
        } else {
            &mut c.scroll
        };
        let next = rep.part.step(*field, page, geom.max_scroll);
        if next != *field {
            *field = next;
            self.invalidate();
        }
        true
    }

    fn on_scroll_repeat_timer(&mut self) {
        let first = self.scroll_repeat.as_ref().is_some_and(|r| !r.started);
        if first {
            if let Some(r) = self.scroll_repeat.as_mut() {
                r.started = true;
            }
            unsafe { SetTimer(self.hwnd, SCROLL_REPEAT_TIMER_ID, SCROLL_REPEAT_MS, std::ptr::null_mut()) };
        }
        if !self.scroll_repeat_step() {
            self.stop_scroll_repeat();
        }
    }

    fn on_lbutton_up(&mut self, x: i32, y: i32) {
        self.stop_scroll_repeat();
        unsafe { ReleaseCapture() };
        if std::mem::take(&mut self.dropdown_drag_pick) {
            let over_row = self
                .controls
                .iter()
                .any(|c| c.dropdown_open && c.dropdown_hover.is_some());
            if over_row && self.dropdown_click(x, y) {
                self.pressed_id = None;
                for c in &mut self.controls {
                    c.pressed = false;
                }
                return;
            }
        }
        if self.split_drag.is_some() {
            self.end_split();
            return;
        }
        if self.end_panel_drag() {
            return;
        }
        // El arrastre de la barra no dispara `Click` ni cambia la selección:
        // soltar termina el gesto y nada más.
        if self.scroll_drag.take().is_some()
            || self.hscroll_drag.take().is_some()
            || self.dropdown_scroll_drag.take().is_some()
        {
            self.pressed_id = None;
            for c in &mut self.controls {
                c.pressed = false;
            }
            self.invalidate();
            return;
        }
        let released = self.hit(x, y).map(|i| self.controls[i].id.clone());
        let pressed = self.pressed_id.take();
        for c in &mut self.controls {
            c.pressed = false;
        }
        if let (Some(id), Some(rel)) = (pressed, released) {
            if id == rel {
                if let Some(i) = self.index_of(&id) {
                    let kind = self.controls[i].kind;
                    match kind {
                        ControlKind::CheckBox | ControlKind::Toggle => {
                            self.controls[i].checked = !self.controls[i].checked;
                            self.emit(&id, "click");
                            self.emit(&id, "change");
                        }
                        ControlKind::RadioButton
                        | ControlKind::Button
                        | ControlKind::Picture
                        | ControlKind::ListBox
                        | ControlKind::ListView => {
                            self.emit(&id, "click");
                        }
                        ControlKind::Sidebar => {
                            let row = self.controls[i].sidebar_row_at(y);
                            if let Some(row) = row {
                                let item = self.controls[i].sidebar_items.get(row).cloned();
                                if let Some(item) = item {
                                    if !item.section && !item.divider {
                                        self.controls[i].sidebar_selected = row;
                                        if item.handler.is_empty() && item.on_change.is_empty() {
                                            self.emit(&id, "click");
                                            self.emit(&id, "change");
                                            if !item.link.is_empty() {
                                                self.emit(&id, "link");
                                            }
                                        } else {
                                            if !item.handler.is_empty() {
                                                self.emit(&id, "itemclick");
                                            }
                                            if !item.on_change.is_empty() {
                                                self.emit(&id, "itemchange");
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ControlKind::Slider => {
                            self.emit(&id, "change");
                        }
                        _ => {}
                    }
                }
            }
        }
        self.invalidate();
    }

    /// AHK v2 `DoubleClick` event on ListBox / ListView.
    /// ¿(x, y) cae sobre la × de un Edit `clearable` (con 4 px de margen)?
    fn over_edit_clear(&self, index: usize, x: i32, y: i32) -> bool {
        let c = &self.controls[index];
        if c.kind != ControlKind::Edit {
            return false;
        }
        let st = self.resolve(c);
        edit_clear_box(c, &st).is_some_and(|(bx, by, side)| {
            let (fx, fy) = (x as f32, y as f32);
            fx >= bx - 4.0 && fx <= bx + side + 4.0 && fy >= by - 4.0 && fy <= by + side + 4.0
        })
    }

    fn on_lbutton_dblclk(&mut self, x: i32, y: i32) {
        if self.panel_double_click(x, y) {
            return;
        }
        let Some(index) = self.hit(x, y) else { return };
        // Con CS_DBLCLKS el 2.º clic llega como DBLCLK y no como DOWN: sin
        // esto, el doble clic de un Edit (seleccionar todo) nunca corría.
        if self.controls[index].kind == ControlKind::Edit {
            self.on_lbutton_down(x, y);
            return;
        }
        if !matches!(
            self.controls[index].kind,
            ControlKind::ListBox | ControlKind::ListView | ControlKind::Picture
        ) {
            // Un botón no tiene doble clic: es su segundo clic, y perderlo
            // deja sin respuesta a quien hace clic rápido.
            self.on_lbutton_down(x, y);
            return;
        }
        // Sobre la barra de desplazamiento el doble clic es un segundo clic en
        // la flecha/canal (Windows manda DBLCLK en vez del 2.º DOWN), no un
        // doble clic de fila: antes disparaba el `DoubleClick` del script.
        if matches!(self.controls[index].kind, ControlKind::ListBox | ControlKind::ListView) {
            let pad = self.resolve(&self.controls[index]).padding;
            let header = self.controls[index].head_h();
            if let Some(geom) = self.controls[index].scroll_geom(pad, header) {
                if geom.contains(x, y) {
                    self.on_lbutton_down(x, y);
                    return;
                }
            }
            if let Some(geom) = self.controls[index].hscroll_geom(pad, header) {
                if geom.contains(x, y) {
                    self.on_lbutton_down(x, y);
                    return;
                }
            }
        }
        let id = self.controls[index].id.clone();
        self.row_under(index, x, y);
        self.emit(&id, "doubleclick");
        self.invalidate();
    }

    /// Row of the list at `(x, y)`, without the scrollbars; in a ListView it
    /// also leaves in `ClickedCol` the cell of *this* click, not only the last
    /// header click. Mirrors the geometry used by the painter and by
    /// `on_lbutton_down`, including `Stretch` (effective column widths).
    fn row_under(&mut self, index: usize, x: i32, y: i32) -> Option<usize> {
        let pad = self.resolve(&self.controls[index]).padding;
        let c = &mut self.controls[index];
        if !matches!(c.kind, ControlKind::ListBox | ControlKind::ListView) {
            return None;
        }
        let header = c.head_h();
        let rel = y - c.y - pad - header;
        let on_bar = c.scroll_geom(pad, header).is_some_and(|g| g.contains(x, y))
            || c.hscroll_geom(pad, header).is_some_and(|g| y >= g.y as i32);
        let row = (rel >= 0 && !on_bar)
            .then(|| c.scroll + (rel / c.row_h()) as usize)
            .filter(|row| *row < c.row_count());
        if c.kind == ControlKind::ListView {
            let relx = (x - c.x - pad) as f32;
            let col = c
                .visible_column_bounds(pad, header)
                .iter()
                .position(|(dx, dw)| relx >= *dx && relx < dx + dw);
            c.clicked_col = match (row, col) {
                (Some(_), Some(col)) => col as i32 + 1,
                _ => 0,
            };
        }
        row
    }

    /// AHK v2 `ContextMenu`: the right click selects the row under the cursor
    /// (with its `Change`) and reports it, 0 outside the rows.
    fn on_rbutton_up(&mut self, x: i32, y: i32) {
        let Some(index) = self.hit(x, y) else {
            // El fondo de la ventana también tiene menú contextual.
            if let Some(tx) = self.event_tx.as_ref().filter(|_| self.panel_at(x, y).is_none()) {
                let _ = tx.send(GuiEvent {
                    control_id: String::new(),
                    event: "contextmenu",
                    min_max: 0,
                    width: x,
                    height: y,
                    x,
                    y,
                    delta: 0,
                    key: 0,
                });
            }
            return;
        };
        let id = self.controls[index].id.clone();
        let row = self.row_under(index, x, y).map_or(0, |row| row as i32 + 1);
        if row > 0 {
            self.set_focus(Some(&id));
            let c = &mut self.controls[index];
            if c.value != row {
                c.value = row;
                c.ensure_selected_visible();
                self.emit(&id, "change");
                self.emit(&id, "itemselect");
            }
            self.invalidate();
        }
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(GuiEvent {
                control_id: id,
                event: "contextmenu",
                min_max: row,
                width: x,
                height: y,
                x,
                y,
                delta: 0,
                key: 0,
            });
        }
    }

    /// Scroll the list under the cursor. Three rows per notch, like AHK.
    fn on_wheel(&mut self, x: i32, y: i32, delta: i32) {
        // An open popup owns the wheel: otherwise the list *behind* it scrolls.
        let client_h = self.client_size().1;
        if let Some(index) = self
            .controls
            .iter()
            .position(|c| c.dropdown_open && c.visible && !c.panel_hidden)
        {
            let (dx, dy, dw, dh) = self.controls[index].dropdown_rect(client_h);
            if x >= dx && x < dx + dw && y >= dy && y < dy + dh {
                if let Some(geom) = self.controls[index].dropdown_scroll_geom(client_h) {
                    let step = if delta > 0 { -3i32 } else { 3i32 };
                    let c = &mut self.controls[index];
                    c.dropdown_scroll = (c.dropdown_scroll as i32 + step)
                        .clamp(0, geom.max_scroll as i32) as usize;
                    self.invalidate();
                    return;
                }
            }
        }
        let Some(index) = self.hit(x, y) else { return };
        if self.controls[index].kind == ControlKind::Sidebar {
            let step = if delta > 0 { -54i32 } else { 54i32 };
            let max_scroll = self.controls[index].sidebar_max_scroll();
            let before = self.controls[index].sidebar_scroll;
            self.controls[index].sidebar_scroll =
                (before + step).clamp(0, max_scroll);
            if self.controls[index].sidebar_scroll != before {
                self.relayout_sidebars();
                self.invalidate();
            }
            return;
        }
        let step = if delta > 0 { -3i32 } else { 3i32 };
        // Multi-line Edit: scroll by VISUAL lines with the same geometry the
        // painter drew (wrapped lines included, bar column reserved).
        if self.controls[index].kind == ControlKind::Edit
            && self.controls[index].multiline()
        {
            let Some(view) = self.edit_view(index) else { return };
            let Some(geom) = view.geom else { return };
            let cur = self.controls[index].vscroll as i32;
            let next = (cur + step).clamp(0, geom.max_scroll as i32) as usize;
            if next != self.controls[index].vscroll {
                self.controls[index].vscroll = next;
                self.invalidate();
            }
            return;
        }
        let max_scroll = match self.controls[index].kind {
            ControlKind::ListBox | ControlKind::ListView | ControlKind::HtmlView => self.controls[index]
                .row_count()
                .saturating_sub(self.controls[index].visible_rows()) as i32,
            ControlKind::TreeView => {
                let rows = visible_tree_rows(&self.controls[index]).len();
                let visible = (self.controls[index].h / LIST_ROW_H).max(1) as usize;
                rows.saturating_sub(visible) as i32
            }
            _ => return,
        };
        let cur = self.controls[index].scroll as i32;
        self.controls[index].scroll = (cur + step).clamp(0, max_scroll) as usize;
        self.invalidate();
    }

    /// Rueda horizontal (o Shift+rueda) sobre un `ListView` que desborda:
    /// 60 px por muesca, positivo = hacia la derecha. `false` si no aplica.
    fn on_hwheel_at(&mut self, index: usize, delta: i32) -> bool {
        let pad = self.resolve(&self.controls[index]).padding;
        let header = self.controls[index].head_h();
        let Some(geom) = self.controls[index].hscroll_geom(pad, header) else {
            return false;
        };
        let c = &mut self.controls[index];
        let step = if delta > 0 { 60 } else { -60 };
        let next = (c.hscroll.clamp(0, geom.max) + step).clamp(0, geom.max);
        if next != c.hscroll {
            c.hscroll = next;
            self.invalidate();
        }
        true
    }

    fn on_hwheel(&mut self, x: i32, y: i32, delta: i32) -> bool {
        match self.hit(x, y) {
            Some(index) => self.on_hwheel_at(index, delta),
            None => false,
        }
    }

    fn on_char(&mut self, ch: char) {
        let Some(id) = self.focus_id.clone() else {
            return;
        };
        let Some(i) = self.index_of(&id) else { return };
        {
            let c = &self.controls[i];
            if !c.kind.is_editable_text() || !c.accepts_input() || c.read_only {
                return;
            }
        }
        if ch == '\r' || ch == '\n' || ch == '\t' {
            return;
        }
        if ch.is_control() {
            return;
        }
        self.controls[i].insert_at_selection(&ch.to_string());
        // Typing is the main way the caret leaves the viewport: this call is
        // what used to be missing, so after a few lines the caret (and the
        // text being written) disappeared below the Edit box.
        self.sync_edit_caret(i);
        self.invalidate();
        self.emit(&id, "change");
    }

    fn on_key(&mut self, vk: i32) {
        let ctrl = ark_win::ctrl_down();
        let shift = ark_win::shift_down();
        self.on_key_with(vk, ctrl, shift);
    }

    /// Key handling with the modifiers **passed in**.
    ///
    /// `on_key` reads them from Win32 (`GetAsyncKeyState`), which no unit test
    /// can fake, so every `Ctrl`/`Shift` shortcut — copy, cut, paste, select
    /// all, shift+arrows — was untestable. The split keeps one implementation
    /// and gives the tests a seam.
    fn on_key_with(&mut self, vk: i32, ctrl: bool, shift: bool) {
        if vk == VK_TAB {
            self.tabbed = true;
            self.focus_next(shift);
            return;
        }

        let Some(id) = self.focus_id.clone() else {
            return;
        };
        let Some(i) = self.index_of(&id) else { return };
        if !self.controls[i].accepts_input() {
            return;
        }
        let kind = self.controls[i].kind;
        // Arrow / Home / End / PageUp / PageDown move the list selection.
        // `value` is 1-based (0 = none) and stays within the row count.
        if matches!(kind, ControlKind::ListBox | ControlKind::ListView) {
            let total = self.controls[i].row_count() as i32;
            let visible = self.controls[i].visible_rows() as i32;
            let cur = self.controls[i].value;
            let next = match vk {
                VK_UP => (cur - 1).max(1),
                VK_DOWN => (cur + 1).min(total),
                VK_HOME => 1,
                VK_END => total,
                VK_PRIOR => (cur - visible).max(1),
                VK_NEXT => (cur + visible).min(total),
                VK_RETURN | 0x20 => {
                    self.emit(&id, "click");
                    return;
                }
                _ => return,
            };
            if total > 0 {
                let next = next.clamp(1, total);
                if next != cur {
                    self.controls[i].value = next;
                    self.controls[i].ensure_selected_visible();
                    self.emit(&id, "change");
                    self.emit(&id, "itemselect");
                }
                self.invalidate();
            }
            return;
        }
        // `DropDownList` / `ComboBox`: las flechas cambian la opcion elegida
        // (como en AHK v2, tambien con la lista cerrada), Enter/Espacio
        // despliegan y Escape cierra.
        if kind.is_combo() {
            let total = self.controls[i].row_count() as i32;
            let cur = self.controls[i].value;
            match vk {
                VK_UP | VK_DOWN | VK_HOME | VK_END => {
                    let next = match vk {
                        VK_UP => (cur - 1).max(1),
                        VK_DOWN => (cur + 1).min(total),
                        VK_HOME => 1,
                        _ => total,
                    };
                    if total > 0 && next != cur {
                        self.set_value(&id, next);
                        self.emit(&id, "change");
                        self.invalidate();
                    }
                    return;
                }
                VK_RETURN | 0x20 => {
                    self.toggle_dropdown(i);
                    self.emit(&id, "click");
                    return;
                }
                VK_ESCAPE => {
                    self.close_dropdowns();
                    return;
                }
                _ => {}
            }
            // `DropDownList` no admite texto libre: nada mas que hacer.
            if kind == ControlKind::DropDownList {
                return;
            }
        }
        if !kind.is_editable_text() {
            if vk == VK_RETURN || vk == 0x20
            /* Space */
            {
                self.emit(&id, "click");
            }
            return;
        }
        let read_only = self.controls[i].read_only;
        let password = self.controls[i].password.is_some();
        let multiline = self.controls[i].multiline();
        // In a `rN` multi-line Edit, Enter inserts a newline instead of
        // submitting / moving focus. ReadOnly edits never mutate.
        if multiline && vk == VK_RETURN && !ctrl && !read_only {
            self.controls[i].insert_at_selection("\n");
            self.sync_edit_caret(i);
            self.invalidate();
            self.emit(&id, "change");
            return;
        }
        // Enter in a single-line Edit fires `submit` (a search box wants it);
        // with `EnterNext`/`TabOnEnter` it moves the focus instead (S80-03).
        if vk == VK_RETURN && !ctrl {
            self.enter_in_edit(i, &id);
            return;
        }
        // ONE visual layout for all caret navigation. Built with the same
        // `build_edit_view` as the painter, so Up/Down, Home/End and
        // auto-scroll work on the lines the user actually sees (including
        // wrapped ones), not on `text.lines()`.
        let view = self.edit_view(i);
        let prev_goal = self.controls[i].caret_goal;
        let mut nav_goal: Option<(usize, f32)> = None;
        let mut keep_goal = false;
        let mut chars: Vec<char> = self.controls[i].text.chars().collect();
        let (sel_start, sel_end) = self.controls[i].selection();
        let mut cursor = self.controls[i].cursor.min(chars.len());
        let mut anchor = self.controls[i].sel_anchor.min(chars.len());
        let mut changed = false;

        if ctrl {
            match vk {
                VK_A => {
                    anchor = 0;
                    cursor = chars.len();
                }
                // Copiar no modifica nada, así que funciona también en
                // `ReadOnly` (y es lo que AHK v2 hace).
                VK_C if !password => {
                    if sel_end > sel_start {
                        let text: String = chars[sel_start..sel_end].iter().collect();
                        self.clipboard_write(&text);
                    }
                }
                // Cortar y pegar sí mutan: en `ReadOnly` no se toca ni el
                // portapapeles (antes se leía y se recalculaba el caret para
                // luego tirar el resultado al final de la función).
                VK_X if !read_only && !password => {
                    if sel_end > sel_start {
                        let text: String = chars[sel_start..sel_end].iter().collect();
                        self.clipboard_write(&text);
                        chars.drain(sel_start..sel_end);
                        cursor = sel_start;
                        anchor = sel_start;
                        changed = true;
                    }
                }
                VK_V if !read_only => {
                    let paste: Vec<char> = paste_chars(&self.clipboard_read(), multiline)
                        .into_iter()
                        .map(|c| self.controls[i].cased(c))
                        .collect();
                    if !paste.is_empty() || sel_end > sel_start {
                        if sel_end > sel_start {
                            chars.drain(sel_start..sel_end);
                        }
                        let pos = sel_start.min(chars.len());
                        let n = paste.len();
                        for (k, ch) in paste.into_iter().enumerate() {
                            chars.insert(pos + k, ch);
                        }
                        cursor = pos + n;
                        anchor = cursor;
                        changed = true;
                    }
                }
                // Ctrl+Home / Ctrl+End go to the whole document; plain
                // Home/End (below) go to the visual line.
                VK_HOME => {
                    cursor = 0;
                    if !shift {
                        anchor = 0;
                    }
                }
                VK_END => {
                    cursor = chars.len();
                    if !shift {
                        anchor = cursor;
                    }
                }
                _ => {}
            }
        } else {
            match vk {
                VK_BACK => {
                    if sel_end > sel_start {
                        chars.drain(sel_start..sel_end);
                        cursor = sel_start;
                        anchor = sel_start;
                        changed = true;
                    } else if cursor > 0 {
                        chars.remove(cursor - 1);
                        cursor -= 1;
                        anchor = cursor;
                        changed = true;
                    }
                }
                VK_DELETE => {
                    if sel_end > sel_start {
                        chars.drain(sel_start..sel_end);
                        cursor = sel_start;
                        anchor = sel_start;
                        changed = true;
                    } else if cursor < chars.len() {
                        chars.remove(cursor);
                        anchor = cursor;
                        changed = true;
                    }
                }
                VK_LEFT => {
                    cursor = if sel_end > sel_start && !shift {
                        sel_start
                    } else {
                        cursor.saturating_sub(1)
                    };
                    if !shift {
                        anchor = cursor;
                    }
                }
                VK_RIGHT => {
                    cursor = if sel_end > sel_start && !shift {
                        sel_end
                    } else {
                        (cursor + 1).min(chars.len())
                    };
                    if !shift {
                        anchor = cursor;
                    }
                }
                VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT => {
                    if multiline {
                        if let Some(v) = &view {
                            let step = match vk {
                                VK_UP => -1isize,
                                VK_DOWN => 1isize,
                                VK_PRIOR => -(v.visible.max(1) as isize),
                                _ => v.visible.max(1) as isize,
                            };
                            let (next, goal) =
                                v.layout.move_vertical(cursor, step, prev_goal);
                            cursor = next;
                            nav_goal = goal;
                            keep_goal = true;
                            if !shift {
                                anchor = cursor;
                            }
                        }
                    }
                }
                VK_HOME | VK_END => {
                    // Start/end of the VISUAL line (not of the whole text).
                    // Ctrl+Home / Ctrl+End above still target the document.
                    cursor = if let Some(v) = &view {
                        v.layout
                            .home_end(cursor, vk == VK_HOME, false, chars.len())
                    } else if vk == VK_HOME {
                        0
                    } else {
                        chars.len()
                    };
                    if !shift {
                        anchor = cursor;
                    }
                }
                VK_RETURN => {
                    self.enter_in_edit(i, &id);
                    return;
                }
                VK_ESCAPE => {
                    self.set_focus(None);
                    return;
                }
                _ => {}
            }
        }

        // When read-only we discard `chars`, so clamp the caret against the
        // text that actually remains in the control.
        let final_len = if read_only {
            self.controls[i].text.chars().count()
        } else {
            chars.len()
        };
        let cursor_pos = cursor.min(final_len);
        let anchor_pos = anchor.min(final_len);
        let mut text_changed = false;
        {
            let c = &mut self.controls[i];
            c.cursor = cursor_pos;
            c.sel_anchor = anchor_pos;
            c.caret_goal = if keep_goal { nav_goal } else { None };
            // AHK v2 `ReadOnly`: navigation, selection and Ctrl+C still work,
            // but the mutated buffer is never written back.
            if changed && !read_only {
                c.text = chars.into_iter().collect();
                text_changed = true;
            }
        }
        // Recompute with the NEW text. The old code measured the OLD buffer
        // and counted `text.lines()` instead of visual lines, so the scroll
        // lagged one keystroke behind and never triggered with `wrap: true`.
        self.sync_edit_caret(i);
        self.invalidate();
        if text_changed {
            self.emit(&id, "change");
        }
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_leave = false;
        self.set_hover(None);
        self.hover_effects(None);
        self.dock_mouse(None);
        for c in self.controls.iter_mut() {
            c.lv_hover = usize::MAX;
        }
        if self.controls.iter_mut().any(|c| c.dropdown_hover.take().is_some()) {
            self.invalidate();
        }
    }

    /// Ask for a repaint, coalescing bursts.
    ///
    /// A blocking round trip returns to the script *before* the paint runs, so
    /// repainting straight away cost one full repaint per call: on a busy
    /// window (a 70-control panel with cards and shadows) that is ~120 ms per
    /// call, i.e. half a second to open a search box that fills a list. A
    /// one-shot timer collapses the whole burst into a single paint, and
    /// `WM_TIMER` is only delivered once the message queue goes idle, which is
    /// exactly when the burst has finished.
    fn invalidate(&self) {
        if self.hwnd.is_null() || self.quiet.get() {
            return;
        }
        let started = unsafe {
            SetTimer(
                self.hwnd,
                PAINT_TIMER_ID,
                PAINT_COALESCE_MS,
                std::ptr::null_mut(),
            )
        };
        if started == 0 {
            // No timer available: fall back to an immediate repaint.
            self.invalidate_now();
        }
    }

    /// Repaint on the next `WM_PAINT`, without coalescing.
    fn invalidate_now(&self) {
        if !self.hwnd.is_null() {
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }
}

/// Minimal scroll indicator for list controls. `x` is the right edge of the
/// control; the thumb position follows `scroll` (first visible row).
/// Painted vertical scrollbar of a list control.
///
/// Built by [`Control::scroll_geom`], which is also what the mouse hit-test
/// uses: paint and input can no longer disagree about where the bar is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollGeom {
    /// Left edge of the track, in window-client coordinates.
    pub x: f32,
    /// Top edge of the track.
    pub y: f32,
    /// Width of the track.
    pub w: f32,
    /// Height of the track.
    pub h: f32,
    /// Top edge of the thumb.
    pub thumb_y: f32,
    /// Height of the thumb (never below 16 px, so it stays grabbable).
    pub thumb_h: f32,
    /// Height of each arrow button (top and bottom). The track lives between
    /// them, so `thumb_y` is always `>= y + arrow_h`.
    pub arrow_h: f32,
    /// Highest valid scroll offset (`total - visible`).
    pub max_scroll: usize,
}

/// Barra horizontal de un `ListView` (sin flechas: canal y thumb).
#[derive(Clone, Copy, Debug)]
pub struct HScrollGeom {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub thumb_x: f32,
    pub thumb_w: f32,
    /// Máximo desplazamiento en píxeles (ancho de columnas - ancho visible).
    pub max: i32,
}

impl HScrollGeom {
    pub fn contains(&self, mx: i32, my: i32) -> bool {
        let (mx, my) = (mx as f32, my as f32);
        mx >= self.x && mx < self.x + self.w && my >= self.y - 2.0 && my < self.y + self.h + 2.0
    }

    pub fn on_thumb(&self, mx: i32) -> bool {
        let mx = mx as f32;
        mx >= self.thumb_x && mx < self.thumb_x + self.thumb_w
    }

    /// Desplazamiento para un thumb cuyo borde izquierdo está en `left`.
    pub fn scroll_for_thumb(&self, left: f32) -> i32 {
        let travel = (self.w - self.thumb_w).max(1.0);
        let t = ((left - self.x) / travel).clamp(0.0, 1.0);
        (t * self.max as f32).round() as i32
    }
}

impl ScrollGeom {
    /// Top edge of the *track* (below the up arrow).
    pub fn track_y(&self) -> f32 {
        self.y + self.arrow_h
    }

    /// Height of the *track* (the bar minus both arrow buttons).
    pub fn track_h(&self) -> f32 {
        (self.h - self.arrow_h * 2.0).max(0.0)
    }

    /// Is `(mx, my)` on the up arrow?
    pub fn on_arrow_up(&self, mx: i32, my: i32) -> bool {
        self.arrow_h > 0.0 && self.contains(mx, my) && (my as f32) < self.track_y()
    }

    /// Is `(mx, my)` on the down arrow?
    pub fn on_arrow_down(&self, mx: i32, my: i32) -> bool {
        self.arrow_h > 0.0 && self.contains(mx, my) && (my as f32) >= self.y + self.h - self.arrow_h
    }
    /// Is `(mx, my)` on the bar? Two pixels of slack on each side so the user
    /// does not have to hit a 12 px column pixel-perfectly.
    pub fn contains(&self, mx: i32, my: i32) -> bool {
        let (mx, my) = (mx as f32, my as f32);
        mx >= self.x - 2.0 && mx < self.x + self.w + 2.0 && my >= self.y && my < self.y + self.h
    }

    /// Is `my` on the thumb (as opposed to the empty track)?
    pub fn on_thumb(&self, my: i32) -> bool {
        let my = my as f32;
        my >= self.thumb_y && my < self.thumb_y + self.thumb_h
    }

    /// Scroll offset for a thumb whose top is at `thumb_top`.
    ///
    /// This is the inverse of the positioning done in `scroll_geom`, so
    /// dragging the thumb to the bottom lands exactly on `max_scroll`.
    pub fn scroll_for_thumb(&self, thumb_top: f32) -> usize {
        if self.max_scroll == 0 {
            return 0;
        }
        // El recorrido es el del **canal**, no el de la barra entera: los
        // triangulitos de arriba y abajo no son recorrido del thumb.
        let travel = (self.track_h() - self.thumb_h).max(1.0);
        let t = ((thumb_top - self.track_y()) / travel).clamp(0.0, 1.0);
        (t * self.max_scroll as f32).round() as usize
    }
}

/// Texto del portapapeles → caracteres que hay que insertar en un `Edit`.
///
/// Normaliza `CRLF` y `CR` a `LF` y, en un `Edit` de una sola línea, **quita**
/// los saltos: pegar un bloque de tres líneas metía las tres pegadas en una.
fn paste_chars(text: &str, multiline: bool) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let mut after_cr = false;
    for ch in text.chars() {
        match ch {
            '\r' => {
                out.push('\n');
                after_cr = true;
            }
            // El `\r` de un `\r\n` ya puso el salto: no se duplica.
            '\n' if after_cr => after_cr = false,
            '\n' => {
                out.push('\n');
                after_cr = false;
            }
            _ => {
                after_cr = false;
                out.push(ch);
            }
        }
    }
    if !multiline {
        out.retain(|c| *c != '\n');
    }
    out
}

/// Triángulo relleno de `half_w` de medio ancho y `h` de alto, centrado en
/// `(cx, cy)`. Se dibuja por filas de 1 px porque GDI+ no tiene un `FillPolygon`
/// declarado en `ark-win` y a 7-8 px el resultado es idéntico.
fn fill_triangle(g: &Graphics, cx: f32, cy: f32, half_w: f32, h: f32, up: bool, color: u32) {
    let rows = h.max(1.0).round() as i32;
    for i in 0..rows {
        // La fila más ancha es la de la base: abajo si apunta arriba.
        let f = (i as f32 + 1.0) / rows as f32;
        let w = (half_w * 2.0 * f).max(1.0);
        let y = if up {
            cy - h / 2.0 + i as f32
        } else {
            cy + h / 2.0 - i as f32 - 1.0
        };
        g.fill_rect(cx - w / 2.0, y, w, 1.0, color);
    }
}

/// Pinta la barra de desplazamiento de una lista: canal, triangulitos de arriba
/// y abajo, y thumb.
///
/// Los cuatro colores salen del estilo resuelto del control, así que un
/// `.arkskin` puede cambiarlos. Si el skin no dice nada, se derivan del color
/// de texto con la misma transparencia de siempre, que es lo que se veía antes
/// de que existieran las claves.
fn draw_scrollbar(g: &Graphics, geom: &ScrollGeom, st: &Resolved) {
    let track = st.scroll_track.unwrap_or_else(|| with_alpha(st.fg, 28));
    let thumb = st.scroll_thumb.unwrap_or_else(|| with_alpha(st.fg, 160));
    let arrow = st.scroll_arrow.unwrap_or_else(|| with_alpha(st.fg, 210));
    let radius = (geom.w / 2.0).min(6.0);

    g.fill_round_rect(geom.x, geom.y, geom.w, geom.h, radius, track);

    if geom.arrow_h > 0.0 {
        // Fondo del botón, solo si el skin lo pide: así el triángulo puede ir
        // suelto sobre el canal o dentro de su propia cajita.
        if let Some(bg) = st.scroll_arrow_bg {
            let r2 = radius.min(geom.arrow_h / 2.0);
            g.fill_round_rect(geom.x, geom.y, geom.w, geom.arrow_h, r2, bg);
            g.fill_round_rect(
                geom.x,
                geom.y + geom.h - geom.arrow_h,
                geom.w,
                geom.arrow_h,
                r2,
                bg,
            );
        }
        let cx = geom.x + geom.w / 2.0;
        // Triángulo ancho y bajo (base = 2 × altura, vértice de 90°).
        let half_w = (geom.w / 2.0 - 2.0).clamp(3.0, 5.0);
        let th = half_w.round();
        fill_triangle(g, cx, geom.y + geom.arrow_h / 2.0, half_w, th, true, arrow);
        fill_triangle(
            g,
            cx,
            geom.y + geom.h - geom.arrow_h / 2.0,
            half_w,
            th,
            false,
            arrow,
        );
    }

    g.fill_round_rect(geom.x, geom.thumb_y, geom.w, geom.thumb_h, radius, thumb);
}

/// Barra horizontal del `ListView`: canal y thumb, con los colores de la
/// vertical (`scrollbar-track` / `scrollbar-thumb`).
fn draw_hscrollbar(g: &Graphics, geom: &HScrollGeom, st: &Resolved) {
    let track = st.scroll_track.unwrap_or_else(|| with_alpha(st.fg, 28));
    let thumb = st.scroll_thumb.unwrap_or_else(|| with_alpha(st.fg, 160));
    let radius = (geom.h / 2.0).min(6.0);
    g.fill_round_rect(geom.x, geom.y, geom.w, geom.h, radius, track);
    g.fill_round_rect(geom.thumb_x, geom.y, geom.thumb_w, geom.h, radius, thumb);
}

// ---------------------------------------------------------------------------
// Fechas para `DateTime` / `MonthCal`
// ---------------------------------------------------------------------------
//
// Todo se maneja con el sello AHK `YYYYMMDDHHMMSS` como `i64`: ordena igual que
// una fecha, cabe en un número y es lo que el script ya usa (`A_Now`). Las
// conversiones de días usan el algoritmo de Howard Hinnant (prolepsis), que no
// necesita tablas ni dependencias.

/// Month name in the language of the user's Windows (`month` = 1..=12).
fn month_name(month: u32) -> String {
    ark_win::locale_string(ark_win::LOCALE_SMONTHNAME1 + month - 1)
        .unwrap_or_else(|| month.to_string())
}

/// Shortest weekday name in the language of the user's Windows, Monday = 0.
fn weekday_short(day: u32) -> String {
    ark_win::locale_string(ark_win::LOCALE_SSHORTESTDAYNAME1 + day).unwrap_or_default()
}

/// `YYYYMMDDHHMMSS` → `(año, mes, día, hora, minuto, segundo)`.
pub fn split_stamp(stamp: i64) -> (i32, u32, u32, u32, u32, u32) {
    let s = stamp.max(0);
    (
        (s / 10_000_000_000) as i32,
        ((s / 100_000_000) % 100) as u32,
        ((s / 1_000_000) % 100) as u32,
        ((s / 10_000) % 100) as u32,
        ((s / 100) % 100) as u32,
        (s % 100) as u32,
    )
}

/// Inversa de [`split_stamp`].
pub fn make_stamp(y: i32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> i64 {
    (y as i64) * 10_000_000_000
        + (m as i64) * 100_000_000
        + (d as i64) * 1_000_000
        + (hh as i64) * 10_000
        + (mm as i64) * 100
        + (ss as i64)
}

/// Días desde `1970-01-01` (puede ser negativo).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // 0..=399
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inversa de [`days_from_civil`].
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m, d)
}

/// 0 = lunes … 6 = domingo (1970-01-01 fue jueves).
pub fn weekday_from_days(z: i64) -> u32 {
    (z + 3).rem_euclid(7) as u32
}

/// Días del mes, con febrero bisiesto.
pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Aplica un patrón al sello. Tokens: `yyyy`, `yy`, `MM`, `M`, `dd`, `d`,
/// `HH`, `H`, `mm`, `m`, `ss`, `s`; el resto se copia tal cual. Sin patrón se
/// usa `yyyy-MM-dd HH:mm:ss`, que es el formato por defecto de AHK.
/// Un sello `0` (sin fecha) devuelve cadena vacía.
pub fn format_stamp(stamp: i64, pattern: &str) -> String {
    if stamp <= 0 {
        return String::new();
    }
    let (y, mo, d, hh, mi, ss) = split_stamp(stamp);
    let pattern = if pattern.is_empty() {
        "yyyy-MM-dd HH:mm:ss"
    } else {
        pattern
    };
    let c: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let rest = &c[i..];
        if rest.starts_with(&['y', 'y', 'y', 'y']) {
            out.push_str(&format!("{y:04}"));
            i += 4;
        } else if rest.starts_with(&['y', 'y']) {
            out.push_str(&format!("{:02}", y.rem_euclid(100)));
            i += 2;
        } else if rest.starts_with(&['M', 'M']) {
            out.push_str(&format!("{mo:02}"));
            i += 2;
        } else if rest.starts_with(&['d', 'd']) {
            out.push_str(&format!("{d:02}"));
            i += 2;
        } else if rest.starts_with(&['H', 'H']) {
            out.push_str(&format!("{hh:02}"));
            i += 2;
        } else if rest.starts_with(&['m', 'm']) {
            out.push_str(&format!("{mi:02}"));
            i += 2;
        } else if rest.starts_with(&['s', 's']) {
            out.push_str(&format!("{ss:02}"));
            i += 2;
        } else if rest[0] == 'M' {
            out.push_str(&mo.to_string());
            i += 1;
        } else if rest[0] == 'd' {
            out.push_str(&d.to_string());
            i += 1;
        } else if rest[0] == 'H' {
            out.push_str(&hh.to_string());
            i += 1;
        } else if rest[0] == 'm' {
            out.push_str(&mi.to_string());
            i += 1;
        } else if rest[0] == 's' {
            out.push_str(&ss.to_string());
            i += 1;
        } else {
            out.push(rest[0]);
            i += 1;
        }
    }
    out
}

/// Mes que muestra un `MonthCal`: el de la vista si se movió con las flechas,
/// el del sello si hay fecha, y si no, el de hoy.
pub fn month_cal_view(ctl: &Control) -> (i32, u32) {
    if ctl.view_y != 0 && (1..=12).contains(&ctl.view_m) {
        return (ctl.view_y, ctl.view_m as u32);
    }
    let (y, m, _, _, _, _) = split_stamp(ctl.stamp);
    if y > 0 && (1..=12).contains(&m) {
        return (y, m);
    }
    let now = SystemTime::local();
    (now.year as i32, now.month as u32)
}

/// Zona del calendario que se ha pulsado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalHit {
    Prev,
    Next,
    /// Día pulsado, como sello `YYYYMMDD`.
    Day(i64),
}

/// Geometría de la rejilla de un calendario, relativa a su esquina superior
/// izquierda: `(ancho_celda, alto_celda, y de la primera fila)`.
pub fn cal_geometry(w: f32, h: f32, head: f32) -> (f32, f32, f32) {
    let grid_y = head + 2.0 + 18.0;
    let cw = (w - 8.0) / 7.0;
    let ch = ((h - 4.0 - grid_y) / 6.0).max(10.0);
    (cw, ch, grid_y)
}

/// Qué hay en el punto `(cx, cy)` de un calendario de tamaño `w × h`.
/// `head` es el alto de la cabecera (depende de la fuente).
pub fn calendar_hit(
    year: i32,
    month: u32,
    w: f32,
    h: f32,
    head: f32,
    cx: f32,
    cy: f32,
) -> Option<CalHit> {
    if cy < head + 2.0 {
        if cx < 24.0 {
            return Some(CalHit::Prev);
        }
        if cx > w - 24.0 {
            return Some(CalHit::Next);
        }
        return None;
    }
    let (cw, ch, grid_y) = cal_geometry(w, h, head);
    if cy < grid_y {
        return None;
    }
    let col = ((cx - 4.0) / cw).floor();
    let row = ((cy - grid_y) / ch).floor();
    if !(0.0..7.0).contains(&col) || !(0.0..6.0).contains(&row) {
        return None;
    }
    let cell = row as i64 * 7 + col as i64;
    let lead = weekday_from_days(days_from_civil(year, month, 1)) as i64;
    let dim = days_in_month(year, month) as i64;
    let day = cell - lead + 1;
    if day < 1 || day > dim {
        return None;
    }
    Some(CalHit::Day(make_stamp(year, month, day as u32, 0, 0, 0)))
}

/// Header height of the time popup, and the gap between hours and minutes.
const TIME_HEAD: f32 = 30.0;
const TIME_GAP: f32 = 8.0;

/// What was pressed in the popup of a time-only `DateTime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimeHit {
    /// Header arrow: minutes to add.
    Step(i32),
    Hour(u32),
    Minute(u32),
}

/// Cell `i` (0..24 hours, 24..36 minutes) relative to the popup: `(x, y, w, h)`.
fn time_cell(i: u32, w: f32, h: f32) -> (f32, f32, f32, f32) {
    let cw = (w - 8.0) / 6.0;
    let ch = (h - 4.0 - TIME_HEAD - TIME_GAP) / 6.0;
    let gap = if i >= 24 { TIME_GAP } else { 0.0 };
    (4.0 + cw * (i % 6) as f32, TIME_HEAD + ch * (i / 6) as f32 + gap, cw, ch)
}

fn time_hit(w: f32, h: f32, x: f32, y: f32) -> Option<TimeHit> {
    if y < TIME_HEAD {
        return match x {
            _ if x < 28.0 => Some(TimeHit::Step(-1)),
            _ if x > w - 28.0 => Some(TimeHit::Step(1)),
            _ => None,
        };
    }
    let i = (0..36).find(|&i| {
        let (cx, cy, cw, ch) = time_cell(i, w, h);
        x >= cx && x < cx + cw && y >= cy && y < cy + ch
    })?;
    Some(if i < 24 { TimeHit::Hour(i) } else { TimeHit::Minute((i - 24) * 5) })
}

/// The stamp after a press. The date stays; an empty one starts today at 00:00.
fn time_pick(stamp: i64, hit: TimeHit) -> i64 {
    let stamp = if stamp > 0 {
        stamp
    } else {
        SystemTime::local().stamp_i64() / 1_000_000 * 1_000_000
    };
    let (y, mo, d, hh, mi, ss) = split_stamp(stamp);
    let (hh, mi) = match hit {
        TimeHit::Hour(v) => (v, mi),
        TimeHit::Minute(v) => (hh, v),
        TimeHit::Step(by) => {
            let t = ((hh * 60 + mi) as i32 + by).rem_euclid(24 * 60) as u32;
            (t / 60, t % 60)
        }
    };
    make_stamp(y, mo, d, hh, mi, ss)
}

/// Mes anterior / siguiente, con el año bien llevado.
pub fn shift_month(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta;
    (total.div_euclid(12), (total.rem_euclid(12) + 1) as u32)
}

/// Filas visibles de un `TreeView` en orden de pintado: `(índice en nodes,
/// profundidad)`. Un nodo colapsado oculta a toda su descendencia.
pub fn visible_tree_rows(ctl: &Control) -> Vec<(usize, i32)> {
    fn walk(ctl: &Control, parent: Option<u32>, depth: i32, out: &mut Vec<(usize, i32)>) {
        for (i, n) in ctl.nodes.iter().enumerate() {
            if n.parent == parent {
                out.push((i, depth));
                if n.expanded {
                    walk(ctl, Some(n.id), depth + 1, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(ctl, None, 0, &mut out);
    out
}

fn fill_box(g: &Graphics, x: f32, y: f32, w: f32, h: f32, radius: f32, st: &Resolved) {
    let rb = st.ext.radius_bottom.map(|v| v as f32).unwrap_or(radius);
    // `border-top: 4 #color`: la franja de arriba y el borde se pintan como
    // capas (franja, borde, fondo) para que la franja siga la curva de las
    // esquinas como en CSS; `stroke_box` no vuelve a trazar el borde.
    let (mut x, mut y, mut w, mut h, mut radius, mut rb) = (x, y, w, h, radius, rb);
    if let Some((blur, saturate)) = st.ext.glass.filter(|f| f.0 > 0) {
        glass::paint(g, x, y, w, h, radius, blur, saturate);
    }
    if let Some((band, bt)) = border_top(st) {
        g.fill_round_rect_tb(x, y, w, h, radius, rb, band);
        let bw = st.border_width.max(0) as f32;
        if let Some(border) = st.border.filter(|c| bw > 0.0 && alpha_of(*c) > 0) {
            g.fill_round_rect_tb(x, y + bt, w, h - bt, radius, rb, border);
        }
        (x, y, w, h) = (x + bw, y + bt, (w - bw * 2.0).max(0.0), (h - bt - bw).max(0.0));
        (radius, rb) = ((radius - bw).max(0.0), (rb - bw).max(0.0));
    }
    if let (Some(a), Some(b)) = (st.bg_start, st.bg_end) {
        g.fill_round_rect_gradient_tb(x, y, w, h, radius, rb, a, b);
    } else if let Some(bg) = st.bg {
        if alpha_of(bg) > 0 {
            g.fill_round_rect_tb(x, y, w, h, radius, rb, bg);
        }
    }
}

/// Color y grosor de `border-top`, si la caja lo tiene.
fn border_top(st: &Resolved) -> Option<(u32, f32)> {
    let bt = st.ext.border_top_width.unwrap_or(0);
    st.ext.border_top.filter(|c| bt > 0 && alpha_of(*c) > 0).map(|c| (c, bt as f32))
}

fn groupbox_caption_band(text: &str, font_size: i32) -> f32 {
    if text.trim().is_empty() {
        0.0
    } else {
        (font_size as f32 + 6.0).max(18.0)
    }
}

fn stroke_box(g: &Graphics, x: f32, y: f32, w: f32, h: f32, radius: f32, st: &Resolved) {
    if border_top(st).is_some() {
        return; // `fill_box` ya pintó el borde como capa.
    }
    if st.border_width > 0 {
        if let Some(border) = st.border {
            if alpha_of(border) > 0 {
                let rb = st.ext.radius_bottom.map(|v| v as f32).unwrap_or(radius);
                g.stroke_round_rect_tb(x, y, w, h, radius, rb, st.border_width as f32, border);
            }
        }
    }
}

fn paint_bg_fallback(hdc: HDC, w: i32, h: i32, color: u32) {
    // COLORREF is 0x00BBGGRR; our themes are ARGB.
    let r = (color >> 16) & 0xFF;
    let g = (color >> 8) & 0xFF;
    let b = color & 0xFF;
    let colorref = (b << 16) | (g << 8) | r;
    let brush = unsafe { CreateSolidBrush(colorref) };
    let rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        FillRect(hdc, &rc, brush);
        DeleteObject(brush);
    }
}

// ---------------------------------------------------------------------------
// Public handle + spawn helpers
// ---------------------------------------------------------------------------

pub struct GuiHandle {
    pub hwnd: HWND,
    pub cmd_tx: mpsc::Sender<GuiCmd>,
    pub event_rx: mpsc::Receiver<GuiEvent>,
    pub thread: std::thread::JoinHandle<()>,
}

impl GuiHandle {
    pub fn set_text(&self, id: &str, text: &str) {
        let _ = self.cmd_tx.send(GuiCmd::SetText {
            id: id.to_string(),
            text: text.to_string(),
        });
        unsafe {
            PostMessageW(self.hwnd, WM_USER, 0, 0);
        }
    }

    pub fn set_control_style(&self, id: &str, style: InlineStyle) {
        let _ = self.cmd_tx.send(GuiCmd::SetControlStyle {
            id: id.to_string(),
            style,
        });
        unsafe {
            PostMessageW(self.hwnd, WM_USER, 0, 0);
        }
    }

    pub fn apply_skin(&self, id: &str, rule_key: &str) {
        let _ = self.cmd_tx.send(GuiCmd::ApplySkin {
            id: id.to_string(),
            rule_key: rule_key.to_string(),
        });
        unsafe {
            PostMessageW(self.hwnd, WM_USER, 0, 0);
        }
    }

    pub fn set_radius(&self, radius: i32) {
        let _ = self.cmd_tx.send(GuiCmd::SetRadius { radius });
        unsafe {
            PostMessageW(self.hwnd, WM_USER, 0, 0);
        }
    }

    /// Attach (`Some(model)`) or remove (`None`) the window's native menu bar.
    ///
    /// Synchronous: the GUI thread replies after `SetMenu`, `DrawMenuBar` and
    /// the client-area correction, so a caller can rely on the bar being there
    /// when this returns. `ark-runtime` uses `GuiCmd::SetMenuBar` directly
    /// (it owns a detached handle), but users of `spawn()` get the same thing.
    pub fn set_menu_bar(&self, model: Option<menu::MenuModel>) -> bool {
        let (tx, rx) = mpsc::channel();
        if self
            .cmd_tx
            .send(GuiCmd::SetMenuBar { model, reply: tx })
            .is_err()
        {
            return false;
        }
        unsafe {
            PostMessageW(self.hwnd, WM_USER, 0, 0);
        }
        // The GUI thread may still be doing its first paint / GDI+ startup on a
        // cold, busy machine. 2 s was short enough that a slow start made the
        // attach look failed while it actually succeeded moments later, leaving
        // the caller with a misleading "could not create the menu" error.
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap_or(false)
    }

    pub fn focus(&self, id: &str) {
        let _ = self.cmd_tx.send(GuiCmd::Focus { id: id.to_string() });
        unsafe {
            PostMessageW(self.hwnd, WM_USER, 0, 0);
        }
    }

    pub fn set_enter_next(&self, id: &str, enabled: bool) {
        let _ = self.cmd_tx.send(GuiCmd::SetEnterNext {
            id: id.to_string(),
            enabled,
        });
        unsafe {
            PostMessageW(self.hwnd, WM_USER, 0, 0);
        }
    }

    pub fn close(&self) {
        let _ = self.cmd_tx.send(GuiCmd::Close);
        unsafe {
            PostMessageW(self.hwnd, WM_USER, 0, 0);
        }
    }
}

pub fn spawn(mut window: GuiWindow) -> GuiHandle {
    let (event_tx, event_rx) = mpsc::channel::<GuiEvent>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<GuiCmd>();
    let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();
    let thread = ark_win::script_thread::window_thread(move || {
        window.event_tx = Some(event_tx);
        window.cmd_rx = Some(cmd_rx);
        let cmd_rx = window.cmd_rx.take().unwrap();
        unsafe { window.run_message_loop(hwnd_tx, cmd_rx) };
    });
    let hwnd = hwnd_rx.recv().unwrap() as HWND;
    GuiHandle {
        hwnd,
        cmd_tx,
        event_rx,
        thread,
    }
}

pub fn spawn_detached(
    mut window: GuiWindow,
) -> (HWND, mpsc::Sender<GuiCmd>, mpsc::Receiver<GuiEvent>) {
    let (event_tx, event_rx) = mpsc::channel::<GuiEvent>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<GuiCmd>();
    let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();
    window.cmd_rx = Some(cmd_rx);
    window.event_tx = Some(event_tx);
    ark_win::script_thread::window_thread(move || {
        let cmd_rx = window.cmd_rx.take().unwrap();
        unsafe { window.run_message_loop(hwnd_tx, cmd_rx) };
    });
    let hwnd = hwnd_rx.recv().unwrap() as HWND;
    (hwnd, cmd_tx, event_rx)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ctx = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ctx;
    if ctx.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let window = (*ctx).window;
    if window.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if let Some(answer) = tray::note_message(hwnd as isize, msg, wparam, lparam) {
        return answer;
    }
    let x = (lparam & 0xFFFF) as i16 as i32;
    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
    // `ARK_DEBUG_MOUSE=1`: every mouse message and the unfolded list's state,
    // to diagnose input that only a physical mouse produces.
    if (0x200..=0x20E).contains(&msg) || msg == 0x0020 || msg == 0x0021 || msg == 0x02A3 || msg == 0x0215 {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *ON.get_or_init(|| std::env::var_os("ARK_DEBUG_MOUSE").is_some()) {
            let open = (*window).controls.iter().find(|c| c.dropdown_open);
            eprintln!(
                "[mouse] msg=0x{msg:04X} w=0x{:X} x={x} y={y} open={} hover={:?} value={:?} capture={:?}",
                wparam,
                open.map_or("-".to_string(), |c| c.id.clone()),
                open.and_then(|c| c.dropdown_hover),
                open.map(|c| c.value),
                ark_win::GetCapture(),
            );
        }
    }
    match msg {
        WM_PAINT => {
            // The first WM_SIZE can arrive before `.arkui` controls are
            // created; recalculate anchored (float:false / anchor:right)
            // sidebars before the first paint.
            (*window).relayout_sidebars();
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            (*window).paint(hdc, ps.rc_paint);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            // Maximize / restore / drag-resize: re-run the anchor math and
            // repaint. Controls without a `right`/`bottom` anchor keep their
            // box, which is what buttons and checkboxes want.
            (*window).maximized = wparam == 2;
            (*window).on_size();
            (*window).relayout_sidebars();
            // Y avisar al script: sin esto `OnEvent("Size", ...)` no se
            // disparaba nunca (P-19). El tamaño va ya recalculado por
            // `on_size`, así el handler ve el área cliente nueva.
            let min_max = match wparam {
                1 => 2, // SIZE_MINIMIZED -> MinMax 2
                2 => 1, // SIZE_MAXIMIZED -> MinMax 1
                _ => 0, // SIZE_RESTORED
            };
            (*window).emit_size(min_max, (*window).width, (*window).height);
            0
        }
        WM_GETMINMAXINFO => {
            // Stop the drag-resize before the layout can collapse: the
            // minimum is the client size the GUI was designed for, unless the
            // script overrides it with `MinSize=WxH` (`0` = no limit).
            let (mw, mh) = (*window).min_track_size();
            if lparam != 0 {
                let info = &mut *(lparam as *mut MINMAXINFO);
                if mw > 0 {
                    info.pt_min_track_size.x = mw;
                }
                if mh > 0 {
                    info.pt_min_track_size.y = mh;
                }
                if !(*window).native_title_bar {
                    // Caption-less windows otherwise maximize to the entire
                    // monitor on Windows 7 and cover the taskbar. Keep the
                    // outer custom frame inside the monitor's work area.
                    let monitor = MonitorFromWindow(hwnd, 2);
                    if !monitor.is_null() {
                        let mut mi = MonitorInfo {
                            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
                            rc_monitor: RECT::default(),
                            rc_work: RECT::default(),
                            dw_flags: 0,
                        };
                        if GetMonitorInfoW(monitor, &mut mi) != 0 {
                            // Windows 7 draws a 6-7 px non-client frame around a
                            // maximized caption-less window; Windows 10/11 draws
                            // a white strip. Measure this window instead of
                            // trusting a metric, then push the frame off-screen
                            // so the client reaches the whole work area on both.
                            let mut outer = RECT::default();
                            let mut origin = POINT { x: 0, y: 0 };
                            let (bx, by) = if GetWindowRect(hwnd, &mut outer) != 0
                                && ClientToScreen(hwnd, &mut origin) != 0
                            {
                                (
                                    (origin.x - outer.left).max(0),
                                    (origin.y - outer.top).max(0),
                                )
                            } else {
                                (0, 0)
                            };
                            let (pos, size) =
                                borderless_max_bounds(mi.rc_work, mi.rc_monitor, bx, by);
                            info.pt_max_position = pos;
                            info.pt_max_size = size;
                        }
                    }
                }
            }
            0
        }
        WM_COMMAND => {
            let item_id = (wparam & 0xFFFF) as u32;
            if lparam == 0
                && ((wparam >> 16) & 0xFFFF) == 0
                && item_id != 0
                && !(*window).menu_bar.is_null()
            {
                (*window).emit(&item_id.to_string(), "menuselect");
                0
            } else {
                // Controls carry an HWND; accelerators have HIWORD == 1.
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        menu::WM_SHOW_MENU => menu::on_show_menu(hwnd, wparam, lparam),
        WM_USER => {
            (*window).drain_commands();
            0
        }
        WM_TIMER => {
            if wparam == PAINT_TIMER_ID {
                unsafe { KillTimer(hwnd, PAINT_TIMER_ID) };
                (*window).invalidate_now();
                0
            } else if wparam == SCROLL_REPEAT_TIMER_ID {
                (*window).on_scroll_repeat_timer();
                0
            } else if wparam == desk::DOCK_TIMER_ID {
                (*window).tick_dock();
                0
            } else if wparam == desk::TIP_TIMER_ID {
                (*window).show_tip();
                0
            } else if wparam == EFFECTS_TIMER_ID {
                (*window).tick_effects(std::time::Instant::now());
                0
            } else if wparam == SIDEBAR_TIMER_ID {
                if !(*window).tick_sidebar_animation() {
                    unsafe { KillTimer(hwnd, SIDEBAR_TIMER_ID) };
                }
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_NCHITTEST => {
            let sx = (lparam & 0xFFFF) as u16 as i16 as i32;
            let sy = ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32;
            if (*window).has_custom_title_bar() {
                let mut point = POINT { x: sx, y: sy };
                if ScreenToClient(hwnd, &mut point) != 0
                    && point.x >= 0
                    && point.x < (*window).width
                    && (0..CUSTOM_TITLE_BAR_HEIGHT).contains(&point.y)
                {
                    return if (*window).title_bar_part_at(point.x, point.y).is_some() {
                        HTCLIENT
                    } else {
                        HTCAPTION
                    };
                }
            }
            // Una ventana `-Caption` no tiene barra de título, así que Windows
            // no ofrece dónde agarrarla. Se devuelve `HTCAPTION` en la franja
            // superior para poder moverla (`DragStrip=N`, `0` = sin franja).
            //
            // Dos reglas que antes no se cumplían:
            //  - si hay un control debajo, el clic es del control. Antes la
            //    franja se lo comía siempre, y con `HTCAPTION` el doble clic
            //    además maximizaba: un botón en los primeros 40 px quedaba
            //    muerto y la ventana cambiaba de tamaño "sola".
            //  - se convierte también la X. Con `x: 0` el hit-test era
            //    imposible de hacer bien.
            if !(*window).caption && (*window).drag_strip > 0 {
                let sx = (lparam & 0xFFFF) as u16 as i16 as i32;
                let sy = ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32;
                let mut pt = POINT { x: sx, y: sy };
                ScreenToClient(hwnd, &mut pt);
                if pt.y >= 0
                    && pt.y < (*window).drag_strip
                    && (*window).hit_blocking(pt.x, pt.y).is_none()
                {
                    return HTCAPTION;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            let lbutton = (wparam & 1) != 0;
            if (*window).has_custom_title_bar() && (0..CUSTOM_TITLE_BAR_HEIGHT).contains(&y) {
                (*window).update_title_hover(x, y);
                if !(*window).tracking_leave {
                    let mut tracking = TRACKMOUSEEVENT {
                        cb_size: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        flags: TME_LEAVE,
                        hwnd,
                        hover_time: 0,
                    };
                    if TrackMouseEvent(&mut tracking) != 0 {
                        (*window).tracking_leave = true;
                    }
                }
                return 0;
            }
            (*window).reset_title_hover();
            let content_y = y - if (*window).has_custom_title_bar() {
                CUSTOM_TITLE_BAR_HEIGHT
            } else {
                0
            };
            (*window).emit_pointer("pointermove", x, content_y);
            (*window).on_mouse_move(x, content_y, lbutton);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSELEAVE => {
            (*window).reset_title_hover();
            (*window).on_mouse_leave();
            0
        }
        WM_LBUTTONDOWN => {
            if (*window).has_custom_title_bar() && (0..CUSTOM_TITLE_BAR_HEIGHT).contains(&y) {
                if let Some(part) = (*window).title_bar_part_at(x, y) {
                    (*window).title_pressed = Some(part);
                    SetCapture(hwnd);
                }
                return 0;
            }
            let content_y = y - if (*window).has_custom_title_bar() {
                CUSTOM_TITLE_BAR_HEIGHT
            } else {
                0
            };
            SetFocus(hwnd);
            (*window).emit_pointer("pointerdown", x, content_y);
            (*window).on_lbutton_down(x, content_y);
            0
        }
        WM_LBUTTONUP => {
            if let Some(pressed) = (*window).title_pressed.take() {
                ReleaseCapture();
                if (*window).title_bar_part_at(x, y) == Some(pressed) {
                    (*window).activate_title_bar_part(pressed);
                }
                (*window).invalidate();
                return 0;
            }
            let content_y = y - if (*window).has_custom_title_bar() {
                CUSTOM_TITLE_BAR_HEIGHT
            } else {
                0
            };
            (*window).emit_pointer("pointerup", x, content_y);
            (*window).on_lbutton_up(x, content_y);
            0
        }
        WM_LBUTTONDBLCLK => {
            (*window).on_lbutton_dblclk(
                x,
                y - if (*window).has_custom_title_bar() {
                    CUSTOM_TITLE_BAR_HEIGHT
                } else {
                    0
                },
            );
            0
        }
        WM_RBUTTONUP => {
            let top = if (*window).has_custom_title_bar() { CUSTOM_TITLE_BAR_HEIGHT } else { 0 };
            if y < top {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            (*window).on_rbutton_up(x, y - top);
            0
        }
        WM_MOUSEWHEEL => {
            // WM_MOUSEWHEEL carries screen coordinates, unlike WM_LBUTTON*.
            let mut pt = POINT { x, y };
            ScreenToClient(hwnd, &mut pt);
            if (*window).has_custom_title_bar() {
                if pt.y < CUSTOM_TITLE_BAR_HEIGHT {
                    return 0;
                }
                pt.y -= CUSTOM_TITLE_BAR_HEIGHT;
            }
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            // Shift+rueda (MK_SHIFT en wParam) corre en horizontal un
            // ListView que desborda; si no aplica, sigue siendo vertical.
            if wparam & 0x0004 == 0 || !(*window).on_hwheel(pt.x, pt.y, -delta) {
                (*window).on_wheel(pt.x, pt.y, delta);
            }
            // Opt-in: the designer uses the wheel to pan the canvas.
            (*window).emit_pointer_wheel(pt.x, pt.y, delta);
            0
        }
        // WM_MOUSEHWHEEL (rueda inclinable / panel táctil): scroll horizontal.
        0x020E => {
            let mut pt = POINT { x, y };
            ScreenToClient(hwnd, &mut pt);
            if (*window).has_custom_title_bar() {
                pt.y -= CUSTOM_TITLE_BAR_HEIGHT;
            }
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            (*window).on_hwheel(pt.x, pt.y, delta);
            0
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32((wparam & 0xFFFF) as u32) {
                (*window).on_char(ch);
            }
            0
        }
        WM_KEYDOWN => {
            (*window).on_key(wparam as i32);
            // lparam bit 30 marks an auto-repeat; the designer only wants the
            // first press of Delete.
            if (lparam as u32 & (1 << 30)) == 0 {
                (*window).emit_key(wparam as i32);
            }
            0
        }
        WM_CLOSE => {
            if (*window).confirm_close
                && (*window).parent_hwnd.is_null()
                && !(*window).hide_on_close
            {
                (*window).emit("", "closequery");
                return 0;
            }
            (*window).emit("", "close");
            if !(*window).parent_hwnd.is_null() || (*window).hide_on_close {
                ShowWindow(hwnd, ark_win::SW_HIDE);
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DESTROY => {
            // Windows destroys the attached menu with the window.
            (*window).menu_bar = std::ptr::null_mut();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bold_suffix_maps_to_base_family() {
        assert_eq!(split_bold_suffix("Inter Bold"), ("Inter", true));
        assert_eq!(split_bold_suffix("Inter bold "), ("Inter", true));
        assert_eq!(split_bold_suffix("Inter SemiBold"), ("Inter SemiBold", false));
        assert_eq!(split_bold_suffix("Bold"), ("Bold", false));
    }

    #[test]
    fn skin_warns_about_unknown_properties_only() {
        let (skin, warnings) = Skin::parse_with_warnings(
            "button.primary {\n  background: #112233;\n  colr: red;\n}\n[edit]\nradius=4\nmystery=1\n",
        );
        assert_eq!(
            warnings,
            [
                "button.primary: unknown property `colr`",
                "edit: unknown property `mystery`"
            ]
        );
        assert_eq!(skin.rules.len(), 2);
    }

    #[test]
    fn skin_rounds_decimals_accepts_two_paddings_and_warns_about_bad_numbers() {
        let (skin, warnings) = Skin::parse_with_warnings(
            "button { font-size: 11.5px; border-width: 1.4; padding: 8 14; row-height: 20.6; radius: mucho; }",
        );
        let props = &skin.rules[0].props;
        assert_eq!(
            (props.font_size, props.border_width, props.padding, props.row_height, props.radius),
            (Some(12), Some(1), Some(14), Some(21), None)
        );
        assert_eq!(warnings, ["button: radius: `mucho` is not a number"]);
    }

    #[test]
    fn shipped_skins_have_no_unknown_properties() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut stack = vec![root.join("examples"), root.join("installer").join("skins"), root.join("crates/ark-gui/fixtures")];
        let mut problems = Vec::new();
        let mut found = 0;
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "arkskin") {
                    found += 1;
                    let text = std::fs::read_to_string(&path).unwrap();
                    for w in Skin::parse_with_warnings(&text).1 {
                        problems.push(format!("{}: {w}", path.display()));
                    }
                }
            }
        }
        assert!(found >= 15, "only {found} skins found");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// `#cpu` en la skin alcanza al control cuyo `vName` es `cpu`, aunque su
    /// id interno sea `c12`; el tipo y las clases siguen pesando menos.
    #[test]
    fn id_rule_matches_the_control_name() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.skin = Skin::parse("progressring { accent-color: #00FF00; } #cpu { accent-color: #FF0000; }");
        let mut c = Control::new(ControlKind::ProgressRing, "c12", "", 0, 0, 100, 100);
        assert_eq!(win.resolve(&c).accent, 0xFF00_FF00);
        c.name = Some("cpu".into());
        assert_eq!(win.resolve(&c).accent, 0xFFFF_0000);
    }

    #[test]
    fn text_overflow_ellipsis_is_opt_in() {
        let mut p = StyleProps::default();
        parse_declarations("color: #112233", "x", &mut p, &mut Vec::new());
        assert_eq!(p.ellipsis, None);
        parse_declarations("text-overflow: ellipsis", "x", &mut p, &mut Vec::new());
        assert_eq!(p.ellipsis, Some(true));
    }

    /// `tab` no es un color: deja el del tema y solo dice cuándo se ve.
    #[test]
    fn focus_ring_tab_keeps_the_color() {
        let mut p = StyleProps::default();
        parse_declarations("focus-ring: #112233; focus-ring: tab", "x", &mut p, &mut Vec::new());
        assert_eq!((p.ring, p.ring_on_tab), (parse_color("#112233"), Some(true)));
    }

    /// `header-font-weight=bold` en línea (Gui.Add) y en `.arkskin`.
    #[test]
    fn listview_header_font_weight() {
        let p = StyleProps::parse("header-font-weight=bold header-color=#1F4E79");
        assert_eq!(p.header_bold, Some(true));
        assert_eq!(p.header_fg, parse_color("#1F4E79"));
        let mut q = StyleProps::default();
        parse_declarations("header-font-weight: normal", "x", &mut q, &mut Vec::new());
        assert_eq!(q.header_bold, Some(false));
    }

    /// Bootstrap names every bundled skin declares (S81-04).
    const SEMANTIC_CLASSES: [&str; 9] = [
        "primary", "secondary", "success", "danger", "warning", "info", "light", "dark", "link",
    ];

    /// S81-04: the 9 semantic classes come from each bundled skin (the runtime
    /// has no palette of its own) and their text is legible (WCAG) on light and
    /// dark themes alike.
    #[test]
    fn semantic_classes_are_declared_and_legible_in_every_demo_skin() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/demos");
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        let mut skins = Vec::new();
        for e in entries.flatten() {
            if e.path().extension().and_then(|x| x.to_str()) == Some("arkskin") {
                skins.push((e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).unwrap()));
            }
        }
        assert!(skins.len() >= 4);
        for (name, text) in &skins {
            for theme in [Theme::dark(), Theme::light()] {
                let mut win = GuiWindow::new("t", 400, 300);
                win.set_theme(theme);
                win.skin = Skin::parse(text);
                let ws = win.resolve(&Control::new(ControlKind::Window, "__window", "", 0, 0, 0, 0));
                for class in SEMANTIC_CLASSES {
                    assert!(
                        win.skin.rules.iter().any(|r| r.class.as_deref() == Some(class) && r.type_name.is_none()),
                        "{name} has no .{class}: run tools/generar_paleta_skins.ps1"
                    );
                    if win.skin.rules.iter().any(|r| r.class.as_deref() == Some(class) && r.type_name.is_some()) {
                        continue; // hand-made `button.primary`: the skin author's call
                    }
                    let mut b = Control::new(ControlKind::Button, "b", "x", 0, 0, 80, 30);
                    b.class = Some(format!("big {class}"));
                    let st = win.resolve(&b);
                    // `.link` may be transparent: it reads on the window.
                    let bg = match st.bg {
                        Some(c) if class != "link" || c >> 24 != 0 => c,
                        _ => ws.bg.unwrap_or(win.theme.bg),
                    };
                    let min = if class == "link" { 3.0 } else { 4.0 };
                    assert!(contrast(st.fg, bg) >= min, "{name} .{class}: {:08X} on {:08X}", st.fg, bg);
                }
            }
        }
    }

    /// Without a rule in the skin, a semantic class paints nothing special.
    #[test]
    fn semantic_classes_have_no_builtin_palette() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.skin = Skin::parse("button { background: #102030; }");
        let mut b = Control::new(ControlKind::Button, "b", "x", 0, 0, 80, 30);
        b.class = Some("success".into());
        assert_eq!(win.resolve(&b).bg, Some(rgb(0x10, 0x20, 0x30)));
    }

    /// `-Caption` quita `WS_CAPTION` pero conserva el marco redimensionable;
    /// `ToolWindow` solo añade `WS_EX_TOOLWINDOW`.
    #[test]
    fn caption_and_tool_window_map_to_the_right_style_bits() {
        let (style, ex) = window_styles(true, false, false);
        assert_eq!(style, WS_OVERLAPPEDWINDOW);
        assert_eq!(ex, 0);

        let (style, ex) = window_styles(false, false, false);
        assert_eq!(style & WS_CAPTION, 0, "sin barra de título");
        assert_ne!(style & WS_THICKFRAME, 0, "sigue siendo redimensionable");
        assert_ne!(style & WS_SYSMENU, 0, "Alt+F4 y menú de sistema");
        assert_eq!(ex, 0);

        let (style, ex) = window_styles(true, true, false);
        assert_eq!(style, WS_OVERLAPPEDWINDOW);
        assert_eq!(ex, ark_win::WS_EX_TOOLWINDOW);

        // `visible` solo enciende `WS_VISIBLE`, nunca toca el resto.
        let (style, _) = window_styles(false, true, true);
        assert_ne!(style & WS_VISIBLE, 0);
        assert_eq!(style & WS_CAPTION, 0);
    }

    #[test]
    fn custom_title_bar_replaces_caption_but_preserves_window_commands() {
        let (custom, ex) = window_styles_for(true, false, false, false, false);
        assert_eq!(custom & WS_CAPTION, 0);
        assert_ne!(custom & WS_THICKFRAME, 0);
        assert_ne!(custom & WS_SYSMENU, 0);
        assert_eq!(ex, 0);

        let (native, _) = window_styles_for(true, true, false, false, false);
        assert_eq!(native, WS_OVERLAPPEDWINDOW | ark_win::WS_CLIPCHILDREN);
        assert_ne!(
            native & ark_win::WS_CLIPCHILDREN,
            0,
            "el padre no debe pintar sobre los HWND hijos (preview)"
        );

        let (captionless, _) = window_styles_for(false, false, false, false, false);
        assert_eq!(captionless & WS_CAPTION, 0);
        assert_ne!(captionless & WS_THICKFRAME, 0);

        let (child, _) = window_styles_for(true, true, true, true, true);
        assert_ne!(child & ark_win::WS_CHILD, 0);
        assert_ne!(child & ark_win::WS_CLIPSIBLINGS, 0);
        assert_eq!(child & ark_win::WS_POPUP, 0);
        assert_eq!(child & WS_THICKFRAME, 0, "un hijo no lleva marco redimensionable");
        assert_ne!(child & WS_VISIBLE, 0);
        assert_eq!(
            child & ark_win::WS_CLIPCHILDREN,
            0,
            "WS_CLIPCHILDREN es del padre, no del hijo"
        );
    }

    #[test]
    fn maximized_window_hides_the_real_non_client_frame() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1366,
            bottom: 768,
        };
        let work = RECT {
            left: 0,
            top: 0,
            right: 1366,
            bottom: 728,
        };
        // 7 px de marco: el cliente debe quedar en 0,0 y terminar en 728.
        let (pos, size) = borderless_max_bounds(work, monitor, 7, 7);
        assert_eq!((pos.x, pos.y), (-7, -7));
        assert_eq!((size.x, size.y), (1380, 742));
        assert_eq!(pos.x + 7, work.left);
        assert_eq!(pos.y + 7 + size.y - 14, work.bottom);
        // Sin marco no se corrige nada (por ejemplo, con TitleBar nativa).
        let (pos, size) = borderless_max_bounds(work, monitor, 0, 0);
        assert_eq!((pos.x, pos.y), (0, 0));
        assert_eq!((size.x, size.y), (1366, 728));
    }

    #[test]
    fn icon_only_menu_items_are_square() {
        assert!(menu_text_is_bare(""));
        assert!(menu_text_is_bare("   "));
        assert!(menu_text_is_bare("\u{200b}\u{200c}\u{200d}\u{feff}\u{2060}"));
        assert!(!menu_text_is_bare("Ayuda"));

        // 32 px de ítem = botón de 26×26 con 3 px de margen a cada lado.
        for label in [" ", "  ", "   ", "\u{200b}"] {
            assert_eq!(menu_item_width(label, true), 32);
        }
        assert_eq!(menu_item_width("\u{200b}", false), 36);
        assert_eq!(menu_item_width("Ayuda", true), 80);
    }

    #[test]
    fn custom_title_bar_adds_only_to_outer_frame_height() {
        let (plain_w, plain_h) = frame_extra(WS_OVERLAPPEDWINDOW & !WS_CAPTION, false, 0);
        let (custom_w, custom_h) = frame_extra_with_title_bar(
            WS_OVERLAPPEDWINDOW & !WS_CAPTION,
            false,
            0,
            CUSTOM_TITLE_BAR_HEIGHT,
        );
        assert_eq!(custom_w, plain_w);
        assert_eq!(custom_h, plain_h + CUSTOM_TITLE_BAR_HEIGHT);
        assert_eq!(
            custom_title_bar_height(true, false),
            CUSTOM_TITLE_BAR_HEIGHT
        );
        assert_eq!(custom_title_bar_height(true, true), 0);
        assert_eq!(custom_title_bar_height(false, false), 0);
    }

    #[test]
    fn client_title_bar_owns_its_button_hit_regions() {
        let mut window = GuiWindow::new("probe", 680, 360);
        window.hwnd = 1usize as HWND;

        assert_eq!(
            window.title_bar_part_at(680 - 46 * 3 + 23, 18),
            Some(TitleBarPart::Minimize)
        );
        assert_eq!(
            window.title_bar_part_at(680 - 46 * 2 + 23, 18),
            Some(TitleBarPart::Maximize)
        );
        assert_eq!(
            window.title_bar_part_at(680 - 23, 18),
            Some(TitleBarPart::Close)
        );
        assert_eq!(
            window.title_bar_part_at(200, 18),
            None,
            "draggable title area"
        );
        assert_eq!(window.title_bar_part_at(200, CUSTOM_TITLE_BAR_HEIGHT), None);
    }

    /// A button starts with no icon and keeps its label in `text`; the icon
    /// path shares `path` with `Picture`.
    #[test]
    fn button_defaults_to_no_icon() {
        let b = Control::button("ok", "Aceptar", 0, 0, 120, 32);
        assert_eq!(b.text, "Aceptar");
        assert!(b.path.is_empty());
        assert_eq!(b.icon_size, 0);
        assert!(!b.icon_right);
    }

    /// Fechas: el sello `YYYYMMDDHHMMSS` va y vuelve, el calendario sabe en qué
    /// día de la semana cae el 1 y febrero respeta el bisiesto.
    #[test]
    fn stamps_and_calendar_math() {
        // 2026-11-10 fue martes: con 0 = lunes, 1.
        let z = days_from_civil(2026, 11, 10);
        assert_eq!(civil_from_days(z), (2026, 11, 10));
        assert_eq!(weekday_from_days(z), 1);
        // El 1 de noviembre de 2026 cae en domingo (6): la rejilla tiene que
        // dejar 6 huecos antes del "1".
        assert_eq!(weekday_from_days(days_from_civil(2026, 11, 1)), 6);
        // 1970-01-01 fue jueves.
        assert_eq!(weekday_from_days(0), 3);

        assert_eq!(days_in_month(2024, 2), 29, "bisiesto");
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2100, 2), 28, "2100 no es bisiesto");
        assert_eq!(days_in_month(2000, 2), 29, "2000 sí");
        assert_eq!(days_in_month(2026, 12), 31);

        let stamp = make_stamp(2026, 11, 10, 14, 30, 5);
        assert_eq!(stamp, 20261110143005);
        assert_eq!(split_stamp(stamp), (2026, 11, 10, 14, 30, 5));

        // Formato por defecto, patrón propio y sello vacío.
        assert_eq!(format_stamp(stamp, ""), "2026-11-10 14:30:05");
        assert_eq!(format_stamp(stamp, "dd/MM/yyyy"), "10/11/2026");
        assert_eq!(format_stamp(stamp, "yyyy-M-d H:m:s"), "2026-11-10 14:30:5");
        assert_eq!(format_stamp(stamp, "yy"), "26");
        assert_eq!(format_stamp(stamp, "[HH:mm]"), "[14:30]");
        assert_eq!(format_stamp(0, "dd/MM/yyyy"), "");
    }

    /// `shift_month` cruza el año en los dos sentidos.
    #[test]
    fn shifting_months_wraps_the_year() {
        assert_eq!(shift_month(2026, 11, 1), (2026, 12));
        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
        assert_eq!(shift_month(2026, 6, -14), (2025, 4));
    }

    /// Pulsar en la rejilla devuelve el día correcto; las esquinas de la
    /// cabecera, las flechas.
    #[test]
    fn a_time_only_datetime_picks_the_time() {
        let mut c = Control::new(ControlKind::DateTime, "t", "", 0, 0, 110, 38);
        for (format, time) in [("HH:mm", true), ("H:mm:ss", true), ("dd/MM/yyyy HH:mm", false), ("", false), ("LongDate", false)] {
            c.date_format = format.into();
            assert_eq!(c.time_only(), time, "{format}");
        }
        let (w, h) = (CAL_W as f32, CAL_H as f32);
        for i in 0..36 {
            let (x, y, cw, ch) = time_cell(i, w, h);
            assert!(x + cw <= w && y + ch <= h, "cell {i} falls outside");
            let want = if i < 24 { TimeHit::Hour(i) } else { TimeHit::Minute((i - 24) * 5) };
            assert_eq!(time_hit(w, h, x + cw / 2.0, y + ch / 2.0), Some(want));
        }
        assert_eq!(time_hit(w, h, 10.0, 10.0), Some(TimeHit::Step(-1)));
        assert_eq!(time_hit(w, h, w / 2.0, 10.0), None);
        // The date never moves, not even across midnight.
        assert_eq!(time_pick(20261225025530, TimeHit::Hour(14)), 20261225145530);
        assert_eq!(time_pick(20261225025530, TimeHit::Minute(5)), 20261225020530);
        assert_eq!(time_pick(20261225235900, TimeHit::Step(1)), 20261225000000);
        assert_eq!(time_pick(20261225000000, TimeHit::Step(-1)), 20261225235900);
        assert_eq!(time_pick(0, TimeHit::Hour(9)) % 1_000_000, 90000);
    }

    #[test]
    fn calendar_names_come_from_windows() {
        let months: std::collections::HashSet<_> = (1..=12).map(month_name).collect();
        assert_eq!(months.len(), 12);
        assert_eq!(Some(month_name(1)), ark_win::locale_string(ark_win::LOCALE_SMONTHNAME1));
        assert!((0..7).all(|d| !weekday_short(d).is_empty()));
    }

    #[test]
    fn calendar_hit_maps_cells_to_days() {
        let (w, h, head) = (CAL_W as f32, CAL_H as f32, 24.0_f32);
        let (cw, ch, grid_y) = cal_geometry(w, h, head);
        // El 1 de noviembre de 2026 cae en domingo: columna 6, fila 0.
        let x = 4.0 + cw * 6.0 + cw / 2.0;
        let y = grid_y + ch / 2.0;
        assert_eq!(
            calendar_hit(2026, 11, w, h, head, x, y),
            Some(CalHit::Day(20261101000000))
        );
        // Día 10: el 1 cae en domingo (celda 6), así que el 10 va a la celda
        // 15 → fila 2, columna 1.
        let x10 = 4.0 + cw * 1.0 + cw / 2.0;
        let y10 = grid_y + ch * 2.5;
        assert_eq!(
            calendar_hit(2026, 11, w, h, head, x10, y10),
            Some(CalHit::Day(20261110000000))
        );
        // Hueco antes del día 1: no hay nada que pulsar.
        assert_eq!(
            calendar_hit(2026, 11, w, h, head, 4.0 + cw / 2.0, grid_y + ch / 2.0),
            None
        );
        // Flechas de la cabecera.
        assert_eq!(
            calendar_hit(2026, 11, w, h, head, 8.0, 8.0),
            Some(CalHit::Prev)
        );
        assert_eq!(
            calendar_hit(2026, 11, w, h, head, w - 8.0, 8.0),
            Some(CalHit::Next)
        );
        // Zona de los nombres de los días: nada.
        assert_eq!(
            calendar_hit(2026, 11, w, h, head, w / 2.0, head + 8.0),
            None
        );
    }

    /// `TreeView`: las filas visibles respetan el colapso y la jerarquía.
    #[test]
    fn tree_rows_follow_expansion() {
        let mut tv = Control::treeview("tv", 0, 0, 200, 200);
        tv.nodes = vec![
            TreeNode {
                id: 1,
                parent: None,
                text: "A".into(),
                expanded: true,
            },
            TreeNode {
                id: 2,
                parent: Some(1),
                text: "A1".into(),
                expanded: true,
            },
            TreeNode {
                id: 3,
                parent: Some(2),
                text: "A1a".into(),
                expanded: true,
            },
            TreeNode {
                id: 4,
                parent: None,
                text: "B".into(),
                expanded: true,
            },
        ];
        let rows: Vec<(usize, i32)> = visible_tree_rows(&tv);
        assert_eq!(rows, vec![(0, 0), (1, 1), (2, 2), (3, 0)]);

        // Al plegar "A1" desaparece su hijo, no sus hermanos.
        tv.nodes[1].expanded = false;
        assert_eq!(visible_tree_rows(&tv), vec![(0, 0), (1, 1), (3, 0)]);

        // Al plegar la raíz desaparece toda la rama.
        tv.nodes[0].expanded = false;
        assert_eq!(visible_tree_rows(&tv), vec![(0, 0), (3, 0)]);
    }

    /// `TreeView`: ids estables, borrado en cascada y recorrido de hermanos.
    #[test]
    fn tree_actions_keep_ids_and_delete_subtrees() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control(Control::treeview("tv", 0, 0, 300, 200));
        let add = |win: &mut GuiWindow, text: &str, parent: u32| {
            win.tree_action(
                "tv",
                &TreeAction::Add {
                    parent,
                    text: text.to_string(),
                    options: String::new(),
                },
            )
            .as_number()
        };
        let root = add(&mut win, "Socios", 0);
        let a = add(&mut win, "Ana", root);
        let b = add(&mut win, "Luis", root);
        let a1 = add(&mut win, "Cuota", a);
        assert_eq!((root, a, b, a1), (1, 2, 3, 4));

        assert_eq!(
            win.tree_action("tv", &TreeAction::GetText(a)).as_text(),
            "Ana"
        );
        assert_eq!(
            win.tree_action("tv", &TreeAction::GetParent(a)).as_number(),
            root
        );
        assert_eq!(
            win.tree_action("tv", &TreeAction::GetChild(root))
                .as_number(),
            a
        );
        assert_eq!(
            win.tree_action("tv", &TreeAction::GetNext(a)).as_number(),
            b
        );
        assert_eq!(
            win.tree_action("tv", &TreeAction::GetNext(b)).as_number(),
            0,
            "el último hermano no tiene siguiente"
        );
        assert_eq!(win.tree_action("tv", &TreeAction::GetCount).as_number(), 4);

        // Borrar "Ana" se lleva "Cuota"; los ids de los demás no cambian.
        win.tree_action("tv", &TreeAction::Delete(a));
        assert_eq!(win.tree_action("tv", &TreeAction::GetCount).as_number(), 2);
        assert_eq!(
            win.tree_action("tv", &TreeAction::GetText(b)).as_text(),
            "Luis"
        );
        assert_eq!(
            win.tree_action("tv", &TreeAction::GetText(a1)).as_text(),
            ""
        );

        // `DeleteAll` deja el árbol vacío.
        win.tree_action("tv", &TreeAction::DeleteAll);
        assert_eq!(win.tree_action("tv", &TreeAction::GetCount).as_number(), 0);
    }

    /// `StatusBar`: el texto son las secciones y la primera es la de la
    /// izquierda (la que se estira).
    #[test]
    fn statusbar_parts_start_from_the_text() {
        let sb = Control::statusbar("sb", "Uno|Dos|Tres", 0, 0, 400, 26);
        assert_eq!(sb.items, vec!["Uno", "Dos", "Tres"]);
        assert_eq!(sb.text, "Uno");
        assert_eq!(sb.kind.default_size().1, 26);
    }

    #[test]
    fn skin_selectors_match_extra_panel_classes() {
        let skin = Skin::parse(".panel { background: #123456; }\n.dialog { background: #654321; }\n");
        let mut panel = Control::new(ControlKind::Window, "p1", "", 0, 0, 100, 100);
        panel.class = Some("panel dialog".to_string());
        let matched: Vec<_> = skin.rules.iter().filter(|r| r.matches(&panel)).collect();
        assert_eq!(matched.len(), 2, "both `panel` and `dialog` must apply");
    }

    /// Every shipped skin must produce rules, and none may repeat a selector:    /// a duplicated block is legal CSS but here it was an accident (a file was
    /// pasted twice), and it hides which of the two copies wins.
    #[test]
    fn shipped_skins_parse_without_repeated_selectors() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("demos");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            // The skins live outside the crate; skip when they are not there.
            return;
        };
        let mut count = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("arkskin") {
                continue;
            }
            count += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            let skin = Skin::parse(&text);
            assert!(
                !skin.rules.is_empty(),
                "{} no produjo ninguna regla",
                path.display()
            );
            // El encabezado entero: `.a, .b {` y `.b {` no son un duplicado, ni
            // los pasos (`50% {`) de dos `@keyframes`.
            let mut selectors: Vec<String> = strip_comments(&text)
                .split('}')
                .filter_map(|block| block.split_once('{'))
                .map(|(head, _)| head.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|head| !head.ends_with('%') && head != "from" && head != "to")
                .collect();
            let total = selectors.len();
            selectors.sort();
            selectors.dedup();
            assert_eq!(
                total,
                selectors.len(),
                "{} repite selectores (bloque duplicado)",
                path.display()
            );
            for control in ["dropdownlist", "combobox"] {
                assert!(
                    skin.rules
                        .iter()
                        .any(|rule| rule.type_name.as_deref() == Some(control)),
                    "{} no define el selector {control}",
                    path.display()
                );
            }
        }
        assert!(count >= 4, "se esperaban 4 skins, se leyeron {count}");
    }

    #[test]
    fn edit_uppercase_converts_typed_text() {
        let mut c = Control::edit("e", "", 0, 0, 100, 30);
        c.text_case = 1;
        assert!(c.insert_at_selection("peña ß"));
        assert_eq!(c.text, "PEÑA ß");
        c.text_case = -1;
        assert!(c.insert_at_selection("XY"));
        assert_eq!(c.text, "PEÑA ßxy");
    }

    #[test]
    fn edit_selection_replace_and_delete() {
        let mut c = Control::edit("e", "hello world", 0, 0, 100, 30);
        assert_eq!(c.selection(), (11, 11));
        c.sel_anchor = 6;
        c.cursor = 11;
        assert_eq!(c.selection(), (6, 11));
        assert!(c.insert_at_selection("AHK"));
        assert_eq!(c.text, "hello AHK");
        assert_eq!(c.cursor, 9);
        c.sel_anchor = 0;
        c.cursor = 5;
        assert!(c.delete_selection());
        assert_eq!(c.text, " AHK");
        assert_eq!(c.cursor, 0);
        assert!(!c.delete_selection());
    }

    /// Ventana con dos `Edit` y portapapeles en memoria: el escenario que pidió
    /// el usuario (copiar en uno y pegar en el otro) sin tocar el portapapeles
    /// real del equipo.
    fn two_edits() -> GuiWindow {
        let mut win = GuiWindow::new("t", 400, 200);
        win.use_memory_clipboard();
        win.add_control(Control::edit("e1", "hola mundo", 10, 10, 200, 30));
        win.add_control(Control::edit("e2", "", 10, 50, 200, 30));
        win
    }

    #[test]
    fn clearable_edit_shows_an_x_that_empties_the_field() {
        let mut win = two_edits();
        let mut style = StyleProps::default();
        style.set("clearable", "\"true\"");
        style.set("hint", "Ctrl F");
        win.set_control_style("e1", style.clone());
        win.set_control_style("e2", style);
        // Vacío: no hay ×, se ve la tecla-hint.
        let st2 = win.resolve(&win.controls[1]);
        assert!(edit_clear_box(&win.controls[1], &st2).is_none());
        let st = win.resolve(&win.controls[0]);
        let (bx, by, side) = edit_clear_box(&win.controls[0], &st).expect("con texto se ve la ×");
        assert!(bx + side <= 210.0 && bx > 150.0);
        // El cursor de mano sale de la misma prueba que el clic.
        assert!(win.over_edit_clear(0, (bx + side / 2.0) as i32, (by + side / 2.0) as i32));
        assert!(!win.over_edit_clear(0, 30, 25), "sobre el texto: cursor de texto");
        assert!(!win.over_edit_clear(1, (bx + side / 2.0) as i32, 65), "vacío: sin ×");
        win.on_lbutton_down((bx + side / 2.0) as i32, (by + side / 2.0) as i32);
        assert_eq!(win.controls[0].text, "");
        assert_eq!(win.focus_id.as_deref(), Some("e1"));
        win.controls[0].read_only = true;
        win.controls[0].text = "x".into();
        let st = win.resolve(&win.controls[0]);
        assert!(edit_clear_box(&win.controls[0], &st).is_none(), "sólo lectura: sin ×");
    }

    #[test]
    fn ctrl_a_selects_the_whole_edit() {
        let mut win = two_edits();
        win.set_focus(Some("e1"));
        win.on_key_with(VK_A, true, false);
        assert_eq!(win.controls[0].selection(), (0, 10));
    }

    #[test]
    fn ctrl_c_copies_the_selection_and_ctrl_v_pastes_it_elsewhere() {
        let mut win = two_edits();
        win.set_focus(Some("e1"));
        win.on_key_with(VK_A, true, false); // selecciona todo
        win.on_key_with(VK_C, true, false); // copia
        assert_eq!(win.controls[0].text, "hola mundo", "copiar no modifica");

        win.set_focus(Some("e2"));
        win.on_key_with(VK_V, true, false); // pega en el otro Edit
        assert_eq!(win.controls[1].text, "hola mundo");
        assert_eq!(win.controls[1].cursor, 10);
    }

    #[test]
    fn ctrl_v_replaces_the_selection_in_the_same_edit() {
        let mut win = two_edits();
        win.set_focus(Some("e1"));
        win.on_key_with(VK_A, true, false);
        win.on_key_with(VK_C, true, false);
        // Selecciona "mundo" (posiciones 5..10) y pega encima.
        win.controls[0].sel_anchor = 5;
        win.controls[0].cursor = 10;
        win.on_key_with(VK_V, true, false);
        assert_eq!(win.controls[0].text, "hola hola mundo");
    }

    #[test]
    fn ctrl_x_cuts_and_ctrl_v_brings_it_back() {
        let mut win = two_edits();
        win.set_focus(Some("e1"));
        win.on_key_with(VK_A, true, false);
        win.on_key_with(VK_X, true, false);
        assert_eq!(win.controls[0].text, "");
        assert_eq!(win.controls[0].cursor, 0);

        win.on_key_with(VK_V, true, false);
        assert_eq!(win.controls[0].text, "hola mundo");
    }

    /// En `ReadOnly` se puede seleccionar y copiar, pero no pegar ni cortar.
    #[test]
    fn read_only_allows_copy_but_rejects_paste() {
        let mut win = two_edits();
        win.controls[0].read_only = true;
        win.set_focus(Some("e1"));
        win.on_key_with(VK_A, true, false);
        assert_eq!(win.controls[0].selection(), (0, 10), "seleccionar sí");

        win.on_key_with(VK_C, true, false);
        win.on_key_with(VK_V, true, false);
        assert_eq!(
            win.controls[0].text, "hola mundo",
            "pegar no debe cambiar nada"
        );
        win.on_key_with(VK_X, true, false);
        assert_eq!(win.controls[0].text, "hola mundo", "cortar tampoco");
    }

    /// Mayúsculas + flechas extienden la selección sin colapsarla.
    #[test]
    fn shift_arrows_extend_the_selection() {
        let mut win = two_edits();
        win.set_focus(Some("e1"));
        win.controls[0].cursor = 0;
        win.controls[0].sel_anchor = 0;
        for _ in 0..4 {
            win.on_key_with(VK_RIGHT, false, true);
        }
        assert_eq!(win.controls[0].selection(), (0, 4));
        // Sin Shift, la flecha colapsa la selección al borde.
        win.on_key_with(VK_LEFT, false, false);
        assert_eq!(win.controls[0].selection(), (0, 0));
    }

    #[test]
    fn paste_normalises_line_endings_and_drops_them_in_a_single_line() {
        assert_eq!(
            paste_chars("a\r\nb\rc\nd", true),
            vec!['a', '\n', 'b', '\n', 'c', '\n', 'd']
        );
        assert_eq!(paste_chars("a\r\nb", false), vec!['a', 'b']);
        assert_eq!(
            paste_chars("sin saltos", false),
            "sin saltos".chars().collect::<Vec<_>>()
        );
    }

    /// Un `Edit` multilínea conserva los saltos al pegar un bloque.
    #[test]
    fn multiline_edit_keeps_pasted_newlines() {
        let mut win = GuiWindow::new("t", 400, 200);
        win.use_memory_clipboard();
        let mut e = Control::edit("m", "", 10, 10, 200, 90);
        e.rows = 4;
        win.add_control(e);
        win.clipboard_mem = Some("uno\ndos".to_string());
        win.set_focus(Some("m"));
        win.on_key_with(VK_V, true, false);
        assert_eq!(win.controls[0].text, "uno\ndos");
    }

    #[test]
    fn parses_css_skin() {
        let skin = Skin::parse(
            r#"
            window { background: #1e1e2e; }
            button.primary {
                background: linear-gradient(#89b4fa, #74c7ec);
                color: #11111b;
                radius: 12;
                shadow: 14;
                shadow-color: rgba(0, 0, 0, 0.4);
            }
            button.primary:hover { background: #a6d0ff; }
            "#,
        );
        assert_eq!(skin.rules.len(), 3);
        let rule = &skin.rules[1];
        assert_eq!(rule.type_name.as_deref(), Some("button"));
        assert_eq!(rule.class.as_deref(), Some("primary"));
        assert_eq!(rule.props.radius, Some(12));
        assert_eq!(rule.props.bg_start, Some(rgb(0x89, 0xb4, 0xfa)));
        assert_eq!(rule.props.bg_end, Some(rgb(0x74, 0xc7, 0xec)));
        assert_eq!(skin.rules[2].state.as_deref(), Some("hover"));
    }

    #[test]
    fn parses_legacy_skin() {
        let skin = Skin::parse("[button#ok]\nbg=#ff0000\nradius=8\n\n[text]\nfg=#ffffff\n");
        assert_eq!(skin.rules.len(), 2);
        assert_eq!(skin.rules[0].id.as_deref(), Some("ok"));
        assert_eq!(skin.rules[0].props.bg, Some(rgb(0xFF, 0, 0)));
        assert_eq!(skin.rules[1].type_name.as_deref(), Some("text"));
    }

    #[test]
    fn colours() {
        assert_eq!(parse_color("#f00"), Some(rgb(255, 0, 0)));
        assert_eq!(parse_color("#ff0000"), Some(rgb(255, 0, 0)));
        assert_eq!(parse_color("#80ff0000"), Some(argb(0x80, 255, 0, 0)));
        assert_eq!(parse_color("rgba(0,0,0,0.5)"), Some(argb(128, 0, 0, 0)));
        assert_eq!(parse_color("transparent"), Some(0));
    }

    #[test]
    fn selector_matching_and_cascade() {
        let skin = Skin::parse(
            r#"
            button { background: #111111; color: #ffffff; }
            button.primary { background: #222222; }
            button.primary:hover { background: #333333; }
            "#,
        );
        let mut ctl = Control::button("ok", "OK", 0, 0, 100, 30).with_class("primary");
        let base = win_with(&skin, &ctl);
        assert_eq!(base.bg, Some(rgb(0x22, 0x22, 0x22)));
        ctl.hovered = true;
        let hover = win_with(&skin, &ctl);
        assert_eq!(hover.bg, Some(rgb(0x33, 0x33, 0x33)));
    }

    #[test]
    fn datetime_calendar_takes_the_skin_background_with_its_text() {
        let mut win = GuiWindow::new("t", 300, 200);
        let mut date = Control::new(ControlKind::DateTime, "d", "", 0, 0, 140, 30);
        date.focused = true;
        let plain = win.dropdown_style(&date);
        assert_eq!(plain.bg, Some(win.theme.panel));
        assert_eq!(plain.border, Some(win.theme.border));
        win.skin = Skin::parse("datetime { background: #141B23; color: #E8EEF3; border-color: #2C3844; }");
        let st = win.dropdown_style(&date);
        assert_eq!(st.bg, Some(parse_color("#141B23").unwrap()));
        assert_eq!(st.fg, parse_color("#E8EEF3").unwrap());
        assert_eq!(st.border, Some(parse_color("#2C3844").unwrap()));
    }

    #[test]
    fn chosen_item_colors_come_from_the_skin_or_the_accent() {
        let d = Control::new(ControlKind::DateTime, "d", "", 0, 0, 140, 30);
        let colors = |skin: &str| win_with(&Skin::parse(skin), &d).selection();
        let theme = GuiWindow::new("t", 10, 10).theme;
        assert_eq!(colors(""), (theme.accent, theme.accent_fg));
        assert_eq!(
            colors("datetime { selection-background: #17403A; selection-color: #9BEBDD; }"),
            (rgb(0x17, 0x40, 0x3A), rgb(0x9B, 0xEB, 0xDD))
        );
        assert_eq!(
            colors("datetime { color: #111111; selection-background: #EEEEEE; }"),
            (rgb(0xEE, 0xEE, 0xEE), rgb(0x11, 0x11, 0x11))
        );
    }

    #[test]
    fn dropdown_skin_colors_apply_to_closed_and_open_controls() {
        let skin = Skin::parse(
            r#"
            dropdownlist { background: #123456; color: #abcdef; border-color: #fedcba; }
            combobox { background: #654321; color: #fedcba; border-color: #abcdef; }
            "#,
        );
        let mut win = GuiWindow::new("t", 300, 200);
        win.skin = skin;

        let ddl = Control::dropdownlist("ddl", 0, 0, 120, 30);
        let closed = win.resolve(&ddl);
        let popup = win.dropdown_style(&ddl);
        assert_eq!(closed.bg, Some(rgb(0x12, 0x34, 0x56)));
        assert_eq!(popup.bg, closed.bg);
        assert_eq!(popup.border, Some(rgb(0xfe, 0xdc, 0xba)));
        assert_eq!(closed.fg, rgb(0xab, 0xcd, 0xef));

        let combo = Control::combobox("combo", "", 0, 40, 120, 30);
        let combo_style = win.dropdown_style(&combo);
        assert_eq!(combo_style.bg, Some(rgb(0x65, 0x43, 0x21)));
        assert_eq!(combo_style.border, Some(rgb(0xab, 0xcd, 0xef)));
        assert_eq!(combo_style.fg, rgb(0xfe, 0xdc, 0xba));
    }

    fn win_with(skin: &Skin, ctl: &Control) -> Resolved {
        let mut win = GuiWindow::new("t", 200, 100);
        win.skin = skin.clone();
        win.resolve(ctl)
    }

    /// S80-03: `TabOnEnter` (= `EnterNext`) salta sin emitir `submit` y en el
    /// último control no envuelve; sin la opción, Enter emite `submit`.
    #[test]
    fn tab_on_enter_skips_submit_and_stops_at_the_last_control() {
        let (tx, rx) = mpsc::channel();
        let mut win = GuiWindow::new("t", 300, 200);
        win.event_tx = Some(tx);
        win.add_control(Control::edit("e1", "", 10, 10, 100, 30).with_enter_next(true));
        win.add_control(Control::label("l", "x", 10, 45, 100, 20));
        win.add_control(Control::edit("e2", "", 10, 70, 100, 30).with_enter_next(true));
        win.add_control(Control::edit("e3", "", 10, 110, 100, 30));
        win.set_focus(Some("e1"));
        win.on_key(VK_RETURN);
        assert_eq!(win.focus_id.as_deref(), Some("e2"));
        win.on_key(VK_RETURN);
        assert_eq!(win.focus_id.as_deref(), Some("e3"));
        // e3 no tiene la opción: Enter emite submit y no mueve.
        win.on_key(VK_RETURN);
        assert_eq!(win.focus_id.as_deref(), Some("e3"));
        let events: Vec<_> = rx.try_iter().map(|e| (e.control_id, e.event)).collect();
        assert!(!events.iter().any(|(id, ev)| *ev == "submit" && id != "e3"), "{events:?}");
        assert!(events.contains(&("e3".to_string(), "submit")));
        // Último control con la opción: no envuelve al primero.
        win.controls[3].enter_next = true;
        win.on_key(VK_RETURN);
        assert_eq!(win.focus_id.as_deref(), Some("e3"));
    }

    /// Enter con `enter-next` saltea botones sin tab-stop y no se escapa del
    /// panel visible a la ventana de atrás.
    #[test]
    fn enter_next_skips_non_tab_stops_and_stays_in_the_panel() {
        let mut win = GuiWindow::new("t", 600, 400);
        win.add_control(Control::edit("atras", "", 0, 0, 100, 30));
        let mut panel = Panel::new("p", 100, 50, 400, 300);
        panel.visible = true;
        assert!(win.add_panel(panel));
        win.add_control_in(Some("p"), Control::edit("a", "", 10, 10, 100, 30).with_enter_next(true));
        win.add_control_in(
            Some("p"),
            Control::new(ControlKind::Button, "boton", "X", 10, 50, 80, 30).with_tab_stop(false),
        );
        win.add_control_in(Some("p"), Control::edit("b", "", 10, 90, 100, 30).with_enter_next(true));
        win.set_focus(Some("a"));
        win.on_key(VK_RETURN);
        assert_eq!(win.focus_id.as_deref(), Some("b"), "saltea el botón sin tab-stop");
        win.focus_next(false);
        assert_eq!(win.focus_id.as_deref(), Some("a"), "Tab envuelve dentro del panel");
    }

    /// S80-03: el clic que da el foco no borra la selección de
    /// `SelectedOnEntry`; un segundo clic (ya con foco) sí coloca el caret.
    #[test]
    fn click_keeps_selected_on_entry_selection() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::edit("e1", "hola", 10, 10, 160, 30).with_selected_on_entry(true));
        win.on_lbutton_down(40, 25);
        win.on_lbutton_up(40, 25);
        assert_eq!(win.controls[0].selection(), (0, 4));
        std::thread::sleep(std::time::Duration::from_millis(5));
        win.on_lbutton_down(150, 25);
        let (a, b) = win.controls[0].selection();
        assert_eq!(a, b, "con el foco ya puesto el clic coloca el caret");
    }

    #[test]
    fn focus_events_emitted() {
        let (tx, rx) = mpsc::channel();
        let mut win = GuiWindow::new("test", 300, 200);
        win.event_tx = Some(tx);
        win.add_control(Control::edit("e1", "Hello", 10, 10, 100, 30));
        win.add_control(Control::edit("e2", "World", 10, 50, 100, 30));

        win.set_focus(Some("e1"));
        let ev1 = rx.recv().unwrap();
        assert_eq!(ev1.control_id, "e1");
        assert_eq!(ev1.event, "focus");
        let ev2 = rx.recv().unwrap();
        assert_eq!(ev2.control_id, "e1");
        assert_eq!(ev2.event, "gotfocus");

        win.set_focus(Some("e2"));
        let ev_lost1 = rx.recv().unwrap();
        assert_eq!(ev_lost1.control_id, "e1");
        assert_eq!(ev_lost1.event, "losefocus");
        let ev_lost2 = rx.recv().unwrap();
        assert_eq!(ev_lost2.control_id, "e1");
        assert_eq!(ev_lost2.event, "lostfocus");

        let ev_got1 = rx.recv().unwrap();
        assert_eq!(ev_got1.control_id, "e2");
        assert_eq!(ev_got1.event, "focus");
        let ev_got2 = rx.recv().unwrap();
        assert_eq!(ev_got2.control_id, "e2");
        assert_eq!(ev_got2.event, "gotfocus");
    }

    #[test]
    fn tab_navigation_and_enter_next() {
        let mut win = GuiWindow::new("test", 300, 200);
        win.add_control(Control::edit("e1", "1", 10, 10, 100, 30));
        win.add_control(Control::edit("e2", "2", 10, 50, 100, 30).with_enter_next(true));
        win.add_control(Control::button("b1", "B", 10, 90, 80, 30));

        // Start with no focus, Tab focuses first
        win.focus_next(false);
        assert_eq!(win.focus_id.as_deref(), Some("e1"));

        // Tab moves to e2
        win.focus_next(false);
        assert_eq!(win.focus_id.as_deref(), Some("e2"));

        // Tab moves to b1
        win.focus_next(false);
        assert_eq!(win.focus_id.as_deref(), Some("b1"));

        // Tab wraps around to e1
        win.focus_next(false);
        assert_eq!(win.focus_id.as_deref(), Some("e1"));

        // Shift+Tab moves backward to b1
        win.focus_next(true);
        assert_eq!(win.focus_id.as_deref(), Some("b1"));

        // Shift+Tab moves to e2
        win.focus_next(true);
        assert_eq!(win.focus_id.as_deref(), Some("e2"));

        // On key Enter in e2 (which has enter_next = true) advances to b1
        win.on_key(VK_RETURN);
        assert_eq!(win.focus_id.as_deref(), Some("b1"));
    }

    #[test]
    fn hidden_and_disabled_controls_are_not_interactive() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::edit("hidden", "H", 10, 10, 100, 30).with_visible(false));
        win.add_control(Control::edit("disabled", "D", 10, 50, 100, 30).with_enabled(false));
        win.add_control(Control::edit("normal", "N", 10, 90, 100, 30));

        assert_eq!(win.hit(20, 20), None);
        assert_eq!(win.hit(20, 60), None);
        assert_eq!(win.hit(20, 100), Some(2));

        win.set_focus(Some("hidden"));
        assert_eq!(win.focus_id, None);
        win.set_focus(Some("disabled"));
        assert_eq!(win.focus_id, None);
        win.focus_next(false);
        assert_eq!(win.focus_id.as_deref(), Some("normal"));
    }

    /// The `.arkui` designer paints real controls but must not let them behave
    /// like a running app: a design-only control is not hit by the GUI (so it
    /// never presses, types, opens or focuses), yet it is still painted and
    /// the designer selects it with its own hit-test.
    #[test]
    fn design_only_controls_are_painted_but_never_interactive() {
        let mut win = GuiWindow::new("design", 240, 120);
        win.add_control(Control::button("live", "Live", 10, 10, 100, 30));
        win.add_control(
            Control::button("inert", "Inert", 10, 60, 100, 30).with_design_only(true),
        );
        assert!(win.controls[0].accepts_input());
        assert!(!win.controls[1].accepts_input());
        assert_eq!(win.hit(20, 20), Some(0));
        assert_eq!(win.hit(20, 70), None);
        win.set_focus(Some("inert"));
        assert_eq!(win.focus_id, None);
        assert!(win.resolve(&win.controls[1]).fg != 0, "sigue pintándose");
    }

    #[test]
    fn disabled_control_is_dimmed_and_reports_skin_state() {
        let win = GuiWindow::new("t", 200, 100);
        let normal = Control::button("b", "B", 10, 10, 80, 30);
        let disabled = normal.clone().with_enabled(false);
        assert!(disabled.has_state("disabled"));
        assert!(!normal.has_state("disabled"));
        assert!(normal.has_state("enabled"));
        assert!(!disabled.accepts_input());
        assert_ne!(win.resolve(&normal).fg, win.resolve(&disabled).fg);
    }

    #[test]
    fn read_only_edit_blocks_edits_but_keeps_selection() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::edit("e", "abc", 10, 10, 100, 30).with_read_only(true));
        win.set_focus(Some("e"));
        win.on_char('X');
        assert_eq!(win.controls[0].text, "abc");
        win.on_key(VK_BACK);
        assert_eq!(win.controls[0].text, "abc");
        win.on_key(VK_HOME);
        assert_eq!(win.controls[0].cursor, 0);
    }

    /// El registro de Ark2Exe (0.3.0): varios renglones en un Edit de una línea
    /// se dibujaban uno encima del otro.
    #[test]
    fn single_line_edit_lays_newlines_out_as_one_line() {
        let ctl = Control::edit("e", "uno\r\ndos\ntres", 10, 10, 300, 30);
        let win = GuiWindow::new("t", 400, 200);
        let view = build_edit_view(&ctl, &win.resolve(&ctl), &|s: &str| s.chars().count() as f32);
        assert_eq!(view.layout.lines.len(), 1);
        assert_eq!(view.layout.lines[0].end, ctl.text.chars().count());
    }

    #[test]
    fn multiline_edit_inserts_newlines_and_keeps_wrap_flag() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(
            Control::edit("e", "a", 10, 10, 100, 80)
                .with_rows(3)
                .with_wrap(false)
                .with_right(true),
        );
        assert!(win.controls[0].multiline());
        assert!(!win.controls[0].wrap);
        assert!(win.controls[0].right);
        win.set_focus(Some("e"));
        win.on_key(VK_RETURN);
        assert_eq!(win.controls[0].text, "a\n");
        win.controls[0].insert_at_selection("b");
        assert_eq!(win.controls[0].text, "a\nb");
    }

    /// `GuiCtrl.Move` / `GuiCtrl.Opt` / hot `Enabled` / `Visible` all arrive
    /// as a sparse `ControlUpdate`; only the fields present may change.
    /// Un arrastre no encola un reacomodo por cada movimiento del mouse.
    #[test]
    fn splitter_drag_waits_for_the_layout_and_ends_with_one_change() {
        let mut win = GuiWindow::new("t", 400, 200);
        win.add_control(Control::new(ControlKind::Splitter, "bar", "", 200, 0, 10, 200));
        let (tx, rx) = mpsc::channel();
        win.event_tx = Some(tx);
        let next = || rx.try_recv().ok().map(|e| (e.event, e.width));
        win.on_lbutton_down(204, 50);
        win.on_lbutton_up(204, 50);
        assert_eq!(next(), None, "un clic no mueve nada");
        win.on_lbutton_down(204, 50);
        win.on_mouse_move(224, 50, true);
        win.on_mouse_move(234, 50, true);
        win.on_mouse_move(244, 50, true);
        assert_eq!(next(), Some(("splitdrag", 220)));
        assert_eq!(next(), None, "espera la respuesta");
        win.update_control("bar", ControlUpdate { x: Some(220), ..Default::default() });
        assert_eq!(next(), Some(("splitdrag", 240)));
        win.on_mouse_move(254, 50, true);
        win.on_lbutton_up(254, 50);
        assert_eq!(next(), Some(("splitdrag", 250)));
        assert_eq!(next(), Some(("change", 0)));
        assert_eq!(next(), None);
    }

    #[test]
    fn update_control_applies_only_present_fields() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::edit("e", "abc", 10, 20, 100, 30));
        win.update_control(
            "e",
            ControlUpdate {
                x: Some(50),
                read_only: Some(true),
                visible: Some(false),
                ..Default::default()
            },
        );
        let c = &win.controls[0];
        assert_eq!((c.x, c.y, c.w, c.h), (50, 20, 100, 30));
        assert!(c.read_only);
        assert!(!c.visible);
        assert!(c.enabled, "unmentioned fields must stay untouched");
        assert!(c.wrap);

        win.update_control(
            "e",
            ControlUpdate {
                enabled: Some(false),
                w: Some(180),
                ..Default::default()
            },
        );
        let c = &win.controls[0];
        assert_eq!((c.x, c.w), (50, 180));
        assert!(!c.enabled);
        assert!(!c.visible, "visible must not be reset implicitly");
        // Unknown ids are ignored rather than panicking.
        win.update_control("missing", ControlUpdate::default());
        assert_eq!(win.controls.len(), 1);
    }

    /// Regresión (bug reportado 9-nov-2026): un control con `lr` **no** debe
    /// desplazarse en vertical. Antes se aplicaba la regla proporcional de
    /// WinForms y el `Tab` bajaba 34 px hasta quedar encima del `ListView`.
    #[test]
    fn anchors_never_move_a_control_on_an_unanchored_axis() {
        let mut win = GuiWindow::new("t", 1000, 760);
        let mut tab = Control::new(
            ControlKind::Tab,
            "tab",
            "Todos|Stock bajo",
            366,
            92,
            614,
            42,
        );
        tab.tabs = vec!["Todos".into(), "Stock bajo".into()];
        tab.anchor = ANCHOR_LEFT | ANCHOR_RIGHT;
        win.add_control(tab);
        let mut lv = Control::listview("lv", "A|B", 366, 142, 614, 420);
        lv.anchor = ANCHOR_LEFT | ANCHOR_TOP | ANCHOR_RIGHT | ANCHOR_BOTTOM;
        win.add_control(lv);

        win.apply_anchors(1920, 1040);
        assert_eq!(
            (win.controls[0].y, win.controls[0].h),
            (92, 42),
            "`lr` estira el ancho pero no toca la vertical"
        );
        assert_eq!(win.controls[0].w, 614 + 920);
        assert_eq!(win.controls[1].y, 142, "el ListView sigue debajo del Tab");
        assert!(
            win.controls[1].y >= win.controls[0].y + win.controls[0].h,
            "no deben solaparse"
        );

        // `Anchor=none` (y el valor por defecto `lt`): no se mueve nada.
        let mut fixed = Control::edit("e", "", 50, 60, 100, 24);
        fixed.anchor = 0;
        win.add_control(fixed);
        win.apply_anchors(1600, 900);
        let e = &win.controls[2];
        assert_eq!((e.x, e.y, e.w, e.h), (50, 60, 100, 24));

        // Solo `r` y solo `b`: el control se desplaza pegado a esos bordes.
        let mut rb = Control::button("b", "x", 400, 300, 80, 30);
        rb.anchor = ANCHOR_RIGHT | ANCHOR_BOTTOM;
        win.add_control(rb);
        win.apply_anchors(1920, 1040);
        let b = &win.controls[3];
        assert_eq!((b.x, b.y, b.w, b.h), (1320, 580, 80, 30));
    }

    /// The minimum size protects the design: by default the window cannot be
    /// dragged below the client area it was created with, and `MinSize=0`
    /// lifts the limit. `WM_GETMINMAXINFO` wants window coordinates, so the
    /// frame overhead must be added.
    #[test]
    fn minimum_size_defaults_to_the_design_size() {
        let (style, _) = window_styles_for(true, false, false, false, false);
        let (dx, dy) = frame_extra_with_title_bar(style, false, 0, CUSTOM_TITLE_BAR_HEIGHT);
        assert!(dx > 0 && dy > 0, "el marco siempre ocupa algo");

        let mut win = GuiWindow::new("t", 1000, 760);
        assert_eq!((win.min_w, win.min_h), (1000, 760));
        assert_eq!(win.min_track_size(), (1000 + dx, 760 + dy));

        // Solo un eje limitado: el otro queda libre.
        win.set_min_size(900, 0);
        assert_eq!(win.min_track_size(), (900 + dx, 0));

        // `MinSize=0`: sin límite, la ventana se puede achicar como antes.
        win.set_min_size(0, 0);
        assert_eq!(win.min_track_size(), (0, 0));

        // Valores negativos se tratan como 0.
        win.set_min_size(-50, -1);
        assert_eq!((win.min_w, win.min_h), (0, 0));
    }

    /// `Anchor` text form: letters, words, `all`/`none`, case-insensitive.
    #[test]
    fn anchors_parse_and_format() {
        assert_eq!(parse_anchors("ltrb"), Some(15));
        assert_eq!(parse_anchors("lr"), Some(ANCHOR_LEFT | ANCHOR_RIGHT));
        assert_eq!(parse_anchors("LT"), Some(ANCHOR_LEFT | ANCHOR_TOP));
        assert_eq!(
            parse_anchors("left,top,right,bottom"),
            Some(ANCHOR_LEFT | ANCHOR_TOP | ANCHOR_RIGHT | ANCHOR_BOTTOM)
        );
        assert_eq!(
            parse_anchors("left right"),
            Some(ANCHOR_LEFT | ANCHOR_RIGHT)
        );
        assert_eq!(parse_anchors("all"), Some(15));
        assert_eq!(parse_anchors("none"), Some(0));
        assert_eq!(parse_anchors(""), Some(0));
        assert_eq!(parse_anchors("centro"), None);

        assert_eq!(anchors_str(15), "ltrb");
        assert_eq!(anchors_str(ANCHOR_LEFT | ANCHOR_TOP), "lt");
        assert_eq!(anchors_str(0), "none");
        assert_eq!(anchors_str(ANCHOR_DEFAULT), "lt");
    }

    /// Resizing the window re-runs the anchor math: `ltrb` stretches, `r`
    /// follows the edge, `l` (default `lt`) stays put, and a second resize
    /// computes from the original base (no drift).
    #[test]
    fn anchors_resize_with_the_window() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control(Control::edit("fijo", "", 10, 10, 100, 24)); // lt
        win.add_control(Control::edit("ancho", "", 120, 10, 200, 24)); // lr
        let mut lv = Control::listview("lv", "A|B", 10, 60, 380, 200);
        lv.anchor = ANCHOR_LEFT | ANCHOR_TOP | ANCHOR_RIGHT | ANCHOR_BOTTOM;
        win.add_control(lv);
        let mut pie = Control::label("pie", "estado", 10, 270, 380, 20);
        pie.anchor = ANCHOR_LEFT | ANCHOR_RIGHT | ANCHOR_BOTTOM;
        win.add_control(pie);
        // Base is the authored box with a 400×300 client area.
        assert_eq!(win.controls[2].base, [10, 60, 380, 200]);

        win.update_control(
            "ancho",
            ControlUpdate {
                anchor: Some(ANCHOR_LEFT | ANCHOR_RIGHT),
                ..Default::default()
            },
        );

        win.apply_anchors(800, 600);
        let fijo = &win.controls[0];
        assert_eq!(
            (fijo.x, fijo.y, fijo.w, fijo.h),
            (10, 10, 100, 24),
            "sin anclaje derecho/inferior el control no cambia"
        );
        let ancho = &win.controls[1];
        assert_eq!((ancho.x, ancho.w), (120, 600), "lr estira el ancho");
        let lv = &win.controls[2];
        assert_eq!((lv.x, lv.y, lv.w, lv.h), (10, 60, 780, 500));
        let pie = &win.controls[3];
        assert_eq!((pie.y, pie.h, pie.w), (570, 20, 780));

        // Volver al tamaño original restaura las cajas exactas (base, no delta).
        win.apply_anchors(400, 300);
        assert_eq!(win.controls[2].w, 380);
        assert_eq!(win.controls[2].h, 200);
        assert_eq!(win.controls[1].w, 200);
    }

    #[test]
    fn classless_arkui_containers_do_not_paint_a_surface() {
        let mut c = Control::groupbox("layout", "", 0, 0, 100, 50);
        assert!(
            !c.has_invisible_arkui_surface(),
            "a classic GroupBox keeps its surface"
        );
        c.arkui_container = true;
        assert!(c.has_invisible_arkui_surface());
        c.class = Some("card".into());
        assert!(
            !c.has_invisible_arkui_surface(),
            "a classed declarative container keeps its skin"
        );
    }

    /// `Stretch` makes the `ListView` scale its explicit column widths so the
    /// grid fills the control instead of leaving a gap on the right.
    #[test]
    fn listview_stretch_columns_follow_width() {
        let mut lv = Control::listview("lv", "A|B", 0, 0, 300, 120);
        lv.col_widths = vec![100, 200];
        let total =
            |lv: &Control, w: f32| -> f32 { lv.column_bounds(w).iter().map(|(_, cw)| *cw).sum() };
        assert!((total(&lv, 300.0) - 300.0).abs() < 0.5);
        // Without `Stretch` the columns keep their authored width.
        assert!((total(&lv, 600.0) - 300.0).abs() < 0.5);
        lv.stretch_cols = true;
        assert!((total(&lv, 600.0) - 600.0).abs() < 0.5);
        let bounds = lv.column_bounds(600.0);
        assert!(
            (bounds[0].1 - 200.0).abs() < 0.5,
            "las proporciones se mantienen"
        );
        assert!((bounds[1].1 - 400.0).abs() < 0.5);
    }

    /// ListView: rows are 1-based, `Modify` only touches the supplied cells,
    /// and column operations keep every row padded to the new column count.
    #[test]
    fn listview_rows_columns_and_selection() {
        let mut win = GuiWindow::new("t", 500, 300);
        win.add_control(Control::listview("lv", "Nombre|Edad", 10, 10, 400, 160));
        let add = |win: &mut GuiWindow, opts: &str, cells: &[&str]| -> i32 {
            win.list_action(
                "lv",
                &ListAction::AddRow {
                    options: opts.to_string(),
                    cells: cells.iter().map(|s| s.to_string()).collect(),
                },
            )
            .as_number()
        };
        assert_eq!(add(&mut win, "", &["Ana", "28"]), 1);
        assert_eq!(add(&mut win, "Select", &["Beto", "31"]), 2);
        assert_eq!(win.controls[0].value, 2);
        assert_eq!(
            win.list_action("lv", &ListAction::RowCount),
            ListReply::Number(2)
        );
        assert_eq!(
            win.list_action("lv", &ListAction::SelectedCount),
            ListReply::Number(1)
        );

        win.list_action(
            "lv",
            &ListAction::ModifyRow {
                row: 1,
                options: String::new(),
                cells: vec![Some("Ana Maria".into()), None],
            },
        );
        assert_eq!(
            win.list_action("lv", &ListAction::CellText { row: 1, col: 1 }),
            ListReply::Text("Ana Maria".into())
        );
        assert_eq!(
            win.list_action("lv", &ListAction::CellText { row: 1, col: 2 }),
            ListReply::Text("28".into()),
            "omitted cells must keep their old value"
        );
        let blank = ListAction::ModifyRow { row: 2, options: String::new(), cells: vec![None, Some(String::new())] };
        win.list_action("lv", &blank);
        assert_eq!(win.list_action("lv", &ListAction::CellText { row: 2, col: 2 }), ListReply::Text(String::new()));

        assert_eq!(
            win.list_action(
                "lv",
                &ListAction::AddCol {
                    col: 2,
                    title: "Ciudad".into(),
                    width: 0,
                    align: Some(ColumnAlign::Right),
                }
            ),
            ListReply::Number(2)
        );
        assert_eq!(win.controls[0].columns, vec!["Nombre", "Ciudad", "Edad"]);
        assert_eq!(win.controls[0].grid[0], vec!["Ana Maria", "", "28"]);
        assert_eq!(
            win.controls[0].col_align,
            vec![ColumnAlign::Left, ColumnAlign::Right, ColumnAlign::Left]
        );
        assert_eq!(
            win.list_action("lv", &ListAction::ColumnCount),
            ListReply::Number(3)
        );
        win.list_action(
            "lv",
            &ListAction::ModifyCol {
                col: 1,
                title: Some("Persona".into()),
                width: Some(160),
                align: Some(ColumnAlign::Center),
                style: None,
                font_size: None,
                extra: None,
            },
        );
        assert_eq!(win.controls[0].columns[0], "Persona");
        assert_eq!(win.controls[0].col_widths[0], 160);
        assert_eq!(win.controls[0].col_align[0], ColumnAlign::Center);

        // Deleting the row above the selection shifts it (2 -> 1).
        assert_eq!(
            win.list_action("lv", &ListAction::DeleteRow(Some(1))),
            ListReply::Number(1)
        );
        assert_eq!(win.controls[0].value, 1);
        assert_eq!(
            win.list_action("lv", &ListAction::DeleteCol(3)),
            ListReply::Number(1)
        );
        assert_eq!(win.controls[0].columns.len(), 2);
        assert_eq!(win.controls[0].grid[0].len(), 2);
        assert_eq!(
            win.controls[0].col_align,
            vec![ColumnAlign::Center, ColumnAlign::Right],
            "DeleteCol must keep alignment attached to the surviving columns"
        );
        assert_eq!(
            win.list_action("lv", &ListAction::DeleteRow(None)),
            ListReply::Number(1)
        );
        assert_eq!(
            win.list_action("lv", &ListAction::RowCount),
            ListReply::Number(0)
        );
        assert_eq!(win.controls[0].value, 0);
    }

    /// ListBox: `Value` is 1-based, `Choose` by text works and keyboard
    /// navigation scrolls the selection into view.
    #[test]
    fn listbox_add_delete_choose_and_keyboard() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems(vec!["uno".into(), "dos".into(), "tres".into()]),
        );
        assert_eq!(
            win.list_action("lb", &ListAction::ItemCount),
            ListReply::Number(3)
        );
        win.list_action(
            "lb",
            &ListAction::AddItems(vec!["cuatro".into(), "cinco".into()]),
        );
        assert_eq!(
            win.list_action("lb", &ListAction::ItemCount),
            ListReply::Number(5)
        );
        assert_eq!(
            win.list_action("lb", &ListAction::ChooseIndex(2)),
            ListReply::Number(2)
        );
        assert_eq!(
            win.list_action("lb", &ListAction::ItemText(2)),
            ListReply::Text("dos".into())
        );
        assert_eq!(
            win.list_action("lb", &ListAction::ChooseText("cinco".into())),
            ListReply::Number(5)
        );
        assert!(
            win.controls[0].scroll > 0,
            "selection must scroll into view"
        );

        win.set_focus(Some("lb"));
        win.on_key(VK_HOME);
        assert_eq!(win.controls[0].value, 1);
        assert_eq!(win.controls[0].scroll, 0);
        win.on_key(VK_DOWN);
        assert_eq!(win.controls[0].value, 2);
        win.on_key(VK_END);
        assert_eq!(win.controls[0].value, 5);
        assert!(win.controls[0].scroll > 0);

        win.list_action("lb", &ListAction::DeleteItem(Some(1)));
        assert_eq!(
            win.list_action("lb", &ListAction::ItemCount),
            ListReply::Number(4)
        );
        win.list_action("lb", &ListAction::DeleteItem(None));
        assert_eq!(
            win.list_action("lb", &ListAction::ItemCount),
            ListReply::Number(0)
        );
    }

    #[test]
    fn list_controls_scroll_with_the_wheel() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        win.on_wheel(20, 20, -120);
        assert_eq!(win.controls[0].scroll, 3);
        win.on_wheel(20, 20, 120);
        assert_eq!(win.controls[0].scroll, 0);
        // Wheel outside the control is a no-op.
        win.on_wheel(290, 190, -120);
        assert_eq!(win.controls[0].scroll, 0);
    }

    #[test]
    fn dropdown_popup_has_arrows_wheel_and_row_scrolling() {
        let mut win = GuiWindow::new("t", 300, 320);
        win.add_control(Control::combobox("cb", "", 20, 20, 200, 30));
        win.list_action(
            "cb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        win.toggle_dropdown(0);
        let client_h = win.client_size().1;
        let geom = win.controls[0]
            .dropdown_scroll_geom(client_h)
            .expect("20 items in 8 rows need a scrollbar");
        assert_eq!(geom.max_scroll, 12);
        let x = geom.x as i32 + 2;
        let up_y = (geom.y + geom.arrow_h / 2.0) as i32;
        let down_y = (geom.y + geom.h - geom.arrow_h / 2.0) as i32;

        // Los triangulitos mueven UNA fila, como en el ListBox.
        assert!(win.dropdown_click(x, up_y));
        assert_eq!(win.controls[0].dropdown_scroll, 0);
        win.controls[0].dropdown_scroll = 5;
        assert!(win.dropdown_click(x, up_y));
        assert_eq!(win.controls[0].dropdown_scroll, 4);
        assert!(win.dropdown_click(x, down_y));
        assert_eq!(win.controls[0].dropdown_scroll, 5);

        // La rueda sobre el popup lo desplaza a él, no a la lista de detrás.
        win.on_wheel(x, (geom.y + 30.0) as i32, -120);
        assert_eq!(win.controls[0].dropdown_scroll, 8);
        assert_eq!(win.controls[0].scroll, 0);

        // Y la fila elegida se cuenta desde la primera visible del popup.
        let (dx, dy, _, _) = win.controls[0].dropdown_rect(client_h);
        assert!(win.dropdown_click(dx + 40, dy + DROPDOWN_PAD + LIST_ROW_H));
        assert_eq!(win.controls[0].value, 10);
    }

    #[test]
    fn dropdown_with_scrollbar_picks_rows_beside_the_thumb() {
        // 13 items in 12 rows: the thumb covers almost the whole height.
        let mut win = GuiWindow::new("t", 300, 600);
        let mut dd = Control::dropdownlist("dd", 20, 20, 200, 30);
        dd.rows = 12;
        win.add_control(dd);
        win.list_action("dd", &ListAction::SetItems((1..=13).map(|i| format!("item {i}")).collect()));
        let client_h = win.client_size().1;
        for row in [1, 5, 10] {
            win.toggle_dropdown(0);
            let (dx, dy, _, _) = win.controls[0].dropdown_rect(client_h);
            let geom = win.controls[0].dropdown_scroll_geom(client_h).expect("needs a bar");
            let y = dy + DROPDOWN_PAD + LIST_ROW_H * row + 5;
            assert!(geom.on_thumb(y), "row {row} is beside the thumb");
            assert!(win.dropdown_click(dx + 40, y));
            assert_eq!(win.controls[0].value, row + 1);
            assert!(win.dropdown_scroll_drag.is_none());
        }
    }

    #[test]
    fn skin_props_for_cards_tabs_and_grid() {
        let skin = Skin::parse(
            ".tab { radius: 10 10 0 0; } .kpi { border-top: 4 #0E9F8E; } \
             listview { suffix-map: ▲ #15803D, ▼ #C2410C; tag-map: PRESENTACION PDF #FDE4E1 #B42318; \
             hover-background: #FFF7E0; } button.faltan { fit: content; }",
        );
        let p = |i: usize| &skin.rules[i].props;
        assert_eq!((p(0).radius, p(0).radius_bottom), (Some(10), Some(0)));
        assert_eq!((p(1).border_top_width, p(1).border_top.is_some()), (Some(4), true));
        let map = p(2).suffix_map.clone().unwrap();
        assert_eq!(suffix_of(Some(&map), "$ 4.997.500 ▼").map(|(m, s, _)| (m, s)), Some(("$ 4.997.500", "▼")));
        assert_eq!(suffix_of(Some(&map), "▲"), None);
        assert_eq!(p(2).tag_map.as_ref().unwrap()[0].0, "PRESENTACION PDF");
        assert!(p(2).hover_bg.is_some());
        assert_eq!(p(3).fit_content, Some(true));
        let e = ColumnExtra::from_options("84 Right Sep Dot Round6 HB#EDEFF6 HC#4A5270").unwrap();
        assert!(e.sep && e.dot && e.radius == Some(6) && e.head_bg.is_some() && e.head_fg.is_some());
        assert_eq!(ColumnExtra::from_options("80 Right Chip"), None);
    }

    /// Growing the window sends the footer controls to the new bottom; the next
    /// layout of the sidebar used to take them back.
    #[test]
    fn sidebar_footer_controls_stay_where_the_layout_puts_them() {
        let mut win = GuiWindow::new("t", 300, 400);
        win.add_control(Control::new(ControlKind::Sidebar, "nav", "", 0, 0, 200, 400));
        let mut foot = Control::new(ControlKind::Toggle, "dark", "", 16, 360, 160, 28);
        foot.clip_parent = Some("nav".into());
        foot.clip_part = Some("footer".into());
        foot.clip_base_y = 360;
        win.add_control(foot);
        win.update_control("dark", ControlUpdate { y: Some(760), ..Default::default() });
        win.relayout_sidebars();
        assert_eq!(win.controls[1].y, 760);
    }

    #[test]
    fn sidebar_vertical_tabs_skin_and_row_rect() {
        let skin = Skin::parse(
            "sidebar { selection-style: tab; tab-radius: 14; icon-tint: true; \
             tooltip-background: #0D0F10; hover-color: #FFFFFF; }",
        );
        let p = &skin.rules[0].props;
        assert_eq!((p.tab_selection, p.tab_radius, p.icon_tint), (Some(true), Some(14), Some(true)));
        assert!(p.tooltip_bg.is_some() && p.hover_fg.is_some());
        let mut ctl = Control::new(ControlKind::Sidebar, "nav", "", 0, 100, 74, 500);
        for h in [52, 52] {
            ctl.sidebar_items.push(SidebarItem { text: "x".into(), height: h, ..Default::default() });
        }
        let (top, h) = ctl.sidebar_row_rect(1).unwrap();
        assert_eq!((top, h), (100 + 8 + 52, 52));
        assert_eq!(ctl.sidebar_row_at(top + 1), Some(1));
    }

    #[test]
    fn compound_class_selector_needs_every_class() {
        let skin = Skin::parse(
            "button.tab { color: #111111; } button.tab.activa { color: #222222; }",
        );
        let mut ctl = Control::new(ControlKind::Button, "t", "", 0, 0, 10, 10);
        ctl.class = Some("tab".into());
        let only_tab = skin.rules.iter().filter(|r| r.matches(&ctl)).count();
        ctl.class = Some("tab activa".into());
        let both = skin.rules.iter().filter(|r| r.matches(&ctl)).count();
        assert_eq!((only_tab, both), (1, 2));
        assert!(skin.rules[1].specificity() > skin.rules[0].specificity());
    }

    #[test]
    fn dropdown_highlights_the_hovered_row_and_picks_on_release() {
        let mut win = GuiWindow::new("t", 300, 400);
        win.add_control(Control::dropdownlist("dd", 20, 20, 200, 30));
        win.add_control(Control::button("under", "B", 20, 80, 200, 30));
        win.list_action("dd", &ListAction::SetItems((1..=5).map(|i| format!("item {i}")).collect()));
        // Press on the combo: the list opens and waits for the release.
        win.on_lbutton_down(30, 30);
        assert!(win.controls[0].dropdown_open && win.dropdown_drag_pick);
        let client_h = win.client_size().1;
        let (dx, dy, _, _) = win.controls[0].dropdown_rect(client_h);
        let row3 = (dx + 40, dy + DROPDOWN_PAD + LIST_ROW_H * 2 + 5);
        win.on_mouse_move(row3.0, row3.1, true);
        assert_eq!(win.controls[0].dropdown_hover, Some(2));
        // The button painted behind the list gets no hover.
        assert!(!win.controls[1].hovered);
        // Releasing over the row chooses it, as in a Windows combo.
        win.on_lbutton_up(row3.0, row3.1);
        assert_eq!(win.controls[0].value, 3);
        assert!(!win.controls[0].dropdown_open);
        // A plain click (release on the combo) leaves the list open.
        win.on_lbutton_down(30, 30);
        win.on_lbutton_up(30, 30);
        assert!(win.controls[0].dropdown_open);
        win.on_mouse_move(dx + 40, dy + DROPDOWN_PAD + 5, false);
        assert_eq!(win.controls[0].dropdown_hover, Some(0));
        win.on_mouse_move(dx + 40, 390, false);
        assert_eq!(win.controls[0].dropdown_hover, None);
    }

    #[test]
    fn treeviews_scroll_with_the_wheel_and_reveal_programmatic_selection() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::treeview("tree", 10, 10, 200, 80));
        let root = win
            .tree_action(
                "tree",
                &TreeAction::Add {
                    parent: 0,
                    text: "root".into(),
                    options: String::new(),
                },
            )
            .as_number();
        let mut last_child = 0;
        for index in 0..20 {
            last_child = win
                .tree_action(
                    "tree",
                    &TreeAction::Add {
                        parent: root,
                        text: format!("item {index}"),
                        options: String::new(),
                    },
                )
                .as_number();
        }

        win.on_wheel(20, 20, -120);
        assert_eq!(win.controls[0].scroll, 3);
        win.tree_action("tree", &TreeAction::Expand(root, false));
        win.tree_action("tree", &TreeAction::SetSelected(last_child));

        assert!(
            win.controls[0]
                .nodes
                .iter()
                .find(|node| node.id == root)
                .unwrap()
                .expanded
        );
        assert_eq!(win.controls[0].scroll, 18);
    }

    /// La franja de arrastre de una ventana `-Caption` nunca se lleva el clic
    /// de un control, ni siquiera de uno **deshabilitado** (que es justo el
    /// caso que `hit` no cubre, porque exige `enabled`).
    #[test]
    fn the_drag_strip_never_steals_a_click_from_a_control() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.caption = false;
        win.add_control(Control::button("ok", "OK", 20, 8, 60, 28));
        let mut off = Control::button("off", "Off", 100, 8, 60, 28);
        off.enabled = false;
        win.add_control(off);

        // Hueco a la derecha: ahí sí manda la franja (el llamador devuelve
        // HTCAPTION cuando `hit_blocking` no encuentra nada).
        assert_eq!(win.hit_blocking(250, 10), None);

        // Un botón habilitado bloquea la franja.
        assert_eq!(
            win.hit_blocking(30, 10).map(|i| win.controls[i].id.clone()),
            Some("ok".to_string())
        );

        // Uno deshabilitado también: `hit` lo ignora, `hit_blocking` no.
        assert_eq!(win.hit(110, 10), None);
        assert_eq!(
            win.hit_blocking(110, 10)
                .map(|i| win.controls[i].id.clone()),
            Some("off".to_string())
        );

        // Y por debajo de la franja la ventana nunca responde HTCAPTION.
        assert_eq!(win.drag_strip, DRAG_STRIP_DEFAULT);
    }

    /// La geometría de la barra es la misma para pintar y para el ratón, y el
    /// arrastre del thumb llega exactamente al último desplazamiento.
    #[test]
    fn scrollbar_geometry_matches_what_the_mouse_uses() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        // Sin filas de sobra no hay barra.
        assert!(win.controls[0].scroll_geom(12, 0).is_none());

        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        let geom = win.controls[0].scroll_geom(12, 0).expect("barra visible");
        assert_eq!(geom.max_scroll, 18);

        // Vive dentro del control, pegada al borde derecho.
        assert!(geom.x >= 10.0 && geom.x + geom.w <= 210.0);

        // Los triangulitos se llevan su alto arriba y abajo, y el canal queda
        // entre ellos.
        assert_eq!(geom.arrow_h, SCROLL_ARROW_H as f32);
        assert!((geom.track_y() - (geom.y + geom.arrow_h)).abs() < 0.01);
        assert!((geom.track_h() - (geom.h - geom.arrow_h * 2.0)).abs() < 0.01);

        // Arriba del todo el thumb está en el origen del canal (no en el de la
        // barra: el primer hueco es el triangulito).
        assert!((geom.thumb_y - geom.track_y()).abs() < 0.01);

        // Arrastrarlo al fondo da el último desplazamiento, no uno menos.
        let bottom = geom.track_y() + geom.track_h() - geom.thumb_h;
        assert_eq!(geom.scroll_for_thumb(bottom), geom.max_scroll);
        // Y a mitad de recorrido, la mitad.
        let mid = geom.track_y() + (geom.track_h() - geom.thumb_h) / 2.0;
        assert_eq!(geom.scroll_for_thumb(mid), 9);
    }

    /// El thumb nunca se sale del canal ni se mete debajo de los triangulitos.
    #[test]
    fn the_arrows_never_swallow_the_thumb() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        for scroll in [0usize, 5, 18] {
            win.controls[0].scroll = scroll;
            let geom = win.controls[0].scroll_geom(12, 0).unwrap();
            assert!(geom.thumb_y >= geom.track_y() - 0.01, "scroll {scroll}");
            assert!(
                geom.thumb_y + geom.thumb_h <= geom.y + geom.h - geom.arrow_h + 0.01,
                "scroll {scroll}"
            );
        }
    }

    /// Doble clic en un Edit (el 2.º clic llega como DBLCLK) selecciona todo,
    /// tenga o no el foco antes y con o sin `SelectedOnEntry`.
    #[test]
    fn double_click_on_edit_selects_all_text() {
        for entry in [false, true] {
            let mut win = GuiWindow::new("t", 300, 200);
            win.add_control(Control::edit("e", "hola mundo", 10, 10, 200, 30).with_selected_on_entry(entry));
            win.on_lbutton_down(40, 25);
            win.on_lbutton_up(40, 25);
            win.on_lbutton_dblclk(40, 25);
            win.on_lbutton_up(40, 25);
            let c = &win.controls[0];
            assert_eq!((c.sel_anchor.min(c.cursor), c.sel_anchor.max(c.cursor)), (0, 10), "entry={entry}");
        }
    }

    #[test]
    fn right_click_selects_the_row_and_reports_it() {
        let mut win = GuiWindow::new("t", 300, 200);
        let (tx, rx) = mpsc::channel();
        win.event_tx = Some(tx);
        win.add_control(Control::listbox("lb", 10, 10, 200, 180));
        win.list_action("lb", &ListAction::SetItems(vec!["a".into(), "b".into()]));
        let pad = win.resolve(&win.controls[0]).padding;
        win.set_focus(Some("lb"));
        rx.try_iter().count();
        let mut click = |y| {
            win.on_rbutton_up(30, y);
            let events: Vec<_> = rx.try_iter().map(|e| (e.event, e.min_max)).collect();
            (win.controls[0].value, events)
        };
        let second = 10 + pad + LIST_ROW_H + 3;
        assert_eq!(click(second), (2, vec![("change", 0), ("itemselect", 0), ("contextmenu", 2)]));
        assert_eq!(click(second), (2, vec![("contextmenu", 2)]));
        assert_eq!(click(10 + pad + LIST_ROW_H * 3), (2, vec![("contextmenu", 0)]));
    }

    /// Doble clic en la flecha: dos pasos y ningún `DoubleClick` de fila.
    #[test]
    fn double_clicking_a_scroll_arrow_scrolls_instead_of_firing_doubleclick() {
        let mut win = GuiWindow::new("t", 300, 200);
        let (tx, rx) = mpsc::channel();
        win.event_tx = Some(tx);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        let geom = win.controls[0].scroll_geom(12, 0).unwrap();
        let x = geom.x as i32 + 3;
        let down_y = (geom.y + geom.h - geom.arrow_h / 2.0) as i32;
        win.on_lbutton_down(x, down_y);
        win.on_lbutton_up(x, down_y);
        win.on_lbutton_dblclk(x, down_y);
        win.on_lbutton_up(x, down_y);
        assert_eq!(win.controls[0].scroll, 2);
        assert!(rx.try_iter().all(|e| e.event != "doubleclick"));
        // Sobre una fila sigue siendo doble clic.
        win.on_lbutton_dblclk(20, 20);
        assert!(rx.try_iter().any(|e| e.event == "doubleclick"));
    }

    /// Mantener apretada una flecha o el canal repite el paso hasta soltar; el
    /// canal se detiene cuando el thumb llega al puntero.
    #[test]
    fn holding_an_arrow_or_the_track_keeps_scrolling_until_release() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=40).map(|i| format!("item {i}")).collect()),
        );
        let geom = win.controls[0].scroll_geom(12, 0).unwrap();
        let x = geom.x as i32 + 3;
        let down_y = (geom.y + geom.h - geom.arrow_h / 2.0) as i32;

        win.on_lbutton_down(x, down_y);
        assert_eq!(win.controls[0].scroll, 1);
        for _ in 0..3 {
            assert!(win.scroll_repeat_step());
        }
        assert_eq!(win.controls[0].scroll, 4, "sigue bajando de a una fila");
        win.on_lbutton_up(x, down_y);
        assert!(win.scroll_repeat.is_none());
        assert!(!win.scroll_repeat_step(), "soltar termina la repetición");
        assert_eq!(win.controls[0].scroll, 4);

        // Canal, justo encima de la flecha de abajo: páginas hasta que el
        // thumb llega al puntero, y ahí se queda.
        win.controls[0].scroll = 0;
        let track_y = (geom.y + geom.h - geom.arrow_h - 2.0) as i32;
        win.on_lbutton_down(x, track_y);
        let first_page = win.controls[0].scroll;
        for _ in 0..50 {
            win.scroll_repeat_step();
        }
        let stopped = win.controls[0].scroll;
        assert!(stopped > first_page, "siguió pasando páginas");
        let pad = win.resolve(&win.controls[0]).padding;
        let now = win.controls[0].scroll_geom(pad, 0).unwrap();
        assert_ne!(
            ScrollPart::at(&now, x, track_y),
            Some(ScrollPart::PageDown),
            "se detiene cuando el thumb alcanza o pasa el puntero"
        );
        win.scroll_repeat_step();
        assert_eq!(win.controls[0].scroll, stopped);
        win.on_lbutton_up(x, track_y);
    }

    /// Los triangulitos suben y bajan **de uno en uno**, no por páginas.
    #[test]
    fn clicking_the_arrows_steps_one_row_at_a_time() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        let geom = win.controls[0].scroll_geom(12, 0).unwrap();
        let x = geom.x as i32 + 3;
        let up_y = (geom.y + geom.arrow_h / 2.0) as i32;
        let down_y = (geom.y + geom.h - geom.arrow_h / 2.0) as i32;
        assert!(geom.on_arrow_up(x, up_y));
        assert!(geom.on_arrow_down(x, down_y));

        // Arriba del todo, el de arriba no hace nada (no da la vuelta).
        win.on_lbutton_down(x, up_y);
        assert_eq!(win.controls[0].scroll, 0);

        win.on_lbutton_down(x, down_y);
        assert_eq!(win.controls[0].scroll, 1, "una fila, no una página");
        win.on_lbutton_down(x, down_y);
        assert_eq!(win.controls[0].scroll, 2);

        win.on_lbutton_down(x, up_y);
        assert_eq!(win.controls[0].scroll, 1);

        // Y no arranca un arrastre ni selecciona la fila de debajo.
        assert!(win.scroll_drag.is_none());
        assert_eq!(win.controls[0].value, 0);

        // En el tope, el de abajo se queda ahí.
        win.controls[0].scroll = geom.max_scroll;
        win.on_lbutton_down(x, down_y);
        assert_eq!(win.controls[0].scroll, geom.max_scroll);
    }

    /// En una barra demasiado corta los triangulitos se encogen o desaparecen
    /// antes que romper el thumb.
    #[test]
    fn a_short_bar_shrinks_the_arrows_instead_of_breaking() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 40));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        if let Some(geom) = win.controls[0].scroll_geom(12, 0) {
            assert!(geom.arrow_h < SCROLL_ARROW_H as f32);
            assert!(geom.thumb_h >= 16.0 - 0.01);
            // Sin triangulitos, el canal ocupa todo el alto de la barra.
            assert!((geom.track_h() - (geom.h - geom.arrow_h * 2.0)).abs() < 0.01);
        }
    }

    /// Los cuatro colores de la barra salen del `.arkskin`.
    #[test]
    fn scrollbar_colours_come_from_the_skin() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.load_skin(
            "listbox { scrollbar-track: #101010; scrollbar-thumb: #202020; \
             scrollbar-arrow: #303030; scrollbar-arrow-bg: #404040; }",
        );
        let st = win.resolve(&win.controls[0]);
        assert_eq!(st.scroll_track, parse_color("#101010"));
        assert_eq!(st.scroll_thumb, parse_color("#202020"));
        assert_eq!(st.scroll_arrow, parse_color("#303030"));
        assert_eq!(st.scroll_arrow_bg, parse_color("#404040"));

        // Sin claves en el skin, los cuatro quedan sin definir y el pintor cae
        // al color de texto de siempre.
        let mut win2 = GuiWindow::new("t", 300, 200);
        win2.add_control(Control::listbox("lb", 10, 10, 200, 80));
        let st2 = win2.resolve(&win2.controls[0]);
        assert!(st2.scroll_track.is_none());
        assert!(st2.scroll_thumb.is_none());
        assert!(st2.scroll_arrow.is_none());
        assert!(st2.scroll_arrow_bg.is_none());
    }

    #[test]
    fn light_theme_buttons_keep_dark_text_and_groupboxes_accept_skin_fills() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.theme = Theme::light();
        let mut button = Control::button("ok", "OK", 10, 10, 90, 30);
        button.class = Some("accion".into());
        win.add_control(button);
        let mut group = Control::groupbox("pane", "Pane", 10, 50, 200, 120);
        group.class = Some("content".into());
        win.add_control(group);
        win.load_skin(
            ".content { background: linear-gradient(#ffffff, #eeeeff); \
             border-color: #123456; border-width: 3; radius: 14; }",
        );

        let button_style = win.resolve(&win.controls[0]);
        assert!(is_dark(button_style.fg));

        let group_style = win.resolve(&win.controls[1]);
        assert_eq!(group_style.bg_start, parse_color("#ffffff"));
        assert_eq!(group_style.bg_end, parse_color("#eeeeff"));
        assert_eq!(group_style.border, parse_color("#123456"));
        assert_eq!(group_style.border_width, 3);
        assert_eq!(group_style.radius, 14);
    }

    #[test]
    fn untitled_groupboxes_do_not_reserve_a_caption_band() {
        assert_eq!(groupbox_caption_band("", 14), 0.0);
        assert_eq!(groupbox_caption_band("   ", 14), 0.0);
        assert_eq!(groupbox_caption_band("Content", 14), 20.0);
    }

    /// La última columna no se pinta debajo de la barra: la reserva la
    /// empuja fuera (regresión del ejemplo 09, donde las celdas coloreadas
    /// del ListView quedaban bajo el canal).
    #[test]
    fn the_columns_stop_before_the_scrollbar() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control(Control::listview("lv", "A|B|C", 10, 10, 300, 120));
        for i in 1..=30 {
            add_lv_row(
                &mut win,
                "",
                &[&format!("a{i}"), &format!("b{i}"), &format!("c{i}")],
            );
        }
        let pad = 12;
        let c = &win.controls[0];
        let geom = c
            .scroll_geom(pad, LV_HEADER_H)
            .expect("con 30 filas hay barra");
        let bar = c.bar_reserve(pad, LV_HEADER_H);
        assert_eq!(bar, c.scroll_w + SCROLL_INSET);

        // Las columnas se reparten el ancho MENOS la reserva, y su borde
        // derecho (en coordenadas de ventana) queda a la izquierda de la
        // barra.
        let inner_w = (c.w - pad * 2 - bar) as f32;
        let bounds = c.column_bounds(inner_w);
        let last_end = bounds
            .iter()
            .map(|(dx, dw)| dx + dw)
            .fold(0.0_f32, f32::max);
        let content_right = (c.x + pad) as f32 + last_end;
        assert!(
            content_right <= geom.x + 0.01,
            "las columnas acaban en {content_right} y la barra empieza en {}",
            geom.x
        );
    }

    /// Columnas más anchas que el control (sin `Stretch`): aparece la barra
    /// horizontal, resta una fila, el canal pagina, el thumb se arrastra, la
    /// rueda con Shift corre y las columnas que ven los clics se corren igual.
    #[test]
    fn wide_listview_scrolls_horizontally() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control(Control::listview("lv", "A|B|C", 10, 10, 300, 160));
        win.controls[0].col_widths = vec![200, 200, 200];
        for i in 1..=3 {
            add_lv_row(&mut win, "", &[&format!("a{i}"), "b", "c"]);
        }
        let pad = win.resolve(&win.controls[0]).padding;
        let head = win.controls[0].head_h();
        let rows_with_bar = win.controls[0].visible_rows();
        let geom = win.controls[0].hscroll_geom(pad, head).expect("600 px no entran en 300");
        assert_eq!(geom.max, 600 - geom.w as i32);
        assert!(geom.thumb_w < geom.w);

        // Canal a la derecha del thumb: una página.
        win.on_lbutton_down((geom.x + geom.w - 3.0) as i32, geom.y as i32 + 2);
        assert_eq!(win.controls[0].hscroll, (geom.w as i32).min(geom.max));
        let bounds = win.controls[0].visible_column_bounds(pad, head);
        assert_eq!(bounds[0].0, -(win.controls[0].hscroll as f32));

        // Arrastre del thumb hasta el final.
        let g2 = win.controls[0].hscroll_geom(pad, head).unwrap();
        win.on_lbutton_down(g2.thumb_x as i32 + 2, g2.y as i32 + 2);
        assert!(win.hscroll_drag.is_some());
        win.hscroll_drag = Some(("lv".into(), 2.0));
        win.controls[0].hscroll = g2.scroll_for_thumb(g2.x + g2.w);
        assert_eq!(win.controls[0].hscroll, g2.max);
        win.on_lbutton_up(0, 0);
        assert!(win.hscroll_drag.is_none());

        // Rueda horizontal hacia la izquierda: 60 px.
        win.on_hwheel_at(0, -120);
        assert_eq!(win.controls[0].hscroll, g2.max - 60);

        // Con Stretch las columnas entran: sin barra y con una fila más.
        win.controls[0].stretch_cols = true;
        assert!(win.controls[0].hscroll_geom(pad, head).is_none());
        assert_eq!(win.controls[0].hbar_h(), 0);
        assert!(win.controls[0].visible_rows() >= rows_with_bar);
        assert_eq!(win.controls[0].visible_column_bounds(pad, head)[0].0, 0.0);
    }

    /// Sin desbordamiento (o con `ScrollW=0`) no hay reserva: el contenido
    /// sigue ocupando todo el ancho, como siempre.
    #[test]
    fn no_scrollbar_means_no_reserve() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control(Control::listview("lv", "A|B", 10, 10, 300, 120));
        add_lv_row(&mut win, "", &["a", "b"]);
        assert_eq!(
            win.controls[0].bar_reserve(12, LV_HEADER_H),
            0,
            "una fila no desborda"
        );

        let mut win2 = GuiWindow::new("t", 400, 300);
        let mut lv = Control::listview("lv", "A|B", 10, 10, 300, 120);
        lv.scroll_w = 0;
        win2.add_control(lv);
        for i in 1..=30 {
            add_lv_row(&mut win2, "", &[&format!("a{i}"), &format!("b{i}")]);
        }
        assert_eq!(
            win2.controls[0].bar_reserve(12, LV_HEADER_H),
            0,
            "ScrollW=0 la oculta: sin reserva"
        );
    }

    /// `ScrollW=0` la oculta del todo (ni se pinta ni come clics).
    #[test]
    fn scroll_width_zero_hides_the_bar() {
        let mut win = GuiWindow::new("t", 300, 200);
        let mut lb = Control::listbox("lb", 10, 10, 200, 80);
        lb.scroll_w = 0;
        win.add_control(lb);
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        assert!(win.controls[0].scroll_geom(12, 0).is_none());
    }

    /// Agarrar el thumb y arrastrarlo desplaza la lista y **no** selecciona
    /// la fila que hubiera debajo.
    #[test]
    fn dragging_the_thumb_scrolls_the_list() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        let geom = win.controls[0].scroll_geom(12, 0).unwrap();
        let x = geom.x as i32 + 3;
        let y = geom.thumb_y as i32 + 3;

        win.on_lbutton_down(x, y);
        assert!(win.scroll_drag.is_some(), "el arrastre debía empezar");

        let bottom = (geom.y + geom.h) as i32;
        win.on_mouse_move(x, bottom, true);
        assert_eq!(win.controls[0].scroll, geom.max_scroll);

        win.on_lbutton_up(x, bottom);
        assert!(win.scroll_drag.is_none());
        // Ni selección ni evento `Click`: agarrar la barra no es pulsar la fila.
        assert_eq!(win.controls[0].value, 0);
    }

    /// Un clic en el canal vacío (fuera del thumb) avanza una página.
    #[test]
    fn clicking_the_scrollbar_track_pages_the_list() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        let geom = win.controls[0].scroll_geom(12, 0).unwrap();
        let x = geom.x as i32 + 3;
        // Dentro del canal y por debajo del thumb: ni triangulito ni thumb.
        let y = (geom.track_y() + geom.track_h() - 4.0) as i32;
        assert!(!geom.on_arrow_down(x, y), "no debe caer en el triangulito");
        win.on_lbutton_down(x, y);
        // visible_rows() == 2 → una página son 2 filas.
        assert_eq!(win.controls[0].scroll, 2);
        assert!(win.scroll_drag.is_none());
    }

    /// `EnsureVisible(n)` desplaza sin tocar la selección.
    #[test]
    fn ensure_visible_scrolls_without_selecting() {
        let mut win = GuiWindow::new("t", 300, 200);
        win.add_control(Control::listbox("lb", 10, 10, 200, 80));
        win.list_action(
            "lb",
            &ListAction::SetItems((1..=20).map(|i| format!("item {i}")).collect()),
        );
        win.list_action("lb", &ListAction::EnsureVisible(18));
        // Fila 18 (1-based) = índice 17; con 2 visibles el tope es 17+1-2.
        assert_eq!(win.controls[0].scroll, 16);
        assert_eq!(win.controls[0].value, 0, "no debía seleccionar nada");
    }

    fn add_lv_row(win: &mut GuiWindow, options: &str, cells: &[&str]) {
        win.list_action(
            "lv",
            &ListAction::AddRow {
                options: options.to_string(),
                cells: cells.iter().map(|s| s.to_string()).collect(),
            },
        );
    }

    /// AHK v2: `Tab.Value` es la pestana activa **1-based** y se puede asignar.
    /// Antes devolvia el indice interno (0-based) y la asignacion se ignoraba,
    /// asi que `if (tabs.Value = 2)` no seleccionaba nunca la segunda pestana.
    #[test]
    fn dropdownlist_and_combobox_keep_value_and_text_in_sync() {
        let mut win = GuiWindow::new("t", 420, 300);
        let mut dd = Control::dropdownlist("dd", 10, 10, 200, 34);
        dd.items = vec!["uno".into(), "dos".into(), "tres".into()];
        win.add_control(dd);
        let mut cb = Control::combobox("cb", "", 10, 60, 200, 34);
        cb.items = vec!["rojo".into(), "verde".into()];
        win.add_control(cb);

        // Sin seleccion: `Value` 0 y `Text` vacio.
        assert_eq!(win.value_of("dd"), 0);
        assert_eq!(win.text_of("dd"), "");

        win.set_value("dd", 2);
        assert_eq!(win.value_of("dd"), 2);
        assert_eq!(win.text_of("dd"), "dos");

        // Fuera de rango: se recorta al numero de opciones.
        win.set_value("dd", 99);
        assert_eq!(win.value_of("dd"), 3);
        assert_eq!(win.text_of("dd"), "tres");

        // `DropDownList.Text := "x"` **selecciona** la opcion, no la inventa.
        win.set_text("dd", "UNO");
        assert_eq!(win.value_of("dd"), 1);
        win.set_text("dd", "no existe");
        assert_eq!(win.value_of("dd"), 0);

        // `ComboBox.Text` es texto libre: el valor no cambia.
        win.set_value("cb", 1);
        assert_eq!(win.text_of("cb"), "rojo");
        win.set_text("cb", "escrito a mano");
        assert_eq!(win.text_of("cb"), "escrito a mano");
        assert_eq!(win.value_of("cb"), 1);
    }

    #[test]
    fn combo_list_actions_keep_the_displayed_text() {
        let mut win = GuiWindow::new("t", 420, 300);
        let mut dd = Control::dropdownlist("dd", 10, 10, 200, 34);
        dd.items = vec!["uno".into(), "dos".into()];
        win.add_control(dd);

        win.list_action("dd", &ListAction::AddItems(vec!["tres".into()]));
        assert_eq!(win.list_action("dd", &ListAction::ItemCount).as_number(), 3);
        win.list_action("dd", &ListAction::ChooseIndex(3));
        assert_eq!(win.text_of("dd"), "tres");

        // Borrar la opcion elegida deja el control vacio.
        win.list_action("dd", &ListAction::DeleteItem(Some(3)));
        assert_eq!(win.value_of("dd"), 0);
        assert_eq!(win.text_of("dd"), "");

        // Elegir por prefijo, como en un `ListBox`.
        win.list_action("dd", &ListAction::ChooseText("do".into()));
        assert_eq!(win.value_of("dd"), 2);
        assert_eq!(win.text_of("dd"), "dos");
    }

    #[test]
    fn combo_dropdown_opens_below_and_flips_near_the_bottom() {
        let mut win = GuiWindow::new("t", 420, 300);
        let mut dd = Control::dropdownlist("dd", 10, 20, 200, 34);
        dd.items = vec!["a".into(), "b".into(), "c".into()];
        win.add_control(dd);

        // Abajo, con sitio de sobra: empieza donde acaba el control.
        let (x, y, w, h) = win.controls[0].dropdown_rect(600);
        assert_eq!((x, y, w), (10, 54, 200));
        assert_eq!(h, 3 * LIST_ROW_H + 8);

        // Pegado al borde inferior: se abre hacia arriba y acaba donde empieza
        // el control (y=120 aqui).
        win.controls[0].y = 120;
        let (_, y2, _, h2) = win.controls[0].dropdown_rect(160);
        assert_eq!(y2 + h2, 120, "deberia terminar en el borde del control");

        // `rN` manda en el numero de filas visibles.
        win.controls[0].rows = 2;
        assert_eq!(win.controls[0].dropdown_rows(), 2);
        win.controls[0].rows = 0;
        assert_eq!(win.controls[0].dropdown_rows(), 3, "sin rN, hasta el total");
    }

    #[test]
    fn clicking_another_tab_emits_change_like_ahk() {
        let mut win = GuiWindow::new("t", 400, 300);
        let mut tab = Control::tab("tabs", 0, 0, 300, 40);
        tab.tabs = vec!["Uno".into(), "Dos".into()];
        let second = tab.tab_widths()[0] + 5;
        win.add_control(tab);
        let (tx, rx) = mpsc::channel();
        win.event_tx = Some(tx);
        let mut click = |x| {
            win.on_lbutton_down(x, 10);
            win.on_lbutton_up(x, 10);
            rx.try_iter().map(|e| e.event).filter(|e| *e == "change").count()
        };
        assert_eq!(click(second), 1);
        assert_eq!(click(second), 0, "la misma pestana no cambia nada");
    }

    #[test]
    fn tab_value_is_one_based_and_settable() {
        let mut win = GuiWindow::new("t", 400, 300);
        let mut tab = Control::tab("tabs", 10, 10, 300, 40);
        tab.tabs = vec!["Uno".into(), "Dos".into(), "Tres".into()];
        win.add_control(tab);

        // Por defecto, la primera pestana.
        assert_eq!(win.value_of("tabs"), 1);

        win.set_value("tabs", 2);
        assert_eq!(win.value_of("tabs"), 2);
        assert_eq!(win.text_of("tabs"), "Dos");

        win.set_value("tabs", 3);
        assert_eq!(win.value_of("tabs"), 3);

        // Fuera de rango: se recorta a la ultima pestana.
        win.set_value("tabs", 99);
        assert_eq!(win.value_of("tabs"), 3);
        // 0 o negativo: se recorta a la primera.
        win.set_value("tabs", 0);
        assert_eq!(win.value_of("tabs"), 1);
    }

    #[test]
    fn radio_buttons_are_exclusive_by_code() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control(Control::radio("r1", "Uno", 10, 10, 100, 24));
        win.add_control(Control::radio("r2", "Dos", 10, 40, 100, 24));
        win.add_control(Control::radio("r3", "Tres", 10, 70, 100, 24));

        // Todos empiezan sin marcar.
        assert_eq!(win.value_of("r1"), 0);
        assert_eq!(win.value_of("r2"), 0);

        // `Radio.Value := 1` marca ese y desmarca el grupo entero.
        win.set_value("r2", 1);
        assert_eq!(win.value_of("r1"), 0);
        assert_eq!(win.value_of("r2"), 1);
        assert_eq!(win.value_of("r3"), 0);

        win.set_value("r3", 1);
        assert_eq!(win.value_of("r2"), 0);
        assert_eq!(win.value_of("r3"), 1);

        // `Check()` del objeto (`SetChecked`) se comporta igual.
        win.set_checked("r1", true);
        assert_eq!(win.value_of("r1"), 1);
        assert_eq!(win.value_of("r3"), 0);

        // Desmarcar a mano no toca a los demas.
        win.set_checked("r1", false);
        assert_eq!(win.value_of("r1"), 0);
        assert_eq!(win.value_of("r3"), 0);
    }

    #[test]
    fn radio_groups_break_on_a_control_of_another_kind() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control(Control::radio("a1", "A uno", 10, 10, 100, 24));
        win.add_control(Control::radio("a2", "A dos", 10, 40, 100, 24));
        // Un control de otro tipo cierra la tirada: `b1` abre grupo nuevo.
        win.add_control(Control::label("sep", "Otro grupo", 10, 70, 100, 20));
        win.add_control(Control::radio("b1", "B uno", 10, 100, 100, 24));
        win.add_control(Control::radio("b2", "B dos", 10, 130, 100, 24));

        win.set_value("a2", 1);
        win.set_value("b2", 1);
        // Los dos grupos son independientes.
        assert_eq!(win.value_of("a2"), 1);
        assert_eq!(win.value_of("b2"), 1);

        win.set_value("a1", 1);
        assert_eq!(win.value_of("a2"), 0);
        assert_eq!(win.value_of("b2"), 1, "el otro grupo no se toca");
    }

    #[test]
    fn radio_group_option_overrides_contiguity() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control(Control::radio("x1", "X uno", 10, 10, 100, 24));
        win.add_control(Control::label("sep", "---", 10, 40, 100, 20));
        win.add_control(Control::radio("x2", "X dos", 10, 70, 100, 24).with_group("fila"));
        win.add_control(Control::label("sep2", "---", 10, 100, 100, 20));
        win.add_control(Control::radio("x3", "X tres", 10, 130, 100, 24).with_group("Fila"));

        // `Group=` los agrupa aunque no sean adyacentes (y sin distinguir
        // mayusculas).
        win.set_value("x2", 1);
        win.set_value("x3", 1);
        assert_eq!(win.value_of("x2"), 0);
        assert_eq!(win.value_of("x3"), 1);
        assert_eq!(win.value_of("x1"), 0, "x1 vive en su propio grupo");
    }

    /// P-35: los tokens simbólicos se resuelven contra el tema, así que el
    /// mismo `ok` es legible en oscuro y en claro. Los fijos no cambian.
    #[test]
    fn symbolic_colors_follow_the_theme() {
        let dark = Theme::dark();
        let light = Theme::light();
        let ok = Ink::Slot(Slot::Ok);
        assert_ne!(ok.resolve(&dark), ok.resolve(&light));
        assert_eq!(Ink::Fixed(0x112233).resolve(&dark), 0x112233);
        assert_eq!(Slot::Accent.resolve(&dark), dark.accent);
        assert_eq!(Slot::Fg.resolve(&light), light.fg);
        assert!(is_dark(dark.bg), "el tema oscuro tiene fondo oscuro");
        assert!(!is_dark(light.bg), "el tema claro tiene fondo claro");
        // `okbg` es fondo: oscuro sobre oscuro, claro sobre claro.
        assert!(is_dark(Slot::OkBg.resolve(&dark)));
        assert!(!is_dark(Slot::OkBg.resolve(&light)));
        // …y el texto de ese fondo, al revés.
        assert!(!is_dark(Slot::Ok.resolve(&dark)));
        assert!(is_dark(Slot::Ok.resolve(&light)));
    }

    #[test]
    fn cell_colors_accept_tokens_and_describe_them() {
        let c = CellColors::parse("okbg", "ok");
        assert_eq!(c.describe(), "okbg|ok");
        assert_eq!(c.back, Some(Ink::Slot(Slot::OkBg)));
        assert_eq!(CellColors::parse("#FF0000", "").describe(), "#FF0000|");
        assert!(CellColors::parse("#FF0000", "ok").has_fixed());
        assert!(!CellColors::parse("ok", "error").has_fixed());
        let kept = CellColors::parse("#FF0000", "ok").keep_symbolic();
        assert_eq!(kept.back, None, "el fijo se descarta");
        assert_eq!(
            kept.text,
            Some(Ink::Slot(Slot::Ok)),
            "el simbólico se queda"
        );
        assert!(CellColors::parse("Default", "clear").is_empty());
        assert_eq!(CellColors::parse("Red", "").describe(), "#FF0000|");
    }

    /// P-35: `LoadSkin` descarta los colores fijos (se eligieron para el tema
    /// anterior) y conserva los simbólicos, que se repintan con el tema nuevo.
    #[test]
    fn load_skin_drops_fixed_colors_and_keeps_symbolic_ones() {
        let mut win = GuiWindow::new("t", 500, 300);
        win.add_control(Control::listview("lv", "A|B", 10, 10, 400, 160));
        add_lv_row(&mut win, "", &["x", "y"]);
        add_lv_row(&mut win, "", &["x", "y"]);
        win.list_action(
            "lv",
            &ListAction::SetRowColor {
                rows: "1".into(),
                colors: CellColors::parse("#FFCCCC", ""),
            },
        );
        win.list_action(
            "lv",
            &ListAction::SetRowColor {
                rows: "2".into(),
                colors: CellColors::parse("errorbg", "error"),
            },
        );
        assert_eq!(
            win.controls[0].row_colors[0],
            Some(CellColors::parse("#FFCCCC", ""))
        );

        assert!(win.keep_symbolic_colors(), "había un fijo que quitar");

        assert_eq!(win.controls[0].row_colors[0], None, "fijo fuera");
        assert_eq!(
            win.controls[0].row_colors[1],
            Some(CellColors::parse("errorbg", "error")),
            "simbólico dentro"
        );
        assert!(!win.keep_symbolic_colors(), "la segunda vez no cambia nada");
    }

    #[test]
    fn listview_colors_parse_all_forms() {
        assert_eq!(parse_list_color("#FF0000"), Some(rgb(255, 0, 0)));
        assert_eq!(parse_list_color("FF0000"), Some(rgb(255, 0, 0)));
        assert_eq!(parse_list_color("0xFF0000"), Some(rgb(255, 0, 0)));
        assert_eq!(parse_list_color("c00FF00"), Some(rgb(0, 255, 0)));
        assert_eq!(parse_list_color("Red"), Some(rgb(255, 0, 0)));
        assert_eq!(parse_list_color("LightYellow"), Some(rgb(255, 255, 224)));
        assert_eq!(parse_list_color("rgb(1, 2, 3)"), Some(rgb(1, 2, 3)));
        assert_eq!(parse_list_color("#abc"), Some(rgb(0xAA, 0xBB, 0xCC)));
        assert_eq!(parse_list_color("Default"), None);
        assert_eq!(parse_list_color(""), None);
        assert_eq!(parse_list_color("transparent"), None);
        assert_eq!(parse_list_color("no-es-un-color"), None);
        assert_eq!(parse_index_spec("1,3,5-6", 6), vec![1, 3, 5, 6]);
        assert_eq!(parse_index_spec("0", 3), vec![1, 2, 3]);
        assert_eq!(parse_index_spec("*", 2), vec![1, 2]);
        assert!(parse_index_spec("9", 2).is_empty());
        // `Checked` is an AHK option, not a `c` colour token.
        assert_eq!(parse_row_color_options("Select Checked"), None);
        assert_eq!(
            parse_row_color_options("Back#FFCCCC TextRed"),
            Some(CellColors::parse("#FFCCCC", "Red"))
        );
    }

    #[test]
    fn listview_colors_priority_and_clear() {
        let mut win = GuiWindow::new("t", 500, 300);
        win.add_control(Control::listview("lv", "A|B", 10, 10, 400, 160));
        add_lv_row(&mut win, "", &["x", "y"]);
        add_lv_row(&mut win, "", &["x", "y"]);

        assert_eq!(
            win.list_action(
                "lv",
                &ListAction::SetColumnColor {
                    cols: "2".into(),
                    colors: CellColors::parse("#111111", "#222222"),
                }
            ),
            ListReply::Number(1)
        );
        assert_eq!(
            win.list_action(
                "lv",
                &ListAction::SetRowColor {
                    rows: "1-2".into(),
                    colors: CellColors::parse("#333333", ""),
                }
            ),
            ListReply::Number(2)
        );
        assert_eq!(
            win.list_action(
                "lv",
                &ListAction::SetCellColor {
                    rows: "1,2".into(),
                    cols: "1".into(),
                    colors: CellColors::parse("", "#444444"),
                }
            ),
            ListReply::Number(2)
        );

        // cell > row > column, resolved per channel.
        let e = win.controls[0].effective_colors(0, 0);
        assert_eq!(e.back, parse_ink("#333333"));
        assert_eq!(e.text, parse_ink("#444444"));
        let e2 = win.controls[0].effective_colors(0, 1);
        assert_eq!(e2.back, parse_ink("#333333"));
        assert_eq!(e2.text, parse_ink("#222222"));
        assert_eq!(
            win.list_action("lv", &ListAction::GetCellColor { row: 1, col: 1 }),
            ListReply::Text("#333333|#444444".into())
        );

        // An empty colour pair clears the override instead of storing nothing.
        win.list_action(
            "lv",
            &ListAction::SetRowColor {
                rows: "1".into(),
                colors: CellColors::default(),
            },
        );
        assert_eq!(win.controls[0].effective_colors(0, 0).back, None);
        win.list_action(
            "lv",
            &ListAction::ClearColors {
                target: "All".into(),
            },
        );
        assert_eq!(
            win.list_action("lv", &ListAction::GetCellColor { row: 1, col: 2 }),
            ListReply::Text("|".into())
        );
        // Colour actions are a no-op on a ListBox.
        let mut lb = GuiWindow::new("t", 300, 200);
        lb.add_control(Control::listbox("lb", 10, 10, 200, 80));
        assert_eq!(
            lb.list_action(
                "lb",
                &ListAction::SetRowColor {
                    rows: "1".into(),
                    colors: CellColors::parse("Red", "")
                }
            ),
            ListReply::Number(0)
        );
    }

    #[test]
    fn listview_colors_follow_structural_changes() {
        let mut win = GuiWindow::new("t", 500, 300);
        win.add_control(Control::listview("lv", "A|B", 10, 10, 400, 160));
        add_lv_row(&mut win, "Back#FFCCCC", &["a", "1"]);
        add_lv_row(&mut win, "", &["b", "2"]);
        assert_eq!(
            win.controls[0].row_colors[0].unwrap().back,
            parse_ink("#FFCCCC")
        );

        // Inserting a row shifts the colours with their data.
        win.list_action(
            "lv",
            &ListAction::InsertRow {
                row: 1,
                options: String::new(),
                cells: vec!["z".into(), "0".into()],
            },
        );
        assert_eq!(win.controls[0].row_colors[0], None);
        assert_eq!(
            win.controls[0].row_colors[1].unwrap().back,
            parse_ink("#FFCCCC")
        );

        win.list_action(
            "lv",
            &ListAction::SetCellColor {
                rows: "2".into(),
                cols: "2".into(),
                colors: CellColors::parse("#00FF00", ""),
            },
        );
        win.list_action(
            "lv",
            &ListAction::AddCol {
                col: 2,
                title: "Extra".into(),
                width: 0,
                align: None,
            },
        );
        assert_eq!(win.controls[0].cell_colors[1][1], None);
        assert_eq!(
            win.controls[0].cell_colors[1][2].unwrap().back,
            parse_ink("#00FF00")
        );
        win.list_action("lv", &ListAction::DeleteCol(2));
        assert_eq!(
            win.controls[0].cell_colors[1][1].unwrap().back,
            parse_ink("#00FF00")
        );
        win.list_action("lv", &ListAction::DeleteRow(Some(1)));
        assert_eq!(win.controls[0].row_colors.len(), win.controls[0].grid.len());
        assert_eq!(
            win.controls[0].cell_colors.len(),
            win.controls[0].grid.len()
        );
        assert_eq!(
            win.controls[0].col_colors.len(),
            win.controls[0].columns.len()
        );
    }

    #[test]
    fn listview_color_if_and_row_options() {
        let mut win = GuiWindow::new("t", 500, 300);
        win.add_control(Control::listview("lv", "Nombre|Edad", 10, 10, 400, 160));
        add_lv_row(&mut win, "", &["Ana", "28"]);
        add_lv_row(&mut win, "", &["Beto", "31"]);
        add_lv_row(&mut win, "", &["Ciro", "40"]);
        add_lv_row(&mut win, "Select Back#FFE0E0 Text990000", &["Dora", "50"]);
        assert_eq!(
            win.controls[0].row_colors[3].unwrap().text,
            parse_ink("990000")
        );
        assert_eq!(
            win.controls[0].value, 4,
            "Select still works with colour options"
        );

        // Rows whose age is > 30: Beto, Ciro, Dora.
        assert_eq!(
            win.list_action(
                "lv",
                &ListAction::ColorIf {
                    col: 2,
                    op: "gt".into(),
                    value: "30".into(),
                    colors: CellColors::parse("#CCFFCC", ""),
                    scope: "Row".into(),
                }
            ),
            ListReply::Number(3)
        );
        assert_eq!(
            win.controls[0].row_colors[1].unwrap().back,
            parse_ink("#CCFFCC")
        );

        // Only the matching cell, and the whole column when any row matches.
        assert_eq!(
            win.list_action(
                "lv",
                &ListAction::ColorIf {
                    col: 1,
                    op: "eq".into(),
                    value: "Ana".into(),
                    colors: CellColors::parse("#FFFF00", ""),
                    scope: "Cell".into(),
                }
            ),
            ListReply::Number(1)
        );
        assert_eq!(
            win.controls[0].cell_colors[0][0].unwrap().back,
            parse_ink("#FFFF00")
        );
        assert_eq!(
            win.list_action(
                "lv",
                &ListAction::ColorIf {
                    col: 2,
                    op: "contains".into(),
                    value: "0".into(),
                    colors: CellColors::parse("", "#0000FF"),
                    scope: "Column".into(),
                }
            ),
            ListReply::Number(2)
        );
        assert_eq!(
            win.controls[0].col_colors[1].unwrap().text,
            parse_ink("#0000FF")
        );

        // `Modify(row, "Clear", ...)` removes the row colour set by `Add`.
        win.list_action(
            "lv",
            &ListAction::ModifyRow {
                row: 4,
                options: "Clear".into(),
                cells: vec![],
            },
        );
        assert_eq!(win.controls[0].row_colors[3], None);
    }

    // ---- Paneles internos -------------------------------------------------

    /// Ventana de pruebas con un boton "fondo" que ocupa el area del panel,
    /// para comprobar que el panel lo tapa.
    fn win_con_panel(visible: bool, dismiss: bool) -> GuiWindow {
        let mut win = GuiWindow::new("t", 600, 400);
        win.add_control_in(
            None,
            Control::new(ControlKind::Button, "fondo", "Fondo", 0, 0, 600, 400),
        );
        let mut panel = Panel::new("p1", 100, 50, 200, 150);
        panel.visible = visible;
        panel.dismiss = dismiss;
        assert!(win.add_panel(panel));
        win.add_control_in(
            Some("p1"),
            Control::new(ControlKind::Edit, "dentro", "", 10, 20, 120, 30),
        );
        win
    }

    #[test]
    fn panel_children_use_panel_relative_coordinates() {
        let win = win_con_panel(true, false);
        let child = win.controls.iter().find(|c| c.id == "dentro").unwrap();
        // (10,20) dentro del panel (100,50) => absoluto (110,70).
        assert_eq!((child.x, child.y), (110, 70));
        assert_eq!(child.panel.as_deref(), Some("p1"));
        assert!(!child.panel_hidden);
        assert_eq!(win.panel_origin(Some("p1")), (100, 50));
        assert_eq!(win.panel_origin(None), (0, 0));
        // El panel registra a su hijo.
        let panel = &win.panels[0];
        assert_eq!(panel.controls, vec!["dentro".to_string()]);
        // La geometria del panel se puede consultar como la de un control.
        assert_eq!(panel.rect(), (100, 50, 200, 150));
        assert!(panel.contains(110, 70));
        assert!(!panel.contains(10, 10));
    }

    #[test]
    fn hidden_panel_children_are_not_hit_tested() {
        // Panel oculto: el clic llega al boton de debajo.
        let win = win_con_panel(false, false);
        let hit = win.hit(110, 70).map(|i| win.controls[i].id.clone());
        assert_eq!(hit.as_deref(), Some("fondo"));

        // Panel visible: tapa a lo que hay debajo y el clic entra en el panel.
        let win = win_con_panel(true, false);
        let hit = win.hit(110, 70).map(|i| win.controls[i].id.clone());
        assert_eq!(hit.as_deref(), Some("dentro"));
        // Fuera del panel se sigue alcanzando el fondo.
        let hit = win.hit(20, 20).map(|i| win.controls[i].id.clone());
        assert_eq!(hit.as_deref(), Some("fondo"));
    }

    #[test]
    fn hiding_a_panel_clears_its_children_state() {
        let mut win = win_con_panel(true, false);
        let i = win.controls.iter().position(|c| c.id == "dentro").unwrap();
        win.controls[i].hovered = true;
        win.controls[i].pressed = true;
        win.focus_id = Some("dentro".to_string());

        win.set_panel_visible("p1", false);
        let child = win.controls.iter().find(|c| c.id == "dentro").unwrap();
        assert!(child.panel_hidden);
        assert!(!child.hovered && !child.pressed);
        // El foco no puede quedarse en un control invisible.
        assert_eq!(win.focus_id, None);
        assert!(!win.panel_is_visible("p1"));
    }

    #[test]
    fn dismiss_panel_closes_on_outside_click_only() {
        // Un clic dentro no cierra ni consume.
        let mut win = win_con_panel(true, true);
        assert!(!win.dismiss_panels(110, 70));
        assert!(win.panel_is_visible("p1"));

        // Un clic fuera cierra el panel y se come el clic.
        let mut win = win_con_panel(true, true);
        assert!(win.dismiss_panels(500, 350));
        assert!(!win.panel_is_visible("p1"));

        // Sin `Dismiss` no se cierra solo.
        let mut win = win_con_panel(true, false);
        assert!(!win.dismiss_panels(500, 350));
        assert!(win.panel_is_visible("p1"));
    }

    #[test]
    fn panel_children_anchor_to_the_panel_size() {
        let mut win = GuiWindow::new("t", 600, 400);
        let mut panel = Panel::new("p1", 100, 50, 200, 150);
        // El panel se ancla a la derecha y abajo de la ventana.
        panel.geom.anchor = ANCHOR_RIGHT | ANCHOR_BOTTOM;
        win.add_panel(panel);
        let mut child = Control::new(ControlKind::Button, "dentro", "x", 10, 20, 60, 24);
        child.anchor = ANCHOR_RIGHT | ANCHOR_BOTTOM;
        win.add_control_in(Some("p1"), child);
        let child_pos = |win: &GuiWindow| {
            let c = win.controls.iter().find(|c| c.id == "dentro").unwrap();
            (c.x, c.y)
        };
        assert_eq!(child_pos(&win), (110, 70));

        // 1) El panel crece 100x50: el hijo esta anclado a la esquina inferior
        //    derecha del PANEL, asi que se desplaza con ese borde.
        win.move_panel("p1", None, None, Some(300), Some(200));
        assert_eq!(win.panels[0].rect(), (100, 50, 300, 200));
        assert_eq!(child_pos(&win), (210, 120));

        // 2) La ventana crece 100x50 y el panel se pega al borde nuevo: el hijo
        //    conserva su separacion del panel (no se mueve dos veces).
        win.apply_anchors(700, 450);
        assert_eq!(win.panels[0].rect(), (200, 100, 300, 200));
        assert_eq!(child_pos(&win), (310, 170));
    }

    #[test]
    fn moving_a_panel_drags_its_children() {
        let mut win = win_con_panel(true, false);
        win.move_panel("p1", Some(300), Some(200), Some(250), Some(180));
        let p = &win.panels[0];
        assert_eq!(p.rect(), (300, 200, 250, 180));
        let child = win.controls.iter().find(|c| c.id == "dentro").unwrap();
        // Conserva su posicion relativa (10,20).
        assert_eq!((child.x, child.y), (310, 220));
        // Y el punto antiguo ya no es del panel.
        assert!(!p.contains(110, 70));
    }

    #[test]
    fn centering_a_panel_uses_the_current_window_size() {
        let mut win = win_con_panel(true, false);
        // 600x400 client, 200x150 panel => (200, 125).
        assert_eq!(win.center_panel("p1"), (200, 125, 200, 150));
        assert_eq!(win.panels[0].rect(), (200, 125, 200, 150));
        let child = win.controls.iter().find(|c| c.id == "dentro").unwrap();
        assert_eq!((child.x, child.y), (210, 145));

        // Maximized/resized: the next Center() reads the new content area.
        win.width = 1000;
        win.height = 800;
        assert_eq!(win.center_panel("p1"), (400, 325, 200, 150));
        assert_eq!(win.panels[0].rect(), (400, 325, 200, 150));

        // A panel larger than the content stays at the origin.
        win.width = 100;
        win.height = 80;
        assert_eq!(win.center_panel("p1"), (0, 0, 200, 150));
    }

    #[test]
    fn placing_a_declarative_panel_applies_offsets_and_top_left_anchor() {
        let mut win = win_con_panel(true, false);
        assert_eq!(win.place_panel("p1", false, 5, -10), (205, 115, 200, 150));
        assert_eq!(win.panels[0].rect(), (205, 115, 200, 150));
        assert_eq!(win.place_panel("p1", true, 40, 60), (40, 60, 200, 150));
    }

    #[test]
    fn destroying_a_panel_removes_its_children() {
        let mut win = win_con_panel(true, false);
        win.destroy_panel("p1");
        assert!(win.panels.is_empty());
        assert!(win.controls.iter().all(|c| c.id != "dentro"));
        // El boton de debajo sigue vivo y vuelve a ser alcanzable.
        assert_eq!(
            win.hit(110, 70).map(|i| win.controls[i].id.clone()),
            Some("fondo".to_string())
        );
    }

    #[test]
    fn panel_id_cannot_shadow_a_control() {
        let mut win = GuiWindow::new("t", 400, 300);
        win.add_control_in(
            None,
            Control::new(ControlKind::Button, "p1", "b", 0, 0, 50, 20),
        );
        // Mismo id que un control: se rechaza para no hacer ambiguo `index_of`.
        assert!(!win.add_panel(Panel::new("p1", 0, 0, 100, 100)));
        assert!(win.panels.is_empty());
        assert!(win.add_panel(Panel::new("p2", 0, 0, 100, 100)));
    }

    #[test]
    fn control_inside_a_hidden_panel_rejects_input() {
        let win = win_con_panel(false, false);
        let child = win.controls.iter().find(|c| c.id == "dentro").unwrap();
        assert!(!child.accepts_input());
        let win = win_con_panel(true, false);
        let child = win.controls.iter().find(|c| c.id == "dentro").unwrap();
        assert!(child.accepts_input());
    }

    /// `AdjustWindowRectEx` must be told about the menu bar: otherwise the
    /// client area shrinks by one menu row and every control drawn with GDI+
    /// ends up clipped. `set_menu_bar` and `min_track_size` both go through
    /// `frame_extra(..., has_menu, ...)`.
    #[test]
    fn menu_bar_adds_a_row_to_the_non_client_frame() {
        let (dx_plain, dy_plain) = frame_extra(WS_OVERLAPPEDWINDOW, false, 0);
        let (dx_menu, dy_menu) = frame_extra(WS_OVERLAPPEDWINDOW, true, 0);
        assert_eq!(dx_plain, dx_menu, "la barra no cambia el ancho del marco");
        assert!(
            dy_menu > dy_plain,
            "con barra el marco debe ser más alto: {dy_plain} -> {dy_menu}"
        );
    }

    // ---- Seleccion programatica del Edit (Lote B, fase 3) -----------------

    #[test]
    fn set_selection_selects_all_clamps_and_slices_by_chars() {
        let mut c = Control::edit("e1", "hola 😀 mundo", 0, 0, 120, 24);
        let n = c.text.chars().count();
        assert_eq!(n, 12); // un emoji cuenta UNA posicion, no dos unidades UTF-16
        assert!(c.set_selection(0, -1));
        assert_eq!(c.selection(), (0, 12));
        assert_eq!(c.selection_text(), "hola 😀 mundo");
        // Fuera de rango se recorta al tamano real; no se cae ni se desborda.
        assert!(c.set_selection(-3, 999));
        assert_eq!(c.selection(), (0, 12));
        assert!(c.set_selection(7, 12));
        assert_eq!(c.selection(), (7, 12));
        assert_eq!(c.selection_text(), "mundo");
        // Un rango invertido es valido: selection() lo ordena.
        assert!(c.set_selection(12, 7));
        assert_eq!(c.selection(), (7, 12));
    }

    #[test]
    fn set_selection_ignores_controls_that_are_not_edits() {
        let mut b = Control::button("ok", "Aceptar", 0, 0, 80, 28);
        assert!(!b.set_selection(0, -1));
        assert_eq!(b.selection(), (0, 0));
    }

    #[test]
    fn selection_of_reports_bounds_and_text_only_for_edits() {
        let mut win = GuiWindow::new("g", 400, 300);
        win.add_control_in(None, Control::edit("e1", "hola mundo", 0, 0, 120, 24));
        win.add_control_in(None, Control::button("b1", "Ir", 0, 40, 60, 24));
        win.controls[0].set_selection(0, 4);
        let info = win.selection_of("e1");
        assert_eq!((info.start, info.end, info.text.as_str()), (0, 4, "hola"));
        assert_eq!(win.selection_of("b1"), SelectionInfo::default());
        assert_eq!(win.selection_of("nope"), SelectionInfo::default());
    }

    /// ¿El degradado llega de verdad al píxel? Se pinta en un bitmap en
    /// memoria y se leen los dos extremos con `GetPixel`: si ambos salen del
    /// mismo color, `fill_box` está ignorando `bg_start`/`bg_end` y el
    /// degradado no existe por mucho que la skin lo declare.
    /// Propiedades nuevas del rediseño de Ventas: llegan del `.arkskin` al
    /// estilo resuelto y de ahí a las alturas del `ListView`.
    #[test]
    fn listview_and_edit_skin_extensions_resolve() {
        let skin = Skin::parse(
            "listview { row-height: 38; header-height: 40; header-font-family: Inter SemiBold; selection-bar: #2E7D4F; stripe: false; }
             edit { placeholder: Número o nombre; hint: F2; focus-ring: #382E7D4F; }",
        );
        let lv = skin.rules.iter().find(|r| r.selector == "listview").unwrap();
        assert_eq!(lv.props.row_height, Some(38));
        assert_eq!(lv.props.header_height, Some(40));
        assert_eq!(lv.props.header_font_family.as_deref(), Some("Inter SemiBold"));
        assert_eq!(lv.props.stripe, Some(false));
        let ed = skin.rules.iter().find(|r| r.selector == "edit").unwrap();
        assert_eq!(ed.props.placeholder.as_deref(), Some("Número o nombre"));
        assert_eq!(ed.props.hint.as_deref(), Some("F2"));
        assert_eq!(ed.props.ring, Some(0x382E7D4F));

        let mut c = Control::new(ControlKind::ListView, "lv", "", 0, 0, 400, 12 + 40 + 38 * 5);
        assert_eq!((c.row_h(), c.head_h()), (LIST_ROW_H, LV_HEADER_H));
        c.lv_row_h = 38;
        c.lv_head_h = 40;
        assert_eq!(c.visible_rows(), 5);
        c.no_header = true; // `-Hdr`: la fila de encabezados no ocupa lugar
        assert_eq!(c.head_h(), 0);
        c.no_header = false;

        assert_eq!(ColumnStyle::from_options("80 Right Chip"), Some(ColumnStyle::Chip));
        assert_eq!(ColumnStyle::from_options("80 Right"), None);
        assert_eq!(ColumnStyle::font_size("150 Muted s11"), Some(11));
        assert_eq!(ColumnStyle::font_size("150 Muted"), None);
        let pal = parse_chip_palette("#E6F2EA #2E6B47, #E5EEF8 #2F5F8F").unwrap();
        assert_eq!(pal.len(), 2);
        assert_eq!(pal[1], (parse_color("#E5EEF8").unwrap(), parse_color("#2F5F8F").unwrap()));
        assert!(parse_chip_palette("#E6F2EA, #E5EEF8 #2F5F8F").is_none());
        let idx: Vec<usize> = ["21 · Cuota", "22 · Peluquería", "817 · Odontología", "9110 · Otro"]
            .iter().map(|c| chip_palette_index(c, 6)).collect();
        assert_eq!(idx, vec![3, 4, 1, 2]);
        assert_eq!(chip_palette_index("Hola", 6), chip_palette_index("hola mundo", 6));
        let m = |t: &str| t.chars().count() as f32 * 6.0;
        assert_eq!(split_label("Cambiar talonario", 60.0, m), vec!["Cambiar", "talonario"]);
        assert_eq!(split_label("Tema", 60.0, m), vec!["Tema"]);
        assert_eq!(split_label("Uno\ndos", 600.0, m), vec!["Uno", "dos"]);
    }

    #[test]
    fn fill_box_paints_both_ends_of_the_gradient() {
        use ark_win::gdiplus::Graphics;

        if !ark_win::gdiplus::ensure_started() {
            // Sin GDI+ no hay nada que medir; no es un fallo del código.
            return;
        }
        const W: i32 = 240;
        const H: i32 = 120;
        let screen = unsafe { ark_win::GetDC(std::ptr::null_mut()) };
        assert!(!screen.is_null(), "no screen DC");
        let mem = unsafe { ark_win::CreateCompatibleDC(screen) };
        let bmp = unsafe { ark_win::CreateCompatibleBitmap(screen, W, H) };
        assert!(!mem.is_null() && !bmp.is_null(), "no memory DC");
        unsafe { ark_win::SelectObject(mem, bmp) };

        let theme = theme_by_name("dark").expect("dark theme");
        let ctl = Control::new(ControlKind::Window, "w", "", 0, 0, W, H);
        let mut st = default_style(&theme, &ctl);
        st.bg = Some(0xFF22_C1C3);
        st.bg_start = Some(0xFF22_C1C3);
        st.bg_end = Some(0xFFFD_BB2D);

        {
            let g = Graphics::from_hdc(mem).expect("graphics");
            g.clear(0xFF00_0000);
            fill_box(&g, 0.0, 0.0, W as f32, H as f32, 0.0, &st);
        }

        // `GetPixel` devuelve COLORREF (0x00BBGGRR), no ARGB.
        let pixel = |x: i32, y: i32| unsafe { ark_win::GetPixel(mem, x, y) } & 0x00FF_FFFF;
        let top = pixel(W / 2, 1);
        let bottom = pixel(W / 2, H - 2);
        unsafe {
            ark_win::DeleteObject(bmp);
            ark_win::DeleteDC(mem);
            ark_win::ReleaseDC(std::ptr::null_mut(), screen);
        }

        let near = |got: u32, want: u32| {
            let (gr, gg, gb) = (got & 0xFF, (got >> 8) & 0xFF, (got >> 16) & 0xFF);
            let (wr, wg, wb) = (want & 0xFF, (want >> 8) & 0xFF, (want >> 16) & 0xFF);
            (gr as i32 - wr as i32).abs() <= 6
                && (gg as i32 - wg as i32).abs() <= 6
                && (gb as i32 - wb as i32).abs() <= 6
        };
        // COLORREF de #22C1C3 y #FDBB2D.
        assert!(
            near(top, 0x00C3_C122),
            "extremo superior: se esperaba ~#22C1C3, llegó {top:#08X}"
        );
        assert!(
            near(bottom, 0x00_2DBB_FD),
            "extremo inferior: se esperaba ~#FDBB2D, llegó {bottom:#08X}"
        );
        assert_ne!(
            top, bottom,
            "los dos extremos salieron iguales: no hay degradado"
        );
    }

    /// Cadena completa: el texto de una `.arkskin` entra por `Skin::parse`,
    /// una regla `.clase` tiene que casar con el `Control` del panel (cuya
    /// clase es `"panel <clase>"`), `resolve` tiene que dejar los dos extremos
    /// y `fill_box` tiene que pintarlos. Si algo de eso se rompe, este test
    /// falla en el punto exacto.
    #[test]
    fn a_skin_gradient_reaches_the_pixels_of_a_panel() {
        use ark_win::gdiplus::Graphics;

        if !ark_win::gdiplus::ensure_started() {
            return;
        }
        let mut win = GuiWindow::new("g", 400, 300);
        win.skin = Skin::parse(".panel_uno { background: linear-gradient(#22C1C3, #FDBB2D); }");

        let mut ctl = Control::new(ControlKind::Window, "__arkui_panel_panel_uno", "", 0, 0, 200, 120);
        ctl.class = Some("panel panel_uno".to_string());

        let st = win.resolve(&ctl);
        assert_eq!(st.bg_start, Some(0xFF22_C1C3), "extremo superior del panel");
        assert_eq!(st.bg_end, Some(0xFFFD_BB2D), "extremo inferior del panel");

        const W: i32 = 200;
        const H: i32 = 120;
        let screen = unsafe { ark_win::GetDC(std::ptr::null_mut()) };
        let mem = unsafe { ark_win::CreateCompatibleDC(screen) };
        let bmp = unsafe { ark_win::CreateCompatibleBitmap(screen, W, H) };
        unsafe { ark_win::SelectObject(mem, bmp) };
        {
            let g = Graphics::from_hdc(mem).expect("graphics");
            g.clear(0xFF00_0000);
            fill_box(&g, 0.0, 0.0, W as f32, H as f32, 0.0, &st);
        }
        let pixel = |x: i32, y: i32| unsafe { ark_win::GetPixel(mem, x, y) } & 0x00FF_FFFF;
        let top = pixel(W / 2, 1);
        let bottom = pixel(W / 2, H - 2);
        unsafe {
            ark_win::DeleteObject(bmp);
            ark_win::DeleteDC(mem);
            ark_win::ReleaseDC(std::ptr::null_mut(), screen);
        }

        // COLORREF de #22C1C3 / #FDBB2D, con margen por el suavizado.
        let near = |got: u32, want: u32| {
            (0..3).all(|i| {
                let shift = i * 8;
                (((got >> shift) & 0xFF) as i32 - ((want >> shift) & 0xFF) as i32).abs() <= 8
            })
        };
        assert!(near(top, 0x00C3_C122), "extremo superior: {top:#08X}");
        assert!(near(bottom, 0x00_2DBB_FD), "extremo inferior: {bottom:#08X}");
        assert_ne!(top, bottom, "el panel salió de un solo color");
    }

    /// `SetBackground` en caliente: el degradado nuevo tiene que ganar sobre el
    /// de la skin, y un solo color tiene que dejar el panel plano de verdad (no
    /// a medias con el `bg_end` viejo).
    #[test]
    fn set_background_overrides_the_skin_and_solid_means_solid() {
        let mut win = GuiWindow::new("g", 400, 300);
        win.skin =
            Skin::parse(".panel_preview { background: linear-gradient(#111111, #222222); }");
        let mut p = Panel::new("p1", 10, 10, 200, 120);
        p.geom.class = Some("panel panel_preview".to_string());
        win.panels.push(p);

        // De arranque manda la skin.
        let st = win.resolve(&win.panels[0].geom);
        assert_eq!(st.bg_start, Some(0xFF11_1111));
        assert_eq!(st.bg_end, Some(0xFF22_2222));

        // Un degradado nuevo gana sobre la skin.
        win.set_panel_background("p1", 0xFF22_C1C3, Some(0xFFFD_BB2D));
        let st = win.resolve(&win.panels[0].geom);
        assert_eq!(st.bg_start, Some(0xFF22_C1C3));
        assert_eq!(st.bg_end, Some(0xFFFD_BB2D));

        // Un solo color: plano, sin resto del degradado anterior.
        win.set_panel_background("p1", 0xFF12_3456, None);
        let st = win.resolve(&win.panels[0].geom);
        assert_eq!(st.bg_start, Some(0xFF12_3456));
        assert_eq!(
            st.bg_end,
            Some(0xFF12_3456),
            "un color suelto debe pintar plano, no un degradado al color viejo"
        );
    }

    /// Demo 22 se apoya en una promesa: una clase en el `.arkui` y un
    /// `linear-gradient` en la skin bastan para pintar una tarjeta (contenedor)
    /// y un boton. Esta prueba recorre la cadena completa con el archivo de
    /// skin que se distribuye, asi que tambien detecta una errata en la skin.
    #[test]
    fn the_gallery_skin_paints_a_card_and_a_button() {
        if !ark_win::gdiplus::ensure_started() {
            return;
        }
        let skin_text = include_str!("../fixtures/galeria-claro.arkskin");

        const W: i32 = 360;
        const H: i32 = 360;
        let mut win = GuiWindow::new("galeria", W, H);
        win.set_theme(theme_by_name("light").expect("light theme"));
        win.load_skin(skin_text);

        // Contenedor del .arkui: GroupBox interno con la clase de la tarjeta.
        let mut card = Control::new(ControlKind::GroupBox, "card", "", 20, 20, 320, 150);
        card.class = Some("card_2".into());
        card.arkui_container = true;
        win.add_control(card);

        // Boton con su clase.
        let mut btn = Control::new(ControlKind::Button, "btn", "Brasa", 20, 200, 320, 60);
        btn.class = Some("degradado_d".into());
        win.add_control(btn);

        let screen = unsafe { ark_win::GetDC(std::ptr::null_mut()) };
        let mem = unsafe { ark_win::CreateCompatibleDC(screen) };
        let bmp = unsafe { ark_win::CreateCompatibleBitmap(screen, W, H) };
        assert!(!mem.is_null() && !bmp.is_null(), "no memory DC");
        unsafe { ark_win::SelectObject(mem, bmp) };
        win.render_to(mem, W, H);

        // `GetPixel` devuelve COLORREF (0x00BBGGRR).
        let pixel = |x: i32, y: i32| unsafe { ark_win::GetPixel(mem, x, y) } & 0x00FF_FFFF;
        let card_top = pixel(180, 24);
        let card_bottom = pixel(180, 166);
        let btn_top = pixel(180, 204);
        let btn_bottom = pixel(180, 256);
        unsafe {
            ark_win::DeleteObject(bmp);
            ark_win::DeleteDC(mem);
            ark_win::ReleaseDC(std::ptr::null_mut(), screen);
        }

        let near = |got: u32, want: u32| {
            let (gr, gg, gb) = (got & 0xFF, (got >> 8) & 0xFF, (got >> 16) & 0xFF);
            let (wr, wg, wb) = (want & 0xFF, (want >> 8) & 0xFF, (want >> 16) & 0xFF);
            (gr as i32 - wr as i32).abs() <= 8
                && (gg as i32 - wg as i32).abs() <= 8
                && (gb as i32 - wb as i32).abs() <= 8
        };

        // .card_2 va de #22C1C3 a #FDBB2D; button.degradado_d, de #F85032 a #E73827.
        assert!(
            near(card_top, 0x00C3_C122),
            "tarjeta arriba: se esperaba ~#22C1C3, llego {card_top:#08X}"
        );
        assert!(
            near(card_bottom, 0x00_2DBB_FD),
            "tarjeta abajo: se esperaba ~#FDBB2D, llego {card_bottom:#08X}"
        );
        assert!(
            near(btn_top, 0x00_3250_F8),
            "boton arriba: se esperaba ~#F85032, llego {btn_top:#08X}"
        );
        assert!(
            near(btn_bottom, 0x00_2738_E7),
            "boton abajo: se esperaba ~#E73827, llego {btn_bottom:#08X}"
        );
    }

    /// The layout fix for the "height ignored inside a panel" report must reach
    /// the pixels, not only the `GuiCmd`: a 64 px Edit inside a panel painted
    /// 64 px of its own background.
    #[test]
    fn a_panel_child_paints_at_its_declared_height() {
        if !ark_win::gdiplus::ensure_started() {
            return;
        }
        const W: i32 = 360;
        const H: i32 = 180;
        let mut win = GuiWindow::new("panel", W, H);
        win.add_panel(Panel::new("p", 0, 0, W, H));
        let mut edit = Control::new(ControlKind::Edit, "e", "", 20, 20, 200, 64);
        // Opaque green: the Edit's own fill, unmistakable against the theme.
        edit.style.bg = Some(0xFF00_FF00);
        win.add_control_in(Some("p"), edit);
        assert_eq!(win.controls[0].h, 64);

        let screen = unsafe { ark_win::GetDC(std::ptr::null_mut()) };
        let mem = unsafe { ark_win::CreateCompatibleDC(screen) };
        let bmp = unsafe { ark_win::CreateCompatibleBitmap(screen, W, H) };
        assert!(!mem.is_null() && !bmp.is_null(), "no memory DC");
        unsafe { ark_win::SelectObject(mem, bmp) };
        win.render_to(mem, W, H);

        // `GetPixel` returns COLORREF (0x00BBGGRR); green is 0x0000FF00.
        let mut rows = 0;
        for y in 0..H {
            if unsafe { ark_win::GetPixel(mem, 120, y) } & 0x00FF_FFFF == 0x0000_FF00 {
                rows += 1;
            }
        }
        unsafe {
            ark_win::DeleteObject(bmp);
            ark_win::DeleteDC(mem);
            ark_win::ReleaseDC(std::ptr::null_mut(), screen);
        }
        // The 1 px border sits on the two edge rows.
        assert!(
            (62..=64).contains(&rows),
            "el Edit se pinto en {rows} px de alto, se esperaban 64"
        );
    }

    /// Wrapping must stay opt-in: reflowing every existing label would change
    /// shipped layouts, so the flag lives in the style and defaults to false.
    #[test]
    fn text_wrap_is_opt_in_and_reaches_the_resolved_style() {
        assert_eq!(StyleProps::parse("wrap=true").wrap, Some(true));
        assert_eq!(StyleProps::parse("wrap:false").wrap, Some(false));
        assert_eq!(StyleProps::parse("color=#fff").wrap, None);

        let mut win = GuiWindow::new("wrap", 320, 200);
        win.load_skin("text { wrap: true; }");
        win.add_control(Control::new(
            ControlKind::Label,
            "lbl",
            "texto largo",
            0,
            0,
            200,
            60,
        ));
        let ctl = &win.controls[0];
        assert!(win.resolve(ctl).wrap, "la regla `text` no activo el wrap");

        // `wrap: false` en una clase mas especifica gana sobre la regla base.
        win.load_skin("text { wrap: true; } .nowrap { wrap: false; }");
        win.controls[0].class = Some("nowrap".into());
        assert!(!win.resolve(&win.controls[0]).wrap);
    }

    /// A window being minimized or shrunk leaves its controls with almost no
    /// room. A panic while painting closes the program.
    #[test]
    fn every_control_paints_at_any_size() {
        use ControlKind::*;
        if !ark_win::gdiplus::ensure_started() {
            return;
        }
        let screen = unsafe { ark_win::GetDC(std::ptr::null_mut()) };
        let mem = unsafe { ark_win::CreateCompatibleDC(screen) };
        let bmp = unsafe { ark_win::CreateCompatibleBitmap(screen, 60, 60) };
        unsafe { ark_win::SelectObject(mem, bmp) };
        for kind in [
            Label, Button, Edit, CheckBox, Toggle, RadioButton, ListBox, ListView, Picture, Progress,
            ProgressRing, HtmlView, Splitter, Slider, Tab, DropDownList, ComboBox, GroupBox, StatusBar,
            DateTime, MonthCal, TreeView, Sidebar, UpDown,
        ] {
            for size in [0, 1, 5, 12, 24, 31, 40, 60] {
                let mut win = GuiWindow::new("t", 60, 60);
                let mut c = Control::new(kind, "c", "text", 0, 0, size, size);
                c.rows = 3;
                c.items = (0..30).map(|i| format!("item {i}")).collect();
                c.sidebar_items = vec![SidebarItem { text: "x".into(), ..Default::default() }; 30];
                c.columns = vec!["a".into(), "b".into()];
                c.grid = vec![vec!["1".into(), "2".into()]; 30];
                win.add_control(c);
                win.render_to(mem, 60, 60);
            }
        }
        unsafe {
            ark_win::DeleteObject(bmp);
            ark_win::DeleteDC(mem);
            ark_win::ReleaseDC(std::ptr::null_mut(), screen);
        }
    }

    /// A multi-line Edit with `-Wrap` scrolls horizontally. Painting a draw
    /// rect of `inner_w` at the scrolled origin used to slide the whole rect
    /// out of the clip on long lines, so the control looked empty.
    #[test]
    fn a_long_nowrap_edit_still_draws_its_visible_tail() {
        if !ark_win::gdiplus::ensure_started() {
            return;
        }
        const W: i32 = 260;
        const H: i32 = 110;
        let mut win = GuiWindow::new("edit", W, H);
        win.set_theme(theme_by_name("light").expect("light theme"));
        let mut edit = Control::edit(
            "e",
            "Esta linea es tan larga que al desplazarse horizontalmente debe seguir mostrando su final.",
            10,
            10,
            240,
            80,
        )
        .with_rows(3)
        .with_wrap(false);
        let n = edit.text.chars().count();
        edit.cursor = n;
        edit.sel_anchor = n;
        win.add_control(edit);

        let screen = unsafe { ark_win::GetDC(std::ptr::null_mut()) };
        let mem = unsafe { ark_win::CreateCompatibleDC(screen) };
        let bmp = unsafe { ark_win::CreateCompatibleBitmap(screen, W, H) };
        assert!(!mem.is_null() && !bmp.is_null(), "no memory DC");
        unsafe { ark_win::SelectObject(mem, bmp) };
        win.render_to(mem, W, H);

        // Cuenta pixeles oscuros dentro del area del Edit.
        let mut dark = 0;
        for y in 20..78 {
            for x in 20..245 {
                let c = unsafe { ark_win::GetPixel(mem, x, y) } & 0x00FF_FFFF;
                if c < 0x00_7070_70 {
                    dark += 1;
                }
            }
        }
        unsafe {
            ark_win::DeleteObject(bmp);
            ark_win::DeleteDC(mem);
            ark_win::ReleaseDC(std::ptr::null_mut(), screen);
        }
        assert!(dark > 20, "el Edit sin wrap salio vacio ({dark} pixeles)");
    }

    // --- Demo 23: multi-line Edit caret, scrollbar and keyboard -------------

    fn multiline_edit(text: &str) -> GuiWindow {
        let mut win = GuiWindow::new("t", 400, 240);
        let mut e = Control::edit("e", text, 10, 10, 220, 64);
        e.rows = 4;
        e.wrap = true;
        win.add_control(e);
        win.set_focus(Some("e"));
        win
    }

    /// The reported symptom: type a lot, and the caret walks out of the box
    /// while the text being typed disappears. Rendered offscreen so the test
    /// checks PIXELS, not just the model.
    #[test]
    fn typing_past_the_viewport_keeps_text_and_caret_inside_the_box() {
        if !ark_win::gdiplus::ensure_started() {
            return;
        }
        const W: i32 = 300;
        const H: i32 = 180;
        let mut win = GuiWindow::new("edit", W, H);
        win.set_theme(theme_by_name("light").expect("light theme"));
        let edit = Control::edit("e", "", 10, 10, 260, 80)
            .with_rows(3)
            .with_wrap(true);
        win.add_control(edit);
        win.set_focus(Some("e"));

        // First 6 lines are nearly empty, last ones are dense. Without the
        // auto-scroll the lower half of the control would show empty lines.
        for i in 0..10 {
            let line = if i < 6 { "." } else { "##########" };
            for ch in line.chars() {
                win.on_char(ch);
            }
            win.on_key_with(VK_RETURN, false, false);
        }
        win.on_char('@');
        assert!(win.controls[0].vscroll > 0, "typing must scroll the view");

        let screen = unsafe { ark_win::GetDC(std::ptr::null_mut()) };
        let mem = unsafe { ark_win::CreateCompatibleDC(screen) };
        let bmp = unsafe { ark_win::CreateCompatibleBitmap(screen, W, H) };
        assert!(!mem.is_null() && !bmp.is_null(), "no memory DC");
        unsafe { ark_win::SelectObject(mem, bmp) };
        win.render_to(mem, W, H);

        let mut lower_text = 0;
        let mut stray_dark = 0;
        for y in 15..150 {
            for x in 20..250 {
                let c = unsafe { ark_win::GetPixel(mem, x, y) } & 0x00FF_FFFF;
                let dark = c < 0x00_7070_70;
                let very_dark = c < 0x00_4040_40;
                if dark && (15..85).contains(&y) {
                    lower_text += 1;
                }
                // Below the Edit (which ends at y = 90) there is nothing but
                // the window background. Text or a caret painted here is the
                // old un-clipped behaviour.
                if very_dark && y >= 100 {
                    stray_dark += 1;
                }
            }
        }
        unsafe {
            ark_win::DeleteObject(bmp);
            ark_win::DeleteDC(mem);
            ark_win::ReleaseDC(std::ptr::null_mut(), screen);
        }
        assert!(
            lower_text > 60,
            "the lines being typed are not visible at the bottom ({lower_text} px)"
        );
        assert_eq!(
            stray_dark, 0,
            "{stray_dark} dark pixels painted below the Edit box"
        );
    }

    /// With `wrap: true` a single logical line becomes many visual lines.
    /// The old code counted `text.lines()` (logical) in the mouse/wheel/key
    /// handlers but `layout.lines` (visual) in the painter: no scrollbar was
    /// drawn where the input looked for it, and the caret escaped the box.
    #[test]
    fn edit_view_counts_wrapped_lines_and_reserves_the_scrollbar_column() {
        let win = GuiWindow::new("t", 400, 240);
        let mut ctl = Control::edit(
            "e",
            "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj",
            10,
            10,
            200,
            60,
        );
        ctl.rows = 4;
        ctl.wrap = true;
        let mut st = win.resolve(&ctl);
        st.padding = 0;
        st.font_size = 10; // line_h = 13.5 -> 4 visible lines in 60 px
        // Fake wide monospace: 20 px/char -> ~10 chars per 200 px line.
        let wide = |s: &str| s.chars().count() as f32 * 20.0;
        let view = build_edit_view(&ctl, &st, &wide);

        assert_eq!(ctl.text.lines().count(), 1, "only one logical line");
        assert!(view.total > 4, "wrapped visual lines: {}", view.total);
        assert_eq!(view.visible, 4);
        assert!(view.geom.is_some(), "a scrollbar must be painted");
        assert!(view.inner_w < 200.0, "the bar column must be reserved");

        let last = view.layout.lines.last().unwrap().start;
        assert!(view.caret_scroll(last) > 0, "caret needs a scroll offset");
        assert_eq!(
            view.with_vscroll(999).vscroll,
            view.layout.max_scroll(view.visible),
            "scroll always clamps to the last page"
        );
    }

    #[test]
    fn typing_scrolls_the_edit_so_the_caret_never_leaves_the_box() {
        let mut win = multiline_edit("");
        for _ in 0..10 {
            win.on_key_with(VK_RETURN, false, false);
            win.on_char('x');
        }
        let (vscroll, cursor) = (win.controls[0].vscroll, win.controls[0].cursor);
        let view = win.edit_view(0).expect("GDI+ layout");
        assert!(
            vscroll > 0,
            "typing never advanced the vertical scroll (caret left the box)"
        );
        let ci = view.caret_line(cursor);
        assert!(
            view.visible_range().contains(&ci),
            "caret line {ci} is outside the visible {:?}",
            view.visible_range()
        );
    }

    #[test]
    fn home_end_and_arrows_move_within_visual_lines() {
        let mut win = multiline_edit("abc\ndef");
        assert_eq!(win.controls[0].cursor, 7);
        win.on_key_with(VK_HOME, false, false);
        assert_eq!(win.controls[0].cursor, 4, "Home -> start of visual line 1");
        win.on_key_with(VK_END, false, false);
        assert_eq!(win.controls[0].cursor, 7, "End -> end of visual line 1");
        win.on_key_with(VK_UP, false, false);
        assert_eq!(win.controls[0].cursor, 3, "Up -> same column on line 0");
        win.on_key_with(VK_DOWN, false, false);
        assert_eq!(win.controls[0].cursor, 7, "Down -> back to line 1");
        win.on_key_with(VK_HOME, true, false);
        assert_eq!(win.controls[0].cursor, 0, "Ctrl+Home -> document start");
        win.on_key_with(VK_END, true, false);
        assert_eq!(win.controls[0].cursor, 7, "Ctrl+End -> document end");
    }

    #[test]
    fn hovering_the_edit_scrollbar_is_stable_and_scrolls_with_the_wheel() {
        let text = (0..20)
            .map(|i| format!("linea {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut win = multiline_edit(&text);
        let view = win.edit_view(0).expect("GDI+ layout");
        let geom = view.geom.expect("an overflowing Edit must have a bar");
        let mx = geom.x as i32 + 2;
        let my = (geom.y + geom.h * 0.5) as i32;

        win.on_mouse_move(mx, my, false);
        let first = win.controls[0].hovered;
        // The flicker was this state oscillating between two disagreeing
        // scrollbar rectangles on every WM_MOUSEMOVE, each change forcing a
        // full repaint. It must now stay put.
        for _ in 0..20 {
            win.on_mouse_move(mx, my, false);
            assert_eq!(win.controls[0].hovered, first);
        }
        assert!(first, "the Edit keeps hover over its own scrollbar");

        // `add_control` now parks the viewport at the caret (end of the
        // initial text), so rewind by hand before testing a downward notch.
        win.controls[0].vscroll = 0;
        let before = win.controls[0].vscroll;
        win.on_wheel(mx, my, -120);
        assert!(
            win.controls[0].vscroll > before,
            "the wheel must scroll the Edit with the painted bar's geometry"
        );
    }

    #[test]
    fn listview_columns_fall_back_to_the_control_text_align() {
        assert_eq!(
            ColumnAlign::Left.halign_or(HAlign::Center),
            HAlign::Center
        );
        assert_eq!(
            ColumnAlign::Left.halign_or(HAlign::Right),
            HAlign::Right
        );
        assert_eq!(
            ColumnAlign::Right.halign_or(HAlign::Center),
            HAlign::Right,
            "an explicit column alignment must win over the control default"
        );
    }

    #[test]
    fn listview_double_click_reports_the_cell_column() {
        let mut win = GuiWindow::new("t", 500, 300);
        let mut lv = Control::listview("lv", "A|B|C", 10, 10, 400, 200);
        lv.col_widths = vec![100, 100, 100];
        win.add_control(lv);
        add_lv_row(&mut win, "", &["uno", "dos", "tres"]);
        let pad = win.resolve(&win.controls[0]).padding;
        let x = 10 + pad + 250; // third column
        let y = 10 + pad + LV_HEADER_H + 5;
        win.on_lbutton_dblclk(x, y);
        assert_eq!(win.controls[0].clicked_col, 3);

        // Header and space below the last row are not a cell.
        win.on_lbutton_dblclk(10 + pad + 5, 10 + pad + 5);
        assert_eq!(win.controls[0].clicked_col, 0);
        win.on_lbutton_dblclk(x, 10 + pad + LV_HEADER_H + LIST_ROW_H + 10);
        assert_eq!(win.controls[0].clicked_col, 0);
    }
}
