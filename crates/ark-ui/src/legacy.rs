//! Declarative `.arkui` documents.
//!
//! The format deliberately describes only window/control structure and event
//! handler names. Script logic remains in `.ark`; controls are limited to the
//! kinds already supported by `ark-gui`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FORMAT_VERSION: u32 = 1;
pub const MAX_DIMENSION: i32 = 16_384;

/// Reads the single opt-in declaration from the main `.ark` source.
///
/// Syntax: `#ArkUI "relative/path.arkui"`. The directive intentionally lives
/// outside the AHK parser so ordinary scripts keep their existing behavior.
pub fn script_ui_reference(source: &str) -> Result<Option<String>, String> {
    let mut found = None;
    for (index, raw) in source.lines().enumerate() {
        let mut line = raw.trim();
        if index == 0 {
            line = line.trim_start_matches('\u{feff}');
        }
        line = strip_comment(line).trim();
        if !line.to_ascii_lowercase().starts_with("#arkui") {
            continue;
        }
        if found.is_some() {
            return Err(format!("line {}: duplicate #ArkUI directive", index + 1));
        }
        let value = line["#arkui".len()..].trim();
        if value.is_empty() {
            return Err(format!(
                "line {}: expected `#ArkUI \"relative/path.arkui\"`",
                index + 1
            ));
        }
        let reference = parse_value(value, index + 1)?;
        if reference.trim().is_empty() {
            return Err(format!("line {}: #ArkUI path must not be empty", index + 1));
        }
        if Path::new(&reference).is_absolute() {
            return Err(format!(
                "line {}: #ArkUI path must be relative to the script directory",
                index + 1
            ));
        }
        if !reference.to_ascii_lowercase().ends_with(".arkui") {
            return Err(format!(
                "line {}: #ArkUI file must use the .arkui extension",
                index + 1
            ));
        }
        found = Some(reference);
    }
    Ok(found)
}

pub fn resolve_script_ui_path(script_path: &Path, reference: &str) -> PathBuf {
    script_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(reference)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub window: Window,
    pub controls: Vec<Control>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub theme: String,
    /// Window event name -> handler function name in the companion script.
    pub events: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    pub kind: String,
    pub id: String,
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Event name -> handler function name in the companion `.ark` script.
    pub events: BTreeMap<String, String>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            window: Window {
                title: "AutoRustKey UI".into(),
                width: 640,
                height: 420,
                theme: "dark".into(),
                events: BTreeMap::new(),
            },
            controls: Vec::new(),
        }
    }
}

impl Control {
    pub fn new(kind: &str, id: &str, x: i32, y: i32) -> Result<Self, String> {
        let kind = normalize_kind(kind)?;
        let (width, height) = default_size(&kind);
        Ok(Self {
            kind,
            id: id.to_string(),
            text: id.to_string(),
            x,
            y,
            width,
            height,
            events: BTreeMap::new(),
        })
    }

    pub fn set_event(&mut self, event: &str, handler: &str) -> Result<(), String> {
        let event = normalize_event(event)?;
        if !is_identifier(handler) {
            return Err(format!("invalid handler name `{handler}`"));
        }
        self.events.insert(event, handler.to_string());
        Ok(())
    }
}

