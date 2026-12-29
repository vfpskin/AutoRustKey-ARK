//! Escribe un [`Doc`] como PDF A4, sin programas ni librerías externas.
//!
//! Usa las fuentes base del formato (Helvetica, Times y Courier), que miden lo
//! mismo que Arial, Times New Roman y Courier New: no hace falta incrustarlas.

use ark_win::Utf16;
use std::time::Duration;

use crate::html::{self, Doc, Face, Family, Media, Op};
use ark_win::gdiplus::Image;

/// Hoja A4 en px de 96 ppp, como el resto del diseño.
pub(crate) const PAGE: (f32, f32) = (793.7, 1122.5);
/// 10 mm.
pub(crate) const MARGIN: f32 = 37.8;
/// Puntos por px.
const PT: f32 = 0.75;

/// Convierte HTML a PDF, con los estilos de `@media print`.
pub fn from_html(source: &str) -> Vec<u8> {
    html::wait_images(source, Duration::from_secs(5));
    write(&layout_for(source, PAGE.0))
}

/// Diseña para una hoja de `page_w` px de ancho.
pub(crate) fn layout_for(source: &str, page_w: f32) -> Doc {
    html::layout(source, page_w - MARGIN * 2.0, Media::Print, 0)
}

/// Una hoja: tramo del documento y encabezado de tabla que se repite arriba.
pub(crate) struct Page {
    pub from: f32,
    pub to: f32,
    pub head: Option<usize>,
}

pub(crate) fn paginate(doc: &Doc, page_h: f32) -> Vec<Page> {
    let full = page_h - MARGIN * 2.0;
    let mut pages = Vec::new();
    let mut from = 0.0f32;
    loop {
        let repeats = |h: &html::TableHead| from >= h.y1 - 0.5 && from < h.table_end - 2.0 && h.y1 - h.y0 < full / 2.0;
        let head = doc.heads.iter().position(repeats);
        let room = full - head.map_or(0.0, |i| doc.heads[i].y1 - doc.heads[i].y0);
        if doc.height <= from + room {
            pages.push(Page { from, to: doc.height + 1.0, head });
            return pages;
        }
        // Se corta donde no parta una línea ni una fila. Una fila más alta que
        // la hoja se parte igual: si no, no avanzaría nunca.
        let mut to = from + room;
        while let Some(a) = doc.atoms.iter().find(|a| a.0 < to - 0.01 && a.1 > to + 0.01 && a.0 > from + 0.5) {
            to = a.0;
        }
        pages.push(Page { from, to, head });
        from = to;
    }
}

/// Windows-1252, que es la codificación de las fuentes base.
fn winansi(c: char) -> u8 {
    const HIGH: &[(char, u8)] = &[
        ('€', 0x80), ('‚', 0x82), ('ƒ', 0x83), ('„', 0x84), ('…', 0x85), ('†', 0x86), ('‡', 0x87), ('ˆ', 0x88),
        ('‰', 0x89), ('Š', 0x8A), ('‹', 0x8B), ('Œ', 0x8C), ('Ž', 0x8E), ('‘', 0x91), ('’', 0x92), ('“', 0x93),
        ('”', 0x94), ('•', 0x95), ('–', 0x96), ('—', 0x97), ('˜', 0x98), ('™', 0x99), ('š', 0x9A), ('›', 0x9B),
        ('œ', 0x9C), ('ž', 0x9E), ('Ÿ', 0x9F),
    ];
    match c as u32 {
        0x20..=0x7E | 0xA0..=0xFF => c as u8,
        _ => HIGH.iter().find(|(h, _)| *h == c).map_or(b'?', |(_, b)| *b),
    }
}

