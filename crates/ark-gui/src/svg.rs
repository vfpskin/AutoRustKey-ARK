//! SVG estático: lo que hace falta para íconos e ilustraciones.
//!
//! `svg` (viewBox, preserveAspectRatio), `g`, `path`, `rect`, `circle`,
//! `ellipse`, `line`, `polyline`, `polygon`, `text`, `use`, `symbol`,
//! `linearGradient`, `radialGradient`, `transform`, `opacity` y los atributos de
//! relleno y trazo (también dentro de `style`).
//!
//! shortcut: sin CSS (`<style>`), filtros, máscaras, `clipPath`, `pattern`,
//! `gradientTransform` ni trazos punteados; agregarlos cuando un dibujo los pida.

use crate::html::{decode_entities, parse_attrs};
use ark_win::gdiplus::{Font, FontFamily, GpRectF, Graphics, HAlign, Image, Paint, Path, VAlign};
use std::collections::HashMap;

/// Un texto que es un SVG y no la ruta de un archivo.
pub fn is_inline(source: &str) -> bool {
    source.trim_start().starts_with("<svg")
}

/// SVG escrito en el texto o archivo `.svg`.
pub fn is_svg(source: &str) -> bool {
    let tail = source.len().wrapping_sub(4);
    is_inline(source) || source.get(tail..).is_some_and(|t| t.eq_ignore_ascii_case(".svg"))
}

/// Dibuja `source` (texto SVG o ruta de un `.svg`) en un bitmap de `w` x `h`.
pub fn render(source: &str, w: i32, h: i32) -> Option<Image> {
    if is_inline(source) {
        return render_text(source, w, h);
    }
    render_text(&String::from_utf8_lossy(&std::fs::read(source).ok()?), w, h)
}

fn render_text(text: &str, w: i32, h: i32) -> Option<Image> {
    let nodes = parse(text);
    let root = nodes.iter().position(|n| n.tag == "svg")?;
    let ids = nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| n.get("id").map(|id| (id.to_string(), i)))
        .collect();
    let image = Image::blank(w, h)?;
    let painter = Painter { nodes: &nodes, ids, w, h };
    let g = Graphics::from_image(&image)?;
    let ctm = view_matrix(&nodes[root], w as f32, h as f32);
    let style = Style::default().with(&nodes[root]);
    for &child in &nodes[root].children {
        painter.draw(&g, child, ctm, &style, 0);
    }
    drop(g);
    Some(image)
}

// ---------------------------------------------------------------------------
// Árbol
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Node {
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<usize>,
}

impl Node {
    /// Una declaración de `style` le gana al atributo del mismo nombre.
    fn get(&self, name: &str) -> Option<&str> {
        self.attrs.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.trim())
    }

    fn num(&self, name: &str) -> f32 {
        self.get(name).and_then(length).unwrap_or(0.0)
    }
}

fn length(s: &str) -> Option<f32> {
    if let Some(p) = s.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|v| v / 100.0);
    }
    s.trim_end_matches("px").trim().parse().ok().filter(|v: &f32| v.is_finite())
}

fn parse(src: &str) -> Vec<Node> {
    let mut nodes = vec![Node::default()];
    let mut open = vec![0usize];
    let mut rest = src;
    while let Some(lt) = rest.find('<') {
        let top = *open.last().unwrap_or(&0);
        let text = rest[..lt].trim();
        if !text.is_empty() {
            nodes[top].text.push_str(&decode_entities(text));
        }
        rest = &rest[lt + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        let mut quote = None;
        let end = rest
            .char_indices()
            .find(|&(_, c)| {
                match quote {
                    Some(q) if c == q => quote = None,
                    None if c == '"' || c == '\'' => quote = Some(c),
                    None if c == '>' => return true,
                    _ => {}
                }
                false
            })
            .map_or(rest.len(), |(i, _)| i);
        let inner = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or("");
        if inner.starts_with('/') {
            if open.len() > 1 {
                open.pop();
            }
            continue;
        }
        if inner.starts_with(['!', '?']) {
            continue;
        }
        let name_end = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
        let mut attrs = parse_attrs(&inner[name_end..]);
        if let Some(css) = attrs.iter().find(|(k, _)| k == "style").map(|(_, v)| v.clone()) {
            attrs.extend(
                css.split(';')
                    .filter_map(|d| d.split_once(':'))
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())),
            );
        }
        nodes.push(Node { tag: inner[..name_end].to_ascii_lowercase(), attrs, ..Default::default() });
        let id = nodes.len() - 1;
        nodes[top].children.push(id);
        if !inner.ends_with('/') {
            open.push(id);
        }
    }
    nodes
}

