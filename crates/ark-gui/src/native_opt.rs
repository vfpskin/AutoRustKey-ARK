//! What each word of `GuiCtrl.Opt` changes in a native control: its style
//! bits, as AutoHotkey v2 does (measured with it, control by control).

use ark_win::{GetWindowLongPtrW, SendMessageW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HWND};

use crate::ControlKind;

const EM_LIMITTEXT: u32 = 0x00C5;
const EM_SETPASSWORDCHAR: u32 = 0x00CC;
const BM_SETSTYLE: u32 = 0x00F4;
const PBM_SETRANGE32: u32 = 0x0406;
const UDM_SETRANGE32: u32 = 0x046F;
const TBM_GETRANGEMIN: u32 = 0x0401;
const TBM_GETRANGEMAX: u32 = 0x0402;
const TBM_SETRANGEMIN: u32 = 0x0407;
const TBM_SETRANGEMAX: u32 = 0x0408;
const TBM_SETTICFREQ: u32 = 0x0414;
const TBM_SETPAGESIZE: u32 = 0x0415;
const TBM_SETLINESIZE: u32 = 0x0417;
const TBM_SETTHUMBLENGTH: u32 = 0x041B;
const TBM_SETBUDDY: u32 = 0x0420;

/// The bits that `word` (no sign, lower case) puts and takes away, for a
/// control of type `kind` that has the style `now`.
fn bits(kind: &str, word: &str, on: bool, now: isize) -> (isize, isize) {
    let flag = |b: isize| if on { (b, 0) } else { (0, b) };
    // The opposite of a word: only if it is the one in force.
    let field = |mask: isize, value: isize| if on { (value, mask & !value) } else if now & mask == value { (0, value) } else { (0, 0) };
    let button = matches!(kind, "button" | "checkbox" | "radio" | "groupbox");
    let check = if matches!(kind, "checkbox" | "radio") { 0x20 } else { 0 };
    let word = if word == "check3" { word } else { word.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '*' | '-')) };
    match (kind, word) {
        ("treeview", "hscroll") => (0x8000 * !on as isize, 0x8000 * on as isize),
        (_, "hscroll") => flag(0x10_0000),
        (_, "vscroll") => flag(0x20_0000),
        (_, "border") => flag(0x80_0000),
        (_, "tabstop") => flag(0x1_0000),
        (_, "group") => flag(0x2_0000),
        (_, "right") if button && on => (0x200 | check, 0x100),
        (_, "right") if button => field(0x300, 0x200),
        (_, "left") if button && on => (0x100, 0x220),
        (_, "left") if button => field(0x300, 0x100),
        (_, "center") if button => field(0x300, 0x300),
        (_, "wrap") if button => flag(0x2000),
        ("button", "default") => flag(1),
        ("checkbox", "check3") => if on { (4, 1) } else { (1, 4) },
        ("edit", "right") => field(3, 2),
        ("edit" | "text", "left") if on => (0, if kind == "text" { 0x1F } else { 3 }),
        ("edit", "center") => field(3, 1),
        ("edit", "wrap") => if on { (0, 0x10_0080) } else { (0x80, 0) },
        ("edit", "multi") => flag(4),
        ("edit", "uppercase") => flag(8),
        ("edit", "lowercase") => flag(0x10),
        ("edit", "number") => flag(0x2000),
        ("edit", "password") => flag(0x20),
        ("edit", "wantreturn") => flag(0x1000),
        ("text", "right") if on => (2, 0x1D),
        ("text", "center") if on => (1, 0x1E),
        ("text", "right" | "center") => (0, 0x1F),
        ("text", "wrap") => if on { (0, 0x1F) } else { (0xC, 0) },
        ("link", "right") => (0x20 * on as isize, 0),
        ("datetime", "right") => flag(0x20),
        ("datetime", "left") if on => (0, 0x20),
        ("listbox", "multi") => flag(0x800),
        ("listbox", "readonly") => flag(0x4000),
        ("listbox", "sort" | "sortdesc") => flag(2),
        ("dropdownlist" | "ddl" | "combobox", "uppercase") => flag(0x2000),
        ("dropdownlist" | "ddl" | "combobox", "lowercase") => flag(0x4000),
        ("dropdownlist" | "ddl" | "combobox", "sort" | "sortdesc") => flag(0x100),
        ("combobox", "simple") => if on { (1, 2) } else { (2, 1) },
        ("treeview", "buttons") => flag(1),
        ("treeview", "lines") => flag(6),
        ("slider", "left") => if on { (4, 8) } else { (0, 0xC) },
        ("slider", "right") => if on { (0, 0xC) } else { (4, 8) },
        ("slider", "center") => if on { (8, 4) } else { (0, 8) },
        ("slider", "vertical") => flag(2),
        ("slider", "noticks") => flag(0x10),
        ("slider", "tickinterval") => flag(1),
        ("slider", "thick") => flag(0x40),
        ("slider", "tooltip") => flag(0x100),
        ("progress", "vertical") => flag(4),
        ("progress", "smooth") => flag(1),
        ("tab" | "tab2" | "tab3", "right") => if on { (0x282, 0) } else { (0, 0x82) },
        ("tab" | "tab2" | "tab3", "left") => if on { (0x280, 2) } else { (0, 0x80) },
        ("tab" | "tab2" | "tab3", "bottom") => if on { (2, 0x80) } else { (0, 2) },
        ("tab" | "tab2" | "tab3", "buttons") => flag(0x100),
        ("tab" | "tab2" | "tab3", "wrap") => flag(0x200),
        ("updown", "left") if on => (8, 4),
        ("updown", "right") if on => (4, 8),
        ("updown", "wrap") => flag(1),
        ("updown", "horz") => flag(0x40),
        ("monthcal", "multi") => flag(2),
        _ => (0, 0),
    }
}

