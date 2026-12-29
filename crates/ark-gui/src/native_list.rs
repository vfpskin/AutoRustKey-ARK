//! `ListView` and `TreeView` of a native `Gui()`, with the rules of AutoHotkey
//! v2 (measured against 2.0.33). Everything here is messages to the control,
//! so the script's thread calls it directly.

use ark_win::Utf16;
use ark_win::{SendMessageW, HWND, LPARAM, WPARAM};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

const LVM_SETIMAGELIST: u32 = 0x1003;
const LVM_GETITEMCOUNT: u32 = 0x1004;
const LVM_DELETEITEM: u32 = 0x1008;
const LVM_DELETEALLITEMS: u32 = 0x1009;
const LVM_GETNEXTITEM: u32 = 0x100C;
const LVM_ENSUREVISIBLE: u32 = 0x1013;
const LVM_DELETECOLUMN: u32 = 0x101C;
const LVM_SETCOLUMNWIDTH: u32 = 0x101E;
const LVM_GETHEADER: u32 = 0x101F;
const LVM_SETITEMSTATE: u32 = 0x102B;
const LVM_GETITEMSTATE: u32 = 0x102C;
const LVM_GETSELECTEDCOUNT: u32 = 0x1032;
const LVM_SETITEMW: u32 = 0x104C;
const LVM_INSERTITEMW: u32 = 0x104D;
const LVM_SORTITEMSEX: u32 = 0x1051;
const LVM_GETCOLUMNW: u32 = 0x105F;
const LVM_SETCOLUMNW: u32 = 0x1060;
const LVM_INSERTCOLUMNW: u32 = 0x1061;
const LVM_GETITEMTEXTW: u32 = 0x1073;
const LVM_SETITEMTEXTW: u32 = 0x1074;
const HDM_GETITEMCOUNT: u32 = 0x1200;
const TVM_SETIMAGELIST: u32 = 0x1109;

const LVIF_TEXT: u32 = 0x1;
const LVIF_IMAGE: u32 = 0x2;
const LVIS_FOCUSED: u32 = 0x1;
const LVIS_SELECTED: u32 = 0x2;
const LVIS_STATEIMAGEMASK: u32 = 0xF000;
const LVCF_FMT: u32 = 0x1;
const LVCF_WIDTH: u32 = 0x2;
const LVCF_TEXT: u32 = 0x4;
const LVCF_IMAGE: u32 = 0x10;
const LVCFMT_RIGHT: i32 = 1;
const LVCFMT_CENTER: i32 = 2;
const LVCFMT_JUSTIFY: i32 = 3;
const LVCFMT_IMAGE: i32 = 0x0800;
const LVCFMT_ICON_RIGHT: i32 = 0x1000;
const AUTO: isize = -1;
const AUTO_HEADER: isize = -2;

#[repr(C)]
struct Item {
    mask: u32,
    item: i32,
    sub_item: i32,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    text_max: i32,
    image: i32,
    lparam: isize,
}

impl Default for Item {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
struct Column {
    mask: u32,
    fmt: i32,
    cx: i32,
    text: *mut u16,
    text_max: i32,
    sub_item: i32,
    image: i32,
    order: i32,
    // Vista: cxMin, cxDefault, cxIdeal.
    more: [i32; 3],
}

impl Default for Column {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[link(name = "user32")]
extern "system" {
    fn IsWindow(hwnd: HWND) -> i32;
}
#[link(name = "shlwapi")]
extern "system" {
    fn StrCmpLogicalW(a: *const u16, b: *const u16) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn CompareStringW(locale: u32, flags: u32, a: *const u16, a_len: i32, b: *const u16, b_len: i32) -> i32;
}
#[link(name = "comctl32")]
extern "system" {
    fn ImageList_GetIconSize(list: isize, w: *mut i32, h: *mut i32) -> i32;
}

/// How a column is compared when it is sorted.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Compare {
    #[default]
    NoCase,
    Case,
    Locale,
    CaseLocale,
    Logical,
}

#[derive(Clone, Copy, Default, Debug)]
struct ColInfo {
    number: bool,
    compare: Compare,
    /// `Desc` / `SortDesc`: the first click sorts downwards.
    prefer_down: bool,
    no_sort: bool,
    /// `Uni`: a second click does not reverse it.
    one_way: bool,
}

#[derive(Default)]
struct ListInfo {
    hwnd: isize,
    cols: Vec<ColInfo>,
    /// Option `NoSort` of the control: a click on the header sorts nothing.
    no_sort: bool,
    /// Column sorted last, and whether upwards.
    sorted: Option<(usize, bool)>,
}

static LISTS: Mutex<Vec<ListInfo>> = Mutex::new(Vec::new());
/// The control a script method is changing: that raises no events, as in AHK.
static SILENT: AtomicIsize = AtomicIsize::new(0);

struct Silence;

impl Silence {
    fn of(hwnd: HWND) -> Self {
        SILENT.store(hwnd as isize, Ordering::SeqCst);
        Silence
    }
}

impl Drop for Silence {
    fn drop(&mut self) {
        SILENT.store(0, Ordering::SeqCst);
    }
}

pub fn is_silent(hwnd: HWND) -> bool {
    SILENT.load(Ordering::SeqCst) == hwnd as isize
}

fn with_info<R>(hwnd: HWND, f: impl FnOnce(&mut ListInfo) -> R) -> R {
    let mut lists = LISTS.lock().unwrap_or_else(|p| p.into_inner());
    if !lists.iter().any(|l| l.hwnd == hwnd as isize) {
        lists.retain(|l| unsafe { IsWindow(l.hwnd as HWND) } != 0);
        lists.push(ListInfo { hwnd: hwnd as isize, ..Default::default() });
    }
    f(lists.iter_mut().find(|l| l.hwnd == hwnd as isize).expect("just added"))
}

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, w as WPARAM, l as LPARAM) }
}

fn wide(text: &str) -> Vec<u16> {
    text.utf16().chain(std::iter::once(0)).collect()
}

/// One word of an option list: `-Check`, `+Select`, `Check0`, `Col2`.
struct Word<'a> {
    raw: &'a str,
    on: bool,
    name: String,
    number: Option<i32>,
}

