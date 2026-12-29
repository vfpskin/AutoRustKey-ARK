//! Visual MsgBox designer: edit the text/buttons/icon/theme, see the real
//! dialog in an embedded preview and copy the generated `.ark` call.
//!
//! The preview is the actual `dialogs::Dialog` painted on a child window
//! (see `ark_gui::dialogs::preview_message_box`), so it cannot drift from what
//! `MsgBox()` opens. The binary is independent of the runtime: the generated
//! line is plain AutoRustKey/AHK v2.

use ark_gui::dialogs::{
    self, button_labels, default_button_index, Buttons, Icon, MsgBoxPreview,
};
use ark_gui::{
    Control as GuiControl, ControlUpdate, GuiCmd, GuiHandle, GuiWindow, Skin, Theme,
};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

const MARGIN: i32 = 12;
const LEFT_W: i32 = 344;
const CONTROL_X: i32 = 16;
const CONTROL_W: i32 = 312;
const PREVIEW_X: i32 = LEFT_W + MARGIN;
const CODE_H: i32 = 118;

const DEFAULT_TITLE: &str = "Save changes?";
const DEFAULT_TEXT: &str =
    "3 records were modified without saving.\nDo you want to save before exiting?";

const ICONS: [&str; 5] = ["Info", "Success", "Warning", "Error", "Question"];
const THEMES: [&str; 5] = ["Dark", "Light", "Blue", "Red", "Green"];

#[derive(Clone, Copy)]
struct Areas {
    preview: (i32, i32, i32, i32),
    code: (i32, i32, i32, i32),
    code_label: (i32, i32, i32, i32),
}

