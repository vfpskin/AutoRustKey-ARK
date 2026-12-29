use ark_gui::{spawn, Control, GuiWindow, Theme};

fn main() {
    let mut w = GuiWindow::new("AutoRustKey - GUI demo (skinnable)", 420, 240);
    w.set_theme(Theme::dark());
    w.load_skin(
        r#"
        text.title { font-size: 22; font-weight: bold; }
        button.primary {
            background: linear-gradient(#89b4fa, #74c7ec);
            color: #11111b;
            radius: 12;
            shadow: 14;
            shadow-color: #6689b4fa;
        }
        button.primary:hover { background: #a6d0ff; }
        "#,
    );
    w.add_control(Control::label("lbl1", "Haz clic en el boton.", 24, 22, 370, 32).with_class("title"));
    w.add_control(Control::button("btn1", "Click me", 24, 74, 150, 42).with_class("primary"));
    w.add_control(Control::label("lbl2", "Clicks: 0", 24, 138, 370, 26));
    w.add_control(Control::checkbox("chk", "Sombra suave", 24, 176, 220, 26).with_checked(true));
    w.add_control(Control::progress("bar", 260, 186, 130, 8).with_value(45));

    let handle = spawn(w);

    let mut count = 0;
    while let Ok(ev) = handle.event_rx.recv() {
        if ev.control_id == "btn1" && ev.event == "click" {
            count += 1;
            handle.set_text("lbl2", &format!("Clicks: {count}"));
        }
    }
    let _ = handle.thread.join();
}
