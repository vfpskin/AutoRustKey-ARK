use ark_gui::menu::{MenuKind, MenuModel};
use ark_gui::{
    Control as GuiControl, ControlKind, GuiCmd, GuiHandle, GuiWindow, Skin, Theme, TreeAction,
    TreeReply,
};
use ark_ui::{
    Alignment, Container, ContainerLayout, Control, Document, Insets, Node, Orientation,
    PanelPosition, PanelSpec, PlacedItem, SidebarItem, SizeSpec, parse_sidebar_items,
    sidebar_items_text,
};
use ark_win::gdiplus::HAlign;
use ark_win::HWND;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[path = "unsaved/mod.rs"]
mod unsaved;

use unsaved::{ask_unsaved, decide_unsaved, UnsavedAction, UnsavedAnswer};

/// Vertical space reserved for the toolbar (file name + buttons).
const TOOLBAR_H: i32 = 40;
/// Navigation strip above the canvas (zoom, pan, surface label).
const NAV_H: i32 = 32;
/// Status bar along the bottom edge of the editor.
const STATUS_H: i32 = 24;
/// Left dock: Controls on top, Layout tree below.
const LEFT_DOCK_W: i32 = 248;
/// Right dock: Properties.
const RIGHT_DOCK_W: i32 = 300;
/// Docks sit flush against the window edges.
const MARGIN: i32 = 0;
/// 1 px gap between panes: the main window background shows through it as a
/// divider line, so no separate border controls are needed.
const GAP: i32 = 1;
/// Height of a dock's title strip.
const DOCK_HEAD_H: i32 = 32;
/// First row and row pitch of the Properties dock.
const PROP_TOP: i32 = DOCK_HEAD_H + 10;
const PROP_ROW: i32 = 28;
/// Height of the Controls dock (its content does not grow).
const TOOLBOX_H: i32 = 262;
/// Breathing room around the design surface inside the canvas viewport, so
/// shadows and the selection outline are not clipped at the edge.
const CANVAS_PAD: i32 = 24;
const SCROLL_STEP: i32 = 90;
/// Width of the scrollbar strips drawn inside the canvas.
const SCROLLBAR_W: i32 = 14;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 2.0;
const ZOOM_STEP: f32 = 0.25;
const MIN_EDITOR_W: i32 = 1000;
const MIN_EDITOR_H: i32 = 620;
const PANEL_SELECTION_PREFIX: &str = "@panel:";
/// File group at the left of the toolbar: id, label, width.
const TOOLBAR_BUTTONS: &[(&str, &str, i32)] = &[
    ("new", "New", 52),
    ("open", "Open", 56),
    ("save", "Save", 52),
];
/// Right end of the toolbar, laid out right to left: id, label, width, class.
const TOOLBAR_RIGHT: &[(&str, &str, i32, &str)] = &[
    ("show_properties", "Properties", 82, "ghost"),
    ("show_tree", "Layout", 62, "ghost"),
    ("show_toolbox", "Controls", 74, "ghost"),
    ("", "", 0, "sep"),
    ("preview", "Preview", 84, "primary"),
    ("export", "Export .ark", 92, "ghost"),
];
const TOOLBAR_BTN_Y: i32 = 6;
const TOOLBAR_BTN_H: i32 = 28;
const TOOLBAR_BTN_GAP: i32 = 2;
/// Compact palette next to the file buttons: id, glyph, control kind, tooltip.
const PALETTE: &[(&str, &str, &str, &str)] = &[
    ("pal_text", "T", "text", "Text"),
    ("pal_edit", "E", "edit", "Edit"),
    ("pal_button", "B", "button", "Button"),
    ("pal_combo", "▼", "combobox", "ComboBox"),
    ("pal_list", "≡", "listview", "ListView"),
    ("pal_check", "☑", "checkbox", "CheckBox"),
    ("pal_progress", "▰", "progress", "ProgressBar"),
    ("pal_slider", "↔", "slider", "Slider"),
    ("pal_toggle", "◉", "toggle", "Toggle"),
    ("pal_sidebar", "☰", "sidebar", "Sidebar"),
];
const PALETTE_BUTTON_W: i32 = 28;
const PALETTE_GAP: i32 = 2;
/// PNG versions of `imgs/ico/*.svg`, embedded so the palette works from the
/// installed executable with no extra files. Same order as `PALETTE`.
const PALETTE_ICONS: [&[u8]; 10] = [
    include_bytes!("../../assets/palette/text.png"),
    include_bytes!("../../assets/palette/edit.png"),
    include_bytes!("../../assets/palette/button.png"),
    include_bytes!("../../assets/palette/combo.png"),
    include_bytes!("../../assets/palette/list.png"),
    include_bytes!("../../assets/palette/check.png"),
    include_bytes!("../../assets/palette/progress.png"),
    include_bytes!("../../assets/palette/slider.png"),
    include_bytes!("../../assets/palette/check.png"),
    include_bytes!("../../assets/palette/list.png"),
];

/// Where the palette/Add control inserts relative to the selected node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsertMode {
    End,
    Before,
    After,
}

const INSERT_MODES: &[&str] = &["At end", "Before selected", "After selected"];

impl InsertMode {
    fn from_label(label: &str) -> Self {
        match label.trim() {
            "Before" | "Before selected" => Self::Before,
            "After" | "After selected" => Self::After,
            _ => Self::End,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::End => "at end",
            Self::Before => "before selected",
            Self::After => "after selected",
        }
    }
}

const ADD_TYPES: &[(&str, &str)] = &[
    ("Button", "button"),
    ("Text", "text"),
    ("ListView", "listview"),
    ("CheckBox", "checkbox"),
    ("Toggle", "toggle"),
    ("Sidebar", "sidebar"),
    ("ComboBox", "combobox"),
    ("DateTime", "datetime"),
    ("DropDownList", "dropdownlist"),
    ("Edit", "edit"),
    ("GroupBox", "groupbox"),
    ("HtmlView", "htmlview"),
    ("ListBox", "listbox"),
    ("MonthCal", "monthcal"),
    ("Picture", "picture"),
    ("ProgressBar", "progress"),
    ("ProgressRing", "progressring"),
    ("RadioButton", "radiobutton"),
    ("Slider", "slider"),
    ("Splitter", "splitter"),
    ("StatusBar", "statusbar"),
    ("Tab", "tab"),
    ("TreeView", "treeview"),
];
const CONTROL_ALIGNMENTS: &[&str] = &["Inherit", "Start", "Center", "End", "Stretch"];
const PROPERTY_FIELDS: &[&str] = &[
    "prop_id",
    "prop_kind",
    "prop_text",
    "prop_edit_sidebar",
    "prop_sidebar_items",
    "prop_sidebar_expanded",
    "prop_sidebar_expand",
    "prop_sidebar_always",
    "prop_sidebar_float",
    "prop_sidebar_anchor",
    "prop_sidebar_offset_x",
    "prop_sidebar_offset_y",
    "prop_sidebar_animation",
    "prop_sidebar_header",
    "prop_sidebar_footer",
    "prop_sidebar_header_fixed",
    "prop_sidebar_footer_fixed",
    "prop_radius",
    "prop_picture_browse",
    "prop_class",
    "prop_icon",
    "prop_icon_browse",
    "prop_icon_size",
    "prop_icon_align",
    "prop_width",
    "prop_height",
    "prop_margin",
    "prop_align",
    "prop_text_align",
    "prop_onclick",
    "prop_onchange",
    "prop_onsubmit",
    "prop_onfocus",
    "prop_onlostfocus",
    "prop_ondoubleclick",
    "prop_oncolclick",
    "prop_onitemselect",
    "prop_oncontextmenu",
    "prop_onmouseover",
    "prop_onmouseleave",
    "prop_onlink",
    "prop_gap",
    "prop_padding",
    "prop_rows",
    "prop_columns",
    "window_title",
    "window_width",
    "window_height",
    "window_min_width",
    "window_min_height",
    "window_theme",
    "window_grid_step",
    "window_caption",
    "window_onclose",
    "window_onsize",
    "panel_position",
    "panel_offset_x",
    "panel_offset_y",
    "panel_radius",
    "panel_dismiss",
    "panel_visible",
    "panel_follow",
    "panel_onclose",
];

/// Property-field id, visible label and `.arkui` event name.
const EVENT_FIELDS: &[(&str, &str, &str)] = &[
    ("prop_onclick", "On click", "click"),
    ("prop_onchange", "On change", "change"),
    ("prop_onsubmit", "On submit", "submit"),
    ("prop_onfocus", "On focus", "focus"),
    ("prop_onlostfocus", "On lost focus", "lostfocus"),
    ("prop_ondoubleclick", "On double click", "doubleclick"),
    ("prop_oncolclick", "On column click", "colclick"),
    ("prop_onitemselect", "On item select", "itemselect"),
    ("prop_oncontextmenu", "On right click", "contextmenu"),
    ("prop_onmouseover", "Mouse over", "mouseover"),
    ("prop_onmouseleave", "Mouse leave", "mouseleave"),
    ("prop_onlink", "On link", "link"),
];

fn events_for_kind(kind: &str) -> &'static [&'static str] {
    match kind {
        "button" => &["click", "focus", "lostfocus"],
        "edit" => &["change", "submit", "focus", "lostfocus"],
        "dropdownlist" | "combobox" => &["change", "focus", "lostfocus"],
        "checkbox" | "toggle" | "radiobutton" => &["click", "change"],
        "picture" => &["click", "doubleclick", "mouseover", "mouseleave"],
        "sidebar" => &["click", "change", "link"],
        "listbox" => &["change", "doubleclick", "contextmenu"],
        "listview" => &["doubleclick", "colclick", "itemselect", "contextmenu", "change"],
        "slider" | "progress" => &["change"],
        "tab" => &["click", "change"],
        _ => &[],
    }
}

fn event_field(event: &str) -> Option<&'static str> {
    EVENT_FIELDS
        .iter()
        .find_map(|(field, _, name)| (*name == event).then_some(*field))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Surface {
    Window,
    Panel(String),
}

/// What is currently on the canvas, and which surface produced it.
///
/// Keeping the surface next to the IDs is what makes panel editing work: the
/// tree can select `panel1` while the canvas still shows the main window if we
/// only remember the IDs. `render_canvas` compares the surface of the new
/// selection against this one and swaps the canvas when they differ.
struct CanvasState {
    ids: HashSet<String>,
    surface: Surface,
    /// Skin class painted behind a panel surface; a change needs a rebuild
    /// because `ControlUpdate` cannot change a control's class.
    background: Option<String>,
}

impl CanvasState {
    fn new() -> Self {
        Self {
            ids: HashSet::new(),
            surface: Surface::Window,
            background: None,
        }
    }

    fn needs_rerender(&self, document: &Document, selected: &str) -> bool {
        let surface = surface_for_selection(document, selected);
        let background = match &surface {
            Surface::Panel(id) => document
                .panels
                .iter()
                .find(|panel| &panel.id == id)
                .and_then(|panel| panel.class.clone()),
            Surface::Window => None,
        };
        if self.surface != surface || self.background != background {
            return true;
        }
        match surface_items(document, &surface) {
            Ok(items) => {
                items.len() != self.ids.len()
                    || items.iter().any(|item| !self.ids.contains(&item.id))
            }
            Err(_) => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// X just after the last file/dock button of the toolbar.
fn toolbar_end() -> i32 {
    let mut x = 8;
    for (_, _, width) in TOOLBAR_BUTTONS {
        x += width + TOOLBAR_BTN_GAP;
    }
    x
}

/// Palette starts after the file group and its separator.
fn palette_start() -> i32 {
    toolbar_end() + 16
}

/// X just after the palette, where its trailing separator goes.
fn palette_end() -> i32 {
    palette_start() + PALETTE.len() as i32 * (PALETTE_BUTTON_W + PALETTE_GAP)
}

fn palette_rect(index: usize) -> Rect {
    Rect {
        x: palette_start() + index as i32 * (PALETTE_BUTTON_W + PALETTE_GAP),
        y: TOOLBAR_BTN_Y,
        w: PALETTE_BUTTON_W,
        h: TOOLBAR_BTN_H,
    }
}

/// Tooltip for the palette button under `(x, y)`, or `None`.
fn palette_hover(x: i32, y: i32) -> Option<(&'static str, Rect)> {
    PALETTE.iter().enumerate().find_map(|(index, (_, _, _, label))| {
        let rect = palette_rect(index);
        rect.contains(x, y).then_some((*label, rect))
    })
}

/// Three-column editor: Controls + Layout tree on the left, the canvas in the
/// middle, Properties on the right. The canvas is its own child window, so a
/// design bigger than the viewport is clipped (not painted over the docks) and
/// can be scrolled without moving the editor chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct EditorLayout {
    toolbox: Rect,
    tree: Rect,
    properties: Rect,
    canvas: Rect,
}

fn editor_layout(width: i32, height: i32) -> EditorLayout {
    editor_layout_docks(width, height, true, true)
}

/// Same three columns, but a hidden dock column gives its width to the canvas.
fn editor_layout_docks(
    width: i32,
    height: i32,
    left_visible: bool,
    right_visible: bool,
) -> EditorLayout {
    let w = width.max(1);
    let h = height.max(1);
    let content_y = TOOLBAR_H + GAP;
    let bottom = h - STATUS_H - GAP;
    let left_w = if left_visible {
        LEFT_DOCK_W.min((w / 3).max(180))
    } else {
        0
    };
    let right_w = if right_visible {
        RIGHT_DOCK_W.min((w / 3).max(220))
    } else {
        0
    };
    let right_x = w - right_w - MARGIN;
    let canvas_x = MARGIN + if left_visible { left_w + GAP } else { 0 };
    let canvas_right = if right_visible { right_x - GAP } else { w - MARGIN };
    let canvas_w = (canvas_right - canvas_x).max(120);
    let column_h = (bottom - content_y).max(120);
    // The toolbox content is fixed; the layout tree takes everything else.
    let toolbox_h = TOOLBOX_H.min(column_h);
    let tree_y = content_y + toolbox_h + GAP;
    let tree_h = (bottom - tree_y).max(120);
    EditorLayout {
        toolbox: Rect {
            x: MARGIN,
            y: content_y,
            w: left_w.max(1),
            h: toolbox_h,
        },
        tree: Rect {
            x: MARGIN,
            y: tree_y,
            w: left_w.max(1),
            h: tree_h,
        },
        properties: Rect {
            x: if right_visible { right_x } else { w - MARGIN },
            y: content_y,
            w: right_w.max(1),
            h: column_h,
        },
        canvas: Rect {
            x: canvas_x,
            y: content_y + NAV_H + GAP,
            w: canvas_w,
            // Stop above the status bar: the canvas is a child window, so it
            // would cover anything the parent paints under it.
            h: (bottom - content_y - NAV_H - GAP).max(120),
        },
    }
}

/// Editor window sized to the usable desktop: the canvas gets the rest.
fn editor_window_size() -> (i32, i32) {
    let mut work = ark_win::RECT::default();
    let ok = unsafe {
        ark_win::SystemParametersInfoW(
            ark_win::SPI_GETWORKAREA,
            0,
            &mut work as *mut ark_win::RECT as *mut std::ffi::c_void,
            0,
        )
    } != 0;
    let (screen_w, screen_h) = if ok && work.right > work.left && work.bottom > work.top {
        (work.right - work.left, work.bottom - work.top)
    } else {
        (1366, 768)
    };
    (
        (screen_w - 40).min(1600).max(MIN_EDITOR_W),
        // Caption + menu are non-client: leave room so the status row is not
        // pushed under the taskbar on a 768 px screen.
        (screen_h - 130).min(900).max(MIN_EDITOR_H),
    )
}

/// Where the designer remembers the last `.arkui` it opened/edited. The user
/// profile is preferred; the exe folder is the fallback for portable copies or
/// restricted environments.
fn designer_state_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for var in ["LOCALAPPDATA", "APPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            paths.push(
                PathBuf::from(base)
                    .join("AutoRustKey")
                    .join("designer_state.ini"),
            );
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("designer_state.ini"));
        }
    }
    paths
}

fn load_last_file() -> Option<PathBuf> {
    for state in designer_state_paths() {
        let Ok(text) = std::fs::read_to_string(&state) else {
            continue;
        };
        let Some(line) = text.lines().next() else {
            continue;
        };
        let line = line.trim();
        if !line.is_empty() {
            return Some(PathBuf::from(line));
        }
    }
    None
}

fn store_last_file(path: Option<&Path>) {
    let text = path
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    for state in designer_state_paths() {
        if let Some(dir) = state.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&state, &text).is_ok() {
            return;
        }
    }
}

/// Canvas pan offset in design surface pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Scroll {
    x: i32,
    y: i32,
}

/// In-progress pointer interaction on the canvas. A press that moves becomes a
/// pan; a press that does not move becomes a click on the item under it.
struct Drag {
    start_x: i32,
    start_y: i32,
    scroll_x: i32,
    scroll_y: i32,
    moved: bool,
    click_id: Option<String>,
}

/// Size of the design surface in canvas pixels, padding included.
fn content_extent(surface: (i32, i32), zoom: f32) -> (i32, i32) {
    (
        (surface.0 as f32 * zoom).round() as i32 + CANVAS_PAD * 2,
        (surface.1 as f32 * zoom).round() as i32 + CANVAS_PAD * 2,
    )
}

fn max_scroll(surface: (i32, i32), view: Rect, zoom: f32) -> (i32, i32) {
    let (cw, ch) = content_extent(surface, zoom);
    ((cw - view.w).max(0), (ch - view.h).max(0))
}

fn clamp_scroll(scroll: Scroll, surface: (i32, i32), view: Rect, zoom: f32) -> Scroll {
    let (mx, my) = max_scroll(surface, view, zoom);
    Scroll {
        x: scroll.x.clamp(0, mx),
        y: scroll.y.clamp(0, my),
    }
}

/// Length of a scrollbar thumb: proportional to the visible fraction of the
/// content, never smaller than 24 px so it stays usable.
fn thumb_len(track_len: i32, content_len: i32, view_len: i32) -> i32 {
    if content_len <= view_len {
        return 0;
    }
    ((track_len as f32 * view_len as f32 / content_len as f32).round() as i32)
        .clamp(24, track_len.max(24))
}

/// Offset of the thumb inside its track for a given scroll position.
fn thumb_offset(track_len: i32, thumb_len: i32, max_scroll: i32, scroll: i32) -> i32 {
    let travel = (track_len - thumb_len).max(0);
    if max_scroll <= 0 || travel == 0 {
        return 0;
    }
    ((travel as f32 * scroll as f32 / max_scroll as f32).round() as i32).clamp(0, travel)
}

/// Content viewport inside the canvas window: the strips on the right and the
/// bottom are reserved for the scrollbars.
fn canvas_view(rect: Rect) -> Rect {
    Rect {
        x: 0,
        y: 0,
        w: (rect.w - SCROLLBAR_W).max(80),
        h: (rect.h - SCROLLBAR_W).max(80),
    }
}

/// In-progress drag of a scrollbar thumb.
struct BarDrag {
    vertical: bool,
    /// Distance between the pointer and the thumb's origin when the drag began.
    offset: i32,
}

enum BarPress {
    Drag(BarDrag),
    Paged,
}

/// Adds (or raises) the four scrollbar controls. They are `design_only`, so
/// their own button behaviour never fires; the canvas pointer events drive them.
fn add_scrollbar_controls(canvas: &Canvas) -> Result<(), String> {
    for (id, kind) in [
        ("sbar_v_track", ControlKind::GroupBox),
        ("sbar_v_thumb", ControlKind::Button),
        ("sbar_h_track", ControlKind::GroupBox),
        ("sbar_h_thumb", ControlKind::Button),
    ] {
        let _ = send(
            &canvas.handle,
            GuiCmd::RemoveControl { id: id.into() },
        );
        let mut control = GuiControl::new(kind, id, "", 0, 0, 1, 1).with_design_only(true);
        if id.ends_with("_track") {
            control.style.bg = Some(0xFFF3_F4F6);
            control.style.border = Some(0xFFE3_E6EA);
            control.style.border_width = Some(1);
            control.style.radius = Some(0);
        } else {
            control.style.bg = Some(0xFFC2_C8D0);
            control.style.border_width = Some(0);
            control.style.radius = Some(5);
        }
        send(
            &canvas.handle,
            GuiCmd::AddControl {
                control,
                panel: None,
            },
        )?;
    }
    Ok(())
}

fn send_bar(
    canvas: &Canvas,
    id: &str,
    rect: Rect,
    visible: bool,
) -> Result<(), String> {
    send(
        &canvas.handle,
        GuiCmd::UpdateControl {
            id: id.into(),
            update: ark_gui::ControlUpdate {
                x: Some(rect.x),
                y: Some(rect.y),
                w: Some(rect.w.max(1)),
                h: Some(rect.h.max(1)),
                visible: Some(visible),
                ..Default::default()
            },
        },
    )
}

/// Recomputes the scrollbar geometry for the current surface, zoom and scroll.
fn update_scrollbars(
    document: &Document,
    canvas: &mut Canvas,
    surface: &Surface,
) -> Result<(), String> {
    let (sw, sh) = surface_size(document, surface);
    let (content_w, content_h) = content_extent((sw, sh), canvas.zoom);
    let (mx, my) = max_scroll((sw, sh), canvas.view, canvas.zoom);
    let view = canvas.view;
    let show_v = my > 0;
    let show_h = mx > 0;

    let v_track = Rect {
        x: view.w,
        y: 0,
        w: SCROLLBAR_W,
        h: view.h,
    };
    let h_track = Rect {
        x: 0,
        y: view.h,
        w: view.w,
        h: SCROLLBAR_W,
    };
    let v_thumb = if show_v {
        let len = thumb_len(v_track.h, content_h, view.h);
        Rect {
            x: v_track.x + 2,
            y: v_track.y + thumb_offset(v_track.h, len, my, canvas.scroll.y),
            w: (v_track.w - 4).max(4),
            h: len,
        }
    } else {
        Rect::default()
    };
    let h_thumb = if show_h {
        let len = thumb_len(h_track.w, content_w, view.w);
        Rect {
            x: h_track.x + thumb_offset(h_track.w, len, mx, canvas.scroll.x),
            y: h_track.y + 2,
            w: len,
            h: (h_track.h - 4).max(4),
        }
    } else {
        Rect::default()
    };

    canvas.bar_v_track = v_track;
    canvas.bar_v_thumb = v_thumb;
    canvas.bar_h_track = h_track;
    canvas.bar_h_thumb = h_thumb;

    send_bar(canvas, "sbar_v_track", v_track, show_v)?;
    send_bar(canvas, "sbar_v_thumb", v_thumb, show_v)?;
    send_bar(canvas, "sbar_h_track", h_track, show_h)?;
    send_bar(canvas, "sbar_h_thumb", h_thumb, show_h)?;
    Ok(())
}

/// Handles a pointer press on a scrollbar. Returns `None` when the press is not
/// on a bar (the caller then selects/pans the design).
fn bar_press(
    main: &GuiHandle,
    document: &Document,
    canvas: &mut Canvas,
    selected: &str,
    x: i32,
    y: i32,
) -> Result<Option<BarPress>, String> {
    let surface = surface_for_selection(document, selected);
    let (sw, sh) = surface_size(document, &surface);
    let (mx, my) = max_scroll((sw, sh), canvas.view, canvas.zoom);
    if my > 0 && canvas.bar_v_track.contains(x, y) {
        if canvas.bar_v_thumb.contains(x, y) {
            return Ok(Some(BarPress::Drag(BarDrag {
                vertical: true,
                offset: y - canvas.bar_v_thumb.y,
            })));
        }
        let page = canvas.view.h;
        let down = y > canvas.bar_v_thumb.y;
        canvas.scroll.y = (canvas.scroll.y + if down { page } else { -page }).clamp(0, my);
        position_canvas(document, canvas, selected)?;
        update_canvas_status(main, document, selected, canvas);
        return Ok(Some(BarPress::Paged));
    }
    if mx > 0 && canvas.bar_h_track.contains(x, y) {
        if canvas.bar_h_thumb.contains(x, y) {
            return Ok(Some(BarPress::Drag(BarDrag {
                vertical: false,
                offset: x - canvas.bar_h_thumb.x,
            })));
        }
        let page = canvas.view.w;
        let right = x > canvas.bar_h_thumb.x;
        canvas.scroll.x = (canvas.scroll.x + if right { page } else { -page }).clamp(0, mx);
        position_canvas(document, canvas, selected)?;
        update_canvas_status(main, document, selected, canvas);
        return Ok(Some(BarPress::Paged));
    }
    Ok(None)
}