fn words(options: &str) -> impl Iterator<Item = Word<'_>> {
    options.split_whitespace().map(|raw| {
        let body = raw.trim_start_matches(['+', '-']);
        let cut = body.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(body.len());
        let number = body[cut..].parse().ok();
        // A tail that is not a number makes the whole word unknown.
        let name = if number.is_some() || cut == body.len() { &body[..cut] } else { "?" };
        let on = !raw.starts_with('-');
        Word { raw, on, name: name.to_ascii_lowercase(), number }
    })
}

impl Word<'_> {
    /// For `Select`, `Select1`, `Select0`, `-Select`.
    fn switch(&self) -> bool {
        self.on && self.number != Some(0)
    }
}

// ---- styles -----------------------------------------------------------

const GWL_STYLE: i32 = -16;
const TVS_EDITLABELS: isize = 0x8;
const TVS_CHECKBOXES: isize = 0x100;

fn change_style(hwnd: HWND, add: isize, remove: isize) {
    unsafe {
        let old = ark_win::GetWindowLongPtrW(hwnd, GWL_STYLE);
        let new = old & !remove | add;
        if new != old {
            ark_win::SetWindowLongPtrW(hwnd, GWL_STYLE, new);
            // NOSIZE | NOMOVE | NOZORDER | NOACTIVATE | FRAMECHANGED
            ark_win::SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, 0x37);
        }
    }
}

/// The view that the options ask for: the last one. Any `Icon…` is icons.
pub fn list_view(options: &str) -> Option<&'static str> {
    options.split_whitespace().rev().find_map(|raw| {
        let body = raw.trim_start_matches(['+', '-']).to_ascii_lowercase();
        let named = ["report", "iconsmall", "list", "tile"].into_iter().find(|v| *v == body);
        named.or(body.starts_with("icon").then_some("icon"))
    })
}

/// The options of a `ListView` that are styles, from `Gui.Add` (`new`) or
/// `Opt`. The words that are for every control are ignored.
pub fn list_style(hwnd: HWND, options: &str, new: bool) {
    const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
    const LVM_SETVIEW: u32 = 0x108E;
    const TILE: usize = 4;
    let mut ex = (0isize, 0isize);
    if new {
        ex.0 = 0x30; // LVS_EX_HEADERDRAGDROP | LVS_EX_FULLROWSELECT
    }
    let mut style = (0isize, 0isize);
    for raw in options.split_whitespace() {
        let body = raw.trim_start_matches(['+', '-']);
        let on = !raw.starts_with('-');
        let lower = body.to_ascii_lowercase();
        let mut set = |bits: isize, on: bool| {
            style = if on { (style.0 | bits, style.1 & !bits) } else { (style.0 & !bits, style.1 | bits) };
        };
        let ex_bits = match lower.as_str() {
            "grid" => 1,
            "checked" => 4,
            "multi" => {
                set(0x4, !on);
                continue;
            }
            "hdr" => {
                set(0x4000, !on);
                continue;
            }
            "nosorthdr" => {
                set(0x8000, on);
                continue;
            }
            "nosort" => {
                with_info(hwnd, |list| list.no_sort = on);
                continue;
            }
            "readonly" => {
                set(0x200, !on);
                continue;
            }
            "sort" => {
                set(if on { 0x10 } else { 0x30 }, on);
                continue;
            }
            "sortdesc" => {
                set(if on { 0x20 } else { 0x30 }, on);
                continue;
            }
            "report" | "iconsmall" | "list" | "tile" => continue,
            _ => match lower.strip_prefix("lv").map(|n| n.strip_prefix("0x").map_or(n.parse().ok(), |h| isize::from_str_radix(h, 16).ok())) {
                Some(Some(bits)) => bits,
                _ => continue,
            },
        };
        ex = if on { (ex.0 | ex_bits, ex.1 & !ex_bits) } else { (ex.0 & !ex_bits, ex.1 | ex_bits) };
    }
    let view = list_view(options);
    if let Some(view) = view.filter(|v| new || *v != "tile") {
        style.1 |= 3; // LVS_TYPEMASK
        style.0 = style.0 & !3 | match view { "report" => 1, "iconsmall" => 2, "list" => 3, _ => 0 };
    }
    change_style(hwnd, style.0, style.1);
    if view == Some("tile") {
        send(hwnd, LVM_SETVIEW, TILE, 0);
    }
    let mask = ex.0 | ex.1;
    if mask != 0 {
        send(hwnd, LVM_SETEXTENDEDLISTVIEWSTYLE, mask as usize, ex.0);
    }
}

/// The same for a `TreeView` (the check boxes need the window to exist).
pub fn tree_style(hwnd: HWND, options: &str) {
    for raw in options.split_whitespace() {
        let on = !raw.starts_with('-');
        let (bits, on) = match raw.trim_start_matches(['+', '-']).to_ascii_lowercase().as_str() {
            "checked" => (TVS_CHECKBOXES, on),
            "readonly" => (TVS_EDITLABELS, !on),
            _ => continue,
        };
        change_style(hwnd, if on { bits } else { 0 }, if on { 0 } else { bits });
    }
}

// ---- rows -------------------------------------------------------------

#[derive(Default)]
struct RowOptions {
    state: u32,
    mask: u32,
    /// 0-based; -1 is no icon.
    icon: Option<i32>,
    first_col: usize,
    visible: bool,
}

fn row_options(options: &str) -> Result<RowOptions, String> {
    let mut o = RowOptions::default();
    for w in words(options) {
        let bits = match w.name.as_str() {
            "select" => (LVIS_SELECTED, LVIS_SELECTED),
            "focus" => (LVIS_FOCUSED, LVIS_FOCUSED),
            "check" => (LVIS_STATEIMAGEMASK, if w.switch() { 0x2000 } else { 0x1000 }),
            "vis" => {
                o.visible = w.switch();
                continue;
            }
            "icon" => {
                o.icon = Some(w.number.unwrap_or(0) - 1);
                continue;
            }
            "col" if w.number.is_some_and(|n| n > 0) => {
                o.first_col = w.number.unwrap_or(1) as usize - 1;
                continue;
            }
            _ => return Err(w.raw.to_string()),
        };
        o.mask |= bits.0;
        if bits.0 == LVIS_STATEIMAGEMASK || w.switch() {
            o.state = o.state & !bits.0 | bits.1;
        }
    }
    Ok(o)
}

