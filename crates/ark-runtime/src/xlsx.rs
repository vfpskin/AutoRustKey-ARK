//! `XlsxWrite`: un libro .xlsx de una hoja, sin Excel ni crates externos.
//!
//! El .xlsx es un ZIP con cinco XML. Se guardan sin comprimir (método 0), que
//! Excel y LibreOffice abren igual; los textos van como `inlineStr`.

/// Una celda: número, texto o vacía.
pub enum Cell {
    Num(f64),
    Text(String),
    Empty,
}

/// Escribe `rows` en la hoja `sheet` del archivo `path` (lo reemplaza).
pub fn write(path: &str, sheet: &str, rows: &[Vec<Cell>]) -> std::io::Result<()> {
    std::fs::write(path, build(sheet, rows))
}

pub fn build(sheet: &str, rows: &[Vec<Cell>]) -> Vec<u8> {
    let mut data = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    for (r, row) in rows.iter().enumerate() {
        data.push_str(&format!("<row r=\"{}\">", r + 1));
        for (c, cell) in row.iter().enumerate() {
            let at = format!("{}{}", col_name(c), r + 1);
            match cell {
                Cell::Num(n) if n.is_finite() => data.push_str(&format!("<c r=\"{at}\"><v>{n}</v></c>")),
                Cell::Num(_) | Cell::Empty => {}
                Cell::Text(t) => data.push_str(&format!(
                    "<c r=\"{at}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                    escape(t)
                )),
            }
        }
        data.push_str("</row>");
    }
    data.push_str("</sheetData></worksheet>");

    let parts: [(&str, String); 5] = [
        (
            "[Content_Types].xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
             <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
             </Types>"
                .into(),
        ),
        (
            "_rels/.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
             </Relationships>"
                .into(),
        ),
        (
            "xl/workbook.xml",
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
                 <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
                 xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
                 <sheets><sheet name=\"{}\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
                escape(&sheet_name(sheet))
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
             </Relationships>"
                .into(),
        ),
        ("xl/worksheets/sheet1.xml", data),
    ];
    zip_stored(&parts)
}

/// 0 → A, 25 → Z, 26 → AA.
fn col_name(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

/// Excel rechaza nombres de hoja vacíos, de más de 31 caracteres o con `[]:*?/\`.
fn sheet_name(s: &str) -> String {
    let n: String = s.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
    if n.is_empty() { "Sheet1".into() } else { n }
}

/// Escapa XML y quita los caracteres de control que el XML no admite.
fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\t' | '\n' | '\r' => o.push(c),
            c if (c as u32) < 0x20 => {}
            c => o.push(c),
        }
    }
    o
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    !crc
}

/// ZIP sin compresión. Fecha fija 1-ene-1980 (no hace falta otra).
fn zip_stored(files: &[(&str, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let put16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
    let put32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
    for (name, body) in files {
        let (name, body) = (name.as_bytes(), body.as_bytes());
        let (crc, size, offset) = (crc32(body), body.len() as u32, out.len() as u32);
        // Cabecera local: firma, versión 2.0, flags, método 0, hora, fecha.
        put32(&mut out, 0x0403_4b50);
        for x in [20, 0, 0, 0, 0x21] {
            put16(&mut out, x);
        }
        for x in [crc, size, size] {
            put32(&mut out, x);
        }
        put16(&mut out, name.len() as u16);
        put16(&mut out, 0);
        out.extend_from_slice(name);
        out.extend_from_slice(body);

        put32(&mut central, 0x0201_4b50);
        for x in [20, 20, 0, 0, 0, 0x21] {
            put16(&mut central, x);
        }
        for x in [crc, size, size] {
            put32(&mut central, x);
        }
        for x in [name.len() as u16, 0, 0, 0, 0] {
            put16(&mut central, x);
        }
        put32(&mut central, 0);
        put32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let (cd_offset, cd_size) = (out.len() as u32, central.len() as u32);
    out.extend_from_slice(&central);
    put32(&mut out, 0x0605_4b50);
    for x in [0, 0, files.len() as u16, files.len() as u16] {
        put16(&mut out, x);
    }
    put32(&mut out, cd_size);
    put32(&mut out, cd_offset);
    put16(&mut out, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_valid_stored_zip() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!((col_name(0), col_name(25), col_name(26), col_name(701)), ("A".into(), "Z".into(), "AA".into(), "ZZ".into()));
        assert_eq!(sheet_name("a/b:c"), "abc");
        let z = build(
            "Referencia",
            &[
                vec![Cell::Text("codsocio".into()), Cell::Text("x<&>".into())],
                vec![Cell::Num(902244.0), Cell::Empty, Cell::Text("Andrés".into())],
            ],
        );
        assert_eq!(&z[..4], b"PK\x03\x04");
        assert_eq!(&z[z.len() - 22..z.len() - 18], b"PK\x05\x06");
        assert_eq!(u16::from_le_bytes([z[z.len() - 12], z[z.len() - 11]]), 5);
        let text = String::from_utf8_lossy(&z);
        assert!(text.contains("<c r=\"B1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">x&lt;&amp;&gt;</t>"));
        assert!(text.contains("<c r=\"A2\"><v>902244</v></c><c r=\"C2\""));
        assert!(text.contains("Andrés"));
    }
}