// ---------------------------------------------------------------------------
// Matrices: m11 m12 m21 m22 dx dy
// ---------------------------------------------------------------------------

type Matrix = [f32; 6];

/// Primero `b`, después `a`.
fn mul(a: Matrix, b: Matrix) -> Matrix {
    [
        b[0] * a[0] + b[1] * a[2],
        b[0] * a[1] + b[1] * a[3],
        b[2] * a[0] + b[3] * a[2],
        b[2] * a[1] + b[3] * a[3],
        b[4] * a[0] + b[5] * a[2] + a[4],
        b[4] * a[1] + b[5] * a[3] + a[5],
    ]
}

fn view_matrix(svg: &Node, w: f32, h: f32) -> Matrix {
    let view: Vec<f32> = svg.get("viewbox").map(numbers).unwrap_or_default();
    let [x, y, vw, vh] = match view[..] {
        [x, y, vw, vh] if vw > 0.0 && vh > 0.0 => [x, y, vw, vh],
        _ => {
            let size = |name, full: f32| svg.get(name).and_then(length).filter(|v| *v > 1.0).unwrap_or(full);
            [0.0, 0.0, size("width", w), size("height", h)]
        }
    };
    let (mut sx, mut sy) = (w / vw, h / vh);
    let fit = svg.get("preserveaspectratio").unwrap_or("xMidYMid");
    let align = |min: &str, max: &str| match () {
        _ if fit.contains(min) => 0.0,
        _ if fit.contains(max) => 1.0,
        _ => 0.5,
    };
    if !fit.contains("none") {
        let s = if fit.contains("slice") { sx.max(sy) } else { sx.min(sy) };
        (sx, sy) = (s, s);
    }
    let dx = (w - vw * sx) * align("xMin", "xMax");
    let dy = (h - vh * sy) * align("YMin", "YMax");
    [sx, 0.0, 0.0, sy, dx - x * sx, dy - y * sy]
}

fn transform(s: &str) -> Matrix {
    let mut out = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for call in s.split(')') {
        let Some((name, args)) = call.split_once('(') else { continue };
        let a = numbers(args);
        let at = |i: usize| a.get(i).copied();
        let first = at(0).unwrap_or(0.0);
        let m = match name.trim_matches(|c: char| c.is_whitespace() || c == ',') {
            "matrix" if a.len() == 6 => [a[0], a[1], a[2], a[3], a[4], a[5]],
            "translate" => [1.0, 0.0, 0.0, 1.0, first, at(1).unwrap_or(0.0)],
            "scale" => [first, 0.0, 0.0, at(1).unwrap_or(first), 0.0, 0.0],
            "rotate" => {
                let (sin, cos) = first.to_radians().sin_cos();
                let (cx, cy) = (at(1).unwrap_or(0.0), at(2).unwrap_or(0.0));
                [cos, sin, -sin, cos, cx - cos * cx + sin * cy, cy - sin * cx - cos * cy]
            }
            "skewX" => [1.0, 0.0, first.to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, first.to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => continue,
        };
        out = mul(out, m);
    }
    out
}

// ---------------------------------------------------------------------------
// Números y trazados
// ---------------------------------------------------------------------------

/// Lector de los números de un trazado: `1-2.5.5` son tres.
struct Numbers<'a> {
    s: &'a [u8],
    i: usize,
}

impl Numbers<'_> {
    fn skip(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.i += 1;
        }
    }

    fn next(&mut self) -> Option<f32> {
        self.skip();
        let from = self.i;
        let (mut dot, mut exp) = (false, false);
        while let Some(&c) = self.s.get(self.i) {
            let ok = match c {
                b'0'..=b'9' => true,
                b'+' | b'-' => self.i == from || matches!(self.s[self.i - 1], b'e' | b'E'),
                b'.' if !dot && !exp => {
                    dot = true;
                    true
                }
                b'e' | b'E' if !exp && self.i > from => {
                    exp = true;
                    true
                }
                _ => false,
            };
            if !ok {
                break;
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.s[from..self.i]).ok()?.parse().ok()
    }

    /// Las banderas de un arco pueden ir pegadas: `a5 5 0 01.5 2`.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        matches!(c, b'0' | b'1').then_some(c == b'1')
    }
}