/// The side and the lines of the text for `Gui.Add`: `now` is the style that
/// the control was going to have. What a word takes away beats what others put.
pub fn sides(kind: ControlKind, options: &str, now: u32) -> u32 {
    let kind = match kind {
        ControlKind::Button => "button",
        ControlKind::CheckBox => "checkbox",
        ControlKind::RadioButton => "radio",
        ControlKind::GroupBox => "groupbox",
        ControlKind::Label => "text",
        ControlKind::Edit => "edit",
        ControlKind::Link => "link",
        ControlKind::DateTime => "datetime",
        ControlKind::Slider => "slider",
        _ => return now,
    };
    let (mut add, mut remove) = (0, 0);
    for raw in options.split_whitespace() {
        let word = raw.trim_start_matches(['+', '-']).to_ascii_lowercase();
        if matches!(word.as_str(), "right" | "left" | "center" | "wrap") {
            let (a, r) = bits(kind, &word, !raw.starts_with('-'), (now | add) as isize);
            (add, remove) = (add | a as u32, remove | r as u32);
        }
    }
    (now | add) & !remove
}

/// The styles of `GuiCtrl.Opt(options)`. False: Windows took none of them.
pub fn apply(hwnd: HWND, kind: &str, options: &str) -> bool {
    let long = |index: i32| unsafe { GetWindowLongPtrW(hwnd, index) };
    let send = |msg: u32, w: usize, l: isize| unsafe { SendMessageW(hwnd, msg, w, l) };
    let (old, old_ex) = (long(GWL_STYLE), long(GWL_EXSTYLE));
    let (mut add, mut remove, mut ex) = (0, 0, old_ex);
    for raw in options.split_whitespace() {
        let on = !raw.starts_with('-');
        let word = raw.trim_start_matches(['+', '-']).to_ascii_lowercase();
        let (e, digits) = word.strip_prefix('e').map_or((false, word.as_str()), |d| (true, d));
        let number = digits.strip_prefix("0x").map_or(digits.parse().ok(), |h| i64::from_str_radix(h, 16).ok());
        match number {
            Some(n) if e => ex = if on { ex | n as isize } else { ex & !(n as isize) },
            number => {
                let (a, r) = number.map_or_else(|| bits(kind, &word, on, old), |n| if on { (n as isize, 0) } else { (0, n as isize) });
                (add, remove) = (add | a, remove | r);
            }
        }
        let tail = |name: &str| word.strip_prefix(name).filter(|_| on)?.parse::<f64>().ok().map(|n| n as isize);
        match kind {
            "edit" if word.starts_with("limit") => {
                let limit = tail("limit");
                // `Limit`: to what fits.
                if on && limit.is_none_or(|n| n < 0) {
                    remove |= 0x80; // ES_AUTOHSCROLL
                }
                send(EM_LIMITTEXT, limit.unwrap_or(0).max(0) as usize, 0);
            }
            "edit" if word.starts_with("password") => {
                let mask = word[8..].chars().next().unwrap_or('\u{25CF}');
                send(EM_SETPASSWORDCHAR, if on { mask as usize } else { 0 }, 0);
            }
            "slider" => slider(hwnd, &word, on),
            _ => {}
        }
        if let Some((min, max)) = range(raw) {
            match kind {
                "slider" => {
                    send(TBM_SETRANGEMIN, 0, min as isize);
                    send(TBM_SETRANGEMAX, 1, max as isize);
                }
                "progress" => _ = send(PBM_SETRANGE32, min as usize, max as isize),
                "updown" => _ = send(UDM_SETRANGE32, min as usize, max as isize),
                _ => {}
            }
        }
    }
    let new = (old | add) & !remove;
    let mut done = new == old && ex == old_ex;
    if new != old {
        if kind == "button" && (new ^ old) & 1 != 0 {
            send(BM_SETSTYLE, (new & 0xF) as usize, 1);
        }
        unsafe { SetWindowLongPtrW(hwnd, GWL_STYLE, new) };
        done = long(GWL_STYLE) != old;
    }
    if ex != old_ex {
        // As in AHK, having had none is taken for a failure.
        done |= unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex) } != 0;
    }
    if new != old || ex != old_ex {
        unsafe {
            // NOSIZE | NOMOVE | NOZORDER | NOACTIVATE | FRAMECHANGED
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, 0x37);
            ark_win::InvalidateRect(hwnd, std::ptr::null(), 1);
        }
    }
    done
}