fn set_state(hwnd: HWND, row: isize, o: &RowOptions) {
    if o.mask != 0 {
        let it = Item { state: o.state, state_mask: o.mask, ..Default::default() };
        send(hwnd, LVM_SETITEMSTATE, row as usize, &it as *const Item as isize);
    }
    if o.visible && row >= 0 {
        send(hwnd, LVM_ENSUREVISIBLE, row as usize, 0);
    }
}

fn set_text(hwnd: HWND, row: usize, col: usize, text: &str) {
    let mut w = wide(text);
    let it = Item { sub_item: col as i32, text: w.as_mut_ptr(), ..Default::default() };
    send(hwnd, LVM_SETITEMTEXTW, row, &it as *const Item as isize);
}

pub fn row_count(hwnd: HWND) -> usize {
    send(hwnd, LVM_GETITEMCOUNT, 0, 0).max(0) as usize
}

pub fn col_count(hwnd: HWND) -> usize {
    send(send(hwnd, LVM_GETHEADER, 0, 0) as HWND, HDM_GETITEMCOUNT, 0, 0).max(0) as usize
}

/// `Add` / `Insert` (`at`: 1-based). The new row, or the option that is wrong.
pub fn insert_row(hwnd: HWND, at: Option<usize>, options: &str, cells: &[Option<String>]) -> Result<usize, String> {
    let o = row_options(options)?;
    let _silent = Silence::of(hwnd);
    let cell = |i: usize| i.checked_sub(o.first_col).and_then(|i| cells.get(i)?.as_deref());
    let mut first = wide(cell(0).unwrap_or(""));
    let it = Item {
        mask: LVIF_TEXT | if o.icon.is_some() { LVIF_IMAGE } else { 0 },
        item: at.map_or(i32::MAX, |n| n.saturating_sub(1).min(i32::MAX as usize) as i32),
        text: first.as_mut_ptr(),
        image: o.icon.unwrap_or(0),
        ..Default::default()
    };
    let row = send(hwnd, LVM_INSERTITEMW, 0, &it as *const Item as isize);
    if row < 0 {
        return Ok(0);
    }
    for col in 1..(o.first_col + cells.len()) {
        if let Some(text) = cell(col) {
            set_text(hwnd, row as usize, col, text);
        }
    }
    set_state(hwnd, row, &o);
    Ok(row as usize + 1)
}

/// `Modify` (`row` 0: all). Without options or texts it selects, as AHK does.
pub fn modify_row(hwnd: HWND, row: usize, options: &str, cells: &[Option<String>]) -> Result<(), String> {
    let o = row_options(options)?;
    let _silent = Silence::of(hwnd);
    set_state(hwnd, row as isize - 1, &o);
    let rows = if row == 0 { 0..row_count(hwnd) } else { row - 1..row };
    for r in rows {
        if let Some(image) = o.icon {
            let it = Item { mask: LVIF_IMAGE, item: r as i32, image, ..Default::default() };
            send(hwnd, LVM_SETITEMW, 0, &it as *const Item as isize);
        }
        for (i, text) in cells.iter().enumerate() {
            if let Some(text) = text {
                set_text(hwnd, r, o.first_col + i, text);
            }
        }
    }
    Ok(())
}

pub fn delete_rows(hwnd: HWND, row: Option<usize>) {
    match row {
        None => send(hwnd, LVM_DELETEALLITEMS, 0, 0),
        Some(n) => send(hwnd, LVM_DELETEITEM, n.wrapping_sub(1), 0),
    };
}

pub fn is_checked(hwnd: HWND, row: usize) -> bool {
    send(hwnd, LVM_GETITEMSTATE, row, LVIS_STATEIMAGEMASK as isize) >> 12 == 2
}

/// `GetNext(Start, Type)`: the next selected (or `C`hecked, `F`ocused) row.
pub fn next_row(hwnd: HWND, start: usize, kind: &str) -> Result<usize, String> {
    let flag = match kind.trim().chars().next().map(|c| c.to_ascii_lowercase()) {
        None => 2, // LVNI_SELECTED
        Some('f') => 1,
        Some('c') => {
            let found = (start..row_count(hwnd)).find(|r| is_checked(hwnd, *r));
            return Ok(found.map_or(0, |r| r + 1));
        }
        Some(_) => return Err(kind.to_string()),
    };
    Ok((send(hwnd, LVM_GETNEXTITEM, start.wrapping_sub(1), flag) + 1).max(0) as usize)
}

/// `GetCount(Mode)`: rows, `S`elected rows or `Col`umns.
pub fn count(hwnd: HWND, mode: &str) -> Result<usize, String> {
    match mode.trim().chars().next().map(|c| c.to_ascii_lowercase()) {
        None => Ok(row_count(hwnd)),
        Some('s') => Ok(send(hwnd, LVM_GETSELECTEDCOUNT, 0, 0).max(0) as usize),
        Some('c') => Ok(col_count(hwnd)),
        Some(_) => Err(mode.to_string()),
    }
}

fn cell_text(hwnd: HWND, row: usize, col: usize) -> String {
    let mut buf = vec![0u16; 8192];
    let it = Item { sub_item: col as i32, text: buf.as_mut_ptr(), text_max: 8192, ..Default::default() };
    let n = send(hwnd, LVM_GETITEMTEXTW, row, &it as *const Item as isize);
    ark_win::from_utf16(&buf[..n.clamp(0, 8191) as usize])
}

