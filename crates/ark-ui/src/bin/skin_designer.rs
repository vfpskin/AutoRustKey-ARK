//! Visual `.arkskin` designer: catalog preview, selector/state editor and a
//! lossless export model. This is the first functional slice: every style
//! property is editable and rules can be opened/saved without losing unknown
//! declarations.

use ark_gui::skin_doc::{
    background_css, color_css, parse_background, selector_for, BackgroundValue, SkinDoc,
};
use ark_gui::{
    parse_color, Control as GuiControl, GuiCmd, GuiHandle, GuiWindow, StyleProps, Theme,
};
use ark_win::HWND;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

#[path = "unsaved/mod.rs"]
mod unsaved;

use unsaved::{ask_unsaved, decide_unsaved, UnsavedAction, UnsavedAnswer};

const TOOLBAR_H: i32 = 52;
const LEFT_W: i32 = 250;
const MARGIN: i32 = 8;
const GAP: i32 = 8;
const STATUS_H: i32 = 28;
const PROPS_W: i32 = 470;
const PROPS_H: i32 = 620;

const TABS: [&str; 5] = ["Fill", "Text", "Border", "Shadow", "Extras"];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    label: String,
    type_name: Option<String>,
    class: Option<String>,
}

impl Target {
    fn selector(&self, state: &str) -> String {
        let base = selector_for(
            self.type_name.as_deref(),
            self.class.as_deref(),
            None,
            None,
        );
        if state.is_empty() {
            base
        } else {
            format!("{base}:{state}")
        }
    }

    fn matches(&self, sample: &Sample) -> bool {
        self.type_name == sample.type_name && self.class == sample.class
    }
}

fn target_defs() -> Vec<Target> {
    let defs: &[(&str, Option<&str>, Option<&str>)] = &[
        ("Window", Some("window"), None),
        ("Text", Some("text"), None),
        ("Text.title", Some("text"), Some("title")),
        ("Text.subtitle", Some("text"), Some("subtitle")),
        ("Text.section", Some("text"), Some("section")),
        ("Text.muted", Some("text"), Some("muted")),
        ("Text.status", Some("text"), Some("status")),
        ("Button", Some("button"), None),
        ("Button.primary", Some("button"), Some("primary")),
        ("Button.danger", Some("button"), Some("danger")),
        ("Edit", Some("edit"), None),
        ("CheckBox", Some("checkbox"), None),
        ("RadioButton", Some("radio"), None),
        ("ComboBox", Some("combobox"), None),
        ("DropDownList", Some("dropdownlist"), None),
        ("ProgressBar", Some("progress"), None),
        ("ProgressRing", Some("progressring"), None),
        ("Slider", Some("slider"), None),
        ("Splitter", Some("splitter"), None),
        ("Tab", Some("tab"), None),
        ("Picture", Some("picture"), None),
        ("ListBox", Some("listbox"), None),
        ("ListView", Some("listview"), None),
        ("Container .card", None, Some("card")),
        ("Panel .dialog", None, Some("dialog")),
        ("Toggle", Some("toggle"), None),
        ("Sidebar", Some("sidebar"), None),
    ];
    defs.iter()
        .map(|(label, type_name, class)| Target {
            label: label.to_string(),
            type_name: type_name.map(str::to_string),
            class: class.map(str::to_string),
        })
        .collect()
}

struct Sample {
    id: String,
    base: Rect,
    target: usize,
    type_name: Option<String>,
    class: Option<String>,
}

struct Placed {
    id: String,
    base: Rect,
}

struct Catalog {
    handle: GuiHandle,
    samples: Vec<Sample>,
    placed: Vec<Placed>,
    scroll: i32,
    max_scroll: i32,
    view: Rect,
    content_h: i32,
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

struct Layout {
    elements: Rect,
    catalog: Rect,
}

fn layout(w: i32, h: i32, elements_visible: bool) -> Layout {
    let content_y = TOOLBAR_H;
    let bottom = (h - STATUS_H - MARGIN).max(content_y + 200);
    let elements = Rect {
        x: MARGIN,
        y: content_y,
        w: LEFT_W,
        h: bottom - content_y,
    };
    let catalog_x = MARGIN + if elements_visible { LEFT_W + GAP } else { 0 };
    Layout {
        elements,
        catalog: Rect {
            x: catalog_x,
            y: content_y,
            w: (w - MARGIN - catalog_x).max(320),
            h: bottom - content_y,
        },
    }
}

fn work_size() -> (i32, i32) {
    let mut work = ark_win::RECT::default();
    let ok = unsafe {
        ark_win::SystemParametersInfoW(
            ark_win::SPI_GETWORKAREA,
            0,
            &mut work as *mut ark_win::RECT as *mut std::ffi::c_void,
            0,
        )
    } != 0;
    let (sw, sh) = if ok {
        (work.right - work.left, work.bottom - work.top)
    } else {
        (1366, 768)
    };
    ((sw - 40).max(1100), (sh - 90).max(700))
}

fn send(handle: &GuiHandle, cmd: GuiCmd) -> Result<(), String> {
    handle
        .cmd_tx
        .send(cmd)
        .map_err(|error| format!("window unavailable: {error}"))?;
    unsafe {
        ark_win::PostMessageW(handle.hwnd, 0x0400, 0, 0);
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
    send(
        handle,
        GuiCmd::QueryText {
            id: id.into(),
            reply,
        },
    )?;
    receiver
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| format!("cannot read {id}: {error}"))
}

fn query_value(handle: &GuiHandle, id: &str) -> Result<i32, String> {
    let (reply, receiver) = mpsc::channel();
    send(
        handle,
        GuiCmd::QueryValue {
            id: id.into(),
            reply,
        },
    )?;
    receiver
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| format!("cannot read {id}: {error}"))
}

fn update(
    handle: &GuiHandle,
    id: &str,
    update: ark_gui::ControlUpdate,
) -> Result<(), String> {
    send(
        handle,
        GuiCmd::UpdateControl {
            id: id.into(),
            update,
        },
    )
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

fn list_choose(handle: &GuiHandle, id: &str, index: i32) -> Result<(), String> {
    let (reply, _receiver) = mpsc::channel();
    send(
        handle,
        GuiCmd::List {
            id: id.into(),
            action: ark_gui::ListAction::ChooseIndex(index),
            reply,
        },
    )
}

pub fn main() {
    if let Err(error) = run() {
        report_error(&error);
        std::process::exit(1);
    }
}

fn report_error(error: &str) {
    let message = ark_win::wide(error);
    let title = ark_win::wide("AutoRustKey Skin Designer");
    unsafe {
        ark_win::MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            0x10,
        );
    }
}

