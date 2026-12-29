//! `backdrop-filter: blur(20px) saturate(1.4)`: vidrio esmerilado.
//!
//! Lee lo que ya se pintó debajo de la caja, lo achica, lo desenfoca y lo
//! vuelve a poner recortado a sus esquinas. Encima va el `background`, que
//! conviene que sea semitransparente.

use ark_win::gdiplus::{Graphics, Image};
use std::cell::RefCell;

/// left, top, right, bottom en píxeles del lienzo.
pub type Box4 = [i32; 4];

/// Lo que hay detrás de cada vidrio, para rehacer solo la parte que cambió: en
/// el lienzo ya está tapado por el propio vidrio.
#[derive(Default)]
struct Store {
    /// Zona que se está pintando; `None` = no hay ventana (una prueba).
    dirty: Option<Box4>,
    /// El lienzo de la ventana: un vidrio dentro de una capa no se guarda.
    canvas: usize,
    /// Su medida: uno nuevo puede repetir la dirección del anterior.
    size: (i32, i32),
    behind: Vec<Behind>,
}

struct Behind {
    /// Caja del vidrio y radio de desenfoque.
    key: (Box4, i32),
    pixels: Vec<u32>,
    /// Se actualizó en la última pasada que lo tocó.
    fresh: bool,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
}

fn grown(b: Box4, m: i32) -> Box4 {
    [b[0] - m, b[1] - m, b[2] + m, b[3] + m]
}

fn cut(a: Box4, b: Box4) -> Option<Box4> {
    let c = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (c[0] < c[2] && c[1] < c[3]).then_some(c)
}

