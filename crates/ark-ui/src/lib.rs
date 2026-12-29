//! Declarative `.arkui` documents and a small, coordinate-free layout engine.
//!
//! Documents store a tree of grids, stacks and controls. Rectangles are
//! calculated only when laying out a tree; they are never serialized.

#[allow(dead_code)] // The v1 parser remains as the migration path for existing documents.
mod legacy;

pub use legacy::{resolve_script_ui_path, script_ui_reference};

use std::collections::{BTreeMap, HashSet};

pub const FORMAT_VERSION: u32 = 3;
pub const MAX_DIMENSION: i32 = 16_384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// Format version read from the header. Rewritten unchanged unless the
    /// document gains a feature that requires a newer version (panels need 3).
    pub version: u32,
    pub window: Window,
    pub designer: DesignerSettings,
    pub root: Container,
    pub panels: Vec<PanelSpec>,
}

/// How a declarative panel is placed inside the window's content area. The
/// GUI thread resolves the final rectangle at show time, so `Center` works
/// both at the initial size and after the user maximizes the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelPosition {
    Center,
    TopLeft,
}

/// A floating region declared in the `.arkui` file. It owns a layout tree
/// whose rectangles are relative to the panel; coordinates are never stored
/// in the document and never written by the `.ark` script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelSpec {
    pub id: String,
    pub width: i32,
    pub height: i32,
    pub position: PanelPosition,
    /// Displacement from the anchor: from the center for `Center`, from the
    /// content origin for `TopLeft`.
    pub offset_x: i32,
    pub offset_y: i32,
    pub radius: Option<i32>,
    pub dismiss: bool,
    pub visible: bool,
    pub follow_window: bool,
    /// Height of the top strip that drags the panel with the mouse (0 = fixed).
    pub drag_strip: i32,
    pub class: Option<String>,
    pub events: BTreeMap<String, String>,
    pub root: Container,
}