/// Moves the scroll position so the thumb follows the pointer.
fn bar_drag_to(
    main: &GuiHandle,
    document: &Document,
    canvas: &mut Canvas,
    selected: &str,
    drag: &BarDrag,
    x: i32,
    y: i32,
) -> Result<(), String> {
    let surface = surface_for_selection(document, selected);
    let (sw, sh) = surface_size(document, &surface);
    let (mx, my) = max_scroll((sw, sh), canvas.view, canvas.zoom);
    if drag.vertical {
        let track = canvas.bar_v_track;
        let thumb = canvas.bar_v_thumb;
        let travel = (track.h - thumb.h).max(1);
        let top = (y - drag.offset).clamp(track.y, track.y + travel);
        let ratio = (top - track.y) as f32 / travel as f32;
        canvas.scroll.y = (ratio * my as f32).round() as i32;
    } else {
        let track = canvas.bar_h_track;
        let thumb = canvas.bar_h_thumb;
        let travel = (track.w - thumb.w).max(1);
        let left = (x - drag.offset).clamp(track.x, track.x + travel);
        let ratio = (left - track.x) as f32 / travel as f32;
        canvas.scroll.x = (ratio * mx as f32).round() as i32;
    }
    position_canvas(document, canvas, selected)?;
    update_canvas_status(main, document, selected, canvas);
    Ok(())
}

fn panel_selection(id: &str) -> String {
    format!("{PANEL_SELECTION_PREFIX}{id}")
}

struct PreviewWindow {
    handle: GuiHandle,
    control_ids: Vec<String>,
    width: i32,
    height: i32,
    skin: Option<Skin>,
    /// `Some(panel)` when previewing a floating panel instead of the window.
    panel: Option<String>,
    closed: bool,
}

pub fn main() {
    if let Err(error) = run() {
        report_error(&error);
        std::process::exit(1);
    }
}

fn report_error(error: &str) {
    #[cfg(windows)]
    {
        let message: Vec<u16> = error.encode_utf16().chain(std::iter::once(0)).collect();
        let title: Vec<u16> = "AutoRustKey UI Designer"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            ark_win::MessageBoxW(std::ptr::null_mut(), message.as_ptr(), title.as_ptr(), 0x10);
        }
    }
    #[cfg(not(windows))]
    eprintln!("arkui-designer: {error}");
}

