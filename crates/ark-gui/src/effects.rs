//! Efectos CSS de `.arkskin`: `transition`, `transform`, `animation` con
//! `@keyframes` y las cajas `::before` / `::after`. Acá está la lectura del CSS,
//! la interpolación y la parte de `GuiWindow` que anima.
//!
//! Una skin que no usa nada de eso no pasa por acá.

use std::time::Instant;

use super::*;

const BG: u16 = 1;
const FG: u16 = 2;
const BORDER: u16 = 4;
const RADIUS: u16 = 8;
const SHADOW: u16 = 16;
const TRANSFORM: u16 = 32;
const OPACITY: u16 = 64;
const EDGES: u16 = 128;
const GROUPS: [u16; 8] = [BG, FG, BORDER, RADIUS, SHADOW, TRANSFORM, OPACITY, EDGES];
const ALL: u16 = 255;

const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.0];

/// `transform`, alrededor de `transform-origin` (por defecto, el centro).
///
/// shortcut: se aplica siempre como translate · rotate · skew · scale, no en el
/// orden escrito; pasar a una lista de funciones si un efecto depende del orden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub x: f32,
    pub y: f32,
    /// Grados, en sentido horario.
    pub rotate: f32,
    pub skew_x: f32,
    pub skew_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Transform { x: 0.0, y: 0.0, rotate: 0.0, skew_x: 0.0, skew_y: 0.0, scale_x: 1.0, scale_y: 1.0 }
    }
}

impl Transform {
    fn mix(a: Self, b: Self, t: f32) -> Self {
        let m = |a: f32, b: f32| a + (b - a) * t;
        Transform {
            x: m(a.x, b.x),
            y: m(a.y, b.y),
            rotate: m(a.rotate, b.rotate),
            skew_x: m(a.skew_x, b.skew_x),
            skew_y: m(a.skew_y, b.skew_y),
            scale_x: m(a.scale_x, b.scale_x),
            scale_y: m(a.scale_y, b.scale_y),
        }
    }

    /// Matriz de GDI+ (`m11 m12 m21 m22 dx dy`) con centro en `cx, cy`.
    fn matrix(&self, cx: f32, cy: f32) -> [f32; 6] {
        let (s, c) = self.rotate.to_radians().sin_cos();
        let (kx, ky) = (self.skew_x.to_radians().tan(), self.skew_y.to_radians().tan());
        let (m11, m12) = ((c - s * ky) * self.scale_x, (s + c * ky) * self.scale_x);
        let (m21, m22) = ((c * kx - s) * self.scale_y, (s * kx + c) * self.scale_y);
        [
            m11,
            m12,
            m21,
            m22,
            cx + self.x - (m11 * cx + m21 * cy),
            cy + self.y - (m12 * cx + m22 * cy),
        ]
    }
}

/// Una entrada de `transition`: qué propiedades, cuánto dura y con qué curva.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    mask: u16,
    ms: f32,
    delay: f32,
    curve: [f32; 4],
}

impl Default for Transition {
    fn default() -> Self {
        Transition { mask: ALL, ms: 0.0, delay: 0.0, curve: EASE }
    }
}

/// Separa por `sep` sin cortar lo que va entre paréntesis.
pub(super) fn split_outside(text: &str, sep: fn(char) -> bool) -> Vec<&str> {
    let mut depth = 0i32;
    text.split(|c: char| {
        depth += (c == '(') as i32 - (c == ')') as i32;
        depth <= 0 && sep(c)
    })
    .map(str::trim)
    .filter(|p| !p.is_empty())
    .collect()
}

fn number(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().filter(|n| n.is_finite())
}

/// `300ms` o `.3s`, en milisegundos.
fn millis(text: &str) -> Option<f32> {
    match text.strip_suffix("ms") {
        Some(n) => number(n),
        None => number(text.strip_suffix('s')?).map(|n| n * 1000.0),
    }
}

fn degrees(text: &str) -> Option<f32> {
    let t = text.trim();
    if let Some(n) = t.strip_suffix("deg") {
        number(n)
    } else if let Some(n) = t.strip_suffix("turn") {
        number(n).map(|n| n * 360.0)
    } else if let Some(n) = t.strip_suffix("rad") {
        number(n).map(f32::to_degrees)
    } else {
        number(t).filter(|n| *n == 0.0)
    }
}

fn curve(text: &str) -> Option<[f32; 4]> {
    Some(match text {
        "ease" => EASE,
        "linear" => [0.0, 0.0, 1.0, 1.0],
        "ease-in" => [0.42, 0.0, 1.0, 1.0],
        "ease-out" => [0.0, 0.0, 0.58, 1.0],
        "ease-in-out" => [0.42, 0.0, 0.58, 1.0],
        _ => {
            let inner = text.strip_prefix("cubic-bezier(")?.strip_suffix(')')?;
            let n: Vec<f32> = inner.split(',').map(number).collect::<Option<_>>()?;
            let [x1, y1, x2, y2] = n[..] else { return None };
            [x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2]
        }
    })
}

fn property_mask(name: &str) -> Option<u16> {
    Some(match name {
        "all" => ALL,
        "background" | "background-color" | "bg" => BG,
        "color" => FG,
        "border" | "border-color" | "border-width" => BORDER,
        "border-radius" | "radius" => RADIUS,
        "shadow" | "shadow-color" | "shadow-blur" | "shadow-offset" | "box-shadow" => SHADOW,
        "transform" => TRANSFORM,
        "opacity" => OPACITY,
        "top" | "right" | "bottom" | "left" | "width" | "height" => EDGES,
        _ => return None,
    })
}

/// Las propiedades de efectos. `val` llega en minúsculas.
pub(super) fn apply(props: &mut StyleProps, key: &str, val: &str) -> Result<(), String> {
    let family = key.split('-').next().unwrap_or(key);
    if key == family {
        props.longhands.retain(|(k, _)| !k.starts_with(family));
    } else if (family == "animation" && (props.animation.is_none() || props.has_longhand(family)))
        || (family == "transition" && (props.transition.is_none() || props.has_longhand(family)))
    {
        props.longhands.push((key.to_string(), val.to_string()));
    }
    set(props, key, val)
}

impl StyleProps {
    fn has_longhand(&self, family: &str) -> bool {
        self.longhands.iter().any(|(k, _)| k.starts_with(family))
    }

    /// Cascada de `p`: sus `animation-*` / `transition-*` sueltas completan lo
    /// que venía de otra regla en vez de reemplazarlo.
    pub(super) fn cascade_effects(&mut self, p: &StyleProps) {
        if p.animation.is_some() && !p.has_longhand("animation") {
            self.animation = p.animation.clone();
        }
        if p.transition.is_some() && !p.has_longhand("transition") {
            self.transition = p.transition.clone();
        }
        for (key, val) in &p.longhands {
            let _ = set(self, key, val); // el aviso ya se dio al leer la skin
        }
    }
}