impl PanelSpec {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            width: 320,
            height: 200,
            position: PanelPosition::Center,
            offset_x: 0,
            offset_y: 0,
            radius: None,
            dismiss: false,
            visible: false,
            follow_window: true,
            drag_strip: 0,
            class: None,
            events: BTreeMap::new(),
            root: Container::grid("body", 1, 1),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub min_width: Option<i32>,
    pub min_height: Option<i32>,
    pub theme: String,
    /// `caption: false` removes the title bar and its min/max/close buttons.
    pub caption: bool,
    /// `maximized: true`: the window starts maximized.
    pub maximized: bool,
    /// `visible: false`: el script arranca sin mostrarla (una app de bandeja
    /// la abre con `ArkUI.Show()`).
    pub hidden: bool,
    pub events: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignerSettings {
    /// Design-surface snap/grid size. Runtime layout ignores this value.
    pub grid_step: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerLayout {
    Grid { rows: usize, columns: usize },
    Stack { orientation: Orientation },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alignment {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SizeSpec {
    Auto,
    Fill,
    Fixed(i32),
    Percent(u8),
    /// Size to the content, ignoring the parent's `Stretch` alignment. A stack
    /// with `hug` is as wide/tall as its children need.
    Hug,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GridPlacement {
    pub row: Option<usize>,
    pub column: Option<usize>,
    pub row_span: usize,
    pub column_span: usize,
}

/// Per-side spacing used by `padding` and `margin`.
///
/// The text form is intentionally compact: one value applies to all sides,
/// two values mean `vertical horizontal`, and four values mean
/// `top right bottom left` (CSS order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Insets {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

impl Insets {
    pub const ZERO: Self = Self {
        top: 0,
        right: 0,
        bottom: 0,
        left: 0,
    };

    pub fn uniform(value: i32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    pub fn vertical(&self) -> i32 {
        self.top + self.bottom
    }

    pub fn horizontal(&self) -> i32 {
        self.left + self.right
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        let tokens: Vec<&str> = value.split_whitespace().collect();
        let numbers = tokens
            .iter()
            .map(|token| {
                token
                    .parse::<i32>()
                    .map_err(|_| format!("expected an integer, got `{token}`"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for number in &numbers {
            if *number < 0 || *number > MAX_DIMENSION {
                return Err(format!(
                    "spacing must be between 0 and {MAX_DIMENSION}, got `{number}`"
                ));
            }
        }
        let insets = match numbers.as_slice() {
            [v] => Self::uniform(*v),
            [vertical, horizontal] => Self {
                top: *vertical,
                bottom: *vertical,
                left: *horizontal,
                right: *horizontal,
            },
            [top, right, bottom, left] => Self {
                top: *top,
                right: *right,
                bottom: *bottom,
                left: *left,
            },
            _ => {
                return Err(
                    "expected 1 (all), 2 (vertical horizontal) or 4 (top right bottom left) integers".into(),
                )
            }
        };
        Ok(insets)
    }

    pub fn validate(&self, label: &str) -> Result<(), String> {
        for value in [self.top, self.right, self.bottom, self.left] {
            validate_dimension(value, true, label)?;
        }
        Ok(())
    }
}

impl std::fmt::Display for Insets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.top == self.right && self.right == self.bottom && self.bottom == self.left {
            write!(f, "{}", self.top)
        } else if self.top == self.bottom && self.left == self.right {
            write!(f, "{} {}", self.top, self.left)
        } else {
            write!(f, "{} {} {} {}", self.top, self.right, self.bottom, self.left)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub class: Option<String>,
    pub layout: ContainerLayout,
    pub placement: GridPlacement,
    pub width: SizeSpec,
    pub height: SizeSpec,
    pub margin: Insets,
    pub gap: i32,
    pub padding: Insets,
    pub alignment: Alignment,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Container(Container),
    Control(Control),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidebarItem {
    pub text: String,
    pub icon: Option<String>,
    pub badge: Option<String>,
    pub link: Option<String>,
    /// Optional per-item `click` handler (`!Handler` in `items`).
    pub handler: Option<String>,
    /// Optional per-item `change` handler.
    pub on_change: Option<String>,
    /// Optional row height in px; `None` uses 36 (items), 26 (sections), 9 (dividers).
    pub height: Option<i32>,
    pub section: bool,
    pub divider: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    pub kind: String,
    pub id: String,
    pub class: Option<String>,
    pub text: String,
    /// `Button`: optional image path (`.png`/`.ico`) drawn beside the label.
    pub icon: Option<String>,
    /// `Button`: draw the icon after the label instead of before it.
    pub icon_right: bool,
    /// `Button`: center the icon instead of leaving it at the left edge.
    pub icon_center: bool,
    /// `Button`: fixed icon side in pixels (`None` = fit the button height).
    pub icon_size: Option<i32>,
    /// Horizontal text alignment; independent from the control's layout
    /// `align` (which positions the control inside its parent).
    pub text_align: Option<Alignment>,
    /// Inline corner radius; `None` uses the skin/theme radius.
    pub radius: Option<i32>,
    /// Adornos de texto (`placeholder`, `prefix`, `suffix`, `hint`) como
    /// pares `(clave, valor)`; el runtime los pasa al estilo del control.
    pub adorn: Vec<(String, String)>,
    /// `Sidebar` items, encoded as `items:` in the `.arkui`.
    pub sidebar_items: Vec<SidebarItem>,
    pub expanded_width: Option<i32>,
    pub expand_on_hover: bool,
    /// Sidebar: start expanded and stay expanded.
    pub sidebar_always_expanded: bool,
    /// Sidebar: position as a floating overlay against a window edge.
    pub sidebar_float: bool,
    pub sidebar_right: bool,
    pub sidebar_offset_x: i32,
    pub sidebar_offset_y: i32,
    /// Expand/collapse duration in ms; 0 = instant.
    pub sidebar_animation_ms: i32,
    /// Optional header/footer text. They stay pinned unless `*-fixed` is false.
    pub sidebar_header: String,
    pub sidebar_footer: String,
    pub sidebar_header_fixed: bool,
    pub sidebar_footer_fixed: bool,
    /// Optional header/footer containers. When present they take precedence
    /// over the plain `header:`/`footer:` text compatibility fields.
    pub sidebar_header_node: Option<Box<Container>>,
    pub sidebar_footer_node: Option<Box<Container>>,
    pub placement: GridPlacement,
    pub width: SizeSpec,
    pub height: SizeSpec,
    pub margin: Insets,
    pub alignment: Option<Alignment>,
    /// `Text`: reflow long text inside the control width. `Edit`: disable the
    /// default word wrapping when false (`-Wrap` in AHK v2).
    pub wrap: Option<bool>,
    /// `Edit` only: number of rows. `0` (or absent) is a single-line edit.
    pub rows: Option<i32>,
    /// `Edit`: `select-on-entry` / `tab-on-enter` (S80-03).
    pub select_on_entry: Option<bool>,
    pub tab_on_enter: Option<bool>,
    /// `tab-stop: false`: Tab/Enter (`enter-next`) saltean el control.
    pub tab_stop: Option<bool>,
    pub events: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedItem {
    pub id: String,
    pub kind: Option<String>,
    pub class: Option<String>,
    pub text: String,
    /// Set only for controls placed inside a sidebar header/footer.
    pub sidebar_parent: Option<String>,
    pub sidebar_part: Option<String>,
    pub icon: Option<String>,
    pub icon_right: bool,
    pub icon_center: bool,
    pub icon_size: Option<i32>,
    pub text_align: Option<Alignment>,
    pub radius: Option<i32>,
    pub adorn: Vec<(String, String)>,
    pub sidebar_items: Vec<SidebarItem>,
    pub expanded_width: Option<i32>,
    pub expand_on_hover: bool,
    pub sidebar_always_expanded: bool,
    pub sidebar_float: bool,
    pub sidebar_right: bool,
    pub sidebar_offset_x: i32,
    pub sidebar_offset_y: i32,
    pub sidebar_animation_ms: i32,
    pub sidebar_header: String,
    pub sidebar_footer: String,
    pub sidebar_header_fixed: bool,
    pub sidebar_footer_fixed: bool,
    pub sidebar_header_node: Option<Box<Container>>,
    pub sidebar_footer_node: Option<Box<Container>>,
    pub events: BTreeMap<String, String>,
    pub rect: Rect,
    pub is_container: bool,
    /// Passed through to the GUI control: `wrap` for Text/Edit, `rows` for Edit.
    pub wrap: Option<bool>,
    pub rows: Option<i32>,
    pub select_on_entry: Option<bool>,
    pub tab_on_enter: Option<bool>,
    pub tab_stop: Option<bool>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            window: Window {
                title: "AutoRustKey UI".into(),
                width: 640,
                height: 420,
                min_width: None,
                min_height: None,
                theme: "dark".into(),
                caption: true,
                maximized: false,
                hidden: false,
                events: BTreeMap::new(),
            },
            designer: DesignerSettings { grid_step: 10 },
            root: {
                let mut root = Container::grid("root", 1, 1);
                let content = Container::stack("content", Orientation::Vertical);
                root.children.push(Node::Container(content));
                root
            },
            panels: Vec::new(),
        }
    }
}

impl Container {
    pub fn grid(id: &str, rows: usize, columns: usize) -> Self {
        Self {
            id: id.to_string(),
            class: None,
            layout: ContainerLayout::Grid {
                rows: rows.max(1),
                columns: columns.max(1),
            },
            placement: GridPlacement::default(),
            width: SizeSpec::Fill,
            height: SizeSpec::Fill,
            margin: Insets::ZERO,
            gap: 8,
            padding: Insets::uniform(8),
            alignment: Alignment::Stretch,
            children: Vec::new(),
        }
    }

    pub fn stack(id: &str, orientation: Orientation) -> Self {
        Self {
            id: id.to_string(),
            class: None,
            layout: ContainerLayout::Stack { orientation },
            placement: GridPlacement::default(),
            width: SizeSpec::Fill,
            height: SizeSpec::Fill,
            margin: Insets::ZERO,
            gap: 8,
            padding: Insets::uniform(8),
            alignment: Alignment::Stretch,
            children: Vec::new(),
        }
    }
}

impl Control {
    pub fn new(kind: &str, id: &str) -> Result<Self, String> {
        Ok(Self {
            kind: normalize_kind(kind)?,
            id: id.to_string(),
            class: None,
            text: id.to_string(),
            icon: None,
            icon_right: false,
            icon_center: false,
            icon_size: None,
            text_align: None,
            radius: None,
            adorn: Vec::new(),
            sidebar_items: Vec::new(),
            expanded_width: None,
            expand_on_hover: false,
            sidebar_always_expanded: false,
            sidebar_float: false,
            sidebar_right: false,
            sidebar_offset_x: 0,
            sidebar_offset_y: 0,
            sidebar_animation_ms: 0,
            sidebar_header: String::new(),
            sidebar_footer: String::new(),
            sidebar_header_fixed: true,
            sidebar_footer_fixed: true,
            sidebar_header_node: None,
            sidebar_footer_node: None,
            placement: GridPlacement::default(),
            width: SizeSpec::Auto,
            height: SizeSpec::Auto,
            margin: Insets::ZERO,
            alignment: None,
            wrap: None,
            rows: None,
            select_on_entry: None,
            tab_on_enter: None,
            tab_stop: None,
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
    /// Strict parse: an unknown property is an error. The Designer and
    /// `ark2exe` use it so a save never drops what it did not understand.
    pub fn parse(source: &str) -> Result<Self, String> {
        let (document, warnings) = Self::parse_lenient(source)?;
        match warnings.into_iter().next() {
            Some(first) => Err(first),
            None => Ok(document),
        }
    }

    /// Like `parse`, but an unknown property is skipped and reported as a
    /// warning (`line N: unknown ... property`) instead of failing the file.
    pub fn parse_lenient(source: &str) -> Result<(Self, Vec<String>), String> {
        let mut parser = LineParser::new(source);
        let Some((_, header)) = parser.next() else {
            return Err("empty .arkui document".into());
        };
        let version = match header.as_str() {
            "arkui 1" => 1,
            "arkui 2" => 2,
            "arkui 3" => 3,
            _ => return Err("expected `arkui 2` or `arkui 3` as the first line".into()),
        };
        if version == 1 {
            return Self::migrate_v1(source).map(|d| (d, Vec::new()));
        }

        let mut document = Document::default();
        document.version = version;
        let mut saw_designer = false;
        let mut saw_window = false;
        let mut saw_root = false;
        while let Some((line_no, line)) = parser.next() {
            if line == "designer {" {
                if saw_designer {
                    return Err(format!("line {line_no}: duplicate designer block"));
                }
                saw_designer = true;
                while let Some((property_line, property)) = parser.next() {
                    if property == "}" {
                        break;
                    }
                    let (key, value) = parse_assignment(&property, property_line)?;
                    match key.as_str() {
                        "grid-step" => {
                            document.designer.grid_step = parse_positive(&value, property_line)?
                        }
                        _ => parser.warn(format!(
                            "line {property_line}: unknown designer property `{key}`"
                        )),
                    }
                }
            } else if line == "window {" {
                if saw_window {
                    return Err(format!("line {line_no}: duplicate window block"));
                }
                saw_window = true;
                parse_window(&mut parser, &mut document.window, line_no)?;
            } else if line.starts_with("grid ") || line.starts_with("stack ") {
                if saw_root {
                    return Err(format!("line {line_no}: duplicate root layout"));
                }
                let root = parse_container(&mut parser, &line, line_no)?;
                if !matches!(root.layout, ContainerLayout::Grid { .. }) {
                    return Err(format!("line {line_no}: the root layout must be a grid"));
                }
                document.root = root;
                saw_root = true;
            } else if line.starts_with("panel ") {
                if version < 3 {
                    return Err(format!(
                        "line {line_no}: `panel` blocks require the `arkui 3` header"
                    ));
                }
                let panel = parse_panel(&mut parser, &line, line_no)?;
                if document.panels.iter().any(|p| p.id == panel.id) {
                    return Err(format!("line {line_no}: duplicate panel `{}`", panel.id));
                }
                document.panels.push(panel);
            } else {
                return Err(format!(
                    "line {line_no}: expected `designer {{`, `window {{`, a root grid or a panel"
                ));
            }
        }
        if !saw_window {
            return Err("missing `window { ... }` block".into());
        }
        if !saw_root {
            return Err("missing root `grid ... { ... }` block".into());
        }
        document.validate()?;
        Ok((document, parser.warnings))
    }

    fn migrate_v1(source: &str) -> Result<Self, String> {
        let old = legacy::Document::parse(source)?;
        let mut document = Document::default();
        document.version = 2;
        document.window = Window {
            title: old.window.title,
            width: old.window.width,
            height: old.window.height,
            min_width: None,
            min_height: None,
            theme: old.window.theme,
            caption: true,
            maximized: false,
            hidden: false,
            events: old.window.events,
        };
        document.root = Container::grid("root", 1, 1);
        let mut stack = Container::stack("content", Orientation::Vertical);
        for old_control in old.controls {
            let mut control = Control::new(&old_control.kind, &old_control.id)?;
            control.text = old_control.text;
            control.width = SizeSpec::Fixed(old_control.width);
            control.height = SizeSpec::Fixed(old_control.height);
            control.events = old_control.events;
            stack.children.push(Node::Control(control));
        }
        document.root.children.push(Node::Container(stack));
        document.validate()?;
        Ok(document)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(1..=FORMAT_VERSION).contains(&self.version) {
            return Err(format!("unsupported .arkui version {}", self.version));
        }
        if !self.panels.is_empty() && self.version < 3 {
            return Err("`panel` blocks require .arkui version 3".into());
        }
        validate_dimension(self.window.width, false, "window width")?;
        validate_dimension(self.window.height, false, "window height")?;
        if let Some(min_width) = self.window.min_width {
            validate_dimension(min_width, true, "window minimum width")?;
            if min_width > self.window.width {
                return Err("window minimum width cannot exceed window width".into());
            }
        }
        if let Some(min_height) = self.window.min_height {
            validate_dimension(min_height, true, "window minimum height")?;
            if min_height > self.window.height {
                return Err("window minimum height cannot exceed window height".into());
            }
        }
        validate_dimension(self.designer.grid_step, false, "designer grid step")?;
        if self.designer.grid_step > 256 {
            return Err("designer grid step must be at most 256".into());
        }
        if ark_gui::theme_by_name(&self.window.theme).is_none() {
            return Err(format!("unknown theme `{}`", self.window.theme));
        }
        for (event, handler) in &self.window.events {
            normalize_window_event(event)?;
            if !is_identifier(handler) {
                return Err(format!("invalid handler name `{handler}`"));
            }
        }
        let mut ids = HashSet::new();
        validate_container(&self.root, true, &mut ids)?;
        for panel in &self.panels {
            validate_panel(panel, &mut ids)?;
        }
        Ok(())
    }

    pub fn to_text(&self) -> Result<String, String> {
        self.validate()?;
        let mut out = format!(
            "arkui {}\n\ndesigner {{\n  grid-step: {}\n}}\n\nwindow {{\n  title: {}\n  width: {}\n  height: {}\n  theme: {}\n",
            self.version,            self.designer.grid_step,
            quote(&self.window.title),
            self.window.width,
            self.window.height,
            self.window.theme
        );
        if let Some(min_width) = self.window.min_width {
            out.push_str(&format!("  min-width: {min_width}\n"));
        }
        if let Some(min_height) = self.window.min_height {
            out.push_str(&format!("  min-height: {min_height}\n"));
        }
        if !self.window.caption {
            out.push_str("  caption: false\n");
        }
        if self.window.maximized {
            out.push_str("  maximized: true\n");
        }
        if self.window.hidden {
            out.push_str("  visible: false\n");
        }
        for (event, handler) in &self.window.events {
            out.push_str(&format!("  on.{event}: {handler}\n"));
        }
        out.push_str("}\n\n");
        write_container(&mut out, &self.root, 0, true);
        for panel in &self.panels {
            out.push('\n');
            write_panel(&mut out, panel);
        }
        Ok(out)
    }

    /// Computes ephemeral display rectangles from the layout tree. The
    /// resulting `x/y` values are for rendering only and are never serialized.
    pub fn arrange(&self, width: i32, height: i32) -> Result<Vec<PlacedItem>, String> {
        self.validate()?;
        let mut placed = Vec::new();
        arrange_node(
            &Node::Container(self.root.clone()),
            Rect {
                x: 0,
                y: 0,
                width: width.max(1),
                height: height.max(1),
            },
            &mut placed,
        )?;
        Ok(placed)
    }

    /// The stack holding the splitter `id` and its index there, when it sits
    /// between two siblings. Panels are not searched.
    fn split_stack(&mut self, id: &str) -> Option<(&mut Container, usize)> {
        fn find<'a>(stack: &'a mut Container, id: &str) -> Option<(&'a mut Container, usize)> {
            if let Some(index) = split_index(stack) {
                if node_id(&stack.children[index]).eq_ignore_ascii_case(id) {
                    return Some((stack, index));
                }
            }
            stack.children.iter_mut().find_map(|child| match child {
                Node::Container(child) => find(child, id),
                Node::Control(_) => None,
            })
        }
        find(&mut self.root, id)
    }

    /// Where the splitter `id` is now, in thousandths of the space its two
    /// neighbours share, in a window of that size.
    pub fn split_value(&mut self, id: &str, width: i32, height: i32) -> Option<i32> {
        self.split_value_at(id, width, height, None)
    }

    /// Moves the splitter `id` to `value` (thousandths). The layout
    /// enforces `min-before`/`min-after`.
    pub fn set_split(&mut self, id: &str, value: i32) {
        if let Some((stack, index)) = self.split_stack(id) {
            if let Node::Control(control) = &mut stack.children[index] {
                control.adorn.retain(|(key, _)| key != "value");
                control.adorn.push(("value".into(), value.clamp(0, 1000).to_string()));
            }
        }
    }

    /// Moves the splitter `id` so that its box starts at `(x, y)`.
    pub fn drag_split(&mut self, id: &str, x: i32, y: i32, width: i32, height: i32) {
        if let Some(value) = self.split_value_at(id, width, height, Some((x, y))) {
            self.set_split(id, value);
            // Keep where it stopped, not where the pointer went past the limit.
            if let Some(value) = self.split_value(id, width, height) {
                self.set_split(id, value);
            }
        }
    }

    fn split_value_at(
        &mut self,
        id: &str,
        width: i32,
        height: i32,
        to: Option<(i32, i32)>,
    ) -> Option<i32> {
        let (stack, index) = self.split_stack(id)?;
        let horizontal = stack.layout == ContainerLayout::Stack { orientation: Orientation::Horizontal };
        let ids = [index - 1, index, index + 1].map(|i| node_id(&stack.children[i]).to_string());
        let placed = self.arrange(width, height).ok()?;
        let [before, bar, after] = ids.map(|id| {
            let rect = placed.iter().find(|item| item.id == id).map(|item| item.rect);
            rect.map(|r| if horizontal { (r.x, r.width) } else { (r.y, r.height) })
        });
        let (before, bar, after) = (before?, bar?, after?);
        let moved = to.map_or(0, |(x, y)| (if horizontal { x } else { y }) - bar.0);
        Some(((before.1 + moved) * 1000 + (before.1 + after.1) / 2) / (before.1 + after.1).max(1))
    }

    /// Computes the child rectangles of a declarative panel. Coordinates are
    /// relative to the panel's own content area, so the GUI can move or center
    /// the panel without touching any child.
    pub fn arrange_panel(&self, id: &str) -> Result<Vec<PlacedItem>, String> {
        self.validate()?;
        let panel = self
            .panels
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| format!("unknown panel `{id}`"))?;
        let mut placed = Vec::new();
        arrange_node(
            &Node::Container(panel.root.clone()),
            Rect {
                x: 0,
                y: 0,
                width: panel.width.max(1),
                height: panel.height.max(1),
            },
            &mut placed,
        )?;
        Ok(placed)
    }
}

struct LineParser {
    lines: Vec<(usize, String)>,
    index: usize,
    warnings: Vec<String>,
}

impl LineParser {
    fn new(source: &str) -> Self {
        let mut in_block = false;
        Self {
            lines: source
                .lines()
                .enumerate()
                .filter_map(|(index, raw)| {
                    let line = strip_block_comments(raw, &mut in_block);
                    let line = strip_comment(&line).trim().to_string();
                    (!line.is_empty()).then(|| (index + 1, line))
                })
                .collect(),
            index: 0,
            warnings: Vec::new(),
        }
    }

    fn warn(&mut self, message: String) {
        self.warnings.push(message);
    }

    fn next(&mut self) -> Option<(usize, String)> {
        let item = self.lines.get(self.index).cloned();
        self.index += usize::from(item.is_some());
        item
    }
}

fn parse_window(
    parser: &mut LineParser,
    window: &mut Window,
    header_line: usize,
) -> Result<(), String> {
    loop {
        let Some((line_no, line)) = parser.next() else {
            return Err(format!("line {header_line}: window block is not closed"));
        };
        if line == "}" {
            return Ok(());
        }
        let (key, value) = parse_assignment(&line, line_no)?;
        match key.as_str() {
            "title" => window.title = parse_value(&value, line_no)?,
            "width" => window.width = parse_dimension(&value, line_no, false)?,
            "height" => window.height = parse_dimension(&value, line_no, false)?,
            "min-width" => window.min_width = Some(parse_dimension(&value, line_no, true)?),
            "min-height" => window.min_height = Some(parse_dimension(&value, line_no, true)?),
            "caption" => window.caption = parse_bool(&value, line_no)?,
            "maximized" => window.maximized = parse_bool(&value, line_no)?,
            "visible" => window.hidden = !parse_bool(&value, line_no)?,
            "theme" => {
                window.theme = parse_value(&value, line_no)?.to_ascii_lowercase();
                if ark_gui::theme_by_name(&window.theme).is_none() {
                    return Err(format!("line {line_no}: unknown theme `{}`", window.theme));
                }
            }
            key if key.starts_with("on.") => {
                let event = normalize_window_event(&key[3..])
                    .map_err(|e| format!("line {line_no}: {e}"))?;
                let handler = parse_value(&value, line_no)?;
                if !is_identifier(&handler) {
                    return Err(format!("line {line_no}: invalid handler name `{handler}`"));
                }
                window.events.insert(event, handler);
            }
            _ => parser.warn(format!("line {line_no}: unknown window property `{key}`")),
        }
    }
}

fn parse_container(
    parser: &mut LineParser,
    header: &str,
    header_line: usize,
) -> Result<Container, String> {
    let (id, layout) = parse_container_header(header, header_line)?;
    let mut container = match layout {
        ContainerLayout::Grid { rows, columns } => Container::grid(&id, rows, columns),
        ContainerLayout::Stack { orientation } => Container::stack(&id, orientation),
    };
    loop {
        let Some((line_no, line)) = parser.next() else {
            return Err(format!(
                "line {header_line}: container `{id}` is not closed"
            ));
        };
        if line == "}" {
            break;
        }
        if line.starts_with("grid ") || line.starts_with("stack ") {
            container
                .children
                .push(Node::Container(parse_container(parser, &line, line_no)?));
            continue;
        }
        if line.starts_with("control ") {
            container
                .children
                .push(Node::Control(parse_control(parser, &line, line_no)?));
            continue;
        }
        let (key, value) = parse_assignment(&line, line_no)?;
        match key.as_str() {
            "class" => container.class = parse_optional_class(&value, line_no)?,
            "rows" => {
                let rows = parse_positive(&value, line_no)? as usize;
                match &mut container.layout {
                    ContainerLayout::Grid { rows: current, .. } => *current = rows,
                    _ => return Err(format!("line {line_no}: `rows` applies only to a grid")),
                }
            }
            "columns" => {
                let columns = parse_positive(&value, line_no)? as usize;
                match &mut container.layout {
                    ContainerLayout::Grid {
                        columns: current, ..
                    } => *current = columns,
                    _ => return Err(format!("line {line_no}: `columns` applies only to a grid")),
                }
            }
            "row" => container.placement.row = Some(parse_index(&value, line_no)?),
            "column" => container.placement.column = Some(parse_index(&value, line_no)?),
            "row-span" => container.placement.row_span = parse_positive(&value, line_no)? as usize,
            "column-span" => {
                container.placement.column_span = parse_positive(&value, line_no)? as usize
            }
            "width" => container.width = parse_size(&value, line_no)?,
            "height" => container.height = parse_size(&value, line_no)?,
            "gap" | "spacing" => container.gap = parse_dimension(&value, line_no, true)?,
            "margin" => {
                container.margin = Insets::parse(&value).map_err(|e| format!("line {line_no}: {e}"))?
            }
            "padding" => {
                container.padding =
                    Insets::parse(&value).map_err(|e| format!("line {line_no}: {e}"))?
            }
            "align" => container.alignment = parse_alignment(&value, line_no)?,
            _ => parser.warn(format!("line {line_no}: unknown container property `{key}`")),
        }
    }
    Ok(container)
}

fn parse_panel(
    parser: &mut LineParser,
    header: &str,
    header_line: usize,
) -> Result<PanelSpec, String> {
    let id = header
        .strip_prefix("panel ")
        .and_then(|value| value.strip_suffix('{'))
        .ok_or_else(|| format!("line {header_line}: expected `panel <id> {{`"))?
        .trim();
    if !is_identifier(id) {
        return Err(format!("line {header_line}: invalid panel id `{id}`"));
    }
    let mut panel = PanelSpec::new(id);
    let mut saw_root = false;
    loop {
        let Some((line_no, line)) = parser.next() else {
            return Err(format!("line {header_line}: panel `{id}` is not closed"));
        };
        if line == "}" {
            break;
        }
        if line.starts_with("grid ") || line.starts_with("stack ") {
            if saw_root {
                return Err(format!("line {line_no}: panel `{id}` has two layout roots"));
            }
            panel.root = parse_container(parser, &line, line_no)?;
            saw_root = true;
            continue;
        }
        let (key, value) = parse_assignment(&line, line_no)?;
        match key.as_str() {
            "width" => panel.width = parse_dimension(&value, line_no, false)?,
            "height" => panel.height = parse_dimension(&value, line_no, false)?,
            "position" => {
                panel.position = match parse_value(&value, line_no)?.to_ascii_lowercase().as_str()
                {
                    "center" => PanelPosition::Center,
                    "top-left" => PanelPosition::TopLeft,
                    other => {
                        return Err(format!(
                            "line {line_no}: unknown panel position `{other}`"
                        ))
                    }
                }
            }
            "offset-x" => panel.offset_x = parse_offset(&value, line_no)?,
            "offset-y" => panel.offset_y = parse_offset(&value, line_no)?,
            "radius" => {
                panel.radius = Some(parse_dimension(&value, line_no, true)?);
                if panel.radius.unwrap() > 64 {
                    return Err(format!("line {line_no}: panel radius must be at most 64"));
                }
            }
            "dismiss" => panel.dismiss = parse_bool(&value, line_no)?,
            "visible" => panel.visible = parse_bool(&value, line_no)?,
            "follow-window" => panel.follow_window = parse_bool(&value, line_no)?,
            "drag-strip" => panel.drag_strip = parse_dimension(&value, line_no, true)?,
            "class" => panel.class = parse_optional_class(&value, line_no)?,
            key if key.starts_with("on.") => {
                let event = normalize_panel_event(&key[3..]).map_err(|e| format!("line {line_no}: {e}"))?;
                let handler = parse_value(&value, line_no)?;
                if !is_identifier(&handler) {
                    return Err(format!("line {line_no}: invalid handler name `{handler}`"));
                }
                panel.events.insert(event, handler);
            }
            _ => parser.warn(format!("line {line_no}: unknown panel property `{key}`")),
        }
    }
    if !saw_root {
        return Err(format!(
            "line {header_line}: panel `{id}` needs a root grid or stack"
        ));
    }
    Ok(panel)
}

/// `icon-size: fill`. `ark-gui` cuts any icon this big down to its button.
const ICON_FILL: i32 = 9999;

fn parse_control(
    parser: &mut LineParser,
    header: &str,
    header_line: usize,
) -> Result<Control, String> {
    let rest = header
        .strip_prefix("control ")
        .and_then(|value| value.strip_suffix('{'))
        .ok_or_else(|| format!("line {header_line}: expected `control <type> <id> {{`"))?
        .trim();
    let mut parts = rest.split_whitespace();
    let kind = parts.next().unwrap_or_default();
    let id = parts.next().unwrap_or_default();
    if kind.is_empty() || id.is_empty() || parts.next().is_some() || !is_identifier(id) {
        return Err(format!(
            "line {header_line}: expected `control <type> <id> {{`"
        ));
    }
    let mut control = Control::new(kind, id).map_err(|e| format!("line {header_line}: {e}"))?;
    loop {
        let Some((line_no, line)) = parser.next() else {
            return Err(format!("line {header_line}: control `{id}` is not closed"));
        };
        if line == "}" {
            break;
        }
        let region = line
            .strip_suffix('{')
            .map(str::trim)
            .filter(|header| *header == "header" || *header == "footer");
        if let Some(region) = region {
            let container = parse_container(
                parser,
                &format!("stack vertical __sidebar_{region} {{"),
                line_no,
            )?;
            if region == "header" {
                control.sidebar_header.clear();
                control.sidebar_header_node = Some(Box::new(container));
            } else {
                control.sidebar_footer.clear();
                control.sidebar_footer_node = Some(Box::new(container));
            }
            continue;
        }
        let item_header = line
            .strip_suffix('{')
            .map(str::trim)
            .filter(|header| {
                header.starts_with("sidebar.") || header.starts_with("item.")
            });
        if let Some(header) = item_header {
            control
                .sidebar_items
                .push(parse_sidebar_item_block(parser, header, line_no)?);
            continue;
        }
        let (key, value) = parse_assignment(&line, line_no)?;
        match key.as_str() {
            "text" => control.text = parse_value(&value, line_no)?,
            "class" => control.class = parse_optional_class(&value, line_no)?,
            "icon" => {
                let path = parse_value(&value, line_no)?;
                if path.trim().is_empty() {
                    return Err(format!("line {line_no}: `icon` cannot be empty"));
                }
                control.icon = Some(path);
            }
            "icon-align" => {
                match value.trim().to_ascii_lowercase().as_str() {
                    "right" | "derecha" => {
                        control.icon_right = true;
                        control.icon_center = false;
                    }
                    "left" | "izquierda" => {
                        control.icon_right = false;
                        control.icon_center = false;
                    }
                    "center" | "centro" => {
                        control.icon_right = false;
                        control.icon_center = true;
                    }
                    other => {
                        return Err(format!(
                            "line {line_no}: icon-align must be left, center or right (got `{other}`)"
                        ))
                    }
                }
            }
            "icon-size" => {
                // `fill`: as big as the control allows.
                control.icon_size = Some(match value.trim() {
                    "fill" => ICON_FILL,
                    _ => parse_positive(&value, line_no)? as i32,
                });
            }
            "items" if control.kind == "sidebar" => {
                control.sidebar_items = parse_sidebar_items(&parse_value(&value, line_no)?);
            }
            "expanded-width" => {
                control.expanded_width = Some(parse_dimension(&value, line_no, true)?);
            }
            "expand-on-hover" => {
                control.expand_on_hover = parse_bool(&value, line_no)?;
            }
            "expanded" | "always-expanded" => {
                control.sidebar_always_expanded = parse_bool(&value, line_no)?;
            }
            "float" => control.sidebar_float = parse_bool(&value, line_no)?,
            "anchor" => {
                control.sidebar_right = match value.trim().to_ascii_lowercase().as_str() {
                    "right" | "derecha" => true,
                    "left" | "izquierda" => false,
                    other => {
                        return Err(format!(
                            "line {line_no}: anchor must be left or right (got `{other}`)"
                        ))
                    }
                };
            }
            "offset-x" => control.sidebar_offset_x = parse_dimension(&value, line_no, true)?,
            "offset-y" => control.sidebar_offset_y = parse_dimension(&value, line_no, true)?,
            "animation-ms" => {
                control.sidebar_animation_ms = parse_dimension(&value, line_no, true)?;
            }
            "header" => control.sidebar_header = parse_value(&value, line_no)?,
            "footer" => control.sidebar_footer = parse_value(&value, line_no)?,
            "header-fixed" => {
                control.sidebar_header_fixed = parse_bool(&value, line_no)?;
            }
            "footer-fixed" => {
                control.sidebar_footer_fixed = parse_bool(&value, line_no)?;
            }
            "radius" => control.radius = Some(parse_dimension(&value, line_no, true)?),
            // `ProgressRing`/`Progress`/`Slider`: valor y rango; `thickness`
            // es el grosor del anillo. Viajan con los adornos al runtime.
            "countdown" => {
                let on = parse_bool(&value, line_no)?;
                control.adorn.retain(|(k, _)| k != "countdown");
                control.adorn.push(("countdown".into(), on.to_string()));
            }
            "value" | "min" | "max" | "min-before" | "min-after" | "thickness" | "subtitle-size" => {
                let text = parse_value(&value, line_no)?;
                text.trim().parse::<i32>().map_err(|_| {
                    format!("line {line_no}: `{key}` must be an integer, got `{text}`")
                })?;
                control.adorn.retain(|(k, _)| k != key.as_str());
                control.adorn.push((key.to_string(), text.trim().to_string()));
            }
            "placeholder" | "prefix" | "suffix" | "hint" | "clearable" | "subtitle" | "tooltip" => {
                let text = parse_value(&value, line_no)?;
                control.adorn.retain(|(k, _)| k != key.as_str());
                control.adorn.push((key.to_string(), text));
            }
            "text-align" => {
                control.text_align = match value.trim().to_ascii_lowercase().as_str() {
                    "left" | "start" | "izquierda" => Some(Alignment::Start),
                    "center" | "centre" | "centro" => Some(Alignment::Center),
                    "right" | "end" | "derecha" => Some(Alignment::End),
                    "inherit" => None,
                    other => {
                        return Err(format!(
                            "line {line_no}: text-align must be left, center or right (got `{other}`)"
                        ))
                    }
                };
            }
            "row" => control.placement.row = Some(parse_index(&value, line_no)?),
            "column" => control.placement.column = Some(parse_index(&value, line_no)?),
            "row-span" => control.placement.row_span = parse_positive(&value, line_no)? as usize,
            "column-span" => {
                control.placement.column_span = parse_positive(&value, line_no)? as usize
            }
            "width" => control.width = parse_size(&value, line_no)?,
            "height" => control.height = parse_size(&value, line_no)?,
            "margin" => {
                control.margin = Insets::parse(&value).map_err(|e| format!("line {line_no}: {e}"))?
            }
            "align" => control.alignment = Some(parse_alignment(&value, line_no)?),
            "wrap" => control.wrap = Some(parse_bool(&value, line_no)?),
            "select-on-entry" | "selected-on-entry" => {
                control.select_on_entry = Some(parse_bool(&value, line_no)?)
            }
            "tab-on-enter" | "enter-next" => {
                control.tab_on_enter = Some(parse_bool(&value, line_no)?)
            }
            "tab-stop" | "tabstop" => control.tab_stop = Some(parse_bool(&value, line_no)?),
            "rows" => {
                let n = parse_positive(&value, line_no)? as i32;
                control.rows = Some(n);
            }
            key if key.starts_with("on.") => {
                let handler = parse_value(&value, line_no)?;
                control
                    .set_event(&key[3..], &handler)
                    .map_err(|e| format!("line {line_no}: {e}"))?;
            }
            _ => parser.warn(format!("line {line_no}: unknown control property `{key}`")),
        }
    }
    Ok(control)
}

fn parse_container_header(header: &str, line: usize) -> Result<(String, ContainerLayout), String> {
    let rest = header
        .strip_suffix('{')
        .ok_or_else(|| format!("line {line}: container header must end with `{{`"))?
        .trim();
    let words: Vec<_> = rest.split_whitespace().collect();
    let (id, layout) = match words.as_slice() {
        ["grid", id] => (
            *id,
            ContainerLayout::Grid {
                rows: 1,
                columns: 1,
            },
        ),
        ["stack", "vertical", id] => (
            *id,
            ContainerLayout::Stack {
                orientation: Orientation::Vertical,
            },
        ),
        ["stack", "horizontal", id] => (
            *id,
            ContainerLayout::Stack {
                orientation: Orientation::Horizontal,
            },
        ),
        _ => return Err(format!("line {line}: invalid container header `{header}`")),
    };
    if !is_identifier(id) {
        return Err(format!("line {line}: invalid container id `{id}`"));
    }
    Ok((id.to_string(), layout))
}

fn parse_assignment(line: &str, line_no: usize) -> Result<(String, String), String> {
    let Some((key, value)) = line.split_once(':') else {
        return Err(format!("line {line_no}: expected `property: value`"));
    };
    let key = key.trim().to_ascii_lowercase();
    let value = value.trim().to_string();
    if key.is_empty() || value.is_empty() {
        return Err(format!(
            "line {line_no}: property and value must not be empty"
        ));
    }
    Ok((key, value))
}

fn validate_container(
    container: &Container,
    root: bool,
    ids: &mut HashSet<String>,
) -> Result<(), String> {
    if !ids.insert(container.id.to_ascii_lowercase()) {
        return Err(format!("duplicate layout id `{}`", container.id));
    }
    if !is_identifier(&container.id) {
        return Err(format!("invalid container id `{}`", container.id));
    }
    if !root && container.placement.row.is_some() != container.placement.column.is_some() {
        return Err(format!(
            "container `{}` must specify both row and column",
            container.id
        ));
    }
    validate_placement(&container.placement, &container.id)?;
    validate_size(&container.width, &container.id)?;
    validate_size(&container.height, &container.id)?;
    container.margin.validate("container margin")?;
    validate_dimension(container.gap, true, "container gap")?;
    container.padding.validate("container padding")?;
    if let Some(class) = &container.class {
        validate_class(class)?;
    }
    match container.layout {
        ContainerLayout::Grid { rows, columns } => {
            if rows == 0 || columns == 0 || rows > 64 || columns > 64 {
                return Err(format!(
                    "grid `{}` rows and columns must be between 1 and 64",
                    container.id
                ));
            }
            let mut occupied = HashSet::new();
            let mut next_cell = 0usize;
            for node in &container.children {
                let placement = node_placement(node);
                let (row, column) =
                    if let (Some(row), Some(column)) = (placement.row, placement.column) {
                        (row, column)
                    } else {
                        while next_cell < rows * columns && occupied.contains(&next_cell) {
                            next_cell += 1;
                        }
                        if next_cell >= rows * columns {
                            return Err(format!("grid `{}` has no free cells", container.id));
                        }
                        let cell = next_cell;
                        next_cell += 1;
                        (cell / columns, cell % columns)
                    };
                let row_span = placement.row_span.max(1);
                let column_span = placement.column_span.max(1);
                if row >= rows
                    || column >= columns
                    || row_span > rows - row
                    || column_span > columns - column
                {
                    return Err(format!(
                        "grid `{}` contains a child outside its cells",
                        container.id
                    ));
                }
                for r in row..row + row_span {
                    for c in column..column + column_span {
                        if !occupied.insert(r * columns + c) {
                            return Err(format!(
                                "grid `{}` has overlapping child placements",
                                container.id
                            ));
                        }
                    }
                }
            }
        }
        ContainerLayout::Stack { .. } => {
            if container.children.iter().filter(|node| is_splitter(node)).count() > 1 {
                return Err(format!(
                    "stack `{}` has more than one splitter: nest another stack",
                    container.id
                ));
            }
            if container.children.iter().any(|node| {
                let placement = node_placement(node);
                placement.row.is_some()
                    || placement.column.is_some()
                    || placement.row_span > 0
                    || placement.column_span > 0
            }) {
                return Err(format!(
                    "stack `{}` children cannot have grid cell assignments",
                    container.id
                ));
            }
        }
    }
    for node in &container.children {
        match node {
            Node::Container(child) => validate_container(child, false, ids)?,
            Node::Control(control) => validate_control(control, ids)?,
        }
    }
    Ok(())
}

fn validate_panel(panel: &PanelSpec, ids: &mut HashSet<String>) -> Result<(), String> {
    if !ids.insert(panel.id.to_ascii_lowercase()) {
        return Err(format!("duplicate panel id `{}`", panel.id));
    }
    if !is_identifier(&panel.id) {
        return Err(format!("invalid panel id `{}`", panel.id));
    }
    validate_dimension(panel.width, false, "panel width")?;
    validate_dimension(panel.height, false, "panel height")?;
    for (label, value) in [("panel offset-x", panel.offset_x), ("panel offset-y", panel.offset_y)] {
        if value.abs() > MAX_DIMENSION {
            return Err(format!("{label} must be at most {MAX_DIMENSION}"));
        }
    }
    if let Some(radius) = panel.radius {
        if radius > 64 {
            return Err("panel radius must be at most 64".into());
        }
    }
    if let Some(class) = &panel.class {
        validate_class(class)?;
    }
    for (event, handler) in &panel.events {
        normalize_panel_event(event)?;
        if !is_identifier(handler) {
            return Err(format!("invalid handler name `{handler}`"));
        }
    }
    validate_container(&panel.root, true, ids)
}

fn validate_control(control: &Control, ids: &mut HashSet<String>) -> Result<(), String> {
    if !ids.insert(control.id.to_ascii_lowercase()) {
        return Err(format!("duplicate control id `{}`", control.id));
    }
    if !is_identifier(&control.id) {
        return Err(format!("invalid control id `{}`", control.id));
    }
    normalize_kind(&control.kind)?;
    validate_placement(&control.placement, &control.id)?;
    validate_size(&control.width, &control.id)?;
    validate_size(&control.height, &control.id)?;
    control.margin.validate("control margin")?;
    if let Some(class) = &control.class {
        validate_class(class)?;
    }
    for (event, handler) in &control.events {
        normalize_event(event)?;
        if !is_identifier(handler) {
            return Err(format!("invalid handler name `{handler}`"));
        }
    }
    Ok(())
}

fn validate_placement(placement: &GridPlacement, id: &str) -> Result<(), String> {
    if placement.row.is_some() != placement.column.is_some() {
        return Err(format!("`{id}` must specify both row and column"));
    }
    if placement.row_span > 64 || placement.column_span > 64 {
        return Err(format!("`{id}` grid span must be at most 64"));
    }
    Ok(())
}

fn validate_size(size: &SizeSpec, id: &str) -> Result<(), String> {
    match size {
        SizeSpec::Fixed(value) => validate_dimension(*value, false, "fixed size")
            .map_err(|e| format!("invalid size for `{id}`: {e}"))?,
        SizeSpec::Percent(value) if *value == 0 || *value > 100 => {
            return Err(format!(
                "invalid percentage size for `{id}`: expected 1% to 100%"
            ))
        }
        _ => {}
    }
    Ok(())
}

fn validate_class(class: &str) -> Result<(), String> {
    // `class: tab activa`: varias clases separadas por espacio, como en HTML.
    // Se admite `-` (`kpi-valor`), como en CSS.
    let ok = |c: &str| {
        c.starts_with(|ch: char| ch == '_' || ch.is_ascii_alphabetic())
            && c.chars().all(|ch| ch == '_' || ch == '-' || ch.is_ascii_alphanumeric())
    };
    if class.trim().is_empty() || !class.split_whitespace().all(ok) {
        return Err(format!("invalid class name `{class}`"));
    }
    Ok(())
}

fn parse_bool(value: &str, line: usize) -> Result<bool, String> {
    match parse_value(value, line)?.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Ok(true),
        "false" | "no" | "off" => Ok(false),
        other => Err(format!("line {line}: expected true or false, got `{other}`")),
    }
}

fn parse_offset(value: &str, line: usize) -> Result<i32, String> {
    let value = parse_value(value, line)?;
    let offset = value
        .parse::<i32>()
        .map_err(|_| format!("line {line}: expected an integer offset, got `{value}`"))?;
    if offset.abs() > MAX_DIMENSION {
        return Err(format!("line {line}: offset must be at most {MAX_DIMENSION}"));
    }
    Ok(offset)
}

fn write_panel(out: &mut String, panel: &PanelSpec) {
    out.push_str(&format!("panel {} {{\n", panel.id));
    out.push_str(&format!("  width: {}\n", panel.width));
    out.push_str(&format!("  height: {}\n", panel.height));
    out.push_str(&format!(
        "  position: {}\n",
        match panel.position {
            PanelPosition::Center => "center",
            PanelPosition::TopLeft => "top-left",
        }
    ));
    out.push_str(&format!("  offset-x: {}\n", panel.offset_x));
    out.push_str(&format!("  offset-y: {}\n", panel.offset_y));
    if let Some(radius) = panel.radius {
        out.push_str(&format!("  radius: {radius}\n"));
    }
    out.push_str(&format!("  dismiss: {}\n", panel.dismiss));
    out.push_str(&format!("  visible: {}\n", panel.visible));
    out.push_str(&format!("  follow-window: {}\n", panel.follow_window));
    if panel.drag_strip > 0 {
        out.push_str(&format!("  drag-strip: {}\n", panel.drag_strip));
    }
    if let Some(class) = &panel.class {
        out.push_str(&format!("  class: {class}\n"));
    }
    for (event, handler) in &panel.events {
        out.push_str(&format!("  on.{event}: {handler}\n"));
    }
    out.push('\n');
    write_container(out, &panel.root, 1, true);
    out.push_str("}\n");
}

fn write_container(out: &mut String, container: &Container, depth: usize, root: bool) {
    let indent = "  ".repeat(depth);
    let header = match container.layout {
        ContainerLayout::Grid { .. } => format!("grid {}", container.id),
        ContainerLayout::Stack {
            orientation: Orientation::Vertical,
        } => format!("stack vertical {}", container.id),
        ContainerLayout::Stack {
            orientation: Orientation::Horizontal,
        } => format!("stack horizontal {}", container.id),
    };
    out.push_str(&format!("{indent}{header} {{\n"));
    write_container_body(out, container, depth + 1, root);
    out.push_str(&format!("{indent}}}\n"));
}

/// Properties and children of a container, without its `stack`/`grid` line.
/// A sidebar `header { … }` / `footer { … }` block holds exactly this.
fn write_container_body(out: &mut String, container: &Container, depth: usize, root: bool) {
    let indent = "  ".repeat(depth);
    match container.layout {
        ContainerLayout::Grid { rows, columns } => {
            out.push_str(&format!(
                "{indent}rows: {rows}\n{indent}columns: {columns}\n"
            ));
            out.push_str(&format!("{indent}gap: {}\n", container.gap));
        }
        ContainerLayout::Stack { .. } => {
            out.push_str(&format!("{indent}spacing: {}\n", container.gap));
        }
    }
    out.push_str(&format!("{indent}padding: {}\n", container.padding));
    out.push_str(&format!("{indent}margin: {}\n", container.margin));
    if !root {
        write_placement(out, &container.placement, &indent);
    }
    // A root fills its window/panel by default; still keep a size the file set.
    if !root || container.width != SizeSpec::Fill {
        write_size(out, "width", &container.width, &indent);
    }
    if !root || container.height != SizeSpec::Fill {
        write_size(out, "height", &container.height, &indent);
    }
    if container.alignment != Alignment::Stretch {
        out.push_str(&format!(
            "{indent}align: {}\n",
            alignment_name(container.alignment)
        ));
    }
    if let Some(class) = &container.class {
        out.push_str(&format!("{indent}class: {class}\n"));
    }
    for node in &container.children {
        match node {
            Node::Container(child) => write_container(out, child, depth, false),
            Node::Control(control) => write_control(out, control, depth),
        }
    }
}

fn write_control(out: &mut String, control: &Control, depth: usize) {
    let indent = "  ".repeat(depth);
    out.push_str(&format!(
        "\n{indent}control {} {} {{\n",
        control.kind, control.id
    ));
    let indent = format!("{indent}  ");
    out.push_str(&format!("{indent}text: {}\n", quote(&control.text)));
    if let Some(icon) = &control.icon {
        out.push_str(&format!("{indent}icon: {}\n", quote(icon)));
    }
    // Also without `icon`: a sidebar sizes its item icons with `icon-size`, and
    // the alignment is kept for when an icon is set later from the script.
    if control.icon_right {
        out.push_str(&format!("{indent}icon-align: right\n"));
    } else if control.icon_center {
        out.push_str(&format!("{indent}icon-align: center\n"));
    }
    if let Some(size) = control.icon_size {
        let size = if size >= ICON_FILL { "fill".to_string() } else { size.to_string() };
        out.push_str(&format!("{indent}icon-size: {size}\n"));
    }
    if control.kind == "sidebar" {
        for (index, item) in control.sidebar_items.iter().enumerate() {
            let name = if item.section {
                "sidebar.section"
            } else if item.divider {
                "sidebar.divider"
            } else {
                "sidebar.item"
            };
            out.push_str(&format!("{indent}{name}{} {{\n", index + 1));
            let child = format!("{indent}  ");
            // The block name is only a label for the reader; the parser reads
            // the kind from this line.
            if item.section {
                out.push_str(&format!("{child}kind: section\n"));
            } else if item.divider {
                out.push_str(&format!("{child}kind: divider\n"));
            }
            if !item.text.is_empty() {
                out.push_str(&format!("{child}text: {}\n", quote(&item.text)));
            }
            if let Some(icon) = &item.icon {
                out.push_str(&format!("{child}icon: {}\n", quote(icon)));
            }
            if let Some(badge) = &item.badge {
                out.push_str(&format!("{child}badge: {}\n", quote(badge)));
            }
            if let Some(link) = &item.link {
                out.push_str(&format!("{child}link: {}\n", quote(link)));
            }
            if let Some(handler) = &item.handler {
                out.push_str(&format!("{child}on.click: {handler}\n"));
            }
            if let Some(handler) = &item.on_change {
                out.push_str(&format!("{child}on.change: {handler}\n"));
            }
            if let Some(height) = item.height {
                out.push_str(&format!("{child}height: {height}\n"));
            }
            out.push_str(&format!("{indent}}}\n"));
        }
        if let Some(header) = &control.sidebar_header_node {
            out.push_str(&format!("{indent}header {{\n"));
            write_container_body(out, header, depth + 1, false);
            out.push_str(&format!("{indent}}}\n"));
        }
        if let Some(footer) = &control.sidebar_footer_node {
            out.push_str(&format!("{indent}footer {{\n"));
            write_container_body(out, footer, depth + 1, false);
            out.push_str(&format!("{indent}}}\n"));
        }
    }
    if let Some(width) = control.expanded_width {
        out.push_str(&format!("{indent}expanded-width: {width}\n"));
    }
    if control.expand_on_hover {
        out.push_str(&format!("{indent}expand-on-hover: true\n"));
    }
    if control.sidebar_always_expanded {
        out.push_str(&format!("{indent}expanded: true\n"));
    }
    if control.sidebar_float {
        out.push_str(&format!("{indent}float: true\n"));
        out.push_str(&format!(
            "{indent}anchor: {}\n",
            if control.sidebar_right { "right" } else { "left" }
        ));
        out.push_str(&format!("{indent}offset-x: {}\n", control.sidebar_offset_x));
        out.push_str(&format!("{indent}offset-y: {}\n", control.sidebar_offset_y));
    }
    if control.sidebar_animation_ms > 0 {
        out.push_str(&format!(
            "{indent}animation-ms: {}\n",
            control.sidebar_animation_ms
        ));
    }
    if !control.sidebar_header.is_empty() {
        out.push_str(&format!(
            "{indent}header: {}\n",
            quote(&control.sidebar_header)
        ));
    }
    if !control.sidebar_footer.is_empty() {
        out.push_str(&format!(
            "{indent}footer: {}\n",
            quote(&control.sidebar_footer)
        ));
    }
    if !control.sidebar_header_fixed {
        out.push_str(&format!("{indent}header-fixed: false\n"));
    }
    if !control.sidebar_footer_fixed {
        out.push_str(&format!("{indent}footer-fixed: false\n"));
    }
    if let Some(radius) = control.radius {
        out.push_str(&format!("{indent}radius: {radius}\n"));
    }
    for (key, text) in &control.adorn {
        out.push_str(&format!("{indent}{key}: {}\n", quote(text)));
    }
    if let Some(align) = control.text_align {
        let value = match align {
            Alignment::Start => "left",
            Alignment::Center => "center",
            Alignment::End | Alignment::Stretch => "right",
        };
        out.push_str(&format!("{indent}text-align: {value}\n"));
    }
    write_placement(out, &control.placement, &indent);
    write_size(out, "width", &control.width, &indent);
    write_size(out, "height", &control.height, &indent);
    out.push_str(&format!("{indent}margin: {}\n", control.margin));
    if let Some(alignment) = control.alignment {
        out.push_str(&format!("{indent}align: {}\n", alignment_name(alignment)));
    }
    if let Some(wrap) = control.wrap {
        out.push_str(&format!("{indent}wrap: {}\n", wrap));
    }
    if let Some(rows) = control.rows {
        out.push_str(&format!("{indent}rows: {rows}\n"));
    }
    if let Some(v) = control.select_on_entry {
        out.push_str(&format!("{indent}select-on-entry: {v}\n"));
    }
    if let Some(v) = control.tab_on_enter {
        out.push_str(&format!("{indent}tab-on-enter: {v}\n"));
    }
    if let Some(v) = control.tab_stop {
        out.push_str(&format!("{indent}tab-stop: {v}\n"));
    }
    if let Some(class) = &control.class {
        out.push_str(&format!("{indent}class: {class}\n"));
    }
    for (event, handler) in &control.events {
        out.push_str(&format!("{indent}on.{event}: {handler}\n"));
    }
    out.push_str(&format!("{}}}\n", "  ".repeat(depth)));
}

fn write_placement(out: &mut String, placement: &GridPlacement, indent: &str) {
    if let (Some(row), Some(column)) = (placement.row, placement.column) {
        out.push_str(&format!("{indent}row: {row}\n{indent}column: {column}\n"));
        if placement.row_span > 1 {
            out.push_str(&format!("{indent}row-span: {}\n", placement.row_span));
        }
        if placement.column_span > 1 {
            out.push_str(&format!("{indent}column-span: {}\n", placement.column_span));
        }
    }
}

fn write_size(out: &mut String, name: &str, size: &SizeSpec, indent: &str) {
    let value = match size {
        SizeSpec::Auto => "auto".to_string(),
        SizeSpec::Hug => "hug".to_string(),
        SizeSpec::Fill => "fill".to_string(),
        SizeSpec::Fixed(value) => value.to_string(),
        SizeSpec::Percent(value) => format!("{value}%"),
    };
    out.push_str(&format!("{indent}{name}: {value}\n"));
}

fn arrange_node(node: &Node, rect: Rect, out: &mut Vec<PlacedItem>) -> Result<(), String> {
    match node {
        Node::Control(control) => {
            let item_start = out.len();
            out.push(PlacedItem {
            id: control.id.clone(),
            kind: Some(control.kind.clone()),
            class: control.class.clone(),
            text: control.text.clone(),
            sidebar_parent: None,
            sidebar_part: None,
            icon: control.icon.clone(),
            icon_right: control.icon_right,
            icon_center: control.icon_center,
            icon_size: control.icon_size,
            text_align: control.text_align,
            radius: control.radius,
            adorn: control.adorn.clone(),
            sidebar_items: control.sidebar_items.clone(),
            expanded_width: control.expanded_width,
            expand_on_hover: control.expand_on_hover,
            sidebar_always_expanded: control.sidebar_always_expanded,
            sidebar_float: control.sidebar_float,
            sidebar_right: control.sidebar_right,
            sidebar_offset_x: control.sidebar_offset_x,
            sidebar_offset_y: control.sidebar_offset_y,
            sidebar_animation_ms: control.sidebar_animation_ms,
            sidebar_header: control.sidebar_header.clone(),
            sidebar_footer: control.sidebar_footer.clone(),
            sidebar_header_fixed: control.sidebar_header_fixed,
            sidebar_footer_fixed: control.sidebar_footer_fixed,
            sidebar_header_node: control.sidebar_header_node.clone(),
            sidebar_footer_node: control.sidebar_footer_node.clone(),
            events: control.events.clone(),
            rect,
            is_container: false,
            wrap: control.wrap,
            rows: control.rows,
            select_on_entry: control.select_on_entry,
            tab_on_enter: control.tab_on_enter,
            tab_stop: control.tab_stop,
            });
            if control.kind == "sidebar" {
                let mut parts = Vec::new();
                let region_width = if control.expand_on_hover {
                    control
                        .expanded_width
                        .unwrap_or(240)
                        .max(rect.width)
                } else {
                    rect.width
                };
                if let Some(header) = &control.sidebar_header_node {
                    let height = sidebar_region_height(&header.height, rect.height, 64);
                    parts.push(("header", height, rect.y, region_width, (**header).clone()));
                }
                if let Some(footer) = &control.sidebar_footer_node {
                    let height = sidebar_region_height(&footer.height, rect.height, 56);
                    parts.push((
                        "footer",
                        height,
                        rect.y + rect.height - height,
                        region_width,
                        (**footer).clone(),
                    ));
                }
                for (part, height, y, width, container) in parts {
                    let start = out.len();
                    arrange_node(
                        &Node::Container(container),
                        Rect {
                            x: rect.x,
                            y,
                            width,
                            height,
                        },
                        out,
                    )?;
                    for placed in &mut out[start..] {
                        placed.sidebar_parent = Some(control.id.clone());
                        placed.sidebar_part = Some(part.to_string());
                    }
                }
            }
            let _ = item_start;
        }
        Node::Container(container) => {
            out.push(PlacedItem {
                id: container.id.clone(),
                kind: None,
                class: container.class.clone(),
                text: String::new(),
                sidebar_parent: None,
                sidebar_part: None,
                icon: None,
                icon_right: false,
                icon_center: false,
                icon_size: None,
                text_align: None,
                radius: None,
                adorn: Vec::new(),
                sidebar_items: Vec::new(),
                expanded_width: None,
                expand_on_hover: false,
                sidebar_always_expanded: false,
                sidebar_float: false,
                sidebar_right: false,
                sidebar_offset_x: 0,
                sidebar_offset_y: 0,
                sidebar_animation_ms: 0,
                sidebar_header: String::new(),
                sidebar_footer: String::new(),
                sidebar_header_fixed: true,
                sidebar_footer_fixed: true,
                sidebar_header_node: None,
                sidebar_footer_node: None,
                events: BTreeMap::new(),
                wrap: None,
                rows: None,
                select_on_entry: None,
                tab_on_enter: None,
                tab_stop: None,
                rect,
                is_container: true,
            });
            let inner = inset(rect, container.padding);
            match container.layout {
                ContainerLayout::Grid { rows, columns } => {
                    arrange_grid(container, inner, rows, columns, out)?
                }
                ContainerLayout::Stack { orientation } => {
                    arrange_stack(container, inner, rect, orientation, out)?
                }
            }
        }
    }
    Ok(())
}

fn arrange_grid(
    container: &Container,
    rect: Rect,
    rows: usize,
    columns: usize,
    out: &mut Vec<PlacedItem>,
) -> Result<(), String> {
    let gap = container.gap.max(0);
    let cell_width = (rect.width - gap * columns.saturating_sub(1) as i32).max(0) / columns as i32;
    let cell_height = (rect.height - gap * rows.saturating_sub(1) as i32).max(0) / rows as i32;
    let mut occupied = HashSet::new();
    let mut next_cell = 0usize;
    for child in &container.children {
        let placement = node_placement(child);
        let (row, column) = if let (Some(row), Some(column)) = (placement.row, placement.column) {
            (row, column)
        } else {
            while next_cell < rows * columns && occupied.contains(&next_cell) {
                next_cell += 1;
            }
            let cell = next_cell;
            next_cell += 1;
            (cell / columns, cell % columns)
        };
        let row_span = placement.row_span.max(1).min(rows - row);
        let column_span = placement.column_span.max(1).min(columns - column);
        for r in row..row + row_span {
            for c in column..column + column_span {
                occupied.insert(r * columns + c);
            }
        }
        let cell_rect = Rect {
            x: rect.x + column as i32 * (cell_width + gap),
            y: rect.y + row as i32 * (cell_height + gap),
            width: cell_width * column_span as i32 + gap * (column_span - 1) as i32,
            height: cell_height * row_span as i32 + gap * (row_span - 1) as i32,
        };
        let child_rect = inset(cell_rect, node_margin(child));
        let (width_spec, height_spec) = node_sizes(child);
        let alignment = node_alignment(child, container.alignment);
        let intrinsic = intrinsic_size(child);
        let width = match width_spec {
            SizeSpec::Fill => child_rect.width,
            SizeSpec::Fixed(value) => (*value).min(child_rect.width).max(1),
            SizeSpec::Percent(value) => (child_rect.width * i32::from(*value) / 100).max(1),
            SizeSpec::Auto if alignment == Alignment::Stretch => child_rect.width,
            SizeSpec::Auto | SizeSpec::Hug => intrinsic.0.min(child_rect.width).max(1),
        };
        let height = match height_spec {
            SizeSpec::Fill => child_rect.height,
            SizeSpec::Fixed(value) => (*value).min(child_rect.height).max(1),
            SizeSpec::Percent(value) => (child_rect.height * i32::from(*value) / 100).max(1),
            SizeSpec::Auto if alignment == Alignment::Stretch => child_rect.height,
            SizeSpec::Auto | SizeSpec::Hug => intrinsic.1.min(child_rect.height).max(1),
        };
        let (x_offset, y_offset) = match alignment {
            Alignment::Start | Alignment::Stretch => (0, 0),
            Alignment::Center => (
                (child_rect.width - width).max(0) / 2,
                (child_rect.height - height).max(0) / 2,
            ),
            Alignment::End => (
                (child_rect.width - width).max(0),
                (child_rect.height - height).max(0),
            ),
        };
        arrange_node(
            child,
            Rect {
                x: child_rect.x + x_offset,
                y: child_rect.y + y_offset,
                width,
                height,
            },
            out,
        )?;
    }
    Ok(())
}

fn arrange_stack(
    container: &Container,
    // Content box: the container rect after removing `padding`.
    rect: Rect,
    // The container rect before `padding`. A fixed child size that does not
    // fit the content box is clamped to this one instead, so an explicit
    // `height`/`width` is never silently shrunk by padding the author did not
    // write (containers default to 8 px of padding).
    outer: Rect,
    orientation: Orientation,
    out: &mut Vec<PlacedItem>,
) -> Result<(), String> {
    let count = container.children.len();
    if count == 0 {
        return Ok(());
    }
    // A floating sidebar is an overlay: it must not consume a slot in the
    // stack, otherwise `float: true` still leaves a 64 px hole in the content.
    let flow_count = container
        .children
        .iter()
        .filter(|child| !is_floating_sidebar(child))
        .count();
    let gap = container.gap.max(0);
    let (main_extent, cross_extent) = match orientation {
        Orientation::Vertical => (rect.height, rect.width),
        Orientation::Horizontal => (rect.width, rect.height),
    };
    let (outer_cross, pad_start) = match orientation {
        Orientation::Vertical => (outer.width, container.padding.left),
        Orientation::Horizontal => (outer.height, container.padding.top),
    };
    let total_gaps = gap * flow_count.saturating_sub(1) as i32;
    let total_margins = container
        .children
        .iter()
        .filter(|child| !is_floating_sidebar(child))
        .map(|child| {
            let margin = node_margin(child);
            match orientation {
                Orientation::Vertical => margin.vertical(),
                Orientation::Horizontal => margin.horizontal(),
            }
        })
        .sum::<i32>();
    let main_available = (main_extent - total_gaps - total_margins).max(0);
    let mut fixed_main = 0;
    let mut percent_main = 0;
    let mut fill_count = 0;
    for child in &container.children {
        if is_floating_sidebar(child) {
            continue;
        }
        let spec = node_main_size(child, orientation);
        match spec {
            SizeSpec::Fill => fill_count += 1,
            SizeSpec::Fixed(value) => fixed_main += value,
            SizeSpec::Auto | SizeSpec::Hug => {
                fixed_main += preferred_size(child, orientation).0;
            }
            SizeSpec::Percent(value) => percent_main += main_available * i32::from(*value) / 100,
        }
    }
    let fill_size = if fill_count == 0 {
        0
    } else {
        (main_available - fixed_main - percent_main).max(0) / fill_count as i32
    };
    let natural_main = |child: &Node| match node_main_size(child, orientation) {
        SizeSpec::Fill => fill_size,
        SizeSpec::Fixed(value) => *value,
        SizeSpec::Auto | SizeSpec::Hug => preferred_size(child, orientation).0,
        SizeSpec::Percent(value) => main_available * i32::from(*value) / 100,
    };
    // A splitter with a position shares out the space of its two neighbours.
    let split = split_index(container).and_then(|index| {
        let Node::Control(control) = &container.children[index] else {
            return None;
        };
        let value = adorn_number(control, "value")?.clamp(0, 1000);
        let total = natural_main(&container.children[index - 1])
            + natural_main(&container.children[index + 1]);
        // Fixed sizes may ask for more than the window has: share what is there.
        let others = fixed_main + percent_main + fill_size * fill_count as i32 - total;
        let total = total.min((main_available - others).max(0));
        let before = split_before(control, value, total);
        Some((index, before, total - before))
    });
    let mut cursor = 0;
    for (index, child) in container.children.iter().enumerate() {
        if is_floating_sidebar(child) {
            let (width, height) = node_sizes(child);
            let w = match width {
                SizeSpec::Fixed(v) => *v,
                SizeSpec::Fill => rect.width,
                SizeSpec::Percent(p) => rect.width * i32::from(*p) / 100,
                _ => intrinsic_size(child).0,
            }
            .max(1);
            let h = match height {
                SizeSpec::Fixed(v) => *v,
                SizeSpec::Fill => rect.height,
                SizeSpec::Percent(p) => rect.height * i32::from(*p) / 100,
                _ => intrinsic_size(child).1,
            }
            .max(1);
            arrange_node(
                child,
                Rect {
                    x: rect.x,
                    y: rect.y,
                    width: w,
                    height: h,
                },
                out,
            )?;
            continue;
        }
        let margin = node_margin(child);
        let (main_margin, cross_margin) = match orientation {
            Orientation::Vertical => (margin.vertical(), margin.horizontal()),
            Orientation::Horizontal => (margin.horizontal(), margin.vertical()),
        };
        let cross_available = (cross_extent - cross_margin).max(0);
        let (width_spec, height_spec) = node_sizes(child);
        let cross_spec = match orientation {
            Orientation::Vertical => width_spec,
            Orientation::Horizontal => height_spec,
        };
        let preferred = intrinsic_size(child);
        let cross_preferred = match orientation {
            Orientation::Vertical => preferred.0,
            Orientation::Horizontal => preferred.1,
        };
        let alignment = node_alignment(child, container.alignment);
        let main = match split {
            Some((bar, before, _)) if index + 1 == bar => before,
            Some((bar, _, after)) if index == bar + 1 => after,
            _ => natural_main(child),
        }
        .clamp(1, (main_extent - main_margin).max(1));
        // An explicit size wins over the padding: if the control fits the
        // container's outer box but not its padded content box, the padding
        // yields instead of shrinking the declared size. Without this, a
        // `height: 32` inside a 36 px row (8 px of implicit padding on each
        // side) was clamped to 20 and the author saw "the height is ignored".
        let cross = match &cross_spec {
            SizeSpec::Fixed(value) if *value > cross_available => {
                (*value).min((outer_cross - cross_margin).max(1))
            }
            SizeSpec::Fixed(value) => (*value).min(cross_available).max(1),
            SizeSpec::Fill => cross_available,
            SizeSpec::Percent(value) => (cross_available * i32::from(*value) / 100).max(1),
            SizeSpec::Auto if alignment == Alignment::Stretch => cross_available,
            SizeSpec::Auto | SizeSpec::Hug => cross_preferred.min(cross_available).max(1),
        };
        let yields = cross > cross_available;
        let cross_offset = if yields {
            // Center inside the outer box, which means walking back over the
            // padding on the leading side.
            ((outer_cross - cross - cross_margin).max(0) / 2) - pad_start
        } else {
            match alignment {
                Alignment::Start | Alignment::Stretch => 0,
                Alignment::Center => (cross_available - cross).max(0) / 2,
                Alignment::End => (cross_available - cross).max(0),
            }
        };
        let child_rect = match orientation {
            Orientation::Vertical => Rect {
                x: rect.x + margin.left + cross_offset,
                y: rect.y + cursor + margin.top,
                width: cross,
                height: main,
            },
            Orientation::Horizontal => Rect {
                x: rect.x + cursor + margin.left,
                y: rect.y + margin.top + cross_offset,
                width: main,
                height: cross,
            },
        };
        arrange_node(child, child_rect, out)?;
        cursor += main + main_margin + gap;
    }
    Ok(())
}

fn sidebar_region_height(spec: &SizeSpec, sidebar_h: i32, fallback: i32) -> i32 {
    match spec {
        SizeSpec::Fixed(value) => (*value).max(1),
        SizeSpec::Percent(value) => (sidebar_h * i32::from(*value) / 100).max(1),
        SizeSpec::Fill => sidebar_h.max(1),
        SizeSpec::Auto | SizeSpec::Hug => fallback,
    }
}

fn is_floating_sidebar(node: &Node) -> bool {
    matches!(node, Node::Control(control)
        if control.kind == "sidebar" && control.sidebar_float)
}

fn is_splitter(node: &Node) -> bool {
    matches!(node, Node::Control(control) if control.kind == "splitter")
}

/// Index of the stack's splitter, when it has a sibling on each side.
fn split_index(container: &Container) -> Option<usize> {
    if !matches!(container.layout, ContainerLayout::Stack { .. }) {
        return None;
    }
    let index = container.children.iter().position(is_splitter)?;
    (index > 0 && index + 1 < container.children.len()).then_some(index)
}

fn adorn_number(control: &Control, key: &str) -> Option<i32> {
    control.adorn.iter().find(|(k, _)| k == key)?.1.parse().ok()
}

/// Pixels of `total` that go before the splitter at `value` thousandths. Each
/// side keeps its `min-before`/`min-after` while both fit.
fn split_before(control: &Control, value: i32, total: i32) -> i32 {
    let side = |key| adorn_number(control, key).unwrap_or(100).clamp(0, total.max(0));
    let min = side("min-before");
    ((total * value + 500) / 1000).clamp(min, (total - side("min-after")).max(min))
}

fn node_id(node: &Node) -> &str {
    match node {
        Node::Control(control) => &control.id,
        Node::Container(container) => &container.id,
    }
}

fn node_main_size(node: &Node, orientation: Orientation) -> &SizeSpec {
    match node {
        Node::Control(control) => match orientation {
            Orientation::Vertical => &control.height,
            Orientation::Horizontal => &control.width,
        },
        Node::Container(container) => match orientation {
            Orientation::Vertical => &container.height,
            Orientation::Horizontal => &container.width,
        },
    }
}

fn node_sizes(node: &Node) -> (&SizeSpec, &SizeSpec) {
    match node {
        Node::Control(control) => (&control.width, &control.height),
        Node::Container(container) => (&container.width, &container.height),
    }
}

fn node_placement(node: &Node) -> &GridPlacement {
    match node {
        Node::Control(control) => &control.placement,
        Node::Container(container) => &container.placement,
    }
}

fn node_margin(node: &Node) -> Insets {
    match node {
        Node::Control(control) => control.margin,
        Node::Container(container) => container.margin,
    }
}

fn node_alignment(node: &Node, inherited: Alignment) -> Alignment {
    match node {
        Node::Control(control) => control.alignment.unwrap_or(inherited),
        Node::Container(_) => inherited,
    }
}

fn intrinsic_size(node: &Node) -> (i32, i32) {
    match node {
        Node::Control(control) => {
            let (width, height) = default_size(&control.kind);
            (
                resolve_intrinsic(&control.width, width),
                resolve_intrinsic(&control.height, height),
            )
        }
        Node::Container(container) => {
            let sizes: Vec<_> = container
                .children
                .iter()
                .map(|child| {
                    let (width, height) = intrinsic_size(child);
                    let margin = node_margin(child);
                    (width + margin.horizontal(), height + margin.vertical())
                })
                .collect();
            let pad_x = container.padding.horizontal();
            let pad_y = container.padding.vertical();
            match container.layout {
                ContainerLayout::Grid { rows, columns } => {
                    let width = sizes.iter().map(|(w, _)| *w).max().unwrap_or(1);
                    let height = sizes.iter().map(|(_, h)| *h).max().unwrap_or(1);
                    (
                        width * columns as i32
                            + container.gap * columns.saturating_sub(1) as i32
                            + pad_x,
                        height * rows as i32
                            + container.gap * rows.saturating_sub(1) as i32
                            + pad_y,
                    )
                }
                ContainerLayout::Stack {
                    orientation: Orientation::Vertical,
                } => (
                    sizes.iter().map(|(w, _)| *w).max().unwrap_or(1) + pad_x,
                    sizes.iter().map(|(_, h)| *h).sum::<i32>()
                        + container.gap * sizes.len().saturating_sub(1) as i32
                        + pad_y,
                ),
                ContainerLayout::Stack {
                    orientation: Orientation::Horizontal,
                } => (
                    sizes.iter().map(|(w, _)| *w).sum::<i32>()
                        + container.gap * sizes.len().saturating_sub(1) as i32
                        + pad_x,
                    sizes.iter().map(|(_, h)| *h).max().unwrap_or(1) + pad_y,
                ),
            }
        }
    }
}

fn preferred_size(node: &Node, orientation: Orientation) -> (i32, i32) {
    let intrinsic = intrinsic_size(node);
    match orientation {
        Orientation::Vertical => (intrinsic.1, intrinsic.0),
        Orientation::Horizontal => (intrinsic.0, intrinsic.1),
    }
}

fn resolve_intrinsic(spec: &SizeSpec, preferred: i32) -> i32 {
    match spec {
        SizeSpec::Fixed(value) => *value,
        SizeSpec::Auto | SizeSpec::Hug | SizeSpec::Fill | SizeSpec::Percent(_) => preferred,
    }
}

fn inset(rect: Rect, padding: Insets) -> Rect {
    Rect {
        x: rect.x + padding.left.max(0),
        y: rect.y + padding.top.max(0),
        width: (rect.width - padding.horizontal().max(0)).max(0),
        height: (rect.height - padding.vertical().max(0)).max(0),
    }
}

fn parse_positive(value: &str, line: usize) -> Result<i32, String> {
    let parsed = parse_dimension(value, line, false)?;
    Ok(parsed)
}

fn parse_index(value: &str, line: usize) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("line {line}: expected a zero-based index, got `{value}`"))
}

fn parse_size(value: &str, line: usize) -> Result<SizeSpec, String> {
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(SizeSpec::Auto),
        "hug" => Ok(SizeSpec::Hug),
        "fill" | "*" => Ok(SizeSpec::Fill),
        value if value.ends_with('%') => {
            let percentage = value[..value.len() - 1]
                .parse::<u8>()
                .map_err(|_| format!("line {line}: percentage size must be from 1% to 100%"))?;
            if !(1..=100).contains(&percentage) {
                return Err(format!(
                    "line {line}: percentage size must be from 1% to 100%"
                ));
            }
            Ok(SizeSpec::Percent(percentage))
        }
        _ => Ok(SizeSpec::Fixed(parse_dimension(value, line, false)?)),
    }
}

fn parse_alignment(value: &str, line: usize) -> Result<Alignment, String> {
    match value.to_ascii_lowercase().as_str() {
        "start" | "left" | "top" => Ok(Alignment::Start),
        "center" => Ok(Alignment::Center),
        "end" | "right" | "bottom" => Ok(Alignment::End),
        "stretch" | "fill" => Ok(Alignment::Stretch),
        _ => Err(format!("line {line}: unknown alignment `{value}`")),
    }
}

fn alignment_name(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::Start => "start",
        Alignment::Center => "center",
        Alignment::End => "end",
        Alignment::Stretch => "stretch",
    }
}

fn parse_optional_class(value: &str, line: usize) -> Result<Option<String>, String> {
    let class = parse_value(value, line)?;
    if class.is_empty() {
        Ok(None)
    } else {
        validate_class(&class).map_err(|e| format!("line {line}: {e}"))?;
        Ok(Some(class))
    }
}

/// `items:` for a sidebar. Each `|`-separated entry is:
/// `icon>Label#badge@link`; `~Section` and `-` (divider) are special.
fn parse_sidebar_item_block(
    parser: &mut LineParser,
    header: &str,
    header_line: usize,
) -> Result<SidebarItem, String> {
    let _ = header;
    let mut item = SidebarItem::default();
    loop {
        let Some((line_no, line)) = parser.next() else {
            return Err(format!(
                "line {header_line}: sidebar item is not closed"
            ));
        };
        if line == "}" {
            break;
        }
        // Allow the placeholder form shown in the docs:
        //     OnChange
        // It simply means "no handler for this event yet".
        if matches!(
            line.to_ascii_lowercase().as_str(),
            "onchange" | "on.click" | "onclick" | "click" | "change"
        ) {
            continue;
        }
        let (key, value) = parse_assignment(&line, line_no)?;
        match key.to_ascii_lowercase().as_str() {
            "text" => item.text = parse_value(&value, line_no)?,
            "icon" => {
                item.icon = optional_sidebar_text(&value, line_no)?;
            }
            "badge" => item.badge = optional_sidebar_text(&value, line_no)?,
            "link" => item.link = optional_sidebar_text(&value, line_no)?,
            "onclick" | "on.click" | "click" => {
                let value = parse_value(&value, line_no)?;
                if let Some((_, link)) = value.split_once('@') {
                    item.link = Some(link.trim().to_string());
                } else if !value.trim().is_empty() {
                    if !is_identifier(value.trim()) {
                        return Err(format!(
                            "line {line_no}: invalid item handler `{value}`"
                        ));
                    }
                    item.handler = Some(value.trim().to_string());
                }
            }
            "onchange" | "on.change" | "change" => {
                let value = parse_value(&value, line_no)?;
                if !value.trim().is_empty() {
                    if !is_identifier(value.trim()) {
                        return Err(format!(
                            "line {line_no}: invalid item change handler `{value}`"
                        ));
                    }
                    item.on_change = Some(value.trim().to_string());
                }
            }
            "height" | "item-height" => {
                item.height = Some(parse_dimension(&value, line_no, true)?.max(1));
            }
            "section" => item.section = parse_bool(&value, line_no)?,
            "divider" => item.divider = parse_bool(&value, line_no)?,
            "kind" => match value.trim().to_ascii_lowercase().as_str() {
                "section" => item.section = true,
                "divider" => item.divider = true,
                "item" => {
                    item.section = false;
                    item.divider = false;
                }
                other => {
                    return Err(format!(
                        "line {line_no}: item kind must be item, section or divider (got `{other}`)"
                    ))
                }
            },
            _ => return Err(format!("line {line_no}: unknown sidebar item property `{key}`")),
        }
    }
    Ok(item)
}

fn optional_sidebar_text(value: &str, line: usize) -> Result<Option<String>, String> {
    let value = parse_value(value, line)?;
    Ok((!value.trim().is_empty()).then_some(value))
}

pub fn parse_sidebar_items(raw: &str) -> Vec<SidebarItem> {
    raw.split('|')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            if entry == "-" {
                return SidebarItem {
                    divider: true,
                    ..SidebarItem::default()
                };
            }
            // `^44` al final: alto del ítem en píxeles.
            let (entry, height) = match entry.rsplit_once('^') {
                Some((head, h)) if h.trim().parse::<i32>().is_ok_and(|n| n > 0) => {
                    (head.trim(), h.trim().parse::<i32>().ok())
                }
                _ => (entry, None),
            };
            if let Some(text) = entry.strip_prefix('~') {
                return SidebarItem {
                    text: text.trim().to_string(),
                    section: true,
                    height,
                    ..SidebarItem::default()
                };
            }
            let mut item = SidebarItem {
                height,
                ..SidebarItem::default()
            };
            let mut rest = entry;
            if let Some(bang) = rest.rfind('!') {
                if bang > 0 {
                    item.handler = Some(rest[bang + 1..].trim().to_string());
                    rest = &rest[..bang];
                }
            }
            if let Some(at) = rest.rfind('@') {
                if at > 0 {
                    item.link = Some(rest[at + 1..].trim().to_string());
                    rest = &rest[..at];
                }
            }
            if let Some(hash) = rest.rfind('#') {
                if hash > 0 {
                    item.badge = Some(rest[hash + 1..].trim().to_string());
                    rest = &rest[..hash];
                }
            }
            if let Some(gt) = rest.find('>') {
                let icon = rest[..gt].trim();
                if !icon.is_empty() {
                    item.icon = Some(icon.to_string());
                }
                rest = &rest[gt + 1..];
            }
            item.text = rest.trim().to_string();
            item
        })
        .filter(|item| item.section || item.divider || !item.text.is_empty())
        .collect()
}

pub fn sidebar_items_text(items: &[SidebarItem]) -> String {
    items
        .iter()
        .map(|item| {
            if item.divider {
                return "-".to_string();
            }
            if item.section {
                return match item.height {
                    Some(h) => format!("~{}^{h}", item.text),
                    None => format!("~{}", item.text),
                };
            }
            let mut text = String::new();
            if let Some(icon) = &item.icon {
                text.push_str(icon);
                text.push('>');
            }
            text.push_str(&item.text);
            if let Some(badge) = &item.badge {
                text.push('#');
                text.push_str(badge);
            }
            if let Some(link) = &item.link {
                text.push('@');
                text.push_str(link);
            }
            if let Some(handler) = &item.handler {
                text.push('!');
                text.push_str(handler);
            }
            if let Some(h) = item.height {
                text.push_str(&format!("^{h}"));
            }
            text
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn parse_dimension(value: &str, line: usize, allow_zero: bool) -> Result<i32, String> {
    let value = parse_value(value, line)?;
    let number = value
        .parse::<i32>()
        .map_err(|_| format!("line {line}: expected an integer, got `{value}`"))?;
    if number < 0 || (!allow_zero && number == 0) || number > MAX_DIMENSION {
        return Err(format!(
            "line {line}: value must be {} and at most {MAX_DIMENSION}",
            if allow_zero {
                "non-negative"
            } else {
                "positive"
            }
        ));
    }
    Ok(number)
}

fn validate_dimension(value: i32, allow_zero: bool, label: &str) -> Result<(), String> {
    if value < 0 || (!allow_zero && value == 0) || value > MAX_DIMENSION {
        return Err(format!(
            "{label} must be {} and at most {MAX_DIMENSION}",
            if allow_zero {
                "non-negative"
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
        "ring" => "progressring",
        "html" => "htmlview",
        other => other,
    };
    let valid = [
        "text",
        "button",
        "edit",
        "checkbox",
        "toggle",
        "sidebar",
        "radiobutton",
        "listbox",
        "listview",
        "picture",
        "progress",
        "progressring",
        "htmlview",
        "slider",
        "splitter",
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
        "checkbox" | "toggle" | "radiobutton" => (180, 32),
        "sidebar" => (64, 320),
        "listbox" | "dropdownlist" | "combobox" => (180, 100),
        "listview" => (300, 160),
        "picture" => (120, 90),
        "progress" | "slider" => (180, 28),
        "progressring" => (200, 200),
        "htmlview" => (420, 320),
        "splitter" => (10, 10),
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
        "mouseover",
        "mouseleave",
        "link",
        "close",
        "size",
    ];
    if valid.contains(&event.as_str()) {
        Ok(event)
    } else {
        Err(format!("unsupported event `{event}`"))
    }
}

/// The window events, plus the ones only a panel with `drag-strip` sends.
fn normalize_panel_event(event: &str) -> Result<String, String> {
    match event.to_ascii_lowercase().as_str() {
        event @ ("activate" | "move" | "doubleclick") => Ok(event.to_string()),
        event => normalize_window_event(event),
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

/// Removes `/* ... */` comments, which may span lines; `in_block` carries the
/// state to the next line. Text inside double quotes is left alone.
fn strip_block_comments(line: &str, in_block: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if *in_block {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                *in_block = false;
            }
            continue;
        }
        if quoted {
            if c == '\\' {
                out.push(c);
                if let Some(n) = chars.next() {
                    out.push(n);
                }
                continue;
            }
            quoted = c != '"';
        } else if c == '"' {
            quoted = true;
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            *in_block = true;
            continue;
        }
        out.push(c);
    }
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

    const SAMPLE: &str = r#"arkui 2
designer {
  grid-step: 20
}
window {
  title: "Settings"
  width: 480
  height: 320
  theme: blue
  on.close: OnClose
}
grid root {
  rows: 2
  columns: 2
  gap: 12
  padding: 10
  stack vertical form {
    row: 0
    column: 0
    spacing: 8
    class: card
    control button save {
      text: "Save"
      width: fill
      height: auto
      class: primary
      on.click: SaveSettings
    }
    control edit search {
      text: ""
      width: fill
      height: 32
    }
  }
}
"#;

    #[test]
    fn parses_nested_layouts_and_round_trips_without_coordinates() {
        let document = Document::parse(SAMPLE).unwrap();
        assert_eq!(document.designer.grid_step, 20);
        assert_eq!(document.root.children.len(), 1);
        let text = document.to_text().unwrap();
        assert!(!text.contains("x:"));
        assert!(!text.contains("y:"));
        assert_eq!(Document::parse(&text).unwrap(), document);
    }

    #[test]
    fn padding_and_margin_shorthands_round_trip() {
        let source = SAMPLE
            .replace("  padding: 10", "  padding: 4 12")
            .replace(
                "      height: 32",
                "      height: 32\n      margin: 2 8 4 6",
            );
        let document = Document::parse(&source).unwrap();
        assert_eq!(
            document.root.padding,
            Insets {
                top: 4,
                right: 12,
                bottom: 4,
                left: 12
            }
        );
        let Node::Container(form) = &document.root.children[0] else {
            panic!("expected form stack");
        };
        let search = form
            .children
            .iter()
            .find_map(|node| match node {
                Node::Control(control) if control.id == "search" => Some(control),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            search.margin,
            Insets {
                top: 2,
                right: 8,
                bottom: 4,
                left: 6
            }
        );
        let text = document.to_text().unwrap();
        assert!(text.contains("padding: 4 12"));
        assert!(text.contains("margin: 2 8 4 6"));
        assert_eq!(Document::parse(&text).unwrap(), document);
    }

    #[test]
    fn minimum_window_sizes_and_percentage_sizes_round_trip() {
        let source = SAMPLE
            .replace(
                "  height: 320",
                "  height: 320\n  min-width: 320\n  min-height: 240",
            )
            .replace("width: fill", "width: 60%");
        let document = Document::parse(&source).unwrap();
        assert_eq!(document.window.min_width, Some(320));
        assert_eq!(document.window.min_height, Some(240));
        let Node::Container(form) = &document.root.children[0] else {
            panic!("expected form stack");
        };
        let Node::Control(save) = &form.children[0] else {
            panic!("expected save control");
        };
        assert_eq!(save.width, SizeSpec::Percent(60));
        let serialized = document.to_text().unwrap();
        assert!(serialized.contains("min-width: 320"));
        assert!(serialized.contains("width: 60%"));
        assert_eq!(Document::parse(&serialized).unwrap(), document);
    }

    #[test]
    fn a_window_can_start_hidden() {
        let source = "arkui 2\nwindow {\n  width: 400\n  height: 300\n  visible: false\n}\n\
            grid root {\n rows: 1\n columns: 1\n}\n";
        let document = Document::parse(source).unwrap();
        assert!(document.window.hidden);
        let text = document.to_text().unwrap();
        assert!(text.contains("visible: false"));
        assert_eq!(Document::parse(&text).unwrap(), document);
    }

    #[test]
    fn a_splitter_shares_its_neighbours_space() {
        let source = "arkui 3\nwindow {\n  width: 1000\n  height: 400\n  maximized: true\n}\n\
            grid root {\n rows: 1\n columns: 1\n padding: 0\n\
            stack horizontal main {\n width: fill\n height: fill\n padding: 0\n spacing: 0\n\
            stack vertical a {\n width: 300\n height: fill\n }\n\
            control splitter bar {\n min-after: 200\n }\n\
            stack vertical b {\n width: fill\n height: fill\n }\n }\n}\n";
        let mut document = Document::parse(source).unwrap();
        assert!(document.window.maximized);
        assert!(!document.window.hidden);
        assert_eq!(Document::parse(&document.to_text().unwrap()).unwrap(), document);
        let widths = |document: &Document, w: i32| {
            let placed = document.arrange(w, 400).unwrap();
            ["a", "bar", "b"].map(|id| placed.iter().find(|p| p.id == id).unwrap().rect.width)
        };
        // Untouched, the declared sizes rule.
        assert_eq!(widths(&document, 1000), [300, 10, 690]);
        assert_eq!(document.split_value("bar", 1000, 400), Some(303));
        document.drag_split("BAR", 495, 0, 1000, 400);
        assert_eq!(widths(&document, 1000), [495, 10, 495]);
        // The share survives a resize, and each side keeps its minimum.
        assert_eq!(widths(&document, 2010), [1000, 10, 1000]);
        document.drag_split("bar", 5000, 0, 1000, 400);
        assert_eq!(widths(&document, 1000), [790, 10, 200]);
        document.drag_split("bar", -50, 0, 1000, 400);
        assert_eq!(widths(&document, 1000), [100, 10, 890]);
        // Not enough room for both minimums: nothing negative, nothing panics.
        assert_eq!(widths(&document, 160), [100, 10, 50]);
        document.set_split("missing", 500);
        let two = source.replace("stack vertical b {", "control splitter other {\n }\nstack vertical b {");
        assert!(Document::parse(&two).unwrap_err().contains("more than one splitter"));
    }

    #[test]
    fn window_caption_false_round_trips() {
        let mut document = Document::default();
        assert!(document.window.caption);
        document.window.caption = false;
        let text = document.to_text().unwrap();
        assert!(text.contains("caption: false"));
        let parsed = Document::parse(&text).unwrap();
        assert!(!parsed.window.caption);
        assert_eq!(parsed, document);
    }

    #[test]
    fn percentage_sizes_use_the_available_parent_extent() {
        let mut document = Document::default();
        let Node::Container(content) = &mut document.root.children[0] else {
            panic!("expected content stack");
        };
        let mut control = Control::new("button", "half").unwrap();
        control.width = SizeSpec::Percent(50);
        control.height = SizeSpec::Percent(25);
        content.children.push(Node::Control(control));

        let placed = document.arrange(640, 420).unwrap();
        let half = placed.iter().find(|item| item.id == "half").unwrap();
        assert_eq!(half.rect.width, 304);
        assert_eq!(half.rect.height, 97);
    }

    #[test]
    fn margins_spacing_padding_and_stack_alignment_affect_arranged_rectangles() {
        let mut document = Document::default();
        document.root.padding = Insets::ZERO;
        document.root.gap = 0;
        let Node::Container(content) = &mut document.root.children[0] else {
            panic!("expected content stack");
        };
        content.padding = Insets::ZERO;
        content.gap = 12;
        content.alignment = Alignment::Center;
        let mut first = Control::new("button", "first").unwrap();
        first.width = SizeSpec::Fixed(100);
        first.height = SizeSpec::Fixed(30);
        first.margin = Insets::uniform(10);
        let mut second = Control::new("button", "second").unwrap();
        second.width = SizeSpec::Fixed(100);
        second.height = SizeSpec::Fixed(30);
        content
            .children
            .extend([Node::Control(first), Node::Control(second)]);

        let placed = document.arrange(400, 300).unwrap();
        let first = placed.iter().find(|item| item.id == "first").unwrap();
        let second = placed.iter().find(|item| item.id == "second").unwrap();
        assert_eq!(first.rect.x, 150, "Center aligns the cross-axis");
        assert_eq!(first.rect.y, 10, "the first child includes its margin");
        assert_eq!(
            second.rect.y, 62,
            "margin and spacing both separate children"
        );
    }

    #[test]
    fn control_alignment_overrides_stack_alignment_without_moving_siblings() {
        let mut document = Document::default();
        document.root.padding = Insets::ZERO;
        document.root.gap = 0;
        let Node::Container(content) = &mut document.root.children[0] else {
            panic!("expected content stack");
        };
        content.padding = Insets::ZERO;
        content.gap = 0;
        let mut centered = Control::new("button", "centered").unwrap();
        centered.width = SizeSpec::Fixed(100);
        centered.height = SizeSpec::Fixed(30);
        centered.alignment = Some(Alignment::Center);
        let mut inherited = Control::new("button", "inherited").unwrap();
        inherited.width = SizeSpec::Fixed(80);
        inherited.height = SizeSpec::Fixed(30);
        content
            .children
            .extend([Node::Control(centered), Node::Control(inherited)]);

        let placed = document.arrange(400, 300).unwrap();
        let centered = placed.iter().find(|item| item.id == "centered").unwrap();
        let inherited = placed.iter().find(|item| item.id == "inherited").unwrap();
        assert_eq!(centered.rect.x, 150);
        assert_eq!(
            inherited.rect.x, 0,
            "the sibling keeps the parent alignment"
        );
    }

    #[test]
    fn container_alignment_round_trips_in_arkui() {
        let source = "arkui 3\n\nwindow {\n  title: T\n  width: 300\n  height: 200\n}\n\n\
            grid root {\n  rows: 1\n  columns: 1\n  align: center\n  stack horizontal bar {\n    align: end\n  }\n}\n";
        let document = Document::parse(source).unwrap();
        let saved = document.to_text().unwrap();
        assert!(saved.contains("align: center") && saved.contains("align: end"));
        assert_eq!(Document::parse(&saved).unwrap(), document);
    }

    #[test]
    fn progress_ring_options_round_trip() {
        let source = "arkui 3\n\nwindow {\n  title: T\n  width: 300\n  height: 300\n}\n\n\
            grid root {\n  rows: 1\n  columns: 1\n  control ring timer {\n    text: \"14:04\"\n    \
            subtitle: \"CUSTOM 30M\"\n    countdown: true\n    subtitle-size: 11\n    value: 53\n    min: 0\n    max: 100\n    thickness: 10\n  }\n}\n";
        let document = Document::parse(source).unwrap();
        let saved = document.to_text().unwrap();
        assert!(saved.contains("control progressring timer"));
        assert!(saved.contains("countdown: \"true\""));
        assert_eq!(Document::parse(&saved).unwrap(), document);
        assert!(Document::parse(&source.replace("value: 53", "value: mucho")).is_err());
    }

    #[test]
    fn a_drag_panel_round_trips() {
        let text = "arkui 3\nwindow {\n  title: \"T\"\n}\ngrid root {\n  rows: 1\n  columns: 1\n}\npanel p {\n  width: 300\n  height: 200\n  drag-strip: 42\n  on.activate: A\n  on.move: M\n  on.doubleclick: D\n  stack vertical s {\n    control button b {\n      text: \"x\"\n      icon-size: fill\n      tooltip: \"Tip\"\n    }\n  }\n}\n";
        let doc = Document::parse(text).unwrap();
        assert_eq!(doc.panels[0].drag_strip, 42);
        assert_eq!(doc.panels[0].events.len(), 3);
        let out = doc.to_text().unwrap();
        for line in ["drag-strip: 42", "on.doubleclick: D", "icon-size: fill", "tooltip: \"Tip\""] {
            assert!(out.contains(line), "{line} missing in {out}");
        }
        assert_eq!(Document::parse(&out).unwrap().panels[0].events, doc.panels[0].events);
    }

    #[test]
    fn icon_size_and_align_survive_without_an_icon() {
        let mut document = Document::default();
        let Node::Container(content) = &mut document.root.children[0] else {
            panic!("expected content stack");
        };
        let mut control = Control::new("button", "plain").unwrap();
        control.icon_size = Some(28);
        control.icon_right = true;
        content.children.push(Node::Control(control));
        let saved = document.to_text().unwrap();
        assert_eq!(Document::parse(&saved).unwrap(), document);
    }

    /// The designer saves with `to_text`: every shipped `.arkui` must come back
    /// identical, or opening and saving a file silently changes the layout.
    #[test]
    fn every_shipped_arkui_survives_a_save() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut checked = 0;
        for dir in ["examples", "examples/demos", "tools", "tools/inspector", "crates/ark-ui/fixtures"] {
            let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("arkui") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                let Ok(document) = Document::parse(&source) else {
                    continue; // legacy syntax: not something the designer opens
                };
                let saved = document.to_text().unwrap();
                let reread = Document::parse(&saved)
                    .unwrap_or_else(|e| panic!("{}: saved text does not parse: {e}", path.display()));
                assert_eq!(reread, document, "{} changes when saved", path.display());
                checked += 1;
            }
        }
        assert!(checked >= 5, "only {checked} .arkui files checked");
    }

    #[test]
    fn control_alignment_round_trips_in_arkui() {
        let mut document = Document::default();
        let Node::Container(content) = &mut document.root.children[0] else {
            panic!("expected content stack");
        };
        let mut control = Control::new("button", "centered").unwrap();
        control.alignment = Some(Alignment::Center);
        content.children.push(Node::Control(control));

        let serialized = document.to_text().unwrap();
        assert!(serialized.contains("align: center"));
        assert_eq!(Document::parse(&serialized).unwrap(), document);
    }

    #[test]
    fn margin_properties_round_trip_for_controls_and_containers() {
        let mut document = Document::default();
        let Node::Container(content) = &mut document.root.children[0] else {
            panic!("expected content stack");
        };
        content.margin = Insets::uniform(6);
        let mut button = Control::new("button", "save").unwrap();
        button.margin = Insets::uniform(9);
        content.children.push(Node::Control(button));

        let serialized = document.to_text().unwrap();
        assert!(serialized.contains("margin: 6"));
        assert!(serialized.contains("margin: 9"));
        assert_eq!(Document::parse(&serialized).unwrap(), document);
    }

    #[test]
    fn grid_snap_metadata_is_independent_of_runtime_layout() {
        let mut document = Document::parse(SAMPLE).unwrap();
        let before = document.arrange(800, 600).unwrap();
        document.designer.grid_step = 10;
        let after = document.arrange(800, 600).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn layout_reflows_controls_when_the_window_changes() {
        let document = Document::parse(SAMPLE).unwrap();
        let small = document.arrange(480, 320).unwrap();
        let large = document.arrange(960, 640).unwrap();
        let small_save = small.iter().find(|item| item.id == "save").unwrap();
        let large_save = large.iter().find(|item| item.id == "save").unwrap();
        assert!(large_save.rect.width > small_save.rect.width);
    }

    #[test]
    fn a_fixed_height_survives_the_container_padding() {
        // 8 px of default padding on each side turned a 36 px row into a 20 px
        // content box, so a declared 32 px height was silently clamped to 20
        // (the "height is ignored inside a panel" report). An explicit size
        // now wins over the padding and the control is centered in the box.
        let document = Document::parse(
            r#"arkui 2
window {
  title: "rows"
  width: 400
  height: 300
  theme: dark
}
grid root {
  rows: 1
  columns: 1
  padding: 0
  stack horizontal row {
    width: fill
    height: 36
    control edit field {
      width: 200
      height: 32
    }
  }
}
"#,
        )
        .unwrap();
        let placed = document.arrange(400, 300).unwrap();
        let row = placed.iter().find(|item| item.id == "row").unwrap();
        let field = placed.iter().find(|item| item.id == "field").unwrap();
        assert_eq!(field.rect.height, 32);
        assert_eq!(field.rect.y, row.rect.y + 2);
        assert_eq!(field.rect.x, row.rect.x + 8);
    }

    #[test]
    fn a_padding_that_fits_still_insets_the_children() {
        // The rule must not disable padding when there is room: a 20 px
        // control in a 36 px row keeps the 8 px inset on each side.
        let document = Document::parse(
            r#"arkui 2
window {
  title: "rows"
  width: 400
  height: 300
  theme: dark
}
grid root {
  rows: 1
  columns: 1
  padding: 0
  stack horizontal row {
    width: fill
    height: 36
    control edit field {
      width: 200
      height: 20
    }
  }
}
"#,
        )
        .unwrap();
        let placed = document.arrange(400, 300).unwrap();
        let row = placed.iter().find(|item| item.id == "row").unwrap();
        let field = placed.iter().find(|item| item.id == "field").unwrap();
        assert_eq!(field.rect.height, 20);
        assert_eq!(field.rect.y, row.rect.y + 8);
    }

    #[test]
    fn lenient_parse_skips_unknown_properties_with_warnings() {
        let text = SAMPLE
            .replace("  gap: 12", "  mystery: 12")
            .replace("  title: \"Settings\"", "  title: \"Settings\"\n  colour: red");
        let (document, warnings) = Document::parse_lenient(&text).unwrap();
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].contains("unknown window property `colour`"));
        assert!(warnings[1].contains("unknown container property `mystery`"));
        assert_eq!(document.window.title, "Settings");
        assert!(Document::parse(&text).is_err());
    }

    #[test]
    fn block_comments_span_lines_and_respect_strings() {
        let text = SAMPLE.replace(
            "  title: \"Settings\"",
            "  /* a comment\n     over two lines */ title: \"Set /* not */ tings\" /* tail */",
        );
        let document = Document::parse(&text).unwrap();
        assert_eq!(document.window.title, "Set /* not */ tings");
    }

    #[test]
    fn rejects_unknown_properties_and_invalid_grid_placements() {
        let property = SAMPLE.replace("  gap: 12", "  mystery: 12");
        assert!(Document::parse(&property)
            .unwrap_err()
            .contains("unknown container property"));
        let outside = SAMPLE.replace("column: 0", "column: 3");
        assert!(Document::parse(&outside)
            .unwrap_err()
            .contains("outside its cells"));
    }

    #[test]
    fn rejects_overlapping_grid_cells_and_out_of_range_spans() {
        let overlapping = r#"arkui 2
window {
  title: "Grid"
  width: 200
  height: 120
  theme: dark
}
grid root {
  rows: 1
  columns: 1
  control button first {
    row: 0
    column: 0
  }
  control button second {
    row: 0
    column: 0
  }
}
"#;
        assert!(Document::parse(overlapping)
            .unwrap_err()
            .contains("overlapping"));

        let spanning = overlapping.replace(
            "column: 0\n  }\n  control button second",
            "column: 0\n    column-span: 2\n  }\n  control button second",
        );
        assert!(Document::parse(&spanning)
            .unwrap_err()
            .contains("outside its cells"));
    }

    #[test]
    fn auto_sized_stack_hugs_its_children() {
        // `width: auto` / `height: auto` on a stack is the "hug contents"
        // mode: two buttons give the stack the widest button and the sum of
        // their heights plus the spacing.
        let source = r#"arkui 3
window {
  title: "Hug"
  width: 800
  height: 600
}
grid root {
  rows: 1
  columns: 1
  padding: 0
  stack vertical box {
    width: hug
    height: hug
    padding: 0
    spacing: 4
    control button uno {
      width: 100
      height: 30
      text: "Uno"
    }
    control button dos {
      width: 120
      height: 30
      text: "Dos"
    }
  }
}
"#;
        let document = Document::parse(source).unwrap();
        let placed = document.arrange(800, 600).unwrap();
        let box_item = placed.iter().find(|item| item.id == "box").unwrap();
        assert_eq!(
            box_item.rect,
            Rect {
                x: 0,
                y: 0,
                width: 120,
                height: 64,
            },
            "the stack must hug its two buttons"
        );
    }

    #[test]
    fn migrates_v1_documents_to_a_coordinate_free_stack() {
        let old = r#"arkui 1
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
        let document = Document::parse(old).unwrap();
        let text = document.to_text().unwrap();
        assert!(text.starts_with("arkui 2"));
        assert!(!text.contains("x:"));
        assert!(!text.contains("y:"));
    }

    #[test]
    fn checked_in_demo_uses_the_v2_coordinate_free_format() {
        let document = Document::parse(include_str!("../../../examples/arkui_demo.arkui")).unwrap();
        let serialized = document.to_text().unwrap();
        assert!(!serialized.contains("x:"));
        assert!(!serialized.contains("y:"));
        assert!(serialized.contains("class: primary"));
    }

    const PANEL_SAMPLE: &str = r#"arkui 3
window {
  title: "Panels"
  width: 800
  height: 600
  theme: dark
}
grid root {
  rows: 1
  columns: 1
  control button open {
    text: "Open"
  }
}
panel new_book {
  width: 430
  height: 380
  position: center
  radius: 14
  dismiss: true
  visible: false
  follow-window: true
  class: dialog
  on.close: OnCancel
  stack vertical body {
    spacing: 8
    padding: 18
    control edit book_title {
      text: ""
      width: fill
      height: 34
      class: input
    }
    control button save {
      text: "Guardar"
      width: 112
      height: 34
      on.click: OnSave
    }
  }
}
"#;

    #[test]
    fn parses_and_round_trips_declarative_panels() {
        let document = Document::parse(PANEL_SAMPLE).unwrap();
        assert_eq!(document.version, 3);
        assert_eq!(document.panels.len(), 1);
        let panel = &document.panels[0];
        assert_eq!(panel.id, "new_book");
        assert_eq!(panel.position, PanelPosition::Center);
        assert_eq!(panel.radius, Some(14));
        assert!(panel.dismiss && !panel.visible && panel.follow_window);
        assert_eq!(panel.events.get("close").map(String::as_str), Some("OnCancel"));
        let serialized = document.to_text().unwrap();
        assert!(serialized.contains("panel new_book {"));
        assert_eq!(Document::parse(&serialized).unwrap(), document);
    }

    #[test]
    fn panel_layout_is_relative_and_never_serializes_coordinates() {
        let document = Document::parse(PANEL_SAMPLE).unwrap();
        let placed = document.arrange_panel("new_book").unwrap();
        let body = placed.iter().find(|item| item.id == "body").unwrap();
        assert_eq!((body.rect.x, body.rect.y), (0, 0));
        assert_eq!((body.rect.width, body.rect.height), (430, 380));
        let title = placed.iter().find(|item| item.id == "book_title").unwrap();
        assert!(title.rect.x >= 0 && title.rect.y >= 0);
        assert!(document.to_text().unwrap().lines().all(|line| {
            let line = line.trim();
            !line.starts_with("x:") && !line.starts_with("y:")
        }));
    }

    #[test]
    fn demo_19_declares_both_floating_panels_without_coordinates() {
        let source = include_str!("../fixtures/19_arkui_biblioteca.arkui");
        let document = Document::parse(source).unwrap();
        assert_eq!(document.version, 3);
        let ids: Vec<_> = document.panels.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["new_book", "summary"]);
        assert!(document.panels.iter().all(|p| !p.visible && p.dismiss));
        let serialized = document.to_text().unwrap();
        assert_eq!(Document::parse(&serialized).unwrap(), document);
        assert!(!serialized.lines().any(|line| line.trim().starts_with("x:")));
    }

    #[test]
    fn panel_ids_cannot_collide_and_v2_rejects_panels() {
        let colliding = PANEL_SAMPLE.replace("control button open", "control button save");
        assert!(Document::parse(&colliding)
            .unwrap_err()
            .contains("duplicate control id"));
        let old_header = PANEL_SAMPLE.replace("arkui 3", "arkui 2");
        assert!(Document::parse(&old_header)
            .unwrap_err()
            .contains("require the `arkui 3` header"));
    }

    /// Every shipped `.arkui` demo must parse, validate and lay out inside its
    /// declared window, and each declared panel inside its own size. This
    /// catches a stray `fill` or an oversized fixed height without opening the
    /// window: the alternative was a screenshot, which the sandbox blocks.
    #[test]
    fn shipped_demos_lay_out_inside_their_windows() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("demos");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            // The demos live outside the crate; skip when they are not there.
            return;
        };
        let mut checked = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("arkui") {
                continue;
            }
            let name = path.display();
            let text = std::fs::read_to_string(&path).unwrap();
            let document =
                Document::parse(&text).unwrap_or_else(|e| panic!("{name}: no parsea: {e}"));
            let (w, h) = (document.window.width, document.window.height);
            let placed = document
                .arrange(w, h)
                .unwrap_or_else(|e| panic!("{name}: no se puede acomodar: {e}"));
            for item in &placed {
                assert!(
                    item.rect.width > 0 && item.rect.height > 0,
                    "{name}: `{}` quedo sin tamano ({:?})",
                    item.id,
                    item.rect
                );
                assert!(
                    item.rect.x >= 0 && item.rect.y >= 0,
                    "{name}: `{}` empieza fuera del origen ({:?})",
                    item.id,
                    item.rect
                );
                assert!(
                    item.rect.x + item.rect.width <= w + 1,
                    "{name}: `{}` se sale por la derecha: {} + {} > {w}",
                    item.id,
                    item.rect.x,
                    item.rect.width
                );
                assert!(
                    item.rect.y + item.rect.height <= h + 1,
                    "{name}: `{}` se sale por abajo: {} + {} > {h}",
                    item.id,
                    item.rect.y,
                    item.rect.height
                );
            }
            for panel in &document.panels {
                let placed = document
                    .arrange_panel(&panel.id)
                    .unwrap_or_else(|e| panic!("{name}: panel `{}`: {e}", panel.id));
                for item in &placed {
                    assert!(
                        item.rect.width > 0 && item.rect.height > 0,
                        "{name}: panel `{}` control `{}` sin tamano ({:?})",
                        panel.id,
                        item.id,
                        item.rect
                    );
                    assert!(
                        item.rect.x >= 0 && item.rect.y >= 0,
                        "{name}: panel `{}` control `{}` fuera del origen ({:?})",
                        panel.id,
                        item.id,
                        item.rect
                    );
                    assert!(
                        item.rect.x + item.rect.width <= panel.width + 1,
                        "{name}: panel `{}` control `{}` se sale a lo ancho: {} + {} > {}",
                        panel.id,
                        item.id,
                        item.rect.x,
                        item.rect.width,
                        panel.width
                    );
                    assert!(
                        item.rect.y + item.rect.height <= panel.height + 1,
                        "{name}: panel `{}` control `{}` se sale a lo alto: {} + {} > {}",
                        panel.id,
                        item.id,
                        item.rect.y,
                        item.rect.height,
                        panel.height
                    );
                }
            }
            checked += 1;
        }
        assert!(checked >= 2, "se esperaban al menos 2 demos .arkui, se leyeron {checked}");
    }

    fn find_control<'a>(node: &'a Node, id: &str) -> Option<&'a Control> {
        match node {
            Node::Control(c) if c.id == id => Some(c),
            Node::Control(_) => None,
            Node::Container(container) => {
                container.children.iter().find_map(|child| find_control(child, id))
            }
        }
    }

    fn find_in<'a>(container: &'a Container, id: &str) -> Option<&'a Control> {
        container.children.iter().find_map(|child| find_control(child, id))
    }

