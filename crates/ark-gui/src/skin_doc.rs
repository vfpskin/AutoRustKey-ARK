//! Editable `.arkskin` document model for the skin designer.
//!
//! Unlike [`crate::Skin`] (which is optimized for painting and discards
//! unknown declarations), this model keeps every rule and declaration so a
//! skin opened from disk can be edited and saved again without losing what the
//! runtime does not understand. Rules that are not modified are emitted
//! byte-for-byte from their original text, comments included.

use crate::{parse_color, Skin};

/// A target selector split into the parts the runtime understands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectorParts {
    pub type_name: Option<String>,
    pub id: Option<String>,
    pub class: Option<String>,
    /// One pseudo-state (`hover`, `pressed`, `checked`, `focus`).
    pub state: Option<String>,
    pub raw: String,
}

impl SelectorParts {
    pub fn parse(raw: &str) -> Self {
        let mut parts = SelectorParts {
            raw: raw.trim().to_string(),
            ..SelectorParts::default()
        };
        let mut rest = raw.trim();
        if let Some(index) = rest.find(':') {
            parts.state = Some(rest[index + 1..].trim().to_ascii_lowercase());
            rest = &rest[..index];
        }
        if let Some(index) = rest.find('#') {
            let after = &rest[index + 1..];
            let end = after
                .find(|c: char| c == '.' || c == ':' || c == '[')
                .unwrap_or(after.len());
            parts.id = Some(after[..end].trim().to_string());
            rest = &rest[..index];
        }
        if let Some(index) = rest.find('.') {
            let after = &rest[index + 1..];
            let end = after
                .find(|c: char| c == '#' || c == ':')
                .unwrap_or(after.len());
            parts.class = Some(after[..end].trim().to_string());
            rest = &rest[..index];
        }
        let type_name = rest.trim().to_ascii_lowercase();
        if !type_name.is_empty() {
            parts.type_name = Some(type_name);
        }
        parts
    }

    /// Canonical spelling used for comparisons and for newly written rules.
    pub fn canonical(&self) -> String {
        let mut out = self.type_name.clone().unwrap_or_default();
        if let Some(class) = &self.class {
            out.push('.');
            out.push_str(class);
        }
        if let Some(id) = &self.id {
            out.push('#');
            out.push_str(id);
        }
        if let Some(state) = &self.state {
            out.push(':');
            out.push_str(state);
        }
        if out.is_empty() {
            self.raw.trim().to_string()
        } else {
            out
        }
    }

    pub fn is_empty(&self) -> bool {
        self.type_name.is_none()
            && self.id.is_none()
            && self.class.is_none()
            && self.state.is_none()
    }
}

/// Builds a selector from its parts (`None` means "not present").
pub fn selector_for(
    type_name: Option<&str>,
    class: Option<&str>,
    id: Option<&str>,
    state: Option<&str>,
) -> String {
    SelectorParts {
        type_name: type_name.map(|value| value.to_ascii_lowercase()),
        class: class.map(str::to_string),
        id: id.map(str::to_string),
        state: state.map(|value| value.to_ascii_lowercase()),
        raw: String::new(),
    }
    .canonical()
}

/// One `name: value` declaration, kept in file order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub selector: SelectorParts,
    pub decls: Vec<Declaration>,
    /// Original text (selector through the closing brace / next block). Used
    /// verbatim while the rule is untouched.
    raw: String,
    dirty: bool,
}

impl Rule {
    pub fn property(&self, name: &str) -> Option<&str> {
        self.decls
            .iter()
            .rev()
            .find(|decl| decl.name.eq_ignore_ascii_case(name))
            .map(|decl| decl.value.as_str())
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
}

#[derive(Clone, Debug)]
enum Chunk {
    Raw(String),
    Rule(Rule),
}

/// A parsed skin document that can be edited and serialized again.
#[derive(Clone, Debug, Default)]
pub struct SkinDoc {
    chunks: Vec<Chunk>,
}

impl SkinDoc {
    pub fn parse(text: &str) -> SkinDoc {
        let mut chunks = Vec::new();
        let mut pos = 0usize;
        while pos < text.len() {
            let Some(start) = skip_trivia(text, pos) else {
                chunks.push(Chunk::Raw(text[pos..].to_string()));
                break;
            };
            if start > pos {
                chunks.push(Chunk::Raw(text[pos..start].to_string()));
            }
            let (rule, next) = parse_rule_at(text, start);
            chunks.push(Chunk::Rule(rule));
            pos = next.max(start + 1);
        }
        SkinDoc { chunks }
    }