fn set(props: &mut StyleProps, key: &str, val: &str) -> Result<(), String> {
    let bad = |part: &str| format!("`{part}` is not supported");
    match key {
        "transform" => props.transform = Some(parse_transform(val)?),
        "transform-origin" => {
            let side = |t: &str| match t {
                "left" | "top" => Some(Len { px: 0.0, pct: 0.0 }),
                "center" => Some(Len { px: 0.0, pct: 50.0 }),
                "right" | "bottom" => Some(Len { px: 0.0, pct: 100.0 }),
                _ => length(t),
            };
            let mut parts: Vec<&str> = val.split_whitespace().collect();
            // `top left` vale igual que `left top`.
            if matches!(parts[..], ["top" | "bottom", ..] | [_, "left" | "right"]) {
                if parts.len() == 1 { parts.insert(0, "center") } else { parts.swap(0, 1) }
            }
            let x = side(parts[0]).ok_or_else(|| bad(val))?;
            let y = side(parts.get(1).copied().unwrap_or("center")).ok_or_else(|| bad(val))?;
            props.origin = Some((x, y));
        }
        "opacity" => props.opacity = Some(number(val).ok_or_else(|| bad(val))?.clamp(0.0, 1.0)),
        "overflow" => props.clip = Some(val != "visible"),
        "box-shadow" => parse_box_shadow(props, val)?,
        _ if key.starts_with("animation") => return parse_animation(props, key, val),
        "transition" => {
            let (list, unknown) = parse_transition(val)?;
            props.transition = Some(list);
            if let Some(name) = unknown {
                return Err(format!("`{name}` cannot be animated"));
            }
        }
        _ => {
            let list = props.transition.get_or_insert_with(|| vec![Transition::default()]);
            let first = split_outside(val, |c| c == ',').first().copied().unwrap_or("");
            match key {
                "transition-property" => {
                    let base = list.first().cloned().unwrap_or_default();
                    let mut mask = 0;
                    let mut unknown = None;
                    for name in val.split(',').map(str::trim) {
                        match property_mask(name) {
                            Some(m) => mask |= m,
                            None => unknown = Some(name),
                        }
                    }
                    *list = vec![Transition { mask, ..base }];
                    if let Some(name) = unknown {
                        return Err(format!("`{name}` cannot be animated"));
                    }
                }
                // shortcut: de una lista de tiempos vale el primero para todas;
                // con `transition` cada propiedad lleva el suyo.
                "transition-duration" => {
                    let ms = millis(first).ok_or_else(|| bad(first))?;
                    list.iter_mut().for_each(|t| t.ms = ms.max(0.0));
                }
                "transition-delay" => {
                    let ms = millis(first).ok_or_else(|| bad(first))?;
                    list.iter_mut().for_each(|t| t.delay = ms);
                }
                _ => {
                    let c = curve(first).ok_or_else(|| bad(first))?;
                    list.iter_mut().for_each(|t| t.curve = c);
                }
            }
        }
    }
    Ok(())
}

/// Las transiciones y, si la hubo, una propiedad que ARK no sabe animar (el
/// resto de la línea vale igual).
fn parse_transition(val: &str) -> Result<(Vec<Transition>, Option<String>), String> {
    let mut list = Vec::new();
    let mut unknown = None;
    if val == "none" {
        return Ok((list, None));
    }
    for item in split_outside(val, |c| c == ',') {
        let mut t = Transition::default();
        let mut times = 0;
        let mut usable = true;
        for token in split_outside(item, char::is_whitespace) {
            if let Some(ms) = millis(token) {
                if times == 0 { t.ms = ms.max(0.0) } else { t.delay = ms }
                times += 1;
            } else if let Some(c) = curve(token) {
                t.curve = c;
            } else if let Some(mask) = property_mask(token) {
                t.mask = mask;
            } else if token.contains('(') || token.starts_with(|c: char| c.is_ascii_digit()) {
                return Err(format!("`{token}` is not supported"));
            } else {
                unknown = Some(token.to_string());
                usable = false;
            }
        }
        if usable {
            list.push(t);
        }
    }
    Ok((list, unknown))
}

fn parse_transform(val: &str) -> Result<Transform, String> {
    let mut out = Transform::default();
    if val == "none" {
        return Ok(out);
    }
    for call in split_outside(val, char::is_whitespace) {
        let bad = || format!("`{call}` is not supported");
        let (name, args) = call.strip_suffix(')').and_then(|c| c.split_once('(')).ok_or_else(bad)?;
        let args: Vec<&str> = args.split(',').map(str::trim).collect();
        let first = args[0];
        let second = args.get(1).copied();
        let len = |t: &str| number(t.trim_end_matches("px")).ok_or_else(bad);
        let deg = |t: &str| degrees(t).ok_or_else(bad);
        let num = |t: &str| number(t).ok_or_else(bad);
        match name.trim() {
            "translate" => {
                out.x += len(first)?;
                out.y += second.map_or(Ok(0.0), len)?;
            }
            "translatex" => out.x += len(first)?,
            "translatey" => out.y += len(first)?,
            "rotate" | "rotatez" => out.rotate += deg(first)?,
            "skew" => {
                out.skew_x += deg(first)?;
                out.skew_y += second.map_or(Ok(0.0), deg)?;
            }
            "skewx" => out.skew_x += deg(first)?,
            "skewy" => out.skew_y += deg(first)?,
            "scale" => {
                let x = num(first)?;
                out.scale_x *= x;
                out.scale_y *= second.map_or(Ok(x), num)?;
            }
            "scalex" => out.scale_x *= num(first)?,
            "scaley" => out.scale_y *= num(first)?,
            // El CSS copiado los trae para activar la placa de video: en 2D no
            // cambian nada.
            "translatez" | "perspective" => {}
            _ => return Err(bad()),
        }
    }
    Ok(out)
}

/// Avance (0 = inicio, 1 = fin) de una curva `cubic-bezier` en el tiempo `t`.
/// Puede salirse de 0..1: es lo que hace rebotar un efecto.
fn ease(c: [f32; 4], t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0; // exacto: un cambio de estado no mueve el cuadro en curso
    }
    let at = |a: f32, b: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let mid = (lo + hi) * 0.5;
        if at(c[0], c[2], mid) < t { lo = mid } else { hi = mid }
    }
    at(c[1], c[3], (lo + hi) * 0.5)
}

/// Mezcla dos colores. Uno invisible toma el tono del otro: aparecer desde
/// `transparent` no pasa por negro.
fn mix_color(a: u32, b: u32, t: f32) -> u32 {
    match (alpha_of(a), alpha_of(b)) {
        (0, _) => blend(b & 0x00FF_FFFF, b, t),
        (_, 0) => blend(a, a & 0x00FF_FFFF, t),
        _ => blend(a, b, t),
    }
}

/// Medida CSS: píxeles más porcentaje de la caja del control.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Len {
    pub px: f32,
    pub pct: f32,
}

impl Len {
    fn of(self, total: f32) -> f32 {
        self.px + self.pct * total / 100.0
    }

    fn mix(a: Self, b: Self, t: f32) -> Self {
        Len { px: a.px + (b.px - a.px) * t, pct: a.pct + (b.pct - a.pct) * t }
    }
}

fn length(text: &str) -> Option<Len> {
    match text.strip_suffix('%') {
        Some(n) => number(n).map(|pct| Len { px: 0.0, pct }),
        None => number(text.trim_end_matches("px")).map(|px| Len { px, pct: 0.0 }),
    }
}

/// `linear-gradient(135deg, …)` o `radial-gradient(…)`, con sus pasos de 0 a 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    radial: bool,
    angle: f32,
    stops: Vec<(f32, u32)>,
}

pub(super) fn parse_gradient(val: &str) -> Option<Gradient> {
    let (kind, inner) = val.strip_suffix(')')?.split_once('(')?;
    let radial = match kind {
        "linear-gradient" => false,
        "radial-gradient" => true,
        _ => return None,
    };
    let mut angle = 180.0;
    let mut stops: Vec<(Option<f32>, u32)> = Vec::new();
    for part in split_outside(inner, |c| c == ',') {
        let tokens = split_outside(part, char::is_whitespace);
        if let Some(color) = tokens.first().and_then(|t| parse_color(t)) {
            let at = tokens.get(1).and_then(|t| t.strip_suffix('%')).and_then(number);
            stops.push((at.map(|n| n / 100.0), color));
        } else if let Some(d) = degrees(part) {
            angle = d;
        } else if let Some(to) = part.strip_prefix("to ") {
            let has = |side| to.contains(side) as i32;
            let (dx, dy) = (has("right") - has("left"), has("top") - has("bottom"));
            angle = (dx as f32).atan2(dy as f32).to_degrees();
        }
    }
    let last = stops.len().checked_sub(1)?;
    // Un paso sin lugar se reparte parejo entre sus vecinos.
    let mut out: Vec<(f32, u32)> = Vec::new();
    for (i, (at, color)) in stops.iter().enumerate() {
        let prev = out.last().map_or(0.0, |s| s.0);
        let next = (i..=last).find_map(|j| stops[j].0.map(|p| (j, p))).unwrap_or((last, 1.0));
        let at = at.unwrap_or(if i == 0 { 0.0 } else { prev + (next.1 - prev) / (next.0 - i + 1) as f32 });
        out.push((at.max(prev), *color));
    }
    Some(Gradient { radial, angle, stops: out })
}

