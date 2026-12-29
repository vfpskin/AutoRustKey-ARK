//! `HtmlView`: lector de HTML + CSS propio, sin navegador.
//!
//! `layout` convierte el HTML en una lista de dibujos con coordenadas
//! ([`Doc`]); `paint` la pasa a GDI+ y `pdf::write` a un archivo PDF. Es un
//! subconjunto pensado para informes: bloques, texto, tablas, listas,
//! imágenes y filas `display: flex`. No hay JavaScript, `position`, `float`,
//! `rowspan` ni esquinas redondeadas.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ark_win::gdiplus::{Font, FontFamily, Graphics, Image};

// ---------------------------------------------------------------------------
// Resultado del diseño
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    Screen,
    Print,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Sans,
    Serif,
    Mono,
}

impl Family {
    pub fn face(self) -> &'static str {
        match self {
            Family::Sans => "Arial",
            Family::Serif => "Times New Roman",
            Family::Mono => "Courier New",
        }
    }

    /// Ascendente y descendente de la fuente, en fracción del tamaño.
    fn metrics(self) -> (f32, f32) {
        match self {
            Family::Sans => (0.905, 0.212),
            Family::Serif => (0.891, 0.216),
            Family::Mono => (0.833, 0.300),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub family: Family,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug)]
pub enum Op {
    Rect { x: f32, y: f32, w: f32, h: f32, color: u32, radius: f32 },
    /// `y` es la línea de base.
    Text { x: f32, y: f32, w: f32, face: Face, color: u32, underline: bool, text: String },
    Image { x: f32, y: f32, w: f32, h: f32, src: String },
}

impl Op {
    /// Borde de arriba y de abajo.
    pub fn span(&self) -> (f32, f32) {
        match self {
            Op::Rect { y, h, .. } | Op::Image { y, h, .. } => (*y, y + h),
            Op::Text { y, face, .. } => {
                let (a, d) = face.family.metrics();
                (y - a * face.size, y + d * face.size)
            }
        }
    }
}

/// Encabezado de tabla que se repite en cada hoja.
#[derive(Clone, Debug)]
pub struct TableHead {
    pub ops: Range<usize>,
    pub y0: f32,
    pub y1: f32,
    pub table_end: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub background: Option<u32>,
    pub ops: Vec<Op>,
    /// Tramos verticales que no se cortan entre dos hojas (líneas y filas).
    pub atoms: Vec<(f32, f32)>,
    pub heads: Vec<TableHead>,
    /// `id` → tramo vertical, para `ScrollTo`.
    pub anchors: HashMap<String, (f32, f32)>,
    /// Versión de las imágenes con la que se diseñó.
    pub epoch: u32,
}

// ---------------------------------------------------------------------------
// HTML
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Node {
    /// Vacío en un nodo de texto.
    tag: String,
    text: String,
    attrs: Vec<(String, String)>,
    children: Vec<usize>,
    parent: usize,
}

impl Node {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "wbr"];
/// Espacio en blanco de HTML: el duro (`&nbsp;`) no corta la línea.
const WS: &[char] = &[' ', '\n', '\r', '\t'];

pub(crate) fn decode_entities(s: &str) -> String {
    const NAMED: &[(&str, char)] = &[
        ("nbsp", '\u{a0}'), ("amp", '&'), ("lt", '<'), ("gt", '>'), ("quot", '"'), ("apos", '\''),
        ("aacute", 'á'), ("eacute", 'é'), ("iacute", 'í'), ("oacute", 'ó'), ("uacute", 'ú'),
        ("Aacute", 'Á'), ("Eacute", 'É'), ("Iacute", 'Í'), ("Oacute", 'Ó'), ("Uacute", 'Ú'),
        ("ntilde", 'ñ'), ("Ntilde", 'Ñ'), ("uuml", 'ü'), ("Uuml", 'Ü'), ("deg", '°'), ("ordm", 'º'),
        ("ordf", 'ª'), ("iquest", '¿'), ("iexcl", '¡'), ("euro", '€'), ("copy", '©'), ("reg", '®'),
        ("middot", '·'), ("bull", '•'), ("ndash", '–'), ("mdash", '—'), ("hellip", '…'),
        ("laquo", '«'), ("raquo", '»'), ("times", '×'),
    ];
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let found = rest[1..].find(';').filter(|e| *e <= 10).and_then(|e| {
            let name = &rest[1..1 + e];
            let c = match name.strip_prefix('#') {
                Some(n) => match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                }
                .and_then(char::from_u32),
                None => NAMED.iter().find(|(n, _)| *n == name).map(|(_, c)| *c),
            };
            c.map(|c| (c, e + 2))
        });
        let (c, len) = found.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[len..];
    }
    out.push_str(rest);
    out
}

/// Posición de `needle` (ASCII) en `hay`, sin mirar mayúsculas.
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    hay.as_bytes().windows(needle.len()).position(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

pub(crate) fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let skip = |c: char| c.is_whitespace() || c == '/';
    let mut out = Vec::new();
    let mut rest = s.trim_start_matches(skip);
    while !rest.is_empty() {
        let end = rest.find(|c: char| skip(c) || c == '=').unwrap_or(rest.len());
        let name = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let mut value = String::new();
        if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            if let Some(q) = r.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let end = r[1..].find(q).map_or(r.len(), |e| e + 1);
                value = decode_entities(&r[1..end]);
                rest = r.get(end + 1..).unwrap_or("");
            } else {
                let end = r.find(char::is_whitespace).unwrap_or(r.len());
                value = decode_entities(&r[..end]);
                rest = &r[end..];
            }
        }
        if !name.is_empty() {
            out.push((name, value));
        }
        rest = rest.trim_start_matches(skip);
    }
    out
}

/// Etiquetas abiertas que `tag` cierra sola (`<td>` sin `</td>`, etc.), y las
/// que frenan la búsqueda.
fn auto_close(tag: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match tag {
        "td" | "th" => (&["td", "th"], &["tr", "table"]),
        "tr" => (&["tr"], &["table"]),
        "tbody" | "thead" | "tfoot" => (&["tbody", "thead", "tfoot"], &["table"]),
        "li" => (&["li"], &["ul", "ol"]),
        "p" | "div" | "table" | "ul" | "ol" | "hr" | "section" | "header" | "footer" | "h1" | "h2" | "h3" | "h4"
        | "h5" | "h6" => (&["p"], &["td", "th", "div", "body", "li"]),
        _ => (&[], &[]),
    }
}

fn add_node(nodes: &mut Vec<Node>, parent: usize, node: Node) -> usize {
    nodes.push(Node { parent, ..node });
    let id = nodes.len() - 1;
    nodes[parent].children.push(id);
    id
}

/// El nodo 0 es la raíz; un padre siempre está antes que sus hijos.
fn parse_html(src: &str) -> Vec<Node> {
    let mut nodes = vec![Node { tag: "#root".into(), ..Default::default() }];
    let mut open = vec![0usize];
    let mut rest = src.trim_start_matches('\u{feff}');
    while !rest.is_empty() {
        let top = open.last().copied().unwrap_or(0);
        let lt = rest.find('<').unwrap_or(rest.len());
        if lt > 0 {
            add_node(&mut nodes, top, Node { text: decode_entities(&rest[..lt]), ..Default::default() });
            rest = &rest[lt..];
            continue;
        }
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |e| &rest[e + 1..]);
            continue;
        }
        if let Some(r) = rest.strip_prefix("</") {
            let end = r.find('>').unwrap_or(r.len());
            let tag = r[..end].trim().to_ascii_lowercase();
            rest = r.get(end + 1..).unwrap_or("");
            if let Some(i) = open.iter().rposition(|&n| nodes[n].tag == tag).filter(|i| *i > 0) {
                open.truncate(i);
            }
            continue;
        }
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            // Un `<` suelto es texto.
            add_node(&mut nodes, top, Node { text: "<".into(), ..Default::default() });
            rest = &rest[1..];
            continue;
        }
        // Fin de la etiqueta, sin confundir un `>` entre comillas.
        let mut quote = None;
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c == '>' => {
                    end = i;
                    break;
                }
                None => {}
            }
        }
        let inner = &rest[1..end];
        rest = rest.get(end + 1..).unwrap_or("");
        let name_end = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
        let tag = inner[..name_end].to_ascii_lowercase();
        let attrs = parse_attrs(&inner[name_end..]);
        let (closes, stops) = auto_close(&tag);
        let hit = open.iter().rposition(|&n| {
            let t = nodes[n].tag.as_str();
            closes.contains(&t) || stops.contains(&t)
        });
        if let Some(i) = hit.filter(|i| closes.contains(&nodes[open[*i]].tag.as_str())) {
            open.truncate(i);
        }
        let top = open.last().copied().unwrap_or(0);
        let id = add_node(&mut nodes, top, Node { tag: tag.clone(), attrs, ..Default::default() });
        if matches!(tag.as_str(), "style" | "script" | "title" | "textarea") {
            let e = find_ci(rest, &format!("</{tag}")).unwrap_or(rest.len());
            let text = if tag == "title" { decode_entities(&rest[..e]) } else { rest[..e].to_string() };
            add_node(&mut nodes, id, Node { text, ..Default::default() });
            rest = rest[e..].find('>').map_or("", |g| &rest[e + g + 1..]);
        } else if !VOID.contains(&tag.as_str()) {
            open.push(id);
        }
    }
    nodes
}

