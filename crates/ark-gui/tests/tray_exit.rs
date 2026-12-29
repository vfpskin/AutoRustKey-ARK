//! En su propio proceso: `TrayShared` es global y otro test lo volvería a poner.
use ark_gui::tray::{remove_on_exit, TrayShared};

#[repr(C)]
struct Identifier {
    size: u32,
    hwnd: isize,
    id: u32,
    guid: [u32; 4],
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconGetRect(id: *const Identifier, rect: *mut [i32; 4]) -> i32;
}

/// `true` si Windows conoce el icono de esa ventana.
fn shown(hwnd: isize) -> bool {
    let id = Identifier { size: std::mem::size_of::<Identifier>() as u32, hwnd, id: 1, guid: [0; 4] };
    unsafe { Shell_NotifyIconGetRect(&id, &mut [0; 4]) >= 0 }
}

#[test]
fn exit_removes_the_tray_icon() {
    let tray = TrayShared::start();
    let hwnd = tray.hwnd();
    for _ in 0..100 {
        if tray.is_up() && shown(hwnd) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if !shown(hwnd) {
        return; // sin Explorador (CI) o con integridad baja (sandbox) no hay bandeja
    }
    remove_on_exit();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!shown(hwnd), "el icono quedó en la bandeja");
}