/// `box-shadow`: la primera sombra de afuera y la primera `inset`.
/// shortcut: el corrimiento horizontal y la extensión no se usan, porque la
/// sombra de ARK solo baja; agregarlos a `shadow_round_rect` si hacen falta.
fn parse_box_shadow(props: &mut StyleProps, val: &str) -> Result<(), String> {
    if val == "none" {
        props.shadow_enabled = Some(false);
        props.inset = Some((0, 0));
        return Ok(());
    }
    let (mut outer, mut inner) = (false, false);
    for layer in split_outside(val, |c| c == ',') {
        let (mut sizes, mut color, mut inset) = (Vec::new(), 0xFF00_0000, false);
        for token in split_outside(layer, char::is_whitespace) {
            if token == "inset" {
                inset = true;
            } else if let Some(n) = length(token) {
                sizes.push(n.px.round() as i32);
            } else {
                color = parse_color(token).ok_or_else(|| format!("`{token}` is not supported"))?;
            }
        }
        let blur = sizes.get(2).copied().unwrap_or(0).max(0);
        if inset && !inner {
            props.inset = Some((blur, color));
            inner = true;
        } else if !inset && !outer {
            props.shadow = Some(color);
            props.shadow_blur = Some(blur);
            props.shadow_offset = Some(sizes.get(1).copied().unwrap_or(0));
            props.shadow_enabled = Some(blur > 0);
            outer = true;
        }
    }
    Ok(())
}

/// Una entrada de `animation`.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    name: String,
    ms: f32,
    delay: f32,
    curve: [f32; 4],
    /// Veces que se repite; `infinite` es infinito.
    count: f32,
    alternate: bool,
    reverse: bool,
    keep_end: bool,
    keep_start: bool,
}

impl Default for Animation {
    fn default() -> Self {
        Animation {
            name: String::new(),
            ms: 0.0,
            delay: 0.0,
            curve: EASE,
            count: 1.0,
            alternate: false,
            reverse: false,
            keep_end: false,
            keep_start: false,
        }
    }
}

impl Animation {
    /// Un valor de `animation-direction`, `-fill-mode` o `-iteration-count`.
    fn set_word(&mut self, word: &str) -> bool {
        match word {
            "normal" => (self.alternate, self.reverse) = (false, false),
            "alternate" => (self.alternate, self.reverse) = (true, false),
            "reverse" => (self.alternate, self.reverse) = (false, true),
            "alternate-reverse" => (self.alternate, self.reverse) = (true, true),
            "none" => (self.keep_start, self.keep_end) = (false, false),
            "forwards" => (self.keep_start, self.keep_end) = (false, true),
            "backwards" => (self.keep_start, self.keep_end) = (true, false),
            "both" => (self.keep_start, self.keep_end) = (true, true),
            "infinite" => self.count = f32::INFINITY,
            _ => match number(word) {
                Some(n) => self.count = n.max(0.0),
                None => return false,
            },
        }
        true
    }
}

fn parse_animation(props: &mut StyleProps, key: &str, val: &str) -> Result<(), String> {
    let items = split_outside(val, |c| c == ',');
    if key == "animation" {
        let mut list = Vec::new();
        for item in items.into_iter().filter(|i| *i != "none") {
            let mut a = Animation::default();
            let mut times = 0;
            for token in split_outside(item, char::is_whitespace) {
                if let Some(ms) = millis(token) {
                    if times == 0 { a.ms = ms.max(0.0) } else { a.delay = ms }
                    times += 1;
                } else if let Some(c) = curve(token) {
                    a.curve = c;
                } else if !a.set_word(token) {
                    if token.contains('(') {
                        return Err(format!("`{token}` is not supported"));
                    }
                    a.name = token.to_string();
                }
            }
            list.push(a);
        }
        props.animation = Some(list);
        return Ok(());
    }
    // Cada `animation-*` trae un valor por animación; si faltan, se repiten.
    let list = props.animation.get_or_insert_with(|| vec![Animation::default()]);
    if key == "animation-name" {
        list.resize(items.len(), list.last().cloned().unwrap_or_default());
    } else if list.len() < items.len() {
        list.resize(items.len(), list.last().cloned().unwrap_or_default());
    }
    for (i, a) in list.iter_mut().enumerate() {
        let item = items[i % items.len()];
        let bad = || format!("`{item}` is not supported");
        match key {
            "animation-name" => a.name = item.to_string(),
            "animation-duration" => a.ms = millis(item).ok_or_else(bad)?.max(0.0),
            "animation-delay" => a.delay = millis(item).ok_or_else(bad)?,
            "animation-timing-function" => a.curve = curve(item).ok_or_else(bad)?,
            _ => {
                if !a.set_word(item) {
                    return Err(bad());
                }
            }
        }
    }
    Ok(())
}

/// El cuerpo de un `@keyframes`: `0% { … } 50%, 75% { … } to { … }`.
pub(super) fn parse_keyframes(body: &str, name: &str, warnings: &mut Vec<String>) -> Vec<(f32, StyleProps)> {
    let mut frames = Vec::new();
    for block in body.split('}') {
        let Some((steps, decls)) = block.split_once('{') else { continue };
        let mut props = StyleProps::default();
        let title = format!("@keyframes {name}");
        let rest = take_box(decls, &mut props, &title, warnings);
        parse_declarations(&rest, &title, &mut props, warnings);
        for step in steps.split(',').map(str::trim) {
            let at = match step {
                "from" => Some(0.0),
                "to" => Some(1.0),
                _ => step.strip_suffix('%').and_then(number).map(|n| n / 100.0),
            };
            match at {
                Some(at) => frames.push((at, props.clone())),
                None => warnings.push(format!("{title}: `{step}` is not a step")),
            }
        }
    }
    frames.sort_by(|a, b| a.0.total_cmp(&b.0));
    frames
}

/// Saca de `body` lo que solo vale en `::before` / `::after` (dónde va la caja)
/// y devuelve el resto.
pub(super) fn take_box(body: &str, props: &mut StyleProps, selector: &str, warnings: &mut Vec<String>) -> String {
    let mut rest = String::new();
    for part in body.split([';', '\n']) {
        let Some((key, val)) = part.split_once(':') else { continue };
        let (key, val) = (key.trim().to_ascii_lowercase(), val.trim());
        let edge = ["top", "right", "bottom", "left", "width", "height"].iter().position(|k| *k == key);
        if let Some(i) = edge {
            match length(&val.to_ascii_lowercase()) {
                Some(len) => props.edges[i] = Some(len),
                None => warnings.push(format!("{}: {key}: `{val}` is not supported", selector.trim())),
            }
        } else if key == "content" {
            if !unquote(val).is_empty() {
                warnings.push(format!("{}: content: only \"\" is supported", selector.trim()));
            }
        } else if !["position", "z-index", "display", "pointer-events"].contains(&key.as_str()) {
            rest.push_str(part);
            rest.push(';');
        }
    }
    rest
}

/// Lo que se puede animar de una caja ya resuelta (un control o su
/// `::before` / `::after`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// Arriba y abajo del fondo (iguales = color liso).
    bg: [u32; 2],
    fg: u32,
    border: u32,
    border_width: f32,
    radius: f32,
    shadow: u32,
    blur: f32,
    dy: f32,
    inset: f32,
    inset_color: u32,
    transform: Transform,
    /// No se anima: cambia de golpe.
    origin: (Len, Len),
    opacity: f32,
    edges: [Option<Len>; 6],
}

fn fade(color: u32, opacity: f32) -> u32 {
    with_alpha(color, (alpha_of(color) as f32 * opacity).round() as u8)
}