fn numbers(s: &str) -> Vec<f32> {
    let mut reader = Numbers { s: s.as_bytes(), i: 0 };
    std::iter::from_fn(|| reader.next()).collect()
}

/// Agrega `d` al trazado. Ante algo que no se entiende corta ahí, como los
/// navegadores.
fn path_data(d: &str, path: &mut Path) -> Option<()> {
    let mut n = Numbers { s: d.as_bytes(), i: 0 };
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut start = (0.0, 0.0);
    // Último punto de control, para `S` y `T`.
    let mut control = (0.0, 0.0);
    let mut last = b' ';
    let mut cmd = b' ';
    loop {
        n.skip();
        let c = *n.s.get(n.i)?;
        if c.is_ascii_alphabetic() {
            cmd = c;
            n.i += 1;
        } else if matches!(cmd, b'z' | b'Z' | b' ') {
            return None;
        }
        let (ox, oy) = if cmd.is_ascii_lowercase() { (x, y) } else { (0.0, 0.0) };
        let kind = cmd.to_ascii_uppercase();
        match kind {
            b'M' => {
                (x, y) = (ox + n.next()?, oy + n.next()?);
                start = (x, y);
                path.move_to(x, y);
                // Los pares siguientes son líneas.
                cmd = if cmd == b'm' { b'l' } else { b'L' };
            }
            b'Z' => {
                path.close();
                (x, y) = start;
            }
            b'L' => {
                (x, y) = (ox + n.next()?, oy + n.next()?);
                path.line_to(x, y);
            }
            b'H' => {
                x = ox + n.next()?;
                path.line_to(x, y);
            }
            b'V' => {
                y = oy + n.next()?;
                path.line_to(x, y);
            }
            b'C' | b'S' => {
                let (x1, y1) = if kind == b'C' {
                    (ox + n.next()?, oy + n.next()?)
                } else if matches!(last, b'C' | b'S') {
                    (2.0 * x - control.0, 2.0 * y - control.1)
                } else {
                    (x, y)
                };
                let (x2, y2) = (ox + n.next()?, oy + n.next()?);
                (x, y) = (ox + n.next()?, oy + n.next()?);
                path.curve_to(x1, y1, x2, y2, x, y);
                control = (x2, y2);
            }
            b'Q' | b'T' => {
                let (qx, qy) = if kind == b'Q' {
                    (ox + n.next()?, oy + n.next()?)
                } else if matches!(last, b'Q' | b'T') {
                    (2.0 * x - control.0, 2.0 * y - control.1)
                } else {
                    (x, y)
                };
                let (px, py) = (x, y);
                (x, y) = (ox + n.next()?, oy + n.next()?);
                let third = |a: f32, q: f32| a + (q - a) * 2.0 / 3.0;
                path.curve_to(third(px, qx), third(py, qy), third(x, qx), third(y, qy), x, y);
                control = (qx, qy);
            }
            b'A' => {
                let (rx, ry, rot) = (n.next()?, n.next()?, n.next()?);
                let (large, sweep) = (n.flag()?, n.flag()?);
                let from = (x, y);
                (x, y) = (ox + n.next()?, oy + n.next()?);
                arc(path, from, (rx.abs(), ry.abs()), rot, large, sweep, (x, y));
            }
            _ => return None,
        }
        last = kind;
    }
}