/// `GetText(Row, Col)`; row 0 is the header. `None`: there is no such row.
pub fn text(hwnd: HWND, row: usize, col: usize) -> Option<String> {
    if row > 0 {
        return (row <= row_count(hwnd)).then(|| cell_text(hwnd, row - 1, col.saturating_sub(1)));
    }
    let mut buf = vec![0u16; 1024];
    let it = Column { mask: LVCF_TEXT, text: buf.as_mut_ptr(), text_max: 1024, ..Default::default() };
    if send(hwnd, LVM_GETCOLUMNW, col.saturating_sub(1), &it as *const Column as isize) == 0 {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
    Some(ark_win::from_utf16(&buf[..len]))
}

// ---- columns ----------------------------------------------------------

#[derive(Default)]
struct ColOptions {
    width: Option<isize>,
    align: Option<i32>,
    icon: Option<i32>,
    icon_right: Option<bool>,
    sort: Option<bool>,
    changes: Vec<fn(&mut ColInfo)>,
    number: Option<bool>,
}

fn col_options(options: &str) -> Result<ColOptions, String> {
    let mut o = ColOptions::default();
    for w in words(options) {
        let on = w.on;
        match (w.name.as_str(), w.number) {
            ("", Some(n)) if on => o.width = Some(n as isize),
            ("auto", None) => o.width = Some(AUTO),
            ("autohdr", None) => o.width = Some(AUTO_HEADER),
            ("integer" | "float", None) => {
                o.number = Some(on);
                o.align = o.align.or(Some(if on { LVCFMT_RIGHT } else { 0 }));
            }
            ("text", None) => o.number = Some(false),
            ("left", None) => o.align = Some(0),
            ("right", None) => o.align = Some(if on { LVCFMT_RIGHT } else { 0 }),
            ("center", None) => o.align = Some(if on { LVCFMT_CENTER } else { 0 }),
            ("sort", None) => {
                o.sort = Some(true);
                o.changes.push(|c| c.prefer_down = false);
            }
            ("sortdesc", None) => {
                o.sort = Some(false);
                o.changes.push(|c| c.prefer_down = true);
            }
            ("desc", None) => o.changes.push(if on { |c| c.prefer_down = true } else { |c| c.prefer_down = false }),
            ("nosort", None) => o.changes.push(if on { |c| c.no_sort = true } else { |c| c.no_sort = false }),
            ("uni", None) => o.changes.push(if on { |c| c.one_way = true } else { |c| c.one_way = false }),
            ("case", None) if on => o.changes.push(|c| c.compare = Compare::Case),
            ("caselocale", None) if on => o.changes.push(|c| c.compare = Compare::CaseLocale),
            ("locale", None) if on => o.changes.push(|c| c.compare = Compare::Locale),
            ("logical", None) if on => o.changes.push(|c| c.compare = Compare::Logical),
            ("case" | "caselocale" | "locale" | "logical", None) => o.changes.push(|c| c.compare = Compare::NoCase),
            ("icon", n) => o.icon = Some(if on { n.unwrap_or(0) - 1 } else { -1 }),
            ("iconright", None) => o.icon_right = Some(on),
            _ => return Err(w.raw.to_string()),
        }
    }
    Ok(o)
}

/// `ModifyCol(Col, Options, Title)`; `col` 1-based. An unknown column is
/// ignored, as in AHK.
pub fn modify_col(hwnd: HWND, col: usize, options: &str, title: Option<&str>) -> Result<(), String> {
    let o = col_options(options)?;
    if col == 0 || col > col_count(hwnd) {
        return Ok(());
    }
    apply_col(hwnd, col - 1, &o, title);
    Ok(())
}

fn apply_col(hwnd: HWND, col: usize, o: &ColOptions, title: Option<&str>) {
    let _silent = Silence::of(hwnd);
    let old = Column { mask: LVCF_FMT, ..Default::default() };
    send(hwnd, LVM_GETCOLUMNW, col, &old as *const Column as isize);
    let mut new = Column { fmt: old.fmt, ..Default::default() };
    if let Some(align) = o.align {
        new.fmt = new.fmt & !LVCFMT_JUSTIFY | align;
    }
    if let Some(icon) = o.icon {
        new.fmt = if icon < 0 { new.fmt & !LVCFMT_IMAGE } else { new.fmt | LVCFMT_IMAGE };
        (new.image, new.mask) = (icon.max(0), new.mask | if icon < 0 { 0 } else { LVCF_IMAGE });
    }
    if let Some(right) = o.icon_right {
        new.fmt = if right { new.fmt | LVCFMT_ICON_RIGHT } else { new.fmt & !LVCFMT_ICON_RIGHT };
    }
    if new.fmt != old.fmt {
        new.mask |= LVCF_FMT;
    }
    let mut text = wide(title.unwrap_or(""));
    if title.is_some() {
        new.mask |= LVCF_TEXT;
        new.text = text.as_mut_ptr();
    }
    if new.mask != 0 {
        send(hwnd, LVM_SETCOLUMNW, col, &new as *const Column as isize);
    }
    if let Some(width) = o.width {
        let auto = matches!(width, AUTO | AUTO_HEADER);
        send(hwnd, LVM_SETCOLUMNWIDTH, col, if auto { width } else { crate::native::scaled(hwnd, width as i32) as isize });
    }
    with_info(hwnd, |list| {
        let info = list.col(col);
        if let Some(number) = o.number {
            info.number = number;
        }
        for change in &o.changes {
            change(info);
        }
    });
    if let Some(up) = o.sort {
        sort(hwnd, col, up);
    }
}

/// `ModifyCol()`: every column as wide as its contents.
pub fn fit_cols(hwnd: HWND) {
    for col in 0..col_count(hwnd) {
        send(hwnd, LVM_SETCOLUMNWIDTH, col, AUTO);
    }
}

/// `InsertCol(Col, Options, Title)`: the new column.
pub fn insert_col(hwnd: HWND, at: Option<usize>, options: &str, title: &str) -> Result<usize, String> {
    let o = col_options(options)?;
    let total = col_count(hwnd);
    let at = at.map_or(total, |n| n.saturating_sub(1).min(total));
    let mut t = wide(title);
    let lc = Column { mask: LVCF_FMT | LVCF_WIDTH | LVCF_TEXT, text: t.as_mut_ptr(), ..Default::default() };
    let col = send(hwnd, LVM_INSERTCOLUMNW, at, &lc as *const Column as isize);
    if col < 0 {
        return Ok(0);
    }
    let col = col as usize;
    with_info(hwnd, |list| {
        list.col(total.max(col));
        list.cols.insert(col, ColInfo::default());
        if let Some((sorted, _)) = &mut list.sorted {
            *sorted += (*sorted >= col) as usize;
        }
    });
    apply_col(hwnd, col, &ColOptions { width: o.width.or(Some(AUTO_HEADER)), ..o }, None);
    Ok(col + 1)
}

/// `false`: there is no such column.
pub fn delete_col(hwnd: HWND, col: usize) -> bool {
    if col == 0 || send(hwnd, LVM_DELETECOLUMN, col - 1, 0) == 0 {
        return false;
    }
    with_info(hwnd, |list| {
        if col <= list.cols.len() {
            list.cols.remove(col - 1);
        }
        list.sorted = match list.sorted {
            Some((c, _)) if c == col - 1 => None,
            Some((c, up)) if c > col - 1 => Some((c - 1, up)),
            other => other,
        };
    });
    true
}

impl ListInfo {
    fn col(&mut self, col: usize) -> &mut ColInfo {
        if self.cols.len() <= col {
            self.cols.resize(col + 1, ColInfo::default());
        }
        &mut self.cols[col]
    }
}

/// A click on the header of `col` (0-based).
pub fn click_header(hwnd: HWND, col: usize) {
    let up = with_info(hwnd, |list| {
        let info = *list.col(col);
        if info.no_sort || list.no_sort {
            return None;
        }
        Some(match list.sorted {
            Some((c, up)) if c == col && !info.one_way => !up,
            _ => !info.prefer_down,
        })
    });
    if let Some(up) = up {
        sort(hwnd, col, up);
    }
}

fn number(text: &str) -> f64 {
    let t = text.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return i64::from_str_radix(hex, 16).unwrap_or(0) as f64;
    }
    // `atof`: what there is of a number at the start.
    let mut end = 0;
    for (i, c) in t.char_indices() {
        let sign = (c == '-' || c == '+') && (i == 0 || t[..i].ends_with(['e', 'E']));
        if !(c.is_ascii_digit() || c == '.' || sign || (c == 'e' || c == 'E') && end > 0) {
            break;
        }
        end = i + 1;
    }
    (0..=end).rev().find_map(|n| t[..n].parse::<f64>().ok()).filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn compare(how: Compare, a: &str, b: &str) -> std::cmp::Ordering {
    let (wa, wb) = (wide(a), wide(b));
    let locale = |flags: u32| unsafe { CompareStringW(0x400, flags, wa.as_ptr(), -1, wb.as_ptr(), -1) - 2 }.cmp(&0);
    match how {
        Compare::NoCase => a.to_lowercase().utf16().cmp(b.to_lowercase().utf16()),
        Compare::Case => wa.cmp(&wb),
        Compare::Locale => locale(1), // NORM_IGNORECASE
        Compare::CaseLocale => locale(0),
        Compare::Logical => unsafe { StrCmpLogicalW(wa.as_ptr(), wb.as_ptr()) }.cmp(&0),
    }
}

fn sort(hwnd: HWND, col: usize, up: bool) {
    let info = with_info(hwnd, |list| {
        list.sorted = Some((col, up));
        *list.col(col)
    });
    let texts: Vec<String> = (0..row_count(hwnd)).map(|r| cell_text(hwnd, r, col)).collect();
    let numbers: Vec<f64> = if info.number { texts.iter().map(|t| number(t)).collect() } else { Vec::new() };
    // The place of each row, so that the callback (which runs on the thread
    // of the window) only compares two numbers.
    let mut order: Vec<usize> = (0..texts.len()).collect();
    order.sort_by(|a, b| {
        let by = if info.number { numbers[*a].total_cmp(&numbers[*b]) } else { compare(info.compare, &texts[*a], &texts[*b]) };
        if up { by } else { by.reverse() }
    });
    let mut place = vec![0i32; order.len()];
    for (at, row) in order.iter().enumerate() {
        place[*row] = at as i32;
    }
    unsafe extern "system" fn by_place(a: isize, b: isize, data: isize) -> i32 {
        let place = &*(data as *const Vec<i32>);
        let at = |i: isize| place.get(i as usize).copied().unwrap_or(0);
        at(a) - at(b)
    }
    let _silent = Silence::of(hwnd);
    send(hwnd, LVM_SORTITEMSEX, &place as *const Vec<i32> as usize, by_place as *const () as isize);
}

// ---- TreeView ---------------------------------------------------------

const TVM_INSERTITEMW: u32 = 0x1132;
const TVM_DELETEITEM: u32 = 0x1101;
const TVM_EXPAND: u32 = 0x1102;
const TVM_GETCOUNT: u32 = 0x1105;
const TVM_GETNEXTITEM: u32 = 0x110A;
const TVM_SELECTITEM: u32 = 0x110B;
const TVM_SORTCHILDREN: u32 = 0x1113;
const TVM_ENSUREVISIBLE: u32 = 0x1114;
const TVM_GETITEMSTATE: u32 = 0x1127;
const TVM_GETITEMW: u32 = 0x113E;
const TVM_SETITEMW: u32 = 0x113F;
const TVI_ROOT: isize = -0x10000;
const TVI_FIRST: isize = -0xFFFF;
const TVI_LAST: isize = -0xFFFE;
const TVI_SORT: isize = -0xFFFD;
const TVIF_TEXT: u32 = 0x1;
const TVIF_IMAGE: u32 = 0x2;
const TVIF_PARAM: u32 = 0x4;
const TVIF_STATE: u32 = 0x8;
const TVIF_SELECTEDIMAGE: u32 = 0x20;
const TVIS_BOLD: u32 = 0x10;
const TVIS_EXPANDED: u32 = 0x20;
const TVIS_STATEIMAGEMASK: u32 = 0xF000;
const NEXT: usize = 1;
const PREVIOUS: usize = 2;
const PARENT: usize = 3;
const CHILD: usize = 4;
const FIRST_VISIBLE: usize = 5;
const CARET: usize = 9;

#[repr(C)]
#[derive(Clone, Copy)]
struct TreeItem {
    mask: u32,
    item: isize,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    text_max: i32,
    image: i32,
    selected_image: i32,
    children: i32,
    lparam: isize,
}

impl Default for TreeItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
struct TreeInsert {
    parent: isize,
    after: isize,
    item: TreeItem,
}

/// Script ids (the `lParam` of the item) and handles, per control.
static TREES: Mutex<Vec<(isize, u32, isize)>> = Mutex::new(Vec::new());
static NEXT_TREE_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x10000);