    #[test]
    fn controls_accept_wrap_and_rows_and_round_trip() {
        let src = r#"arkui 3
window {
  title: "wrap"
  width: 420
  height: 320
}
grid root {
  rows: 1
  columns: 1
  stack vertical body {
    control text largo {
      text: "texto largo"
      width: fill
      height: 70
      wrap: true
    }
    control edit notas {
      text: "una\ndos"
      width: fill
      height: 130
      rows: 4
      wrap: false
      select-on-entry: true
      tab-on-enter: true
      tab-stop: false
    }
  }
}
"#;
        let doc = Document::parse(src).expect("parse");
        let text = doc.to_text().expect("to_text");
        let again = Document::parse(&text).expect("reparse");
        assert_eq!(doc, again, "wrap/rows no sobreviven al round-trip");

        let largo = find_in(&doc.root, "largo").expect("text control");
        assert_eq!(largo.wrap, Some(true));
        assert_eq!(largo.rows, None);
        let notas = find_in(&doc.root, "notas").expect("edit control");
        assert_eq!(notas.wrap, Some(false));
        assert_eq!(notas.rows, Some(4));
        assert_eq!(notas.select_on_entry, Some(true));
        assert_eq!(notas.tab_on_enter, Some(true));
        assert_eq!(notas.tab_stop, Some(false));

        let bad = src.replace("wrap: true", "wrap: quizas");
        assert!(Document::parse(&bad).is_err(), "wrap no valida su valor");

        let icon_src = r#"arkui 2
window {
  title: "icon"
  width: 320
  height: 200
}
grid root {
  rows: 1
  columns: 1
  control button abrir {
    text: "Abrir"
    icon: "icono_ark.png"
  }
}
"#;
        let icon_doc = Document::parse(icon_src).expect("icon parse");
        assert_eq!(
            find_in(&icon_doc.root, "abrir").and_then(|control| control.icon.as_deref()),
            Some("icono_ark.png")
        );
        let icon_text = icon_doc.to_text().expect("icon write");
        assert!(icon_text.contains("icon: \"icono_ark.png\""));
        assert_eq!(Document::parse(&icon_text).expect("icon reparse"), icon_doc);
    }
}