fn run() -> Result<(), String> {
    let mut path = PathBuf::from("new.arkskin");
    let mut doc = SkinDoc::default();
    let mut disk_backed = false;
    if let Some(arg) = std::env::args().nth(1).map(PathBuf::from) {
        if arg.exists() {
            path = arg;
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            doc = SkinDoc::parse(&source);
            disk_backed = true;
        }
    }
    let mut saved_text = doc.to_text();
    let (width, height) = work_size();
    let mut client = (width, height);
    let mut elements_visible = true;
    let mut current_layout = layout(width, height, elements_visible);
    let mut theme = Theme::dark();
    let mut theme_index = 1;
    let main = spawn_main(&path, width, height);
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
    let properties = spawn_properties(main.hwnd);
    let mut catalog = spawn_catalog(main.hwnd, current_layout.catalog, theme.clone());
    let mut targets_list = target_defs();
    add_custom_targets(&mut targets_list, &doc);
    set_target_items(&main, target_items_from(&targets_list))?;
    let mut active_target = 0usize;
    let mut active_sample: Option<usize> = None;
    let mut state = String::new();
    let mut tab_index = 0i32;
    apply_theme(&catalog, theme, &doc);
    select_target(
        &mut catalog,
        &properties,
        &targets_list,
        &doc,
        active_target,
        &mut active_sample,
        &state,
        tab_index,
    )?;
    set_text(&main, "status", "Ready");

    'editor: loop {
        let mut received = false;

        while let Ok(event) = main.event_rx.try_recv() {
            received = true;
            match event.event {
                "close" => break 'editor,
                "closequery" => {
                    if confirm_unsaved(
                        &main,
                        &doc,
                        &mut path,
                        &mut saved_text,
                        &mut disk_backed,
                    ) {
                        main.close();
                        break 'editor;
                    }
                }
                "size" => {
                    client = (event.width, event.height);
                    current_layout = layout(client.0, client.1, elements_visible);
                    relayout(&main, &mut catalog, current_layout, elements_visible)?;
                }
                "change" if event.control_id == "theme_sel" => {
                    theme_index = query_value(&main, "theme_sel").unwrap_or(theme_index);
                    theme = if theme_index == 2 {
                        Theme::light()
                    } else {
                        Theme::dark()
                    };
                    apply_theme(&catalog, theme, &doc);
                }
                "click" => match event.control_id.as_str() {
                    "new" => {
                        if !confirm_unsaved(
                            &main,
                            &doc,
                            &mut path,
                            &mut saved_text,
                            &mut disk_backed,
                        ) {
                            continue;
                        }
                        doc = SkinDoc::default();
                        path = PathBuf::from("new.arkskin");
                        disk_backed = false;
                        saved_text = doc.to_text();
                        set_text(&main, "filename", "new.arkskin");
                        targets_list = target_defs();
                        set_target_items(
                            &main,
                            target_items_from(&targets_list),
                        )?;
                        let _ = list_choose(&main, "target_list", 1);
                        active_target = 0;
                        active_sample = None;
                        state.clear();
                        tab_index = 0;
                        apply_theme(&catalog, theme.clone(), &doc);
                        select_target(
                            &mut catalog,
                            &properties,
                            &targets_list,
                            &doc,
                            active_target,
                            &mut active_sample,
                            &state,
                            tab_index,
                        )?;
                        set_text(&main, "status", "New skin");
                    }
                    "open" => {
                        if !confirm_unsaved(
                            &main,
                            &doc,
                            &mut path,
                            &mut saved_text,
                            &mut disk_backed,
                        ) {
                            continue;
                        }
                        match open_dialog(&path) {
                            Ok(Some((opened, opened_path))) => {
                                doc = opened;
                                path = opened_path;
                                disk_backed = true;
                                saved_text = doc.to_text();
                                set_text(&main, "filename", &path.to_string_lossy());
                                targets_list = target_defs();
                                add_custom_targets(&mut targets_list, &doc);
                                set_target_items(
                                    &main,
                                    target_items_from(&targets_list),
                                )?;
                                let _ = list_choose(&main, "target_list", 1);
                                active_target = 0;
                                active_sample = None;
                                state.clear();
                                tab_index = 0;
                                apply_theme(&catalog, theme.clone(), &doc);
                                select_target(
                                    &mut catalog,
                                    &properties,
                                    &targets_list,
                                    &doc,
                                    active_target,
                                    &mut active_sample,
                                    &state,
                                    tab_index,
                                )?;
                                set_text(&main, "status", &format!("Opened {}", path.display()));
                            }
                            Ok(None) => {}
                            Err(error) => set_text(&main, "status", &error),
                        }
                    }
                    "save" => {
                        if let Err(error) = save_current(
                            &main,
                            &doc,
                            &mut path,
                            &mut saved_text,
                            &mut disk_backed,
                        ) {
                            set_text(&main, "status", &error);
                        }
                    }
                    "save_as" => {
                        if let Err(error) = save_as_current(
                            &main,
                            &doc,
                            &mut path,
                            &mut saved_text,
                            &mut disk_backed,
                        ) {
                            set_text(&main, "status", &error);
                        }
                    }
                    "export" => {
                        match ark_win::clipboard_set(&doc.to_text()) {
                        Ok(()) => set_text(
                            &main,
                            "status",
                            &format!("Copied {} bytes of .arkskin to the clipboard", doc.to_text().len()),
                        ),
                        Err(error) => set_text(&main, "status", &error),
                    }
                    }
                    "theme" => {
                        theme_index = query_value(&main, "theme_sel").unwrap_or(theme_index);
                        theme = if theme_index == 2 {
                            Theme::light()
                        } else {
                            Theme::dark()
                        };
                        apply_theme(&catalog, theme, &doc);
                    }
                    "elements" => {
                        elements_visible = !elements_visible;
                        current_layout = layout(client.0, client.1, elements_visible);
                        relayout(&main, &mut catalog, current_layout, elements_visible)?;
                        set_text(
                            &main,
                            "status",
                            if elements_visible {
                                "Elements shown"
                            } else {
                                "Elements hidden"
                            },
                        );
                    }
                    "properties" => show_tool_window(&properties)?,
                    _ => {}
                },
                "change" if event.control_id == "target_list" => {
                    let value = query_value(&main, "target_list").unwrap_or(0);
                    if value >= 1 {
                        active_target = (value - 1) as usize;
                        if active_target < targets_list.len() {
                            state.clear();
                            select_target(
                                &mut catalog,
                                &properties,
                                &targets_list,
                                &doc,
                                active_target,
                                &mut active_sample,
                                &state,
                                tab_index,
                            )?;
                        }
                    }
                }
                _ => {}
            }
        }

        while let Ok(event) = properties.event_rx.try_recv() {
            received = true;
            match event.event {
                "click" if event.control_id == "apply" => {
                    match apply_fields(&properties, &mut doc, &targets_list[active_target], &state) {
                        Ok(()) => {
                            apply_theme(&catalog, theme, &doc);
                            force_state(&catalog, &mut active_sample, &state);
                            highlight(&catalog, &targets_list[active_target], active_sample);
                            set_text(&main, "status", "Applied to the skin");
                            let _ = refresh_fields(
                                &properties,
                                &doc,
                                &targets_list[active_target],
                                &state,
                                tab_index,
                            );
                        }
                        Err(error) => set_text(&main, "status", &error),
                    }
                }
                "change" if event.control_id == "state" => {
                    let state_index = query_value(&properties, "state").unwrap_or(1);
                    state = match state_index {
                        2 => "hover",
                        3 => "pressed",
                        4 => "checked",
                        5 => "focus",
                        _ => "",
                    }
                    .to_string();
                    let _ = refresh_fields(
                        &properties,
                        &doc,
                        &targets_list[active_target],
                        &state,
                        tab_index,
                    );
                    force_state(&catalog, &mut active_sample, &state);
                    select_highlight(&catalog, &targets_list[active_target], active_sample);
                }
                "change" if event.control_id == "ptabs" => {
                    tab_index = query_value(&properties, "ptabs").unwrap_or(1) - 1;
                    let _ = refresh_fields(
                        &properties,
                        &doc,
                        &targets_list[active_target],
                        &state,
                        tab_index,
                    );
                }
                "click" if event.control_id == "ptabs" => {
                    tab_index = query_value(&properties, "ptabs").unwrap_or(1) - 1;
                    let _ = refresh_fields(
                        &properties,
                        &doc,
                        &targets_list[active_target],
                        &state,
                        tab_index,
                    );
                }
                "click" if event.control_id.ends_with("_swatch") => {
                    let field = event
                        .control_id
                        .trim_end_matches("_swatch")
                        .to_string();
                    let current = query_text(&properties, &field).unwrap_or_default();
                    let initial = parse_color(current.trim()).unwrap_or(0xFFFF_FFFF);
                    if let Some(picked) =
                        ark_win::dialog::choose_color(properties.hwnd, initial)
                    {
                        let css = color_css(picked);
                        set_text(&properties, &field, &css);
                        let _ = paint_swatch(&properties, &field, &css);
                    }
                }
                _ => {}
            }
        }

        while let Ok(event) = catalog.handle.event_rx.try_recv() {
            received = true;
            match event.event {
                "pointerdown" => {
                    let hit = catalog.hit_test(event.x, event.y);
                    match hit {
                        Some((target, sample)) => {
                            active_target = target;
                            active_sample = Some(sample);
                            state.clear();
                            let _ = list_choose(&main, "target_list", target as i32 + 1);
                            select_target(
                                &mut catalog,
                                &properties,
                                &targets_list,
                                &doc,
                                active_target,
                                &mut active_sample,
                                &state,
                                tab_index,
                            )?;
                        }
                        None => {
                            active_target = 0;
                            active_sample = None;
                            state.clear();
                            let _ = list_choose(&main, "target_list", 1);
                            select_target(
                                &mut catalog,
                                &properties,
                                &targets_list,
                                &doc,
                                active_target,
                                &mut active_sample,
                                &state,
                                tab_index,
                            )?;
                        }
                    }
                }
                "pointerwheel" => {
                    let step = if event.delta > 0 { -60 } else { 60 };
                    catalog.scroll = (catalog.scroll + step).clamp(0, catalog.max_scroll);
                    position_catalog(&mut catalog);
                    highlight(
                        &catalog,
                        &targets_list[active_target],
                        active_sample,
                    );
                }
                _ => {}
            }
        }

        if !received {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    Ok(())
}

fn spawn_main(path: &Path, width: i32, height: i32) -> GuiHandle {
    let mut window = GuiWindow::new("AutoRustKey Skin Designer", width, height);
    window.native_title_bar = true;
    window.confirm_close = true;
    window.theme = Theme::light();
    window.min_w = 1100;
    window.min_h = 700;

    window.add_control(GuiControl::label("filename_label", ".arkskin file:", 12, 14, 82, 24));
    window.add_control(GuiControl::edit(
        "filename",
        &path.to_string_lossy(),
        96,
        12,
        270,
        26,
    ));
    let mut x = 380;
    for (id, label, w) in [
        ("new", "New", 56),
        ("open", "Open", 64),
        ("save", "Save", 64),
        ("save_as", "Save As", 76),
        ("export", "Export", 64),
        ("elements", "Elements", 78),
        ("properties", "Props", 60),
    ] {
        window.add_control(GuiControl::button(id, label, x, 12, w, 28));
        x += w + 6;
    }
    window.add_control(GuiControl::label("theme_label", "Base theme", 890, 17, 78, 22));
    let mut theme_sel = GuiControl::dropdownlist("theme_sel", 968, 14, 96, 26);
    theme_sel.items = vec!["Dark".into(), "Light".into()];
    theme_sel.value = 1;
    theme_sel.text = "Dark".into();
    window.add_control(theme_sel);
    let mut list = GuiControl::listbox(
        "target_list",
        8,
        TOOLBAR_H,
        LEFT_W - 16,
        (height - TOOLBAR_H - STATUS_H - MARGIN).max(100),
    );
    list.items = target_items();
    list.value = 1;
    window.add_control(list);
    let mut status = GuiControl::label("status", "Ready", 12, height - 24, width - 24, 18);
    status.anchor = ark_gui::ANCHOR_LEFT | ark_gui::ANCHOR_RIGHT | ark_gui::ANCHOR_BOTTOM;
    window.add_control(status);
    ark_gui::spawn(window)
}

fn target_items_from(list: &[Target]) -> Vec<String> {
    list.iter().map(|target| target.label.clone()).collect()
}

fn target_items() -> Vec<String> {
    target_items_from(&target_defs())
}

/// Adds selectors found in an opened skin that are not in the catalog, so a
/// skin with custom classes (`.sidebar`, `groupbox.card`, …) can be edited.
fn add_custom_targets(list: &mut Vec<Target>, doc: &SkinDoc) {
    for rule in doc.rules() {
        let parts = &rule.selector;
        if parts.id.is_some() || (parts.type_name.is_none() && parts.class.is_none()) {
            continue;
        }
        if list
            .iter()
            .any(|target| target.type_name == parts.type_name && target.class == parts.class)
        {
            continue;
        }
        let selector = selector_for(
            parts.type_name.as_deref(),
            parts.class.as_deref(),
            None,
            None,
        );
        list.push(Target {
            label: format!("{selector} (skin)"),
            type_name: parts.type_name.clone(),
            class: parts.class.clone(),
        });
    }
}

fn set_target_items(handle: &GuiHandle, items: Vec<String>) -> Result<(), String> {
    let (reply, _receiver) = mpsc::channel();
    send(
        handle,
        GuiCmd::List {
            id: "target_list".into(),
            action: ark_gui::ListAction::SetItems(items),
            reply,
        },
    )
}

fn spawn_properties(main: HWND) -> GuiHandle {
    let mut window = GuiWindow::new_owned("Properties", PROPS_W, PROPS_H, main);
    window.theme = Theme::light();
    window.native_title_bar = true;
    window.tool_window = true;
    window.hide_on_close = true;
    window.add_control(GuiControl::groupbox("props_frame", "", 0, 0, PROPS_W, PROPS_H));
    window.add_control(GuiControl::label("props_heading", "Properties", 12, 8, PROPS_W - 60, 22));
    window.add_control(GuiControl::label("sel_label", "-", 12, 34, PROPS_W - 24, 20));
    let mut state = GuiControl::dropdownlist("state", 12, 58, 140, 26);
    state.items = vec![
        "Normal".into(),
        "Hover".into(),
        "Pressed".into(),
        "Checked".into(),
        "Focus".into(),
    ];
    state.value = 1;
    state.text = "Normal".into();
    window.add_control(state);
    let mut tabs = GuiControl::tab("ptabs", 12, 92, PROPS_W - 24, 42);
    tabs.tabs = TABS.iter().map(|name| name.to_string()).collect();
    tabs.value = 1;
    tabs.active = 0;
    window.add_control(tabs);
    let mut rows = [0i32; 5];
    for field in FIELDS {
        let y = 146 + rows[field.tab] * 30;
        rows[field.tab] += 1;
        window.add_control(GuiControl::label(
            &format!("{}_label", field.id),
            field.label,
            12,
            y + 4,
            92,
            20,
        ));
        if matches!(field.id, "bg_mode" | "font_weight" | "align" | "wrap") {
            let mut combo = GuiControl::dropdownlist(field.id, 108, y, 160, 26);
            combo.items = combo_items(field.id);
            combo.value = 1;
            window.add_control(combo);
        } else {
            window.add_control(GuiControl::edit(field.id, "", 108, y, 160, 26));
        }
        if is_color(field.id) {
            let mut swatch =
                GuiControl::button(&format!("{}_swatch", field.id), "", 276, y + 3, 24, 20);
            swatch.style.bg = Some(0xFFFFFFFF);
            swatch.style.border = Some(0xFF808080);
            swatch.style.border_width = Some(1);
            swatch.style.radius = Some(4);
            window.add_control(swatch);
        }
    }
    window.add_control(GuiControl::label(
        "props_hint",
        "",
        12,
        PROPS_H - 88,
        PROPS_W - 24,
        40,
    ));
    window.add_control(GuiControl::button("apply", "Apply", PROPS_W - 120, 58, 100, 28));
    let handle = ark_gui::spawn(window);
    let mut main_rect = ark_win::RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        ark_win::GetWindowRect(main, &mut main_rect);
    }
    let x = (main_rect.right - PROPS_W - 40).max(8);
    let y = (main_rect.top + 80).max(8);
    let _ = send(
        &handle,
        GuiCmd::MoveWindow {
            x: Some(x),
            y: Some(y),
            w: Some(PROPS_W),
            h: Some(PROPS_H),
        },
    );
    handle
}