    pub fn rules(&self) -> Vec<&Rule> {
        self.chunks
            .iter()
            .filter_map(|chunk| match chunk {
                Chunk::Rule(rule) => Some(rule),
                Chunk::Raw(_) => None,
            })
            .collect()
    }

    /// Last rule with this canonical selector (CSS: later rules win).
    pub fn find_rule(&self, selector: &str) -> Option<&Rule> {
        let wanted = SelectorParts::parse(selector).canonical();
        self.rules()
            .into_iter()
            .rev()
            .find(|rule| rule.selector.canonical().eq_ignore_ascii_case(&wanted))
    }

    pub fn property(&self, selector: &str, name: &str) -> Option<&str> {
        self.find_rule(selector)?.property(name)
    }

    /// Sets or removes a declaration. An empty rule is removed.
    pub fn set_property(&mut self, selector: &str, name: &str, value: Option<&str>) {
        let wanted = SelectorParts::parse(selector);
        let wanted_key = wanted.canonical();
        let mut found = None;
        for (index, chunk) in self.chunks.iter().enumerate().rev() {
            if let Chunk::Rule(rule) = chunk {
                if rule.selector.canonical().eq_ignore_ascii_case(&wanted_key) {
                    found = Some(index);
                    break;
                }
            }
        }
        if let Some(index) = found {
            let Chunk::Rule(rule) = &mut self.chunks[index] else {
                return;
            };
            rule.dirty = true;
            match value {
                Some(value) => {
                    if let Some(decl) = rule
                        .decls
                        .iter_mut()
                        .find(|decl| decl.name.eq_ignore_ascii_case(name))
                    {
                        decl.value = value.to_string();
                    } else {
                        rule.decls.push(Declaration {
                            name: name.to_string(),
                            value: value.to_string(),
                        });
                    }
                }
                None => {
                    rule.decls
                        .retain(|decl| !decl.name.eq_ignore_ascii_case(name));
                }
            }
            if rule.decls.is_empty() {
                self.chunks.remove(index);
            }
        } else if let Some(value) = value {
            if !self.chunks.is_empty() && !self.to_text().ends_with('\n') {
                self.chunks.push(Chunk::Raw("\n".to_string()));
            }
            self.chunks.push(Chunk::Rule(Rule {
                selector: wanted,
                decls: vec![Declaration {
                    name: name.to_string(),
                    value: value.to_string(),
                }],
                raw: String::new(),
                dirty: true,
            }));
        }
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for chunk in &self.chunks {
            match chunk {
                Chunk::Raw(text) => out.push_str(text),
                Chunk::Rule(rule) if rule.dirty => out.push_str(&format_rule(rule)),
                Chunk::Rule(rule) => out.push_str(&rule.raw),
            }
        }
        out
    }

    /// The same document as the runtime skin model, for applying to previews.
    pub fn to_skin(&self) -> Skin {
        Skin::parse(&self.to_text())
    }

    pub fn is_empty(&self) -> bool {
        self.rules().is_empty() && self.to_text().trim().is_empty()
    }
}

fn format_rule(rule: &Rule) -> String {
    let mut out = format!("{} {{\n", rule.selector.canonical());
    for decl in &rule.decls {
        out.push_str(&format!("    {}: {};\n", decl.name, decl.value));
    }
    out.push_str("}\n");
    out
}

/// First character of the next rule, skipping whitespace and block comments.
fn skip_trivia(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    loop {
        while i < bytes.len() && (bytes[i] as char).is_whitespace() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            match text[i + 2..].find("*/") {
                Some(end) => i = i + 2 + end + 2,
                None => return None,
            }
            continue;
        }
        return (i < bytes.len()).then_some(i);
    }
}