// ---------------------------------------------------------------------------
// CSS
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct Compound {
    tag: String,
    id: String,
    classes: Vec<String>,
    pseudo: Vec<String>,
    /// `>`: el de la izquierda tiene que ser el padre directo.
    child: bool,
}

/// Propiedad, valor y si lleva `!important`.
type Decl = (String, String, bool);

#[derive(Debug)]
struct Rule {
    selector: Vec<Compound>,
    weight: (usize, usize, usize),
    decls: Arc<Vec<Decl>>,
}

fn parse_decls(s: &str) -> Vec<Decl> {
    s.split(';')
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            let v = v.trim();
            let important = find_ci(v, "!important");
            let value = v[..important.unwrap_or(v.len())].trim().to_string();
            Some((k.trim().to_ascii_lowercase(), value, important.is_some()))
        })
        .collect()
}

/// `None` si usa algo que no se entiende: la regla no se aplica.
fn parse_selector(s: &str) -> Option<Vec<Compound>> {
    let spaced = s.replace('>', " > ");
    let mut out: Vec<Compound> = Vec::new();
    let mut child = false;
    for part in spaced.split_whitespace() {
        if part == ">" {
            child = true;
            continue;
        }
        if part.contains(['+', '~', '[']) || part.contains("::") {
            return None;
        }
        let mut c = Compound { child, ..Default::default() };
        child = false;
        let mut rest = part;
        while !rest.is_empty() {
            let kind = rest.chars().next().filter(|c| ".#:".contains(*c));
            let body = if kind.is_some() { &rest[1..] } else { rest };
            let end = body.find(['.', '#', ':']).unwrap_or(body.len());
            let name = &body[..end];
            match kind {
                Some('.') => c.classes.push(name.to_string()),
                Some('#') => c.id = name.to_string(),
                Some(_) => c.pseudo.push(name.to_ascii_lowercase()),
                None if name == "*" => {}
                None => c.tag = name.to_ascii_lowercase(),
            }
            rest = &body[end..];
        }
        out.push(c);
    }
    (!out.is_empty()).then_some(out)
}

fn parse_css(src: &str, media: Media, rules: &mut Vec<Rule>) {
    let mut clean = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(i) = rest.find("/*") {
        clean.push_str(&rest[..i]);
        rest = rest[i..].find("*/").map_or("", |e| &rest[i + e + 2..]);
    }
    clean.push_str(rest);
    let mut rest = clean.as_str();
    while let Some(open) = rest.find('{') {
        let mut depth = 0;
        let close = rest[open..]
            .char_indices()
            .find(|&(_, c)| {
                depth += (c == '{') as i32 - (c == '}') as i32;
                depth == 0
            })
            .map_or(rest.len(), |(i, _)| open + i);
        let head = rest[..open].rsplit(';').next().unwrap_or("").trim();
        let body = &rest[open + 1..close];
        rest = rest.get(close + 1..).unwrap_or("");
        if let Some(at) = head.strip_prefix('@') {
            let at = at.to_ascii_lowercase();
            let wanted = if media == Media::Print { "print" } else { "screen" };
            if at.starts_with("media") && (at.contains(wanted) || at.contains("all")) {
                parse_css(body, media, rules);
            }
            continue;
        }
        let decls = Arc::new(parse_decls(body));
        for selector in head.split(',').filter_map(parse_selector) {
            let weight = selector.iter().fold((0, 0, 0), |w, c| {
                (
                    w.0 + !c.id.is_empty() as usize,
                    w.1 + c.classes.len() + c.pseudo.len(),
                    w.2 + !c.tag.is_empty() as usize,
                )
            });
            rules.push(Rule { selector, weight, decls: decls.clone() });
        }
    }
}

fn compound_matches(nodes: &[Node], id: usize, c: &Compound) -> bool {
    let n = &nodes[id];
    if !c.tag.is_empty() && c.tag != n.tag {
        return false;
    }
    if !c.id.is_empty() && n.attr("id") != Some(&c.id) {
        return false;
    }
    let class = n.attr("class").unwrap_or("");
    if !c.classes.iter().all(|k| class.split_whitespace().any(|h| h == k)) {
        return false;
    }
    if c.pseudo.is_empty() {
        return true;
    }
    let siblings: Vec<usize> =
        nodes[n.parent].children.iter().copied().filter(|s| !nodes[*s].tag.is_empty()).collect();
    let pos = siblings.iter().position(|s| *s == id).map_or(0, |p| p + 1);
    c.pseudo.iter().all(|p| match p.as_str() {
        "first-child" => pos == 1,
        "last-child" => pos == siblings.len(),
        "nth-child(even)" | "nth-child(2n)" => pos % 2 == 0,
        "nth-child(odd)" => pos % 2 == 1,
        _ => false,
    })
}

