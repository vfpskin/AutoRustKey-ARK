//! GDI+ smoke probe: draws every primitive the GUI uses, one step at a time.
//!
//! Run with `cargo run -p ark-win --bin gdiplus_probe`. It prints each step
//! before executing it, so if any call access-violates the last line shows
//! which one is responsible.

use ark_win::gdiplus::{ensure_started, Font, FontFamily, GpRectF, Graphics, HAlign, VAlign};
use ark_win::*;

fn step(name: &str) {
    println!("step: {name}");
    use std::io::Write;
    let _ = std::io::stdout().flush();
}

fn main() {
    step("ensure_started");
    assert!(ensure_started());

    step("get screen dc");
    let screen = unsafe { GetDC(std::ptr::null_mut()) };
    step("create compatible dc");
    let mem = unsafe { CreateCompatibleDC(screen) };
    step("create compatible bitmap");
    let bmp = unsafe { CreateCompatibleBitmap(screen, 620, 660) };
    step("select object");
    unsafe {
        SelectObject(mem, bmp);
    }

    step("graphics from hdc");
    let g = Graphics::from_hdc(mem).expect("graphics");

    step("clear");
    g.clear(0xFF1E1E2E);

    step("fill_rect");
    g.fill_rect(0.0, 0.0, 620.0, 660.0, 0xFF1E1E2E);

    for (i, radius) in [0.0f32, 1.0, 6.0, 12.0, 18.0, 999.0].iter().enumerate() {
        step(&format!("fill_round_rect radius={radius} #{i}"));
        g.fill_round_rect(10.0 + i as f32 * 6.0, 10.0, 200.0, 40.0, *radius, 0xFF313244);
    }

    step("fill_round_rect zero width");
    g.fill_round_rect(10.0, 10.0, 0.0, 40.0, 8.0, 0xFF313244);
    step("fill_round_rect zero height");
    g.fill_round_rect(10.0, 10.0, 200.0, 0.0, 8.0, 0xFF313244);

    step("gradient");
    g.fill_round_rect_gradient(10.0, 60.0, 300.0, 44.0, 12.0, 0xFF89B4FA, 0xFF74C7EC);

    step("shadow blur=24 dy=7 radius=18");
    g.shadow_round_rect(24.0, 102.0, 572.0, 336.0, 18.0, 24, 7, 0x78000000);

    step("shadow blur=10");
    g.shadow_round_rect(48.0, 144.0, 156.0, 44.0, 12.0, 10, 3, 0x55000000);

    // Exact `card` sequence from examples/estilo.arkskin.
    step("card shadow blur=24 572x336 r18");
    g.shadow_round_rect(24.0, 102.0, 572.0, 336.0, 18.0, 24, 7, 0x78000000);
    step("card gradient 572x336 r18");
    g.fill_round_rect_gradient(24.0, 102.0, 572.0, 336.0, 18.0, 0xFF24273A, 0xFF1E1E2E);
    step("card stroke 572x336 r18");
    g.stroke_round_rect(24.0, 102.0, 572.0, 336.0, 18.0, 1.0, 0xFF313244);

    step("stroke");
    g.stroke_round_rect(10.0, 60.0, 300.0, 44.0, 12.0, 1.0, 0xFF45475A);

    step("ellipse");
    g.fill_ellipse(400.0, 100.0, 20.0, 20.0, 0xFF89B4FA);
    step("stroke ellipse");
    g.stroke_ellipse(400.0, 100.0, 20.0, 20.0, 2.0, 0xFFFF0000);

    step("line");
    g.draw_line(10.0, 200.0, 500.0, 200.0, 1.0, 0x22FFFFFF);

    step("font family Segoe UI");
    let family = FontFamily::new("Segoe UI").expect("font family");
    step("font 15");
    let font = Font::new(&family, 15.0, false).expect("font");
    step("font 30 bold");
    let big = Font::new(&family, 30.0, true).expect("big font");

    step("draw_text left");
    g.draw_text(
        "AutoRustKey",
        GpRectF::new(32.0, 22.0, 556.0, 44.0),
        big.as_ptr(),
        0xFFF5F5FF,
        HAlign::Left,
        VAlign::Middle,
    );

    step("draw_text center");
    g.draw_text(
        "Guardar",
        GpRectF::new(48.0, 144.0, 156.0, 44.0),
        font.as_ptr(),
        0xFF11111B,
        HAlign::Center,
        VAlign::Middle,
    );

    step("draw_text right");
    g.draw_text(
        "100%",
        GpRectF::new(440.0, 350.0, 80.0, 22.0),
        font.as_ptr(),
        0xFFA6ADC8,
        HAlign::Right,
        VAlign::Middle,
    );

    step("draw_text accented unicode");
    g.draw_text(
        "Acción ✓ · pestaña",
        GpRectF::new(48.0, 250.0, 500.0, 42.0),
        font.as_ptr(),
        0xFFCDD6F4,
        HAlign::Left,
        VAlign::Middle,
    );

    step("measure_text");
    let w = g.measure_text("Escribe aquí…", font.as_ptr());
    println!("measured width = {w}");

    step("draw_text long string");
    let long = "GUI nativa, sin controles de Windows. Todo dibujado por nosotros.";
    g.draw_text(
        long,
        GpRectF::new(32.0, 68.0, 556.0, 22.0),
        font.as_ptr(),
        0xFFA6ADC8,
        HAlign::Left,
        VAlign::Middle,
    );

    step("draw_text empty");
    g.draw_text(
        "",
        GpRectF::new(10.0, 10.0, 100.0, 20.0),
        font.as_ptr(),
        0xFFFFFFFF,
        HAlign::Left,
        VAlign::Middle,
    );

    step("repeat 200x");
    for i in 0..200 {
        let x = (i % 20) as f32 * 20.0;
        let y = (i / 20) as f32 * 20.0;
        g.fill_round_rect(x, y, 60.0, 18.0, 6.0, 0xFF313244);
        g.draw_text(
            "hola",
            GpRectF::new(x, y, 60.0, 18.0),
            font.as_ptr(),
            0xFFCDD6F4,
            HAlign::Center,
            VAlign::Middle,
        );
    }

    step("drop graphics");
    drop(g);
    step("delete objects");
    unsafe {
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    println!("OK: all GDI+ steps completed");
}