fn join(a: Box4, b: Box4) -> Box4 {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Antes de pintar `dirty`: devuelve la zona que hay que pintar para que los
/// vidrios queden bien. `glasses` va de atrás hacia adelante.
pub fn begin(canvas: usize, size: (i32, i32), dirty: Box4, glasses: &[(Box4, i32)]) -> Box4 {
    let all = [0, 0, size.0, size.1];
    let glasses: Vec<_> = glasses.iter().filter_map(|&(b, blur)| Some((cut(b, all)?, blur))).collect();
    STORE.with(|s| {
        let s = &mut *s.borrow_mut();
        if (s.canvas, s.size) != (canvas, size) {
            s.behind.clear();
            (s.canvas, s.size) = (canvas, size);
        }
        s.behind.retain(|b| b.fresh && glasses.contains(&b.key));
        let mut out = dirty;
        // Lo que cambió atrás se nota hasta `reach` más allá, dentro del vidrio.
        for key in &glasses {
            if s.behind.iter().any(|b| b.key == *key) {
                if let Some(changed) = cut(grown(out, reach(key.1)), key.0) {
                    out = join(out, changed);
                }
            }
        }
        // Uno nuevo se lee entero, con su margen.
        let mut new: Vec<_> = glasses.iter().filter(|k| !s.behind.iter().any(|b| b.key == **k)).collect();
        while let Some(i) = new.iter().position(|k| cut(out, grown(k.0, reach(k.1))).is_some()) {
            let k = new.swap_remove(i);
            out = join(out, grown(k.0, reach(k.1)));
        }
        let out = cut(out, all).unwrap_or(dirty);
        for b in &mut s.behind {
            b.fresh &= cut(out, b.key.0).is_none();
        }
        s.dirty = Some(out);
        out
    })
}

/// Terminó la pasada.
pub fn end() {
    STORE.with(|s| s.borrow_mut().dirty = None);
}

/// Cuánto más allá de la caja llega el desenfoque.
pub fn reach(blur: i32) -> i32 {
    blur * 2
}

/// `blur(20px) saturate(1.4)` → `(20, 1.4)`. `none` = `(0, 1)`.
pub fn parse(value: &str) -> Result<(i32, f32), String> {
    let (mut blur, mut saturate) = (0, 1.0);
    for part in value.split(')').map(str::trim).filter(|p| !p.is_empty() && *p != "none") {
        let number = |s: &str| {
            let (s, unit) = s.trim().strip_suffix('%').map_or((s.trim(), 1.0), |s| (s, 0.01));
            s.trim_end_matches("px").trim().parse::<f32>().ok().filter(|v| *v >= 0.0).map(|v| v * unit)
        };
        match part.split_once('(').and_then(|(name, v)| Some((name.trim(), number(v)?))) {
            Some(("blur", v)) => blur = v.min(100.0).round() as i32,
            Some(("saturate", v)) => saturate = v,
            _ => return Err(format!("unsupported backdrop-filter `{part})`")),
        }
    }
    Ok((blur, saturate))
}

/// Desenfoca lo que hay bajo la caja (coordenadas del dibujo).
#[allow(clippy::too_many_arguments)]
pub fn paint(g: &Graphics, x: f32, y: f32, w: f32, h: f32, radius: f32, blur: i32, saturate: f32) {
    // Sin acceso a los píxeles (impresora) queda solo el `background`.
    let Some((pixels, cw, ch)) = g.canvas() else { return };
    let (ox, oy) = g.to_device(0.0, 0.0);
    let scale = g.scale();
    let left = ((ox + x * scale + 0.01).floor() as i32).max(0);
    let top = ((oy + y * scale + 0.01).floor() as i32).max(0);
    let right = ((ox + (x + w) * scale - 0.01).ceil() as i32).min(cw);
    let bottom = ((oy + (y + h) * scale - 0.01).ceil() as i32).min(ch);
    if left >= right || top >= bottom || w <= 0.0 || h <= 0.0 {
        return;
    }
    // La zona leída sale de la caja para que el borde también se mezcle.
    let m = reach(blur);
    let area = cut(grown([left, top, right, bottom], m), [0, 0, cw, ch]).unwrap_or([0; 4]);
    let aw = area[2] - area[0];
    let key = ([left, top, right, bottom], blur);
    let (dirty, kept) = STORE.with(|s| {
        let s = &mut *s.borrow_mut();
        let dirty = s.dirty.filter(|_| s.canvas == pixels as usize);
        let at = dirty.and_then(|_| s.behind.iter().position(|b| b.key == key));
        (dirty, at.map(|i| s.behind.swap_remove(i).pixels))
    });
    // De lo guardado se renueva la zona recién pintada; lo demás ya es vidrio.
    let renew = if kept.is_some() { dirty.and_then(|d| cut(d, area)) } else { Some(area) };
    let mut behind = kept.unwrap_or_else(|| vec![0; (aw * (area[3] - area[1])) as usize]);
    if let Some(z) = renew {
        for y in z[1]..z[3] {
            let to = ((y - area[1]) * aw + z[0] - area[0]) as usize;
            let line = &mut behind[to..][..(z[2] - z[0]) as usize];
            // SAFETY: la zona está dentro del lienzo (`cw` x `ch`).
            unsafe { std::ptr::copy_nonoverlapping(pixels.add((y * cw + z[0]) as usize), line.as_mut_ptr(), line.len()) };
        }
    }
    let seen = dirty.map_or(Some(key.0), |d| cut(d, key.0));
    if let Some(seen) = seen {
        let image = blurred(&behind, area, seen, blur, saturate);
        // SAFETY: `image` vive hasta después de soltar la imagen.
        if let Some(image) = unsafe { Image::from_rgb(seen[2] - seen[0], seen[3] - seen[1], image.as_ptr()) } {
            // La imagen está en píxeles de pantalla: se pinta sin la escala.
            let undo = [1.0 / scale, 0.0, 0.0, 1.0 / scale, -ox / scale, -oy / scale];
            g.push_transform(&[undo]);
            g.fill_round_rect_image(
                ox + x * scale, oy + y * scale, w * scale, h * scale, radius * scale, &image, seen[0] as f32, seen[1] as f32,
            );
            g.reset_clip();
        }
    }
    if dirty.is_some() {
        STORE.with(|s| s.borrow_mut().behind.push(Behind { key, pixels: behind, fresh: true }));
    }
}

/// La parte `seen` del vidrio. `behind` son los píxeles de `area`.
fn blurred(behind: &[u32], area: Box4, seen: Box4, blur: i32, saturate: f32) -> Vec<u32> {
    let [left, top, right, bottom] = seen;
    let step = (blur / 5).clamp(1, 8);
    // Siempre sobre la misma cuadrícula, para que las partes empalmen.
    let near = cut(grown(seen, reach(blur)), area).unwrap_or(area);
    let sx0 = area[0] + (near[0] - area[0]) / step * step;
    let sy0 = area[1] + (near[1] - area[1]) / step * step;
    let (sx1, sy1) = (near[2], near[3]);
    let (sw, sh) = ((sx1 - sx0 + step - 1) / step, (sy1 - sy0 + step - 1) / step);
    let mut small = vec![[0f32; 3]; (sw * sh) as usize];
    for (i, out) in small.iter_mut().enumerate() {
        let (cx, cy) = (sx0 + i as i32 % sw * step, sy0 + i as i32 / sw * step);
        let mut n = 0f32;
        for py in cy..(cy + step).min(sy1) {
            for px in cx..(cx + step).min(sx1) {
                let c = behind[((py - area[1]) * (area[2] - area[0]) + px - area[0]) as usize];
                out[0] += (c >> 16 & 0xFF) as f32;
                out[1] += (c >> 8 & 0xFF) as f32;
                out[2] += (c & 0xFF) as f32;
                n += 1.0;
            }
        }
        *out = out.map(|v| v / n);
    }
    // Tres pasadas de caja se parecen a una gaussiana de ese desvío.
    let r = ((blur as f32 / step as f32 * 1.88 - 1.0) / 2.0).round().max(1.0) as i32;
    for _ in 0..3 {
        small = box_blur(&small, sw, sh, r);
        small = box_blur(&small, sh, sw, r);
    }
    for c in &mut small {
        let gray = c[0] * 0.213 + c[1] * 0.715 + c[2] * 0.072;
        *c = c.map(|v| (gray + (v - gray) * saturate).clamp(0.0, 255.0));
    }
    let (bw, bh) = (right - left, bottom - top);
    let mut big = vec![0u32; (bw * bh) as usize];
    let at = |p: i32, from: i32, n: i32| {
        let f = ((p - from) as f32 + 0.5) / step as f32 - 0.5;
        let a = (f.floor() as i32).clamp(0, n - 1);
        (a, (a + 1).min(n - 1), (f - a as f32).clamp(0.0, 1.0))
    };
    let columns: Vec<_> = (left..right).map(|px| at(px, sx0, sw)).collect();
    for (row, line) in big.chunks_exact_mut(bw as usize).enumerate() {
        let (a, b, t) = at(top + row as i32, sy0, sh);
        let (upper, lower) = (&small[(a * sw) as usize..][..sw as usize], &small[(b * sw) as usize..][..sw as usize]);
        for (out, &(l, r, u)) in line.iter_mut().zip(&columns) {
            let (l, r) = (l as usize, r as usize);
            let mix = |k: usize| {
                let up = upper[l][k] + (upper[r][k] - upper[l][k]) * u;
                let down = lower[l][k] + (lower[r][k] - lower[l][k]) * u;
                (up + (down - up) * t + 0.5) as u32
            };
            *out = mix(0) << 16 | mix(1) << 8 | mix(2);
        }
    }
    big
}

/// Promedio móvil por filas; la salida queda traspuesta, así la pasada
/// siguiente hace las columnas.
fn box_blur(src: &[[f32; 3]], w: i32, h: i32, r: i32) -> Vec<[f32; 3]> {
    let mut out = vec![[0f32; 3]; src.len()];
    let k = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = &src[(y * w) as usize..][..w as usize];
        let px = |x: i32| row[x.clamp(0, w - 1) as usize];
        let mut sum = [0f32; 3];
        for x in -r..=r {
            for (s, v) in sum.iter_mut().zip(px(x)) {
                *s += v;
            }
        }
        for x in 0..w {
            out[(x * h + y) as usize] = sum.map(|v| v * k);
            let (add, sub) = (px(x + r + 1), px(x - r));
            for c in 0..3 {
                sum[c] += add[c] - sub[c];
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_css_functions() {
        assert_eq!(parse("blur(20px) saturate(1.4)"), Ok((20, 1.4)));
        assert_eq!(parse("saturate(140%) blur(8px)"), Ok((8, 1.4)));
        assert_eq!(parse("none"), Ok((0, 1.0)));
        assert!(parse("sepia(1)").is_err());
    }

    #[test]
    fn blurs_inside_the_box_and_leaves_the_rest() {
        // Mitad negra, mitad blanca; el vidrio va de 60 a 140.
        let canvas = crate::Canvas::new(std::ptr::null_mut(), 200, 100).expect("lienzo");
        let g = canvas.graphics().expect("gdi+");
        g.fill_rect(0.0, 0.0, 100.0, 100.0, 0xFF00_0000);
        g.fill_rect(100.0, 0.0, 100.0, 100.0, 0xFFFF_FFFF);
        paint(&g, 60.0, 20.0, 80.0, 60.0, 0.0, 10, 1.0);
        let px = |x: i32, y: i32| {
            let (p, w, _) = g.canvas().unwrap();
            unsafe { *p.add((y * w + x) as usize) & 0xFF }
        };
        assert!((100..156).contains(&px(100, 50)), "centro {}", px(100, 50));
        assert!((20..110).contains(&px(92, 50)) && (145..236).contains(&px(108, 50)));
        assert!(px(62, 50) < 12 && px(138, 50) > 243);
        assert_eq!([px(98, 10), px(102, 10)], [0, 255], "fuera de la caja no cambia");
    }

    /// Repintar un pedazo da lo mismo que repintar todo.
    #[test]
    fn a_partial_repaint_matches_a_whole_one() {
        let run = |partial: bool| {
            let canvas = crate::Canvas::new(std::ptr::null_mut(), 300, 120).expect("lienzo");
            let g = canvas.graphics().expect("gdi+");
            let id = g.canvas().unwrap().0 as usize;
            let glass = ([10, 10, 290, 60], 10);
            let pass = |dirty: Box4, square: i32| {
                let z = begin(id, (300, 120), dirty, &[glass]);
                g.clip_rect(z[0] as f32, z[1] as f32, (z[2] - z[0]) as f32, (z[3] - z[1]) as f32);
                g.fill_rect(0.0, 0.0, 300.0, 120.0, 0xFF20_4060);
                g.fill_rect(square as f32, 30.0, 40.0, 60.0, 0xFFFF_FFFF);
                paint(&g, 10.0, 10.0, 280.0, 50.0, 0.0, 10, 1.0);
                g.reset_clip();
                end();
                z
            };
            pass([0, 0, 300, 120], 100);
            let z = pass(if partial { [100, 30, 146, 90] } else { [0, 0, 300, 120] }, 106);
            assert!(!partial || z[2] - z[0] < 100, "creció de más: {z:?}");
            let (p, w, h) = g.canvas().unwrap();
            unsafe { std::slice::from_raw_parts(p, (w * h) as usize) }.to_vec()
        };
        let (a, b) = (run(true), run(false));
        let worst = a.iter().zip(&b).map(|(a, b)| (a & 0xFF).abs_diff(b & 0xFF)).max();
        assert!(worst <= Some(2), "{worst:?}");
    }

    /// El lienzo nuevo puede caer en la dirección del viejo con otra medida.
    #[test]
    fn a_resized_window_forgets_the_pixels_behind() {
        let glass = ([10, 60, 290, 110], 10);
        for (id, h) in [(1, 112), (1, 120)] {
            let canvas = crate::Canvas::new(std::ptr::null_mut(), 300, h).expect("lienzo");
            let g = canvas.graphics().expect("gdi+");
            begin(id, (300, h), [0, 0, 300, h], &[glass]);
            // El mismo `id` para los dos: como si repitieran la dirección.
            STORE.with(|s| s.borrow_mut().canvas = g.canvas().unwrap().0 as usize);
            paint(&g, 10.0, 60.0, 280.0, 50.0, 0.0, 10, 1.0);
            STORE.with(|s| s.borrow_mut().canvas = id);
            end();
        }
    }
}