fn selector_matches(nodes: &[Node], id: usize, sel: &[Compound]) -> bool {
    let Some((last, before)) = sel.split_last() else { return true };
    if !compound_matches(nodes, id, last) {
        return false;
    }
    if before.is_empty() {
        return true;
    }
    let mut up = nodes[id].parent;
    while up != 0 {
        if selector_matches(nodes, up, before) {
            return true;
        }
        if last.child {
            return false;
        }
        up = nodes[up].parent;
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Len {
    Auto,
    Px(f32),
    Pct(f32),
}

impl Len {
    fn px(self, base: f32) -> f32 {
        match self {
            Len::Auto => 0.0,
            Len::Px(v) => v,
            Len::Pct(p) => base * p / 100.0,
        }
    }

    fn fixed(self, base: f32) -> Option<f32> {
        (self != Len::Auto).then(|| self.px(base))
    }
}

fn parse_len(s: &str, em: f32) -> Option<Len> {
    let s = s.trim().to_ascii_lowercase();
    if s == "auto" {
        return Some(Len::Auto);
    }
    let split = s.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(s.len());
    let n: f32 = s[..split].trim().parse().ok().filter(|n: &f32| n.is_finite())?;
    Some(Len::Px(match &s[split..] {
        "px" => n,
        "" if n == 0.0 => 0.0,
        "pt" => n * 96.0 / 72.0,
        "em" => n * em,
        "rem" => n * 16.0,
        "cm" => n * 96.0 / 2.54,
        "mm" => n * 96.0 / 25.4,
        "in" => n * 96.0,
        "%" => return Some(Len::Pct(n)),
        _ => return None,
    }))
}

fn parse_css_color(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("transparent") {
        return Some(0);
    }
    if s.starts_with('#') || s.contains('(') {
        return crate::parse_color(s);
    }
    crate::parse_named_color(s)
}

/// Separa por espacios sin partir `rgb(1, 2, 3)`.
fn words(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0;
    for c in s.chars() {
        depth += (c == '(') as i32 - (c == ')') as i32;
        if c.is_whitespace() && depth == 0 {
            out.push(String::new());
        } else if let Some(w) = out.last_mut() {
            w.push(c);
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Display {
    None,
    Inline,
    Block,
    Flex,
    Table,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Align {
    Start,
    Center,
    End,
    Between,
}

#[derive(Clone, Copy, Debug)]
enum LineHeight {
    Normal,
    Times(f32),
    Px(f32),
}

#[derive(Clone, Copy, Debug)]
struct Border {
    w: f32,
    color: Option<u32>,
    on: bool,
}

const NO_BORDER: Border = Border { w: 3.0, color: None, on: false };

/// Lados en orden arriba, derecha, abajo, izquierda.
#[derive(Clone, Debug)]
struct Style {
    // Heredados.
    color: u32,
    face: Face,
    underline: bool,
    nowrap: bool,
    align: Align,
    line: LineHeight,
    collapse: bool,
    list_style: bool,
    // Propios de cada elemento.
    valign: Align,
    display: Display,
    background: Option<u32>,
    /// `border-radius` del fondo.
    /// shortcut: un solo radio, y los bordes siguen rectos.
    radius: f32,
    margin: [Len; 4],
    padding: [Len; 4],
    border: [Border; 4],
    width: Len,
    max_width: Len,
    height: Len,
    border_box: bool,
    justify: Align,
    align_items: Align,
    grow: f32,
    gap: f32,
    avoid_break: bool,
}

impl Style {
    fn root() -> Self {
        Style {
            color: 0xFF00_0000,
            face: Face { family: Family::Serif, size: 16.0, bold: false, italic: false },
            underline: false,
            nowrap: false,
            align: Align::Start,
            line: LineHeight::Normal,
            collapse: false,
            list_style: true,
            valign: Align::Start,
            display: Display::Inline,
            background: None,
            radius: 0.0,
            margin: [Len::Px(0.0); 4],
            padding: [Len::Px(0.0); 4],
            border: [NO_BORDER; 4],
            width: Len::Auto,
            max_width: Len::Auto,
            height: Len::Auto,
            border_box: false,
            justify: Align::Start,
            align_items: Align::Start,
            grow: 0.0,
            gap: 0.0,
            avoid_break: false,
        }
    }

    /// Lo que hereda un hijo.
    fn child(&self) -> Self {
        Style {
            color: self.color,
            face: self.face,
            underline: self.underline,
            nowrap: self.nowrap,
            align: self.align,
            line: self.line,
            collapse: self.collapse,
            list_style: self.list_style,
            ..Style::root()
        }
    }

    fn bw(&self, side: usize) -> f32 {
        if self.border[side].on { self.border[side].w } else { 0.0 }
    }

    /// Borde + relleno de la izquierda y de la derecha.
    fn frame_x(&self, base: f32) -> (f32, f32) {
        (self.bw(3) + self.padding[3].px(base), self.bw(1) + self.padding[1].px(base))
    }

    /// Borde + relleno de arriba y de abajo (en CSS el % también va del ancho).
    fn frame_y(&self, base: f32) -> (f32, f32) {
        (self.bw(0) + self.padding[0].px(base), self.bw(2) + self.padding[2].px(base))
    }

    /// Alto de una línea por encima y por debajo de la línea de base.
    fn extent(&self) -> (f32, f32) {
        let size = self.face.size;
        let (a, d) = self.face.family.metrics();
        let total = match self.line {
            LineHeight::Normal => (a + d + 0.033) * size,
            LineHeight::Times(t) => t * size,
            LineHeight::Px(p) => p,
        };
        let half = (total - (a + d) * size) / 2.0;
        (a * size + half, d * size + half)
    }

    fn set_border(&mut self, sides: &[usize], value: &str) {
        let mut b = NO_BORDER;
        for w in words(value) {
            match w.to_ascii_lowercase().as_str() {
                "solid" | "dashed" | "dotted" | "double" => b.on = true,
                "none" | "hidden" => b.on = false,
                "thin" => b.w = 1.0,
                "medium" => b.w = 3.0,
                other => match parse_len(other, self.face.size) {
                    Some(Len::Px(v)) => b.w = v.max(0.0),
                    _ => b.color = parse_css_color(other),
                },
            }
        }
        for s in sides {
            self.border[*s] = b;
        }
    }

    fn set_font_size(&mut self, parent: f32, v: &str) {
        let px = match v.trim().to_ascii_lowercase().as_str() {
            "small" => Some(13.0),
            "medium" => Some(16.0),
            "large" => Some(18.0),
            "x-large" => Some(24.0),
            "smaller" => Some(parent * 0.83),
            "larger" => Some(parent * 1.2),
            other => parse_len(other, parent).and_then(|l| l.fixed(parent)),
        };
        if let Some(p) = px {
            self.face.size = p.clamp(1.0, 400.0);
        }
    }

    fn set(&mut self, key: &str, value: &str) {
        let em = self.face.size;
        let lower = value.trim().to_ascii_lowercase();
        let side = |k: &str| ["-top", "-right", "-bottom", "-left"].iter().position(|s| k.ends_with(s));
        let four = |v: &str| -> Option<[Len; 4]> {
            let l: Option<Vec<Len>> = words(v).iter().map(|w| parse_len(w, em)).collect();
            match *l?.as_slice() {
                [a] => Some([a; 4]),
                [a, b] => Some([a, b, a, b]),
                [a, b, c] => Some([a, b, c, b]),
                [a, b, c, d] => Some([a, b, c, d]),
                _ => None,
            }
        };
        let place = |v: &str| match v {
            "center" | "middle" | "space-around" | "space-evenly" => Align::Center,
            "right" | "end" | "flex-end" | "bottom" => Align::End,
            "space-between" => Align::Between,
            _ => Align::Start,
        };
        match key {
            "color" => self.color = parse_css_color(value).unwrap_or(self.color),
            "background" | "background-color" => {
                if let Some(c) = words(value).iter().find_map(|w| parse_css_color(w)) {
                    self.background = (c >> 24 != 0).then_some(c);
                } else if lower == "none" {
                    self.background = None;
                }
            }
            "font-family" => {
                let first = lower.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']);
                self.face.family = match first {
                    "serif" | "georgia" | "times" | "times new roman" | "cambria" => Family::Serif,
                    "monospace" | "courier" | "courier new" | "consolas" => Family::Mono,
                    _ => Family::Sans,
                };
            }
            "font-weight" => {
                self.face.bold =
                    matches!(lower.as_str(), "bold" | "bolder") || lower.parse::<i32>().is_ok_and(|n| n >= 600)
            }
            "font-style" => self.face.italic = lower == "italic" || lower == "oblique",
            "text-decoration" => self.underline = lower.contains("underline"),
            "white-space" => self.nowrap = lower == "nowrap",
            "text-align" => self.align = place(&lower),
            "vertical-align" => self.valign = place(&lower),
            "line-height" => {
                self.line = match (lower.parse::<f32>(), parse_len(&lower, em)) {
                    (Ok(n), _) => LineHeight::Times(n),
                    (_, Some(l)) if l != Len::Auto => LineHeight::Px(l.px(em)),
                    _ => LineHeight::Normal,
                }
            }
            "border-collapse" => self.collapse = lower == "collapse",
            "list-style" | "list-style-type" => self.list_style = !lower.contains("none"),
            "display" => {
                self.display = match lower.as_str() {
                    "none" => Display::None,
                    "flex" | "inline-flex" => Display::Flex,
                    "inline" | "inline-block" => Display::Inline,
                    "table" => Display::Table,
                    _ => Display::Block,
                }
            }
            "margin" => self.margin = four(value).unwrap_or(self.margin),
            "padding" => self.padding = four(value).unwrap_or(self.padding),
            "border" => self.set_border(&[0, 1, 2, 3], value),
            "border-top" | "border-right" | "border-bottom" | "border-left" => {
                self.set_border(&[side(key).unwrap_or(0)], value)
            }
            "border-radius" => {
                if let Some(Len::Px(r)) = words(value).first().and_then(|v| parse_len(v, em)) {
                    self.radius = r.max(0.0);
                }
            }
            "border-color" => {
                let c = parse_css_color(value);
                self.border.iter_mut().for_each(|b| b.color = c);
            }
            "border-width" => {
                if let Some(Len::Px(w)) = parse_len(value, em) {
                    self.border.iter_mut().for_each(|b| b.w = w.max(0.0));
                }
            }
            "border-style" => {
                let on = lower != "none" && lower != "hidden";
                self.border.iter_mut().for_each(|b| b.on = on);
            }
            "width" => self.width = parse_len(value, em).unwrap_or(self.width),
            "max-width" => self.max_width = parse_len(value, em).unwrap_or(Len::Auto),
            "height" | "min-height" => self.height = parse_len(value, em).unwrap_or(self.height),
            "box-sizing" => self.border_box = lower == "border-box",
            "justify-content" => self.justify = place(&lower),
            "align-items" => self.align_items = place(&lower),
            "flex" | "flex-grow" => {
                self.grow = words(&lower).first().and_then(|w| w.parse().ok()).unwrap_or(0.0)
            }
            "gap" => {
                if let Some(Len::Px(g)) = words(value).last().and_then(|w| parse_len(w, em)) {
                    self.gap = g;
                }
            }
            "break-inside" | "page-break-inside" => self.avoid_break = lower.starts_with("avoid"),
            _ => {
                if let (Some(s), Some(l)) = (side(key), parse_len(value, em)) {
                    if key.starts_with("margin") {
                        self.margin[s] = l;
                    } else if key.starts_with("padding") {
                        self.padding[s] = l;
                    }
                }
            }
        }
    }
}

/// Estilo de fábrica de cada etiqueta, escrito como CSS.
fn ua_style(tag: &str) -> &'static str {
    match tag {
        "head" | "style" | "script" | "title" | "meta" | "link" | "template" | "noscript" | "input" | "select"
        | "textarea" => "display:none",
        "html" | "div" | "section" | "header" | "footer" | "main" | "article" | "nav" | "aside" | "form"
        | "figure" | "address" | "fieldset" | "tr" | "thead" | "tbody" | "tfoot" | "caption" | "li" | "dt" | "dd" => {
            "display:block"
        }
        "body" => "display:block;margin:8px",
        "p" | "blockquote" | "pre" | "dl" => "display:block;margin:1em 0",
        "h1" => "display:block;font-size:2em;font-weight:bold;margin:.67em 0",
        "h2" => "display:block;font-size:1.5em;font-weight:bold;margin:.83em 0",
        "h3" => "display:block;font-size:1.17em;font-weight:bold;margin:1em 0",
        "h4" => "display:block;font-weight:bold;margin:1.33em 0",
        "h5" | "h6" => "display:block;font-size:.83em;font-weight:bold;margin:1.67em 0",
        "b" | "strong" => "font-weight:bold",
        "i" | "em" | "cite" => "font-style:italic",
        "u" | "ins" => "text-decoration:underline",
        "small" | "sub" | "sup" => "font-size:.83em",
        "a" => "color:#0000ee;text-decoration:underline",
        "code" | "kbd" | "samp" => "font-family:monospace",
        "center" => "display:block;text-align:center",
        "hr" => "display:block;margin:8px 0;border-top:1px solid #808080",
        "ul" | "ol" => "display:block;margin:1em 0;padding-left:40px",
        "table" => "display:table;text-align:left",
        "td" => "display:block;padding:1px;vertical-align:middle",
        "th" => "display:block;padding:1px;vertical-align:middle;text-align:center;font-weight:bold",
        _ => "",
    }
}

fn compute_style(nodes: &[Node], id: usize, parent: &Style, rules: &[Rule]) -> Style {
    let n = &nodes[id];
    let mut st = parent.child();
    if n.tag.is_empty() {
        return st;
    }
    let mut decls: Vec<Decl> = parse_decls(ua_style(&n.tag));
    for (attr, key) in [("width", "width"), ("height", "height"), ("align", "text-align"), ("bgcolor", "background")] {
        if let Some(v) = n.attr(attr) {
            let px = v.parse::<f32>().is_ok();
            decls.push((key.into(), if px { format!("{v}px") } else { v.to_string() }, false));
        }
    }
    for r in rules.iter().filter(|r| selector_matches(nodes, id, &r.selector)) {
        decls.extend(r.decls.iter().cloned());
    }
    if let Some(inline) = n.attr("style") {
        decls.extend(parse_decls(inline));
    }
    decls.sort_by_key(|d| d.2);
    // El tamaño de letra primero: los `em` de las demás dependen de él.
    for (_, v, _) in decls.iter().filter(|d| d.0 == "font-size") {
        st.set_font_size(parent.face.size, v);
    }
    for (k, v, _) in &decls {
        st.set(k, v);
    }
    // Fuera del flujo (un botón flotante, un sello): no se dibuja.
    let position = decls.iter().rfind(|d| d.0 == "position").map(|d| d.1.to_ascii_lowercase());
    if matches!(position.as_deref(), Some("fixed" | "absolute")) {
        st.display = Display::None;
    }
    st
}

// ---------------------------------------------------------------------------
// Medida del texto
// ---------------------------------------------------------------------------

#[link(name = "gdi32")]
extern "system" {
    fn GetCharWidth32W(hdc: ark_win::HDC, first: u32, last: u32, out: *mut i32) -> i32;
}

type FaceKey = (Family, bool, bool);

thread_local! {
    static WIDTHS: RefCell<HashMap<FaceKey, HashMap<char, f32>>> = RefCell::new(HashMap::new());
}

/// Anchos de `chars` a 1000 px por em, medidos por Windows una sola vez. Arial,
/// Times New Roman y Courier New miden igual que las fuentes base del PDF.
fn load_widths(key: FaceKey, chars: &str, into: &mut HashMap<char, f32>) {
    let face = ark_win::wide(key.0.face());
    unsafe {
        let dc = ark_win::CreateCompatibleDC(std::ptr::null_mut());
        let weight = if key.1 { 700 } else { 400 };
        let font = ark_win::CreateFontW(-1000, 0, 0, 0, weight, key.2 as u32, 0, 0, 1, 0, 0, 0, 0, face.as_ptr());
        let old = ark_win::SelectObject(dc, font);
        for c in chars.chars() {
            let mut w = 0i32;
            let ok = (c as u32) < 0x1_0000 && GetCharWidth32W(dc, c as u32, c as u32, &mut w) != 0;
            into.insert(c, if ok { w as f32 / 1000.0 } else { 1.0 });
        }
        ark_win::SelectObject(dc, old);
        ark_win::DeleteObject(font);
        ark_win::DeleteDC(dc);
    }
}

pub fn text_width(text: &str, face: Face) -> f32 {
    let key = (face.family, face.bold, face.italic);
    WIDTHS.with(|w| {
        let mut all = w.borrow_mut();
        let known = all.entry(key).or_default();
        let missing: String = text.chars().filter(|c| !known.contains_key(c)).collect();
        if !missing.is_empty() {
            load_widths(key, &missing, known);
        }
        text.chars().map(|c| known[&c]).sum::<f32>() * face.size
    })
}

// ---------------------------------------------------------------------------
// Imágenes
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum ImgState {
    Loading,
    Failed(Instant),
    Ready(Arc<Vec<u8>>, (u32, u32)),
}

/// Sube cuando termina de leerse una imagen: obliga a rehacer el diseño.
static EPOCH: AtomicU32 = AtomicU32::new(0);
const RETRY: Duration = Duration::from_secs(60);

fn images() -> std::sync::MutexGuard<'static, HashMap<String, ImgState>> {
    static IMAGES: OnceLock<Mutex<HashMap<String, ImgState>>> = OnceLock::new();
    IMAGES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

pub fn image_epoch() -> u32 {
    EPOCH.load(Ordering::SeqCst)
}

/// Bytes de un `src`: imagen incluida (`data:...;base64,`) o archivo.
fn read_source(src: &str) -> Option<Vec<u8>> {
    if src.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
        let (head, body) = src.split_once(',')?;
        return head.ends_with(";base64").then(|| base64(body))?;
    }
    std::fs::read(src.strip_prefix("file:///").unwrap_or(src)).ok()
}

/// Base64 común; ignora espacios y saltos de línea.
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()).take_while(|c| *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6 | v as u32) & 0xFFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Pide una imagen. Se lee en otro hilo: con el servidor apagado, una ruta
/// `\\servidor\...` tarda muchos segundos en fallar y trabaría la ventana.
fn request_image(src: &str, hwnd: usize) -> ImgState {
    let mut all = images();
    match all.get(src) {
        Some(ImgState::Failed(at)) if at.elapsed() > RETRY => {}
        Some(s) => return s.clone(),
        None => {}
    }
    all.insert(src.to_string(), ImgState::Loading);
    let key = src.to_string();
    std::thread::spawn(move || {
        let state = read_source(&key)
            .and_then(|b| Image::from_bytes(&b).and_then(|i| i.size()).map(|s| (b, s)))
            .filter(|(_, (w, h))| *w > 0 && *h > 0)
            .map_or_else(|| ImgState::Failed(Instant::now()), |(b, s)| ImgState::Ready(Arc::new(b), s));
        images().insert(key, state);
        EPOCH.fetch_add(1, Ordering::SeqCst);
        if hwnd != 0 {
            unsafe { ark_win::InvalidateRect(hwnd as ark_win::HWND, std::ptr::null(), 0) };
        }
    });
    ImgState::Loading
}

/// Espera a que se lean las imágenes de `html` (para el PDF), hasta `limit`.
pub fn wait_images(html: &str, limit: Duration) {
    let until = Instant::now() + limit;
    let nodes = parse_html(html);
    let srcs: Vec<&str> = nodes.iter().filter(|n| n.tag == "img").filter_map(|n| n.attr("src")).collect();
    while srcs.iter().any(|s| matches!(request_image(s, 0), ImgState::Loading)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn image_bytes(src: &str) -> Option<Arc<Vec<u8>>> {
    match images().get(src) {
        Some(ImgState::Ready(b, _)) => Some(b.clone()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Diseño
// ---------------------------------------------------------------------------

enum PieceKind {
    Word(String),
    Image(String, f32),
    Break,
}

/// Trozo de una línea: `w` es su ancho y `space`, el del espacio que lo separa
/// del anterior (0 si van pegados).
struct Piece {
    kind: PieceKind,
    w: f32,
    space: f32,
    style: Style,
}

/// `cols`: ancho mínimo y máximo de cada columna. `rows`: el `<tr>`, si es del
/// `<thead>` y sus celdas (nodo, columna, colspan).
struct Table {
    rows: Vec<(usize, bool, Vec<(usize, usize, usize)>)>,
    cols: Vec<(f32, f32)>,
    /// Entre celdas; negativo cuando comparten el borde.
    spacing: f32,
}

struct Layout {
    nodes: Vec<Node>,
    styles: Vec<Style>,
    doc: Doc,
    hwnd: usize,
}

/// Reparte `avail` entre columnas con ancho mínimo y máximo.
fn spread(cols: &[(f32, f32)], avail: f32) -> Vec<f32> {
    let min: f32 = cols.iter().map(|c| c.0).sum();
    let max: f32 = cols.iter().map(|c| c.1).sum();
    if avail >= max {
        let extra = avail - max;
        let n = cols.len() as f32;
        cols.iter().map(|c| c.1 + if max > 0.0 { extra * c.1 / max } else { extra / n }).collect()
    } else if avail > min {
        let t = (avail - min) / (max - min);
        cols.iter().map(|c| c.0 + (c.1 - c.0) * t).collect()
    } else {
        cols.iter().map(|c| c.0).collect()
    }
}

/// Diseña `html` a `width` px. `hwnd` (o 0) se repinta al llegar una imagen.
pub fn layout(html: &str, width: f32, media: Media, hwnd: usize) -> Doc {
    let epoch = image_epoch();
    let nodes = parse_html(html);
    let mut rules = Vec::new();
    let mut title = String::new();
    for n in &nodes {
        let text = || n.children.iter().map(|c| nodes[*c].text.as_str()).collect::<String>();
        match n.tag.as_str() {
            "style" => parse_css(&text(), media, &mut rules),
            "title" => title = text().trim().to_string(),
            _ => {}
        }
    }
    // Orden estable: a igual peso gana la última regla escrita.
    rules.sort_by_key(|r| r.weight);
    let mut styles = vec![Style { display: Display::Block, ..Style::root() }];
    for id in 1..nodes.len() {
        let style = compute_style(&nodes, id, &styles[nodes[id].parent], &rules);
        styles.push(style);
    }
    let background = (1..nodes.len())
        .filter(|i| matches!(nodes[*i].tag.as_str(), "html" | "body"))
        .find_map(|i| styles[i].background);
    let doc = Doc { title, width, background, epoch, ..Default::default() };
    let mut l = Layout { nodes, styles, doc, hwnd };
    l.doc.height = l.children(0, 0.0, 0.0, width);
    l.doc
}

impl Layout {
    fn is_inline(&self, id: usize) -> bool {
        self.nodes[id].tag.is_empty() || self.styles[id].display == Display::Inline
    }

    /// Hijos visibles, agrupados: los en línea que van seguidos forman un bloque.
    fn groups(&self, id: usize) -> Vec<Vec<usize>> {
        let mut out: Vec<Vec<usize>> = Vec::new();
        let mut open = false;
        for &c in &self.nodes[id].children {
            if self.styles[c].display == Display::None {
                continue;
            }
            let inline = self.is_inline(c);
            match out.last_mut() {
                Some(g) if inline && open => g.push(c),
                _ => out.push(vec![c]),
            }
            open = inline;
        }
        let blank = |c: &usize| self.nodes[*c].tag.is_empty() && self.nodes[*c].text.trim_matches(WS).is_empty();
        out.retain(|g| !g.iter().all(blank));
        out
    }

    fn pieces(&self, ids: &[usize], width: f32) -> Vec<Piece> {
        let mut out = Vec::new();
        self.collect_pieces(ids, width, &mut false, &mut out);
        out
    }

    fn collect_pieces(&self, ids: &[usize], width: f32, space: &mut bool, out: &mut Vec<Piece>) {
        for &id in ids {
            let n = &self.nodes[id];
            let st = &self.styles[id];
            if st.display == Display::None {
                continue;
            }
            let mut push = |kind: PieceKind, w: f32, space: bool| {
                let space = if space { text_width(" ", st.face) } else { 0.0 };
                out.push(Piece { kind, w, space, style: st.clone() });
            };
            if n.tag.is_empty() {
                let mut rest = n.text.as_str();
                while !rest.is_empty() {
                    let trimmed = rest.trim_start_matches(WS);
                    *space |= trimmed.len() != rest.len();
                    let end = trimmed.find(WS).unwrap_or(trimmed.len());
                    if end > 0 {
                        let word = &trimmed[..end];
                        push(PieceKind::Word(word.to_string()), text_width(word, st.face), *space);
                        *space = false;
                    }
                    rest = &trimmed[end..];
                }
            } else if n.tag == "br" {
                push(PieceKind::Break, 0.0, false);
                *space = false;
            } else if n.tag == "img" {
                let src = n.attr("src").unwrap_or("");
                if let ImgState::Ready(_, (iw, ih)) = request_image(src, self.hwnd) {
                    let (iw, ih) = (iw as f32, ih as f32);
                    let (mut w, mut h) = match (st.width.fixed(width), st.height) {
                        (Some(w), Len::Px(h)) => (w, h),
                        (Some(w), _) => (w, w * ih / iw),
                        (None, Len::Px(h)) => (h * iw / ih, h),
                        (None, _) => (iw, ih),
                    };
                    let max = st.max_width.fixed(width).unwrap_or(f32::MAX);
                    if w > max {
                        h *= max / w;
                        w = max;
                    }
                    push(PieceKind::Image(src.to_string(), h), w, *space);
                } else {
                    // Sin la imagen va su texto alternativo, como en un navegador.
                    for word in n.attr("alt").unwrap_or("").split_whitespace() {
                        push(PieceKind::Word(word.to_string()), text_width(word, st.face), *space);
                        *space = true;
                    }
                }
                *space = false;
            } else {
                self.collect_pieces(&n.children, width, space, out);
            }
        }
    }

    /// Ancho mínimo (la palabra más larga) y máximo (todo en una línea).
    fn inline_width(&self, ids: &[usize]) -> (f32, f32) {
        let (mut min, mut max, mut line, mut run) = (0f32, 0f32, 0f32, 0f32);
        let mut first = true;
        for p in self.pieces(ids, 0.0) {
            if matches!(p.kind, PieceKind::Break) {
                first = true;
                continue;
            }
            let cut = first || (p.space > 0.0 && !p.style.nowrap);
            line = if first { p.w } else { line + p.space + p.w };
            run = if cut { p.w } else { run + p.space + p.w };
            first = false;
            min = min.max(run);
            max = max.max(line);
        }
        (min, max)
    }

    /// Ancho mínimo y máximo de la caja completa, con márgenes.
    fn box_width(&self, id: usize) -> (f32, f32) {
        let st = &self.styles[id];
        let (l, r) = st.frame_x(0.0);
        let margin = st.margin[1].px(0.0) + st.margin[3].px(0.0);
        if let Len::Px(w) = st.width {
            let w = w + margin + if st.border_box { 0.0 } else { l + r };
            return (w, w);
        }
        let (mut min, mut max) = (0f32, 0f32);
        if st.display == Display::Table {
            let t = self.table(id);
            let gaps = t.gaps();
            min = t.cols.iter().map(|c| c.0).sum::<f32>() + gaps;
            max = t.cols.iter().map(|c| c.1).sum::<f32>() + gaps;
        } else {
            let groups = self.groups(id);
            if st.display == Display::Flex {
                min = st.gap * groups.len().saturating_sub(1) as f32;
                max = min;
            }
            for g in groups {
                let (a, b) = if self.is_inline(g[0]) { self.inline_width(&g) } else { self.box_width(g[0]) };
                if st.display == Display::Flex {
                    min += a;
                    max += b;
                } else {
                    min = min.max(a);
                    max = max.max(b);
                }
            }
        }
        (min + margin + l + r, max + margin + l + r)
    }

    /// Dibuja texto en línea; devuelve el alto.
    fn inline(&mut self, ids: &[usize], base: &Style, x: f32, y: f32, width: f32) -> f32 {
        let mut top = y;
        let mut line: Vec<(f32, Piece)> = Vec::new();
        let mut used = 0f32;
        for p in self.pieces(ids, width) {
            if matches!(p.kind, PieceKind::Break) {
                top += self.flush_line(&mut line, base, x, top, width, used);
                used = 0.0;
                continue;
            }
            if !line.is_empty() && !p.style.nowrap && p.space > 0.0 && used + p.space + p.w > width + 0.01 {
                top += self.flush_line(&mut line, base, x, top, width, used);
                used = 0.0;
            }
            let at = if line.is_empty() { 0.0 } else { used + p.space };
            used = at + p.w;
            line.push((at, p));
        }
        if !line.is_empty() {
            top += self.flush_line(&mut line, base, x, top, width, used);
        }
        top - y
    }

    fn flush_line(&mut self, line: &mut Vec<(f32, Piece)>, base: &Style, x: f32, y: f32, width: f32, used: f32) -> f32 {
        let (mut up, mut down) = base.extent();
        for (_, p) in line.iter() {
            let (a, d) = match p.kind {
                PieceKind::Image(_, h) => (h, 0.0),
                _ => p.style.extent(),
            };
            up = up.max(a);
            down = down.max(d);
        }
        let free = (width - used).max(0.0);
        let x = x + match base.align {
            Align::Center => free / 2.0,
            Align::End => free,
            _ => 0.0,
        };
        let baseline = y + up;
        let mut joinable = false;
        for (dx, p) in line.drain(..) {
            match p.kind {
                PieceKind::Word(text) => {
                    let st = &p.style;
                    // Las palabras seguidas del mismo estilo van en un solo texto.
                    if let Some(Op::Text { w, face, color, underline, text: prev, .. }) = self.doc.ops.last_mut() {
                        if joinable && *face == st.face && *color == st.color && *underline == st.underline {
                            if p.space > 0.0 {
                                prev.push(' ');
                            }
                            prev.push_str(&text);
                            *w += p.space + p.w;
                            continue;
                        }
                    }
                    self.doc.ops.push(Op::Text {
                        x: x + dx,
                        y: baseline,
                        w: p.w,
                        face: st.face,
                        color: st.color,
                        underline: st.underline,
                        text,
                    });
                    joinable = true;
                }
                PieceKind::Image(src, h) => {
                    self.doc.ops.push(Op::Image { x: x + dx, y: baseline - h, w: p.w, h, src });
                    joinable = false;
                }
                PieceKind::Break => {}
            }
        }
        self.doc.atoms.push((y, y + up + down));
        up + down
    }

    /// Contenido de un bloque; devuelve el alto.
    fn children(&mut self, id: usize, x: f32, y: f32, width: f32) -> f32 {
        let base = self.styles[id].clone();
        let mut top = y;
        let mut pending = 0f32;
        for g in self.groups(id) {
            if self.is_inline(g[0]) {
                top += pending;
                pending = 0.0;
                top += self.inline(&g, &base, x, top, width);
            } else {
                // Los márgenes de dos bloques seguidos no se suman.
                let m = self.styles[g[0]].margin;
                let mt = m[0].px(width);
                top += if mt < 0.0 { pending + mt } else { pending.max(mt) };
                top += self.block(g[0], x, top, width, None);
                pending = m[2].px(width);
            }
        }
        top + pending - y
    }

    /// Dibuja la caja de `id` con el borde de arriba en `y`; devuelve el alto
    /// sin márgenes. `outer` fija el ancho (los hijos de un flex).
    fn block(&mut self, id: usize, x: f32, y: f32, width: f32, outer: Option<f32>) -> f32 {
        let st = self.styles[id].clone();
        let (ml, mr) = (st.margin[3].px(width), st.margin[1].px(width));
        let (fl, fr) = st.frame_x(width);
        let (ft, fb) = st.frame_y(width);
        let avail = (width - ml - mr).max(0.0);
        let mut w = outer.unwrap_or_else(|| match st.width.fixed(width) {
            Some(w) if st.border_box || st.display == Display::Table => w,
            Some(w) => w + fl + fr,
            None if st.display == Display::Table => (self.box_width(id).1 - ml - mr).min(avail),
            None => avail,
        });
        if let Some(max) = st.max_width.fixed(width) {
            w = w.min(max);
        }
        let x = x + match (st.margin[3], st.margin[1]) {
            (Len::Auto, Len::Auto) => (avail - w).max(0.0) / 2.0,
            (Len::Auto, _) => (avail - w).max(0.0),
            _ => ml,
        };
        // El fondo va antes que el contenido, pero su alto se sabe al final.
        let first_op = self.doc.ops.len();
        let first_atom = self.doc.atoms.len();
        if let Some(color) = st.background {
            self.doc.ops.push(Op::Rect { x, y, w, h: 0.0, color, radius: st.radius });
        }
        let (ix, iy, iw) = (x + fl, y + ft, (w - fl - fr).max(0.0));
        let mut h = match st.display {
            Display::Flex => self.flex(id, ix, iy, iw),
            Display::Table => self.draw_table(id, ix, iy, iw),
            _ => self.children(id, ix, iy, iw),
        };
        if self.nodes[id].tag == "li" && st.list_style {
            self.list_marker(id, &st, ix, iy);
        }
        if let Len::Px(min) = st.height {
            h = h.max(if st.border_box { min - ft - fb } else { min });
        }
        let total = ft + h + fb;
        if st.background.is_some() {
            self.set_height(first_op, total);
        }
        self.borders(&st, x, y, w, total);
        if st.avoid_break {
            self.doc.atoms.truncate(first_atom);
            self.doc.atoms.push((y, y + total));
        }
        self.anchor(id, y, total);
        total
    }

    fn set_height(&mut self, op: usize, height: f32) {
        if let Some(Op::Rect { h, .. }) = self.doc.ops.get_mut(op) {
            *h = height;
        }
    }

    fn anchor(&mut self, id: usize, y: f32, h: f32) {
        if let Some(a) = self.nodes[id].attr("id") {
            self.doc.anchors.insert(a.to_string(), (y, y + h));
        }
    }

    fn borders(&mut self, st: &Style, x: f32, y: f32, w: f32, h: f32) {
        let sides = [
            (x, y, w, st.bw(0)),
            (x + w - st.bw(1), y, st.bw(1), h),
            (x, y + h - st.bw(2), w, st.bw(2)),
            (x, y, st.bw(3), h),
        ];
        for (i, (x, y, w, h)) in sides.into_iter().enumerate() {
            let color = st.border[i].color.unwrap_or(st.color);
            if st.bw(i) > 0.0 && color >> 24 != 0 {
                self.doc.ops.push(Op::Rect { x, y, w, h, color, radius: 0.0 });
            }
        }
    }

    fn list_marker(&mut self, id: usize, st: &Style, x: f32, y: f32) {
        let parent = &self.nodes[self.nodes[id].parent];
        let text = if parent.tag == "ol" {
            let before = parent.children.iter().take_while(|c| **c != id);
            format!("{}.", before.filter(|c| self.nodes[**c].tag == "li").count() + 1)
        } else {
            "•".to_string()
        };
        let w = text_width(&text, st.face);
        self.doc.ops.push(Op::Text {
            x: x - w - 6.0,
            y: y + st.extent().0,
            w,
            face: st.face,
            color: st.color,
            underline: false,
            text,
        });
    }

    /// `display: flex` en una sola fila.
    fn flex(&mut self, id: usize, x: f32, y: f32, width: f32) -> f32 {
        let st = self.styles[id].clone();
        let groups = self.groups(id);
        if groups.is_empty() {
            return 0.0;
        }
        let gaps = st.gap * (groups.len() - 1) as f32;
        let sizes: Vec<(f32, f32)> = groups
            .iter()
            .map(|g| match self.styles[g[0]].width {
                _ if self.is_inline(g[0]) => self.inline_width(g),
                Len::Pct(p) => (width * p / 100.0, width * p / 100.0),
                _ => self.box_width(g[0]),
            })
            .collect();
        let total = sizes.iter().map(|s| s.1).sum::<f32>() + gaps;
        let grow: f32 = groups.iter().map(|g| self.styles[g[0]].grow).sum();
        let widths: Vec<f32> = if total > width {
            spread(&sizes, width - gaps)
        } else {
            let share = if grow > 0.0 { (width - total) / grow } else { 0.0 };
            groups.iter().zip(&sizes).map(|(g, s)| s.1 + share * self.styles[g[0]].grow).collect()
        };
        let free = (width - gaps - widths.iter().sum::<f32>()).max(0.0);
        let (mut cx, between) = match st.justify {
            Align::Center => (x + free / 2.0, 0.0),
            Align::End => (x + free, 0.0),
            Align::Between if groups.len() > 1 => (x, free / (groups.len() - 1) as f32),
            _ => (x, 0.0),
        };
        let mut done = Vec::new();
        for (g, w) in groups.iter().zip(widths) {
            let (op0, atom0) = (self.doc.ops.len(), self.doc.atoms.len());
            let h = if self.is_inline(g[0]) {
                self.inline(g, &st, cx, y, w)
            } else {
                let m = self.styles[g[0]].margin;
                let (mt, mb) = (m[0].px(width), m[2].px(width));
                let outer = w - m[1].px(width) - m[3].px(width);
                mt + self.block(g[0], cx, y + mt, width, Some(outer)) + mb
            };
            done.push((op0..self.doc.ops.len(), atom0..self.doc.atoms.len(), h));
            cx += w + st.gap + between;
        }
        let height = done.iter().map(|d| d.2).fold(0.0, f32::max);
        for (ops, atoms, h) in done {
            self.align_down(ops, atoms, st.align_items, height - h);
        }
        height
    }

    /// Baja lo ya dibujado según su alineación dentro de `free` px sobrantes.
    fn align_down(&mut self, ops: Range<usize>, atoms: Range<usize>, align: Align, free: f32) {
        let dy = match align {
            Align::Center => free / 2.0,
            Align::End => free,
            _ => return,
        };
        for op in &mut self.doc.ops[ops] {
            match op {
                Op::Rect { y, .. } | Op::Text { y, .. } | Op::Image { y, .. } => *y += dy,
            }
        }
        for a in &mut self.doc.atoms[atoms] {
            *a = (a.0 + dy, a.1 + dy);
        }
    }

    fn table_rows(&self, id: usize, head: bool, out: &mut Vec<(usize, bool)>) {
        for &c in &self.nodes[id].children {
            if self.styles[c].display == Display::None {
                continue;
            }
            match self.nodes[c].tag.as_str() {
                "tr" => out.push((c, head)),
                "thead" => self.table_rows(c, true, out),
                "tbody" | "tfoot" => self.table_rows(c, false, out),
                _ => {}
            }
        }
    }

    fn table(&self, id: usize) -> Table {
        let mut list = Vec::new();
        self.table_rows(id, false, &mut list);
        let mut t = Table { rows: Vec::new(), cols: Vec::new(), spacing: 2.0 };
        for (tr, head) in list {
            let mut cells = Vec::new();
            let mut col = 0;
            for &c in &self.nodes[tr].children {
                if !matches!(self.nodes[c].tag.as_str(), "td" | "th") || self.styles[c].display == Display::None {
                    continue;
                }
                let span = self.nodes[c].attr("colspan").and_then(|s| s.trim().parse().ok());
                let span: usize = span.unwrap_or(1).clamp(1, 100);
                cells.push((c, col, span));
                col += span;
            }
            if t.cols.len() < col {
                t.cols.resize(col, (0.0, 0.0));
            }
            t.rows.push((tr, head, cells));
        }
        if self.styles[id].collapse {
            // Bordes compartidos: cada celda pisa el borde de la anterior.
            let first = t.rows.iter().flat_map(|r| r.2.first()).next();
            t.spacing = first.map_or(0.0, |c| -self.styles[c.0].bw(3));
        }
        // Primero las celdas de una columna; las que abarcan varias, después.
        for single in [true, false] {
            for &(cell, col, span) in t.rows.iter().flat_map(|r| &r.2).filter(|c| (c.2 == 1) == single) {
                let (min, max) = self.box_width(cell);
                let extra = t.spacing * (span - 1) as f32;
                let cols = &mut t.cols[col..col + span];
                let have = cols.iter().fold((extra, extra), |a, c| (a.0 + c.0, a.1 + c.1));
                let last = &mut cols[span - 1];
                last.0 += (min - have.0).max(0.0);
                last.1 = (last.1 + (max - have.1).max(0.0)).max(last.0);
            }
        }
        t
    }

    fn draw_table(&mut self, id: usize, x: f32, y: f32, width: f32) -> f32 {
        let t = self.table(id);
        if t.cols.is_empty() {
            return 0.0;
        }
        let mut sizes = t.cols.clone();
        for &(c, col, span) in t.rows.iter().flat_map(|r| &r.2) {
            if let (Len::Pct(p), 1) = (self.styles[c].width, span) {
                let w = (width * p / 100.0).max(sizes[col].0);
                sizes[col] = (w, w);
            }
        }
        let widths = spread(&sizes, width - t.gaps());
        let edge = t.spacing.max(0.0);
        // Borde izquierdo de cada columna, y uno de más al final.
        let mut left = vec![x + edge];
        for (i, w) in widths.iter().enumerate() {
            left.push(left[i] + w + t.spacing);
        }
        let mut top = y + edge;
        let mut head: Option<TableHead> = None;
        for (tr, is_head, cells) in &t.rows {
            let op0 = self.doc.ops.len();
            let section = self.nodes[*tr].parent;
            let section_bg = self.styles[section].background.filter(|_| section != id);
            let row_bg = self.styles[*tr].background.or(section_bg);
            if let Some(color) = row_bg {
                let w = left[t.cols.len()] - t.spacing - left[0];
                self.doc.ops.push(Op::Rect { x: left[0], y: top, w, h: 0.0, color, radius: 0.0 });
            }
            let mut boxes = Vec::new();
            for &(c, col, span) in cells {
                let st = self.styles[c].clone();
                let w = left[col + span] - t.spacing - left[col];
                let bg = self.doc.ops.len();
                if let Some(color) = st.background {
                    self.doc.ops.push(Op::Rect { x: left[col], y: top, w, h: 0.0, color, radius: st.radius });
                }
                let ((fl, fr), (ft, fb)) = (st.frame_x(width), st.frame_y(width));
                let (op1, atom1) = (self.doc.ops.len(), self.doc.atoms.len());
                // Una pizca de más: sin ella el redondeo parte la última palabra.
                let h = self.children(c, left[col] + fl, top + ft, (w - fl - fr + 0.05).max(0.0));
                let h = (h + ft + fb).max(st.height.px(0.0));
                boxes.push((st, left[col], w, bg, op1..self.doc.ops.len(), atom1..self.doc.atoms.len(), h));
            }
            let height = boxes.iter().map(|b| b.6).fold(self.styles[*tr].height.px(0.0), f32::max);
            for (st, bx, w, bg, ops, atoms, h) in boxes {
                self.align_down(ops, atoms, st.valign, height - h);
                if st.background.is_some() {
                    self.set_height(bg, height);
                }
                self.borders(&st, bx, top, w, height);
            }
            if row_bg.is_some() {
                self.set_height(op0, height);
            }
            let next = top + height + t.spacing;
            self.doc.atoms.push((top, next));
            self.anchor(*tr, top, height);
            if *is_head {
                let h = head.get_or_insert(TableHead { ops: op0..op0, y0: top, y1: top, table_end: top });
                h.ops.end = self.doc.ops.len();
                h.y1 = next;
            }
            top = next;
        }
        // Con bordes compartidos el último sobresale.
        let end = top - t.spacing.min(0.0);
        if let Some(h) = head {
            self.doc.heads.push(TableHead { table_end: end, ..h });
        }
        end - y
    }
}

impl Table {
    /// Espacio entre columnas y, si no comparten borde, también afuera.
    fn gaps(&self) -> f32 {
        let n = self.cols.len() as f32;
        self.spacing * if self.spacing < 0.0 { n - 1.0 } else { n + 1.0 }
    }
}

// ---------------------------------------------------------------------------
// Pantalla
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Painter {
    fonts: HashMap<(FaceKey, u32), Option<Font>>,
    images: HashMap<String, (u32, Option<Image>)>,
}

thread_local! {
    static PAINTER: RefCell<Painter> = RefCell::new(Painter::default());
}

/// Pinta la parte de `doc` que cae en `view_h` px desde `scroll`.
pub fn paint(g: &Graphics, doc: &Doc, left: f32, top: f32, scroll: f32, view_h: f32) {
    PAINTER.with(|p| {
        let p = &mut *p.borrow_mut();
        let dy = top - scroll;
        for op in &doc.ops {
            let (from, to) = op.span();
            if to < scroll || from > scroll + view_h {
                continue;
            }
            match op {
                Op::Rect { x, y, w, h, color, radius } => {
                    // Al píxel entero: una línea de 1 px no queda borrosa.
                    let (x0, y0) = ((x + left).round(), (y + dy).round());
                    let (x1, y1) = ((x + left + w).round(), (y + dy + h).round());
                    g.fill_round_rect(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0), *radius, *color);
                }
                Op::Text { x, y, w, face, color, underline, text } => {
                    let key = (face.family, face.bold, face.italic);
                    let font = p.fonts.entry((key, (face.size * 8.0) as u32)).or_insert_with(|| {
                        let family = FontFamily::new(face.family.face())?;
                        Font::styled(&family, face.size, face.bold, face.italic)
                    });
                    let Some(font) = font else { continue };
                    let text_top = (y + dy - face.family.metrics().0 * face.size).round();
                    // Palabra por palabra: GDI+ redondea el ancho de cada letra
                    // y en una línea larga se correría del ancho calculado.
                    let space = text_width(" ", *face);
                    let mut at = x + left;
                    for word in text.split(' ') {
                        let ww = text_width(word, *face);
                        let room = ww + face.size * 2.0;
                        // Al píxel entero: con fracción se corta el borde izquierdo.
                        g.draw_text_exact(word, at.round(), text_top, room, face.size * 2.0, font.as_ptr(), *color);
                        at += ww + space;
                    }
                    if *underline {
                        let thick = (face.size / 16.0).max(1.0).round();
                        g.fill_rect(x + left, (y + dy + 2.0).round(), *w, thick, *color);
                    }
                }
                Op::Image { x, y, w, h, src } => {
                    if p.images.get(src).map(|i| i.0) != Some(doc.epoch) {
                        let img = image_bytes(src).and_then(|b| Image::from_bytes(&b));
                        p.images.insert(src.clone(), (doc.epoch, img));
                    }
                    if let Some((_, Some(img))) = p.images.get(src) {
                        g.draw_image(img.as_ptr(), (x + left) as i32, (y + dy) as i32, *w as i32, *h as i32);
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(doc: &Doc) -> Vec<(String, f32, f32)> {
        doc.ops
            .iter()
            .filter_map(|o| match o {
                Op::Text { x, y, text, .. } => Some((text.clone(), *x, *y)),
                _ => None,
            })
            .collect()
    }

    fn screen(html: &str, width: f32) -> Doc {
        layout(html, width, Media::Screen, 0)
    }

    #[test]
    fn embedded_images_are_decoded() {
        assert_eq!(base64("QUJD\r\n REU=").unwrap(), b"ABCDE");
        assert_eq!(base64("QQ==").unwrap(), b"A");
        assert_eq!(base64("Q*=="), None);
        assert_eq!(read_source("data:image/png,hola"), None);
        // GIF de 1x1, declarado a 40 px.
        let gif = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
        let source = format!("<img src=\"{gif}\" width=40>");
        wait_images(&source, Duration::from_secs(5));
        let doc = screen(&source, 400.0);
        assert!(doc.ops.iter().any(|o| matches!(o, Op::Image { w, src, .. } if *w == 40.0 && src == gif)));
    }

    #[test]
    fn parses_entities_comments_and_unclosed_cells() {
        let doc = screen("<!doctype html><!-- <p>no</p> --><table><tr><td>a&ntilde;o<td>1 &lt; 2</table>a & b", 400.0);
        let t: Vec<String> = texts(&doc).into_iter().map(|t| t.0).collect();
        assert_eq!(t, ["año", "1 < 2", "a & b"]);
    }

    #[test]
    fn cascade_media_and_specificity() {
        let css = "<style>p{color:red} .x{color:#00ff00} #y{color:blue} div p.x{font-size:20px} \
                   @media print{p{display:none}}</style>";
        let html = format!("{css}<div><p class=x>uno</p></div><p id=y class=x>dos</p><p>tres</p>");
        let got: Vec<(u32, f32)> = screen(&html, 400.0)
            .ops
            .iter()
            .filter_map(|o| match o {
                Op::Text { color, face, .. } => Some((*color, face.size)),
                _ => None,
            })
            .collect();
        assert_eq!(got, [(0xFF00FF00, 20.0), (0xFF0000FF, 16.0), (0xFFFF0000, 16.0)]);
        assert!(texts(&layout(&html, 400.0, Media::Print, 0)).is_empty());
    }

    #[test]
    fn wraps_aligns_and_breaks_lines() {
        let w = |s: &str| text_width(s, Style::root().face);
        let doc = screen("<body style='margin:0;text-align:right'>uno dos<br>tres</body>", 300.0);
        let t = texts(&doc);
        assert_eq!(t.len(), 2);
        assert!(t[0].2 < t[1].2);
        assert!((t[0].1 + w("uno dos") - 300.0).abs() < 0.1);
        let narrow = screen("<body style='margin:0'>uno dos tres</body>", w("uno dos") + 1.0);
        assert_eq!(texts(&narrow).len(), 2);
    }

    #[test]
    fn table_fills_its_width_and_flex_spreads() {
        let doc = screen(
            "<style>body{margin:0} table{width:100%;border-collapse:collapse} td{border:1px solid #000}\
             .f{display:flex;justify-content:space-between}</style>\
             <table><tr><td>a</td><td>b</td></tr></table><div class=f><div>izq</div><div>der</div></div>",
            500.0,
        );
        let right = doc.ops.iter().filter_map(|o| if let Op::Rect { x, w, .. } = o { Some(x + w) } else { None });
        let right = right.fold(0.0, f32::max);
        assert!((right - 500.0).abs() < 0.1, "{right}");
        let t = texts(&doc);
        let find = |s: &str| t.iter().find(|t| t.0 == s).unwrap().clone();
        assert!((find("der").1 + text_width("der", Style::root().face) - 500.0).abs() < 0.5);
        assert_eq!(find("der").2, find("izq").2);
    }

    #[test]
    fn border_radius_rounds_the_background() {
        let doc = screen("<div style='background:#123456;border-radius:12px'>x</div>", 200.0);
        assert!(doc.ops.iter().any(|o| matches!(o, Op::Rect { radius, .. } if *radius == 12.0)));
    }

    #[test]
    fn broken_html_does_not_panic() {
        for s in [
            "", "<", "<p", "</", "<!--", "<style>a{", "<a b='", "&#xFFFFFFFF;&", "&ñandú;", "<table><tr></table>",
            "<td>x", "<style>}{</style>ñ", "<img>", "<table><tr><td colspan=999999999999>x", "<ul><li>a<li>b</ul>",
        ] {
            screen(s, 100.0);
            layout(s, 0.0, Media::Print, 0);
        }
    }
}