impl Look {
    /// `side`: el lado corto de la caja del control.
    fn of(st: &Resolved, side: i32) -> Self {
        let flat = st.bg.unwrap_or(0);
        let half = Len { px: 0.0, pct: 50.0 };
        let (inset, inset_color) = st.ext.inset.unwrap_or((0, 0));
        Look {
            bg: match (st.bg_start, st.bg_end) {
                (Some(a), Some(b)) => [a, b],
                _ => [flat, flat],
            },
            fg: st.fg,
            border: st.border.unwrap_or(0),
            border_width: st.border_width as f32,
            // `radius: 999` es "todo lo redondo que entre".
            radius: st.radius.min(side / 2).max(0) as f32,
            shadow: st.shadow_color,
            blur: if st.shadow { st.shadow_blur.max(0) as f32 } else { 0.0 },
            dy: st.shadow_dy as f32,
            inset: inset as f32,
            inset_color,
            transform: st.ext.transform.unwrap_or_default(),
            origin: st.ext.origin.unwrap_or((half, half)),
            opacity: st.ext.opacity.unwrap_or(1.0),
            edges: st.ext.edges,
        }
    }

    /// Pone en `self` las propiedades de `group`, entre las de `a` y `b`.
    fn mix(&mut self, group: u16, a: &Look, b: &Look, t: f32) {
        let num = |a: f32, b: f32| a + (b - a) * t;
        let size = |a: f32, b: f32| num(a, b).max(0.0);
        match group {
            BG => self.bg = [mix_color(a.bg[0], b.bg[0], t), mix_color(a.bg[1], b.bg[1], t)],
            FG => self.fg = mix_color(a.fg, b.fg, t),
            BORDER => {
                self.border = mix_color(a.border, b.border, t);
                self.border_width = size(a.border_width, b.border_width);
            }
            RADIUS => self.radius = size(a.radius, b.radius),
            SHADOW => {
                self.shadow = mix_color(a.shadow, b.shadow, t);
                self.blur = size(a.blur, b.blur);
                self.dy = num(a.dy, b.dy);
                self.inset = size(a.inset, b.inset);
                self.inset_color = mix_color(a.inset_color, b.inset_color, t);
            }
            TRANSFORM => self.transform = Transform::mix(a.transform, b.transform, t),
            OPACITY => self.opacity = num(a.opacity, b.opacity).clamp(0.0, 1.0),
            _ => {
                for (i, edge) in self.edges.iter_mut().enumerate() {
                    *edge = match (a.edges[i], b.edges[i]) {
                        (Some(a), Some(b)) => Some(Len::mix(a, b, t)),
                        (a, b) => if t < 0.5 { a } else { b },
                    };
                }
            }
        }
    }

    fn put(&self, st: &mut Resolved) {
        let [a, b] = self.bg;
        if st.bg.is_some() || alpha_of(a) > 0 || alpha_of(b) > 0 {
            st.bg = Some(a);
            (st.bg_start, st.bg_end) = if a == b { (None, None) } else { (Some(a), Some(b)) };
        }
        st.fg = self.fg;
        if st.border.is_some() || alpha_of(self.border) > 0 {
            st.border = Some(self.border);
        }
        st.border_width = self.border_width.round() as i32;
        st.radius = self.radius.round() as i32;
        st.shadow_color = self.shadow;
        st.shadow_blur = self.blur.round() as i32;
        st.shadow = st.shadow_blur > 0;
        st.shadow_dy = self.dy.round() as i32;
    }

    /// Matriz de la caja `x y w h`, si el `transform` la mueve.
    fn matrix(&self, x: f32, y: f32, w: f32, h: f32) -> Option<[f32; 6]> {
        (self.transform != Transform::default())
            .then(|| self.transform.matrix(x + self.origin.0.of(w), y + self.origin.1.of(h)))
    }

    /// Lugar de un `::before` / `::after` dentro (o fuera) de la caja del
    /// control, con las reglas de `position: absolute`.
    fn place(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let border = self.border_width * 2.0;
        let axis = |start: f32, total: f32, near: Option<Len>, far: Option<Len>, size: Option<Len>| {
            let (near, far) = (near.map(|l| l.of(total)), far.map(|l| l.of(total)));
            match (near, far, size) {
                (Some(n), Some(f), None) => (start + n, total - n - f),
                (n, f, size) => {
                    let size = size.map_or(0.0, |l| l.of(total)) + border;
                    (start + n.unwrap_or_else(|| f.map_or(0.0, |f| total - f - size)), size)
                }
            }
        };
        let [top, right, bottom, left, width, height] = self.edges;
        let (px, pw) = axis(x, w, left, right, width);
        let (py, ph) = axis(y, h, top, bottom, height);
        (px, py, pw, ph)
    }

    /// Cuánto se sale lo pintado de la caja: sombra y anillo de foco.
    fn spill(&self) -> f32 {
        self.blur + self.dy.abs() + 6.0
    }
}

/// Un paso de `@keyframes` aplicado a este control.
#[derive(Clone, Debug)]
struct Frame {
    at: f32,
    /// Propiedades que nombra el paso.
    mask: u16,
    look: Look,
}

/// Efecto en curso (o en reposo) de una caja.
#[derive(Clone, Debug)]
pub(super) struct Effect {
    from: Look,
    target: Look,
    /// Resultado de la transición.
    shown: Look,
    /// Lo que se dibuja: `shown` con las animaciones encima.
    drawn: Look,
    start: Instant,
    transitions: Vec<Transition>,
    animations: Vec<Animation>,
    frames: Vec<Vec<Frame>>,
    animations_start: Instant,
    running: bool,
    gradient: Option<Gradient>,
}

impl Effect {
    fn advance(&mut self, now: Instant) {
        let ms = now.saturating_duration_since(self.start).as_secs_f32() * 1000.0;
        self.running = self.transitions.iter().any(|t| ms < t.delay + t.ms);
        self.shown = self.target;
        if self.running {
            for group in GROUPS {
                // Como en CSS, si varias entradas nombran la propiedad vale la última.
                let t = match self.transitions.iter().rev().find(|t| t.mask & group != 0) {
                    Some(t) if ms < t.delay => 0.0,
                    Some(t) if ms < t.delay + t.ms => ease(t.curve, (ms - t.delay) / t.ms),
                    _ => 1.0,
                };
                self.shown.mix(group, &self.from, &self.target, t);
            }
        }
        self.drawn = self.shown;
        let ms = now.saturating_duration_since(self.animations_start).as_secs_f32() * 1000.0;
        for (a, frames) in self.animations.iter().zip(&self.frames) {
            let t = ms - a.delay;
            let total = a.ms * a.count;
            let (turn, mut p) = if frames.is_empty() || a.ms <= 0.0 || total <= 0.0 {
                continue;
            } else if t < 0.0 {
                self.running = true;
                if !a.keep_start {
                    continue;
                }
                (0.0, 0.0)
            } else if t < total {
                self.running = true;
                ((t / a.ms).floor(), (t / a.ms).fract())
            } else if a.keep_end {
                (a.count.ceil() - 1.0, 1.0)
            } else {
                continue;
            };
            if a.reverse != (a.alternate && turn % 2.0 == 1.0) {
                p = 1.0 - p;
            }
            for group in GROUPS {
                let mut named = frames.iter().filter(|f| f.mask & group != 0).peekable();
                if named.peek().is_none() {
                    continue;
                }
                // Sin paso en 0 % o 100 %, ahí va el estilo normal.
                let (mut a0, mut from, mut b1, mut to) = (0.0, &self.shown, 1.0, &self.shown);
                for f in named {
                    if f.at <= p {
                        (a0, from) = (f.at, &f.look);
                    } else {
                        (b1, to) = (f.at, &f.look);
                        break;
                    }
                }
                let t = if a0 >= 1.0 { 0.0 } else { ease(a.curve, (p - a0) / (b1 - a0)) };
                self.drawn.mix(group, from, to, t);
            }
        }
    }
}

/// Los efectos de un control: el suyo y los de `::before` y `::after`.
#[derive(Clone, Debug)]
pub(super) struct Slots {
    own: Effect,
    pseudo: [Option<Effect>; 2],
    clip: bool,
}

impl Slots {
    fn all(&self) -> impl Iterator<Item = &Effect> {
        std::iter::once(&self.own).chain(self.pseudo.iter().flatten())
    }

    fn all_mut(&mut self) -> impl Iterator<Item = &mut Effect> {
        std::iter::once(&mut self.own).chain(self.pseudo.iter_mut().flatten())
    }

    fn running(&self) -> bool {
        self.all().any(|f| f.running)
    }
}

