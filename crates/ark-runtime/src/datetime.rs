//! Fechas de AHK v2 sin crates: `FormatTime`, `DateAdd` y `DateDiff`.
//!
//! Todo el cálculo es aritmética de calendario propia (algoritmo días↔fecha de
//! Hinnant), así que no hace falta `FileTime` ni `SYSTEMTIME` para sumar: se
//! convierte el instante a segundos desde la época, se opera y se vuelve.
//!
//! El formato de trabajo es el de AHK: `YYYYMMDDHHMMSS` (14 dígitos). Se
//! aceptan también las formas cortas que acepta AHK —`YYYYMMDD`, `YYYYMMDDHH`,
//! `YYYYMMDDHHMM`— porque `DateAdd("20260101", …)` es habitual.

/// Un instante descompuesto. Se usa `i32`/`u32` (no `u16` como `SYSTEMTIME`)
/// para que las sumas y restas no desborden al cruzar de año.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Parts {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Parts {
    pub fn from_system(st: ark_win::SystemTime) -> Parts {
        Parts {
            year: st.year as i32,
            month: st.month as u32,
            day: st.day as u32,
            hour: st.hour as u32,
            minute: st.minute as u32,
            second: st.second as u32,
        }
    }

    pub fn now() -> Parts {
        Parts::from_system(ark_win::SystemTime::local())
    }

    /// `YYYYMMDDHHMMSS`, or the same cut short (`YYYY`, `YYYYMMDD`…).
    pub fn from_stamp(text: &str) -> Option<Parts> {
        let t = text.trim();
        if t.len() < 4 || t.len() > 14 || t.len() % 2 != 0 || !t.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let full = format!("{t}{}", &"0101000000"[t.len() - 4..]);
        let num = |from: usize, to: usize| full[from..to].parse::<u32>().unwrap_or(0);
        let p = Parts { year: num(0, 4) as i32, month: num(4, 6), day: num(6, 8), hour: num(8, 10), minute: num(10, 12), second: num(12, 14) };
        let date = p.year >= 1601 && (1..=12).contains(&p.month) && (1..=days_in_month(p.year, p.month)).contains(&p.day);
        (date && p.hour < 24 && p.minute < 60 && p.second < 60).then_some(p)
    }

    /// `YYYYMMDDHHMMSS`, el formato de `A_Now`.
    pub fn stamp(&self) -> String {
        format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// 0 = domingo … 6 = sábado.
    pub fn weekday(&self) -> u32 {
        ((days_from_civil(self.year, self.month, self.day) + 4).rem_euclid(7)) as u32
    }

    /// Segundos desde 1970-01-01 00:00:00 (hora local tratada como si fuera UTC:
    /// para sumar y restar da igual la zona horaria).
    fn to_seconds(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86_400
            + self.hour as i64 * 3600
            + self.minute as i64 * 60
            + self.second as i64
    }

    fn from_seconds(total: i64) -> Parts {
        let days = total.div_euclid(86_400);
        let rest = total.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Parts {
            year,
            month,
            day,
            hour: (rest / 3600) as u32,
            minute: ((rest % 3600) / 60) as u32,
            second: (rest % 60) as u32,
        }
    }
}

/// Seconds of a unit of `DateAdd`/`DateDiff`. Only the first letter counts, as
/// in AHK: `Months` is minutes.
pub fn unit_seconds(name: &str) -> Option<i64> {
    Some(match name.chars().next()?.to_ascii_lowercase() {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return None,
    })
}

/// `IsTime` de AHK v2: sólo dígitos, `YYYY` completo o recortado en pares
/// (`YYYYMM`, `YYYYMMDD`, … hasta `YYYYMMDDHH24MISS`), año desde 1601 y
/// fecha/hora existentes (`20260431` no lo es).
pub fn is_time(text: &str) -> bool {
    Parts::from_stamp(text).is_some()
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 30,
    }
}

/// Días desde 1970-01-01 (algoritmo de Howard Hinnant, `days_from_civil`).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((month as i64 + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// La inversa de `days_from_civil`.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (y + if month <= 2 { 1 } else { 0 }) as i32;
    (year, month, day)
}

/// `DateAdd`: what is left of a second does not count.
pub fn add(p: Parts, amount: f64, unit: i64) -> Parts {
    Parts::from_seconds(p.to_seconds() + (amount * unit as f64) as i64)
}

/// `DateDiff`: `a - b`, without what is left of a unit.
pub fn diff(a: Parts, b: Parts, unit: i64) -> i64 {
    (a.to_seconds() - b.to_seconds()) / unit
}