#[derive(Clone, Copy)]
struct Field {
    id: &'static str,
    label: &'static str,
    tab: usize,
}

const FIELDS: &[Field] = &[
    Field { id: "bg_mode", label: "Fill", tab: 0 },
    Field { id: "bg_color", label: "Color 1", tab: 0 },
    Field { id: "bg_color2", label: "Color 2", tab: 0 },
    Field { id: "fg_color", label: "Text", tab: 1 },
    Field { id: "font_family", label: "Font", tab: 1 },
    Field { id: "font_size", label: "Size", tab: 1 },
    Field { id: "font_weight", label: "Weight", tab: 1 },
    Field { id: "align", label: "Align", tab: 1 },
    Field { id: "wrap", label: "Wrap", tab: 1 },
    Field { id: "border_color", label: "Color", tab: 2 },
    Field { id: "border_width", label: "Width", tab: 2 },
    Field { id: "radius", label: "Radius", tab: 2 },
    Field { id: "padding", label: "Padding", tab: 2 },
    Field { id: "shadow_color", label: "Color", tab: 3 },
    Field { id: "shadow_blur", label: "Blur", tab: 3 },
    Field { id: "shadow_offset", label: "Offset", tab: 3 },
    Field { id: "accent_color", label: "Accent", tab: 4 },
    Field { id: "disabled_bg", label: "Fill (off)", tab: 4 },
    Field { id: "disabled_accent", label: "Accent (off)", tab: 4 },
    Field { id: "disabled_fg", label: "Text (off)", tab: 4 },
    Field { id: "scroll_track", label: "Track", tab: 4 },
    Field { id: "scroll_thumb", label: "Thumb", tab: 4 },
    Field { id: "scroll_arrow", label: "Arrow", tab: 4 },
    Field { id: "scroll_arrow_bg", label: "Arrow fill", tab: 4 },
];