fn trees() -> std::sync::MutexGuard<'static, Vec<(isize, u32, isize)>> {
    TREES.lock().unwrap_or_else(|p| p.into_inner())
}

fn handle(hwnd: HWND, id: u32) -> Option<isize> {
    trees().iter().find(|(h, i, _)| *h == hwnd as isize && *i == id).map(|t| t.2)
}

pub fn tree_id(hwnd: HWND, item: isize) -> u32 {
    if item == 0 {
        return 0;
    }
    trees().iter().find(|(h, _, i)| *h == hwnd as isize && *i == item).map_or(0, |t| t.1)
}

fn tree_next(hwnd: HWND, flag: usize, item: isize) -> isize {
    send(hwnd, TVM_GETNEXTITEM, flag, item)
}

/// The item after `item` in the order they are drawn, open or not.
fn tree_walk(hwnd: HWND, item: isize) -> isize {
    let child = tree_next(hwnd, CHILD, item);
    if child != 0 {
        return child;
    }
    let mut at = item;
    while at != 0 {
        let next = tree_next(hwnd, NEXT, at);
        if next != 0 {
            return next;
        }
        at = tree_next(hwnd, PARENT, at);
    }
    0
}

#[derive(Default)]
struct TreeOptions {
    state: u32,
    mask: u32,
    expand: Option<bool>,
    after: Option<isize>,
    sort: bool,
    select: bool,
    /// `Vis` / `VisFirst`.
    visible: Option<bool>,
    icon: Option<i32>,
}