/// `FormatTime`, with the names and formats of Windows. `options` are what may
/// follow the date: `L1033`, `LSys`, `D0x80000000`, `T4`, `R`.
pub fn format(p: Parts, fmt: &str, options: &str) -> String {
    let (mut locale, mut date_flags, mut time_flags, mut reverse) = (ark_win::LOCALE_USER_DEFAULT, None, None, false);
    for word in options.split_whitespace() {
        let mut chars = word.chars();
        let letter = chars.next().unwrap_or_default().to_ascii_uppercase();
        let value = chars.as_str();
        let number = match value.strip_prefix("0x").or(value.strip_prefix("0X")) {
            Some(hex) => u32::from_str_radix(hex, 16).unwrap_or(0),
            None => value.parse().unwrap_or(0),
        };
        match letter {
            'L' if value.eq_ignore_ascii_case("sys") => locale = 0x0800,
            'L' => locale = number,
            'D' => date_flags = Some(number),
            'T' => time_flags = Some(number),
            'R' => reverse = true,
            _ => {}
        }
    }
    let when = ark_win::SystemTime {
        year: p.year as u16,
        month: p.month as u16,
        day_of_week: p.weekday() as u16,
        day: p.day as u16,
        hour: p.hour as u16,
        minute: p.minute as u16,
        second: p.second as u16,
        milliseconds: 0,
    };
    let date = |flags: u32, picture: Option<&str>| ark_win::date_text(locale, flags, &when, picture);
    let time = |flags: u32, picture: Option<&str>| ark_win::time_text(locale, flags, &when, picture);
    let yday = |p: Parts| (1..p.month).map(|m| days_in_month(p.year, m)).sum::<u32>() + p.day;
    const NO_SECONDS: u32 = 2;
    match fmt.to_ascii_lowercase().as_str() {
        "" => {
            let (time, date) = (time(time_flags.unwrap_or(NO_SECONDS), None), date(date_flags.unwrap_or(2), None));
            return if reverse { format!("{date} {time}") } else { format!("{time} {date}") };
        }
        "time" => return time(time_flags.unwrap_or(NO_SECONDS), None),
        "shortdate" => return date(date_flags.unwrap_or(0) | 1, None),
        "longdate" => return date(date_flags.unwrap_or(0) | 2, None),
        "yearmonth" => return date(date_flags.unwrap_or(0) | 8, None),
        "wday" => return (p.weekday() + 1).to_string(),
        "yday" => return yday(p).to_string(),
        "yday0" => return format!("{:03}", yday(p)),
        "yweek" => {
            // The ISO week is the one of its Thursday.
            let thursday = add(p, 3.0 - f64::from((p.weekday() + 6) % 7), 86_400);
            return format!("{:04}{:02}", thursday.year, (yday(thursday) - 1) / 7 + 1);
        }
        _ => {}
    }
    // Windows formats a date or a time: the text is cut where one ends and the
    // other starts. Only once, as AHK does.
    let (mut quoted, mut first, mut split) = (false, None, fmt.len());
    for (i, c) in fmt.char_indices() {
        let is_date = match c {
            '\'' => {
                quoted = !quoted;
                continue;
            }
            _ if quoted => continue,
            'd' | 'M' | 'y' | 'g' => true,
            'h' | 'H' | 'm' | 's' | 't' => false,
            _ => continue,
        };
        if *first.get_or_insert(is_date) != is_date {
            split = i;
            break;
        }
    }
    let part = |is_date: bool, text: &str| match (text.is_empty(), is_date) {
        (true, _) => String::new(),
        (_, true) => date(date_flags.unwrap_or(0) & !3, Some(text)),
        _ => time(time_flags.unwrap_or(0), Some(text)),
    };
    let is_date = first.unwrap_or(true);
    part(is_date, &fmt[..split]) + &part(!is_date, &fmt[split..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(stamp: &str) -> Parts {
        Parts::from_stamp(stamp).expect("valid date")
    }

    #[test]
    fn stamps_may_be_cut_short() {
        assert_eq!(p("20261110183045").stamp(), "20261110183045");
        assert_eq!(p("2026111018").stamp(), "20261110180000");
        assert_eq!(p("2026").stamp(), "20260101000000");
        for bad in ["", "202", "20264", "20260431", "20230229", "20261301", "1600", "2026-04-30", "2026043024", "202604302360", "abcd"] {
            assert!(!is_time(bad), "{bad}");
        }
    }

    #[test]
    fn dates_are_added_and_subtracted() {
        let base = p("20261231235959");
        assert_eq!(add(base, 1.0, 1).stamp(), "20270101000000");
        assert_eq!(add(base, -1.5, unit_seconds("Hours").unwrap()).stamp(), "20261231222959");
        assert_eq!(diff(base, p("20261230"), unit_seconds("days").unwrap()), 1);
        assert_eq!(diff(p("20261230"), base, 86_400), -1);
        assert_eq!(unit_seconds("weeks"), None);
    }

    #[test]
    fn dates_are_written() {
        let when = p("20240305140709");
        assert_eq!(format(when, "yyyy-MM-dd'T'HH:mm:ss", ""), "2024-03-05T14:07:09");
        assert_eq!(format(when, "HH:mm dd/MM", ""), "14:07 05/03");
        assert_eq!(format(when, "dddd, MMMM d", "L1033"), "Tuesday, March 5");
        assert_eq!(format(when, "h:mm tt", "L1033"), "2:07 PM");
        assert_eq!((format(when, "YWeek", ""), format(when, "YDay0", "")), ("202410".into(), "065".into()));
    }
}