fn run() -> Result<(), String> {
    let arg_path = std::env::args().nth(1).map(PathBuf::from);
    let mut path = arg_path
        .clone()
        .unwrap_or_else(|| PathBuf::from("new.arkui"));
    // Reopen the last edited file; with no history, start from a clean document.
    let mut document = Document::default();
    let mut loaded = false;
    if let Some(arg) = &arg_path {
        if arg.exists() {
            if let Ok(source) = std::fs::read_to_string(arg) {
                if let Ok(parsed) = Document::parse(&source) {
                    document = parsed;
                    loaded = true;
                }
            }
        }
    } else if let Some(last) = load_last_file() {
        if last.exists() {
            if let Ok(source) = std::fs::read_to_string(&last) {
                if let Ok(parsed) = Document::parse(&source) {
                    path = last;
                    document = parsed;
                    loaded = true;
                }
            }
        }
    }
    document.validate()?;
    if loaded {
        store_last_file(Some(&path));
    }
    let mut saved_text = document.to_text().unwrap_or_default();
    let mut disk_backed = loaded;

    let (width, height) = editor_window_size();
    let mut layout = editor_layout(width, height);
    let (menu, menu_actions) = editor_menu();
    let main = spawn_main(&path, width, height, layout.canvas);
    // The menu is a convenience, not a requirement: if attaching it fails, the
    // three columns and the toolbar stay usable (New is also a toolbar button).
    // Aborting here used to leave the window running with a modal error behind
    // it, so the failure only surfaced when the user clicked something.
    let menu_ok = main.set_menu_bar(Some(menu));
    // Attaching the native menu shrinks the client area, but Windows does not
    // send WM_SIZE for it. Without this kick the status row and the docks stay
    // positioned for the pre-menu height (the status ends up clipped).
    unsafe { ark_win::PostMessageW(main.hwnd, 0x0005, 0, 0) };
    // The designer always starts maximized on the monitor it runs on. This
    // goes through the command channel so it is processed after the window
    // thread has shown the window (calling ShowWindow directly raced with it).
    send(
        &main,
        GuiCmd::ShowWindow {
            x: None,
            y: None,
            w: None,
            h: None,
            center: false,
            no_activate: false,
            state: 1,
        },
    )?;
    unsafe {
        let style = ark_win::GetWindowLongPtrW(main.hwnd, ark_win::GWL_STYLE) as u32;
        ark_win::SetWindowLongPtrW(
            main.hwnd,
            ark_win::GWL_STYLE,
            (style | ark_win::WS_CLIPCHILDREN) as isize,
        );
    }
    let toolbox = spawn_toolbox(main.hwnd, layout.toolbox);
    let tree = spawn_layout_tree(main.hwnd, layout.tree);
    let properties = spawn_properties(main.hwnd, layout.properties);
    let canvas_handle = spawn_canvas(main.hwnd, layout.canvas);
    let mut canvas = Canvas::new(canvas_handle, canvas_view(layout.canvas));
    add_scrollbar_controls(&canvas)?;
    let mut drag: Option<Drag> = None;
    let mut bar_drag: Option<BarDrag> = None;
    let mut previews: Vec<PreviewWindow> = Vec::new();
    let mut selected = document.root.id.clone();
    let mut tree_nodes = HashMap::new();
    let mut designer_skin: Option<Skin> = None;
    refresh_document(
        &document,
        &main,
        &toolbox,
        &tree,
        &properties,
        &mut previews,
        &mut canvas,
        &mut tree_nodes,
        &selected,
    )?;
    set_text(
        &main,
        "status",
        if menu_ok {
            "Ready"
        } else {
            "Menu bar unavailable — use the toolbar buttons"
        },
    );

    'editor: loop {
        let mut received_event = false;

        while let Ok(event) = main.event_rx.try_recv() {
            received_event = true;
            let action = if event.event == "menuselect" {
                menu_actions.get(&event.control_id).copied()
            } else if event.event == "click" {
                Some(match event.control_id.as_str() {
                    "new" => "new",
                    "open" => "open",
                    "save" => "save",
                    "show_toolbox" => "toolbox",
                    "show_tree" => "tree",
                    "show_properties" => "properties",
                    "preview" => "preview",
                    "pan_left" => "pan_left",
                    "pan_right" => "pan_right",
                    "pan_up" => "pan_up",
                    "pan_down" => "pan_down",
                    "pan_center" => "pan_center",
                    "zoom_out" => "zoom_out",
                    "zoom_in" => "zoom_in",
                    "export" => "export",
                    id if id.starts_with("pal_") => "palette",
                    _ => "",
                })
            } else {
                None
            };
            match event.event {
                "close" | "closequery" => {
                    if confirm_unsaved(
                        &main,
                        &document,
                        &mut path,
                        &mut saved_text,
                        &mut disk_backed,
                    ) {
                        main.close();
                        break 'editor;
                    }
                }
                "size" => {
                    layout = editor_layout(event.width, event.height);
                    relayout_editor(&toolbox, &tree, &properties, &mut canvas, layout)?;
                    place_status_bar(&main, event.height)?;
                    PROP_VIEW_H.store(layout.properties.h, Ordering::Relaxed);
                    layout_property_panel(
                        &properties,
                        &visible_property_fields(&document, &selected),
                    )?;
                    let surface = surface_for_selection(&document, &selected);
                    canvas.scroll = clamp_scroll(
                        canvas.scroll,
                        surface_size(&document, &surface),
                        canvas.view,
                        canvas.zoom,
                    );
                    position_canvas(&document, &mut canvas, &selected)?;
                }
                "key" if event.key == ark_win::VK_DELETE => {
                    delete_selected_action(
                        &mut document,
                        &main,
                        &toolbox,
                        &tree,
                        &properties,
                        &mut previews,
                        &mut canvas,
                        &mut tree_nodes,
                        &mut selected,
                    )?;
                }
                "pointermove" => {
                    update_palette_tip(&main, event.x, event.y)?;
                }
                "click" if event.control_id == "prop_picture_browse" => {
                    let current = query_text(&properties, "prop_text")?;
                    match browse_image_file(&current, "Picture image") {
                        Ok(Some(path)) => {
                            set_text(&properties, "prop_text", &path);
                            set_text(&main, "status", "Picture selected; Apply properties to save");
                        }
                        Ok(None) => {}
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                "click" if event.control_id == "prop_icon_browse" => {
                    let current = query_text(&properties, "prop_icon")?;
                    match browse_image_file(&current, "Button icon") {
                        Ok(Some(path)) => {
                            set_text(&properties, "prop_icon", &path);
                            set_text(&main, "status", "Icon selected; Apply properties to save");
                        }
                        Ok(None) => {}
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                _ if action == Some("exit") => {
                    if !confirm_unsaved(
                        &main,
                        &document,
                        &mut path,
                        &mut saved_text,
                        &mut disk_backed,
                    ) {
                        continue;
                    }
                    break 'editor;
                }
                _ if action == Some("new") => {
                    if !confirm_unsaved(
                        &main,
                        &document,
                        &mut path,
                        &mut saved_text,
                        &mut disk_backed,
                    ) {
                        continue;
                    }
                    document = Document::default();
                    path = PathBuf::from("new.arkui");
                    saved_text = document.to_text().unwrap_or_default();
                    disk_backed = false;
                    selected = document.root.id.clone();
                    canvas.scroll = Scroll::default();
                    canvas.zoom = 1.0;
                    canvas.clear();
                    set_text(&main, "filename", "new.arkui");
                    store_last_file(None);
                    refresh_document(
                        &document,
                        &main,
                        &toolbox,
                        &tree,
                        &properties,
                        &mut previews,
                        &mut canvas,
                        &mut tree_nodes,
                        &selected,
                    )?;
                    set_text(&main, "status", "New document");
                }
                _ if action == Some("open") => {
                    if !confirm_unsaved(
                        &main,
                        &document,
                        &mut path,
                        &mut saved_text,
                        &mut disk_backed,
                    ) {
                        continue;
                    }
                    match open_document_dialog(&path) {
                        Ok(Some((opened, opened_path))) => {
                            document = opened;
                            path = opened_path;
                            saved_text = document.to_text().unwrap_or_default();
                            disk_backed = true;
                            selected = document.root.id.clone();
                            canvas.scroll = Scroll::default();
                            canvas.zoom = 1.0;
                            canvas.clear();
                            set_text(&main, "filename", &path.to_string_lossy());
                            store_last_file(Some(&path));
                            refresh_document(
                                &document,
                                &main,
                                &toolbox,
                                &tree,
                                &properties,
                                &mut previews,
                                &mut canvas,
                                &mut tree_nodes,
                                &selected,
                            )?;
                            set_text(&main, "status", &format!("Opened {}", path.display()));
                        }
                        Ok(None) => {}
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                _ if action == Some("save") => match save_document(&document, &main) {
                    Ok(saved_path) => {
                        path = saved_path;
                        saved_text = document.to_text().unwrap_or_default();
                        disk_backed = true;
                        store_last_file(Some(&path));
                        set_text(&main, "status", &format!("Saved {}", path.display()));
                    }
                    Err(error) => set_text(&main, "status", &error),
                },
                _ if action == Some("save_as") => match save_document_as(&document, &path, &main) {
                    Ok(Some(saved_path)) => {
                        path = saved_path;
                        saved_text = document.to_text().unwrap_or_default();
                        disk_backed = true;
                        store_last_file(Some(&path));
                        set_text(&main, "status", &format!("Saved {}", path.display()));
                    }
                    Ok(None) => {}
                    Err(error) => set_text(&main, "status", &error),
                },
                _ if action == Some("open_skin") => match open_skin_dialog(&path) {
                    Ok(Some((skin, skin_path))) => {
                        if skin.rules.is_empty() {
                            set_text(
                                &main,
                                "status",
                                &format!("No skin rules found in {}", skin_path.display()),
                            );
                        } else {
                            // Skin the design on the canvas; the editor chrome keeps its own look.
                            send(&canvas.handle, GuiCmd::LoadSkin { skin: skin.clone() })?;
                            designer_skin = Some(skin.clone());
                            for preview in &mut previews {
                                preview.skin = designer_skin.clone();
                                send(&preview.handle, GuiCmd::LoadSkin { skin: skin.clone() })?;
                            }
                            set_text(&main, "status", &format!("Loaded {}", skin_path.display()));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => set_text(&main, "status", &error),
                },
                _ if action == Some("toolbox") => show_tool_window(&toolbox)?,
                _ if action == Some("tree") => show_tool_window(&tree)?,
                _ if action == Some("properties") => show_tool_window(&properties)?,
                _ if action == Some("preview") => {
                    let panel = match surface_for_selection(&document, &selected) {
                        Surface::Panel(id) => Some(id),
                        Surface::Window => None,
                    };
                    match open_preview(&document, designer_skin.as_ref(), panel) {
                        Ok(preview) => {
                            let panel_preview = preview.panel.is_some();
                            previews.push(preview);
                            set_text(
                                &main,
                                "status",
                                if panel_preview {
                                    "Panel preview opened"
                                } else {
                                    "Preview opened"
                                },
                            );
                        }
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                _ if action == Some("palette") => {
                    let kind = PALETTE
                        .iter()
                        .find(|(id, _, _, _)| *id == event.control_id.as_str())
                        .map(|(_, _, kind, _)| *kind);
                    if let Some(kind) = kind {
                        let mode =
                            InsertMode::from_label(&query_text(&toolbox, "insert_mode")?);
                        match add_control_at(&mut document, kind, Some(&selected), mode) {
                            Ok(id) => {
                                selected = id;
                                refresh_document(
                                    &document,
                                    &main,
                                    &toolbox,
                                    &tree,
                                    &properties,
                                    &mut previews,
                                    &mut canvas,
                                    &mut tree_nodes,
                                    &selected,
                                )?;
                                set_text(
                                    &main,
                                    "status",
                                    &format!("Added {kind} {}", mode.label()),
                                );
                            }
                            Err(error) => set_text(&main, "status", &error),
                        }
                    }
                }
                _ if action == Some("export") => {
                    let (text, ids, handlers) = export_ark_skeleton(&document, &path);
                    match ark_win::clipboard_set(&text) {
                        Ok(()) => set_text(
                            &main,
                            "status",
                            &format!(
                                "Exported skeleton: {ids} handles, {handlers} handlers"
                            ),
                        ),
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                _ if action == Some("pan_left") => {
                    pan_canvas(&main, &document, &mut canvas, &selected, -SCROLL_STEP, 0)?
                }
                _ if action == Some("pan_right") => {
                    pan_canvas(&main, &document, &mut canvas, &selected, SCROLL_STEP, 0)?
                }
                _ if action == Some("pan_up") => {
                    pan_canvas(&main, &document, &mut canvas, &selected, 0, -SCROLL_STEP)?
                }
                _ if action == Some("pan_down") => {
                    pan_canvas(&main, &document, &mut canvas, &selected, 0, SCROLL_STEP)?
                }
                _ if action == Some("pan_center") => {
                    canvas.scroll = Scroll::default();
                    position_canvas(&document, &mut canvas, &selected)?;
                    update_canvas_status(&main, &document, &selected, &canvas);
                }
                _ if action == Some("zoom_out") => {
                    let target = canvas.zoom - ZOOM_STEP;
                    set_zoom(&main, &document, &mut canvas, &selected, target)?;
                }
                _ if action == Some("zoom_in") => {
                    let target = canvas.zoom + ZOOM_STEP;
                    set_zoom(&main, &document, &mut canvas, &selected, target)?;
                }
                _ => {}
            }
        }

        while let Ok(event) = canvas.handle.event_rx.try_recv() {
            received_event = true;
            match event.event {
                "key" if event.key == ark_win::VK_DELETE => {
                    delete_selected_action(
                        &mut document,
                        &main,
                        &toolbox,
                        &tree,
                        &properties,
                        &mut previews,
                        &mut canvas,
                        &mut tree_nodes,
                        &mut selected,
                    )?;
                }
                "pointerdown" => {
                    drag = None;
                    if let Some(press) =
                        bar_press(&main, &document, &mut canvas, &selected, event.x, event.y)?
                    {
                        if let BarPress::Drag(state) = press {
                            bar_drag = Some(state);
                        }
                        continue;
                    }
                    let surface = surface_for_selection(&document, &selected);
                    let root_id = surface_root(&document, &surface)?.id.clone();
                    let hit = hit_test(&document, event.x, event.y, &selected, &canvas)?;
                    if let Some(id) = hit.clone().filter(|id| id != &root_id) {
                        selected = id;
                        drag = None;
                        select_node(
                            &document,
                            &main,
                            &mut canvas,
                            &properties,
                            &tree,
                            &tree_nodes,
                            &selected,
                        )?;
                    } else {
                        // The root container covers the whole surface: dragging
                        // it pans the viewport, clicking it selects it.
                        drag = Some(Drag {
                            start_x: event.x,
                            start_y: event.y,
                            scroll_x: canvas.scroll.x,
                            scroll_y: canvas.scroll.y,
                            moved: false,
                            click_id: hit,
                        });
                    }
                }
                "pointermove" => {
                    if let Some(state) = bar_drag.as_ref() {
                        bar_drag_to(
                            &main,
                            &document,
                            &mut canvas,
                            &selected,
                            state,
                            event.x,
                            event.y,
                        )?;
                    } else if let Some(mut state) = drag.take() {
                        let dx = event.x - state.start_x;
                        let dy = event.y - state.start_y;
                        if dx.abs() > 2 || dy.abs() > 2 {
                            state.moved = true;
                        }
                        if state.moved {
                            let surface = surface_for_selection(&document, &selected);
                            let size = surface_size(&document, &surface);
                            let next = clamp_scroll(
                                Scroll {
                                    x: state.scroll_x - dx,
                                    y: state.scroll_y - dy,
                                },
                                size,
                                canvas.view,
                                canvas.zoom,
                            );
                            if next != canvas.scroll {
                                canvas.scroll = next;
                                position_canvas(&document, &mut canvas, &selected)?;
                                update_canvas_status(&main, &document, &selected, &canvas);
                            }
                        }
                        drag = Some(state);
                    }
                }
                "pointerup" => {
                    bar_drag = None;
                    if let Some(state) = drag.take() {
                        if !state.moved {
                            if let Some(id) = state.click_id {
                                selected = id;
                                select_node(
                                    &document,
                                    &main,
                                    &mut canvas,
                                    &properties,
                                    &tree,
                                    &tree_nodes,
                                    &selected,
                                )?;
                            }
                        }
                    }
                }
                "pointerwheel" => {
                    // Ctrl+wheel zooms; otherwise the wheel scrolls (Shift for
                    // horizontal), which is the closest thing to a native
                    // scrolling canvas.
                    let direction = if event.delta > 0 {
                        1.0
                    } else if event.delta < 0 {
                        -1.0
                    } else {
                        0.0
                    };
                    if ark_win::ctrl_down() {
                        let target = canvas.zoom + ZOOM_STEP * direction;
                        set_zoom(&main, &document, &mut canvas, &selected, target)?;
                    } else {
                        let step = (60.0 * direction) as i32;
                        let (dx, dy) = if ark_win::shift_down() {
                            (-step, 0)
                        } else {
                            (0, -step)
                        };
                        pan_canvas(&main, &document, &mut canvas, &selected, dx, dy)?;
                    }
                }
                "click" if event.control_id.starts_with("canvas_") => {
                    let id = event.control_id.trim_start_matches("canvas_");
                    if node_exists(&document, id) {
                        selected = id.to_string();
                        select_node(
                            &document,
                            &main,
                            &mut canvas,
                            &properties,
                            &tree,
                            &tree_nodes,
                            &selected,
                        )?;
                    }
                }
                _ => {}
            }
        }

        while let Ok(event) = toolbox.event_rx.try_recv() {
            received_event = true;
            match event.event {
                "close" => {}
                "click" if event.control_id == "add_control" => {
                    let choice = query_text(&toolbox, "control_type")?;
                    let mode = InsertMode::from_label(&query_text(&toolbox, "insert_mode")?);
                    let kind = ADD_TYPES
                        .iter()
                        .find(|(label, _)| *label == choice)
                        .map(|(_, kind)| *kind)
                        .unwrap_or("button");
                    match add_control_at(&mut document, kind, Some(&selected), mode) {
                        Ok(id) => {
                            selected = id;
                            refresh_document(
                                &document,
                                &main,
                                &toolbox,
                                &tree,
                                &properties,
                                &mut previews,
                                &mut canvas,
                                &mut tree_nodes,
                                &selected,
                            )?;
                            set_text(
                                &main,
                                "status",
                                &format!("Added {kind} {}", mode.label()),
                            );
                        }
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                "click" if event.control_id == "add_vstack" => {
                    if let Err(error) = add_layout_container(
                        &mut document,
                        &main,
                        &toolbox,
                        &tree,
                        &properties,
                        &mut previews,
                        &mut canvas,
                        &mut tree_nodes,
                        &mut selected,
                        Orientation::Vertical,
                    ) {
                        set_text(&main, "status", &error);
                    }
                }
                "click" if event.control_id == "add_hstack" => {
                    if let Err(error) = add_layout_container(
                        &mut document,
                        &main,
                        &toolbox,
                        &tree,
                        &properties,
                        &mut previews,
                        &mut canvas,
                        &mut tree_nodes,
                        &mut selected,
                        Orientation::Horizontal,
                    ) {
                        set_text(&main, "status", &error);
                    }
                }
                "click" if event.control_id == "add_grid" => {
                    let id = add_container(
                        &mut document,
                        Some(&selected),
                        ContainerLayout::Grid {
                            rows: 2,
                            columns: 2,
                        },
                    )?;
                    selected = id;
                    refresh_document(
                        &document,
                        &main,
                        &toolbox,
                        &tree,
                        &properties,
                        &mut previews,
                        &mut canvas,
                        &mut tree_nodes,
                        &selected,
                    )?;
                }
                "click" if event.control_id == "add_panel" => {
                    let id = unique_panel_id(&document);
                    document.panels.push(PanelSpec::new(&id));
                    document.version = 3;
                    selected = panel_selection(&id);
                    refresh_document(
                        &document,
                        &main,
                        &toolbox,
                        &tree,
                        &properties,
                        &mut previews,
                        &mut canvas,
                        &mut tree_nodes,
                        &selected,
                    )?;
                    set_text(&main, "status", &format!("Added panel {id}"));
                }
                "click" if event.control_id == "delete_selected" => {
                    delete_selected_action(
                        &mut document,
                        &main,
                        &toolbox,
                        &tree,
                        &properties,
                        &mut previews,
                        &mut canvas,
                        &mut tree_nodes,
                        &mut selected,
                    )?;
                }
                "click" if event.control_id == "close_dock" => {
                    hide_tool_window(&toolbox)?;
                }
                "itemselect" => {}
                _ => {}
            }
        }

        while let Ok(event) = tree.event_rx.try_recv() {
            received_event = true;
            if event.event == "click" && event.control_id == "close_dock" {
                hide_tool_window(&tree)?;
            } else if event.event == "key" && event.key == ark_win::VK_DELETE {
                delete_selected_action(
                    &mut document,
                    &main,
                    &toolbox,
                    &tree,
                    &properties,
                    &mut previews,
                    &mut canvas,
                    &mut tree_nodes,
                    &mut selected,
                )?;
            } else if event.event == "itemselect" {
                let selected_node =
                    tree_action(&tree, "layout_tree", TreeAction::GetSelected)?.as_number();
                if let Some(id) = tree_nodes.get(&selected_node) {
                    selected = id.clone();
                    select_node(
                        &document,
                        &main,
                        &mut canvas,
                        &properties,
                        &tree,
                        &tree_nodes,
                        &selected,
                    )?;
                }
            }
        }

        while let Ok(event) = properties.event_rx.try_recv() {
            received_event = true;
            match event.event {
                "close" => {}
                "click" if event.control_id == "close_dock" => {
                    hide_tool_window(&properties)?;
                }
                "pointerwheel" => {
                    let fields = visible_property_fields(&document, &selected);
                    scroll_properties(&properties, &fields, event.delta)?;
                }
                "click" if event.control_id == "prop_picture_browse" => {
                    let current = query_text(&properties, "prop_text")?;
                    match browse_image_file(&current, "Picture image") {
                        Ok(Some(path)) => {
                            set_text(&properties, "prop_text", &path);
                            set_text(&main, "status", "Picture selected; Apply properties to save");
                        }
                        Ok(None) => {}
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                "click" if event.control_id == "prop_icon_browse" => {
                    let current = query_text(&properties, "prop_icon")?;
                    match browse_image_file(&current, "Button icon") {
                        Ok(Some(path)) => {
                            set_text(&properties, "prop_icon", &path);
                            set_text(&main, "status", "Icon selected; Apply properties to save");
                        }
                        Ok(None) => {}
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                "click" if event.control_id == "prop_edit_sidebar" => {
                    match edit_sidebar_items(main.hwnd, &document, &selected) {
                        Ok(Some(items)) => {
                            if let Some(Node::Control(control)) =
                                find_node_mut(&mut document.root, &selected)
                            {
                                control.sidebar_items = items.clone();
                            } else {
                                for panel in &mut document.panels {
                                    if let Some(Node::Control(control)) =
                                        find_node_mut(&mut panel.root, &selected)
                                    {
                                        control.sidebar_items = items.clone();
                                    }
                                }
                            }
                            refresh_document(
                                &document,
                                &main,
                                &toolbox,
                                &tree,
                                &properties,
                                &mut previews,
                                &mut canvas,
                                &mut tree_nodes,
                                &selected,
                            )?;
                            set_text(&main, "status", "Sidebar items applied");
                        }
                        Ok(None) => {}
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                "click" if event.control_id == "apply_properties" => {
                    match apply_properties(&document, &properties, &selected) {
                        Ok((updated, next_selected)) => {
                            document = updated;
                            selected = next_selected;
                            refresh_document(
                                &document,
                                &main,
                                &toolbox,
                                &tree,
                                &properties,
                                &mut previews,
                                &mut canvas,
                                &mut tree_nodes,
                                &selected,
                            )?;
                            set_text(&main, "status", "Properties applied");
                        }
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                _ => {}
            }
        }

        for preview in &mut previews {
            while let Ok(event) = preview.handle.event_rx.try_recv() {
                received_event = true;
                if event.event == "close" {
                    preview.closed = true;
                } else if event.event == "size" {
                    preview.width = event.width.max(1);
                    preview.height = event.height.max(1);
                    if let Err(error) = resize_preview(&document, preview) {
                        set_text(&main, "status", &error);
                    }
                }
            }
        }
        previews.retain(|preview| !preview.closed);

        if !received_event {
            thread::sleep(Duration::from_millis(10));
        }
    }

    for preview in previews {
        preview.handle.close();
    }
    toolbox.close();
    tree.close();
    properties.close();
    Ok(())
}

fn editor_menu() -> (MenuModel, HashMap<String, &'static str>) {
    let mut actions = HashMap::new();
    let mut file = MenuModel::new();
    let id = file.add("New", MenuKind::Command);
    actions.insert(id.to_string(), "new");
    file.add("", MenuKind::Separator);
    for (label, action) in [
        ("Open...", "open"),
        ("Save", "save"),
        ("Save as...", "save_as"),
        ("Load skin...", "open_skin"),
    ] {
        let id = file.add(label, MenuKind::Command);
        actions.insert(id.to_string(), action);
    }
    file.add("", MenuKind::Separator);
    let id = file.add("Exit", MenuKind::Command);
    actions.insert(id.to_string(), "exit");

    let mut windows = MenuModel::new();
    for (label, action) in [
        ("Show controls", "toolbox"),
        ("Show layout tree", "tree"),
        ("Show properties", "properties"),
    ] {
        let id = windows.add(label, MenuKind::Command);
        actions.insert(id.to_string(), action);
    }

    let mut menu = MenuModel::new();
    menu.add("File", MenuKind::Sub(Box::new(file)));
    menu.add("Window", MenuKind::Sub(Box::new(windows)));
    (menu, actions)
}

fn spawn_main(path: &Path, width: i32, height: i32, canvas: Rect) -> GuiHandle {
    let mut window = GuiWindow::new("AutoRustKey UI Designer", width, height);
    window.theme = chrome_theme();
    window.skin = chrome_skin(true);
    // Native caption: ARK's own title bar is painted *inside* the client area,
    // while child windows (the docks and the canvas) are positioned in raw
    // client coordinates. Mixing both shifted the canvas 32 px up over the
    // navigation strip. With the native caption there is a single origin.
    window.native_title_bar = true;
    window.confirm_close = true;
    window.min_w = MIN_EDITOR_W;
    window.min_h = MIN_EDITOR_H;
    let horizontal = ark_gui::ANCHOR_LEFT | ark_gui::ANCHOR_RIGHT;
    let right = ark_gui::ANCHOR_TOP | ark_gui::ANCHOR_RIGHT;

    // Backgrounds first so everything else paints on top of them. The window
    // background is the divider colour; the 1 px gaps between strips and docks
    // read as hairlines.
    let mut strip = GuiControl::label("toolbar_bg", "", 0, 0, width, TOOLBAR_H)
        .with_class("strip");
    strip.anchor = horizontal;
    window.add_control(strip);
    let nav_y = TOOLBAR_H + GAP;
    let mut nav = GuiControl::label("nav_bg", "", canvas.x, nav_y, canvas.w, NAV_H)
        .with_class("strip");
    nav.anchor = horizontal;
    window.add_control(nav);
    let mut status_bg =
        GuiControl::label("status_bg", "", 0, height - STATUS_H, width, STATUS_H)
            .with_class("statusbar");
    status_bg.anchor = horizontal | ark_gui::ANCHOR_BOTTOM;
    window.add_control(status_bg);

    // Left: file group | insert palette.
    let mut x = 8;
    for (id, label, button_w) in TOOLBAR_BUTTONS {
        window.add_control(
            GuiControl::button(id, label, x, TOOLBAR_BTN_Y, *button_w, TOOLBAR_BTN_H)
                .with_class("ghost"),
        );
        x += *button_w + TOOLBAR_BTN_GAP;
    }
    window.add_control(toolbar_separator("sep_file", toolbar_end() + 7, ark_gui::ANCHOR_DEFAULT));
    // Compact control palette: click adds to the selected container, hover
    // shows the control name in the `palette_tip` label.
    for (index, (id, _glyph, _, _)) in PALETTE.iter().enumerate() {
        let rect = palette_rect(index);
        let mut button = GuiControl::button(id, "", rect.x, rect.y, rect.w, rect.h)
            .with_image_bytes(PALETTE_ICONS[index]);
        button.icon_size = 16;
        button.style.padding = Some(5);
        button.class = Some("palette".into());
        window.add_control(button);
    }
    window.add_control(toolbar_separator("sep_palette", palette_end() + 6, ark_gui::ANCHOR_DEFAULT));

    // Right: Export, Preview | dock toggles, laid out from the right edge.
    let mut right_x = width - 8;
    for (id, label, button_w, class) in TOOLBAR_RIGHT {
        if *class == "sep" {
            right_x -= 8;
            window.add_control(toolbar_separator("sep_docks", right_x, right));
            right_x -= 9;
            continue;
        }
        right_x -= button_w;
        let mut button =
            GuiControl::button(id, label, right_x, TOOLBAR_BTN_Y, *button_w, TOOLBAR_BTN_H)
                .with_class(class);
        button.anchor = right;
        window.add_control(button);
        right_x -= TOOLBAR_BTN_GAP;
    }

    // Middle: the document path, stretching between both groups.
    let path_x = palette_end() + 16;
    let mut filename = GuiControl::edit(
        "filename",
        &path.to_string_lossy(),
        path_x,
        TOOLBAR_BTN_Y,
        (right_x - 8 - path_x).max(120),
        TOOLBAR_BTN_H,
    )
    .with_class("path");
    filename.anchor = horizontal;
    window.add_control(filename);

    window.pointer_events = true;

    // Canvas toolbar: zoom group, view group, then the surface summary.
    let button_y = nav_y + 4;
    for (id, label, offset, w, class) in [
        ("zoom_out", "−", 8, 26, "ghost"),
        ("zoom_in", "+", 90, 26, "ghost"),
        ("pan_center", "Reset view", 124, 88, "ghost"),
        ("pan_left", "←", 220, 26, "ghost"),
        ("pan_right", "→", 248, 26, "ghost"),
        ("pan_up", "↑", 276, 26, "ghost"),
        ("pan_down", "↓", 304, 26, "ghost"),
    ] {
        window.add_control(
            GuiControl::button(id, label, canvas.x + offset, button_y, w, 24).with_class(class),
        );
    }
    let mut zoom = GuiControl::label("zoom_label", "100%", canvas.x + 36, button_y, 52, 24)
        .with_class("zoom");
    zoom.style.align = Some(HAlign::Center);
    window.add_control(zoom);
    let mut canvas_status = GuiControl::label(
        "canvas_status",
        "",
        canvas.x + 336,
        button_y,
        (canvas.w - 344).max(120),
        24,
    )
    .with_class("muted");
    canvas_status.style.align = Some(HAlign::Right);
    canvas_status.anchor = horizontal;
    window.add_control(canvas_status);

    let mut status = GuiControl::label(
        "status",
        "Ready",
        12,
        height - STATUS_H,
        width - 24,
        STATUS_H,
    )
    .with_class("status");
    status.anchor = horizontal | ark_gui::ANCHOR_BOTTOM;
    window.add_control(status);
    // Last, so it paints over the canvas toolbar it hovers.
    let mut tip = GuiControl::label("palette_tip", "", palette_start(), TOOLBAR_H + 2, 10, 22)
        .with_class("tip");
    tip.visible = false;
    window.add_control(tip);
    ark_gui::spawn(window)
}

/// Pins the status bar to the bottom edge. Anchors are not enough: attaching
/// the native menu shrinks the client area without a real WM_SIZE, so the
/// anchored y would be off by the menu height.
fn place_status_bar(main: &GuiHandle, height: i32) -> Result<(), String> {
    for id in ["status_bg", "status"] {
        send(
            main,
            GuiCmd::UpdateControl {
                id: id.into(),
                update: ark_gui::ControlUpdate {
                    y: Some(height - STATUS_H),
                    ..Default::default()
                },
            },
        )?;
    }
    Ok(())
}

/// Vertical hairline between toolbar groups.
fn toolbar_separator(id: &str, x: i32, anchor: u8) -> GuiControl {
    let mut line = GuiControl::label(id, "", x, 10, 1, TOOLBAR_H - 20).with_class("rule");
    line.anchor = anchor;
    line
}

/// Light, neutral chrome for the editor itself (toolbar, docks, status bar).
/// The canvas keeps `designer_theme`, so the design is drawn the way the
/// runtime draws it.
fn chrome_theme() -> Theme {
    let mut theme = designer_theme();
    theme.bg = 0xFFFF_FFFF;
    theme.bg_end = 0xFFFF_FFFF;
    theme.fg = 0xFF1F_2328;
    theme.muted = 0xFF6B_7280;
    theme.accent = 0xFF25_63EB;
    theme.accent_fg = 0xFFFF_FFFF;
    theme.panel = 0xFFFF_FFFF;
    theme.panel_hover = 0xFFF3_F4F6;
    theme.panel_pressed = 0xFFE5_E7EB;
    theme.input = 0xFFFF_FFFF;
    theme.border = 0xFFD5_D9DF;
    theme.border_width = 1;
    theme.border_radius = 6;
    theme.shadow = 0;
    theme.shadow_blur = 0;
    theme.shadow_dy = 0;
    theme.font_size = 13;
    theme.font_family = "Segoe UI";
    theme
}

/// Skin of the editor chrome. `main` adds the divider-coloured background of
/// the main window (the hairlines between panes); the docks are white.
fn chrome_skin(main: bool) -> Skin {
    let background = if main { "#DDE1E6" } else { "#FFFFFF" };
    Skin::parse(&format!("{CHROME_SKIN}\nwindow {{ background: {background}; }}\n"))
}

const CHROME_SKIN: &str = r#"
text { color: #1F2328; }
text.strip { background: #FFFFFF; border-width: 0; radius: 0; shadow: 0; }
text.statusbar { background: #F7F8FA; border-width: 0; radius: 0; shadow: 0; }
text.rule { background: #E3E6EA; border-width: 0; radius: 0; shadow: 0; }
text.dock_title { color: #57606A; font-size: 11; font-weight: bold; }
text.section { color: #6B7280; font-size: 11; font-weight: bold; }
text.prop { color: #57606A; font-size: 12; }
text.muted { color: #6B7280; font-size: 12; }
text.status { color: #4B5563; font-size: 12; }
text.zoom { color: #1F2328; font-size: 12; }
text.tip { background: #1F2328; color: #FFFFFF; font-size: 12; radius: 4; border-width: 0; padding: 6; }

button { background: #FFFFFF; color: #1F2328; border-color: #D0D5DC; border-width: 1; radius: 6; shadow: 0; padding: 4; }
button:hover { background: #F3F4F6; border-color: #C3C9D1; }
button:pressed { background: #E5E7EB; }
button.ghost { background: #FFFFFF; border-width: 0; color: #24292F; }
button.ghost:hover { background: #EEF0F3; }
button.ghost:pressed { background: #E1E4E8; }
button.palette { background: #FFFFFF; border-width: 0; }
button.palette:hover { background: #EAF1FE; }
button.palette:pressed { background: #D6E4FD; }
button.dock_close { background: #FFFFFF; border-width: 0; color: #8C959F; font-size: 15; radius: 4; padding: 0; }
button.dock_close:hover { background: #EEF0F3; color: #1F2328; }
button.primary { background: #2563EB; border-color: #2563EB; color: #FFFFFF; font-weight: bold; }
button.primary:hover { background: #1D4ED8; border-color: #1D4ED8; }
button.primary:pressed { background: #1E40AF; border-color: #1E40AF; }
button.danger { background: #FFFFFF; border-color: #F1C4C4; color: #C62828; }
button.danger:hover { background: #FEF2F2; border-color: #E9A3A3; }
button.danger:pressed { background: #FDE2E2; }

edit { background: #FFFFFF; color: #1F2328; border-color: #D0D5DC; border-width: 1; radius: 4; shadow: 0; padding: 6; }
edit:hover { border-color: #AEB6C0; }
edit:focus { border-color: #2563EB; focus-ring: #332563EB; }
edit.path { background: #F3F4F6; border-color: #F3F4F6; color: #3D444D; radius: 6; padding: 10; }
edit.path:hover { border-color: #D0D5DC; }
edit.path:focus { background: #FFFFFF; border-color: #2563EB; }
dropdownlist { background: #FFFFFF; color: #1F2328; border-color: #D0D5DC; border-width: 1; radius: 4; shadow: 0; padding: 6; }
dropdownlist:hover { border-color: #AEB6C0; }
dropdownlist:focus { border-color: #2563EB; }

treeview { background: #FFFFFF; color: #1F2328; border-width: 0; radius: 0; shadow: 0; accent-color: #2563EB;
    scrollbar-track: #FFFFFF; scrollbar-thumb: #C9CED6; scrollbar-arrow: #8C959F; }
"#;

/// The canvas is a child window: it clips the design surface, keeps the design
/// grid and the selection outline inside its own client area, and can be
/// scrolled without touching the editor chrome.
fn spawn_canvas(parent: HWND, view: Rect) -> GuiHandle {
    let mut window = GuiWindow::new_child("Canvas", view.w, view.h, parent, view.x, view.y);
    window.theme = designer_theme();
    window.caption = false;
    window.native_title_bar = false;
    window.tool_window = true;
    window.pointer_events = true;
    ark_gui::spawn(window)
}

/// Move and resize the four child windows that make the three-column editor.
fn relayout_editor(
    toolbox: &GuiHandle,
    tree: &GuiHandle,
    properties: &GuiHandle,
    canvas: &mut Canvas,
    layout: EditorLayout,
) -> Result<(), String> {
    for (handle, rect) in [
        (toolbox, layout.toolbox),
        (tree, layout.tree),
        (properties, layout.properties),
        (&canvas.handle, layout.canvas),
    ] {
        send(
            handle,
            GuiCmd::MoveWindow {
                x: Some(rect.x),
                y: Some(rect.y),
                w: Some(rect.w),
                h: Some(rect.h),
            },
        )?;
    }
    canvas.view = canvas_view(layout.canvas);
    Ok(())
}

/// Docked child window: a flat title strip, no frame and no title bar, so it
/// reads as a pane of the editor instead of another floating window.
fn docked_window(title: &str, rect: Rect, parent: HWND) -> GuiWindow {
    let mut window = GuiWindow::new_child(title, rect.w, rect.h, parent, rect.x, rect.y);
    window.theme = chrome_theme();
    window.skin = chrome_skin(false);
    window.caption = false;
    window.native_title_bar = false;
    window.tool_window = true;
    let horizontal = ark_gui::ANCHOR_LEFT | ark_gui::ANCHOR_RIGHT;
    let mut heading = GuiControl::label(
        "dock_heading",
        &title.to_uppercase(),
        12,
        0,
        (rect.w - 48).max(60),
        DOCK_HEAD_H,
    )
    .with_class("dock_title");
    heading.anchor = horizontal;
    window.add_control(heading);
    let mut rule = GuiControl::label("dock_rule", "", 0, DOCK_HEAD_H, rect.w, 1).with_class("rule");
    rule.anchor = horizontal;
    window.add_control(rule);
    // Closing a dock only hides it; the toolbar buttons show it again.
    let mut close = GuiControl::button("close_dock", "×", rect.w - 30, 5, 22, 22);
    close.class = Some("dock_close".into());
    close.anchor = ark_gui::ANCHOR_TOP | ark_gui::ANCHOR_RIGHT;
    window.add_control(close);
    window
}

fn spawn_toolbox(parent: HWND, rect: Rect) -> GuiHandle {
    let mut window = docked_window("Controls", rect, parent);
    let x = 12;
    let w = (rect.w - 2 * x).max(120);
    let mut y = DOCK_HEAD_H + 10;
    window.add_control(GuiControl::label("add_heading", "ADD CONTROL", x, y, w, 16).with_class("section"));
    y += 20;
    let mut dropdown = GuiControl::dropdownlist("control_type", x, y, w, 28);
    dropdown.items = ADD_TYPES
        .iter()
        .map(|(label, _)| (*label).to_string())
        .collect();
    dropdown.value = 1;
    dropdown.text = "Button".into();
    window.add_control(dropdown);
    y += 34;
    let add_w = 72;
    let insert_w = w - add_w - 6;
    let mut insert = GuiControl::dropdownlist("insert_mode", x, y, insert_w, 28);
    insert.items = INSERT_MODES.iter().map(|mode| (*mode).to_string()).collect();
    insert.value = 1;
    insert.text = "At end".into();
    window.add_control(insert);
    window.add_control(
        GuiControl::button("add_control", "Add", x + insert_w + 6, y, add_w, 28).with_class("primary"),
    );
    y += 44;
    window.add_control(
        GuiControl::label("containers_heading", "CONTAINERS", x, y, w, 16).with_class("section"),
    );
    y += 20;
    // 2 x 2 grid of container buttons.
    let half = (w - 6) / 2;
    for (index, (id, label)) in [
        ("add_vstack", "Vertical"),
        ("add_hstack", "Horizontal"),
        ("add_grid", "Grid"),
        ("add_panel", "Floating panel"),
    ]
    .iter()
    .enumerate()
    {
        let bx = x + (index as i32 % 2) * (half + 6);
        let by = y + (index as i32 / 2) * 32;
        window.add_control(GuiControl::button(id, label, bx, by, half, 28));
    }
    y += 64 + 8;
    window.add_control(
        GuiControl::button("delete_selected", "Delete selected", x, y, w, 28).with_class("danger"),
    );
    ark_gui::spawn(window)
}

fn spawn_layout_tree(parent: HWND, rect: Rect) -> GuiHandle {
    let mut window = docked_window("Layout tree", rect, parent);
    let mut tree = GuiControl::treeview(
        "layout_tree",
        4,
        DOCK_HEAD_H + 5,
        (rect.w - 8).max(100),
        (rect.h - DOCK_HEAD_H - 9).max(80),
    );
    tree.anchor = ark_gui::ANCHOR_LEFT
        | ark_gui::ANCHOR_TOP
        | ark_gui::ANCHOR_RIGHT
        | ark_gui::ANCHOR_BOTTOM;
    window.add_control(tree);
    ark_gui::spawn(window)
}

fn spawn_properties(parent: HWND, rect: Rect) -> GuiHandle {
    let mut window = docked_window("Properties", rect, parent);
    let label_w = 104;
    let edit_x = 12 + label_w + 4;
    let edit_w = (rect.w - edit_x - 12).max(120);

    let mut y = PROP_TOP;
    for (id, label) in [
        ("prop_id", "ID"),
        ("prop_kind", "Type"),
        ("prop_text", "Text"),
        ("prop_edit_sidebar", "Edit Sidebar items..."),
        ("prop_sidebar_items", "Sidebar items"),
        ("prop_sidebar_expanded", "Expanded width"),
        ("prop_sidebar_expand", "Expand on hover"),
        ("prop_sidebar_always", "Always expanded"),
        ("prop_sidebar_float", "Float"),
        ("prop_sidebar_anchor", "Anchor"),
        ("prop_sidebar_offset_x", "Offset X"),
        ("prop_sidebar_offset_y", "Offset Y"),
        ("prop_sidebar_animation", "Animation ms"),
        ("prop_sidebar_header", "Header"),
        ("prop_sidebar_footer", "Footer"),
        ("prop_sidebar_header_fixed", "Header fixed"),
        ("prop_sidebar_footer_fixed", "Footer fixed"),
        ("prop_radius", "Corner radius"),
        ("prop_class", "Class"),
        ("prop_icon", "Icon"),
        ("prop_icon_size", "Icon size"),
        ("prop_width", "Width"),
        ("prop_height", "Height"),
    ] {
        if id == "prop_edit_sidebar" {
            add_property_button(&mut window, id, label, y, label_w, edit_x, edit_w);
        } else {
            add_property_edit(
                &mut window,
                id,
                label,
                y,
                // `prop_id` is editable: renaming is applied with the rest.
                id == "prop_kind",
                label_w,
                edit_x,
                edit_w,
            );
        }
        y += PROP_ROW;
    }
    add_property_dropdown(
        &mut window,
        "prop_align",
        "Align",
        y,
        CONTROL_ALIGNMENTS
            .iter()
            .map(|value| value.to_string())
            .collect(),
        label_w,
        edit_x,
        edit_w,
    );
    y += PROP_ROW;
    add_property_dropdown(
        &mut window,
        "prop_icon_align",
        "Icon align",
        y,
        vec![
            "Inherit".into(),
            "Left".into(),
            "Center".into(),
            "Right".into(),
        ],
        label_w,
        edit_x,
        edit_w,
    );
    y += PROP_ROW;
    add_property_dropdown(
        &mut window,
        "prop_text_align",
        "Text align",
        y,
        vec![
            "Inherit".into(),
            "Left".into(),
            "Center".into(),
            "Right".into(),
        ],
        label_w,
        edit_x,
        edit_w,
    );
    y += PROP_ROW;
    add_property_button(
        &mut window,
        "prop_picture_browse",
        "Browse picture...",
        y,
        label_w,
        edit_x,
        edit_w,
    );
    y += PROP_ROW;
    add_property_button(
        &mut window,
        "prop_icon_browse",
        "Browse icon...",
        y,
        label_w,
        edit_x,
        edit_w,
    );
    y += PROP_ROW;
    add_property_dropdown(
        &mut window,
        "window_caption",
        "Window frame",
        y,
        vec!["Title bar".into(), "No title bar".into()],
        label_w,
        edit_x,
        edit_w,
    );
    y += PROP_ROW;
    for (id, label) in [
        ("prop_onclick", "On click"),
        ("prop_onchange", "On change"),
        ("prop_onsubmit", "On submit"),
        ("prop_onfocus", "On focus"),
        ("prop_onlostfocus", "On lost focus"),
        ("prop_ondoubleclick", "On double click"),
        ("prop_oncolclick", "On column click"),
        ("prop_onitemselect", "On item select"),
        ("prop_oncontextmenu", "On right click"),
        ("prop_onmouseover", "Mouse over"),
        ("prop_onmouseleave", "Mouse leave"),
        ("prop_onlink", "On link"),
        ("prop_gap", "Spacing"),
        ("prop_padding", "Padding"),
        ("prop_margin", "Margin"),
        ("prop_rows", "Grid rows"),
        ("prop_columns", "Grid columns"),
        ("window_title", "Window title"),
        ("window_width", "Window width"),
        ("window_height", "Window height"),
        ("window_min_width", "Minimum width"),
        ("window_min_height", "Minimum height"),
        ("window_theme", "Theme"),
        ("window_grid_step", "Grid step"),
        ("window_onclose", "Window on close"),
        ("window_onsize", "Window on resize"),
        ("panel_position", "Panel position"),
        ("panel_offset_x", "Offset X"),
        ("panel_offset_y", "Offset Y"),
        ("panel_radius", "Radius"),
        ("panel_dismiss", "Dismiss"),
        ("panel_visible", "Visible at start"),
        ("panel_follow", "Follow window"),
        ("panel_onclose", "On close"),
    ] {
        if id == "prop_edit_sidebar" {
            add_property_button(&mut window, id, label, y, label_w, edit_x, edit_w);
        } else {
            add_property_edit(&mut window, id, label, y, false, label_w, edit_x, edit_w);
        }
        y += PROP_ROW;
    }
    // Pinned footer: the rows scroll above it (see `place_property_rows`).
    let footer_y = rect.h - PROP_FOOTER_H;
    let bottom = ark_gui::ANCHOR_LEFT | ark_gui::ANCHOR_RIGHT | ark_gui::ANCHOR_BOTTOM;
    let mut rule = GuiControl::label("prop_footer_rule", "", 0, footer_y, rect.w, 1).with_class("rule");
    rule.anchor = bottom;
    window.add_control(rule);
    let mut apply =
        GuiControl::button("apply_properties", "Apply properties", 12, footer_y + 10, rect.w - 24, 28)
            .with_class("primary");
    apply.anchor = bottom;
    window.add_control(apply);
    PROP_VIEW_H.store(rect.h, Ordering::Relaxed);
    window.pointer_events = true;
    ark_gui::spawn(window)
}

fn add_property_edit(
    window: &mut GuiWindow,
    id: &str,
    label: &str,
    y: i32,
    read_only: bool,
    label_w: i32,
    edit_x: i32,
    edit_w: i32,
) {
    window.add_control(GuiControl::label(
        &format!("{id}_label"),
        label,
        12,
        y,
        label_w,
        24,
    ).with_class("prop"));
    let mut edit = GuiControl::edit(id, "", edit_x, y, edit_w, 24);
    edit.read_only = read_only;
    window.add_control(edit);
}

fn add_property_button(
    window: &mut GuiWindow,
    id: &str,
    label: &str,
    y: i32,
    label_w: i32,
    edit_x: i32,
    edit_w: i32,
) {
    window.add_control(GuiControl::label(
        &format!("{id}_label"),
        "",
        12,
        y,
        label_w,
        24,
    ).with_class("prop"));
    window.add_control(GuiControl::button(id, label, edit_x, y, edit_w, 24));
}

fn add_property_dropdown(
    window: &mut GuiWindow,
    id: &str,
    label: &str,
    y: i32,
    items: Vec<String>,
    label_w: i32,
    edit_x: i32,
    edit_w: i32,
) {
    window.add_control(GuiControl::label(
        &format!("{id}_label"),
        label,
        12,
        y,
        label_w,
        24,
    ).with_class("prop"));
    let mut dropdown = GuiControl::dropdownlist(id, edit_x, y, edit_w, 24);
    dropdown.items = items;
    dropdown.value = 1;
    window.add_control(dropdown);
}

fn designer_theme() -> Theme {
    ark_gui::theme_by_name("light").unwrap_or_else(Theme::dark)
}

fn arranged(document: &Document) -> Result<Vec<PlacedItem>, String> {
    document.arrange(document.window.width, document.window.height)
}

/// The canvas shows either the main window or one declarative panel. The
/// selection decides which surface is active: selecting a panel node (or any
/// control inside it) switches the canvas to that panel.
fn surface_for_selection(document: &Document, selected: &str) -> Surface {
    if let Some(id) = selected.strip_prefix(PANEL_SELECTION_PREFIX) {
        if document.panels.iter().any(|panel| panel.id == id) {
            return Surface::Panel(id.to_string());
        }
    }
    if find_node(&document.root, selected).is_some() || selected == document.root.id {
        return Surface::Window;
    }
    for panel in &document.panels {
        // `panel.root.id` is the panel's own content container (e.g. `body`):
        // `find_node` only walks its children, so the root needs an explicit
        // match or selecting it fell back to the window surface.
        if panel.id == selected
            || panel.root.id == selected
            || find_node(&panel.root, selected).is_some()
        {
            return Surface::Panel(panel.id.clone());
        }
    }
    Surface::Window
}

fn surface_root<'a>(document: &'a Document, surface: &Surface) -> Result<&'a Container, String> {
    match surface {
        Surface::Window => Ok(&document.root),
        Surface::Panel(id) => document
            .panels
            .iter()
            .find(|panel| &panel.id == id)
            .map(|panel| &panel.root)
            .ok_or_else(|| format!("panel `{id}` no longer exists")),
    }
}

fn surface_root_mut<'a>(
    document: &'a mut Document,
    surface: &Surface,
) -> Result<&'a mut Container, String> {
    match surface {
        Surface::Window => Ok(&mut document.root),
        Surface::Panel(id) => document
            .panels
            .iter_mut()
            .find(|panel| &panel.id == id)
            .map(|panel| &mut panel.root)
            .ok_or_else(|| format!("panel `{id}` no longer exists")),
    }
}

fn surface_items(document: &Document, surface: &Surface) -> Result<Vec<PlacedItem>, String> {
    match surface {
        Surface::Window => arranged(document),
        Surface::Panel(id) => document.arrange_panel(id),
    }
}

fn surface_size(document: &Document, surface: &Surface) -> (i32, i32) {
    match surface {
        Surface::Window => (document.window.width, document.window.height),
        Surface::Panel(id) => document
            .panels
            .iter()
            .find(|panel| &panel.id == id)
            .map(|panel| (panel.width, panel.height))
            .unwrap_or((document.window.width, document.window.height)),
    }
}

fn design_grid_for(
    document: &Document,
    surface: &Surface,
    scroll: Scroll,
    zoom: f32,
) -> Option<(i32, i32, i32, i32, i32)> {
    let (width, height) = surface_size(document, surface);
    let step = ((document.designer.grid_step as f32 * zoom).round() as i32).max(1);
    (document.designer.grid_step > 0).then_some((
        CANVAS_PAD - scroll.x,
        CANVAS_PAD - scroll.y,
        scaled(width, zoom),
        scaled(height, zoom),
        step,
    ))
}

/// The canvas child window plus what it is showing and how far it is scrolled.
struct Canvas {
    handle: GuiHandle,
    /// Content viewport in canvas client coordinates (excludes the scrollbars).
    view: Rect,
    state: CanvasState,
    scroll: Scroll,
    /// 1.0 = 100 %.
    zoom: f32,
    bar_v_track: Rect,
    bar_v_thumb: Rect,
    bar_h_track: Rect,
    bar_h_thumb: Rect,
}

impl Canvas {
    fn new(handle: GuiHandle, view: Rect) -> Self {
        Self {
            handle,
            view,
            state: CanvasState::new(),
            scroll: Scroll::default(),
            zoom: 1.0,
            bar_v_track: Rect::default(),
            bar_v_thumb: Rect::default(),
            bar_h_track: Rect::default(),
            bar_h_thumb: Rect::default(),
        }
    }

    /// Forget every rendered control (used when the document is replaced).
    fn clear(&mut self) {
        for id in self.state.ids.drain() {
            let _ = send(
                &self.handle,
                GuiCmd::RemoveControl {
                    id: format!("canvas_{id}"),
                },
            );
        }
        let _ = send(
            &self.handle,
            GuiCmd::RemoveControl {
                id: "canvas_surface".into(),
            },
        );
        self.state.surface = Surface::Window;
        self.state.background = None;
    }
}

/// Position of a design item inside the canvas client area, zoom included.
fn canvas_point(item: &PlacedItem, scroll: Scroll, zoom: f32) -> (i32, i32) {
    (
        CANVAS_PAD + (item.rect.x as f32 * zoom).round() as i32 - scroll.x,
        CANVAS_PAD + (item.rect.y as f32 * zoom).round() as i32 - scroll.y,
    )
}

fn scaled(value: i32, zoom: f32) -> i32 {
    ((value as f32 * zoom).round() as i32).max(1)
}

fn canvas_selection_rect(
    document: &Document,
    selected: &str,
    scroll: Scroll,
    zoom: f32,
) -> Result<Option<(i32, i32, i32, i32)>, String> {
    let surface = surface_for_selection(document, selected);
    if selected.starts_with(PANEL_SELECTION_PREFIX) {
        let (w, h) = surface_size(document, &surface);
        return Ok(Some((
            CANVAS_PAD - scroll.x,
            CANVAS_PAD - scroll.y,
            scaled(w, zoom),
            scaled(h, zoom),
        )));
    }
    Ok(surface_items(document, &surface)?
        .into_iter()
        .find(|item| item.id == selected)
        .map(|item| {
            let (x, y) = canvas_point(&item, scroll, zoom);
            (
                x,
                y,
                scaled(item.rect.width, zoom),
                scaled(item.rect.height, zoom),
            )
        }))
}

/// Scrolls just enough to bring the selected item into view. This is what lets
/// a control that falls outside the viewport be edited by selecting it in the
/// tree: the canvas follows the selection.
fn scroll_into_view(document: &Document, canvas: &mut Canvas, selected: &str) -> bool {
    let surface = surface_for_selection(document, selected);
    let root_id = match surface_root(document, &surface) {
        Ok(root) => root.id.clone(),
        Err(_) => return false,
    };
    if selected.starts_with(PANEL_SELECTION_PREFIX) || selected == root_id {
        if canvas.scroll == Scroll::default() {
            return false;
        }
        canvas.scroll = Scroll::default();
        return true;
    }
    let Ok(Some((x, y, w, h))) =
        canvas_selection_rect(document, selected, canvas.scroll, canvas.zoom)
    else {
        return false;
    };
    let margin = 24;
    let mut next = canvas.scroll;
    // A container bigger than the viewport is aligned by its top-left corner:
    // scrolling to its bottom-right would show the least useful part.
    if w >= canvas.view.w - margin {
        next.x = (canvas.scroll.x + x - margin).max(0);
    } else if x < margin {
        next.x -= margin - x;
    } else if x + w > canvas.view.w - margin {
        next.x += x + w - (canvas.view.w - margin);
    }
    if h >= canvas.view.h - margin {
        next.y = (canvas.scroll.y + y - margin).max(0);
    } else if y < margin {
        next.y -= margin - y;
    } else if y + h > canvas.view.h - margin {
        next.y += y + h - (canvas.view.h - margin);
    }
    next = clamp_scroll(next, surface_size(document, &surface), canvas.view, canvas.zoom);
    if next != canvas.scroll {
        canvas.scroll = next;
        true
    } else {
        false
    }
}

/// Rebuilds the canvas when the selected surface changes (window <-> panel) and
/// otherwise just repositions what is already there.
fn render_canvas(
    document: &Document,
    canvas: &mut Canvas,
    selected: &str,
) -> Result<(), String> {
    if canvas.state.needs_rerender(document, selected) {
        for id in canvas.state.ids.drain() {
            let _ = send(
                &canvas.handle,
                GuiCmd::RemoveControl {
                    id: format!("canvas_{id}"),
                },
            );
        }
        let _ = send(
            &canvas.handle,
            GuiCmd::RemoveControl {
                id: "canvas_surface".into(),
            },
        );
        let surface = surface_for_selection(document, selected);
        if canvas.state.surface != surface {
            // A different surface starts at its own origin, not at the scroll
            // position of the previous one.
            canvas.scroll = Scroll::default();
        }
        let mut background_class = None;
        // Paint the panel's own skin background so it reads as an isolated
        // surface (no window behind it).
        if let Surface::Panel(id) = &surface {
            if let Some(panel) = document.panels.iter().find(|panel| &panel.id == id) {
                if let Some(class) = &panel.class {
                    let mut background = GuiControl::new(
                        ControlKind::GroupBox,
                        "canvas_surface",
                        "",
                        CANVAS_PAD - canvas.scroll.x,
                        CANVAS_PAD - canvas.scroll.y,
                        scaled(panel.width, canvas.zoom),
                        scaled(panel.height, canvas.zoom),
                    );
                    background.class = Some(class.clone());
                    background.arkui_container = true;
                    send(
                        &canvas.handle,
                        GuiCmd::AddControl {
                            control: background,
                            panel: None,
                        },
                    )?;
                    background_class = Some(class.clone());
                }
            }
        }
        for item in surface_items(document, &surface)? {
            let (x, y) = canvas_point(&item, canvas.scroll, canvas.zoom);
            let mut control = preview_control(&item);
            // Design mode: the control paints like the real one but never
            // takes focus, presses, types or opens. Selecting it is the
            // designer's job, through its own hit-test.
            control.design_only = true;
            control.x = x;
            control.y = y;
            control.w = scaled(design_item_width(&item), canvas.zoom);
            control.h = scaled(item.rect.height, canvas.zoom);
            send(
                &canvas.handle,
                GuiCmd::AddControl {
                    control,
                    panel: None,
                },
            )?;
            canvas.state.ids.insert(item.id.clone());
        }
        canvas.state.surface = surface;
        canvas.state.background = background_class;
        // Design controls were just (re)added; put the scrollbars back on top.
        add_scrollbar_controls(canvas)?;
    }
    position_canvas(document, canvas, selected)
}

fn position_canvas(
    document: &Document,
    canvas: &mut Canvas,
    selected: &str,
) -> Result<(), String> {
    let surface = surface_for_selection(document, selected);
    for item in surface_items(document, &surface)? {
        if !canvas.state.ids.contains(&item.id) {
            continue;
        }
        let (x, y) = canvas_point(&item, canvas.scroll, canvas.zoom);
        send(
            &canvas.handle,
            GuiCmd::UpdateControl {
                id: format!("canvas_{}", item.id),
                update: ark_gui::ControlUpdate {
                    x: Some(x),
                    y: Some(y),
                    w: Some(scaled(design_item_width(&item), canvas.zoom)),
                    h: Some(scaled(item.rect.height, canvas.zoom)),
                    ..Default::default()
                },
            },
        )?;
    }
    if let Surface::Panel(id) = &surface {
        if document
            .panels
            .iter()
            .any(|panel| &panel.id == id && panel.class.is_some())
        {
            let (pw, ph) = surface_size(document, &surface);
            let _ = send(
                &canvas.handle,
                GuiCmd::UpdateControl {
                    id: "canvas_surface".into(),
                    update: ark_gui::ControlUpdate {
                        x: Some(CANVAS_PAD - canvas.scroll.x),
                        y: Some(CANVAS_PAD - canvas.scroll.y),
                        w: Some(scaled(pw, canvas.zoom)),
                        h: Some(scaled(ph, canvas.zoom)),
                        ..Default::default()
                    },
                },
            );
        }
    }
    send(
        &canvas.handle,
        GuiCmd::SetDesignGrid(design_grid_for(
            document,
            &surface,
            canvas.scroll,
            canvas.zoom,
        )),
    )?;
    send(
        &canvas.handle,
        GuiCmd::SetDesignSelection(canvas_selection_rect(
            document,
            selected,
            canvas.scroll,
            canvas.zoom,
        )?),
    )?;
    update_scrollbars(document, canvas, &surface)
}

fn pan_canvas(
    main: &GuiHandle,
    document: &Document,
    canvas: &mut Canvas,
    selected: &str,
    dx: i32,
    dy: i32,
) -> Result<(), String> {
    let surface = surface_for_selection(document, selected);
    let next = clamp_scroll(
        Scroll {
            x: canvas.scroll.x + dx,
            y: canvas.scroll.y + dy,
        },
        surface_size(document, &surface),
        canvas.view,
        canvas.zoom,
    );
    if next != canvas.scroll {
        canvas.scroll = next;
        position_canvas(document, canvas, selected)?;
        update_canvas_status(main, document, selected, canvas);
    }
    Ok(())
}

/// Changes the zoom keeping the design point under the viewport centre stable.
fn set_zoom(
    main: &GuiHandle,
    document: &Document,
    canvas: &mut Canvas,
    selected: &str,
    new_zoom: f32,
) -> Result<(), String> {
    let zoom = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    if (zoom - canvas.zoom).abs() < 0.001 {
        return Ok(());
    }
    let centre_x =
        (canvas.scroll.x + canvas.view.w / 2 - CANVAS_PAD) as f32 / canvas.zoom;
    let centre_y =
        (canvas.scroll.y + canvas.view.h / 2 - CANVAS_PAD) as f32 / canvas.zoom;
    canvas.zoom = zoom;
    let surface = surface_for_selection(document, selected);
    let next = Scroll {
        x: (centre_x * zoom + CANVAS_PAD as f32 - canvas.view.w as f32 / 2.0).round() as i32,
        y: (centre_y * zoom + CANVAS_PAD as f32 - canvas.view.h as f32 / 2.0).round() as i32,
    };
    canvas.scroll = clamp_scroll(
        next,
        surface_size(document, &surface),
        canvas.view,
        zoom,
    );
    set_text(
        main,
        "zoom_label",
        &format!("{}%", (zoom * 100.0).round() as i32),
    );
    position_canvas(document, canvas, selected)?;
    update_canvas_status(main, document, selected, canvas);
    Ok(())
}

fn update_canvas_status(
    main: &GuiHandle,
    document: &Document,
    selected: &str,
    canvas: &Canvas,
) {
    let surface = surface_for_selection(document, selected);
    let surface_name = match &surface {
        Surface::Window => "Window".to_string(),
        Surface::Panel(id) => format!("Panel {id}"),
    };
    let (sw, sh) = surface_size(document, &surface);
    set_text(
        main,
        "canvas_status",
        &format!(
            "{surface_name}  ·  {selected}  ·  {sw} × {sh}  ·  scroll {}, {}",
            canvas.scroll.x,
            canvas.scroll.y,
        ),
    );
    set_text(
        main,
        "zoom_label",
        &format!("{}%", (canvas.zoom * 100.0).round() as i32),
    );
}

fn refresh_document(
    document: &Document,
    main: &GuiHandle,
    toolbox: &GuiHandle,
    tree: &GuiHandle,
    properties: &GuiHandle,
    previews: &mut Vec<PreviewWindow>,
    canvas: &mut Canvas,
    tree_nodes: &mut HashMap<u32, String>,
    selected: &str,
) -> Result<(), String> {
    let surface = surface_for_selection(document, selected);
    canvas.scroll = clamp_scroll(
        canvas.scroll,
        surface_size(document, &surface),
        canvas.view,
        canvas.zoom,
    );
    render_canvas(document, canvas, selected)?;
    rebuild_tree(document, tree, tree_nodes, Some(selected))?;
    select_node(document, main, canvas, properties, tree, tree_nodes, selected)?;
    previews.retain_mut(|preview| match refresh_preview(document, preview) {
        Ok(()) => true,
        Err(error) => {
            set_text(main, "status", &format!("Preview refresh failed: {error}"));
            false
        }
    });
    set_text(main, "status", "Layout updated");
    let editor_theme = designer_theme();
    for handle in [main, toolbox, tree, properties, &canvas.handle] {
        send(handle, GuiCmd::SetTheme(editor_theme))?;
    }
    if !document.window.title.trim().is_empty() {
        send(
            main,
            GuiCmd::SetTitle {
                title: format!("{} — AutoRustKey UI Designer", document.window.title),
            },
        )?;
    }
    Ok(())
}

fn add_layout_container(
    document: &mut Document,
    main: &GuiHandle,
    toolbox: &GuiHandle,
    tree: &GuiHandle,
    properties: &GuiHandle,
    previews: &mut Vec<PreviewWindow>,
    canvas: &mut Canvas,
    tree_nodes: &mut HashMap<u32, String>,
    selected: &mut String,
    orientation: Orientation,
) -> Result<(), String> {
    let id = add_container(
        document,
        Some(selected),
        ContainerLayout::Stack { orientation },
    )?;
    *selected = id;
    refresh_document(
        document,
        main,
        toolbox,
        tree,
        properties,
        previews,
        canvas,
        tree_nodes,
        selected,
    )
}

#[cfg(test)]
fn add_control(
    document: &mut Document,
    kind: &str,
    selected: Option<&str>,
) -> Result<String, String> {
    add_control_at(document, kind, selected, InsertMode::End)
}

/// Adds a control. `Before`/`After` insert it as a sibling of the selected
/// node (or selected container) preserving tree order:
///
/// - stack: the exact position, which is the visual order;
/// - grid with auto cells: tree order decides the auto-flow cell;
/// - grid already numbered row-major: the following cells are renumbered;
/// - a custom grid: the nearest free cell is used, leaving the existing
///   explicit layout untouched.
fn add_control_at(
    document: &mut Document,
    kind: &str,
    selected: Option<&str>,
    mode: InsertMode,
) -> Result<String, String> {
    let id = unique_id(document, kind);
    let mut control = Control::new(kind, &id)?;
    control.text = default_control_text(kind, &id);
    let anchor = selected.unwrap_or(&document.root.id).to_string();
    let surface = surface_for_selection(document, &anchor);
    let root = surface_root_mut(document, &surface)?;

    if mode == InsertMode::End {
        let target = add_target(root, selected);
        assign_next_grid_cell(target, &mut control.placement)?;
        target.children.push(Node::Control(control));
        document.validate()?;
        return Ok(id);
    }

    let Some((parent_id, index)) = find_parent_and_index(root, &anchor) else {
        // The root/window or a panel root has no siblings: append inside.
        let target = add_target(root, selected);
        assign_next_grid_cell(target, &mut control.placement)?;
        target.children.push(Node::Control(control));
        document.validate()?;
        return Ok(id);
    };
    if contains_container(root, &anchor) {
        // A selected container means "add inside it", the same as at the end;
        // Before/After are about siblings of a selected *control*.
        let target = find_container_mut(root, &anchor)
            .ok_or_else(|| format!("container `{anchor}` no longer exists"))?;
        assign_next_grid_cell(target, &mut control.placement)?;
        target.children.push(Node::Control(control));
        document.validate()?;
        return Ok(id);
    }
    let parent = find_container_mut(root, &parent_id)
        .ok_or_else(|| format!("parent container `{parent_id}` no longer exists"))?;

    enum GridMode {
        None,
        Auto,
        Sequential,
        Free(ark_ui::GridPlacement),
    }
    let mut columns = 0usize;
    let mode_grid = match parent.layout {
        ContainerLayout::Stack { .. } => GridMode::None,
        ContainerLayout::Grid { rows, columns: cols } => {
            columns = cols;
            if parent.children.len() + 1 > rows * cols {
                return Err(format!("grid `{}` has no free cells", parent.id));
            }
            let all_auto = parent.children.iter().all(|node| {
                let placement = node_placement(node);
                placement.row.is_none() && placement.column.is_none()
            });
            if all_auto {
                GridMode::Auto
            } else if grid_is_sequential(parent, rows, cols) {
                GridMode::Sequential
            } else {
                let mut placement = ark_ui::GridPlacement::default();
                assign_grid_cell_near(
                    parent,
                    &mut placement,
                    node_placement(&parent.children[index]),
                    mode,
                    rows,
                    cols,
                )?;
                GridMode::Free(placement)
            }
        }
    };

    if let GridMode::Free(placement) = &mode_grid {
        control.placement = placement.clone();
    }
    let insert_at = index + usize::from(mode == InsertMode::After);
    parent.children.insert(insert_at, Node::Control(control));
    if matches!(&mode_grid, GridMode::Sequential) {
        renumber_grid(parent, columns);
    }
    document.validate()?;
    Ok(id)
}

fn find_parent_and_index(container: &Container, id: &str) -> Option<(String, usize)> {
    for (index, node) in container.children.iter().enumerate() {
        if node_id(node) == id {
            return Some((container.id.clone(), index));
        }
        if let Node::Container(child) = node {
            if let Some(found) = find_parent_and_index(child, id) {
                return Some(found);
            }
        }
    }
    None
}

fn grid_is_sequential(container: &Container, rows: usize, columns: usize) -> bool {
    if container.children.len() > rows * columns {
        return false;
    }
    container.children.iter().enumerate().all(|(index, node)| {
        let placement = node_placement(node);
        placement.row == Some(index / columns)
            && placement.column == Some(index % columns)
            && placement.row_span <= 1
            && placement.column_span <= 1
    })
}

fn renumber_grid(container: &mut Container, columns: usize) {
    for (index, node) in container.children.iter_mut().enumerate() {
        let placement = node_placement_mut(node);
        placement.row = Some(index / columns);
        placement.column = Some(index % columns);
        placement.row_span = 1;
        placement.column_span = 1;
    }
}

fn node_placement_mut(node: &mut Node) -> &mut ark_ui::GridPlacement {
    match node {
        Node::Container(container) => &mut container.placement,
        Node::Control(control) => &mut control.placement,
    }
}

/// Occupied cells of a grid, ignoring spans that fall outside it.
fn grid_occupied(container: &Container, rows: usize, columns: usize) -> HashSet<usize> {
    let mut occupied = HashSet::new();
    for node in &container.children {
        let placement = node_placement(node);
        let row = placement.row.unwrap_or(0);
        let column = placement.column.unwrap_or(0);
        for r in row..row.saturating_add(placement.row_span.max(1)).min(rows) {
            for c in column
                ..column
                    .saturating_add(placement.column_span.max(1))
                    .min(columns)
            {
                occupied.insert(r * columns + c);
            }
        }
    }
    occupied
}

/// Picks the closest free cell in `mode`'s direction, falling back to the first
/// free cell when that side is full. Used only for grids that already have a
/// custom (non-sequential) explicit layout.
fn assign_grid_cell_near(
    container: &Container,
    placement: &mut ark_ui::GridPlacement,
    anchor: &ark_ui::GridPlacement,
    mode: InsertMode,
    rows: usize,
    columns: usize,
) -> Result<(), String> {
    let occupied = grid_occupied(container, rows, columns);
    let capacity = rows * columns;
    let anchor_cell = match (anchor.row, anchor.column) {
        (Some(row), Some(column)) => (row * columns + column).min(capacity.saturating_sub(1)),
        _ => 0,
    };
    let directional = match mode {
        InsertMode::Before => (0..anchor_cell).rev().find(|cell| !occupied.contains(cell)),
        InsertMode::After => {
            (anchor_cell + 1..capacity).find(|cell| !occupied.contains(cell))
        }
        InsertMode::End => None,
    };
    let cell = directional
        .or_else(|| (0..capacity).find(|cell| !occupied.contains(cell)))
        .ok_or_else(|| format!("grid `{}` has no free cells", container.id))?;
    placement.row = Some(cell / columns);
    placement.column = Some(cell % columns);
    Ok(())
}

fn add_container(
    document: &mut Document,
    selected: Option<&str>,
    layout: ContainerLayout,
) -> Result<String, String> {
    let prefix = match layout {
        ContainerLayout::Grid { .. } => "grid",
        ContainerLayout::Stack {
            orientation: Orientation::Vertical,
        } => "vstack",
        ContainerLayout::Stack {
            orientation: Orientation::Horizontal,
        } => "hstack",
    };
    let id = unique_id(document, prefix);
    let anchor = selected.unwrap_or(&document.root.id);
    let surface = surface_for_selection(document, anchor);
    let target = add_target(surface_root_mut(document, &surface)?, selected);
    let mut container = match layout {
        ContainerLayout::Grid { rows, columns } => Container::grid(&id, rows, columns),
        ContainerLayout::Stack { orientation } => Container::stack(&id, orientation),
    };
    assign_next_grid_cell(target, &mut container.placement)?;
    target.children.push(Node::Container(container));
    document.validate()?;
    Ok(id)
}

fn default_control_text(kind: &str, id: &str) -> String {
    match kind {
        "text" => "Text".into(),
        "button" => "Button".into(),
        "edit" => String::new(),
        "checkbox" => "CheckBox".into(),
        "toggle" => "Toggle".into(),
        "sidebar" => "Sidebar".into(),
        "radiobutton" => "RadioButton".into(),
        "groupbox" => id.into(),
        "statusbar" => "Ready".into(),
        _ => String::new(),
    }
}

fn assign_next_grid_cell(
    parent: &Container,
    placement: &mut ark_ui::GridPlacement,
) -> Result<(), String> {
    if let ContainerLayout::Grid { rows, columns } = parent.layout {
        let mut occupied = HashSet::new();
        for node in &parent.children {
            let current = node_placement(node);
            let row = current.row.unwrap_or(0);
            let column = current.column.unwrap_or(0);
            for r in row..row.saturating_add(current.row_span.max(1)).min(rows) {
                for c in column
                    ..column
                        .saturating_add(current.column_span.max(1))
                        .min(columns)
                {
                    occupied.insert(r * columns + c);
                }
            }
        }
        let cell = (0..rows * columns)
            .find(|cell| !occupied.contains(cell))
            .ok_or_else(|| format!("grid `{}` has no free cells", parent.id))?;
        placement.row = Some(cell / columns);
        placement.column = Some(cell % columns);
    }
    Ok(())
}

fn add_target<'a>(root: &'a mut Container, selected: Option<&str>) -> &'a mut Container {
    if selected == Some(root.id.as_str()) && contains_container(root, "content") {
        return find_container_mut(root, "content").expect("checked above");
    }
    let selected_container = selected.filter(|id| contains_container(root, id));
    let selected_parent = selected.and_then(|id| find_parent_id(root, id));
    let target_id = selected_container
        .or(selected_parent.as_deref())
        .or_else(|| contains_container(root, "content").then_some("content"))
        .unwrap_or(&root.id)
        .to_string();
    find_container_mut(root, &target_id).expect("root always matches its own ID")
}

fn contains_container(container: &Container, id: &str) -> bool {
    container.id == id
        || container.children.iter().any(|node| match node {
            Node::Container(child) => contains_container(child, id),
            Node::Control(_) => false,
        })
}

fn find_parent_id(container: &Container, id: &str) -> Option<String> {
    for node in &container.children {
        if node_id(node) == id {
            return Some(container.id.clone());
        }
        if let Node::Container(child) = node {
            if let Some(parent) = find_parent_id(child, id) {
                return Some(parent);
            }
        }
    }
    None
}

fn find_node<'a>(container: &'a Container, id: &str) -> Option<&'a Node> {
    for node in &container.children {
        if node_id(node) == id {
            return Some(node);
        }
        if let Node::Container(child) = node {
            if let Some(found) = find_node(child, id) {
                return Some(found);
            }
        }
    }
    None
}

fn id_used(document: &Document, id: &str) -> bool {
    document.root.id == id
        || find_node(&document.root, id).is_some()
        || document.panels.iter().any(|panel| {
            panel.id == id || panel.root.id == id || find_node(&panel.root, id).is_some()
        })
}

fn node_exists(document: &Document, id: &str) -> bool {
    id_used(document, id)
}

fn unique_panel_id(document: &Document) -> String {
    let mut number = 1;
    loop {
        let id = format!("panel{number}");
        if !id_used(document, &id) {
            return id;
        }
        number += 1;
    }
}

fn remove_selected(document: &mut Document, selected: &str) -> Result<String, String> {
    if selected == document.root.id {
        return Err("The root grid cannot be removed".into());
    }
    if let Some(panel_id) = selected.strip_prefix(PANEL_SELECTION_PREFIX) {
        let before = document.panels.len();
        document.panels.retain(|panel| panel.id != panel_id);
        if document.panels.len() == before {
            return Err(format!("panel `{panel_id}` no longer exists"));
        }
        return Ok(document.root.id.clone());
    }
    let surface = surface_for_selection(document, selected);
    let root = surface_root_mut(document, &surface)?;
    match find_parent_id(root, selected) {
        Some(parent) => {
            remove_node(root, selected);
            Ok(parent)
        }
        None => Err(format!("layout item `{selected}` has no parent")),
    }
}

fn find_node_mut<'a>(container: &'a mut Container, id: &str) -> Option<&'a mut Node> {
    for node in &mut container.children {
        if node_id(node) == id {
            return Some(node);
        }
        if let Node::Container(child) = node {
            if let Some(found) = find_node_mut(child, id) {
                return Some(found);
            }
        }
    }
    None
}

fn find_container_mut<'a>(container: &'a mut Container, id: &str) -> Option<&'a mut Container> {
    if container.id == id {
        return Some(container);
    }
    for node in &mut container.children {
        if let Node::Container(child) = node {
            if let Some(found) = find_container_mut(child, id) {
                return Some(found);
            }
        }
    }
    None
}

fn node_id(node: &Node) -> &str {
    match node {
        Node::Container(container) => &container.id,
        Node::Control(control) => &control.id,
    }
}

fn node_placement(node: &Node) -> &ark_ui::GridPlacement {
    match node {
        Node::Container(container) => &container.placement,
        Node::Control(control) => &control.placement,
    }
}

fn unique_id(document: &Document, prefix: &str) -> String {
    let mut number = 1;
    loop {
        let id = format!("{prefix}{number}");
        if !id_used(document, &id) {
            return id;
        }
        number += 1;
    }
}

fn remove_node(container: &mut Container, id: &str) -> bool {
    if let Some(index) = container
        .children
        .iter()
        .position(|node| node_id(node) == id)
    {
        container.children.remove(index);
        return true;
    }
    for node in &mut container.children {
        if let Node::Container(child) = node {
            if remove_node(child, id) {
                return true;
            }
        }
    }
    false
}

fn design_item_width(item: &PlacedItem) -> i32 {
    if item.kind.as_deref() == Some("sidebar")
        && item.sidebar_float
        && item.expand_on_hover
    {
        item.expanded_width.unwrap_or(240)
    } else {
        item.rect.width
    }
}

fn preview_control(item: &PlacedItem) -> GuiControl {
    let kind = if item.is_container {
        ControlKind::GroupBox
    } else {
        match item.kind.as_deref().unwrap_or("text") {
            "button" => ControlKind::Button,
            "edit" => ControlKind::Edit,
            "checkbox" => ControlKind::CheckBox,
            "toggle" => ControlKind::Toggle,
            "sidebar" => ControlKind::Sidebar,
            "radiobutton" => ControlKind::RadioButton,
            "listbox" => ControlKind::ListBox,
            "listview" => ControlKind::ListView,
            "picture" => ControlKind::Picture,
            "progress" => ControlKind::Progress,
            "progressring" => ControlKind::ProgressRing,
            "htmlview" => ControlKind::HtmlView,
            "slider" => ControlKind::Slider,
            "splitter" => ControlKind::Splitter,
            "tab" => ControlKind::Tab,
            "dropdownlist" => ControlKind::DropDownList,
            "combobox" => ControlKind::ComboBox,
            "groupbox" => ControlKind::GroupBox,
            "statusbar" => ControlKind::StatusBar,
            "datetime" => ControlKind::DateTime,
            "monthcal" => ControlKind::MonthCal,
            "treeview" => ControlKind::TreeView,
            _ => ControlKind::Label,
        }
    };
    let id = format!("canvas_{}", item.id);
    let text = if item.is_container {
        &item.id
    } else {
        &item.text
    };
    // The canvas / preview places the control; `(0, 0)` is only a placeholder.
    let mut control = GuiControl::new(
        kind,
        &id,
        text,
        0,
        0,
        item.rect.width.max(1),
        item.rect.height.max(1),
    );
    if let Some(class) = &item.class {
        control.class = Some(class.clone());
    }
    if let Some(icon) = &item.icon {
        control.path = icon.clone();
        control.icon_size = item.icon_size.unwrap_or(20);
        control.icon_right = item.icon_right;
        control.icon_center = item.icon_center;
    }
    if kind == ControlKind::Sidebar {
        control.sidebar_items = item
            .sidebar_items
            .iter()
            .map(|source| ark_gui::SidebarItem {
                text: source.text.clone(),
                icon: source.icon.clone().unwrap_or_default(),
                badge: source.badge.clone().unwrap_or_default(),
                link: source.link.clone().unwrap_or_default(),
                handler: source.handler.clone().unwrap_or_default(),
                on_change: source.on_change.clone().unwrap_or_default(),
                height: source.height.unwrap_or(0),
                section: source.section,
                divider: source.divider,
            })
            .collect();
        control.sidebar_collapsed_w = item.rect.width.max(1);
        control.sidebar_expanded_w = item.expanded_width.unwrap_or(240);
        control.sidebar_expand_on_hover = item.expand_on_hover;
        control.sidebar_always_expanded = item.sidebar_always_expanded;
        control.sidebar_float = item.sidebar_float;
        control.sidebar_right = item.sidebar_right;
        control.sidebar_offset_x = item.sidebar_offset_x;
        control.sidebar_offset_y = item.sidebar_offset_y;
        control.sidebar_animation_ms = item.sidebar_animation_ms;
        control.sidebar_header = item.sidebar_header.clone();
        control.sidebar_footer = item.sidebar_footer.clone();
        control.sidebar_header_fixed = item.sidebar_header_fixed;
        control.sidebar_footer_fixed = item.sidebar_footer_fixed;
        control.sidebar_target_w = control.w;
        // The Designer edits the open state: a floating sidebar is shown
        // expanded over the canvas so its labels/items are not hidden behind
        // the 64 px rail. Runtime behavior remains collapsed until hover.
        if item.sidebar_always_expanded
            || (item.sidebar_float && item.expand_on_hover)
        {
            control.w = control.sidebar_expanded_w;
            control.sidebar_target_w = control.w;
        }
    }
    if let Some(radius) = item.radius {
        control.style.radius = Some(radius);
    }
    if let Some(align) = item.text_align {
        control.style.align = Some(match align {
            Alignment::Start => HAlign::Left,
            Alignment::Center => HAlign::Center,
            Alignment::End | Alignment::Stretch => HAlign::Right,
        });
    }
    if kind == ControlKind::Edit {
        control.rows = item.rows.unwrap_or(0);
        control.wrap = item.wrap.unwrap_or(true);
    } else {
        // `Text` wrapping is a style property, not the AHK Edit flag.
        control.style.wrap = item.wrap;
    }
    populate_preview_control(&mut control);
    control
}

fn populate_preview_control(control: &mut GuiControl) {
    match control.kind {
        ControlKind::Edit => {
            control.cursor = control.text.chars().count();
            control.sel_anchor = control.cursor;
        }
        ControlKind::ListBox | ControlKind::DropDownList | ControlKind::ComboBox => {
            control.items = vec!["Item 1".into(), "Item 2".into(), "Item 3".into()];
            control.value = 1;
            if control.kind == ControlKind::ComboBox {
                control.text = "Item 1".into();
            }
        }
        ControlKind::ListView => {
            control.columns = vec!["Name".into(), "Value".into()];
            control.grid = vec![
                vec!["First".into(), "1".into()],
                vec!["Second".into(), "2".into()],
            ];
        }
        ControlKind::Tab => control.tabs = vec!["Tab 1".into(), "Tab 2".into()],
        ControlKind::Progress | ControlKind::ProgressRing => {
            control.min = 0;
            control.max = 100;
            control.value = 65;
        }
        ControlKind::Slider => {
            control.min = 0;
            control.max = 100;
            control.value = 35;
        }
        ControlKind::TreeView => {
            control.nodes.clear();
        }
        _ => {}
    }
}

fn rebuild_tree(
    document: &Document,
    handle: &GuiHandle,
    tree_nodes: &mut HashMap<u32, String>,
    selected: Option<&str>,
) -> Result<(), String> {
    tree_action(handle, "layout_tree", TreeAction::DeleteAll)?;
    tree_nodes.clear();
    let root_id = add_tree_node(handle, 0, &format!("Grid {}", document.root.id))?;
    tree_nodes.insert(root_id, document.root.id.clone());
    add_tree_children(handle, &document.root, root_id, tree_nodes)?;
    for panel in &document.panels {
        let panel_id = add_tree_node(handle, 0, &format!("Panel {}", panel.id))?;
        tree_nodes.insert(panel_id, panel_selection(&panel.id));
        add_tree_children(handle, &panel.root, panel_id, tree_nodes)?;
    }
    if let Some(selected) = selected {
        if let Some(node_id) = tree_nodes
            .iter()
            .find_map(|(node_id, id)| (id == selected).then_some(*node_id))
        {
            tree_action(handle, "layout_tree", TreeAction::SetSelected(node_id))?;
        }
    }
    Ok(())
}

fn add_tree_children(
    handle: &GuiHandle,
    container: &Container,
    parent: u32,
    tree_nodes: &mut HashMap<u32, String>,
) -> Result<(), String> {
    for node in &container.children {
        match node {
            Node::Container(child) => {
                let label = match child.layout {
                    ContainerLayout::Grid { .. } => format!("Grid {}", child.id),
                    ContainerLayout::Stack {
                        orientation: Orientation::Vertical,
                    } => format!("VStack {}", child.id),
                    ContainerLayout::Stack {
                        orientation: Orientation::Horizontal,
                    } => format!("HStack {}", child.id),
                };
                let tree_id = add_tree_node(handle, parent, &label)?;
                tree_nodes.insert(tree_id, child.id.clone());
                add_tree_children(handle, child, tree_id, tree_nodes)?;
            }
            Node::Control(control) => {
                let label = format!("{} {}", display_kind(&control.kind), control.id);
                let tree_id = add_tree_node(handle, parent, &label)?;
                tree_nodes.insert(tree_id, control.id.clone());
            }
        }
    }
    Ok(())
}

fn add_tree_node(handle: &GuiHandle, parent: u32, text: &str) -> Result<u32, String> {
    match tree_action(
        handle,
        "layout_tree",
        TreeAction::Add {
            parent,
            text: text.into(),
            options: String::new(),
        },
    )? {
        TreeReply::Id(id) => Ok(id),
        reply => Err(format!(
            "could not add layout tree item: {}",
            reply.as_text()
        )),
    }
}

fn display_kind(kind: &str) -> &str {
    ADD_TYPES
        .iter()
        .find_map(|(label, value)| (*value == kind).then_some(*label))
        .unwrap_or(kind)
}

fn select_node(
    document: &Document,
    main: &GuiHandle,
    canvas: &mut Canvas,
    properties: &GuiHandle,
    tree: &GuiHandle,
    tree_nodes: &HashMap<u32, String>,
    selected: &str,
) -> Result<(), String> {
    show_properties(document, properties, selected)?;
    // Selecting a panel (or anything inside it) must swap the canvas to that
    // surface: that is what makes panel editing visual instead of read-only in
    // the tree.
    render_canvas(document, canvas, selected)?;
    // A selection outside the viewport must not stay hidden: scroll to it.
    if scroll_into_view(document, canvas, selected) {
        position_canvas(document, canvas, selected)?;
    }
    if let Some(tree_id) = tree_nodes
        .iter()
        .find_map(|(tree_id, id)| (id == selected).then_some(*tree_id))
    {
        tree_action(tree, "layout_tree", TreeAction::SetSelected(tree_id))?;
    }
    update_canvas_status(main, document, selected, canvas);
    Ok(())
}

fn show_properties(document: &Document, handle: &GuiHandle, id: &str) -> Result<(), String> {
    if let Some(panel_id) = id.strip_prefix(PANEL_SELECTION_PREFIX) {
        let panel = document
            .panels
            .iter()
            .find(|panel| panel.id == panel_id)
            .ok_or_else(|| format!("panel `{panel_id}` no longer exists"))?;
        for (field, value) in [
            ("prop_id", panel.id.clone()),
            ("prop_kind", "Panel".to_string()),
            ("prop_text", String::new()),
            ("prop_class", panel.class.clone().unwrap_or_default()),
            ("prop_width", panel.width.to_string()),
            ("prop_height", panel.height.to_string()),
            ("prop_margin", String::new()),
            ("prop_gap", String::new()),
            ("prop_padding", String::new()),
            ("prop_rows", String::new()),
            ("prop_columns", String::new()),
            ("prop_onclick", String::new()),
            (
                "panel_position",
                match panel.position {
                    PanelPosition::Center => "center",
                    PanelPosition::TopLeft => "top-left",
                }
                .to_string(),
            ),
            ("panel_offset_x", panel.offset_x.to_string()),
            ("panel_offset_y", panel.offset_y.to_string()),
            (
                "panel_radius",
                panel.radius.map(|r| r.to_string()).unwrap_or_default(),
            ),
            ("panel_dismiss", panel.dismiss.to_string()),
            ("panel_visible", panel.visible.to_string()),
            ("panel_follow", panel.follow_window.to_string()),
            (
                "panel_onclose",
                panel.events.get("close").cloned().unwrap_or_default(),
            ),
            ("window_title", document.window.title.clone()),
            ("window_width", document.window.width.to_string()),
            ("window_height", document.window.height.to_string()),
            (
                "window_min_width",
                document.window.min_width.unwrap_or(document.window.width).to_string(),
            ),
            (
                "window_min_height",
                document.window.min_height.unwrap_or(document.window.height).to_string(),
            ),
            ("window_theme", document.window.theme.clone()),
            ("window_grid_step", document.designer.grid_step.to_string()),
        ] {
            set_text(handle, field, &value);
        }
        set_value(handle, "prop_align", 1)?;
        set_value(handle, "window_caption", if document.window.caption { 1 } else { 2 })?;
        layout_property_panel(handle, &visible_property_fields(document, id))?;
        return Ok(());
    }
    // A control inside a panel lives in the panel's root, not in the window's:
    // searching only `document.root` made every panel control look missing.
    let surface = surface_for_selection(document, id);
    let root = surface_root(document, &surface)?;
    let is_surface_root = id == root.id;
    let (kind, text, class, width, height, gap, padding, align, rows, columns, onclick) =
        if is_surface_root {
            container_properties(root)
        } else {
            match find_node(root, id) {
                Some(Node::Control(control)) => (
                    display_kind(&control.kind).to_string(),
                    control.text.clone(),
                    control.class.clone().unwrap_or_default(),
                    size_label(&control.width),
                    size_label(&control.height),
                    String::new(),
                    String::new(),
                    control
                        .alignment
                        .map(alignment_label)
                        .unwrap_or("Inherit")
                        .to_string(),
                    String::new(),
                    String::new(),
                    control.events.get("click").cloned().unwrap_or_default(),
                ),
                Some(Node::Container(container)) => container_properties(container),
                None => return Err(format!("layout item `{id}` no longer exists")),
            }
        };
    for (field, value) in [
        ("prop_id", id.to_string()),
        ("prop_kind", kind),
        ("prop_text", text),
        ("prop_class", class),
        ("prop_width", width),
        ("prop_height", height),
        ("prop_gap", gap),
        ("prop_padding", padding),
        (
            "prop_margin",
            if is_surface_root {
                "0".to_string()
            } else {
                match find_node(root, id) {
                    Some(Node::Control(control)) => control.margin.to_string(),
                    Some(Node::Container(container)) => container.margin.to_string(),
                    None => return Err(format!("layout item `{id}` no longer exists")),
                }
            },
        ),
        ("prop_rows", rows),
        ("prop_columns", columns),
        ("prop_onclick", onclick),
        ("window_title", document.window.title.clone()),
        ("window_width", document.window.width.to_string()),
        ("window_height", document.window.height.to_string()),
        (
            "window_min_width",
            document
                .window
                .min_width
                .unwrap_or(document.window.width)
                .to_string(),
        ),
        (
            "window_min_height",
            document
                .window
                .min_height
                .unwrap_or(document.window.height)
                .to_string(),
        ),
        ("window_theme", document.window.theme.clone()),
        ("window_grid_step", document.designer.grid_step.to_string()),
    ] {
        set_text(handle, field, &value);
    }
    let icon = if is_surface_root {
        String::new()
    } else {
        match find_node(root, id) {
            Some(Node::Control(control)) => control.icon.clone().unwrap_or_default(),
            _ => String::new(),
        }
    };
    set_text(handle, "prop_icon", &icon);
    let radius = match find_node(root, id) {
        Some(Node::Control(control)) => control
            .radius
            .map(|value| value.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    };
    set_text(handle, "prop_radius", &radius);
    let (sidebar_items, sidebar_expanded, sidebar_expand, sidebar_float, sidebar_anchor,
        sidebar_off_x, sidebar_off_y, sidebar_anim) = match find_node(root, id) {
        Some(Node::Control(control)) if control.kind == "sidebar" => (
            sidebar_items_text(&control.sidebar_items),
            control
                .expanded_width
                .map(|width| width.to_string())
                .unwrap_or_default(),
            control.expand_on_hover.to_string(),
            control.sidebar_float.to_string(),
            if control.sidebar_right { "right" } else { "left" }.to_string(),
            control.sidebar_offset_x.to_string(),
            control.sidebar_offset_y.to_string(),
            control.sidebar_animation_ms.to_string(),
        ),
        _ => (
            String::new(),
            String::new(),
            "false".to_string(),
            "false".to_string(),
            "left".to_string(),
            "0".to_string(),
            "0".to_string(),
            "0".to_string(),
        ),
    };
    set_text(handle, "prop_sidebar_items", &sidebar_items);
    set_text(handle, "prop_sidebar_expanded", &sidebar_expanded);
    set_text(handle, "prop_sidebar_expand", &sidebar_expand);
    let sidebar_always = match find_node(root, id) {
        Some(Node::Control(control)) if control.kind == "sidebar" => {
            control.sidebar_always_expanded.to_string()
        }
        _ => "false".to_string(),
    };
    set_text(handle, "prop_sidebar_always", &sidebar_always);
    set_text(handle, "prop_sidebar_float", &sidebar_float);
    set_text(handle, "prop_sidebar_anchor", &sidebar_anchor);
    set_text(handle, "prop_sidebar_offset_x", &sidebar_off_x);
    set_text(handle, "prop_sidebar_offset_y", &sidebar_off_y);
    set_text(handle, "prop_sidebar_animation", &sidebar_anim);
    let (sidebar_header, sidebar_footer, sidebar_header_fixed, sidebar_footer_fixed) =
        match find_node(root, id) {
            Some(Node::Control(control)) if control.kind == "sidebar" => (
                control.sidebar_header.clone(),
                control.sidebar_footer.clone(),
                control.sidebar_header_fixed.to_string(),
                control.sidebar_footer_fixed.to_string(),
            ),
            _ => (
                String::new(),
                String::new(),
                "true".to_string(),
                "true".to_string(),
            ),
        };
    set_text(handle, "prop_sidebar_header", &sidebar_header);
    set_text(handle, "prop_sidebar_footer", &sidebar_footer);
    set_text(handle, "prop_sidebar_header_fixed", &sidebar_header_fixed);
    set_text(handle, "prop_sidebar_footer_fixed", &sidebar_footer_fixed);
    set_value(handle, "window_caption", if document.window.caption { 1 } else { 2 })?;
    let (icon_size, icon_align) = if is_surface_root {
        (String::new(), 1)
    } else {
        match find_node(root, id) {
            Some(Node::Control(control)) => (
                control
                    .icon_size
                    .map(|size| size.to_string())
                    .unwrap_or_default(),
                if control.icon_right {
                    4
                } else if control.icon_center {
                    3
                } else {
                    1
                },
            ),
            _ => (String::new(), 1),
        }
    };
    set_text(handle, "prop_icon_size", &icon_size);
    set_value(handle, "prop_icon_align", icon_align)?;
    let text_align = if is_surface_root {
        1
    } else {
        match find_node(root, id) {
            Some(Node::Control(control)) => match control.text_align {
                Some(Alignment::Start) => 2,
                Some(Alignment::Center) => 3,
                Some(Alignment::End | Alignment::Stretch) => 4,
                None => 1,
            },
            _ => 1,
        }
    };
    set_value(handle, "prop_text_align", text_align)?;
    let alignment = CONTROL_ALIGNMENTS
        .iter()
        .position(|candidate| *candidate == align)
        .unwrap_or(0) as i32
        + 1;
    set_value(handle, "prop_align", alignment)?;
    set_event_values(handle, document, id)?;
    layout_property_panel(handle, &visible_property_fields(document, id))?;
    Ok(())
}

fn set_event_values(handle: &GuiHandle, document: &Document, id: &str) -> Result<(), String> {
    let is_window = id == document.root.id;
    let control_events = if is_window {
        None
    } else {
        let surface = surface_for_selection(document, id);
        let root = surface_root(document, &surface)?;
        match find_node(root, id) {
            Some(Node::Control(control)) => Some(&control.events),
            _ => None,
        }
    };
    for (field, _, event) in EVENT_FIELDS {
        let value = if is_window {
            document.window.events.get(*event)
        } else {
            control_events.and_then(|events| events.get(*event))
        };
        set_text(handle, field, value.map(String::as_str).unwrap_or(""));
    }
    let value = |event: &str| {
        if is_window {
            document.window.events.get(event)
        } else {
            None
        }
    };
    set_text(
        handle,
        "window_onclose",
        value("close").map(String::as_str).unwrap_or(""),
    );
    set_text(
        handle,
        "window_onsize",
        value("size").map(String::as_str).unwrap_or(""),
    );
    Ok(())
}

fn visible_property_fields(document: &Document, id: &str) -> HashSet<&'static str> {
    let mut fields = HashSet::from(["prop_id", "prop_kind"]);
    if id.starts_with(PANEL_SELECTION_PREFIX) {
        fields.extend([
            "prop_class",
            "prop_width",
            "prop_height",
            "panel_position",
            "panel_offset_x",
            "panel_offset_y",
            "panel_radius",
            "panel_dismiss",
            "panel_visible",
            "panel_follow",
            "panel_onclose",
        ]);
        return fields;
    }
    let surface = surface_for_selection(document, id);
    let Ok(root) = surface_root(document, &surface) else {
        return fields;
    };
    let is_root = id == root.id;
    let node = (!is_root).then(|| find_node(root, id)).flatten();
    match node {
        Some(Node::Control(control)) => {
            fields.extend([
                "prop_text",
                "prop_class",
                "prop_width",
                "prop_height",
                "prop_margin",
                "prop_align",
                "prop_text_align",
                "prop_radius",
            ]);
            if control.kind == "button" {
                fields.extend(["prop_icon", "prop_icon_size", "prop_icon_align", "prop_icon_browse"]);
            }
            if control.kind == "picture" {
                fields.insert("prop_picture_browse");
            }
            if control.kind == "sidebar" {
                fields.extend([
                    "prop_edit_sidebar",
                    "prop_sidebar_items",
                    "prop_sidebar_expanded",
                    "prop_sidebar_expand",
                    "prop_sidebar_always",
                    "prop_sidebar_float",
                    "prop_sidebar_anchor",
                    "prop_sidebar_offset_x",
                    "prop_sidebar_offset_y",
                    "prop_sidebar_animation",
                    "prop_sidebar_header",
                    "prop_sidebar_footer",
                    "prop_sidebar_header_fixed",
                    "prop_sidebar_footer_fixed",
                    "prop_onlink",
                ]);
            }
            for event in events_for_kind(&control.kind) {
                if let Some(field) = event_field(event) {
                    fields.insert(field);
                }
            }
        }
        Some(Node::Container(container)) => {
            fields.extend([
                "prop_class",
                "prop_width",
                "prop_height",
                "prop_margin",
                "prop_align",
                "prop_gap",
                "prop_padding",
            ]);
            if matches!(container.layout, ContainerLayout::Grid { .. }) {
                fields.extend(["prop_rows", "prop_columns"]);
            }
        }
        None if is_root => match surface {
            Surface::Window => {
                fields.extend([
                    "prop_align",
                    "prop_gap",
                    "prop_padding",
                    "prop_rows",
                    "prop_columns",
                    "window_title",
                    "window_width",
                    "window_height",
                    "window_min_width",
                    "window_min_height",
                    "window_theme",
                    "window_grid_step",
                    "window_caption",
                    "window_onclose",
                    "window_onsize",
                ]);
            }
            // The root of a panel is a container: class/size/margin/spacing,
            // not the window's fields.
            Surface::Panel(_) => {
                fields.extend([
                    "prop_class",
                    "prop_width",
                    "prop_height",
                    "prop_margin",
                    "prop_align",
                    "prop_gap",
                    "prop_padding",
                ]);
                if matches!(root.layout, ContainerLayout::Grid { .. }) {
                    fields.extend(["prop_rows", "prop_columns"]);
                }
            }
        },
        None => {}
    }
    fields
}

/// Height of the Properties dock and how far its rows are scrolled. The dock
/// is shorter than the longest field list on a 768 px screen, so the rows
/// scroll under a pinned footer with the Apply button. Only the editor thread
/// touches them; atomics just avoid threading two more values through.
static PROP_VIEW_H: AtomicI32 = AtomicI32::new(0);
static PROP_SCROLL: AtomicI32 = AtomicI32::new(0);
/// Pinned footer holding `apply_properties`.
const PROP_FOOTER_H: i32 = 48;

/// Lays out the rows for a new selection, scrolled back to the top.
fn layout_property_panel(handle: &GuiHandle, visible_fields: &HashSet<&str>) -> Result<(), String> {
    PROP_SCROLL.store(0, Ordering::Relaxed);
    place_property_rows(handle, visible_fields, 0)
}

/// Bottom of the area the rows may use (top of the pinned footer).
fn property_rows_bottom() -> i32 {
    PROP_VIEW_H.load(Ordering::Relaxed) - PROP_FOOTER_H
}

/// Shows the visible fields `scroll` px up; rows scrolled above the first
/// line or below the footer are hidden.
fn place_property_rows(
    handle: &GuiHandle,
    visible_fields: &HashSet<&str>,
    scroll: i32,
) -> Result<(), String> {
    let bottom = property_rows_bottom();
    let mut y = PROP_TOP - scroll;
    for field in PROPERTY_FIELDS {
        let listed = visible_fields.contains(field);
        let shown = listed && y >= PROP_TOP && y + PROP_ROW <= bottom;
        for id in [format!("{field}_label"), (*field).to_string()] {
            send(
                handle,
                GuiCmd::UpdateControl {
                    id,
                    update: ark_gui::ControlUpdate {
                        visible: Some(shown),
                        y: shown.then_some(y),
                        ..Default::default()
                    },
                },
            )?;
        }
        if listed {
            y += PROP_ROW;
        }
    }
    Ok(())
}

/// Largest scroll that still fills the rows area, in whole rows.
fn max_property_scroll(rows: usize, bottom: i32) -> i32 {
    let view_rows = ((bottom - PROP_TOP) / PROP_ROW).max(1);
    (rows as i32 - view_rows).max(0) * PROP_ROW
}

/// Mouse wheel over the Properties dock: two rows per notch.
fn scroll_properties(
    handle: &GuiHandle,
    visible_fields: &HashSet<&str>,
    delta: i32,
) -> Result<(), String> {
    let max = max_property_scroll(visible_fields.len(), property_rows_bottom());
    let old = PROP_SCROLL.load(Ordering::Relaxed);
    // 120 = one notch; fast wheels send several notches in one event.
    let rows = (delta.abs() + 59) / 60;
    let new = (old - delta.signum() * rows * PROP_ROW).clamp(0, max);
    if new != old {
        PROP_SCROLL.store(new, Ordering::Relaxed);
        place_property_rows(handle, visible_fields, new)?;
    }
    Ok(())
}

fn container_properties(
    container: &Container,
) -> (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
) {
    let (kind, rows, columns) = match container.layout {
        ContainerLayout::Grid { rows, columns } => {
            ("Grid".to_string(), rows.to_string(), columns.to_string())
        }
        ContainerLayout::Stack {
            orientation: Orientation::Vertical,
        } => ("VStack".into(), String::new(), String::new()),
        ContainerLayout::Stack {
            orientation: Orientation::Horizontal,
        } => ("HStack".into(), String::new(), String::new()),
    };
    let alignment = match container.alignment {
        Alignment::Start => "Start",
        Alignment::Center => "Center",
        Alignment::End => "End",
        Alignment::Stretch => "Stretch",
    };
    (
        kind,
        String::new(),
        container.class.clone().unwrap_or_default(),
        size_label(&container.width),
        size_label(&container.height),
        container.gap.to_string(),
        container.padding.to_string(),
        alignment.to_string(),
        rows,
        columns,
        String::new(),
    )
}

fn apply_properties(
    document: &Document,
    handle: &GuiHandle,
    selected: &str,
) -> Result<(Document, String), String> {
    let mut candidate = document.clone();
    let window_width = parse_positive_i32(&query_text(handle, "window_width")?, "window width")?;
    let window_height = parse_positive_i32(&query_text(handle, "window_height")?, "window height")?;
    let min_width =
        parse_nonnegative_i32(&query_text(handle, "window_min_width")?, "minimum width")?;
    let min_height =
        parse_nonnegative_i32(&query_text(handle, "window_min_height")?, "minimum height")?;
    apply_window_dimensions(
        &mut candidate,
        window_width,
        window_height,
        min_width,
        min_height,
    );
    candidate.window.title = query_text(handle, "window_title")?;
    candidate.window.caption = query_value(handle, "window_caption").unwrap_or(1) != 2;
    candidate.window.theme = query_text(handle, "window_theme")?
        .trim()
        .to_ascii_lowercase();
    candidate.designer.grid_step =
        parse_nonnegative_i32(&query_text(handle, "window_grid_step")?, "grid step")?;
    if selected == document.root.id {
        for (field, event) in [("window_onclose", "close"), ("window_onsize", "size")] {
            let handler = query_text(handle, field)?.trim().to_string();
            if handler.is_empty() {
                candidate.window.events.remove(event);
            } else {
                if !handler
                    .chars()
                    .all(|c| c == '_' || c.is_ascii_alphanumeric())
                {
                    return Err(format!("invalid handler name `{handler}`"));
                }
                candidate
                    .window
                    .events
                    .insert(event.to_string(), handler);
            }
        }
    }

    // Renaming: the `ID` field is editable and is applied with the rest. The
    // final `validate()` rejects an empty/duplicate/invalid identifier.
    let wanted_id = query_text(handle, "prop_id")?.trim().to_string();
    if wanted_id.is_empty() {
        return Err("ID cannot be empty".into());
    }

    if let Some(panel_id) = selected.strip_prefix(PANEL_SELECTION_PREFIX) {
        let panel = candidate
            .panels
            .iter_mut()
            .find(|panel| panel.id == panel_id)
            .ok_or_else(|| format!("panel `{panel_id}` no longer exists"))?;
        apply_panel_properties(panel, handle)?;
        candidate.version = 3;
    } else {
        let surface = surface_for_selection(&candidate, selected);
        let is_root = selected == surface_root(&candidate, &surface)?.id;
        let root = surface_root_mut(&mut candidate, &surface)?;
        if is_root {
            apply_container_properties(root, handle)?;
        } else {
            match find_node_mut(root, selected) {
                Some(Node::Control(control)) => apply_control_properties(control, handle)?,
                Some(Node::Container(container)) => apply_container_properties(container, handle)?,
                None => return Err(format!("layout item `{selected}` no longer exists")),
            }
        }
    }
    // The ID is applied after the other properties, while `selected` still
    // points at the old id.
    let next_selected = rename_selected(&mut candidate, selected, &wanted_id)
        .unwrap_or_else(|| selected.to_string());
    candidate.validate()?;
    if ark_gui::theme_by_name(&candidate.window.theme).is_none() {
        return Err(format!("unknown theme `{}`", candidate.window.theme));
    }
    Ok((candidate, next_selected))
}

/// Renames the selected panel/container/control in place. Returns the new
/// selection id, or `None` when the selection no longer exists.
fn rename_selected(document: &mut Document, selected: &str, new_id: &str) -> Option<String> {
    if new_id.is_empty() {
        return None;
    }
    if let Some(panel_id) = selected.strip_prefix(PANEL_SELECTION_PREFIX) {
        let panel = document
            .panels
            .iter_mut()
            .find(|panel| panel.id == panel_id)?;
        panel.id = new_id.to_string();
        return Some(panel_selection(new_id));
    }
    let surface = surface_for_selection(document, selected);
    let root = surface_root_mut(document, &surface).ok()?;
    if selected == root.id {
        root.id = new_id.to_string();
        return Some(new_id.to_string());
    }
    match find_node_mut(root, selected)? {
        Node::Control(control) => control.id = new_id.to_string(),
        Node::Container(container) => container.id = new_id.to_string(),
    }
    Some(new_id.to_string())
}

fn apply_window_dimensions(
    document: &mut Document,
    width: i32,
    height: i32,
    min_width: i32,
    min_height: i32,
) {
    document.window.width = width;
    document.window.height = height;
    document.window.min_width = Some(min_width);
    document.window.min_height = Some(min_height);
}

fn apply_control_properties(control: &mut Control, handle: &GuiHandle) -> Result<(), String> {
    control.text = query_text(handle, "prop_text")?;
    control.class = optional_text(query_text(handle, "prop_class")?);
    let radius = query_text(handle, "prop_radius")?.trim().to_string();
    control.radius = if radius.is_empty() {
        None
    } else {
        Some(parse_nonnegative_i32(&radius, "corner radius")?)
    };
    if control.kind == "sidebar" {
        control.sidebar_items =
            parse_sidebar_items(&query_text(handle, "prop_sidebar_items")?);
        let expanded = query_text(handle, "prop_sidebar_expanded")?
            .trim()
            .to_string();
        control.expanded_width = if expanded.is_empty() {
            None
        } else {
            Some(parse_nonnegative_i32(&expanded, "expanded width")?)
        };
        control.expand_on_hover =
            parse_bool_text(&query_text(handle, "prop_sidebar_expand")?, "expand on hover")?;
        control.sidebar_always_expanded =
            parse_bool_text(&query_text(handle, "prop_sidebar_always")?, "always expanded")?;
        control.sidebar_float =
            parse_bool_text(&query_text(handle, "prop_sidebar_float")?, "float")?;
        control.sidebar_right = query_text(handle, "prop_sidebar_anchor")?
            .trim()
            .eq_ignore_ascii_case("right");
        control.sidebar_offset_x =
            parse_nonnegative_i32(&query_text(handle, "prop_sidebar_offset_x")?, "offset X")?;
        control.sidebar_offset_y =
            parse_nonnegative_i32(&query_text(handle, "prop_sidebar_offset_y")?, "offset Y")?;
        control.sidebar_animation_ms = parse_nonnegative_i32(
            &query_text(handle, "prop_sidebar_animation")?,
            "animation ms",
        )?;
        control.sidebar_header = query_text(handle, "prop_sidebar_header")?;
        control.sidebar_footer = query_text(handle, "prop_sidebar_footer")?;
        control.sidebar_header_fixed =
            parse_bool_text(&query_text(handle, "prop_sidebar_header_fixed")?, "header fixed")?;
        control.sidebar_footer_fixed =
            parse_bool_text(&query_text(handle, "prop_sidebar_footer_fixed")?, "footer fixed")?;
    }
    if control.kind == "button" {
        control.icon = optional_text(query_text(handle, "prop_icon")?);
        let size = query_text(handle, "prop_icon_size")?.trim().to_string();
        control.icon_size = if size.is_empty() {
            None
        } else {
            Some(parse_positive_i32(&size, "icon size")?)
        };
        let align = query_value(handle, "prop_icon_align").unwrap_or(1);
        control.icon_right = align == 4;
        control.icon_center = align == 3;
    }
    apply_control_dimensions(
        control,
        parse_size_property(&query_text(handle, "prop_width")?)?,
        parse_size_property(&query_text(handle, "prop_height")?)?,
    );
    control.margin = parse_insets_property(&query_text(handle, "prop_margin")?, "margin")?;
    control.alignment = parse_control_alignment(&query_text(handle, "prop_align")?)?;
    control.text_align = match query_value(handle, "prop_text_align").unwrap_or(1) {
        2 => Some(Alignment::Start),
        3 => Some(Alignment::Center),
        4 => Some(Alignment::End),
        _ => None,
    };
    for event in events_for_kind(&control.kind) {
        let Some(field) = event_field(event) else {
            continue;
        };
        let handler = query_text(handle, field)?.trim().to_string();
        if handler.is_empty() {
            control.events.remove(*event);
        } else {
            control.set_event(*event, &handler)?;
        }
    }
    Ok(())
}

fn apply_control_dimensions(control: &mut Control, width: SizeSpec, height: SizeSpec) {
    control.width = width;
    control.height = height;
}

fn apply_container_properties(container: &mut Container, handle: &GuiHandle) -> Result<(), String> {
    container.class = optional_text(query_text(handle, "prop_class")?);
    container.width = parse_size_property(&query_text(handle, "prop_width")?)?;
    container.height = parse_size_property(&query_text(handle, "prop_height")?)?;
    container.margin = parse_insets_property(&query_text(handle, "prop_margin")?, "margin")?;
    container.gap = parse_nonnegative_i32(&query_text(handle, "prop_gap")?, "spacing")?;
    container.padding = parse_insets_property(&query_text(handle, "prop_padding")?, "padding")?;
    container.alignment = parse_alignment(&query_text(handle, "prop_align")?)?;
    if let ContainerLayout::Grid { rows, columns } = &mut container.layout {
        *rows = parse_grid_dimension(&query_text(handle, "prop_rows")?, *rows)?;
        *columns = parse_grid_dimension(&query_text(handle, "prop_columns")?, *columns)?;
    }
    Ok(())
}

fn apply_panel_properties(panel: &mut PanelSpec, handle: &GuiHandle) -> Result<(), String> {
    panel.width = parse_positive_i32(&query_text(handle, "prop_width")?, "panel width")?;
    panel.height = parse_positive_i32(&query_text(handle, "prop_height")?, "panel height")?;
    panel.class = optional_text(query_text(handle, "prop_class")?);
    panel.position = match query_text(handle, "panel_position")?.trim().to_ascii_lowercase().as_str() {
        "top-left" | "topleft" => PanelPosition::TopLeft,
        _ => PanelPosition::Center,
    };
    panel.offset_x = parse_signed_i32(&query_text(handle, "panel_offset_x")?, "offset X")?;
    panel.offset_y = parse_signed_i32(&query_text(handle, "panel_offset_y")?, "offset Y")?;
    let radius = query_text(handle, "panel_radius")?;
    panel.radius = if radius.trim().is_empty() {
        None
    } else {
        Some(parse_nonnegative_i32(&radius, "panel radius")?)
    };
    panel.dismiss = parse_bool_text(&query_text(handle, "panel_dismiss")?, "dismiss")?;
    panel.visible = parse_bool_text(&query_text(handle, "panel_visible")?, "visible")?;
    panel.follow_window = parse_bool_text(&query_text(handle, "panel_follow")?, "follow window")?;
    let handler = query_text(handle, "panel_onclose")?.trim().to_string();
    if handler.is_empty() {
        panel.events.remove("close");
    } else {
        if !handler.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) {
            return Err(format!("invalid handler name `{handler}`"));
        }
        panel.events.insert("close".to_string(), handler);
    }
    Ok(())
}

fn parse_bool_text(value: &str, label: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" => Ok(true),
        "false" | "no" | "0" => Ok(false),
        other => Err(format!("{label} must be true or false, got `{other}`")),
    }
}

fn parse_signed_i32(value: &str, label: &str) -> Result<i32, String> {
    let parsed = value
        .trim()
        .parse::<i32>()
        .map_err(|_| format!("{label} must be an integer"))?;
    if parsed.abs() > ark_ui::MAX_DIMENSION {
        return Err(format!(
            "{label} must be between -{} and {}",
            ark_ui::MAX_DIMENSION, ark_ui::MAX_DIMENSION
        ));
    }
    Ok(parsed)
}

fn parse_grid_dimension(value: &str, fallback: usize) -> Result<usize, String> {
    let parsed = if value.trim().is_empty() {
        fallback
    } else {
        value
            .trim()
            .parse::<usize>()
            .map_err(|_| "grid rows and columns must be positive integers")?
    };
    if !(1..=64).contains(&parsed) {
        Err("grid rows and columns must be between 1 and 64".into())
    } else {
        Ok(parsed)
    }
}

fn parse_positive_i32(value: &str, label: &str) -> Result<i32, String> {
    let parsed = value
        .trim()
        .parse::<i32>()
        .map_err(|_| format!("{label} must be a positive integer"))?;
    if parsed < 1 || parsed > ark_ui::MAX_DIMENSION {
        Err(format!(
            "{label} must be between 1 and {}",
            ark_ui::MAX_DIMENSION
        ))
    } else {
        Ok(parsed)
    }
}

fn parse_insets_property(value: &str, label: &str) -> Result<Insets, String> {
    Insets::parse(value).map_err(|error| format!("{label}: {error}"))
}

fn parse_nonnegative_i32(value: &str, label: &str) -> Result<i32, String> {
    let parsed = value
        .trim()
        .parse::<i32>()
        .map_err(|_| format!("{label} must be a non-negative integer"))?;
    if parsed < 0 || parsed > ark_ui::MAX_DIMENSION {
        Err(format!(
            "{label} must be between 0 and {}",
            ark_ui::MAX_DIMENSION
        ))
    } else {
        Ok(parsed)
    }
}

fn parse_size_property(value: &str) -> Result<SizeSpec, String> {
    let value = value.trim();
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(SizeSpec::Auto),
        "hug" => Ok(SizeSpec::Hug),
        "fill" => Ok(SizeSpec::Fill),
        _ if value.ends_with('%') => {
            let percent = value[..value.len() - 1]
                .parse::<u8>()
                .map_err(|_| "percentage must be between 1% and 100%")?;
            if (1..=100).contains(&percent) {
                Ok(SizeSpec::Percent(percent))
            } else {
                Err("percentage must be between 1% and 100%".into())
            }
        }
        _ => {
            let dimension = parse_positive_i32(value, "size")?;
            Ok(SizeSpec::Fixed(dimension))
        }
    }
}

fn parse_alignment(value: &str) -> Result<Alignment, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "start" => Ok(Alignment::Start),
        "center" => Ok(Alignment::Center),
        "end" => Ok(Alignment::End),
        "stretch" => Ok(Alignment::Stretch),
        _ => Err("choose Start, Center, End, or Stretch".into()),
    }
}

fn parse_control_alignment(value: &str) -> Result<Option<Alignment>, String> {
    if value.trim().eq_ignore_ascii_case("inherit") {
        Ok(None)
    } else {
        parse_alignment(value).map(Some)
    }
}

fn alignment_label(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::Start => "Start",
        Alignment::Center => "Center",
        Alignment::End => "End",
        Alignment::Stretch => "Stretch",
    }
}

fn optional_text(value: String) -> Option<String> {
    let value = value.trim().to_string();
    (!value.is_empty()).then_some(value)
}

fn size_label(size: &SizeSpec) -> String {
    match size {
        SizeSpec::Auto => "Auto".into(),
        SizeSpec::Hug => "Hug".into(),
        SizeSpec::Fill => "Fill".into(),
        SizeSpec::Fixed(value) => value.to_string(),
        SizeSpec::Percent(value) => format!("{value}%"),
    }
}

fn tree_action(handle: &GuiHandle, id: &str, action: TreeAction) -> Result<TreeReply, String> {
    let (reply, receiver) = mpsc::channel();
    handle
        .cmd_tx
        .send(GuiCmd::Tree {
            id: id.into(),
            action,
            reply,
        })
        .map_err(|error| error.to_string())?;
    post(handle);
    receiver
        .recv_timeout(Duration::from_secs(2))
        .map_err(|error| format!("layout tree is unavailable: {error}"))
}

fn hit_test(
    document: &Document,
    x: i32,
    y: i32,
    selected: &str,
    canvas: &Canvas,
) -> Result<Option<String>, String> {
    // Canvas client coordinates -> design surface coordinates (undo zoom).
    let x = ((x - CANVAS_PAD + canvas.scroll.x) as f32 / canvas.zoom).round() as i32;
    let y = ((y - CANVAS_PAD + canvas.scroll.y) as f32 / canvas.zoom).round() as i32;
    let (width, height) = surface_size(document, &surface_for_selection(document, selected));
    if x < 0 || y < 0 || x >= width || y >= height {
        return Ok(None);
    }
    Ok(surface_items(document, &surface_for_selection(document, selected))?
        .into_iter()
        .rev()
        .find(|item| {
            item.rect.x <= x
                && item.rect.y <= y
                && x < item.rect.x + item.rect.width
                && y < item.rect.y + item.rect.height
        })
        .map(|item| item.id))
}

fn save_document(document: &Document, handle: &GuiHandle) -> Result<PathBuf, String> {
    document.validate()?;
    let requested = query_text(handle, "filename")?;
    if requested.trim().is_empty() {
        return Err("enter a file name before saving".into());
    }
    let mut target = PathBuf::from(requested.trim());
    if target.extension().is_none() {
        target.set_extension("arkui");
    }
    write_document(document, handle, &target)
}

fn write_document(
    document: &Document,
    handle: &GuiHandle,
    target: &Path,
) -> Result<PathBuf, String> {
    std::fs::write(target, document.to_text()?)
        .map_err(|error| format!("cannot save {}: {error}", target.display()))?;
    set_text(handle, "filename", &target.to_string_lossy());
    Ok(target.to_path_buf())
}

fn edit_sidebar_items(
    _parent: HWND,
    document: &Document,
    selected: &str,
) -> Result<Option<Vec<SidebarItem>>, String> {
    let mut items = find_node(&document.root, selected)
        .and_then(|node| match node {
            Node::Control(control) if control.kind == "sidebar" => {
                Some(control.sidebar_items.clone())
            }
            _ => None,
        })
        .or_else(|| {
            document.panels.iter().find_map(|panel| {
                find_node(&panel.root, selected).and_then(|node| match node {
                    Node::Control(control) if control.kind == "sidebar" => {
                        Some(control.sidebar_items.clone())
                    }
                    _ => None,
                })
            })
        })
        .ok_or_else(|| "select a Sidebar first".to_string())?;

    let mut window = GuiWindow::new("Sidebar items", 680, 560);
    window.native_title_bar = true;
    window.theme = designer_theme();
    window.add_control(GuiControl::label(
        "items_label", "Items", 14, 16, 220, 20,
    ));
    let mut list = GuiControl::listbox("items", 14, 40, 260, 400);
    list.items = sidebar_list_labels(&items);
    list.value = if items.is_empty() { 0 } else { 1 };
    window.add_control(list);

    for (id, label, y) in [
        ("item_text", "Text", 40),
        ("item_icon", "Icon / image", 82),
        ("item_badge", "Badge", 124),
        ("item_link", "Link", 166),
        ("item_handler", "On click handler", 208),
        ("item_onchange", "On change handler", 250),
        ("item_height", "Height (px)", 334),
    ] {
        window.add_control(GuiControl::label(
            &format!("{id}_label"),
            label,
            292,
            y + 3,
            110,
            20,
        ));
        window.add_control(GuiControl::edit(id, "", 408, y, 246, 26));
    }
    window.add_control(GuiControl::button(
        "item_icon_browse",
        "Browse...",
        592,
        80,
        62,
        28,
    ));
    window.add_control(GuiControl::label(
        "item_kind_label", "Kind", 292, 379, 110, 20,
    ));
    let mut kind = GuiControl::dropdownlist("item_kind", 408, 376, 160, 26);
    kind.items = vec!["Item".into(), "Section".into(), "Divider".into()];
    kind.value = 1;
    window.add_control(kind);

    for (id, label, x, w) in [
        ("item_add", "Add", 14, 58),
        ("item_delete", "Delete", 78, 70),
        ("item_up", "Up", 154, 48),
        ("item_down", "Down", 208, 58),
    ] {
        window.add_control(GuiControl::button(id, label, x, 456, w, 30));
    }
    window.add_control(GuiControl::button(
        "item_apply", "Apply", 292, 456, 110, 30,
    ));
    window.add_control(GuiControl::button(
        "item_close", "Close", 414, 456, 110, 30,
    ));
    window.add_control(GuiControl::label(
        "item_hint",
        "Select an item; Apply saves the current item. Close applies and closes.",
        14,
        500,
        640,
        22,
    ));

    let handle = ark_gui::spawn(window);
    let mut current = if items.is_empty() { None } else { Some(0usize) };
    send(&handle, GuiCmd::SetItems {
        id: "items".into(),
        items: sidebar_list_labels(&items),
    })?;
    if let Some(index) = current {
        set_value(&handle, "items", index as i32 + 1)?;
        load_sidebar_item_fields(&handle, &items[index])?;
    }
    loop {
        while let Ok(event) = handle.event_rx.try_recv() {
            match event.event.as_ref() {
                "close" => {
                    handle.close();
                    return Ok(Some(items));
                }
                "change" if event.control_id == "items" => {
                    let value = query_value(&handle, "items").unwrap_or(0);
                    if value > 0 && (value as usize) <= items.len() {
                        current = Some(value as usize - 1);
                        load_sidebar_item_fields(&handle, &items[current.unwrap()])?;
                    }
                }
                "click" => match event.control_id.as_str() {
                    "item_icon_browse" => {
                        let current_icon = query_text(&handle, "item_icon")?;
                        if let Some(path) = browse_image_file(&current_icon, "Sidebar icon")? {
                            set_text(&handle, "item_icon", &path);
                        }
                    }
                    "item_add" => {
                        if let Some(index) = current {
                            apply_sidebar_item_fields(&handle, &mut items[index])?;
                        }
                        items.push(SidebarItem {
                            text: "New item".into(),
                            ..SidebarItem::default()
                        });
                        current = Some(items.len() - 1);
                        refresh_sidebar_list(&handle, &items, current)?;
                        load_sidebar_item_fields(&handle, &items[current.unwrap()])?;
                    }
                    "item_delete" => {
                        if let Some(index) = current {
                            items.remove(index);
                            current = if items.is_empty() {
                                None
                            } else {
                                Some(index.min(items.len() - 1))
                            };
                            refresh_sidebar_list(&handle, &items, current)?;
                            if let Some(index) = current {
                                load_sidebar_item_fields(&handle, &items[index])?;
                            }
                        }
                    }
                    "item_up" => {
                        if let Some(index) = current {
                            if index > 0 {
                                items.swap(index, index - 1);
                                current = Some(index - 1);
                                refresh_sidebar_list(&handle, &items, current)?;
                                load_sidebar_item_fields(&handle, &items[index - 1])?;
                            }
                        }
                    }
                    "item_down" => {
                        if let Some(index) = current {
                            if index + 1 < items.len() {
                                items.swap(index, index + 1);
                                current = Some(index + 1);
                                refresh_sidebar_list(&handle, &items, current)?;
                                load_sidebar_item_fields(&handle, &items[index + 1])?;
                            }
                        }
                    }
                    "item_apply" => {
                        if let Some(index) = current {
                            apply_sidebar_item_fields(&handle, &mut items[index])?;
                            refresh_sidebar_list(&handle, &items, current)?;
                        }
                    }
                    "item_close" => {
                        handle.close();
                        return Ok(Some(items));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn sidebar_list_labels(items: &[SidebarItem]) -> Vec<String> {
    items
        .iter()
        .map(|item| {
            if item.divider {
                "— divider —".to_string()
            } else if item.section {
                format!("[{}]", item.text)
            } else {
                format!("{}  {}", item.icon.as_deref().unwrap_or("•"), item.text)
            }
        })
        .collect()
}

fn refresh_sidebar_list(
    handle: &GuiHandle,
    items: &[SidebarItem],
    current: Option<usize>,
) -> Result<(), String> {
    send(handle, GuiCmd::SetItems {
        id: "items".into(),
        items: sidebar_list_labels(items),
    })?;
    if let Some(index) = current {
        set_value(handle, "items", index as i32 + 1)?;
    }
    Ok(())
}

fn load_sidebar_item_fields(handle: &GuiHandle, item: &SidebarItem) -> Result<(), String> {
    set_text(handle, "item_text", &item.text);
    set_text(handle, "item_icon", item.icon.as_deref().unwrap_or(""));
    set_text(handle, "item_badge", item.badge.as_deref().unwrap_or(""));
    set_text(handle, "item_link", item.link.as_deref().unwrap_or(""));
    set_text(handle, "item_handler", item.handler.as_deref().unwrap_or(""));
    set_text(handle, "item_onchange", item.on_change.as_deref().unwrap_or(""));
    set_text(
        handle,
        "item_height",
        &item.height.map(|h| h.to_string()).unwrap_or_default(),
    );
    set_value(
        handle,
        "item_kind",
        if item.divider {
            3
        } else if item.section {
            2
        } else {
            1
        },
    )
}

fn apply_sidebar_item_fields(handle: &GuiHandle, item: &mut SidebarItem) -> Result<(), String> {
    item.text = query_text(handle, "item_text")?;
    item.icon = optional_text(query_text(handle, "item_icon")?);
    item.badge = optional_text(query_text(handle, "item_badge")?);
    item.link = optional_text(query_text(handle, "item_link")?);
    item.handler = optional_text(query_text(handle, "item_handler")?);
    item.on_change = optional_text(query_text(handle, "item_onchange")?);
    let height = query_text(handle, "item_height")?.trim().to_string();
    item.height = if height.is_empty() {
        None
    } else {
        Some(parse_nonnegative_i32(&height, "item height")?)
    };
    item.section = query_value(handle, "item_kind").unwrap_or(1) == 2;
    item.divider = query_value(handle, "item_kind").unwrap_or(1) == 3;
    Ok(())
}

fn browse_image_file(current: &str, title: &str) -> Result<Option<String>, String> {
    let initial = if current.trim().is_empty() {
        std::env::current_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    } else {
        dialog_initial_path(Path::new(current.trim()))
            .to_string_lossy()
            .to_string()
    };
    let selected = ark_win::dialog::file_dialog(&ark_win::dialog::FileDialogOptions {
        kind: 0,
        flags: 1 | 2, // they exist
        owner: Some(unsafe { ark_win::GetForegroundWindow() }),
        initial: &initial,
        title,
        filter: "Images (*.png; *.ico; *.jpg; *.jpeg; *.bmp)",
    })?;
    Ok(selected.first().cloned())
}

fn open_document_dialog(current_path: &Path) -> Result<Option<(Document, PathBuf)>, String> {
    let initial_path = dialog_initial_path(current_path);
    let initial = initial_path.to_string_lossy();
    let selected = ark_win::dialog::file_dialog(&ark_win::dialog::FileDialogOptions {
        kind: 0,
        flags: 1 | 2, // they exist
        owner: Some(unsafe { ark_win::GetForegroundWindow() }),
        initial: &initial,
        title: "Open .arkui document",
        filter: "ARKUI documents (*.arkui)",
    })?;
    let Some(filename) = selected.first() else {
        return Ok(None);
    };
    let path = PathBuf::from(filename);
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let document =
        Document::parse(&source).map_err(|error| format!("{}: {error}", path.display()))?;
    document.validate()?;
    Ok(Some((document, path)))
}

fn open_skin_dialog(current_path: &Path) -> Result<Option<(Skin, PathBuf)>, String> {
    let initial_path = dialog_initial_path(current_path);
    let initial = initial_path.to_string_lossy();
    let selected = ark_win::dialog::file_dialog(&ark_win::dialog::FileDialogOptions {
        kind: 0,
        flags: 1 | 2, // they exist
        owner: Some(unsafe { ark_win::GetForegroundWindow() }),
        initial: &initial,
        title: "Load .arkskin style",
        filter: "ARK skin files (*.arkskin)",
    })?;
    let Some(filename) = selected.first() else {
        return Ok(None);
    };
    let path = PathBuf::from(filename);
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let skin = Skin::parse(&source);
    Ok(Some((skin, path)))
}

fn save_document_as(
    document: &Document,
    current_path: &Path,
    handle: &GuiHandle,
) -> Result<Option<PathBuf>, String> {
    let initial_path = dialog_initial_path(current_path);
    let initial = initial_path.to_string_lossy();
    let selected = ark_win::dialog::file_dialog(&ark_win::dialog::FileDialogOptions {
        kind: b'S',
        flags: 2 | 16, // the folder exists, asks before replacing
        owner: Some(unsafe { ark_win::GetForegroundWindow() }),
        initial: &initial,
        title: "Save .arkui document",
        filter: "ARKUI documents (*.arkui)",
    })?;
    let Some(filename) = selected.first() else {
        return Ok(None);
    };
    let mut target = PathBuf::from(filename);
    if target.extension().is_none() {
        target.set_extension("arkui");
    }
    set_text(handle, "filename", &target.to_string_lossy());
    save_document(document, handle).map(Some)
}

fn is_unsaved(document: &Document, saved_text: &str) -> bool {
    match document.to_text() {
        Ok(text) => text != saved_text,
        Err(_) => true,
    }
}

fn filename_box_path(requested: &str) -> Option<PathBuf> {
    let requested = requested.trim();
    if requested.is_empty() {
        return None;
    }
    let mut path = PathBuf::from(requested);
    if path.extension().is_none() {
        path.set_extension("arkui");
    }
    Some(path)
}

fn read_filename_box(handle: &GuiHandle) -> Option<PathBuf> {
    filename_box_path(&query_text(handle, "filename").ok()?)
}

fn confirm_unsaved(
    main: &GuiHandle,
    document: &Document,
    path: &mut PathBuf,
    saved_text: &mut String,
    disk_backed: &mut bool,
) -> bool {
    let dirty = is_unsaved(document, saved_text);
    let typed = if dirty && *disk_backed {
        read_filename_box(main)
    } else {
        None
    };
    let prompt_path = typed.clone().unwrap_or_else(|| path.clone());
    let answer = if dirty {
        ask_unsaved(main.hwnd, &prompt_path, "AutoRustKey UI Designer")
    } else {
        UnsavedAnswer::Cancel
    };
    match decide_unsaved(dirty, answer, *disk_backed) {
        UnsavedAction::Proceed => true,
        UnsavedAction::Stay => false,
        UnsavedAction::Save => {
            let target = typed.unwrap_or_else(|| path.clone());
            match write_document(document, main, &target) {
                Ok(saved) => {
                    *path = saved;
                    store_last_file(Some(path.as_path()));
                    *disk_backed = true;
                    *saved_text = document.to_text().unwrap_or_default();
                    set_text(main, "status", &format!("Saved {}", path.display()));
                    true
                }
                Err(error) => {
                    set_text(main, "status", &error);
                    false
                }
            }
        }
        UnsavedAction::SaveAs => match save_document_as(document, path.as_path(), main) {
            Ok(Some(saved)) => {
                *path = saved;
                store_last_file(Some(path.as_path()));
                *disk_backed = true;
                *saved_text = document.to_text().unwrap_or_default();
                set_text(main, "status", &format!("Saved {}", path.display()));
                true
            }
            Ok(None) => {
                set_text(main, "status", "Save As cancelled");
                false
            }
            Err(error) => {
                set_text(main, "status", &error);
                false
            }
        },
    }
}

fn dialog_initial_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

fn show_tool_window(handle: &GuiHandle) -> Result<(), String> {
    send(
        handle,
        GuiCmd::ShowWindow {
            x: None,
            y: None,
            w: None,
            h: None,
            center: false,
            no_activate: false,
            state: 0,
        },
    )
}

fn hide_tool_window(handle: &GuiHandle) -> Result<(), String> {
    send(
        handle,
        GuiCmd::ShowWindow {
            x: None,
            y: None,
            w: None,
            h: None,
            center: false,
            no_activate: false,
            state: 4,
        },
    )
}

/// Shared by the `Delete selected` button and the Delete key.
#[allow(clippy::too_many_arguments)]
fn delete_selected_action(
    document: &mut Document,
    main: &GuiHandle,
    toolbox: &GuiHandle,
    tree: &GuiHandle,
    properties: &GuiHandle,
    previews: &mut Vec<PreviewWindow>,
    canvas: &mut Canvas,
    tree_nodes: &mut HashMap<u32, String>,
    selected: &mut String,
) -> Result<(), String> {
    match remove_selected(document, selected) {
        Ok(next) => {
            *selected = next;
            refresh_document(
                document,
                main,
                toolbox,
                tree,
                properties,
                previews,
                canvas,
                tree_nodes,
                selected,
            )?;
            set_text(main, "status", "Removed the selected layout item");
        }
        Err(error) => set_text(main, "status", &error),
    }
    Ok(())
}

/// Shows the control-name tooltip under the palette button at `(x, y)`.
fn update_palette_tip(main: &GuiHandle, x: i32, y: i32) -> Result<(), String> {
    match palette_hover(x, y) {
        Some((label, rect)) => {
            set_text(main, "palette_tip", label);
            let width = (label.chars().count() as i32 * 7 + 20).max(40);
            send(
                main,
                GuiCmd::UpdateControl {
                    id: "palette_tip".into(),
                    update: ark_gui::ControlUpdate {
                        x: Some(rect.x),
                        y: Some(TOOLBAR_H + 2),
                        w: Some(width),
                        h: Some(20),
                        visible: Some(true),
                        ..Default::default()
                    },
                },
            )
        }
        None => send(
            main,
            GuiCmd::UpdateControl {
                id: "palette_tip".into(),
                update: ark_gui::ControlUpdate {
                    visible: Some(false),
                    ..Default::default()
                },
            },
        ),
    }
}

/// Builds a complete, minimal `.ark` for the current design: `#ArkUI`, the
/// handles of every control/panel and empty handler stubs. The user pastes it
/// into a plain file next to the `.arkui` and it shows the designed GUI.
fn export_ark_skeleton(document: &Document, ui_path: &Path) -> (String, usize, usize) {
    fn collect(
        container: &Container,
        out: &mut String,
        count: &mut usize,
        handlers: &mut std::collections::BTreeSet<String>,
    ) {
        for child in &container.children {
            match child {
                Node::Control(control) => {
                    out.push_str(&format!(
                        "{} := ArkUI[\"{}\"]",
                        control.id, control.id
                    ));
                    if let Some(handler) = control.events.get("click") {
                        out.push_str(&format!("  ; On click: {handler}"));
                    }
                    out.push('\n');
                    *count += 1;
                    handlers.extend(control.events.values().cloned());
                }
                Node::Container(container) => collect(container, out, count, handlers),
            }
        }
    }

    let ui_name = ui_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("app.arkui");
    let mut handlers = std::collections::BTreeSet::new();
    let mut out = String::new();
    out.push_str("; ============================================================\n");
    out.push_str("; Skeleton generated by arkui-designer — interface only.\n");
    out.push_str(&format!("; Save this text as .ark next to {ui_name}.\n"));
    out.push_str("; ============================================================\n");
    if !ui_path.exists() {
        out.push_str("; WARNING: save the .arkui with that name before running this .ark.\n");
    }
    out.push_str("#Requires AutoHotkey v2.0\n");
    out.push_str(&format!("#ArkUI \"{ui_name}\"\n\n"));
    out.push_str("; Window handles\n");
    let mut count = 0;
    collect(&document.root, &mut out, &mut count, &mut handlers);
    for panel in &document.panels {
        out.push_str(&format!("\n; Panel {}", panel.id));
        if let Some(handler) = panel.events.get("close") {
            out.push_str(&format!("  (On close: {handler})"));
        }
        out.push('\n');
        out.push_str(&format!(
            "{} := ArkUI.Panels[\"{}\"]\n",
            panel.id, panel.id
        ));
        count += 1;
        handlers.extend(panel.events.values().cloned());
        collect(&panel.root, &mut out, &mut count, &mut handlers);
    }
    handlers.extend(document.window.events.values().cloned());

    out.push_str("\n; ============================================================\n");
    out.push_str("; Empty handlers: the .arkui references them; fill in the logic.\n");
    out.push_str("; Inside a handler, declare the aliases you use, for example:\n");
    out.push_str(";   global text1, button1, panelInvoices\n");
    out.push_str("; or use ArkUI[\"id\"] / ArkUI.Panels[\"id\"] directly.\n");
    out.push_str("; ============================================================\n");
    let handler_count = handlers.len();
    for handler in &handlers {
        out.push_str(&format!("\n{handler}(ctrl, event) {{\n    ; TODO\n}}\n"));
    }
    (out, count, handler_count)
}

/// A previewable document: either the whole window, or a copy whose root is the
/// floating panel being edited (same size and content, no parent window).
fn preview_source(document: &Document, panel: Option<&str>) -> Document {
    let Some(id) = panel else {
        return document.clone();
    };
    let Some(panel) = document.panels.iter().find(|panel| panel.id == id) else {
        return document.clone();
    };
    let mut source = document.clone();
    source.root = panel.root.clone();
    source.panels.clear();
    source.window.title = format!("Panel {}", panel.id);
    source.window.width = panel.width.max(1);
    source.window.height = panel.height.max(1);
    source.window.min_width = Some(panel.width.max(1));
    source.window.min_height = Some(panel.height.max(1));
    source
}

fn open_preview(
    document: &Document,
    skin: Option<&Skin>,
    panel: Option<String>,
) -> Result<PreviewWindow, String> {
    let source = preview_source(document, panel.as_deref());
    let mut window = GuiWindow::new(
        &source.window.title,
        source.window.width,
        source.window.height,
    );
    window.theme = ark_gui::theme_by_name(&source.window.theme)
        .ok_or_else(|| format!("unknown theme `{}`", source.window.theme))?;
    window.skin = skin.cloned().unwrap_or_default();
    window.caption = source.window.caption;
    window.min_w = source.window.min_width.unwrap_or(source.window.width);
    window.min_h = source.window.min_height.unwrap_or(source.window.height);
    let controls = preview_controls(&source, source.window.width, source.window.height)?;
    let control_ids = controls.iter().map(|control| control.id.clone()).collect();
    for control in controls {
        window.add_control(control);
    }
    Ok(PreviewWindow {
        handle: ark_gui::spawn(window),
        control_ids,
        width: source.window.width,
        height: source.window.height,
        skin: skin.cloned(),
        panel,
        closed: false,
    })
}

fn preview_controls(
    document: &Document,
    width: i32,
    height: i32,
) -> Result<Vec<GuiControl>, String> {
    Ok(document
        .arrange(width.max(1), height.max(1))?
        .into_iter()
        .filter(|item| !item.is_container || item.id != document.root.id)
        .map(|item| {
            let mut control = preview_control(&item);
            control.id = format!("preview_{}", item.id);
            if item.is_container {
                control.text.clear();
            }
            control.x = item.rect.x;
            control.y = item.rect.y;
            control
        })
        .collect())
}

fn refresh_preview(document: &Document, preview: &mut PreviewWindow) -> Result<(), String> {
    let source = preview_source(document, preview.panel.as_deref());
    for id in preview.control_ids.drain(..) {
        send(&preview.handle, GuiCmd::RemoveControl { id })?;
    }
    let theme = ark_gui::theme_by_name(&source.window.theme)
        .ok_or_else(|| format!("unknown theme `{}`", source.window.theme))?;
    send(&preview.handle, GuiCmd::SetTheme(theme))?;
    if let Some(skin) = &preview.skin {
        send(&preview.handle, GuiCmd::LoadSkin { skin: skin.clone() })?;
    }
    send(
        &preview.handle,
        GuiCmd::SetTitle {
            title: source.window.title.clone(),
        },
    )?;
    send(
        &preview.handle,
        GuiCmd::SetMinSize {
            w: source.window.min_width.unwrap_or(source.window.width),
            h: source.window.min_height.unwrap_or(source.window.height),
        },
    )?;
    for control in preview_controls(&source, preview.width, preview.height)? {
        preview.control_ids.push(control.id.clone());
        send(
            &preview.handle,
            GuiCmd::AddControl {
                control,
                panel: None,
            },
        )?;
    }
    Ok(())
}

fn resize_preview(document: &Document, preview: &PreviewWindow) -> Result<(), String> {
    let source = preview_source(document, preview.panel.as_deref());
    for item in source
        .arrange(preview.width, preview.height)?
        .into_iter()
        .filter(|item| !item.is_container || item.id != source.root.id)
    {
        send(
            &preview.handle,
            GuiCmd::UpdateControl {
                id: format!("preview_{}", item.id),
                update: ark_gui::ControlUpdate {
                    x: Some(item.rect.x),
                    y: Some(item.rect.y),
                    w: Some(design_item_width(&item)),
                    h: Some(item.rect.height),
                    ..Default::default()
                },
            },
        )?;
    }
    Ok(())
}

fn set_text(handle: &GuiHandle, id: &str, text: &str) {
    handle.set_text(id, text);
}

fn set_value(handle: &GuiHandle, id: &str, value: i32) -> Result<(), String> {
    send(
        handle,
        GuiCmd::SetValue {
            id: id.into(),
            value,
        },
    )
}

fn query_text(handle: &GuiHandle, id: &str) -> Result<String, String> {
    let (reply, receiver) = mpsc::channel();
    handle
        .cmd_tx
        .send(GuiCmd::QueryText {
            id: id.into(),
            reply,
        })
        .map_err(|error| format!("designer window is unavailable: {error}"))?;
    post(handle);
    receiver
        .recv_timeout(Duration::from_secs(2))
        .map_err(|error| format!("could not read `{id}`: {error}"))
}

fn query_value(handle: &GuiHandle, id: &str) -> Result<i32, String> {
    let (reply, receiver) = mpsc::channel();
    handle
        .cmd_tx
        .send(GuiCmd::QueryValue {
            id: id.into(),
            reply,
        })
        .map_err(|error| format!("designer window is unavailable: {error}"))?;
    post(handle);
    receiver
        .recv_timeout(Duration::from_secs(2))
        .map_err(|error| format!("could not read `{id}`: {error}"))
}

fn send(handle: &GuiHandle, command: GuiCmd) -> Result<(), String> {
    handle
        .cmd_tx
        .send(command)
        .map_err(|error| error.to_string())?;
    post(handle);
    Ok(())
}

fn post(handle: &GuiHandle) {
    if !handle.hwnd.is_null() {
        unsafe { ark_win::PostMessageW(handle.hwnd, 0x0400, 0, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_width_and_height_fields_are_not_swapped() {
        let mut document = Document::default();
        apply_window_dimensions(&mut document, 720, 480, 500, 320);
        assert_eq!(document.window.width, 720);
        assert_eq!(document.window.height, 480);
        assert_eq!(document.window.min_width, Some(500));
        assert_eq!(document.window.min_height, Some(320));
    }

    #[test]
    fn control_width_and_height_fields_are_not_swapped() {
        let mut control = Control::new("button", "save").unwrap();
        apply_control_dimensions(&mut control, SizeSpec::Fixed(180), SizeSpec::Fixed(42));
        assert_eq!(control.width, SizeSpec::Fixed(180));
        assert_eq!(control.height, SizeSpec::Fixed(42));
    }

    #[test]
    fn percentages_are_parsed_for_container_sizes() {
        assert_eq!(parse_size_property("40%").unwrap(), SizeSpec::Percent(40));
        assert!(parse_size_property("0%").is_err());
        assert!(parse_size_property("101%").is_err());
    }

    #[test]
    fn tree_rows_include_the_parent_kind_and_stable_id() {
        let document = Document::default();
        let mut root = document.root.clone();
        let mut vertical = Container::stack("content", Orientation::Vertical);
        vertical
            .children
            .push(Node::Control(Control::new("button", "button1").unwrap()));
        root.children.push(Node::Container(vertical));
        assert!(matches!(
            root.children.first(),
            Some(Node::Container(container)) if container.id == "content"
        ));
    }

    #[test]
    fn stack_buttons_create_valid_nested_layouts() {
        for orientation in [Orientation::Vertical, Orientation::Horizontal] {
            let mut document = Document::default();
            let root_id = document.root.id.clone();
            let id = add_container(
                &mut document,
                Some(&root_id),
                ContainerLayout::Stack { orientation },
            )
            .unwrap();

            assert!(matches!(
                find_node(&document.root, &id),
                Some(Node::Container(container))
                    if container.layout == (ContainerLayout::Stack { orientation })
            ));
            assert!(document
                .arrange(document.window.width, document.window.height)
                .is_ok());
        }
    }

    #[test]
    fn text_and_list_view_are_available_without_scrolling_the_control_picker() {
        assert_eq!(ADD_TYPES[1], ("Text", "text"));
        assert_eq!(ADD_TYPES[2], ("ListView", "listview"));
    }

    #[test]
    fn editor_layout_puts_the_canvas_between_the_docks() {
        for (w, h) in [(1300, 800), (1000, 620), (1600, 940)] {
            let layout = editor_layout(w, h);
            assert!(
                layout.toolbox.x + layout.toolbox.w <= layout.canvas.x,
                "toolbox overlaps the canvas at {w}x{h}"
            );
            assert!(
                layout.tree.y >= layout.toolbox.y + layout.toolbox.h,
                "layout tree overlaps the toolbox at {w}x{h}"
            );
            assert!(
                layout.canvas.x + layout.canvas.w <= layout.properties.x,
                "canvas overlaps the properties dock at {w}x{h}"
            );
            assert!(
                layout.properties.x + layout.properties.w <= w,
                "properties dock leaves the window at {w}x{h}"
            );
            assert!(
                layout.canvas.w >= 120 && layout.canvas.h >= 120,
                "canvas collapsed at {w}x{h}"
            );
            assert!(
                layout.properties.w <= w / 3,
                "properties dock is too wide at {w}x{h}"
            );
        }
    }

    #[test]
    fn a_1366x768_screen_keeps_a_wide_canvas_and_a_free_status_bar() {
        // Client area of the maximized editor on 1366x768 (caption, menu and
        // taskbar taken out).
        let (w, h) = (1350, 669);
        let layout = editor_layout(w, h);
        assert!(layout.canvas.w >= 780, "canvas only {} px wide", layout.canvas.w);
        for rect in [layout.tree, layout.properties, layout.canvas] {
            assert!(rect.y + rect.h <= h - STATUS_H, "a pane covers the status bar");
        }
        assert!(!chrome_skin(true).rules.is_empty());
    }

    #[test]
    fn scroll_clamps_to_the_design_surface() {
        let view = Rect {
            x: 0,
            y: 0,
            w: 600,
            h: 400,
        };
        // Smaller than the viewport: nothing to scroll.
        assert_eq!(max_scroll((400, 300), view, 1.0), (0, 0));
        assert_eq!(
            clamp_scroll(Scroll { x: 10, y: 10 }, (400, 300), view, 1.0),
            Scroll::default()
        );
        // Bigger: scrolls at most to the bottom-right edge plus the padding.
        let (mx, my) = max_scroll((1000, 800), view, 1.0);
        assert_eq!(mx, 1000 + 2 * CANVAS_PAD - 600);
        assert_eq!(my, 800 + 2 * CANVAS_PAD - 400);
        assert_eq!(
            clamp_scroll(Scroll { x: 9999, y: 9999 }, (1000, 800), view, 1.0),
            Scroll { x: mx, y: my }
        );
    }

    #[test]
    fn zoom_scales_the_extent_and_the_scrollbar_thumbs() {
        let view = Rect {
            x: 0,
            y: 0,
            w: 600,
            h: 400,
        };
        // At 50 % the 1000x800 design needs less scrolling.
        assert_eq!(
            max_scroll((1000, 800), view, 0.5),
            (0, 400 + 2 * CANVAS_PAD - 400)
        );
        // Thumb proportional to the visible fraction, with a 24 px floor.
        assert_eq!(thumb_len(400, 848, 400), 189);
        assert_eq!(thumb_len(400, 300, 400), 0, "no bar when it all fits");
        assert_eq!(thumb_len(400, 100_000, 400), 24);
        assert_eq!(thumb_offset(400, 189, 448, 224), 106);
        assert_eq!(thumb_offset(400, 189, 448, 0), 0);
        assert_eq!(thumb_offset(400, 189, 448, 448), 211);
    }

    #[test]
    fn selecting_a_panel_rebuilds_the_canvas_on_that_surface() {
        let source = include_str!("../../fixtures/19_arkui_biblioteca.arkui");
        let document = Document::parse(source).unwrap();
        let ids_for = |surface: &Surface| -> HashSet<String> {
            surface_items(&document, surface)
                .unwrap()
                .into_iter()
                .map(|item| item.id)
                .collect()
        };
        let window_state = CanvasState {
            ids: ids_for(&Surface::Window),
            surface: Surface::Window,
            background: None,
        };
        // Same window and same ids: only positions change.
        assert!(!window_state.needs_rerender(&document, "books"));
        // A panel selection must swap the whole canvas.
        assert!(window_state.needs_rerender(&document, &panel_selection("new_book")));

        let panel = Surface::Panel("new_book".into());
        let panel_bg = document
            .panels
            .iter()
            .find(|p| p.id == "new_book")
            .and_then(|p| p.class.clone());
        let panel_state = CanvasState {
            ids: ids_for(&panel),
            surface: panel.clone(),
            background: panel_bg.clone(),
        };
        assert!(!panel_state.needs_rerender(&document, "book_title"));
        assert!(panel_state.needs_rerender(&document, "books"));
        // Adding a control changes the id set, so the canvas is rebuilt.
        let mut with_one_more = panel_state.ids.clone();
        with_one_more.insert("inventado".to_string());
        let stale = CanvasState {
            ids: with_one_more,
            surface: panel,
            background: panel_bg,
        };
        assert!(stale.needs_rerender(&document, "book_title"));
    }

    #[test]
    fn designer_uses_a_light_palette_with_dark_control_text() {
        let theme = designer_theme();
        assert!(!ark_gui::is_dark(theme.bg));
        assert!(ark_gui::is_dark(theme.fg));

        assert!(
            theme.fg != 0xFFFF_FFFF,
            "designer foreground must not be white on its light canvas"
        );
    }

    #[test]
    fn hidden_docks_give_their_space_to_the_canvas() {
        let full = editor_layout_docks(1400, 800, true, true);
        let bare = editor_layout_docks(1400, 800, false, false);
        assert_eq!(bare.canvas.x, MARGIN);
        assert!(bare.canvas.w > full.canvas.w);
        assert_eq!(bare.canvas.x + bare.canvas.w, 1400 - MARGIN);
        let left_only = editor_layout_docks(1400, 800, true, false);
        assert!(left_only.canvas.w > full.canvas.w);
        assert!(left_only.canvas.w < bare.canvas.w);
    }

    #[test]
    fn panel_preview_uses_the_panel_as_root() {
        let source = include_str!("../../fixtures/19_arkui_biblioteca.arkui");
        let document = Document::parse(source).unwrap();
        let panel = preview_source(&document, Some("new_book"));
        assert_eq!(panel.window.title, "Panel new_book");
        assert_eq!((panel.window.width, panel.window.height), (430, 380));
        assert!(panel.panels.is_empty());
        assert_eq!(panel.root.id, "new_book_body");
        assert!(find_node(&panel.root, "book_title").is_some());

        let window = preview_source(&document, None);
        assert_eq!(window.root.id, document.root.id);
        assert!(!window.panels.is_empty());
    }

    #[test]
    fn export_lists_controls_from_window_and_panels() {
        let source = include_str!("../../fixtures/19_arkui_biblioteca.arkui");
        let document = Document::parse(source).unwrap();
        let (text, count, handlers) = export_ark_skeleton(
            &document,
            Path::new("19_arkui_biblioteca.arkui"),
        );
        assert!(text.starts_with("; ===="));
        assert!(text.contains("#Requires AutoHotkey v2.0"));
        assert!(text.contains("#ArkUI \"19_arkui_biblioteca.arkui\""));
        assert!(text.contains("; Panel new_book"));
        assert!(text.contains("new_book := ArkUI.Panels[\"new_book\"]"));
        assert!(text.contains("(On close: OnCancelNewBook)"));
        assert!(text.contains("book_title := ArkUI[\"book_title\"]"));
        assert!(text.contains("books := ArkUI[\"books\"]"));
        assert!(text.contains("; On click: OnApplyFilter"));
        assert!(text.contains("OnApplyFilter(ctrl, event) {"));
        assert!(text.contains("global text1"), "scope hint is exported");
        assert!(count > 10, "{count}");
        assert!(handlers >= 5, "{handlers}");
        assert!(!text.contains("body :="), "containers are not linked");
    }

    #[test]
    fn renaming_updates_ids_and_selection() {
        let source = include_str!("../../fixtures/19_arkui_biblioteca.arkui");
        let mut document = Document::parse(source).unwrap();

        // A control inside a panel.
        let next = rename_selected(&mut document, "book_title", "titulo_libro").unwrap();
        assert_eq!(next, "titulo_libro");
        let panel_root = &document
            .panels
            .iter()
            .find(|panel| panel.id == "new_book")
            .unwrap()
            .root;
        assert!(find_node(panel_root, "titulo_libro").is_some());
        assert!(find_node(panel_root, "book_title").is_none());
        document.validate().unwrap();

        // A panel: its selection prefix follows the new id.
        let next =
            rename_selected(&mut document, &panel_selection("new_book"), "alta_libro").unwrap();
        assert_eq!(next, panel_selection("alta_libro"));
        assert!(document.panels.iter().any(|panel| panel.id == "alta_libro"));
        assert_eq!(
            surface_for_selection(&document, "alta_libro"),
            Surface::Panel("alta_libro".into())
        );

        // A container of the window.
        let mut plain = Document::default();
        let next = rename_selected(&mut plain, "content", "cuerpo").unwrap();
        assert_eq!(next, "cuerpo");
        assert!(find_node(&plain.root, "cuerpo").is_some());
        plain.validate().unwrap();

        // Duplicates and empty names are rejected/handled.
        let mut duplicate = Document::parse(source).unwrap();
        rename_selected(&mut duplicate, "book_title", "books").unwrap();
        assert!(duplicate.validate().is_err(), "duplicate id must fail");
        assert_eq!(rename_selected(&mut document, "new_book", ""), None);
    }

    #[test]
    fn property_fields_resolve_controls_inside_panels() {
        let source = include_str!("../../fixtures/19_arkui_biblioteca.arkui");
        let document = Document::parse(source).unwrap();
        // A control inside a panel must be found in the panel's root, not in
        // the window's: before this fix, selecting it said "no longer exists".
        let fields = visible_property_fields(&document, "book_title");
        assert!(fields.contains("prop_text"), "{fields:?}");
        assert!(fields.contains("prop_class"));
        assert!(!fields.contains("window_title"));

        // The root of a panel is a container: no window fields.
        let panel_root = document
            .panels
            .iter()
            .find(|panel| panel.id == "new_book")
            .map(|panel| panel.root.id.clone())
            .expect("panel new_book");
        let root_fields = visible_property_fields(&document, &panel_root);
        assert!(root_fields.contains("prop_class"), "{root_fields:?}");
        assert!(root_fields.contains("prop_width"));
        assert!(!root_fields.contains("window_title"));
    }

    #[test]
    fn property_panel_shows_fields_for_the_selected_item_kind() {
        let mut document = Document::default();
        let control = add_control(&mut document, "button", Some("content")).unwrap();

        let window_fields = visible_property_fields(&document, "root");
        assert!(window_fields.contains("window_theme"));
        assert!(window_fields.contains("window_grid_step"));
        assert!(window_fields.contains("prop_rows"));
        assert!(!window_fields.contains("prop_margin"));

        let control_fields = visible_property_fields(&document, &control);
        assert!(control_fields.contains("prop_class"));
        assert!(control_fields.contains("prop_margin"));
        assert!(!control_fields.contains("window_theme"));
        assert!(!control_fields.contains("window_grid_step"));
        assert!(!control_fields.contains("prop_rows"));
        assert!(control_fields.contains("prop_align"));

        let stack_fields = visible_property_fields(&document, "content");
        assert!(stack_fields.contains("prop_class"));
        assert!(stack_fields.contains("prop_margin"));
        assert!(stack_fields.contains("prop_align"));
        assert!(stack_fields.contains("prop_gap"));
        assert!(stack_fields.contains("prop_padding"));
        assert!(!stack_fields.contains("window_theme"));
        assert!(!stack_fields.contains("prop_rows"));
    }

    #[test]
    fn control_alignment_can_inherit_or_override_parent() {
        assert_eq!(parse_control_alignment("Inherit").unwrap(), None);
        assert_eq!(
            parse_control_alignment("Center").unwrap(),
            Some(Alignment::Center)
        );
    }

    #[test]
    fn designer_switches_canvas_and_edits_declarative_panels() {
        let source = include_str!("../../fixtures/19_arkui_biblioteca.arkui");
        let mut document = Document::parse(source).unwrap();
        let selection = panel_selection("new_book");
        assert_eq!(
            surface_for_selection(&document, &selection),
            Surface::Panel("new_book".into())
        );
        assert_eq!(
            surface_for_selection(&document, "book_title"),
            Surface::Panel("new_book".into())
        );
        assert_eq!(
            surface_for_selection(&document, "books"),
            Surface::Window
        );
        assert_eq!(surface_size(&document, &Surface::Panel("summary".into())), (400, 320));
        assert!(surface_items(&document, &Surface::Panel("new_book".into()))
            .unwrap()
            .iter()
            .any(|item| item.id == "book_title"));

        let added = add_control(&mut document, "button", Some(&selection)).unwrap();
        assert!(find_node(&document.panels[0].root, &added).is_some());
        assert!(find_node(&document.root, &added).is_none());

        let fields = visible_property_fields(&document, &selection);
        assert!(fields.contains("panel_position"));
        assert!(fields.contains("panel_onclose"));
        assert!(!fields.contains("prop_rows"));

        let next = remove_selected(&mut document, &selection).unwrap();
        assert_eq!(next, document.root.id);
        assert_eq!(document.panels.len(), 1);
    }

    #[test]
    fn insert_before_and_after_keeps_stack_order() {
        let mut document = Document::default();
        let first = add_control(&mut document, "text", Some("content")).unwrap();
        let second = add_control(&mut document, "edit", Some("content")).unwrap();
        let third = add_control(&mut document, "button", Some("content")).unwrap();

        let before = add_control_at(
            &mut document,
            "button",
            Some(&second),
            InsertMode::Before,
        )
        .unwrap();
        let after = add_control_at(
            &mut document,
            "text",
            Some(&second),
            InsertMode::After,
        )
        .unwrap();

        let content = find_container_mut(&mut document.root, "content").unwrap();
        let ids: Vec<&str> = content.children.iter().map(node_id).collect();
        assert_eq!(ids, vec![first, before, second, after, third]);
        assert_eq!(content.layout, ContainerLayout::Stack {
            orientation: Orientation::Vertical
        });
    }

    #[test]
    fn inserting_in_a_sequential_grid_renumbers_rows_and_columns() {
        let mut document = Document::default();
        let grid = add_container(
            &mut document,
            Some("content"),
            ContainerLayout::Grid {
                rows: 2,
                columns: 2,
            },
        )
        .unwrap();
        let first = add_control(&mut document, "text", Some(&grid)).unwrap();
        let second = add_control(&mut document, "button", Some(&grid)).unwrap();
        let third = add_control(&mut document, "edit", Some(&grid)).unwrap();

        let inserted = add_control_at(
            &mut document,
            "checkbox",
            Some(&second),
            InsertMode::Before,
        )
        .unwrap();

        let grid_container = find_container_mut(&mut document.root, &grid).unwrap();
        let ids: Vec<&str> = grid_container.children.iter().map(node_id).collect();
        assert_eq!(ids, vec![first, inserted, second, third]);
        let cells: Vec<(Option<usize>, Option<usize>)> = grid_container
            .children
            .iter()
            .map(|node| {
                let placement = node_placement(node);
                (placement.row, placement.column)
            })
            .collect();
        assert_eq!(
            cells,
            vec![
                (Some(0), Some(0)),
                (Some(0), Some(1)),
                (Some(1), Some(0)),
                (Some(1), Some(1)),
            ]
        );
    }

    #[test]
    fn event_fields_follow_the_control_kind() {
        let mut document = Document::default();
        let button = add_control(&mut document, "button", Some("content")).unwrap();
        let edit = add_control(&mut document, "edit", Some("content")).unwrap();
        let list = add_control(&mut document, "listview", Some("content")).unwrap();
        let button_fields = visible_property_fields(&document, &button);
        assert!(button_fields.contains("prop_onclick"));
        assert!(button_fields.contains("prop_onfocus"));
        assert!(button_fields.contains("prop_icon"));
        assert!(!button_fields.contains("prop_onchange"));
        let edit_fields = visible_property_fields(&document, &edit);
        assert!(edit_fields.contains("prop_onchange"));
        assert!(edit_fields.contains("prop_onsubmit"));
        assert!(!edit_fields.contains("prop_onclick"));
        let list_fields = visible_property_fields(&document, &list);
        assert!(list_fields.contains("prop_ondoubleclick"));
        assert!(list_fields.contains("prop_oncolclick"));
        assert!(list_fields.contains("prop_onitemselect"));
        let window_fields = visible_property_fields(&document, "root");
        assert!(window_fields.contains("window_onclose"));
        assert!(window_fields.contains("window_onsize"));
    }

    #[test]
    fn insert_mode_reads_the_toolbox_labels() {
        assert_eq!(InsertMode::from_label("Before"), InsertMode::Before);
        assert_eq!(InsertMode::from_label("After"), InsertMode::After);
        assert_eq!(InsertMode::from_label("At end"), InsertMode::End);
        assert_eq!(InsertMode::from_label("?"), InsertMode::End);
    }

    #[test]
    fn default_and_reverted_documents_are_not_unsaved() {
        let mut document = Document::default();
        let saved = document.to_text().unwrap();
        assert!(!is_unsaved(&document, &saved));

        document.window.title = "Changed".into();
        assert!(is_unsaved(&document, &saved));
        document.window.title = "AutoRustKey UI".into();
        assert!(!is_unsaved(&document, &saved));
    }

    #[test]
    fn opened_and_migrated_documents_are_clean_until_edited() {
        let source = r#"arkui 1
window {
  title: "Old"
  width: 400
  height: 300
  theme: dark
}
control button save {
  x: 20
  y: 40
  width: 100
  height: 32
  text: "Save"
}
"#;
        let mut document = Document::parse(source).unwrap();
        let saved = document.to_text().unwrap();
        assert_ne!(saved, source);
        assert!(!is_unsaved(&document, &saved));

        document.window.title = "Edited".into();
        assert!(is_unsaved(&document, &saved));
    }

    #[test]
    fn document_that_cannot_be_written_counts_as_unsaved() {
        let mut document = Document::default();
        let saved = document.to_text().unwrap();
        document.window.width = 0;
        assert!(document.to_text().is_err());
        assert!(is_unsaved(&document, &saved));
    }

    #[test]
    fn filename_box_path_adds_the_default_extension() {
        assert_eq!(
            filename_box_path("  mi_app  "),
            Some(PathBuf::from("mi_app.arkui"))
        );
        assert_eq!(
            filename_box_path(r"C:\tmp\mi_app.arkui"),
            Some(PathBuf::from(r"C:\tmp\mi_app.arkui"))
        );
        assert_eq!(filename_box_path("   "), None);
    }
}
