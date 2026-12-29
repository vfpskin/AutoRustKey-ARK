//! `ToolTip` with the tooltip control of Windows, as AutoHotkey does it.

use ark_win::{wide, HWND};
use std::cell::Cell;
use std::ptr::{null, null_mut};

/// `TTTOOLINFOW` (the size of version 1, which every Windows takes).
#[repr(C)]
struct Tool {
    size: u32,
    flags: u32,
    hwnd: HWND,
    id: usize,
    rect: [i32; 4],
    instance: isize,
    text: *const u16,
}

#[link(name = "user32")]
extern "system" {
    fn MonitorFromPoint(point: ark_win::POINT, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut [i32; 10]) -> i32;
}

thread_local! {
    static TIPS: Cell<[isize; 20]> = const { Cell::new([0; 20]) };
}

const TTF_TRACK: u32 = 0x20;
const TTM_TRACKACTIVATE: u32 = 0x411;
const TTM_TRACKPOSITION: u32 = 0x412;
const TTM_SETMAXTIPWIDTH: u32 = 0x418;
const TTM_ADDTOOLW: u32 = 0x432;
const TTM_UPDATETIPTEXTW: u32 = 0x439;

/// Shows, moves or, without text, removes the tooltip `n` (from 0). The place
/// is that of the screen; next to the mouse if it is left out.
pub fn show(n: usize, text: &str, x: Option<i32>, y: Option<i32>) -> isize {
    let mut tips = TIPS.get();
    let mut hwnd = tips[n] as HWND;
    unsafe {
        let alive = !hwnd.is_null() && ark_win::IsWindow(hwnd) != 0;
        if text.is_empty() {
            if alive {
                ark_win::DestroyWindow(hwnd);
            }
            tips[n] = 0;
            TIPS.set(tips);
            return 0;
        }
        let mut cursor = ark_win::POINT { x: 0, y: 0 };
        ark_win::GetCursorPos(&mut cursor);
        let mut at = ark_win::POINT { x: x.unwrap_or(cursor.x + 16), y: y.unwrap_or(cursor.y + 16) };
        let mut info = [0i32; 10];
        info[0] = 40;
        GetMonitorInfoW(MonitorFromPoint(ark_win::POINT { x: at.x, y: at.y }, 2), &mut info);
        let (right, bottom) = (info[7], info[8]);

        let text = wide(text);
        let mut tool = Tool { size: std::mem::size_of::<Tool>() as u32, flags: TTF_TRACK | 0x80, hwnd: null_mut(), id: 0, rect: [0; 4], instance: 0, text: text.as_ptr() };
        let tool = &mut tool as *mut Tool as isize;
        let place = |hwnd: HWND, at: &ark_win::POINT| ark_win::SendMessageW(hwnd, TTM_TRACKPOSITION, 0, (at.y as isize & 0xFFFF) << 16 | at.x as isize & 0xFFFF);
        if !alive {
            // TOPMOST; NOPREFIX | ALWAYSTIP.
            let new = 0x8000_0000u32 as i32;
            hwnd = ark_win::CreateWindowExW(8, wide("tooltips_class32").as_ptr(), null(), 3, new, new, new, new, null_mut(), null_mut(), null_mut(), null_mut());
            tips[n] = hwnd as isize;
            TIPS.set(tips);
            ark_win::SendMessageW(hwnd, TTM_ADDTOOLW, 0, tool);
            ark_win::SendMessageW(hwnd, TTM_SETMAXTIPWIDTH, 0, ark_win::GetSystemMetrics(78) as isize);
            place(hwnd, &at);
            ark_win::SendMessageW(hwnd, TTM_TRACKACTIVATE, 1, tool);
        }
        ark_win::SendMessageW(hwnd, TTM_UPDATETIPTEXTW, 0, tool);
        let mut rect = std::mem::zeroed();
        ark_win::GetWindowRect(hwnd, &mut rect);
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if at.x + w >= right {
            at.x = right - w - 1;
        }
        if at.y + h >= bottom {
            at.y = bottom - h - 1;
        }
        // Never under the mouse: it would blink.
        if (x.is_none() || y.is_none()) && (at.x..at.x + w).contains(&cursor.x) && (at.y..at.y + h).contains(&cursor.y) {
            at.x = cursor.x - w - 3;
            at.y = cursor.y - h - 3;
        }
        place(hwnd, &at);
        ark_win::SendMessageW(hwnd, TTM_TRACKACTIVATE, 1, tool);
    }
    hwnd as isize
}