fn is_color(id: &str) -> bool {
    matches!(
        id,
        "bg_color"
            | "bg_color2"
            | "fg_color"
            | "border_color"
            | "shadow_color"
            | "accent_color"
            | "disabled_bg"
            | "disabled_accent"
            | "disabled_fg"
            | "scroll_track"
            | "scroll_thumb"
            | "scroll_arrow"
            | "scroll_arrow_bg"
    )
}

fn combo_items(id: &str) -> Vec<String> {
    match id {
        "bg_mode" => vec!["Solid".into(), "Gradient".into()],
        "font_weight" => vec!["Inherit".into(), "Normal".into(), "Bold".into()],
        "align" => vec!["Inherit".into(), "Left".into(), "Center".into(), "Right".into()],
        "wrap" => vec!["Inherit".into(), "Yes".into(), "No".into()],
        _ => Vec::new(),
    }
}

fn allowed_tabs(type_name: Option<&str>) -> [bool; 5] {
    match type_name {
        None => [true, false, true, true, false],
        Some("window") => [true, true, true, false, false],
        Some("text") | Some("button") | Some("edit") => [true, true, true, true, false],
        Some("picture") => [true, false, true, true, false],
        Some("progress") | Some("slider") => [true, false, true, false, true],
        Some("checkbox") | Some("radio") | Some("toggle") => [true, true, true, false, true],
        Some("sidebar") => [true, true, true, true, true],
        Some("tab") => [true, true, true, false, true],
        Some("listbox") | Some("listview") | Some("combobox") | Some("dropdownlist") => {
            [true, true, true, true, true]
        }
        _ => [true, true, true, true, true],
    }
}