impl Document {
    pub fn parse(source: &str) -> Result<Self, String> {
        let mut lines = source.lines().enumerate().peekable();
        let Some((_, header)) = lines.next() else {
            return Err("empty .arkui document".into());
        };
        if header.trim() != "arkui 1" {
            return Err("expected `arkui 1` as the first line".into());
        }

        let mut document = Document::default();
        let mut saw_window = false;
        let mut ids = std::collections::HashSet::new();

        while let Some((line_index, raw)) = lines.next() {
            let line_no = line_index + 2;
            let line = strip_comment(raw).trim();
            if line.is_empty() {
                continue;
            }
            if line == "}" {
                return Err(format!("line {line_no}: unexpected closing `}}`"));
            }
            if line == "window {" {
                if saw_window {
                    return Err(format!("line {line_no}: duplicate window block"));
                }
                saw_window = true;
                let mut window = Window {
                    title: document.window.title.clone(),
                    width: document.window.width,
                    height: document.window.height,
                    theme: document.window.theme.clone(),
                    events: document.window.events.clone(),
                };
                read_block(&mut lines, line_no, |key, value, field_line| {
                    match key {
                        "title" => window.title = parse_value(value, field_line)?,
                        "width" => window.width = parse_dimension(value, field_line, false)?,
                        "height" => window.height = parse_dimension(value, field_line, false)?,
                        "theme" => {
                            window.theme = parse_value(value, field_line)?.to_ascii_lowercase();
                            if ark_gui::theme_by_name(&window.theme).is_none() {
                                return Err(format!(
                                    "line {field_line}: unknown theme `{}`",
                                    window.theme
                                ));
                            }
                        }
                        event_key if event_key.starts_with("on.") => {
                            let event = normalize_window_event(&event_key[3..])
                                .map_err(|e| format!("line {field_line}: {e}"))?;
                            let handler = parse_value(value, field_line)?;
                            if !is_identifier(&handler) {
                                return Err(format!(
                                    "line {field_line}: invalid handler name `{handler}`"
                                ));
                            }
                            window.events.insert(event, handler);
                        }
                        _ => {
                            return Err(format!(
                                "line {field_line}: unknown window property `{key}`"
                            ))
                        }
                    }
                    Ok(())
                })?;
                document.window = window;
                continue;
            }
            if let Some(rest) = line.strip_prefix("control ") {
                let (kind, id) = parse_control_header(rest, line_no)?;
                if !ids.insert(id.clone()) {
                    return Err(format!("line {line_no}: duplicate control id `{id}`"));
                }
                let mut control =
                    Control::new(&kind, &id, 20, 20).map_err(|e| format!("line {line_no}: {e}"))?;
                read_block(&mut lines, line_no, |key, value, field_line| {
                    match key {
                        "text" => control.text = parse_value(value, field_line)?,
                        "x" => control.x = parse_dimension(value, field_line, true)?,
                        "y" => control.y = parse_dimension(value, field_line, true)?,
                        "width" => control.width = parse_dimension(value, field_line, false)?,
                        "height" => control.height = parse_dimension(value, field_line, false)?,
                        event_key if event_key.starts_with("on.") => {
                            let event = &event_key[3..];
                            let handler = parse_value(value, field_line)?;
                            control
                                .set_event(event, &handler)
                                .map_err(|e| format!("line {field_line}: {e}"))?;
                        }
                        _ => {
                            return Err(format!(
                                "line {field_line}: unknown control property `{key}`"
                            ))
                        }
                    }
                    Ok(())
                })?;
                document.controls.push(control);
                continue;
            }
            return Err(format!(
                "line {line_no}: expected `window {{`, `control … {{`, or `}}`"
            ));
        }

        if !saw_window {
            return Err("missing `window { ... }` block".into());
        }
        document.validate()?;
        Ok(document)
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_dimension(self.window.width, false, "window width")?;
        validate_dimension(self.window.height, false, "window height")?;
        if ark_gui::theme_by_name(&self.window.theme).is_none() {
            return Err(format!("unknown theme `{}`", self.window.theme));
        }
        for (event, handler) in &self.window.events {
            normalize_window_event(event)?;
            if !is_identifier(handler) {
                return Err(format!("invalid handler name `{handler}`"));
            }
        }
        let mut ids = std::collections::HashSet::new();
        for control in &self.controls {
            normalize_kind(&control.kind)?;
            if !is_identifier(&control.id) {
                return Err(format!("invalid control id `{}`", control.id));
            }
            if !ids.insert(control.id.to_ascii_lowercase()) {
                return Err(format!("duplicate control id `{}`", control.id));
            }
            validate_dimension(control.width, false, "control width")?;
            validate_dimension(control.height, false, "control height")?;
            validate_dimension(control.x, true, "control x")?;
            validate_dimension(control.y, true, "control y")?;
            for (event, handler) in &control.events {
                normalize_event(event)?;
                if !is_identifier(handler) {
                    return Err(format!("invalid handler name `{handler}`"));
                }
            }
        }
        Ok(())
    }

    pub fn to_text(&self) -> Result<String, String> {
        self.validate()?;
        let mut out = format!(
            "arkui {FORMAT_VERSION}\n\nwindow {{\n  title: {}\n  width: {}\n  height: {}\n  theme: {}\n",
            quote(&self.window.title),
            self.window.width,
            self.window.height,
            self.window.theme
        );
        for (event, handler) in &self.window.events {
            out.push_str(&format!("  on.{event}: {handler}\n"));
        }
        out.push_str("}\n");
        for control in &self.controls {
            out.push_str(&format!(
                "\ncontrol {} {} {{\n  x: {}\n  y: {}\n  width: {}\n  height: {}\n  text: {}\n",
                control.kind,
                control.id,
                control.x,
                control.y,
                control.width,
                control.height,
                quote(&control.text)
            ));
            for (event, handler) in &control.events {
                out.push_str(&format!("  on.{event}: {handler}\n"));
            }
            out.push_str("}\n");
        }
        Ok(out)
    }
}