fn tree_options(hwnd: HWND, options: &str) -> Result<TreeOptions, String> {
    let mut o = TreeOptions::default();
    for w in words(options) {
        let on = w.switch();
        match (w.name.as_str(), w.number) {
            ("bold", _) => (o.mask, o.state) = (o.mask | TVIS_BOLD, if on { o.state | TVIS_BOLD } else { o.state & !TVIS_BOLD }),
            ("check", _) => {
                o.mask |= TVIS_STATEIMAGEMASK;
                o.state = o.state & !TVIS_STATEIMAGEMASK | if on { 0x2000 } else { 0x1000 };
            }
            ("expand", _) => o.expand = Some(on),
            ("first", None) => o.after = Some(TVI_FIRST),
            ("sort", None) => o.sort = true,
            ("select", _) => o.select = on,
            ("vis", None) => o.visible = Some(false),
            ("visfirst", None) => o.visible = Some(true),
            ("icon", n) => o.icon = Some(n.unwrap_or(0) - 1),
            ("", Some(n)) => o.after = handle(hwnd, n.max(0) as u32),
            _ => return Err(w.raw.to_string()),
        }
    }
    Ok(o)
}

fn tree_apply(hwnd: HWND, item: isize, o: &TreeOptions) {
    if o.mask != 0 {
        let it = TreeItem { mask: TVIF_STATE, item, state: o.state, state_mask: o.mask, ..Default::default() };
        send(hwnd, TVM_SETITEMW, 0, &it as *const TreeItem as isize);
    }
    if let Some(open) = o.expand {
        send(hwnd, TVM_EXPAND, if open { 2 } else { 1 }, item);
    }
    if let Some(first) = o.visible {
        if first {
            send(hwnd, TVM_SELECTITEM, FIRST_VISIBLE, item);
        } else {
            send(hwnd, TVM_ENSUREVISIBLE, 0, item);
        }
    }
    if o.select {
        send(hwnd, TVM_SELECTITEM, CARET, item);
    }
}

/// `Add(Name, Parent, Options)`: the new item, 0 if the parent does not exist.
pub fn tree_add(hwnd: HWND, text: &str, parent: u32, options: &str) -> Result<u32, String> {
    let o = tree_options(hwnd, options)?;
    let parent = if parent == 0 { Some(TVI_ROOT) } else { handle(hwnd, parent) };
    let Some(parent) = parent else { return Ok(0) };
    let _silent = Silence::of(hwnd);
    let id = NEXT_TREE_ID.fetch_add(1, Ordering::Relaxed);
    let mut w = wide(text);
    // An item without children can only be open from the start.
    let open = if o.expand == Some(true) { TVIS_EXPANDED } else { 0 };
    let ins = TreeInsert {
        parent,
        after: if o.sort { TVI_SORT } else { o.after.unwrap_or(TVI_LAST) },
        item: TreeItem {
            mask: TVIF_TEXT | TVIF_PARAM | TVIF_STATE | if o.icon.is_some() { TVIF_IMAGE | TVIF_SELECTEDIMAGE } else { 0 },
            text: w.as_mut_ptr(),
            lparam: id as isize,
            state: open,
            state_mask: open,
            image: o.icon.unwrap_or(0),
            selected_image: o.icon.unwrap_or(0),
            ..Default::default()
        },
    };
    let item = send(hwnd, TVM_INSERTITEMW, 0, &ins as *const TreeInsert as isize);
    if item == 0 {
        return Ok(0);
    }
    {
        let mut all = trees();
        all.retain(|(h, _, _)| *h == hwnd as isize || unsafe { IsWindow(*h as HWND) } != 0);
        all.push((hwnd as isize, id, item));
    }
    tree_apply(hwnd, item, &TreeOptions { expand: None, ..o });
    Ok(id)
}

/// `Modify(Item, Options, NewName)`. `Ok(false)`: there is no such item.
pub fn tree_modify(hwnd: HWND, id: u32, options: &str, text: Option<&str>) -> Result<bool, String> {
    let o = tree_options(hwnd, options)?;
    let _silent = Silence::of(hwnd);
    if id == 0 {
        if o.sort {
            send(hwnd, TVM_SORTCHILDREN, 0, TVI_ROOT);
        }
        return Ok(true);
    }
    let Some(item) = handle(hwnd, id) else { return Ok(false) };
    if text.is_none() && options.trim().is_empty() {
        send(hwnd, TVM_SELECTITEM, CARET, item);
        return Ok(true);
    }
    let mut w = wide(text.unwrap_or(""));
    let mut it = TreeItem { item, text: w.as_mut_ptr(), ..Default::default() };
    if text.is_some() {
        it.mask |= TVIF_TEXT;
    }
    if let Some(icon) = o.icon {
        it.mask |= TVIF_IMAGE | TVIF_SELECTEDIMAGE;
        (it.image, it.selected_image) = (icon, icon);
    }
    if it.mask != 0 {
        send(hwnd, TVM_SETITEMW, 0, &it as *const TreeItem as isize);
    }
    if o.sort {
        send(hwnd, TVM_SORTCHILDREN, 0, item);
    }
    tree_apply(hwnd, item, &o);
    Ok(true)
}