fn refresh_fields(
    props: &GuiHandle,
    doc: &SkinDoc,
    target: &Target,
    state: &str,
    tab: i32,
) -> Result<(), String> {
    let selector = target.selector(state);
    set_text(props, "sel_label", &format!("{selector}"));
    let state_name = match state {
        "hover" => "Hover",
        "pressed" => "Pressed",
        "checked" => "Checked",
        "focus" => "Focus",
        _ => "Normal",
    };
    set_text(props, "state", state_name);
    let allowed = allowed_tabs(target.type_name.as_deref());
    let active_tab = tab.clamp(0, TABS.len() as i32 - 1) as usize;
    set_value(props, "ptabs", active_tab as i32 + 1)?;
    let mut any_visible = false;
    for field in FIELDS {
        let visible = field.tab == active_tab && allowed[field.tab];
        any_visible |= visible;
        update(
            props,
            &format!("{}_label", field.id),
            ark_gui::ControlUpdate {
                visible: Some(visible),
                ..Default::default()
            },
        )?;
        update(
            props,
            field.id,
            ark_gui::ControlUpdate {
                visible: Some(visible),
                ..Default::default()
            },
        )?;
        if is_color(field.id) {
            let _ = update(
                props,
                &format!("{}_swatch", field.id),
                ark_gui::ControlUpdate {
                    visible: Some(visible),
                    ..Default::default()
                },
            );
        }
    }
    set_text(props, "props_hint", if any_visible { "" } else { "Not applicable to this element" });

    let background = doc.property(&selector, "background");
    match background.and_then(parse_background) {
        Some(BackgroundValue::Solid(color)) => {
            set_value(props, "bg_mode", 1)?;
            set_text(props, "bg_color", &color_css(color));
            set_text(props, "bg_color2", "");
        }
        Some(BackgroundValue::Gradient(top, bottom)) => {
            set_value(props, "bg_mode", 2)?;
            set_text(props, "bg_color", &color_css(top));
            set_text(props, "bg_color2", &color_css(bottom));
        }
        None => {
            set_value(props, "bg_mode", 1)?;
            set_text(props, "bg_color", "");
            set_text(props, "bg_color2", "");
        }
    }

    for field in FIELDS {
        if field.id.starts_with("bg_") {
            continue;
        }
        let value = field_property(field.id)
            .and_then(|property| doc.property(&selector, property))
            .unwrap_or("");
        match field.id {
            "font_weight" => {
                let index = match value.to_ascii_lowercase().as_str() {
                    "bold" => 3,
                    "normal" => 2,
                    _ => 1,
                };
                set_value(props, field.id, index)?;
            }
            "align" => {
                let index = match value.to_ascii_lowercase().as_str() {
                    "left" => 2,
                    "center" => 3,
                    "right" => 4,
                    _ => 1,
                };
                set_value(props, field.id, index)?;
            }
            "wrap" => {
                let index = match value.to_ascii_lowercase().as_str() {
                    "true" => 2,
                    "false" => 3,
                    _ => 1,
                };
                set_value(props, field.id, index)?;
            }
            _ => set_text(props, field.id, value),
        }
        if is_color(field.id) {
            paint_swatch(props, field.id, value)?;
        }
    }
    Ok(())
}

fn field_property(id: &str) -> Option<&'static str> {
    Some(match id {
        "fg_color" => "color",
        "font_family" => "font-family",
        "font_size" => "font-size",
        "border_color" => "border-color",
        "border_width" => "border-width",
        "radius" => "radius",
        "padding" => "padding",
        "shadow_color" => "shadow-color",
        "shadow_blur" => "shadow",
        "shadow_offset" => "shadow-offset",
        "accent_color" => "accent-color",
        "disabled_bg" => "disabled-background",
        "disabled_accent" => "disabled-accent-color",
        "disabled_fg" => "disabled-color",
        "scroll_track" => "scrollbar-track",
        "scroll_thumb" => "scrollbar-thumb",
        "scroll_arrow" => "scrollbar-arrow",
        "scroll_arrow_bg" => "scrollbar-arrow-bg",
        _ => return None,
    })
}

fn paint_swatch(props: &GuiHandle, field: &str, value: &str) -> Result<(), String> {
    let color = parse_color(value);
    let id = format!("{field}_swatch");
    send(
        props,
        GuiCmd::SetControlStyle {
            id,
            style: StyleProps {
                bg: Some(color.unwrap_or(0xFFFFFFFF)),
                border: Some(0xFF808080),
                border_width: Some(1),
                ..Default::default()
            },
        },
    )
}

fn apply_fields(
    props: &GuiHandle,
    doc: &mut SkinDoc,
    target: &Target,
    state: &str,
) -> Result<(), String> {
    let selector = target.selector(state);
    let mode = query_value(props, "bg_mode").unwrap_or(1);
    let color1 = query_text(props, "bg_color")?.trim().to_string();
    let color2 = query_text(props, "bg_color2")?.trim().to_string();
    match (mode, color1.is_empty(), color2.is_empty()) {
        (1, true, _) => doc.set_property(&selector, "background", None),
        (1, false, _) => {
            let color = parse_color(&color1)
                .ok_or_else(|| format!("invalid colour `{color1}`"))?;
            doc.set_property(&selector, "background", Some(&color_css(color)));
        }
        (_, true, true) => doc.set_property(&selector, "background", None),
        (_, false, false) => {
            let top = parse_color(&color1)
                .ok_or_else(|| format!("invalid colour `{color1}`"))?;
            let bottom = parse_color(&color2)
                .ok_or_else(|| format!("invalid colour `{color2}`"))?;
            doc.set_property(
                &selector,
                "background",
                Some(&background_css(BackgroundValue::Gradient(top, bottom))),
            );
        }
        _ => return Err("a gradient needs both colours".into()),
    }

    for field in FIELDS {
        let Some(property) = field_property(field.id) else {
            continue;
        };
        let value = match field.id {
            "font_weight" => {
                match query_value(props, field.id).unwrap_or(1) {
                    2 => "normal".to_string(),
                    3 => "bold".to_string(),
                    _ => String::new(),
                }
            }
            "align" => match query_value(props, field.id).unwrap_or(1) {
                2 => "left".to_string(),
                3 => "center".to_string(),
                4 => "right".to_string(),
                _ => String::new(),
            },
            "wrap" => match query_value(props, field.id).unwrap_or(1) {
                2 => "true".to_string(),
                3 => "false".to_string(),
                _ => String::new(),
            },
            _ => query_text(props, field.id)?.trim().to_string(),
        };
        if value.is_empty() {
            doc.set_property(&selector, property, None);
            continue;
        }
        if is_color(field.id) {
            let color =
                parse_color(&value).ok_or_else(|| format!("invalid colour `{value}`"))?;
            doc.set_property(&selector, property, Some(&color_css(color)));
        } else if matches!(
            field.id,
            "font_size"
                | "border_width"
                | "radius"
                | "padding"
                | "shadow_blur"
                | "shadow_offset"
        ) {
            let number: i32 = value
                .parse()
                .map_err(|_| format!("`{}` must be a number", field.label))?;
            if number < 0 {
                return Err(format!("`{}` cannot be negative", field.label));
            }
            doc.set_property(&selector, property, Some(&number.to_string()));
        } else {
            doc.set_property(&selector, property, Some(&value));
        }
    }
    Ok(())
}

