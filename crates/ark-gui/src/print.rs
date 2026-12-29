//! Imprime un HTML en la impresora que elige el usuario.

use std::time::Duration;

use crate::html::{self, Op};
use crate::pdf::{self, MARGIN};
use ark_win::print::Printer;

/// Abre el cuadro "Imprimir" de Windows. `Ok(false)` = el usuario canceló.
pub fn from_html(source: &str) -> Result<bool, String> {
    html::wait_images(source, Duration::from_secs(5));
    let pages = pdf::paginate(&pdf::layout_for(source, pdf::PAGE.0), pdf::PAGE.1).len();
    let Some(printer) = Printer::choose(pages)? else { return Ok(false) };
    print(&printer, source, None).map(|_| true)
}

/// Se diseña de nuevo para la hoja de la impresora (A4, carta, apaisada...).
fn print(printer: &Printer, source: &str, output: Option<&str>) -> Result<(), String> {
    let doc = pdf::layout_for(source, printer.page.0);
    let pages = pdf::paginate(&doc, printer.page.1);
    let (from, to) = printer.range.unwrap_or((1, pages.len()));
    let chosen: Vec<usize> = (0..pages.len()).filter(|i| (from..=to).contains(&(i + 1))).collect();
    if chosen.is_empty() {
        return Err(format!("the document has {} page(s)", pages.len()));
    }
    let images: Vec<(&str, (u32, u32), Vec<u32>)> = pdf::sources(&doc)
        .into_iter()
        .filter_map(|src| pdf::image_pixels(src).map(|(w, h, px)| (src, (w, h), px)))
        .collect();
    let title = if doc.title.is_empty() { "AutoRustKey" } else { doc.title.as_str() };
    printer.print(title, output, &chosen, |p, i| {
        let page = &pages[i];
        if let Some(bg) = doc.background.map(pdf::opaque).filter(|c| *c != 0xFF_FFFF) {
            p.fill_rect(0.0, 0.0, p.page.0, p.page.1, bg);
        }
        let mut top = MARGIN;
        if let Some(h) = page.head.map(|i| &doc.heads[i]) {
            draw(p, &doc.ops[h.ops.clone()], &images, h.y0, h.y1, top);
            top += h.y1 - h.y0;
        }
        draw(p, &doc.ops, &images, page.from, page.to, top);
    })
}

/// Dibuja el tramo `from..to` con su borde de arriba en `top`, como `pdf::draw`.
fn draw(p: &Printer, ops: &[Op], images: &[(&str, (u32, u32), Vec<u32>)], from: f32, to: f32, top: f32) {
    let dy = top - from;
    let end = to + 1.0;
    p.clipped(top, end + dy, || {
        for op in ops {
            let (a, b) = op.span();
            match op {
                Op::Rect { x, y, w, h, color, .. } if b > from + 0.01 && a < end => {
                    p.fill_rect(x + MARGIN, y + dy, *w, *h, pdf::opaque(*color));
                }
                Op::Text { x, y, w, face, color, underline, text } if *y >= from && *y < to => {
                    let (x, y, color) = (x + MARGIN, y + dy, pdf::opaque(*color));
                    p.text(text, x, y, face.family.face(), face.size, face.bold, face.italic, color);
                    if *underline {
                        p.fill_rect(x, y + 2.0, *w, (face.size / 16.0).max(1.0), color);
                    }
                }
                Op::Image { x, y, w, h, src } if a >= from - 0.5 && a < to => {
                    if let Some((_, size, px)) = images.iter().find(|i| i.0 == src) {
                        p.image(*size, px, x + MARGIN, y + dy, *w, *h);
                    }
                }
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Necesita "Microsoft Print to PDF" (Windows 10+). Con `ARK_PRINT_HTML` y
    /// `ARK_PRINT_OUT` imprime ese HTML en ese archivo.
    #[test]
    #[ignore]
    fn prints_to_the_windows_pdf_printer() {
        let out = std::env::var("ARK_PRINT_OUT").unwrap();
        let source = std::fs::read_to_string(std::env::var("ARK_PRINT_HTML").unwrap()).unwrap();
        html::wait_images(&source, Duration::from_secs(5));
        let printer = Printer::named("Microsoft Print to PDF").unwrap();
        print(&printer, &source, Some(&out)).unwrap();
    }
}