/// Arco de extremos (apéndice F.6 de SVG) como curvas de Bézier.
fn arc(path: &mut Path, from: (f32, f32), r: (f32, f32), rot: f32, large: bool, sweep: bool, to: (f32, f32)) {
    if from == to {
        return;
    }
    if r.0 == 0.0 || r.1 == 0.0 {
        return path.line_to(to.0, to.1);
    }
    let (sin, cos) = (rot as f64).to_radians().sin_cos();
    let (x1, y1, x2, y2) = (from.0 as f64, from.1 as f64, to.0 as f64, to.1 as f64);
    let (hx, hy) = ((x1 - x2) / 2.0, (y1 - y2) / 2.0);
    let (px, py) = (cos * hx + sin * hy, -sin * hx + cos * hy);
    let (mut rx, mut ry) = (r.0 as f64, r.1 as f64);
    let fit = (px / rx).powi(2) + (py / ry).powi(2);
    if fit > 1.0 {
        rx *= fit.sqrt();
        ry *= fit.sqrt();
    }
    let den = (rx * py).powi(2) + (ry * px).powi(2);
    let mut k = (((rx * ry).powi(2) - den) / den).max(0.0).sqrt();
    if large == sweep {
        k = -k;
    }
    let (cxp, cyp) = (k * rx * py / ry, -k * ry * px / rx);
    let cx = cos * cxp - sin * cyp + (x1 + x2) / 2.0;
    let cy = sin * cxp + cos * cyp + (y1 + y2) / 2.0;
    let a0 = ((py - cyp) / ry).atan2((px - cxp) / rx);
    let a1 = ((-py - cyp) / ry).atan2((-px - cxp) / rx);
    let full = std::f64::consts::TAU;
    let mut span = (a1 - a0) % full;
    if sweep && span < 0.0 {
        span += full;
    } else if !sweep && span > 0.0 {
        span -= full;
    }
    let steps = (span.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0);
    let step = span / steps;
    let t = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |ux: f64, uy: f64| {
        let (ex, ey) = (rx * ux, ry * uy);
        ((cx + cos * ex - sin * ey) as f32, (cy + sin * ex + cos * ey) as f32)
    };
    for i in 0..steps as i32 {
        let (s0, c0) = (a0 + step * i as f64).sin_cos();
        let (s1, c1) = (a0 + step * (i + 1) as f64).sin_cos();
        let (a, b, c) = (at(c0 - t * s0, s0 + t * c0), at(c1 + t * s1, s1 - t * c1), at(c1, s1));
        path.curve_to(a.0, a.1, b.0, b.1, c.0, c.1);
    }
}

fn shape(node: &Node, even_odd: bool) -> Option<Path> {
    let mut path = Path::new(even_odd)?;
    match node.tag.as_str() {
        "path" => {
            path_data(node.get("d")?, &mut path);
        }
        "rect" => {
            let (x, y, w, h) = (node.num("x"), node.num("y"), node.num("width"), node.num("height"));
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let own = |name| node.get(name).and_then(length);
            let rx = own("rx").or(own("ry")).unwrap_or(0.0).clamp(0.0, w / 2.0);
            let ry = own("ry").or(own("rx")).unwrap_or(0.0).clamp(0.0, h / 2.0);
            path.move_to(x + rx, y);
            path.line_to(x + w - rx, y);
            arc(&mut path, (x + w - rx, y), (rx, ry), 0.0, false, true, (x + w, y + ry));
            path.line_to(x + w, y + h - ry);
            arc(&mut path, (x + w, y + h - ry), (rx, ry), 0.0, false, true, (x + w - rx, y + h));
            path.line_to(x + rx, y + h);
            arc(&mut path, (x + rx, y + h), (rx, ry), 0.0, false, true, (x, y + h - ry));
            path.line_to(x, y + ry);
            arc(&mut path, (x, y + ry), (rx, ry), 0.0, false, true, (x + rx, y));
            path.close();
        }
        "circle" => path.ellipse(node.num("cx"), node.num("cy"), node.num("r"), node.num("r")),
        "ellipse" => path.ellipse(node.num("cx"), node.num("cy"), node.num("rx"), node.num("ry")),
        "line" => {
            path.move_to(node.num("x1"), node.num("y1"));
            path.line_to(node.num("x2"), node.num("y2"));
        }
        "polyline" | "polygon" => {
            for (i, p) in numbers(node.get("points")?).chunks_exact(2).enumerate() {
                if i == 0 {
                    path.move_to(p[0], p[1]);
                } else {
                    path.line_to(p[0], p[1]);
                }
            }
            if node.tag == "polygon" {
                path.close();
            }
        }
        _ => return None,
    }
    (path.bounds[0] <= path.bounds[2]).then_some(path)
}

// ---------------------------------------------------------------------------
// Estilo heredado y dibujo
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Style {
    fill: String,
    stroke: String,
    color: u32,
    width: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    round_cap: bool,
    round_join: bool,
    even_odd: bool,
    font: String,
    size: f32,
    bold: bool,
    anchor: HAlign,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            fill: "black".into(),
            stroke: "none".into(),
            color: 0xFF00_0000,
            width: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            round_cap: false,
            round_join: false,
            even_odd: false,
            font: "Segoe UI".into(),
            size: 16.0,
            bold: false,
            anchor: HAlign::Left,
        }
    }
}