fn select_target(
    catalog: &mut Catalog,
    props: &GuiHandle,
    all_targets: &[Target],
    doc: &SkinDoc,
    target_index: usize,
    active_sample: &mut Option<usize>,
    state: &str,
    tab: i32,
) -> Result<(), String> {
    if target_index >= all_targets.len() {
        return Ok(());
    }
    let target = &all_targets[target_index];
    if active_sample.is_none() || !target.matches(&catalog.samples[active_sample.unwrap()]) {
        *active_sample = catalog
            .samples
            .iter()
            .position(|sample| target.matches(sample));
    }
    refresh_fields(props, doc, target, state, tab)?;
    force_state(catalog, active_sample, state);
    highlight(catalog, target, *active_sample);
    Ok(())
}

fn force_state(catalog: &Catalog, active: &mut Option<usize>, state: &str) {
    for sample in &catalog.samples {
        let _ = send(
            &catalog.handle,
            GuiCmd::SetControlState {
                id: sample.id.clone(),
                hovered: Some(false),
                pressed: Some(false),
                checked: Some(false),
                focused: Some(false),
            },
        );
    }
    if let Some(index) = *active {
        if let Some(sample) = catalog.samples.get(index) {
            let (hovered, pressed, checked, focused) = match state {
                "hover" => (true, false, false, false),
                "pressed" => (false, true, false, false),
                "checked" => (false, false, true, false),
                "focus" => (false, false, false, true),
                _ => (false, false, false, false),
            };
            let _ = send(
                &catalog.handle,
                GuiCmd::SetControlState {
                    id: sample.id.clone(),
                    hovered: Some(hovered),
                    pressed: Some(pressed),
                    checked: Some(checked),
                    focused: Some(focused),
                },
            );
        }
    }
}

fn highlight(catalog: &Catalog, target: &Target, active: Option<usize>) {
    let selection = if target.type_name.as_deref() == Some("window") {
        Some((2, 2, catalog.view.w - 4, catalog.view.h - 4))
    } else {
        active.and_then(|index| catalog.samples.get(index)).map(|sample| {
            (
                sample.base.x,
                sample.base.y - catalog.scroll,
                sample.base.w,
                sample.base.h,
            )
        })
    };
    let _ = send(&catalog.handle, GuiCmd::SetDesignSelection(selection));
}

fn select_highlight(catalog: &Catalog, target: &Target, active: Option<usize>) {
    highlight(catalog, target, active);
}

fn apply_theme(catalog: &Catalog, theme: Theme, doc: &SkinDoc) {
    let _ = send(&catalog.handle, GuiCmd::SetTheme(theme));
    let _ = send(
        &catalog.handle,
        GuiCmd::LoadSkin {
            skin: doc.to_skin(),
        },
    );
}

fn relayout(
    main: &GuiHandle,
    catalog: &mut Catalog,
    layout: Layout,
    elements_visible: bool,
) -> Result<(), String> {
    update(
        main,
        "target_list",
        ark_gui::ControlUpdate {
            x: Some(layout.elements.x),
            y: Some(layout.elements.y),
            w: Some(layout.elements.w - 16),
            h: Some(layout.elements.h),
            visible: Some(elements_visible),
            ..Default::default()
        },
    )?;
    send(
        &catalog.handle,
        GuiCmd::MoveWindow {
            x: Some(layout.catalog.x),
            y: Some(layout.catalog.y),
            w: Some(layout.catalog.w),
            h: Some(layout.catalog.h),
        },
    )?;
    catalog.view = layout.catalog;
    catalog.max_scroll = (catalog.content_h - catalog.view.h).max(0);
    catalog.scroll = catalog.scroll.clamp(0, catalog.max_scroll);
    position_catalog(catalog);
    Ok(())
}

fn position_catalog(catalog: &mut Catalog) {
    for placed in &catalog.placed {
        let _ = update(
            &catalog.handle,
            &placed.id,
            ark_gui::ControlUpdate {
                y: Some(placed.base.y - catalog.scroll),
                ..Default::default()
            },
        );
    }
}

impl Catalog {
    fn hit_test(&self, x: i32, y: i32) -> Option<(usize, usize)> {
        self.samples
            .iter()
            .enumerate()
            .rev()
            .find(|(_, sample)| {
                Rect {
                    y: sample.base.y - self.scroll,
                    ..sample.base
                }
                .contains(x, y)
            })
            .map(|(index, sample)| (sample.target, index))
    }
}

#[derive(Default)]
struct Builder {
    samples: Vec<Sample>,
    placed: Vec<Placed>,
    index: usize,
}

impl Builder {
    fn add(&mut self, window: &mut GuiWindow, mut control: GuiControl, target: usize) {
        let id = format!("s{}", self.index);
        control.id = id.clone();
        control.design_only = true;
        let base = Rect {
            x: control.x,
            y: control.y,
            w: control.w,
            h: control.h,
        };
        let list = target_defs();
        let target_def = &list[target];
        self.samples.push(Sample {
            id: id.clone(),
            base,
            target,
            type_name: target_def.type_name.clone(),
            class: target_def.class.clone(),
        });
        self.placed.push(Placed { id, base });
        window.add_control(control);
        self.index += 1;
    }

    fn extra(&mut self, window: &mut GuiWindow, mut control: GuiControl) {
        let id = format!("x{}", self.index);
        control.id = id.clone();
        control.design_only = true;
        let base = Rect {
            x: control.x,
            y: control.y,
            w: control.w,
            h: control.h,
        };
        self.placed.push(Placed { id, base });
        window.add_control(control);
        self.index += 1;
    }

    fn heading(&mut self, window: &mut GuiWindow, text: &str, x: i32, y: i32) {
        let mut label = GuiControl::label("heading", text, x, y, 280, 22);
        label.class = Some("section".into());
        self.extra(window, label);
    }
}