fn parse_rule_at(text: &str, start: usize) -> (Rule, usize) {
    let bytes = text.as_bytes();
    if bytes.get(start) == Some(&b'[') {
        return parse_legacy_rule(text, start);
    }
    let Some(open_rel) = text[start..].find('{') else {
        return (
            Rule {
                selector: SelectorParts::default(),
                decls: Vec::new(),
                raw: text[start..].to_string(),
                dirty: false,
            },
            text.len(),
        );
    };
    let open = start + open_rel;
    let selector_raw = text[start..open].trim();
    let selector = SelectorParts::parse(selector_raw);
    let close = find_block_end(text, open).unwrap_or_else(|| {
        // Unterminated block: keep the rest verbatim.
        text.len().saturating_sub(1)
    });
    let raw = text[start..=close.min(text.len().saturating_sub(1))].to_string();
    let decls = parse_declarations(&text[open + 1..close.min(text.len())]);
    (
        Rule {
            selector,
            decls,
            raw,
            dirty: false,
        },
        (close + 1).min(text.len()),
    )
}

fn parse_legacy_rule(text: &str, start: usize) -> (Rule, usize) {
    let close = text[start..]
        .find(']')
        .map(|offset| start + offset)
        .unwrap_or(text.len());
    let selector_raw = text[(start + 1).min(close)..close].trim();
    let selector = SelectorParts::parse(selector_raw);
    let content_start = (close + 1).min(text.len());
    let next = find_legacy_next(text, content_start).unwrap_or(text.len());
    let decls = parse_declarations(&text[content_start..next]);
    let raw = text[start..next].to_string();
    (
        Rule {
            selector,
            decls,
            raw,
            dirty: false,
        },
        next,
    )
}