impl Style {
    fn with(&self, node: &Node) -> Style {
        let mut s = self.clone();
        for (key, value) in &node.attrs {
            let value = value.trim();
            let number = length(value);
            match key.as_str() {
                "fill" => s.fill = value.into(),
                "stroke" => s.stroke = value.into(),
                "color" => s.color = color(value).unwrap_or(s.color),
                "stroke-width" => s.width = number.unwrap_or(s.width),
                "fill-opacity" => s.fill_opacity = number.unwrap_or(1.0),
                "stroke-opacity" => s.stroke_opacity = number.unwrap_or(1.0),
                "stroke-linecap" => s.round_cap = value == "round",
                "stroke-linejoin" => s.round_join = value == "round",
                "fill-rule" => s.even_odd = value == "evenodd",
                "font-family" => {
                    let first = value.split(',').next().unwrap_or("");
                    s.font = first.trim_matches(|c: char| c.is_whitespace() || c == '\'' || c == '"').into();
                }
                "font-size" => s.size = number.unwrap_or(s.size),
                "font-weight" => s.bold = value == "bold" || number.is_some_and(|n| n >= 600.0),
                "text-anchor" => {
                    s.anchor = match value {
                        "middle" => HAlign::Center,
                        "end" => HAlign::Right,
                        _ => HAlign::Left,
                    }
                }
                _ => {}
            }
        }
        s
    }
}

fn color(s: &str) -> Option<u32> {
    crate::parse_named_color(s).or_else(|| crate::parse_color(s))
}

fn fade(argb: u32, opacity: f32) -> u32 {
    let a = (argb >> 24) as f32 * opacity.clamp(0.0, 1.0);
    (a.round() as u32) << 24 | argb & 0x00FF_FFFF
}

struct Painter<'a> {
    nodes: &'a [Node],
    ids: HashMap<String, usize>,
    w: i32,
    h: i32,
}

