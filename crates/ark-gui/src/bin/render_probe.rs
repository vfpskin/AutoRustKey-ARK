//! Offscreen render probe: builds the same control tree as the GUI demo and
//! renders it after every control, so a crash points at the offending widget.
//!
//! `cargo run -p ark-gui --bin render_probe [-- <skin file>]`

use ark_gui::{Control, GuiWindow, InlineStyle, Theme};
use ark_win::*;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let skin_path = args
        .first()
        .cloned()
        .unwrap_or_else(|| "examples/estilo.arkskin".to_string());

    let mut w = GuiWindow::new("AutoRustKey · GUI skinnable", 620, 660);
    w.set_theme(Theme::dark());
    match std::fs::read_to_string(&skin_path) {
        Ok(text) => w.load_skin(&text),
        Err(e) => println!("could not read {skin_path}: {e}"),
    }
    println!("skin loaded: {skin_path}");

    let screen = unsafe { GetDC(std::ptr::null_mut()) };
    let mem = unsafe { CreateCompatibleDC(screen) };
    let bmp = unsafe { CreateCompatibleBitmap(screen, 620, 660) };
    unsafe {
        SelectObject(mem, bmp);
    }

    let controls: Vec<(String, Control)> = vec![
        ("title".into(), Control::label("t", "AutoRustKey", 32, 22, 556, 44).with_class("title")),
        (
            "subtitle".into(),
            Control::label(
                "sub",
                "GUI nativa, sin controles de Windows. Todo dibujado por nosotros.",
                32,
                68,
                556,
                22,
            )
            .with_class("subtitle"),
        ),
        (
            "card".into(),
            Control::label("card", "", 24, 102, 572, 336)
                .with_class("card")
                .with_style(InlineStyle::default()),
        ),
        ("section".into(), Control::label("sec1", "CONTROLES", 48, 118, 260, 18).with_class("section")),
        ("button primary".into(), Control::button("save", "Guardar", 48, 144, 156, 44).with_class("primary")),
        ("button ghost".into(), Control::button("cancel", "Cancelar", 220, 144, 156, 44).with_class("ghost")),
        ("button danger".into(), Control::button("delete", "Eliminar", 392, 144, 156, 44).with_class("danger")),
        ("status label".into(), Control::label("status", "Listo para usar.", 48, 200, 500, 22).with_class("status")),
        ("edit".into(), Control::edit("edit1", "Escribe aquí y pulsa Enter…", 48, 250, 500, 42)),
        ("checkbox".into(), {
            let mut c = Control::checkbox("chk", "Sombras suaves", 48, 304, 220, 26);
            c.checked = true;
            c
        }),
        ("radio checked".into(), {
            let mut c = Control::radio("rdark", "Oscuro", 300, 304, 130, 26);
            c.checked = true;
            c
        }),
        ("radio".into(), Control::radio("rlight", "Claro", 430, 304, 150, 26)),
        ("progress".into(), Control::progress("prog", 48, 360, 380, 10).with_value(35)),
        ("pct label".into(), Control::label("pct", "35%", 440, 350, 80, 22).with_class("muted")),
        ("slider".into(), Control::slider("slider", 48, 378, 500, 30).with_value(35)),
        (
            "tab".into(),
            Control::tab("tabs", 24, 452, 572, 176)
                .with_tabs(vec!["General".into(), "Apariencia".into(), "Avanzado".into()]),
        ),
        (
            "listbox".into(),
            Control::listbox("list", 44, 500, 250, 112).with_items(vec![
                "Primer elemento".into(),
                "Segundo elemento".into(),
                "Tercer elemento".into(),
                "Cuarto elemento".into(),
            ]),
        ),
        ("picture".into(), Control::picture("pic", "logo.png", 312, 500, 140, 112)),
        (
            "hint label".into(),
            Control::label(
                "hint",
                "Selecciona una pestaña o un elemento de la lista.",
                468,
                508,
                110,
                60,
            )
            .with_class("muted"),
        ),
    ];

    let only = std::env::var("ONLY").ok();
    let controls: Vec<(String, Control)> = controls
        .into_iter()
        .filter(|(name, _)| only.as_deref().map_or(true, |o| name.contains(o)))
        .collect();

    // Render the empty window first.
    w.render_to(mem, 620, 660);
    println!("rendered empty window");

    for (name, ctl) in controls {
        let id = ctl.id.clone();
        w.add_control(ctl);
        println!("rendering after adding {name} (id={id})");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        w.render_to(mem, 620, 660);
    }

    println!("rendering 200x");
    for i in 0..200 {
        if i % 50 == 0 {
            println!("  frame {i}");
            use std::io::Write;
            let _ = std::io::stdout().flush();
        }
        w.render_to(mem, 620, 660);
    }

    // Sample the rendered surface at the centres of the demo controls. GetPixel
    // returns a COLORREF (0x00BBGGRR), so print it as #RRGGBB.
    let points: &[(i32, i32, &str)] = &[
        (330, 40, "title"),
        (330, 78, "subtitle"),
        (330, 120, "card top"),
        (120, 165, "primary btn"),
        (300, 165, "ghost btn"),
        (470, 165, "danger btn"),
        (120, 210, "status"),
        (300, 270, "edit"),
        (60, 316, "checkbox box"),
        (320, 316, "radio box"),
        (200, 365, "progress"),
        (300, 393, "slider"),
        (60, 470, "tab header"),
        (120, 520, "listbox"),
        (338, 558, "picture"),
        (600, 640, "bottom right"),
    ];
    for (px, py, name) in points {
        let c = unsafe { GetPixel(mem, *px, *py) };
        let r = c & 0xFF;
        let g = (c >> 8) & 0xFF;
        let b = (c >> 16) & 0xFF;
        println!("  {name:<14} ({px},{py}) = #{r:02X}{g:02X}{b:02X}");
    }

    unsafe {
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    println!("OK: render probe completed");
}
