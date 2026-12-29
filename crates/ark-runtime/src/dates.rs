//! The date of a native `DateTime` or `MonthCal`, asked to the control itself.

use ark_win::{SendMessageW, SystemTime, HWND};

use crate::datetime::Parts;

const DTM_GETSYSTEMTIME: u32 = 0x1001;
const DTM_SETSYSTEMTIME: u32 = 0x1002;
const DTM_SETRANGE: u32 = 0x1004;
const MCM_GETCURSEL: u32 = 0x1001;
const MCM_SETCURSEL: u32 = 0x1002;
const MCM_GETSELRANGE: u32 = 0x1005;
const MCM_SETSELRANGE: u32 = 0x1006;
const MCM_SETRANGE: u32 = 0x1012;

#[derive(Clone, Copy)]
pub struct DateCtrl {
    pub hwnd: HWND,
    pub month: bool,
    /// `MonthCal` with `Multi`.
    pub multi: bool,
}

fn time_of(text: &str) -> Option<SystemTime> {
    let p = Parts::from_stamp(text.trim())?;
    Some(SystemTime {
        year: p.year as u16,
        month: p.month as u16,
        day: p.day as u16,
        hour: p.hour as u16,
        minute: p.minute as u16,
        second: p.second as u16,
        ..Default::default()
    })
}

/// An option of a date control that AHK takes.
pub fn is_date(text: &str) -> bool {
    time_of(text).is_some()
}

pub fn is_range(text: &str) -> bool {
    range(text).is_some_and(|r| r.1 != 0)
}

/// `a-b`, either of the two missing: the times and which there are (1, 2).
/// As in AHK, a first one that is not a date counts as missing.
fn range(text: &str) -> Option<([SystemTime; 2], usize)> {
    let (a, b) = text.split_once('-').unwrap_or((text, ""));
    let mut times = [SystemTime::default(); 2];
    let mut given = 0;
    for (i, part) in [a, b].into_iter().enumerate().filter(|(_, p)| !p.is_empty()) {
        match time_of(part) {
            Some(time) => (times[i], given) = (time, given | 1 << i),
            None if i == 0 => {}
            None => return None,
        }
    }
    Some((times, given))
}

impl DateCtrl {
    fn send(&self, msg: u32, w: usize, times: *const SystemTime) -> isize {
        unsafe { SendMessageW(self.hwnd, msg, w, times as isize) }
    }

    pub fn get(&self) -> String {
        let mut t = [SystemTime::default(); 2];
        let day = |t: &SystemTime| format!("{:04}{:02}{:02}", t.year, t.month, t.day);
        if self.multi {
            self.send(MCM_GETSELRANGE, 0, t.as_mut_ptr());
            format!("{}-{}", day(&t[0]), day(&t[1]))
        } else if self.month {
            self.send(MCM_GETCURSEL, 0, t.as_mut_ptr());
            day(&t[0])
        } else if self.send(DTM_GETSYSTEMTIME, 0, t.as_mut_ptr()) == 0 {
            format!("{}{:02}{:02}{:02}", day(&t[0]), t[0].hour, t[0].minute, t[0].second)
        } else {
            String::new()
        }
    }

    /// False: it is not a date.
    pub fn set(&self, text: &str) -> bool {
        if self.multi {
            let Some((mut t, given)) = range(text).filter(|r| r.1 != 0) else { return false };
            if given != 3 {
                t = [t[given - 1]; 2];
            }
            self.send(MCM_SETSELRANGE, 0, t.as_ptr());
        } else if text.is_empty() && !self.month {
            self.send(DTM_SETSYSTEMTIME, 1, std::ptr::null()); // GDT_NONE
        } else {
            let Some(t) = time_of(text) else { return false };
            self.send(if self.month { MCM_SETCURSEL } else { DTM_SETSYSTEMTIME }, 0, &t);
        }
        true
    }

    /// `Range20200101-20201231`, `Range-2019`.
    pub fn limit(&self, text: &str) {
        if let Some((t, given)) = range(text) {
            self.send(if self.month { MCM_SETRANGE } else { DTM_SETRANGE }, given, t.as_ptr());
        }
    }
}