/// Texto del PDF entre paréntesis.
fn literal(text: &str) -> Vec<u8> {
    let mut out = vec![b'('];
    for b in text.chars().map(winansi) {
        if matches!(b, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out.push(b')');
    out
}

const FONTS: [&str; 12] = [
    "Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Helvetica-BoldOblique", "Times-Roman", "Times-Bold",
    "Times-Italic", "Times-BoldItalic", "Courier", "Courier-Bold", "Courier-Oblique", "Courier-BoldOblique",
];

fn font_index(f: &Face) -> usize {
    let base = match f.family {
        Family::Sans => 0,
        Family::Serif => 4,
        Family::Mono => 8,
    };
    base + f.bold as usize + 2 * f.italic as usize
}

/// Compresión `RunLengthDecode` del PDF: alcanza para los blancos de un logo.
fn run_length(data: &[u8]) -> Vec<u8> {
    let repeats = |i: usize| data[i..].iter().take(128).take_while(|b| **b == data[i]).count();
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let run = repeats(i);
        if run > 2 {
            out.extend([(257 - run) as u8, data[i]]);
            i += run;
            continue;
        }
        let start = i;
        while i < data.len() && i - start < 128 && repeats(i) <= 2 {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend(&data[start..i]);
    }
    out.push(128);
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let head = format!("<< {dict}/Length {} >>\nstream\n", data.len());
    [head.as_bytes(), data, b"\nendstream"].concat()
}

/// Imágenes que usa el documento, sin repetir.
pub(crate) fn sources(doc: &Doc) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for op in &doc.ops {
        if let Op::Image { src, .. } = op {
            if !out.contains(&src.as_str()) {
                out.push(src);
            }
        }
    }
    out
}

/// Color `0xRRGGBB` mezclado con el blanco de la hoja.
pub(crate) fn opaque(c: u32) -> u32 {
    let a = c >> 24;
    [16, 8, 0].iter().fold(0, |out, s| out << 8 | (((c >> s) & 255) * a + 255 * (255 - a)) / 255)
}

/// Ancho, alto y colores `0xRRGGBB` de una imagen.
pub(crate) fn image_pixels(src: &str) -> Option<(u32, u32, Vec<u32>)> {
    let (w, h, px) = Image::from_bytes(&html::image_bytes(src)?)?.argb_pixels(1200)?;
    Some((w, h, px.into_iter().map(opaque).collect()))
}

/// Imagen como objeto PDF.
fn image_object(src: &str) -> Option<Vec<u8>> {
    let (w, h, px) = image_pixels(src)?;
    // Con paleta, un fondo de color liso se comprime; en RGB, no.
    let mut palette = px.clone();
    palette.sort_unstable();
    palette.dedup();
    let (space, data) = if palette.len() <= 256 {
        let colors: String = palette.iter().map(|c| format!("{c:06X}")).collect();
        let index = px.iter().map(|p| palette.partition_point(|c| c < p) as u8).collect();
        (format!("[/Indexed /DeviceRGB {} <{colors}>]", palette.len() - 1), index)
    } else {
        let rgb: Vec<u8> = px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        ("/DeviceRGB".to_string(), rgb)
    };
    let dict = format!(
        "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace {space} /BitsPerComponent 8 /Filter /RunLengthDecode "
    );
    Some(stream(&dict, &run_length(&data)))
}

/// Color de relleno.
fn fill(c: u32) -> String {
    let ch = |s: u32| ((opaque(c) >> s) & 255) as f32 / 255.0;
    format!("{:.3} {:.3} {:.3} rg", ch(16), ch(8), ch(0))
}

pub fn write(doc: &Doc) -> Vec<u8> {
    let images: Vec<(&str, Vec<u8>)> =
        sources(doc).into_iter().filter_map(|src| Some((src, image_object(src)?))).collect();
    let pages = paginate(doc, PAGE.1);

    // Objetos: 1 catálogo, 2 lista de hojas, 3 datos; después fuentes,
    // imágenes y, por cada hoja, la hoja y su contenido.
    let first_image = 4 + FONTS.len();
    let first_page = first_image + images.len();
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", first_page + i * 2)).collect();
    let title: String = doc.title.utf16().map(|u| format!("{u:04X}")).collect();
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()).into_bytes(),
        format!("<< /Title <FEFF{title}> /Producer (AutoRustKey) >>").into_bytes(),
    ];
    for f in FONTS {
        objects.push(format!("<< /Type /Font /Subtype /Type1 /BaseFont /{f} /Encoding /WinAnsiEncoding >>").into_bytes());
    }
    let fonts: String = (0..FONTS.len()).map(|i| format!("/F{i} {} 0 R ", 4 + i)).collect();
    let xobjects: String = (0..images.len()).map(|i| format!("/I{i} {} 0 R ", first_image + i)).collect();
    objects.extend(images.iter().map(|i| i.1.clone()));

    let (page_w, page_h) = (PAGE.0 * PT, PAGE.1 * PT);
    for (n, page) in pages.iter().enumerate() {
        let mut out: Vec<u8> = Vec::new();
        if let Some(bg) = doc.background {
            out.extend(format!("{} 0 0 {page_w:.2} {page_h:.2} re f\n", fill(bg)).bytes());
        }
        let mut top = MARGIN;
        if let Some(h) = page.head.map(|i| &doc.heads[i]) {
            draw(&mut out, &doc.ops[h.ops.clone()], &images, h.y0, h.y1, top);
            top += h.y1 - h.y0;
        }
        draw(&mut out, &doc.ops, &images, page.from, page.to, top);
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}] \
                 /Resources << /Font << {fonts}>> /XObject << {xobjects}>> >> /Contents {} 0 R >>",
                first_page + n * 2 + 1
            )
            .into_bytes(),
        );
        objects.push(stream("", &out));
    }

    let mut file: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(file.len());
        file.extend(format!("{} 0 obj\n", i + 1).bytes());
        file.extend(o);
        file.extend(b"\nendobj\n");
    }
    let (xref, size) = (file.len(), objects.len() + 1);
    file.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
    for o in offsets {
        file.extend(format!("{o:010} 00000 n \n").bytes());
    }
    file.extend(format!("trailer\n<< /Size {size} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes());
    file
}

/// Dibuja el tramo `from..to` con su borde de arriba en `top` px de la hoja.
fn draw(out: &mut Vec<u8>, ops: &[Op], images: &[(&str, Vec<u8>)], from: f32, to: f32, top: f32) {
    let px = |x: f32| (x + MARGIN) * PT;
    let py = |y: f32| (PAGE.1 - (y - from + top)) * PT;
    // Un px de más para el borde inferior que comparten dos filas.
    let end = to + 1.0;
    out.extend(format!("q 0 {:.2} {:.2} {:.2} re W n\n", py(end), PAGE.0 * PT, (end - from) * PT).bytes());
    for op in ops {
        let (a, b) = op.span();
        match op {
            Op::Rect { x, y, w, h, color, .. } if b > from + 0.01 && a < end => {
                let (x, y, w, h) = (px(*x), py(y + h), w * PT, h * PT);
                out.extend(format!("{} {x:.2} {y:.2} {w:.2} {h:.2} re f\n", fill(*color)).bytes());
            }
            Op::Text { x, y, w, face, color, underline, text } if *y >= from && *y < to => {
                let (f, size) = (font_index(face), face.size * PT);
                out.extend(format!("{} BT /F{f} {size:.2} Tf {:.2} {:.2} Td ", fill(*color), px(*x), py(*y)).bytes());
                out.extend(literal(text));
                out.extend(b" Tj ET\n");
                if *underline {
                    let t = (face.size / 16.0).max(1.0);
                    let y = py(y + 2.0 + t);
                    out.extend(format!("{:.2} {y:.2} {:.2} {:.2} re f\n", px(*x), w * PT, t * PT).bytes());
                }
            }
            Op::Image { x, y, w, h, src } if a >= from - 0.5 && a < to => {
                if let Some(i) = images.iter().position(|i| i.0 == src) {
                    let (x, y, w, h) = (px(*x), py(y + h), w * PT, h * PT);
                    out.extend(format!("q {w:.2} 0 0 {h:.2} {x:.2} {y:.2} cm /I{i} Do Q\n").bytes());
                }
            }
            _ => {}
        }
    }
    out.extend(b"Q\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(pdf: &[u8], what: &[u8]) -> usize {
        pdf.windows(what.len()).filter(|w| *w == what).count()
    }

    #[test]
    fn every_row_comes_out_once_and_the_head_repeats() {
        let body: String = (0..100).map(|i| format!("<tr><td>fila{i:03}</td><td>(año) \\ x</td></tr>")).collect();
        let pdf = from_html(&format!(
            "<style>td,th{{border:1px solid #000;padding:8px}}table{{border-collapse:collapse;width:100%}}</style>\
             <table><thead><tr><th>CABEZA</th><th>B</th></tr></thead><tbody>{body}</tbody></table>"
        ));
        let pages = count(&pdf, b"/Type /Page ");
        assert!(pages > 2, "{pages}");
        assert_eq!(count(&pdf, b"(CABEZA)"), pages);
        for i in 0..100 {
            assert_eq!(count(&pdf, format!("(fila{i:03})").as_bytes()), 1, "fila {i}");
        }
        // Paréntesis y barra escapados; la ñ va en Windows-1252.
        assert_eq!(count(&pdf, b"(\\(a\xF1o\\) \\\\ x)"), 100);
    }

    #[test]
    fn xref_points_at_the_objects() {
        let pdf = from_html("hola");
        let tail = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap() + 10;
        let digits: String = pdf[tail..].iter().take_while(|b| b.is_ascii_digit()).map(|b| *b as char).collect();
        let xref = std::str::from_utf8(&pdf[digits.parse::<usize>().unwrap()..]).unwrap();
        assert!(xref.starts_with("xref"));
        let offsets: Vec<usize> =
            xref.lines().skip(3).map_while(|l| l.strip_suffix(" 00000 n ")?.parse().ok()).collect();
        assert!(offsets.len() > 15);
        for (i, o) in offsets.iter().enumerate() {
            assert!(pdf[*o..].starts_with(format!("{} 0 obj", i + 1).as_bytes()));
        }
    }

    #[test]
    fn run_length_round_trip() {
        let data: Vec<u8> = [vec![255; 300], vec![1, 2, 2, 3], vec![7; 3], (0..200).collect()].concat();
        let (enc, mut dec, mut i) = (run_length(&data), Vec::new(), 0);
        while enc[i] != 128 {
            let n = enc[i] as usize;
            if n < 128 {
                dec.extend(&enc[i + 1..i + 2 + n]);
                i += n + 2;
            } else {
                dec.extend(vec![enc[i + 1]; 257 - n]);
                i += 2;
            }
        }
        assert_eq!(dec, data);
    }

    #[test]
    fn a_row_taller_than_a_page_does_not_hang() {
        let tall = "a<br>".repeat(200);
        let pdf = from_html(&format!("<table><tr><td>{tall}</td></tr></table>"));
        assert!(count(&pdf, b"/Type /Page ") >= 3);
        assert_eq!(count(&pdf, b"(a) Tj"), 200);
    }
}