fn read_block<'a, I, F>(lines: &mut I, header_line: usize, mut assign: F) -> Result<(), String>
where
    I: Iterator<Item = (usize, &'a str)>,
    F: FnMut(&str, &str, usize) -> Result<(), String>,
{
    for (index, raw) in lines {
        let line_no = index + 2;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line == "}" {
            return Ok(());
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(format!("line {line_no}: expected `property: value`"));
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if key.is_empty() || value.is_empty() {
            return Err(format!(
                "line {line_no}: property and value must not be empty"
            ));
        }
        assign(&key, value, line_no)?;
    }
    Err(format!(
        "line {header_line}: block is missing its closing `}}`"
    ))
}

fn parse_control_header(rest: &str, line: usize) -> Result<(String, String), String> {
    let rest = rest.trim();
    let Some(rest) = rest.strip_suffix('{') else {
        return Err(format!("line {line}: expected `control <type> <id> {{`"));
    };
    let mut words = rest.split_whitespace();
    let kind = words.next().unwrap_or_default();
    let id = words.next().unwrap_or_default();
    if words.next().is_some() || kind.is_empty() || id.is_empty() {
        return Err(format!("line {line}: expected `control <type> <id> {{`"));
    }
    if !is_identifier(id) {
        return Err(format!("line {line}: invalid control id `{id}`"));
    }
    Ok((normalize_kind(kind)?, id.to_string()))
}

fn parse_dimension(value: &str, line: usize, signed: bool) -> Result<i32, String> {
    let value = parse_value(value, line)?;
    let number = value
        .parse::<i32>()
        .map_err(|_| format!("line {line}: expected an integer, got `{value}`"))?;
    validate_dimension(number, signed, "dimension").map_err(|e| format!("line {line}: {e}"))?;
    Ok(number)
}

fn validate_dimension(value: i32, signed: bool, label: &str) -> Result<(), String> {
    let invalid = if signed {
        value < -MAX_DIMENSION || value > MAX_DIMENSION
    } else {
        value <= 0 || value > MAX_DIMENSION
    };
    if invalid {
        return Err(format!(
            "{label} must be {} and at most {MAX_DIMENSION}",
            if signed {
                "between -16384 and 16384"
            } else {
                "positive"
            }
        ));
    }
    Ok(())
}

fn normalize_kind(kind: &str) -> Result<String, String> {
    let lowercase = kind.to_ascii_lowercase();
    let kind = match lowercase.as_str() {
        "label" => "text",
        "radio" => "radiobutton",
        "list" => "listbox",
        "ddl" => "dropdownlist",
        "combo" => "combobox",
        other => other,
    };
    let valid = [
        "text",
        "button",
        "edit",
        "checkbox",
        "radiobutton",
        "listbox",
        "listview",
        "picture",
        "progress",
        "slider",
        "tab",
        "dropdownlist",
        "combobox",
        "groupbox",
        "statusbar",
        "datetime",
        "monthcal",
        "treeview",
    ];
    if valid.contains(&kind) {
        Ok(kind.to_string())
    } else {
        Err(format!("unsupported control type `{kind}`"))
    }
}

fn default_size(kind: &str) -> (i32, i32) {
    match kind {
        "text" => (220, 24),
        "button" => (90, 30),
        "edit" => (180, 28),
        "checkbox" | "radiobutton" => (180, 28),
        "listbox" | "dropdownlist" | "combobox" => (180, 100),
        "listview" => (300, 160),
        "picture" => (120, 90),
        "progress" | "slider" => (180, 28),
        "tab" => (300, 180),
        "groupbox" => (240, 140),
        "statusbar" => (300, 24),
        "datetime" => (180, 28),
        "monthcal" => (240, 180),
        "treeview" => (220, 180),
        _ => (120, 32),
    }
}

fn normalize_event(event: &str) -> Result<String, String> {
    let event = event.to_ascii_lowercase();
    let valid = [
        "click",
        "change",
        "submit",
        "focus",
        "gotfocus",
        "losefocus",
        "lostfocus",
        "doubleclick",
        "colclick",
        "itemselect",
        "contextmenu",
        "close",
        "size",
    ];
    if valid.contains(&event.as_str()) {
        Ok(event)
    } else {
        Err(format!("unsupported event `{event}`"))
    }
}

fn normalize_window_event(event: &str) -> Result<String, String> {
    let event = event.to_ascii_lowercase();
    if ["close", "size"].contains(&event.as_str()) {
        Ok(event)
    } else {
        Err(format!("unsupported window event `{event}`"))
    }
}

fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn parse_value(value: &str, line: usize) -> Result<String, String> {
    if !value.starts_with('"') {
        return Ok(value.to_string());
    }
    if value.len() < 2 || !value.ends_with('"') {
        return Err(format!("line {line}: unterminated quoted string"));
    }
    let inner = &value[1..value.len() - 1];
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => return Err(format!("line {line}: unsupported escape `\\{other}`")),
            None => return Err(format!("line {line}: trailing escape in string")),
        }
    }
    Ok(out)
}

fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let ch = bytes[index] as char;
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
            index += 1;
            continue;
        }
        if ch == '"' {
            quoted = true;
            index += 1;
            continue;
        }
        if ch == ';' || (ch == '/' && bytes.get(index + 1) == Some(&b'/')) {
            return &line[..index];
        }
        index += 1;
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"arkui 1
window {
  title: "Settings // panel"
  width: 480
  height: 320
  theme: blue
  on.close: OnClose
}
control button save {
  x: 20
  y: 40
  width: 100
  height: 32
  text: "Save \"now\""
  on.click: SaveSettings
}
control edit search {
  x: 20
  y: 88
  text: ""
}
"#;

    #[test]
    fn parses_and_round_trips_versioned_documents() {
        let document = Document::parse(SAMPLE).unwrap();
        assert_eq!(document.window.title, "Settings // panel");
        assert_eq!(document.window.events["close"], "OnClose");
        assert_eq!(document.controls.len(), 2);
        assert_eq!(document.controls[0].events["click"], "SaveSettings");
        let text = document.to_text().unwrap();
        assert_eq!(Document::parse(&text).unwrap(), document);
    }

    #[test]
    fn rejects_duplicate_ids_unknown_properties_and_bad_events() {
        let duplicate = SAMPLE.replace("control edit search", "control edit save");
        assert!(Document::parse(&duplicate)
            .unwrap_err()
            .contains("duplicate control id"));
        let property = SAMPLE.replace("  width: 100", "  mystery: 100");
        assert!(Document::parse(&property)
            .unwrap_err()
            .contains("unknown control property"));
        let event = SAMPLE.replace("on.click", "on.teleport");
        assert!(Document::parse(&event)
            .unwrap_err()
            .contains("unsupported event"));
    }

    #[test]
    fn comments_are_ignored_outside_quoted_values() {
        let text = SAMPLE.replace("width: 480", "width: 480 ; window width");
        assert_eq!(Document::parse(&text).unwrap().window.width, 480);
        let text = SAMPLE.replace("width: 480", "width: 480 // window width");
        assert_eq!(Document::parse(&text).unwrap().window.width, 480);
    }

    #[test]
    fn validates_control_kinds_and_bounds() {
        let kind = SAMPLE.replace("control button save", "control webview save");
        assert!(Document::parse(&kind)
            .unwrap_err()
            .contains("unsupported control type"));
        let bounds = SAMPLE.replace("width: 100", "width: 0");
        assert!(Document::parse(&bounds).unwrap_err().contains("positive"));
    }

    #[test]
    fn script_opt_in_requires_one_relative_arkui_path() {
        let source = "; #ArkUI \"ignored.arkui\"\n#ArkUI \"forms/main.arkui\"\n";
        assert_eq!(
            script_ui_reference(source).unwrap().as_deref(),
            Some("forms/main.arkui")
        );
        assert_eq!(
            resolve_script_ui_path(Path::new("scripts/app.ark"), "forms/main.arkui"),
            PathBuf::from("scripts/forms/main.arkui")
        );
        assert!(
            script_ui_reference("#ArkUI \"a.arkui\"\n#ArkUI \"b.arkui\"")
                .unwrap_err()
                .contains("duplicate")
        );
        assert!(script_ui_reference("#ArkUI \"../outside.arkui\"").is_ok());
        assert!(script_ui_reference("#ArkUI \"main.ahk\"")
            .unwrap_err()
            .contains(".arkui extension"));
        assert!(script_ui_reference("#ArkUI \"C:\\\\ui.arkui\"")
            .unwrap_err()
            .contains("relative to the script directory"));
    }
}