/// `Delete(Item?)`. `false`: there is no such item.
pub fn tree_delete(hwnd: HWND, id: Option<u32>) -> bool {
    let Some(id) = id else {
        trees().retain(|(h, _, _)| *h != hwnd as isize);
        send(hwnd, TVM_DELETEITEM, 0, TVI_ROOT);
        return true;
    };
    let Some(item) = handle(hwnd, id) else { return false };
    // Its children go with it.
    let mut gone = vec![item];
    let mut at = 0;
    while at < gone.len() {
        let mut child = tree_next(hwnd, CHILD, gone[at]);
        while child != 0 {
            gone.push(child);
            child = tree_next(hwnd, NEXT, child);
        }
        at += 1;
    }
    trees().retain(|(h, _, i)| *h != hwnd as isize || !gone.contains(i));
    send(hwnd, TVM_DELETEITEM, 0, item);
    true
}

/// `GetNext(Item, Type)`: the next sibling, or with `Full` / `Checked` the
/// next item (checked) of the whole tree. `Err`: the type is wrong.
pub fn tree_get_next(hwnd: HWND, id: u32, kind: Option<&str>) -> Result<u32, ()> {
    let from = if id == 0 { 0 } else { handle(hwnd, id).unwrap_or(0) };
    if id != 0 && from == 0 {
        return Ok(0);
    }
    let Some(kind) = kind else {
        return Ok(tree_id(hwnd, tree_next(hwnd, if id == 0 { 0 } else { NEXT }, from)));
    };
    let checked = match kind.trim().chars().next().map(|c| c.to_ascii_lowercase()) {
        Some('c') => true,
        Some('f') => false,
        _ => return Err(()),
    };
    let mut item = if id == 0 { tree_next(hwnd, 0, 0) } else { tree_walk(hwnd, from) };
    while item != 0 && checked && !tree_state(hwnd, item, 'c') {
        item = tree_walk(hwnd, item);
    }
    Ok(tree_id(hwnd, item))
}

/// `GetPrev`, `GetParent`, `GetChild` (item 0: the first one), `GetSelection`.
pub fn tree_relative(hwnd: HWND, id: u32, what: &str) -> u32 {
    let item = handle(hwnd, id).unwrap_or(0);
    let found = match what {
        "getselection" => tree_next(hwnd, CARET, 0),
        "getchild" if id == 0 => tree_next(hwnd, 0, 0),
        _ if item == 0 => 0,
        "getprev" => tree_next(hwnd, PREVIOUS, item),
        "getparent" => tree_next(hwnd, PARENT, item),
        _ => tree_next(hwnd, CHILD, item),
    };
    tree_id(hwnd, found)
}

fn tree_state(hwnd: HWND, item: isize, what: char) -> bool {
    let state = send(hwnd, TVM_GETITEMSTATE, item as usize, 0xFFFF) as u32;
    match what {
        'e' => state & TVIS_EXPANDED != 0,
        'b' => state & TVIS_BOLD != 0,
        _ => (state & TVIS_STATEIMAGEMASK) >> 12 == 2,
    }
}

/// `Get(Item, "Expand" | "Check" | "Bold")`.
pub fn tree_get(hwnd: HWND, id: u32, what: &str) -> bool {
    let what = what.trim().chars().next().map_or('c', |c| c.to_ascii_lowercase());
    handle(hwnd, id).is_some_and(|item| tree_state(hwnd, item, what))
}

pub fn tree_count(hwnd: HWND) -> usize {
    // The control answers with 16 bits.
    send(hwnd, TVM_GETCOUNT, 0, 0) as u16 as usize
}

/// `None`: there is no such item.
pub fn tree_text(hwnd: HWND, id: u32) -> Option<String> {
    let item = handle(hwnd, id)?;
    let mut buf = vec![0u16; 4096];
    let it = TreeItem { mask: TVIF_TEXT, item, text: buf.as_mut_ptr(), text_max: 4096, ..Default::default() };
    send(hwnd, TVM_GETITEMW, 0, &it as *const TreeItem as isize);
    let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
    Some(ark_win::from_utf16(&buf[..n]))
}

// ---- ListBox, DropDownList and ComboBox -------------------------------

/// Every message, for a list box and for a combo box.
const COUNT: (u32, u32) = (0x18B, 0x146);
const CURRENT_ITEM: (u32, u32) = (0x188, 0x147);
const SET_CURRENT: (u32, u32) = (0x186, 0x14E);
const ITEM_TEXT: (u32, u32) = (0x189, 0x148);
const ITEM_TEXT_LEN: (u32, u32) = (0x18A, 0x149);
const FIND_PREFIX: (u32, u32) = (0x18F, 0x14C);
const FIND_EXACT: (u32, u32) = (0x1A2, 0x158);
const LB_SETSEL: u32 = 0x185;
const LB_GETSEL: u32 = 0x187;
const WM_SETTEXT: u32 = 0x000C;
const WM_GETTEXT: u32 = 0x000D;

/// Items are 1-based, as in the script.
pub struct Choice {
    hwnd: HWND,
    combo: bool,
    /// `ComboBox`: it takes any text.
    editable: bool,
}

impl Choice {
    /// `None`: `kind` is not one of them.
    pub fn new(hwnd: HWND, kind: &str) -> Option<Self> {
        let (combo, editable) = match kind {
            "listbox" | "list" => (false, false),
            "dropdownlist" | "ddl" => (true, false),
            "combobox" | "combo" => (true, true),
            _ => return None,
        };
        Some(Choice { hwnd, combo, editable })
    }

    fn send(&self, msg: (u32, u32), w: usize, l: isize) -> isize {
        send(self.hwnd, if self.combo { msg.1 } else { msg.0 }, w, l)
    }

    pub fn is_multi(&self) -> bool {
        // LBS_MULTIPLESEL | LBS_EXTENDEDSEL
        !self.combo && unsafe { ark_win::GetWindowLongPtrW(self.hwnd, GWL_STYLE) } & 0x808 != 0
    }