/// Grupos de propiedades que nombra una regla.
fn mask_of(p: &StyleProps) -> u16 {
    let on = |set: bool, mask: u16| if set { mask } else { 0 };
    on(p.bg.is_some() || p.bg_start.is_some() || p.bg_end.is_some(), BG)
        | on(p.fg.is_some(), FG)
        | on(p.border.is_some() || p.border_width.is_some(), BORDER)
        | on(p.radius.is_some(), RADIUS)
        | on(p.shadow.is_some() || p.shadow_blur.is_some() || p.shadow_enabled.is_some() || p.inset.is_some(), SHADOW)
        | on(p.transform.is_some(), TRANSFORM)
        | on(p.opacity.is_some(), OPACITY)
        | on(p.edges.iter().any(Option::is_some), EDGES)
}

fn has_effect(r: &SkinRule) -> bool {
    let p = &r.props;
    r.pseudo != 0
        || p.transition.is_some()
        || p.transform.is_some()
        || p.animation.is_some()
        || p.opacity.is_some()
        || p.inset.is_some()
}

fn map_point(m: &[f32; 6], (x, y): (f32, f32)) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// Una matriz que aplasta la caja (`scale(0)`): GDI+ la rechaza.
pub(super) fn flat(m: &[f32; 6]) -> bool {
    (m[0] * m[3] - m[1] * m[2]).abs() < 1e-5
}

/// Rectángulo que encierra las esquinas de `x y w h` pasadas por `matrices`.
fn cover(mut corners: Vec<(f32, f32)>, m: &[f32; 6]) -> Vec<(f32, f32)> {
    corners.iter_mut().for_each(|p| *p = map_point(m, *p));
    corners
}

fn corners(x: f32, y: f32, w: f32, h: f32, pad: f32) -> Vec<(f32, f32)> {
    let (l, t, r, b) = (x - pad, y - pad, x + w + pad, y + h + pad);
    vec![(l, t), (r, t), (r, b), (l, b)]
}

impl GuiWindow {
    fn uses_effects(&self, ctl: &Control) -> bool {
        self.skin.rules.iter().any(|r| has_effect(r) && r.fits(ctl))
    }

    /// Estilo de `::before` (1) o `::after` (2), si la skin lo define.
    fn resolve_pseudo(&self, ctl: &Control, pseudo: u8) -> Option<Resolved> {
        let mut rules: Vec<&SkinRule> =
            self.skin.rules.iter().filter(|r| r.pseudo == pseudo && r.fits(ctl) && r.state_matches(ctl)).collect();
        if rules.is_empty() {
            return None;
        }
        rules.sort_by_key(|r| (r.specificity(), r.order));
        let mut st = default_style(&self.theme, &Control::new(ControlKind::Label, "", "", 0, 0, 0, 0));
        st.border_width = 0;
        rules.iter().for_each(|r| st.apply(&r.props));
        Some(st)
    }

    /// El efecto `old` puesto al día con el estilo `st`.
    fn next_effect(&self, old: Option<Effect>, st: &Resolved, side: i32, now: Instant) -> Effect {
        let target = Look::of(st, side);
        let animations = st.ext.animation.clone().unwrap_or_default();
        let mut fx = match old {
            Some(fx) if fx.target == target && fx.animations == animations => {
                return Effect { gradient: st.ext.gradient.clone(), ..fx };
            }
            Some(mut fx) => {
                if fx.target != target {
                    fx.from = fx.shown;
                    fx.target = target;
                    fx.start = now;
                    fx.transitions = st.ext.transition.clone().unwrap_or_default();
                }
                if fx.animations != animations {
                    fx.animations_start = now;
                }
                fx
            }
            // Recién aparece: directo a su estado, sin transición.
            None => Effect {
                from: target,
                target,
                shown: target,
                drawn: target,
                start: now,
                transitions: Vec::new(),
                animations: Vec::new(),
                frames: Vec::new(),
                animations_start: now,
                running: false,
                gradient: None,
            },
        };
        fx.frames = animations
            .iter()
            .map(|a| {
                let steps = self.skin.keyframes.get(&a.name).map(Vec::as_slice).unwrap_or_default();
                let frame = |(at, props): &(f32, StyleProps)| {
                    let mut at_step = st.clone();
                    at_step.apply(props);
                    Frame { at: *at, mask: mask_of(props), look: Look::of(&at_step, side) }
                };
                steps.iter().map(frame).collect()
            })
            .collect();
        fx.animations = animations;
        fx.gradient = st.ext.gradient.clone();
        fx.advance(now);
        fx
    }

    /// Compara cada control con lo que se está mostrando y arranca los efectos
    /// de los que cambiaron de estado. Corre antes de pintar.
    pub(super) fn sync_effects(&mut self, now: Instant) {
        if self.effects.is_empty() && !self.skin.rules.iter().any(has_effect) {
            return;
        }
        let mut old = std::mem::take(&mut self.effects);
        let mut next = HashMap::new();
        let panels = self.panels.iter().filter(|p| p.visible).map(|p| &p.geom);
        for c in self.controls.iter().chain(panels) {
            if !c.visible || c.panel_hidden || !self.uses_effects(c) {
                continue;
            }
            let (own, [before, after]) = match old.remove(&c.id) {
                Some(s) => (Some(s.own), s.pseudo),
                None => (None, [None, None]),
            };
            let side = c.w.min(c.h);
            let st = self.resolve(c);
            let layer = |n: u8, old| self.resolve_pseudo(c, n).map(|st| self.next_effect(old, &st, side, now));
            let slots = Slots {
                own: self.next_effect(own, &st, side, now),
                pseudo: [layer(1, before), layer(2, after)],
                clip: st.ext.clip == Some(true),
            };
            next.insert(c.id.clone(), slots);
        }
        self.effects = next;
        if !self.effects_timer && !self.hwnd.is_null() && self.effects.values().any(Slots::running) {
            self.effects_timer = unsafe {
                SetTimer(self.hwnd, EFFECTS_TIMER_ID, EFFECTS_FRAME_MS, std::ptr::null_mut()) != 0
            };
        }
    }