fn find_legacy_next(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            match text[i + 2..].find("*/") {
                Some(end) => {
                    i = i + 2 + end + 2;
                    continue;
                }
                None => return None,
            }
        }
        if bytes[i] == b'[' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_block_end(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut i = open;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let end = text[i + 2..].find("*/")?;
            i = i + 2 + end + 2;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_declarations(content: &str) -> Vec<Declaration> {
    let cleaned = strip_comments(content);
    let mut decls = Vec::new();
    for statement in split_statements(&cleaned) {
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        let Some(colon) = find_top_level(statement, b':') else {
            continue;
        };
        let name = statement[..colon].trim();
        let value = statement[colon + 1..].trim();
        if name.is_empty() || value.is_empty() {
            continue;
        }
        decls.push(Declaration {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
    decls
}

fn strip_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        let ch = text[i..].chars().next().unwrap_or('\u{FFFD}');
        if let Some(q) = quote {
            out.push(ch);
            if b == b'\\' && i + 1 < bytes.len() {
                let next = text[i + 1..].chars().next().unwrap_or('\u{FFFD}');
                out.push(next);
                i += 1 + next.len_utf8();
                continue;
            }
            if b == q {
                quote = None;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            if let Some(end) = text[i + 2..].find("*/") {
                i = i + 2 + end + 2;
                out.push(' ');
                continue;
            }
            break;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn split_top_level(text: &str, separator: u8) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            _ if b == separator => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&text[start..]);
    parts
}

/// Declarations may be separated by `;` (CSS) or by newlines (legacy
/// `[selector]` blocks); both forms appear in real skins.
fn split_statements(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b';' | b'\n' => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&text[start..]);
    parts
}

fn find_top_level(text: &str, needle: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

// ---------------------------------------------------------------------------
// Colour / background helpers shared by the editor
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundValue {
    Solid(u32),
    Gradient(u32, u32),
}

/// Parses a skin `background` value (a colour or a two-stop vertical gradient).
pub fn parse_background(value: &str) -> Option<BackgroundValue> {
    let value = value.trim();
    if let Some(inner) = value
        .strip_prefix("linear-gradient(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let stops: Vec<&str> = split_top_level(inner, b',').into_iter().collect();
        if stops.len() >= 2 {
            let first = parse_color(stops[0].trim())?;
            let last = parse_color(stops[stops.len() - 1].trim())?;
            return Some(BackgroundValue::Gradient(first, last));
        }
        return None;
    }
    parse_color(value).map(BackgroundValue::Solid)
}

/// Emits `#RRGGBB` for opaque colours and `#AARRGGBB` when the alpha matters.
pub fn color_css(color: u32) -> String {
    let alpha = (color >> 24) & 0xFF;
    if alpha == 0xFF {
        format!("#{:06X}", color & 0x00FF_FFFF)
    } else {
        format!("#{:08X}", color)
    }
}

pub fn background_css(value: BackgroundValue) -> String {
    match value {
        BackgroundValue::Solid(color) => color_css(color),
        BackgroundValue::Gradient(top, bottom) => {
            format!(
                "linear-gradient({}, {})",
                color_css(top),
                color_css(bottom)
            )
        }
    }
}

pub fn rgba_channels(color: u32) -> (u8, u8, u8, u8) {
    (
        ((color >> 16) & 0xFF) as u8,
        ((color >> 8) & 0xFF) as u8,
        (color & 0xFF) as u8,
        ((color >> 24) & 0xFF) as u8,
    )
}

pub fn rgba_color(r: u8, g: u8, b: u8, a: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: [&str; 9] = [
        include_str!("../fixtures/estilo.arkskin"),
        include_str!("../fixtures/estilo-claro.arkskin"),
        include_str!("../fixtures/estilo-neon.arkskin"),
        include_str!("../fixtures/estilo-oceano.arkskin"),
        include_str!("../fixtures/estilo-atardecer.arkskin"),
        include_str!("../fixtures/estilo-Bosque.arkskin"),
        include_str!("../fixtures/estilo-Caramelo.arkskin"),
        include_str!("../fixtures/estilo-Terminal.arkskin"),
        include_str!("../fixtures/estilo-Oceano_2.arkskin"),
    ];

    #[test]
    fn roundtrips_every_shipped_skin_byte_for_byte() {
        for text in SHIPPED {
            let doc = SkinDoc::parse(text);
            assert_eq!(doc.to_text(), text, "roundtrip changed a shipped skin");
            assert!(!doc.rules().is_empty());
        }
    }

    #[test]
    fn editing_one_rule_keeps_unknown_properties_and_untouched_text() {
        let text = "/* header */\nbutton {\n  background: #111111;\n  \
                    custom-thing: keep-me;\n}\n\nbutton.primary { color: #FFFFFF; }\n";
        let mut doc = SkinDoc::parse(text);
        doc.set_property("button.primary:hover", "background", Some("#123456"));
        assert!(doc.to_text().contains("custom-thing: keep-me;"));
        assert!(doc.to_text().contains("button.primary:hover {"));
        assert!(doc.to_text().contains("background: #123456;"));
        assert!(doc.to_text().starts_with("/* header */\n"));
        assert!(doc.to_text().contains("button.primary { color: #FFFFFF; }"));
    }

    #[test]
    fn removing_the_last_property_removes_the_rule() {
        let mut doc = SkinDoc::parse("button { color: #FFFFFF; }\n");
        doc.set_property("button", "color", None);
        assert!(doc.rules().is_empty());
        assert!(doc.to_text().trim().is_empty());
    }

    #[test]
    fn legacy_bracket_blocks_still_parse_and_roundtrip() {
        let text = "[button]\nbackground: #101010\ncolor: #EEEEEE\n\n[button:hover]\ncolor: #FFFFFF\n";
        let doc = SkinDoc::parse(text);
        assert_eq!(doc.to_text(), text);
        assert_eq!(doc.rules().len(), 2);
        assert_eq!(doc.property("button", "color"), Some("#EEEEEE"));
    }

    #[test]
    fn selectors_are_canonicalized() {
        assert_eq!(
            selector_for(Some("button"), Some("primary"), None, Some("hover")),
            "button.primary:hover"
        );
        assert_eq!(selector_for(None, Some("card"), None, None), ".card");
        assert_eq!(selector_for(Some("window"), None, None, None), "window");
        assert_eq!(
            SelectorParts::parse("button.primary:hover").canonical(),
            "button.primary:hover"
        );
    }

    #[test]
    fn background_values_roundtrip() {
        let solid = parse_background("#89B4FA").unwrap();
        assert_eq!(solid, BackgroundValue::Solid(0xFF89B4FA));
        assert_eq!(background_css(solid), "#89B4FA");
        let gradient = parse_background("linear-gradient(#000000, #FFFFFF)").unwrap();
        assert_eq!(
            gradient,
            BackgroundValue::Gradient(0xFF000000, 0xFFFFFFFF)
        );
        assert_eq!(
            background_css(gradient),
            "linear-gradient(#000000, #FFFFFF)"
        );
        assert_eq!(color_css(0x80112233), "#80112233");
        assert_eq!(rgba_channels(0x80112233), (0x11, 0x22, 0x33, 0x80));
        assert_eq!(rgba_color(0x11, 0x22, 0x33, 0x80), 0x80112233);
    }
}