fn build_catalog(window: &mut GuiWindow) -> (Vec<Sample>, Vec<Placed>, i32) {
    let mut b = Builder::default();
    let x1 = 10;
    b.heading(window, "TEXTS", x1, 8);
    let texts = [
        (1usize, None, "Normal text", 24),
        (2, Some("title"), "Window title", 34),
        (3, Some("subtitle"), "Panel subtitle", 24),
        (4, Some("section"), "SECTION", 24),
        (5, Some("muted"), "Muted text", 24),
        (6, Some("status"), "Status: ready", 24),
    ];
    let mut y = 34;
    for (target, class, caption, height) in texts {
        let mut label = GuiControl::label("text", caption, x1, y, 280, height);
        label.class = class.map(str::to_string);
        b.add(window, label, target);
        y += height + 6;
    }
    b.heading(window, "BUTTONS", x1, y + 4);
    y += 30;
    for (target, class, caption) in [
        (7usize, None, "Button"),
        (8, Some("primary"), "Primary"),
        (9, Some("danger"), "Danger"),
    ] {
        let mut button = GuiControl::button("button", caption, x1, y, 150, 30);
        button.class = class.map(str::to_string);
        b.add(window, button, target);
        y += 36;
    }
    b.heading(window, "INPUTS", x1, y + 4);
    y += 30;
    b.add(
        window,
        GuiControl::edit("edit", "Editable text", x1, y, 280, 28),
        10,
    );
    y += 36;
    b.add(
        window,
        GuiControl::checkbox("check", "CheckBox", x1, y, 150, 24),
        11,
    );
    b.add(
        window,
        GuiControl::radio("radio", "Option", x1 + 160, y, 150, 24),
        12,
    );
    y += 34;
    let mut combo = GuiControl::combobox("combo", "Combo", x1, y, 200, 28);
    combo.items = vec!["One".into(), "Two".into()];
    combo.value = 1;
    combo.text = "One".into();
    b.add(window, combo, 13);
    y += 36;
    let mut drop = GuiControl::dropdownlist("drop", x1, y, 200, 28);
    drop.items = vec!["One".into(), "Two".into()];
    drop.value = 1;
    drop.text = "One".into();
    b.add(window, drop, 14);
    y += 42;
    b.add(
        window,
        GuiControl::toggle("toggle", "Toggle", x1, y, 180, 30),
        23,
    );
    // A docked sidebar glues itself to the window's left edge: float it in its cell.
    let mut sidebar = GuiControl::sidebar("sidebar", x1 + 200, y, 64, 100);
    sidebar.sidebar_float = true;
    sidebar.sidebar_offset_x = sidebar.x;
    sidebar.sidebar_offset_y = sidebar.y;
    b.add(window, sidebar, 24);
    y += 110;

    let x2 = 300;
    let mut y2 = 8;
    b.heading(window, "PROGRESS / SLIDER / TABS", x2, y2);
    y2 += 24;
    let mut progress = GuiControl::progress("progress", x2, y2, 280, 16);
    progress.value = 65;
    b.add(window, progress, 15);
    y2 += 28;
    let mut slider = GuiControl::slider("slider", x2, y2, 280, 24);
    slider.value = 40;
    b.add(window, slider, 16);
    y2 += 36;
    let mut tab = GuiControl::tab("tab", x2, y2, 280, 46);
    tab.tabs = vec!["General".into(), "Advanced".into()];
    tab.value = 1;
    tab.active = 0;
    b.add(window, tab, 17);
    y2 += 56;
    let mut picture = GuiControl::picture("picture", "", x2, y2, 280, 50);
    picture.class = None;
    b.add(window, picture, 18);
    y2 += 60;

    b.heading(window, "LISTS", x2, y2);
    y2 += 24;
    let mut listbox = GuiControl::listbox("listbox", x2, y2, 280, 70);
    listbox.items = vec!["First".into(), "Second".into(), "Third".into()];
    b.add(window, listbox, 19);
    y2 += 80;
    let mut listview = GuiControl::listview("listview", "Name|Value", x2, y2, 280, 80);
    listview.grid = vec![
        vec!["Alice".into(), "10".into()],
        vec!["Bob".into(), "20".into()],
    ];
    b.add(window, listview, 20);
    y2 += 92;

    b.heading(window, "CONTAINERS AND PANELS", x2, y2);
    y2 += 24;
    let mut card = GuiControl::groupbox("card", "", x2, y2, 280, 90);
    card.class = Some("card".into());
    b.add(window, card, 21);
    b.extra(
        window,
        GuiControl::label("card_title", "Container .card", x2 + 14, y2 + 12, 250, 22),
    );
    let mut card_button = GuiControl::button("card_button", "Inner button", x2 + 14, y2 + 44, 150, 28);
    card_button.class = Some("primary".into());
    b.extra(window, card_button);
    y2 += 100;

    let mut panel = GuiControl::groupbox("panel", "", x2, y2, 280, 100);
    panel.class = Some("dialog".into());
    b.add(window, panel, 22);
    b.extra(
        window,
        GuiControl::label("panel_title", "Panel .dialog", x2 + 14, y2 + 12, 250, 22),
    );
    b.extra(
        window,
        GuiControl::button("panel_ok", "OK", x2 + 14, y2 + 62, 120, 28),
    );
    y2 += 110;
    let content_h = y2.max(y + 20);
    (b.samples, b.placed, content_h)
}

fn spawn_catalog(parent: HWND, rect: Rect, theme: Theme) -> Catalog {
    let mut window = GuiWindow::new_child("Catalog", rect.w, rect.h, parent, rect.x, rect.y);
    window.theme = theme;
    window.caption = false;
    window.native_title_bar = false;
    window.tool_window = true;
    window.pointer_events = true;
    let (samples, placed, content_h) = build_catalog(&mut window);
    let handle = ark_gui::spawn(window);
    let mut catalog = Catalog {
        handle,
        samples,
        placed,
        scroll: 0,
        max_scroll: (content_h - rect.h).max(0),
        view: rect,
        content_h,
    };
    position_catalog(&mut catalog);
    catalog
}

fn open_dialog(current: &Path) -> Result<Option<(SkinDoc, PathBuf)>, String> {
    let initial = current.to_string_lossy();
    let selected = ark_win::dialog::file_dialog(&ark_win::dialog::FileDialogOptions {
        kind: 0,
        flags: 1 | 2, // they exist
        owner: Some(unsafe { ark_win::GetForegroundWindow() }),
        initial: &initial,
        title: "Open .arkskin",
        filter: "ARK skins (*.arkskin)",
    })?;
    let Some(name) = selected.first() else {
        return Ok(None);
    };
    let path = PathBuf::from(name);
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Ok(Some((SkinDoc::parse(&source), path)))
}

fn save_skin(doc: &SkinDoc, path: &Path) -> Result<PathBuf, String> {
    let mut target = path.to_path_buf();
    if target.extension().is_none() {
        target.set_extension("arkskin");
    }
    std::fs::write(&target, doc.to_text())
        .map_err(|error| format!("cannot save {}: {error}", target.display()))?;
    Ok(target)
}