/// `RangeA-B`: what is not a number is 0, as in C.
pub fn range(word: &str) -> Option<(i32, i32)> {
    let word = word.to_ascii_lowercase();
    let tail = word.trim_start_matches('+').strip_prefix("range").filter(|t| !t.is_empty())?;
    let number = |t: &str| {
        let end = t.char_indices().skip_while(|(i, c)| *i == 0 && *c == '-').find(|(_, c)| !c.is_ascii_digit());
        t[..end.map_or(t.len(), |e| e.0)].parse().unwrap_or(0)
    };
    let max = tail.char_indices().skip(1).find(|(_, c)| *c == '-').map_or(0, |(i, _)| number(&tail[i + 1..]));
    Some((number(tail), max))
}

const INVERTED: &[u16] = &[b'A' as u16, b'r' as u16, b'k' as u16, b'I' as u16, b'n' as u16, b'v' as u16, 0];

#[link(name = "user32")]
extern "system" {
    fn SetPropW(hwnd: HWND, name: *const u16, value: isize) -> i32;
    fn GetPropW(hwnd: HWND, name: *const u16) -> isize;
}

/// The value of a slider for a position, or the other way round (`Invert`).
pub fn slider_value(hwnd: HWND, at: i32) -> i32 {
    let ends = |msg: u32| unsafe { SendMessageW(hwnd, msg, 0, 0) } as i32;
    if unsafe { GetPropW(hwnd, INVERTED.as_ptr()) } != 0 {
        ends(TBM_GETRANGEMAX).wrapping_sub(at).wrapping_add(ends(TBM_GETRANGEMIN))
    } else {
        at
    }
}

/// The words of a `Slider` that are not styles.
pub fn slider(hwnd: HWND, word: &str, on: bool) {
    let number = |name: &str| word.strip_prefix(name)?.parse::<f64>().ok().map(|n| n as isize);
    let send = |msg: u32, w: usize, l: isize| unsafe { SendMessageW(hwnd, msg, w, l) };
    if word == "invert" {
        unsafe { SetPropW(hwnd, INVERTED.as_ptr(), on as isize) };
    }
    if !on {
        return;
    }
    if let Some(n) = number("thick") {
        send(TBM_SETTHUMBLENGTH, n.max(0) as usize, 0);
    } else if let Some(n) = number("tickinterval") {
        send(TBM_SETTICFREQ, n.max(0) as usize, 0);
    } else if let Some(n) = number("line").filter(|n| *n > 0) {
        send(TBM_SETLINESIZE, 0, n);
    } else if let Some(n) = number("page").filter(|n| *n > 0) {
        send(TBM_SETPAGESIZE, 0, n);
    }
}

/// `Buddy1Name`, `Buddy2Name`: the controls at the ends of a slider.
pub fn slider_buddies(hwnd: HWND, options: &str, find: impl Fn(&str) -> Option<HWND>) {
    for word in options.split_whitespace() {
        let word = word.trim_start_matches('+');
        let Some(tail) = word.get(..5).filter(|w| w.eq_ignore_ascii_case("buddy")).map(|_| &word[5..]) else { continue };
        let mut chars = tail.chars();
        let first = chars.next() == Some('1');
        if let Some(buddy) = find(chars.as_str()) {
            unsafe { SendMessageW(hwnd, TBM_SETBUDDY, first as usize, buddy as isize) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{bits, range};

    #[test]
    fn ranges_are_read_like_autohotkey() {
        assert_eq!(range("Range-20--10"), Some((-20, -10)));
        assert_eq!(range("Range1.5-3"), Some((1, 3)));
        assert_eq!(range("rangex-9"), Some((0, 9)));
        assert_eq!((range("Range"), range("-Range1-2")), (None, None));
    }

    #[test]
    fn words_change_the_bits_that_autohotkey_changes() {
        assert_eq!(bits("checkbox", "right", true, 0), (0x220, 0x100));
        assert_eq!(bits("button", "right", false, 0x300), (0, 0));
        assert_eq!(bits("button", "center", false, 0x300), (0, 0x300));
        assert_eq!(bits("edit", "center", true, 2), (1, 2));
        assert_eq!(bits("text", "wrap", false, 0), (0xC, 0));
        assert_eq!(bits("tab3", "bottom", true, 0x80), (2, 0x80));
        assert_eq!(bits("treeview", "hscroll", false, 0), (0x8000, 0));
        assert_eq!(bits("slider", "tickinterval5", true, 0), (1, 0));
    }
}