    /// Un cuadro: avanza lo que se mueve y repinta solo esa zona.
    pub(super) fn tick_effects(&mut self, now: Instant) {
        let moving: Vec<usize> = (0..self.controls.len())
            .filter(|&i| self.effects.get(&self.controls[i].id).is_some_and(Slots::running))
            .collect();
        let before: Vec<_> = moving.iter().map(|&i| self.painted_bounds(&self.controls[i])).collect();
        let panels: Vec<usize> = (0..self.panels.len())
            .filter(|&i| self.effects.get(&self.panels[i].id).is_some_and(Slots::running))
            .collect();
        for fx in self.effects.values_mut().flat_map(Slots::all_mut).filter(|f| f.running) {
            fx.advance(now);
        }
        for &i in &panels {
            self.invalidate_rect(self.panel_area(i));
        }
        let top = if self.has_custom_title_bar() { CUSTOM_TITLE_BAR_HEIGHT } else { 0 };
        for (&i, a) in moving.iter().zip(before) {
            let b = self.painted_bounds(&self.controls[i]);
            let rc = RECT {
                left: a.left.min(b.left),
                top: a.top.min(b.top) + top,
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom) + top,
            };
            if !self.hwnd.is_null() {
                unsafe { InvalidateRect(self.hwnd, &rc, 0) };
            }
        }
        if !self.effects.values().any(Slots::running) {
            self.effects_timer = false;
            if !self.hwnd.is_null() {
                unsafe { KillTimer(self.hwnd, EFFECTS_TIMER_ID) };
            }
        }
    }

    /// Reemplaza el estilo del estado por el del cuadro actual.
    pub(super) fn show_effect(&self, ctl: &Control, st: &mut Resolved) {
        if let Some(fx) = self.effects.get(&ctl.id).map(|s| &s.own).filter(|f| f.running || f.drawn != f.target) {
            fx.drawn.put(st);
        }
    }

    /// Opacidad y matriz de un panel con efectos.
    pub(super) fn panel_look(&self, p: &Panel) -> Option<(f32, Option<[f32; 6]>)> {
        let look = &self.effects.get(&p.id)?.own.drawn;
        let (x, y, w, h) = p.rect();
        Some((look.opacity, look.matrix(x as f32, y as f32, w as f32, h as f32).filter(|m| !flat(m))))
    }

    /// Los efectos que alcanzan a `ctl`, de afuera hacia adentro: los de las
    /// tarjetas que lo contienen y los suyos.
    ///
    /// shortcut: "contenido" es estar entero dentro de la caja, porque el
    /// layout llega aplanado; guardar el padre si algún día se solapan.
    fn holders(&self, ctl: &Control) -> Vec<(&Control, &Look)> {
        if self.effects.is_empty() {
            return Vec::new();
        }
        let mut chain = Vec::new();
        for c in &self.controls {
            let own = c.id == ctl.id;
            let holds = own
                || (c.arkui_container
                    && c.panel == ctl.panel
                    && c.x <= ctl.x
                    && c.y <= ctl.y
                    && c.x + c.w >= ctl.x + ctl.w
                    && c.y + c.h >= ctl.y + ctl.h);
            if holds {
                if let Some(s) = self.effects.get(&c.id) {
                    chain.push((c, &s.own.drawn));
                }
            }
            if own {
                break; // lo que sigue se pinta encima: no lo contiene
            }
        }
        chain
    }

    /// Matrices que mueven a `ctl`, de afuera hacia adentro.
    pub(super) fn effect_chain(&self, ctl: &Control) -> Vec<[f32; 6]> {
        let matrix = |(c, look): (&Control, &Look)| look.matrix(c.x as f32, c.y as f32, c.w as f32, c.h as f32);
        self.holders(ctl).into_iter().filter_map(matrix).collect()
    }

    /// `opacity` de `ctl` por la de las tarjetas que lo contienen.
    pub(super) fn group_opacity(&self, ctl: &Control) -> f32 {
        self.holders(ctl).iter().map(|(_, look)| look.opacity).product()
    }

    /// Rectángulo que ensucia un control: caja, sombra, anillo de foco y sus
    /// `::before` / `::after`, ya movidos por `transform`.
    pub(super) fn painted_bounds(&self, ctl: &Control) -> RECT {
        let (x, y, w, h) = (ctl.x as f32, ctl.y as f32, ctl.w as f32, ctl.h as f32);
        let slots = self.effects.get(&ctl.id);
        // Sin efectos no se sabe la sombra sin resolver el estilo. `shadow` no
        // pinta más de 16 px y la mueve `shadow-offset`.
        // shortcut: un `shadow-offset` de más de 80 px quedaría cortado.
        let mut points = corners(x, y, w, h, slots.map_or(96.0, |s| s.own.drawn.spill()));
        for look in slots.iter().flat_map(|s| s.pseudo.iter().flatten()).map(|f| &f.drawn) {
            let (px, py, pw, ph) = look.place(x, y, w, h);
            let box_ = corners(px, py, pw.max(0.0), ph.max(0.0), look.spill());
            points.extend(match look.matrix(px, py, pw, ph) {
                Some(m) => cover(box_, &m),
                None => box_,
            });
        }
        for m in self.effect_chain(ctl).iter().rev() {
            points = cover(points, m);
        }
        let fold = |f: fn(f32, f32) -> f32, pick: fn(&(f32, f32)) -> f32| {
            points.iter().map(pick).reduce(f).unwrap_or(0.0)
        };
        RECT {
            left: fold(f32::min, |p| p.0).floor() as i32,
            top: fold(f32::min, |p| p.1).floor() as i32,
            right: fold(f32::max, |p| p.0).ceil() as i32,
            bottom: fold(f32::max, |p| p.1).ceil() as i32,
        }
    }

    /// El control no toca la zona que se repinta.
    pub(super) fn outside(&self, ctl: &Control, clip: RECT) -> bool {
        let b = self.painted_bounds(ctl);
        b.right <= clip.left || b.left >= clip.right || b.bottom <= clip.top || b.top >= clip.bottom
    }

    /// Lo que va entre el fondo y el texto: sombra interior, `::before` y
    /// `::after`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_layers(&self, g: &Graphics, ctl: &Control, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        let Some(slots) = self.effects.get(&ctl.id) else { return };
        let own = &slots.own.drawn;
        let depth = own.inset.round() as i32;
        for i in 0..depth {
            let k = 1.0 - i as f32 / depth as f32;
            let (d, color) = (i as f32, fade(own.inset_color, k * k));
            g.stroke_round_rect(x + d, y + d, w - d * 2.0, h - d * 2.0, (radius - d).max(0.0), 1.5, color);
        }
        if slots.pseudo.iter().all(Option::is_none) {
            return;
        }
        if slots.clip {
            g.clip_rect(x, y, w, h);
        }
        for fx in slots.pseudo.iter().flatten() {
            let look = &fx.drawn;
            let opacity = look.opacity;
            let (px, py, pw, ph) = look.place(x, y, w, h);
            let matrix = look.matrix(px, py, pw, ph);
            if pw <= 0.0 || ph <= 0.0 || opacity <= 0.0 || matrix.as_ref().is_some_and(flat) {
                continue;
            }
            if let Some(m) = matrix {
                g.push_transform(&[m]);
            }
            let r = look.radius.min(pw.min(ph) * 0.5);
            if look.blur >= 1.0 {
                let (blur, dy) = (look.blur.round() as i32, look.dy.round() as i32);
                g.shadow_round_rect(px, py, pw, ph, r, blur, dy, fade(look.shadow, opacity));
            }
            let [a, b] = look.bg.map(|c| fade(c, opacity));
            match &fx.gradient {
                Some(grad) if grad.radial => {
                    // CSS llega a las esquinas: 1,41 veces la elipse inscripta.
                    let (inner, outer) = (grad.stops[0].1, grad.stops[grad.stops.len() - 1]);
                    let reach = outer.0 * std::f32::consts::SQRT_2;
                    let (ew, eh) = (pw * reach, ph * reach);
                    g.clip_rect(px, py, pw, ph);
                    g.fill_radial(
                        px + (pw - ew) * 0.5,
                        py + (ph - eh) * 0.5,
                        ew,
                        eh,
                        fade(inner, opacity),
                        fade(outer.1, opacity),
                    );
                    g.reset_clip();
                }
                Some(grad) => {
                    let stops: Vec<_> = grad.stops.iter().map(|(at, c)| (*at, fade(*c, opacity))).collect();
                    g.fill_round_rect_stops(px, py, pw, ph, r, grad.angle, &stops);
                }
                None if a != b => g.fill_round_rect_gradient_tb(px, py, pw, ph, r, r, a, b),
                None if alpha_of(a) > 0 => g.fill_round_rect(px, py, pw, ph, r, a),
                None => {}
            }
            g.stroke_round_rect(px, py, pw, ph, r, look.border_width, fade(look.border, opacity));
            if matrix.is_some() {
                g.reset_clip();
            }
        }
        if slots.clip {
            g.reset_clip();
        }
    }

    /// `:hover` de textos, imágenes y tarjetas con efectos. No reciben el mouse
    /// (`hit` los saltea), así que se marcan aparte y sin avisar al script.
    pub(super) fn hover_effects(&mut self, at: Option<(i32, i32)>) {
        if self.effects.is_empty() {
            return;
        }
        let mut changed = false;
        for i in 0..self.controls.len() {
            let c = &self.controls[i];
            if c.kind.interactive() || !self.effects.contains_key(&c.id) {
                continue;
            }
            let want = at.is_some_and(|(x, y)| {
                c.visible
                    && !c.panel_hidden
                    && c.contains(x, y)
                    && self.clip_parent_contains(c, x, y)
                    && self.reachable(c, x, y)
            });
            if c.hovered != want {
                self.controls[i].hovered = want;
                changed = true;
            }
        }
        if changed {
            self.invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn window(skin: &str) -> GuiWindow {
        let mut win = GuiWindow::new("t", 300, 200);
        win.skin = Skin::parse(skin);
        win.controls.push(Control::new(ControlKind::Button, "b", "Hola", 100, 50, 100, 40));
        win
    }

    #[test]
    fn reads_transform_and_transition() {
        let (skin, warnings) = Skin::parse_with_warnings(
            ".a { transform: perspective(1px) translateZ(0) translate(2px, -4px) rotate(.5turn) scale(1.1); \
             -webkit-transform: scale(9); \
             transition: background-color .3s, transform 200ms cubic-bezier(0.47, 2.02, 0.31, -0.36) 50ms; }\n\
             .b { transition-duration: 0.3s; transition-property: transform, color; }",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let t = skin.rules[0].props.transform.unwrap();
        assert_eq!((t.x, t.y, t.rotate, t.scale_x, t.scale_y), (2.0, -4.0, 180.0, 1.1, 1.1));
        let list = skin.rules[0].props.transition.clone().unwrap();
        assert_eq!((list[0].mask, list[0].ms, list[0].delay), (BG, 300.0, 0.0));
        assert_eq!((list[1].mask, list[1].ms, list[1].delay), (TRANSFORM, 200.0, 50.0));
        assert_eq!(list[1].curve, [0.47, 2.02, 0.31, -0.36]);
        let long = skin.rules[1].props.transition.clone().unwrap();
        assert_eq!((long[0].mask, long[0].ms), (TRANSFORM | FG, 300.0));
    }

    #[test]
    fn warns_about_what_it_cannot_do() {
        let (skin, warnings) = Skin::parse_with_warnings(
            ".a { transform: rotate3d(1, 1, 1, 45deg); transition: filter 1s, color 1s; }",
        );
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(skin.rules[0].props.transform.is_none());
        assert_eq!(skin.rules[0].props.transition.as_ref().unwrap().len(), 1, "color sigue valiendo");
    }

    #[test]
    fn curves_start_at_zero_and_end_at_one() {
        for name in ["ease", "linear", "ease-in", "ease-out", "ease-in-out"] {
            let c = curve(name).unwrap();
            assert!(ease(c, 0.0).abs() < 0.001 && (ease(c, 1.0) - 1.0).abs() < 0.001, "{name}");
        }
        assert!((ease(curve("linear").unwrap(), 0.3) - 0.3).abs() < 0.001);
    }

    #[test]
    fn matrix_turns_around_the_centre() {
        let t = Transform { rotate: 90.0, scale_x: 2.0, ..Transform::default() };
        let m = t.matrix(50.0, 50.0);
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        assert!(near(map_point(&m, (50.0, 50.0)), (50.0, 50.0)));
        // Derecha -> abajo (horario) y al doble de distancia.
        assert!(near(map_point(&m, (60.0, 50.0)), (50.0, 70.0)));
    }

    #[test]
    fn hover_goes_and_comes_back_little_by_little() {
        let mut win = window(
            "button { background: #000000; transition: all 100ms linear; } \
             button:hover { background: #FFFFFF; transform: scale(1.2); }",
        );
        let t0 = Instant::now();
        win.sync_effects(t0);
        assert!(!win.effects["b"].own.running, "al aparecer no anima");
        win.controls[0].hovered = true;
        win.sync_effects(t0);
        assert_eq!(win.effects["b"].own.shown.bg[0], 0xFF00_0000);
        win.tick_effects(t0 + Duration::from_millis(50));
        let half = win.effects["b"].own.shown;
        assert!((half.transform.scale_x - 1.1).abs() < 0.01, "{half:?}");
        assert!((126..=129).contains(&(half.bg[0] & 0xFF)), "{half:?}");
        // Sale antes de terminar: vuelve desde donde estaba, sin salto.
        win.controls[0].hovered = false;
        let t1 = t0 + Duration::from_millis(50);
        win.sync_effects(t1);
        assert_eq!(win.effects["b"].own.shown, half);
        win.tick_effects(t1 + Duration::from_millis(110));
        assert!(!win.effects["b"].own.running);
        assert!(win.effect_chain(&win.controls[0]).is_empty());
    }

    #[test]
    fn a_card_takes_its_children_along_and_hovers() {
        let mut win = window(".card { transition: transform 100ms; } .card:hover { transform: translateY(-10px); }");
        let mut card = Control::new(ControlKind::GroupBox, "card", "", 80, 20, 150, 100);
        card.class = Some("card".into());
        card.arkui_container = true;
        win.controls.insert(0, card);
        let t0 = Instant::now();
        win.sync_effects(t0);
        win.hover_effects(Some((110, 60)));
        // El botón de adentro toma el hover sin quitárselo a la tarjeta.
        win.set_hover(Some("b"));
        assert!(win.controls[0].hovered && win.controls[1].hovered);
        win.sync_effects(t0);
        win.tick_effects(t0 + Duration::from_millis(200));
        let chain = win.effect_chain(&win.controls[1]);
        assert_eq!(map_point(&chain[0], (100.0, 50.0)), (100.0, 40.0));
        win.hover_effects(None);
        assert!(!win.controls[0].hovered);
    }

    #[test]
    fn a_skin_without_effects_does_nothing() {
        let mut win = window("button { background: #112233; } button:hover { background: #445566; }");
        win.controls[0].hovered = true;
        win.sync_effects(Instant::now());
        assert!(win.effects.is_empty());
    }

    #[test]
    fn keyframes_play_wait_and_repeat() {
        let mut win = window(
            "@keyframes latir { 50%, 75% { transform: scale(2); } }\n\
             @-webkit-keyframes latir { to { transform: scale(9); } }\n\
             button:hover { animation: latir 100ms linear 50ms infinite; }",
        );
        assert_eq!(win.skin.keyframes["latir"].len(), 2);
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        win.sync_effects(t0);
        win.controls[0].hovered = true;
        win.sync_effects(t0);
        let scale = |win: &GuiWindow| win.effects["b"].own.drawn.transform.scale_x;
        for (ms, want) in [(40, 1.0), (75, 1.5), (110, 2.0), (175, 1.5), (1110, 2.0)] {
            win.tick_effects(at(ms));
            assert!((scale(&win) - want).abs() < 0.02, "{ms} ms: {}", scale(&win));
        }
        win.controls[0].hovered = false;
        win.sync_effects(at(1110));
        assert!(!win.effects["b"].running() && scale(&win) == 1.0);
    }

    #[test]
    fn long_animation_properties_and_fill() {
        let mut win = window(
            "@keyframes a { to { opacity: 0; } } @keyframes b { from { top: 0; } to { top: 10px; } }\n\
             button { animation-name: a, b; animation-duration: .1s, .2s; animation-fill-mode: forwards; \
             animation-direction: normal, reverse; animation-timing-function: linear; }",
        );
        let t0 = Instant::now();
        win.sync_effects(t0);
        win.tick_effects(t0 + Duration::from_millis(150));
        let look = win.effects["b"].own.drawn;
        assert_eq!(look.opacity, 0.0, "queda en el final");
        assert!((look.edges[0].unwrap().px - 2.5).abs() < 0.05, "al revés: {look:?}");
    }

    /// `animation-delay` o `transition-timing-function` en otra regla ajustan
    /// la animación que ya había; antes la borraban.
    #[test]
    fn longhands_of_another_rule_complete_the_shorthand() {
        let win = window(
            "button { animation: a 400ms linear both; transition: transform 500ms; }\n\
             .x { animation-delay: 120ms; transition-timing-function: linear; }\n\
             .y { animation: b 1s; animation-delay: 5ms; }",
        );
        let mut c = win.controls[0].clone();
        c.class = Some("x".into());
        let st = win.resolve(&c).ext;
        let a = &st.animation.unwrap()[0];
        assert_eq!((a.name.as_str(), a.ms, a.delay, a.keep_start), ("a", 400.0, 120.0, true));
        let t = &st.transition.unwrap()[0];
        assert_eq!((t.ms, t.mask, t.curve), (500.0, TRANSFORM, [0.0, 0.0, 1.0, 1.0]));
        c.class = Some("y".into());
        let a = &win.resolve(&c).ext.animation.unwrap()[0];
        assert_eq!((a.name.as_str(), a.ms, a.delay, a.keep_start), ("b", 1000.0, 5.0, false));
    }

    #[test]
    fn before_is_a_box_of_its_own() {
        let (skin, warnings) = Skin::parse_with_warnings(
            "button, .otro { background: #112233; }\n\
             button::before { content: \"\"; position: absolute; z-index: -1; left: 0; right: 100%; bottom: 0; \
             height: 4px; background: #FF0000; transition: right 100ms linear; }\n\
             button:hover:before, button:focus:before { right: 0; }",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(skin.rules.len(), 5);
        let mut win = window("");
        win.skin = skin;
        let t0 = Instant::now();
        win.sync_effects(t0);
        assert_eq!(win.resolve(&win.controls[0]).bg, Some(0xFF11_2233), "no pinta al control");
        win.controls[0].hovered = true;
        win.sync_effects(t0);
        win.tick_effects(t0 + Duration::from_millis(50));
        let look = win.effects["b"].pseudo[0].as_ref().unwrap().drawn;
        let (x, y, w, h) = look.place(100.0, 50.0, 100.0, 40.0);
        assert!((x, y, h) == (100.0, 86.0, 4.0) && (w - 50.0).abs() < 0.01, "{x} {y} {w} {h}");
    }

    #[test]
    fn reads_gradients_shadows_and_origin() {
        let g = parse_gradient("linear-gradient(to right, #ffffff, rgba(0, 0, 0, .5) 30%, #000000)").unwrap();
        assert!((g.angle - 90.0).abs() < 0.01);
        assert_eq!(g.stops, [(0.0, 0xFFFF_FFFF), (0.3, 0x8000_0000), (1.0, 0xFF00_0000)]);
        let (skin, warnings) = Skin::parse_with_warnings(
            ".a { box-shadow: inset 0 0 8px rgba(0,0,0,0.6), 0 3px 9px #112233; transform-origin: 0 100%; }",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let p = &skin.rules[0].props;
        assert_eq!((p.inset, p.shadow_blur, p.shadow_offset), (Some((8, 0x9900_0000)), Some(9), Some(3)));
        assert_eq!(p.origin.unwrap().1.pct, 100.0);
    }

    #[test]
    fn bounds_include_what_sticks_out() {
        let mut win = window("button::after { content: \"\"; left: 0; top: -30px; width: 10px; height: 10px; background: #000; }");
        win.sync_effects(Instant::now());
        assert!(win.painted_bounds(&win.controls[0]).top <= 20);
    }

    /// La `opacity` de una tarjeta alcanza a lo de adentro, sea del tipo que
    /// sea, y no a lo de afuera; vale también con la barra de título corrida.
    #[test]
    fn card_opacity_reaches_its_children() {
        const W: i32 = 200;
        const H: i32 = 120;
        let shot = |opacity: &str, dy: f32| {
            let mut win = GuiWindow::new("t", W, H);
            win.skin = Skin::parse(&format!(
                "window {{ background: #FFFFFF; }} .card {{ background: #000000; border-width: 0; radius: 0; opacity: {opacity}; }}\n\
                 .rojo {{ background: #FF0000; border-width: 0; radius: 0; shadow: none; }}"
            ));
            let mut add = |kind, id: &str, class: &str, x, y, w, h| {
                let mut c = Control::new(kind, id, "", x, y, w, h);
                c.class = Some(class.into());
                c.arkui_container = kind == ControlKind::GroupBox;
                win.controls.push(c);
            };
            add(ControlKind::GroupBox, "card", "card", 10, 10, 100, 80);
            add(ControlKind::Button, "in", "rojo", 20, 20, 40, 30);
            add(ControlKind::ListBox, "list", "rojo", 65, 20, 40, 60);
            add(ControlKind::Button, "out", "rojo", 130, 20, 40, 30);
            win.sync_effects(Instant::now());
            unsafe {
                let screen = ark_win::GetDC(std::ptr::null_mut());
                let mem = ark_win::CreateCompatibleDC(screen);
                let bmp = ark_win::CreateCompatibleBitmap(screen, W, H);
                let old = ark_win::SelectObject(mem, bmp);
                {
                    let g = Graphics::from_hdc(mem).unwrap();
                    g.translate(0.0, dy);
                    win.draw(&g, &mut RenderCache::default(), W, H);
                }
                let out = [(15, 85), (40, 35), (85, 70), (150, 35)].map(|(x, y)| ark_win::GetPixel(mem, x, y + dy as i32));
                ark_win::SelectObject(mem, old);
                ark_win::DeleteObject(bmp);
                ark_win::DeleteDC(mem);
                ark_win::ReleaseDC(std::ptr::null_mut(), screen);
                out.map(|c| [c & 255, c >> 8 & 255, c >> 16 & 255])
            }
        };
        for dy in [0.0, 20.0] {
            assert_eq!(shot("0", dy), [[255; 3], [255; 3], [255; 3], [255, 0, 0]]);
            let [card, button, list, out] = shot("0.5", dy);
            let near = |c: [u32; 3], want: [u32; 3]| c.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3);
            // Mitad blanco y negro; el rojo, mezclado con esa tarjeta gris.
            assert!(near(card, [128; 3]), "{card:?}");
            assert!(near(button, [191, 64, 64]) && near(list, [191, 64, 64]), "{button:?} {list:?}");
            assert_eq!(out, [255, 0, 0]);
        }
    }

    /// Cada efecto del demo 37 ensucia solo la zona que `tick_effects` repinta;
    /// si no, dejaría restos en la ventana.
    #[test]
    fn demo_effects_stay_inside_their_bounds() {
        const W: i32 = 130;
        const H: i32 = 84;
        let text = include_str!("../fixtures/efectos-css.arkskin");
        let (skin, warnings) = Skin::parse_with_warnings(text);
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut classes: Vec<String> = skin.rules.iter().filter(|r| has_effect(r)).filter_map(|r| r.class.clone()).collect();
        classes.sort();
        classes.dedup();
        assert!(classes.len() >= 75, "{}", classes.len());
        let screen = unsafe { ark_win::GetDC(std::ptr::null_mut()) };
        let mem = unsafe { ark_win::CreateCompatibleDC(screen) };
        let bmp = unsafe { ark_win::CreateCompatibleBitmap(screen, W, H) };
        let old = unsafe { ark_win::SelectObject(mem, bmp) };
        let mut bad = Vec::new();
        for class in &classes {
            let mut win = GuiWindow::new("t", W, H);
            win.skin = skin.clone();
            let mut c = Control::new(ControlKind::Button, "b", "Hola", 35, 28, 60, 28);
            c.class = Some(class.clone());
            win.controls.push(c);
            let t0 = Instant::now();
            win.sync_effects(t0);
            // El cuadro anterior también se repinta.
            let mut a = win.painted_bounds(&win.controls[0]);
            win.controls[0].hovered = true;
            win.sync_effects(t0);
            for ms in [120, 400] {
                win.tick_effects(t0 + Duration::from_millis(ms));
                let now = win.painted_bounds(&win.controls[0]);
                let b = RECT {
                    left: a.left.min(now.left),
                    top: a.top.min(now.top),
                    right: a.right.max(now.right),
                    bottom: a.bottom.max(now.bottom),
                };
                a = b;
                let mut cache = win.cache.take().unwrap_or_default();
                win.draw(&Graphics::from_hdc(mem).unwrap(), &mut cache, W, H);
                win.cache = Some(cache);
                // Afuera solo puede haber fondo de ventana (y su marco de 1 px).
                let pixel = |x, y| unsafe { ark_win::GetPixel(mem, x, y) };
                let back = pixel(3, 3);
                let outside = (0..W * H).map(|i| (i % W, i / W)).find(|&(x, y)| {
                    let frame = x == 0 || y == 0 || x == W - 1 || y == H - 1;
                    !frame && (x < b.left || x >= b.right || y < b.top || y >= b.bottom) && pixel(x, y) != back
                });
                if let Some(at) = outside {
                    bad.push(format!("{class} a los {ms} ms en {at:?}"));
                }
            }
        }
        unsafe {
            ark_win::SelectObject(mem, old);
            ark_win::DeleteObject(bmp);
            ark_win::DeleteDC(mem);
            ark_win::ReleaseDC(std::ptr::null_mut(), screen);
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