impl Painter<'_> {
    fn draw(&self, g: &Graphics, id: usize, ctm: Matrix, style: &Style, depth: usize) {
        // `use` puede apuntarse a sí mismo.
        if depth > 32 {
            return;
        }
        let node = &self.nodes[id];
        if node.get("display") == Some("none")
            || matches!(node.tag.as_str(), "defs" | "symbol" | "lineargradient" | "radialgradient" | "title" | "desc")
        {
            return;
        }
        let ctm = node.get("transform").map_or(ctm, |t| mul(ctm, transform(t)));
        let mut style = style.with(node);
        let opacity = node.get("opacity").and_then(length).unwrap_or(1.0).clamp(0.0, 1.0);
        if opacity <= 0.0 {
            return;
        }
        if opacity < 1.0 {
            if matches!(node.tag.as_str(), "g" | "use" | "svg") || (style.fill != "none" && style.stroke != "none") {
                // El conjunto se funde una sola vez, no figura por figura.
                let Some(layer) = Image::blank(self.w, self.h) else { return };
                if let Some(inner) = Graphics::from_image(&layer) {
                    self.content(&inner, node, ctm, &style, depth);
                }
                g.draw_layer(&layer, opacity);
                return;
            }
            style.fill_opacity *= opacity;
            style.stroke_opacity *= opacity;
        }
        self.content(g, node, ctm, &style, depth);
    }

    fn content(&self, g: &Graphics, node: &Node, ctm: Matrix, style: &Style, depth: usize) {
        match node.tag.as_str() {
            "g" | "svg" | "a" => {
                for &child in &node.children {
                    self.draw(g, child, ctm, style, depth + 1);
                }
            }
            "use" => {
                let link = node.get("href").or(node.get("xlink:href")).unwrap_or("");
                let Some(&target) = self.ids.get(link.trim_start_matches('#')) else { return };
                let ctm = mul(ctm, [1.0, 0.0, 0.0, 1.0, node.num("x"), node.num("y")]);
                if self.nodes[target].tag == "symbol" {
                    let symbol = &self.nodes[target];
                    let size = |name| Some(node.num(name)).filter(|v| *v > 0.0);
                    let ctm = match (symbol.get("viewbox"), size("width"), size("height")) {
                        (Some(_), Some(w), Some(h)) => mul(ctm, view_matrix(symbol, w, h)),
                        _ => ctm,
                    };
                    let style = style.with(symbol);
                    for &child in &symbol.children {
                        self.draw(g, child, ctm, &style, depth + 1);
                    }
                } else {
                    self.draw(g, target, ctm, style, depth + 1);
                }
            }
            "text" => self.text(g, node, ctm, style),
            _ => {
                let Some(path) = shape(node, style.even_odd) else { return };
                g.push_transform(&[ctm]);
                if node.tag != "line" {
                    self.fill(g, &path, style);
                }
                if let Some(argb) = self.solid(&style.stroke, style) {
                    let argb = fade(argb, style.stroke_opacity);
                    g.stroke_path(&path, argb, style.width, style.round_cap, style.round_join);
                }
                g.reset_clip();
            }
        }
    }

    /// Color liso; de un degradado, su primer color.
    fn solid(&self, paint: &str, style: &Style) -> Option<u32> {
        match paint {
            "none" | "transparent" => None,
            "currentColor" | "currentcolor" => Some(style.color),
            _ => match self.gradient(paint) {
                Some((_, stops)) => stops.first().map(|s| s.1),
                None => color(paint),
            },
        }
    }

    fn gradient(&self, paint: &str) -> Option<(&Node, Vec<(f32, u32)>)> {
        let id = paint.strip_prefix("url(")?.split(')').next()?.trim_matches(['"', '\'', ' ']);
        let node = &self.nodes[*self.ids.get(id.trim_start_matches('#'))?];
        // Los colores pueden venir de otro degradado.
        let mut from = node;
        for _ in 0..4 {
            let link = from.get("href").or(from.get("xlink:href"));
            match link.and_then(|l| self.ids.get(l.trim_start_matches('#'))) {
                Some(&other) if from.children.is_empty() => from = &self.nodes[other],
                _ => break,
            }
        }
        let stops = from
            .children
            .iter()
            .map(|&c| &self.nodes[c])
            .filter(|n| n.tag == "stop")
            .map(|n| {
                let argb = n.get("stop-color").and_then(color).unwrap_or(0xFF00_0000);
                (n.num("offset"), fade(argb, n.get("stop-opacity").and_then(length).unwrap_or(1.0)))
            })
            .collect::<Vec<_>>();
        (!stops.is_empty()).then_some((node, stops))
    }

    fn fill(&self, g: &Graphics, path: &Path, style: &Style) {
        let Some((node, mut stops)) = self.gradient(&style.fill) else {
            if let Some(argb) = self.solid(&style.fill, style) {
                g.fill_path(path, &Paint::Solid(fade(argb, style.fill_opacity)));
            }
            return;
        };
        for stop in &mut stops {
            stop.1 = fade(stop.1, style.fill_opacity);
        }
        let [l, t, r, b] = path.bounds;
        // Por defecto las coordenadas son fracciones de la caja de la figura.
        let [ox, oy, sx, sy] = match node.get("gradientunits") {
            Some("userSpaceOnUse") => [0.0, 0.0, 1.0, 1.0],
            _ => [l, t, r - l, b - t],
        };
        let at = |name, default: f32| node.get(name).and_then(length).unwrap_or(default);
        let paint = if node.tag == "radialgradient" {
            let radius = at("r", 0.5);
            Paint::Radial {
                cx: ox + at("cx", 0.5) * sx,
                cy: oy + at("cy", 0.5) * sy,
                rx: radius * sx,
                ry: radius * sy,
                stops: &stops,
            }
        } else {
            Paint::Linear {
                from: (ox + at("x1", 0.0) * sx, oy + at("y1", 0.0) * sy),
                to: (ox + at("x2", 1.0) * sx, oy + at("y2", 0.0) * sy),
                stops: &stops,
            }
        };
        g.fill_path(path, &paint);
    }

    fn text(&self, g: &Graphics, node: &Node, ctm: Matrix, style: &Style) {
        let Some(argb) = self.solid(&style.fill, style) else { return };
        let Some(font) = FontFamily::styled(&style.font, style.bold).and_then(|f| Font::new(&f, style.size, style.bold))
        else {
            return;
        };
        // `y` es la línea de base; con `middle`, el centro.
        let (x, y) = (node.num("x"), node.num("y"));
        let centered = matches!(node.get("dominant-baseline"), Some("middle" | "central"));
        let (top, valign) = if centered { (y - 1000.0, VAlign::Middle) } else { (y - 2000.0 + style.size * 0.375, VAlign::Bottom) };
        // `draw_text` deja 1/6 de letra de margen a los costados.
        let side = style.size / 6.0;
        let left = match style.anchor {
            HAlign::Left => x - side,
            HAlign::Center => x - 2000.0,
            HAlign::Right => x - 4000.0 + side,
        };
        g.push_transform(&[ctm]);
        let rect = GpRectF::new(left, top, 4000.0, 2000.0);
        g.draw_text(&node.text, rect, font.as_ptr(), fade(argb, style.fill_opacity), style.anchor, valign);
        g.reset_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_stands_on_its_baseline() {
        for font in ["Segoe UI", "Arial"] {
            let px = pixels(&format!("<svg viewBox='0 0 100 100'><text x='10' y='80' font-family='{font}' font-size='60'>H</text></svg>"), 100, 100);
            let foot = (0..100).rev().find(|&y| (0..100).any(|x| px(x, y) >> 24 > 128)).unwrap();
            assert!((77..=81).contains(&foot), "{font}: {foot}");
        }
    }

    fn pixels(svg: &str, w: i32, h: i32) -> impl Fn(i32, i32) -> u32 {
        let image = render(svg, w, h).expect("svg");
        let (iw, _, px) = image.argb_pixels(10_000).expect("pixels");
        move |x, y| px[(y as u32 * iw + x as u32) as usize]
    }

    #[test]
    fn numbers_of_a_path_can_be_glued() {
        assert_eq!(numbers("1-2.5.5 1e1,-3"), [1.0, -2.5, 0.5, 10.0, -3.0]);
        assert_eq!(transform("translate(10 5) scale(2)"), [2.0, 0.0, 0.0, 2.0, 10.0, 5.0]);
    }

    #[test]
    fn shapes_scale_with_the_view_box_and_self_closing_tags_are_siblings() {
        let px = pixels(
            "<svg viewBox='0 0 10 10'><rect width='5' height='10' fill='#ff0000'/>\
             <path d='M5 0h5v10h-5z' fill='#0000ff'/><circle cx='5' cy='5' r='1' fill='white'/></svg>",
            100,
            100,
        );
        assert_eq!([px(20, 50), px(80, 50), px(50, 50)], [0xFFFF_0000, 0xFF00_00FF, 0xFFFF_FFFF]);
    }

    #[test]
    fn arcs_close_a_disc_and_group_opacity_blends_once() {
        // Dos arcos con las banderas pegadas: un disco de radio 40.
        let px = pixels(
            "<svg viewBox='0 0 100 100'><g opacity='.5'><path d='M10 50a40 40 0 0180 0a40 40 0 01-80 0z' fill='red'/>\
             <rect x='40' y='40' width='20' height='20' fill='red'/></g></svg>",
            100,
            100,
        );
        assert_eq!(px(50, 50) >> 24, px(20, 50) >> 24, "la superposición no se suma");
        assert!((126..=129).contains(&(px(50, 20) >> 24)), "{:08X}", px(50, 20));
        assert_eq!(px(12, 12), 0, "fuera del disco");
    }

    #[test]
    fn gradients_keep_the_end_colour_outside_their_ends() {
        let px = pixels(
            "<svg viewBox='0 0 100 20'><defs><linearGradient id='a' x1='.4' x2='.6'>\
             <stop offset='0' stop-color='#000'/><stop offset='1' stop-color='#fff'/></linearGradient>\
             <radialGradient id='b' r='.2'><stop offset='0' stop-color='#fff'/><stop offset='1' stop-color='#00f'/>\
             </radialGradient></defs><rect width='100' height='10' fill='url(#a)'/>\
             <rect y='10' width='100' height='10' fill='url(#b)'/></svg>",
            100,
            20,
        );
        let red = |x, y| px(x, y) >> 16 & 0xFF;
        assert!(red(5, 5) < 6 && red(95, 5) > 249 && (90..165).contains(&red(50, 5)));
        assert!(red(50, 15) > 150 && red(2, 15) < 6 && red(97, 15) < 6);
    }
}