fn normalized_value(name: &str, value: &str) -> String {
    if matches!(
        name.to_ascii_lowercase().as_str(),
        "background" | "background-color" | "bg"
    ) {
        if let Some(background) = parse_background(value) {
            return background_css(background);
        }
    }
    if let Some(color) = parse_color(value) {
        return color_css(color);
    }
    value.to_string()
}

fn doc_content(doc: &SkinDoc) -> Vec<(String, Vec<(String, String)>)> {
    doc.rules()
        .into_iter()
        .map(|rule| {
            let mut decls: Vec<(String, String)> = rule
                .decls
                .iter()
                .map(|decl| {
                    (
                        decl.name.to_ascii_lowercase(),
                        normalized_value(&decl.name, &decl.value),
                    )
                })
                .collect();
            decls.sort_by(|a, b| a.0.cmp(&b.0));
            (rule.selector.canonical(), decls)
        })
        .collect()
}

fn is_unsaved(doc: &SkinDoc, saved_text: &str) -> bool {
    let saved = SkinDoc::parse(saved_text);
    doc_content(doc) != doc_content(&saved)
}

fn read_filename_box(main: &GuiHandle) -> Option<PathBuf> {
    let requested = query_text(main, "filename").ok()?;
    let requested = requested.trim();
    if requested.is_empty() {
        return None;
    }
    let mut path = PathBuf::from(requested);
    if path.extension().is_none() {
        path.set_extension("arkskin");
    }
    Some(path)
}

fn save_to_disk(
    main: &GuiHandle,
    doc: &SkinDoc,
    path: &mut PathBuf,
    saved_text: &mut String,
    disk_backed: &mut bool,
) -> Result<(), String> {
    let saved = save_skin(doc, path.as_path())?;
    *path = saved;
    *disk_backed = true;
    *saved_text = doc.to_text();
    set_text(main, "filename", &path.to_string_lossy());
    set_text(main, "status", &format!("Saved {}", path.display()));
    Ok(())
}

fn save_current(
    main: &GuiHandle,
    doc: &SkinDoc,
    path: &mut PathBuf,
    saved_text: &mut String,
    disk_backed: &mut bool,
) -> Result<(), String> {
    if let Some(typed) = read_filename_box(main) {
        *path = typed;
    }
    save_to_disk(main, doc, path, saved_text, disk_backed)
}

fn save_as_current(
    main: &GuiHandle,
    doc: &SkinDoc,
    path: &mut PathBuf,
    saved_text: &mut String,
    disk_backed: &mut bool,
) -> Result<bool, String> {
    match save_as(doc, path.as_path())? {
        Some(saved) => {
            *path = saved;
            *disk_backed = true;
            *saved_text = doc.to_text();
            set_text(main, "filename", &path.to_string_lossy());
            set_text(main, "status", &format!("Saved {}", path.display()));
            Ok(true)
        }
        None => Ok(false),
    }
}

fn confirm_unsaved(
    main: &GuiHandle,
    doc: &SkinDoc,
    path: &mut PathBuf,
    saved_text: &mut String,
    disk_backed: &mut bool,
) -> bool {
    let dirty = is_unsaved(doc, saved_text);
    let typed = if dirty && *disk_backed {
        read_filename_box(main)
    } else {
        None
    };
    let prompt_path = typed.clone().unwrap_or_else(|| path.clone());
    let answer = if dirty {
        ask_unsaved(main.hwnd, &prompt_path, "AutoRustKey Skin Designer")
    } else {
        UnsavedAnswer::Cancel
    };
    match decide_unsaved(dirty, answer, *disk_backed) {
        UnsavedAction::Proceed => true,
        UnsavedAction::Stay => false,
        UnsavedAction::Save => {
            if let Some(typed) = typed {
                *path = typed;
            }
            match save_to_disk(main, doc, path, saved_text, disk_backed) {
                Ok(()) => true,
                Err(error) => {
                    set_text(main, "status", &error);
                    false
                }
            }
        }
        UnsavedAction::SaveAs => match save_as_current(main, doc, path, saved_text, disk_backed) {
            Ok(true) => true,
            Ok(false) => {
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

fn save_as(doc: &SkinDoc, current: &Path) -> Result<Option<PathBuf>, String> {
    let initial = current.to_string_lossy();
    let selected = ark_win::dialog::file_dialog(&ark_win::dialog::FileDialogOptions {
        kind: b'S',
        flags: 2 | 16, // the folder exists, asks before replacing
        owner: Some(unsafe { ark_win::GetForegroundWindow() }),
        initial: &initial,
        title: "Save .arkskin",
        filter: "ARK skins (*.arkskin)",
    })?;
    let Some(name) = selected.first() else {
        return Ok(None);
    };
    let mut path = PathBuf::from(name);
    if path.extension().is_none() {
        path.set_extension("arkskin");
    }
    std::fs::write(&path, doc.to_text())
        .map_err(|error| format!("cannot save {}: {error}", path.display()))?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_document_is_not_unsaved() {
        let doc = SkinDoc::default();
        assert!(!is_unsaved(&doc, &doc.to_text()));
    }

    #[test]
    fn opened_document_is_clean_and_reverted_edit_is_clean() {
        let source = "window {\n    background: #FF112233;\n}\n";
        let mut doc = SkinDoc::parse(source);
        let saved = doc.to_text();
        assert!(!is_unsaved(&doc, &saved));

        doc.set_property("window", "background", Some("#FF445566"));
        assert!(is_unsaved(&doc, &saved));
        doc.set_property("window", "background", Some("#FF112233"));
        assert!(!is_unsaved(&doc, &saved));
    }

    #[test]
    fn edit_then_remove_on_empty_document_is_clean() {
        let mut doc = SkinDoc::default();
        let saved = doc.to_text();
        doc.set_property("button", "color", Some("#FF000000"));
        assert!(is_unsaved(&doc, &saved));
        doc.set_property("button", "color", None);
        assert!(!is_unsaved(&doc, &saved));
    }

    #[test]
    fn colours_compare_by_value_not_formatting() {
        let source = "button{color:#aabbcc;background:#112233}";
        let mut doc = SkinDoc::parse(source);
        let saved = doc.to_text();
        let color = color_css(parse_color("#aabbcc").unwrap());
        let background = color_css(parse_color("#112233").unwrap());
        doc.set_property("button", "color", Some(&color));
        doc.set_property("button", "background", Some(&background));
        assert!(!is_unsaved(&doc, &saved));

        let changed = color_css(parse_color("#aabbcd").unwrap());
        doc.set_property("button", "color", Some(&changed));
        assert!(is_unsaved(&doc, &saved));
    }
}