fn areas(w: i32, h: i32) -> Areas {
    let px = PREVIEW_X;
    let pw = (w - px - MARGIN).max(240);
    let code_y = h - MARGIN - CODE_H;
    let label_y = code_y - 22;
    let preview_y = 34;
    let preview_h = (label_y - 8 - preview_y).max(140);
    Areas {
        preview: (px, preview_y, pw, preview_h),
        code: (px, code_y, pw, CODE_H),
        code_label: (px, label_y, pw, 18),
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
        (1280, 860)
    };
    ((sw - 60).clamp(980, 1500), (sh - 70).clamp(720, 980))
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

fn theme_by_index(index: i32) -> Theme {
    match index {
        2 => Theme::light(),
        3 => Theme::blue(),
        4 => Theme::red(),
        5 => Theme::green(),
        _ => Theme::dark(),
    }
}

fn icon_from(index: i32) -> Icon {
    match index {
        2 => Icon::Success,
        3 => Icon::Warning,
        4 => Icon::Error,
        5 => Icon::Question,
        _ => Icon::Info,
    }
}

fn buttons_from(index: i32) -> Buttons {
    match index {
        2 => Buttons::OkCancel,
        3 => Buttons::YesNo,
        4 => Buttons::YesNoCancel,
        5 => Buttons::RetryCancel,
        6 => Buttons::AbortRetryIgnore,
        _ => Buttons::Ok,
    }
}

fn buttons_options() -> Vec<String> {
    [
        "OK",
        "OK / Cancel",
        "Yes / No",
        "Yes / No / Cancel",
        "Retry / Cancel",
        "Abort / Retry / Ignore",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn default_items(buttons: Buttons) -> Vec<String> {
    button_labels(buttons)
        .iter()
        .enumerate()
        .map(|(i, label)| format!("{}. {label}", i + 1))
        .collect()
}

fn refresh(main: &GuiHandle, preview: &MsgBoxPreview, skin: Option<&Skin>) {
    let theme = theme_by_index(query_value(main, "theme").unwrap_or(1));
    let title = query_text(main, "title").unwrap_or_default();
    let text = query_text(main, "text").unwrap_or_default();
    let buttons = buttons_from(query_value(main, "buttons").unwrap_or(1));
    let icon = icon_from(query_value(main, "icon").unwrap_or(1));
    let default_index = (query_value(main, "default").unwrap_or(1).max(1) - 1) as usize;
    let timeout = query_text(main, "timeout")
        .unwrap_or_default()
        .trim()
        .parse::<u32>()
        .unwrap_or(0);

    let empty = Skin::new();
    preview.update(
        &theme,
        skin.unwrap_or(&empty),
        &text,
        &title,
        buttons,
        icon,
        default_index,
    );
    set_text(
        main,
        "code",
        &generated_code(&text, &title, buttons, icon, default_index, timeout),
    );
}

fn options_string(buttons: Buttons, icon: Icon, default_index: usize, timeout: u32) -> String {
    let mut parts = vec![
        match buttons {
            Buttons::Ok => "OK",
            Buttons::OkCancel => "OKCancel",
            Buttons::YesNo => "YesNo",
            Buttons::YesNoCancel => "YesNoCancel",
            Buttons::RetryCancel => "RetryCancel",
            Buttons::AbortRetryIgnore => "AbortRetryIgnore",
        }
        .to_string(),
        match icon {
            Icon::Info => "Iconi",
            Icon::Success => "Icon+",
            Icon::Warning => "Icon!",
            Icon::Error => "Iconx",
            Icon::Question => "Icon?",
        }
        .to_string(),
    ];
    if default_index > 0 {
        parts.push(format!("Default{}", default_index + 1));
    }
    if timeout > 0 {
        parts.push(format!("T{timeout}"));
    }
    parts.join(" ")
}

fn generated_code(
    text: &str,
    title: &str,
    buttons: Buttons,
    icon: Icon,
    default_index: usize,
    timeout: u32,
) -> String {
    format!(
        "r := MsgBox({}, {}, \"{}\")\n\n; r is OK, Cancel, Yes, No, Abort, Retry, Ignore or Timeout.",
        ahk_string(text),
        ahk_string(title),
        options_string(buttons, icon, default_index, timeout)
    )
}

/// Quote a string for AHK v2 source: doubled quotes and backticks, `\n` as
/// `` `n ``. A doubled quote is the AHK escape; see `ark-script` lexer.
fn ahk_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\"\""),
            '`' => out.push_str("``"),
            '\n' => out.push_str("`n"),
            '\r' => {}
            '\t' => out.push_str("`t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn open_skin() -> Result<Option<(Skin, PathBuf)>, String> {
    let selected = ark_win::dialog::file_dialog(&ark_win::dialog::FileDialogOptions {
        kind: 0,
        flags: 1 | 2, // they exist
        owner: Some(unsafe { ark_win::GetForegroundWindow() }),
        initial: "",
        title: "Open skin for MsgBox",
        filter: "ARK skins (*.arkskin)",
    })?;
    let Some(name) = selected.first() else {
        return Ok(None);
    };
    let path = PathBuf::from(name);
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Ok(Some((Skin::parse(&source), path)))
}

fn spawn_main(width: i32, height: i32, areas: &Areas) -> GuiHandle {
    let mut window = GuiWindow::new("AutoRustKey MsgBox Designer", width, height);
    window.native_title_bar = true;
    window.theme = Theme::dark();
    window.min_w = 980;
    window.min_h = 720;

    window.add_control(GuiControl::label("title_label", "Title", CONTROL_X, 12, CONTROL_W, 18));
    window.add_control(GuiControl::edit("title", DEFAULT_TITLE, CONTROL_X, 32, CONTROL_W, 30));

    window.add_control(GuiControl::label("text_label", "Message", CONTROL_X, 72, CONTROL_W, 18));
    window.add_control(
        GuiControl::edit("text", DEFAULT_TEXT, CONTROL_X, 92, CONTROL_W, 110).with_rows(4),
    );

    window.add_control(GuiControl::label("icon_label", "Icon", CONTROL_X, 212, 150, 18));
    let mut icon = GuiControl::dropdownlist("icon", CONTROL_X, 232, 108, 30);
    icon.items = ICONS.iter().map(|s| s.to_string()).collect();
    icon.value = 5;
    icon.text = ICONS[4].to_string();
    window.add_control(icon);

    window.add_control(GuiControl::label("buttons_label", "Buttons", 128, 212, 200, 18));
    let mut buttons = GuiControl::dropdownlist("buttons", 128, 232, 200, 30);
    buttons.items = buttons_options();
    buttons.value = 4;
    buttons.text = "Yes / No / Cancel".to_string();
    window.add_control(buttons);

    window.add_control(GuiControl::label(
        "default_label",
        "Default button",
        CONTROL_X,
        272,
        150,
        18,
    ));
    let mut default = GuiControl::dropdownlist("default", CONTROL_X, 292, 150, 30);
    default.items = default_items(Buttons::YesNoCancel);
    default.value = 1;
    default.text = default.items[0].clone();
    window.add_control(default);

    window.add_control(GuiControl::label("timeout_label", "Timeout (s)", 178, 272, 150, 18));
    window.add_control(GuiControl::edit("timeout", "0", 178, 292, 150, 30));

    window.add_control(GuiControl::label("theme_label", "Theme", CONTROL_X, 332, 150, 18));
    let mut theme = GuiControl::dropdownlist("theme", CONTROL_X, 352, 150, 30);
    theme.items = THEMES.iter().map(|s| s.to_string()).collect();
    theme.value = 1;
    theme.text = THEMES[0].to_string();
    window.add_control(theme);

    window.add_control(GuiControl::label(
        "skin_label",
        "Skin (.arkskin)",
        CONTROL_X,
        392,
        CONTROL_W,
        18,
    ));
    let mut skin = GuiControl::edit("skin", "No skin", CONTROL_X, 412, 172, 30);
    skin.read_only = true;
    window.add_control(skin);
    window.add_control(GuiControl::button("open_skin", "Open…", 192, 412, 68, 30));
    window.add_control(GuiControl::button("clear_skin", "Clear", 264, 412, 64, 30));

    window.add_control(GuiControl::button("test", "Test", CONTROL_X, 456, 96, 32));
    window.add_control(GuiControl::button("copy", "Copy code", 122, 456, 110, 32));
    window.add_control(GuiControl::button("reset", "Reset", 242, 456, 86, 32));

    window.add_control(GuiControl::label("status", "Ready.", CONTROL_X, 500, CONTROL_W, 70));

    window.add_control(GuiControl::label(
        "preview_label",
        "Preview",
        areas.preview.0,
        12,
        200,
        18,
    ));
    window.add_control(GuiControl::label(
        "code_label",
        "Generated code",
        areas.code_label.0,
        areas.code_label.1,
        areas.code_label.2,
        areas.code_label.3,
    ));
    let mut code = GuiControl::edit(
        "code",
        "",
        areas.code.0,
        areas.code.1,
        areas.code.2,
        areas.code.3,
    )
    .with_rows(5);
    code.read_only = true;
    window.add_control(code);

    ark_gui::spawn(window)
}

fn report_error(error: &str) {
    let message = ark_win::wide(error);
    let title = ark_win::wide("AutoRustKey MsgBox Designer");
    unsafe {
        ark_win::MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            0x10,
        );
    }
}

pub fn main() {
    if let Err(error) = run() {
        report_error(&error);
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let (width, height) = work_size();
    let initial_areas = areas(width, height);
    let main = spawn_main(width, height, &initial_areas);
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

    let mut skin: Option<(Skin, PathBuf)> = None;
    let preview = dialogs::preview_message_box(
        main.hwnd,
        initial_areas.preview,
        &Theme::dark(),
        &Skin::new(),
        DEFAULT_TEXT,
        DEFAULT_TITLE,
        Buttons::YesNoCancel,
        Icon::Question,
        2,
    );
    refresh(&main, &preview, skin.as_ref().map(|(skin, _)| skin));

    'editor: loop {
        let mut received = false;
        while let Ok(event) = main.event_rx.try_recv() {
            received = true;
            match event.event {
                "close" => break 'editor,
                "size" => {
                    let next = areas(event.width, event.height);
                    let _ = send(
                        &main,
                        GuiCmd::UpdateControl {
                            id: "preview_label".into(),
                            update: ControlUpdate {
                                x: Some(next.preview.0),
                                y: Some(12),
                                ..Default::default()
                            },
                        },
                    );
                    let _ = send(
                        &main,
                        GuiCmd::UpdateControl {
                            id: "code_label".into(),
                            update: ControlUpdate {
                                x: Some(next.code_label.0),
                                y: Some(next.code_label.1),
                                w: Some(next.code_label.2),
                                ..Default::default()
                            },
                        },
                    );
                    let _ = send(
                        &main,
                        GuiCmd::UpdateControl {
                            id: "code".into(),
                            update: ControlUpdate {
                                x: Some(next.code.0),
                                y: Some(next.code.1),
                                w: Some(next.code.2),
                                h: Some(next.code.3),
                                ..Default::default()
                            },
                        },
                    );
                    preview.set_rect(
                        next.preview.0,
                        next.preview.1,
                        next.preview.2,
                        next.preview.3,
                    );
                }
                "change" if event.control_id == "buttons" => {
                    let buttons = buttons_from(query_value(&main, "buttons").unwrap_or(1));
                    let _ = send(
                        &main,
                        GuiCmd::SetItems {
                            id: "default".into(),
                            items: default_items(buttons),
                        },
                    );
                    let _ = set_value(
                        &main,
                        "default",
                        default_button_index(buttons) as i32 + 1,
                    );
                    refresh(&main, &preview, skin.as_ref().map(|(skin, _)| skin));
                }
                "change" => {
                    refresh(&main, &preview, skin.as_ref().map(|(skin, _)| skin));
                }
                "click" => match event.control_id.as_str() {
                    "test" => {
                        let theme = theme_by_index(query_value(&main, "theme").unwrap_or(1));
                        let title = query_text(&main, "title").unwrap_or_default();
                        let text = query_text(&main, "text").unwrap_or_default();
                        let buttons = buttons_from(query_value(&main, "buttons").unwrap_or(1));
                        let icon = icon_from(query_value(&main, "icon").unwrap_or(1));
                        let default_index =
                            (query_value(&main, "default").unwrap_or(1).max(1) - 1) as usize;
                        let timeout = query_text(&main, "timeout")
                            .unwrap_or_default()
                            .trim()
                            .parse::<u32>()
                            .unwrap_or(0);
                        let empty = Skin::new();
                        let which = dialogs::message_box(
                            &theme,
                            skin.as_ref().map(|(s, _)| s).unwrap_or(&empty),
                            &text,
                            &title,
                            buttons,
                            icon,
                            default_index,
                            timeout.saturating_mul(1000),
                        );
                        let name = match which {
                            dialogs::ID_OK => "OK",
                            dialogs::ID_CANCEL => "Cancel",
                            dialogs::ID_YES => "Yes",
                            dialogs::ID_NO => "No",
                            dialogs::ID_ABORT => "Abort",
                            dialogs::ID_RETRY => "Retry",
                            dialogs::ID_IGNORE => "Ignore",
                            dialogs::ID_TIMEOUT => "Timeout",
                            _ => "?",
                        };
                        set_text(&main, "status", &format!("Test closed with '{name}'."));
                    }
                    "copy" => {
                        let title = query_text(&main, "title").unwrap_or_default();
                        let text = query_text(&main, "text").unwrap_or_default();
                        let buttons = buttons_from(query_value(&main, "buttons").unwrap_or(1));
                        let icon = icon_from(query_value(&main, "icon").unwrap_or(1));
                        let default_index =
                            (query_value(&main, "default").unwrap_or(1).max(1) - 1) as usize;
                        let timeout = query_text(&main, "timeout")
                            .unwrap_or_default()
                            .trim()
                            .parse::<u32>()
                            .unwrap_or(0);
                        let code =
                            generated_code(&text, &title, buttons, icon, default_index, timeout);
                        match ark_win::clipboard_set(&code) {
                            Ok(()) => set_text(&main, "status", "Code copied to the clipboard."),
                            Err(error) => set_text(&main, "status", &error),
                        }
                    }
                    "reset" => {
                        skin = None;
                        set_text(&main, "title", DEFAULT_TITLE);
                        set_text(&main, "text", DEFAULT_TEXT);
                        set_text(&main, "skin", "No skin");
                        set_text(&main, "timeout", "0");
                        let _ = set_value(&main, "icon", 5);
                        let _ = set_value(&main, "buttons", 4);
                        let _ = set_value(&main, "theme", 1);
                        let _ = send(
                            &main,
                            GuiCmd::SetItems {
                                id: "default".into(),
                                items: default_items(Buttons::YesNoCancel),
                            },
                        );
                        let _ = set_value(&main, "default", 1);
                        refresh(&main, &preview, None);
                        set_text(&main, "status", "Form reset.");
                    }
                    "open_skin" => match open_skin() {
                        Ok(Some((loaded, path))) => {
                            set_text(&main, "skin", &path.to_string_lossy());
                            skin = Some((loaded, path));
                            refresh(&main, &preview, skin.as_ref().map(|(skin, _)| skin));
                            set_text(&main, "status", "Skin loaded into the preview.");
                        }
                        Ok(None) => {}
                        Err(error) => set_text(&main, "status", &error),
                    },
                    "clear_skin" => {
                        skin = None;
                        set_text(&main, "skin", "No skin");
                        refresh(&main, &preview, None);
                        set_text(&main, "status", "Skin cleared.");
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if !received {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    drop(preview);
    let _ = main.close();
    Ok(())
}