    fn len(&self) -> usize {
        self.send(COUNT, 0, 0).max(0) as usize
    }

    pub fn text(&self, item: usize) -> String {
        let at = item.wrapping_sub(1);
        let mut buf = vec![0u16; self.send(ITEM_TEXT_LEN, at, 0).max(0) as usize + 1];
        let n = self.send(ITEM_TEXT, at, buf.as_mut_ptr() as isize);
        ark_win::from_utf16(&buf[..n.clamp(0, buf.len() as isize - 1) as usize])
    }

    pub fn selected(&self) -> Vec<usize> {
        if self.is_multi() {
            return (1..=self.len()).filter(|i| send(self.hwnd, LB_GETSEL, i - 1, 0) > 0).collect();
        }
        let mut at = self.send(CURRENT_ITEM, 0, 0) + 1;
        if at <= 0 && self.editable {
            at = self.find(&self.typed(), true).unwrap_or(0) as isize;
        }
        if at > 0 { vec![at as usize] } else { Vec::new() }
    }

    /// The text of the box of a `ComboBox`.
    pub fn typed(&self) -> String {
        let mut buf = vec![0u16; 4096];
        let n = send(self.hwnd, WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize);
        ark_win::from_utf16(&buf[..n.clamp(0, 4095) as usize])
    }

    /// Any case; without `exact`, by its beginning.
    pub fn find(&self, text: &str, exact: bool) -> Option<usize> {
        let w = wide(text);
        let at = self.send(if exact { FIND_EXACT } else { FIND_PREFIX }, usize::MAX, w.as_ptr() as isize);
        (at >= 0).then(|| at as usize + 1)
    }

    /// Selects an item (0: none); a `Multi` list keeps the others. `false`:
    /// there is no such item.
    pub fn choose(&self, item: usize) -> bool {
        if self.is_multi() {
            // -1: every item.
            send(self.hwnd, LB_SETSEL, (item > 0) as usize, item as isize - 1);
            return true;
        }
        // Windows takes the selection away for one that is not there.
        self.send(SET_CURRENT, item.wrapping_sub(1), 0);
        item <= self.len()
    }

    /// `Text := …`. `false`: there is no such item.
    pub fn choose_text(&self, text: &str) -> bool {
        if let Some(item) = self.find(text, true) {
            return self.choose(item);
        }
        if self.editable || text.is_empty() {
            self.choose(0);
        }
        if self.editable {
            let w = wide(text);
            send(self.hwnd, WM_SETTEXT, 0, w.as_ptr() as isize);
        }
        self.editable || text.is_empty()
    }
}

// ---- image lists ------------------------------------------------------

#[link(name = "comctl32")]
extern "system" {
    fn ImageList_Create(w: i32, h: i32, flags: u32, initial: i32, grow: i32) -> isize;
    fn ImageList_Destroy(list: isize) -> i32;
    fn ImageList_ReplaceIcon(list: isize, at: i32, icon: ark_win::HANDLE) -> i32;
}

/// `IL_Create(InitialCount, GrowCount, LargeIcons)`.
pub fn image_list(initial: i32, grow: i32, large: bool) -> isize {
    // SM_CXICON / SM_CXSMICON, and their heights.
    let (w, h) = if large { (11, 12) } else { (49, 50) };
    unsafe {
        // ILC_MASK | ILC_COLOR32
        ImageList_Create(ark_win::GetSystemMetrics(w), ark_win::GetSystemMetrics(h), 0x21, initial, grow)
    }
}

/// `IL_Add(List, File, IconNumber)`: the new image, 1-based; 0 if it failed.
pub fn image_list_add(list: isize, file: &str, number: i32) -> i32 {
    let (mut w, mut h) = (0, 0);
    unsafe {
        if ImageList_GetIconSize(list, &mut w, &mut h) == 0 {
            return 0;
        }
        let Some((icon, _)) = crate::menu::load_icon(file, number, Some(w)) else { return 0 };
        let at = ImageList_ReplaceIcon(list, -1, icon);
        ark_win::DestroyIcon(icon);
        at + 1
    }
}

pub fn image_list_destroy(list: isize) -> bool {
    unsafe { ImageList_Destroy(list) != 0 }
}

/// `SetImageList(List, Type?)`: the list it had. Without a type, a `ListView`
/// tells large icons from small by their size.
pub fn set_image_list(hwnd: HWND, tree: bool, list: isize, kind: Option<usize>) -> isize {
    if tree {
        return send(hwnd, TVM_SETIMAGELIST, kind.unwrap_or(0), list);
    }
    let kind = kind.unwrap_or_else(|| {
        let (mut w, mut h) = (0, 0);
        unsafe { ImageList_GetIconSize(list, &mut w, &mut h) };
        (w <= unsafe { ark_win::GetSystemMetrics(49) }) as usize // SM_CXSMICON
    });
    send(hwnd, LVM_SETIMAGELIST, kind, list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_options_as_ahk() {
        let o = row_options("Select -Check Icon3 Col2 Vis").unwrap();
        assert_eq!((o.mask, o.state), (0xF002, 0x1002));
        assert_eq!((o.icon, o.first_col, o.visible), (Some(2), 1, true));
        assert_eq!(row_options("Check0").unwrap().state, 0x1000);
        assert_eq!(row_options("Select zz").err().as_deref(), Some("zz"));
        assert_eq!(row_options("Col2x").err().as_deref(), Some("Col2x"));
    }

    #[test]
    fn numbers_at_the_start_of_a_cell() {
        for (text, n) in [("12", 12.0), (" -3.5 kg", -3.5), ("1e3", 1000.0), ("", 0.0), ("abc", 0.0), ("0x1F", 31.0), ("5e", 5.0)] {
            assert_eq!(number(text), n, "{text}");
        }
    }

    #[test]
    fn text_comparisons() {
        use std::cmp::Ordering::*;
        assert_eq!(compare(Compare::NoCase, "a", "B"), Less);
        assert_eq!(compare(Compare::Case, "a", "B"), Greater);
        assert_eq!(compare(Compare::Logical, "z2", "z10"), Less);
    }
}
