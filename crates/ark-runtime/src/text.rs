//! String and path helpers for the AHK v2 built-ins of F3.
//!
//! Pure functions, no FFI and no crates: `SplitPath`, `Sort`, `Chr` and `Ord`.
//! Keeping them here (instead of inside the interpreter) makes them testable
//! one by one and keeps `lib.rs` from growing further.

/// Result of `SplitPath`, in the order of the AHK v2 output parameters.
use ark_win::Utf16;
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SplitPath {
    /// File name **with** extension (`Address List.txt`).
    pub name: String,
    /// Directory **without** trailing backslash (`C:\My Documents`).
    pub dir: String,
    /// Extension **without** the dot (`txt`).
    pub ext: String,
    /// File name without extension (`Address List`).
    pub name_no_ext: String,
    /// `C:` for local paths, `\\server\share` for UNC, `https://host` for URLs.
    pub drive: String,
}

/// `SplitPath(Path)`: splits the string only, it never touches the disk.
///
/// AHK v2 expects backslashes in file paths and forward slashes in URLs, and so
/// does this function: the separator is chosen by looking for `://` first.
pub fn split_path(path: &str) -> SplitPath {
    let mut out = SplitPath::default();
    if path.is_empty() {
        return out;
    }

    // URLs: `scheme://host/rest` — the "drive" is scheme + host.
    let (rest, sep) = if let Some(scheme) = path.find("://") {
        let after = &path[scheme + 3..];
        let host_end = after.find('/').unwrap_or(after.len());
        let host = &after[..host_end];
        out.drive = format!("{}{}", &path[..scheme + 3], host);
        (&after[host_end..], '/')
    } else if path.starts_with("\\\\") {
        // UNC: `\\server\share\dir\file` — drive is `\\server\share`.
        let parts: Vec<&str> = path[2..].splitn(3, '\\').collect();
        match parts.as_slice() {
            [server, share, tail] => {
                out.drive = format!("\\\\{server}\\{share}");
                let mut r = format!("\\{tail}");
                if tail.is_empty() {
                    r = String::new();
                }
                // `rest` is the part after the drive, still starting with `\`.
                return finish(&r, sep_backslash(), out);
            }
            [server, share] => {
                out.drive = format!("\\\\{server}\\{share}");
                return out;
            }
            [server] => {
                out.drive = format!("\\\\{server}");
                return out;
            }
            _ => (path, '\\'),
        }
    } else {
        // Local drive: `C:` — only when it really looks like one.
        let bytes: Vec<char> = path.chars().collect();
        if bytes.len() >= 2 && bytes[1] == ':' && bytes[0].is_ascii_alphabetic() {
            out.drive = bytes[..2].iter().collect();
            (&path[2..], '\\')
        } else {
            (path, '\\')
        }
    };

    finish(rest, sep, out)
}

const fn sep_backslash() -> char {
    '\\'
}

/// Splits `rest` (everything after the drive, possibly starting with the
/// separator) into directory and name, filling `ext` and `name_no_ext`.
fn finish(rest: &str, sep: char, mut out: SplitPath) -> SplitPath {
    let trimmed = rest.trim_end_matches(sep);
    // A trailing separator means "this is a directory": there is no file name,
    // even if the last component looks like one (`C:\Users\Ana\`).
    let dir_only = rest.ends_with(sep);
    let (dir_part, name) = if dir_only {
        (trimmed, "")
    } else {
        match trimmed.rfind(sep) {
            Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
            None => ("", trimmed),
        }
    };

    // `dir` keeps the drive but never the trailing separator; a path that is
    // only a drive (`C:\`) has an empty directory, as in AHK.
    let bare_dir = dir_part.trim_start_matches(sep);
    out.dir = if bare_dir.is_empty() {
        out.drive.clone()
    } else if out.drive.is_empty() {
        bare_dir.to_string()
    } else {
        format!("{}{}{}", out.drive, sep, bare_dir)
    };
    out.name = name.to_string();

    // Extension: the last dot, but not a dot that ends the name (`file.`).
    match name.rfind('.') {
        Some(i) if i + 1 < name.len() => {
            out.ext = name[i + 1..].to_string();
            out.name_no_ext = name[..i].to_string();
        }
        Some(i) if i + 1 == name.len() => {
            out.name_no_ext = name[..i].to_string();
        }
        _ => out.name_no_ext = name.to_string(),
    }
    out
}

/// `Chr(Number)`: the character with that code point, `""` when invalid.
pub fn chr(n: u32) -> String {
    char::from_u32(n).map_or_else(|| ark_win::from_utf16(&[n as u16]), String::from)
}

/// `Ord(String)`: code point of the first character, `0` when empty.
pub fn ord(text: &str) -> u32 {
    text.chars().next().map_or(0, |c| ark_win::half(c).map_or(c as u32, u32::from))
}

/// Options of `Sort`, parsed from the AHK v2 option string.
#[derive(Debug, Clone, PartialEq)]
pub struct SortOptions {
    delimiter: char,
    /// As `StrCompare` takes it: empty, `On`, `Locale` or `Logical`.
    case: &'static str,
    numeric: bool,
    reverse: bool,
    random: bool,
    unique: bool,
    /// Keep the blank item produced by a trailing delimiter (`Z`).
    keep_trailing: bool,
    /// Sort by the substring after the last backslash (`\`).
    bare_name: bool,
    /// 1-based character position the comparison starts at (`P<n>`).
    position: usize,
}

impl SortOptions {
    /// Parses `"N D,"`, `"R U"`, `"C"`, `"P2 D|"`… What is not known is ignored.
    pub fn parse(options: &str) -> SortOptions {
        let mut out = SortOptions {
            delimiter: '\n',
            case: "",
            numeric: false,
            reverse: false,
            random: false,
            unique: false,
            keep_trailing: false,
            bare_name: false,
            position: 1,
        };
        let mut chars = options.chars();
        while let Some(c) = chars.next() {
            let rest = chars.as_str().to_ascii_lowercase();
            let skip = match c.to_ascii_uppercase() {
                'C' => {
                    let modes = [("logical", "Logical"), ("locale", "Locale"), ("l", "Locale"), ("on", "On"), ("off", ""), ("1", "On"), ("0", "")];
                    let mode = modes.iter().find(|(name, _)| rest.starts_with(name));
                    out.case = mode.map_or("On", |m| m.1);
                    mode.map_or(0, |m| m.0.len())
                }
                'D' => {
                    out.delimiter = chars.next().unwrap_or('\n');
                    0
                }
                'R' if rest.starts_with("andom") => {
                    out.random = true;
                    5
                }
                'P' => {
                    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                    out.position = rest[..digits].parse().unwrap_or(1).max(1);
                    digits
                }
                letter => {
                    match letter {
                        'N' => out.numeric = true,
                        'R' => out.reverse = true,
                        'U' => out.unique = true,
                        'Z' => out.keep_trailing = true,
                        '\\' => out.bare_name = true,
                        _ => {}
                    }
                    0
                }
            };
            for _ in 0..skip {
                chars.next();
            }
        }
        out
    }

    /// Text the comparison looks at: `\` and `P<n>` change the starting point.
    fn key<'a>(&self, item: &'a str) -> &'a str {
        let base = if self.bare_name { item.rsplit('\\').next().unwrap_or(item) } else { item };
        let skip = base.char_indices().nth(self.position - 1).map_or(base.len(), |(i, _)| i);
        &base[skip..]
    }
}

/// `Sort(String, Options)`: sorts a delimiter-separated string.
pub fn sort_string(input: &str, options: &SortOptions) -> String {
    let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    let sorted: Result<String, ()> = sort_by(input, options, options.reverse && !options.numeric, |a, b, _| {
        if options.random {
            // shortcut: a coin per comparison, not a perfect shuffle.
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            return Ok(if seed >> 32 & 1 == 0 { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater });
        }
        let (a, b) = (options.key(a), options.key(b));
        let ord = if options.numeric {
            leading_number(a).total_cmp(&leading_number(b))
        } else {
            crate::basics::compare(a, b, options.case).total_cmp(&0.0)
        };
        Ok(if options.reverse { ord.reverse() } else { ord })
    });
    sorted.unwrap_or_default()
}

/// The same with the order that `compare` gives. Its third argument is how far
/// the second item was after the first one. `back`: equal ones end the other way
/// round.
pub fn sort_by<E>(input: &str, options: &SortOptions, back: bool, mut compare: impl FnMut(&str, &str, i64) -> Result<std::cmp::Ordering, E>) -> Result<String, E> {
    // With `\r\n` the `\r` is part of the end of line.
    let crlf = options.delimiter == '\n' && input.split_once('\n').is_some_and(|(first, _)| first.ends_with('\r'));
    let delimiter = if crlf { "\r\n".to_string() } else { options.delimiter.to_string() };
    let mut at = 0;
    let mut items: Vec<(&str, i64)> = Vec::new();
    for item in input.split(options.delimiter) {
        items.push((if crlf { item.strip_suffix('\r').unwrap_or(item) } else { item }, at));
        at += item.utf16().count() as i64 + 1;
    }
    // A trailing delimiter does not make an item unless `Z` is given.
    let trailing = !options.keep_trailing && items.len() > 1 && items.last().is_some_and(|i| i.0.is_empty());
    if trailing {
        items.pop();
    }
    // Equal ones keep their order.
    quick_sort(&mut items, &mut |a, b| {
        let order = a.1.cmp(&b.1);
        Ok(compare(a.0, b.0, b.1 - a.1)?.then(if back { order.reverse() } else { order }))
    })?;
    if options.unique {
        let mut kept: Vec<(&str, i64)> = Vec::new();
        for item in items {
            if match kept.last() {
                Some(last) => compare(last.0, item.0, 0)?.is_ne(),
                None => true,
            } {
                kept.push(item);
            }
        }
        items = kept;
    }
    let sorted = items.iter().map(|i| i.0).collect::<Vec<_>>().join(&delimiter);
    Ok(if trailing { sorted + &delimiter } else { sorted })
}

/// The `qsort` of the C library of Windows, comparison by comparison: a
/// function of the script sees the same calls as in AHK, and one that gives
/// answers that do not fit together leaves the same order.
fn quick_sort<T: Copy, E>(items: &mut [T], compare: &mut impl FnMut(&T, &T) -> Result<std::cmp::Ordering, E>) -> Result<(), E> {
    if items.len() < 2 {
        return Ok(());
    }
    let mut pending = vec![(0, items.len() - 1)];
    while let Some((lo, hi)) = pending.pop() {
        if hi - lo < 8 {
            for last in (lo + 1..=hi).rev() {
                let mut max = lo;
                for at in lo + 1..=last {
                    if compare(&items[at], &items[max])?.is_gt() {
                        max = at;
                    }
                }
                items.swap(max, last);
            }
            continue;
        }
        let mut mid = lo + (hi - lo + 1) / 2;
        for (a, b) in [(lo, mid), (lo, hi), (mid, hi)] {
            if compare(&items[a], &items[b])?.is_gt() {
                items.swap(a, b);
            }
        }
        let (mut low, mut high) = (lo, hi);
        loop {
            if mid > low {
                low += 1;
                while low < mid && compare(&items[low], &items[mid])?.is_le() {
                    low += 1;
                }
            }
            if mid <= low {
                low += 1;
                while low <= hi && compare(&items[low], &items[mid])?.is_le() {
                    low += 1;
                }
            }
            high -= 1;
            while high > mid && compare(&items[high], &items[mid])?.is_gt() {
                high -= 1;
            }
            if high < low {
                break;
            }
            items.swap(low, high);
            if mid == high {
                mid = low;
            }
        }
        high += 1;
        if mid < high {
            high -= 1;
            while high > mid && compare(&items[high], &items[mid])?.is_eq() {
                high -= 1;
            }
        }
        if mid >= high {
            high -= 1;
            while high > lo && compare(&items[high], &items[mid])?.is_eq() {
                high -= 1;
            }
        }
        // The shorter part goes first.
        let mut parts = [(lo, high), (low, hi)];
        if high - lo < hi.saturating_sub(low) {
            parts.reverse();
        }
        pending.extend(parts.into_iter().filter(|(a, b)| a < b));
    }
    Ok(())
}

/// Numeric value of the number at the start of `text` (decimal or `0x` hex);
/// anything that does not start with a number counts as zero, as in AHK.
fn leading_number(text: &str) -> f64 {
    let t = text.trim_start();
    let (sign, rest) = match t.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, t),
    };
    if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        let len = hex.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(hex.len());
        return sign * i64::from_str_radix(&hex[..len], 16).unwrap_or(0) as f64;
    }
    let mut end = 0;
    let mut seen_dot = false;
    let mut seen_exp = false;
    for (i, c) in t.char_indices() {
        let ok = match c {
            '0'..='9' => true,
            '-' | '+' => i == 0,
            '.' if !seen_dot && !seen_exp => {
                seen_dot = true;
                true
            }
            'e' | 'E' if !seen_exp && i > 0 => {
                seen_exp = true;
                true
            }
            _ => false,
        };
        if !ok {
            break;
        }
        end = i + c.len_utf8();
    }
    let head = &t[..end];
    head.parse::<f64>().unwrap_or(0.0)
}

// ---- Format() -------------------------------------------------------------

/// Argument of `Format`: its text and, if it is or holds a number, its value
/// as a `Float` and as an `Integer`.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatValue {
    pub text: String,
    pub number: Option<(f64, i64)>,
}

/// A `Float` as text: 17 digits, and `.0` when it is whole.
pub fn float_text(n: f64) -> String {
    if n.is_nan() {
        // What an operation without a result gives, and any other.
        return match (n.is_sign_negative(), n.to_bits() << 13) {
            (true, 0) => "-nan(ind)",
            (true, _) => "-nan",
            _ => "nan",
        }
        .into();
    }
    let s = shortest(n, 17, false);
    if s.bytes().all(|b| b.is_ascii_digit() || b == b'-') { s + ".0" } else { s }
}

/// The part of a placeholder after the `:`, as C's `printf` reads it.
#[derive(Debug, Clone, Copy, Default)]
struct FormatSpec {
    left: bool,
    zero: bool,
    plus: bool,
    space: bool,
    alt: bool,
    width: usize,
    precision: Option<usize>,
    /// `U`, `L` and `T` change the case of a text.
    ty: Option<char>,
}

/// `None` when AHK would not take it: the placeholder stays as it is written.
fn parse_spec(raw: &str) -> Option<FormatSpec> {
    let mut sp = FormatSpec::default();
    let rest = raw.trim_start_matches(|c| {
        match c {
            '-' => sp.left = true,
            '0' => sp.zero = true,
            '+' => sp.plus = true,
            ' ' => sp.space = true,
            '#' => sp.alt = true,
            _ => return false,
        }
        true
    });
    let digits = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let end = digits(rest);
    sp.width = rest[..end].parse().unwrap_or(0);
    let mut rest = &rest[end..];
    if let Some(after) = rest.strip_prefix('.') {
        let end = digits(after);
        sp.precision = Some(after[..end].parse().unwrap_or(0));
        rest = &after[end..];
    }
    let mut chars = rest.chars();
    sp.ty = chars.next();
    (chars.next().is_none() && sp.ty.is_none_or(|t| "diouxXeEfFgGaAcCpsSULT".contains(t))).then_some(sp)
}

fn pad(mut out: String, sp: &FormatSpec) -> String {
    let fill = sp.width.saturating_sub(out.chars().count());
    if sp.left {
        out + &" ".repeat(fill)
    } else if sp.zero {
        // The sign and the `0x` go before the zeros: -05, 0x0F.
        let sign = usize::from(out.starts_with(['+', '-', ' ']));
        let base = if out[sign..].starts_with("0x") || out[sign..].starts_with("0X") { 2 } else { 0 };
        let rest = out.split_off(sign + base);
        out + &"0".repeat(fill) + &rest
    } else {
        " ".repeat(fill) + &out
    }
}

/// `%e` of C: the exponent has a sign and two digits at least.
fn exponential(n: f64, precision: usize) -> String {
    let s = format!("{n:.precision$e}");
    match s.split_once('e') {
        Some((mantissa, exp)) => {
            let (sign, digits) = exp.strip_prefix('-').map_or(('+', exp), |d| ('-', d));
            format!("{mantissa}e{sign}{digits:0>2}")
        }
        None => s, // inf, NaN
    }
}

/// `%g` of C: significant digits, without the zeros that add nothing (unless
/// there is a `#`).
fn shortest(n: f64, precision: usize, keep_zeros: bool) -> String {
    let p = precision.max(1);
    let e = exponential(n, p - 1);
    let Some((mantissa, exp)) = e.split_once('e') else { return e };
    let x: i32 = exp.parse().unwrap_or(0);
    let trim = |s: &str| match s.contains('.') && !keep_zeros {
        true => s.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => s.to_string(),
    };
    if (-4..p as i32).contains(&x) {
        trim(&format!("{:.*}", (p as i32 - 1 - x) as usize, n))
    } else {
        format!("{}e{exp}", trim(mantissa))
    }
}

/// `%a` of C: `0x1.8000000000000p+1`.
/// shortcut: always its 13 digits; the precision is not looked at.
fn hexadecimal(n: f64) -> String {
    let bits = n.to_bits();
    let sign = if n.is_sign_negative() { "-" } else { "" };
    let (exp, mantissa) = (bits >> 52 & 0x7FF, bits & 0xF_FFFF_FFFF_FFFF);
    let (first, exp) = if n == 0.0 { (0, 0) } else { (1, exp as i64 - 1023) };
    format!("{sign}0x{first}.{mantissa:013x}p{exp:+}")
}

/// `None`: the type needs a number and `v` is not one.
fn apply_spec(v: &FormatValue, sp: &FormatSpec) -> Option<String> {
    let Some(ty) = sp.ty.filter(|t| !"sSULT".contains(*t)) else {
        let text = match sp.ty {
            Some('U') => v.text.to_uppercase(),
            Some('L') => v.text.to_lowercase(),
            Some('T') => title_case(&v.text),
            _ => v.text.clone(),
        };
        let text = sp.precision.map_or(text.clone(), |p| text.chars().take(p).collect());
        return Some(pad(text, sp));
    };
    let (n, int) = v.number?;
    let precision = sp.precision.unwrap_or(6);
    let zeros = |digits: String| format!("{digits:0>w$}", w = sp.precision.unwrap_or(0));
    let signed = |digits: String, negative: bool| {
        let sign = if negative { "-" } else if sp.plus { "+" } else if sp.space { " " } else { "" };
        format!("{sign}{digits}")
    };
    let of_float = |text: String| match text.strip_prefix('-') {
        Some(digits) => signed(digits.to_string(), true),
        None => signed(text, false),
    };
    let prefix = |p: &str| if sp.alt && int != 0 { p.to_string() } else { String::new() };
    let mut sp = *sp;
    if "diouxX".contains(ty) && sp.precision.is_some() {
        sp.zero = false; // C leaves the zeros to the precision
    }
    let out = match ty {
        'd' | 'i' => signed(zeros(int.unsigned_abs().to_string()), int < 0),
        'u' => zeros((int as u64).to_string()),
        'x' => prefix("0x") + &zeros(format!("{int:x}")),
        'X' => prefix("0X") + &zeros(format!("{int:X}")),
        'o' => prefix("0") + &zeros(format!("{int:o}")),
        'p' => format!("{int:00$X}", usize::BITS as usize / 4),
        'c' | 'C' => char::from_u32(int as u32).map(String::from).unwrap_or_default(),
        'e' => of_float(exponential(n, precision)),
        'E' => of_float(exponential(n, precision).to_ascii_uppercase()),
        'g' => of_float(shortest(n, precision, sp.alt)),
        'G' => of_float(shortest(n, precision, sp.alt).to_ascii_uppercase()),
        'a' => of_float(hexadecimal(n)),
        'A' => of_float(hexadecimal(n).to_ascii_uppercase()),
        _ => of_float(format!("{n:.precision$}")),
    };
    Some(pad(out, &sp))
}

/// `StrTitle`: a capital after each space, the rest in lowercase.
pub fn title_case(text: &str) -> String {
    let mut first = true;
    text.chars()
        .flat_map(|c| {
            let up = std::mem::replace(&mut first, c.is_whitespace());
            if up { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() }
        })
        .collect()
}

/// `Format`, where `args[0]` is `{1}`. A placeholder that is not right, or for
/// an argument there is not, stays as it is written. `Err(i)`: the argument
/// `args[i]` had to be a number.
pub fn format_ahk(fmt: &str, args: &[FormatValue]) -> Result<String, usize> {
    let mut out = String::new();
    let mut rest = fmt;
    let mut last = 0;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        // `{{}` and `{}}` are the two braces.
        if let Some(after) = rest.strip_prefix("{}") {
            out.push('{');
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("}}") {
            out.push('}');
            rest = after;
            continue;
        }
        let written = rest.split_once('}').and_then(|(body, after)| {
            let (index, spec) = body.split_once(':').unwrap_or((body, ""));
            let index = if index.is_empty() { last + 1 } else { index.parse::<usize>().ok()? };
            let value = args.get(index.checked_sub(1)?)?;
            Some((index, value, parse_spec(spec)?, after))
        });
        let Some((index, value, spec, after)) = written else {
            out.push('{');
            continue;
        };
        last = index;
        out.push_str(&apply_spec(value, &spec).ok_or(index - 1)?);
        rest = after;
    }
    Ok(out + rest)
}

// ---- Lectura de archivos de texto con BOM --------------------------------
//
// AHK v2 lee INI/ficheros UTF-16.
// `read_to_string` devolvia error, y en `IniRead` el `unwrap_or_default()`
// lo convertia en una cadena VACIA EN SILENCIO. Aqui se detecta el BOM y se
// decodifica; tambien se conserva la codificacion para que `IniWrite` no
// cambie el formato del fichero al reescribirlo. Todo es `std`, sin FFI:
// disponible identico en Windows 7 x86 y en x64.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

fn invalid_data(msg: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, msg.into())
}

/// Decodifica bytes con BOM UTF-8 / UTF-16 LE / UTF-16 BE, o UTF-8 plano.
pub fn decode_bytes(bytes: &[u8]) -> std::io::Result<(String, TextEncoding)> {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Ok((decode_utf16(&bytes[2..], true)?, TextEncoding::Utf16Le));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Ok((decode_utf16(&bytes[2..], false)?, TextEncoding::Utf16Be));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let s = String::from_utf8(bytes[3..].to_vec())
            .map_err(|e| invalid_data(format!("UTF-8 with BOM is not valid: {e}")))?;
        return Ok((s, TextEncoding::Utf8Bom));
    }
    let s = String::from_utf8(bytes.to_vec())
        .map_err(|e| invalid_data(format!("not valid UTF-8 (is it UTF-16 without BOM?): {e}")))?;
    Ok((s, TextEncoding::Utf8))
}

fn decode_utf16(bytes: &[u8], le: bool) -> std::io::Result<String> {
    if bytes.len() % 2 != 0 {
        return Err(invalid_data("UTF-16: odd number of bytes after the BOM"));
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| {
            if le {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16(&units)
        .map_err(|e| invalid_data(format!("UTF-16: invalid surrogate pair: {e}")))
}

/// Lee un fichero de texto y devuelve tambien la codificacion detectada.
pub fn read_text_file_ex(path: &str) -> std::io::Result<(String, TextEncoding)> {
    decode_bytes(&std::fs::read(path)?)
}

/// Lee un fichero de texto (UTF-8 o UTF-16 con BOM).
pub fn read_text_file(path: &str) -> std::io::Result<String> {
    Ok(read_text_file_ex(path)?.0)
}

/// Codifica texto en el mismo formato en que se leyo el fichero.
pub fn encode_text(s: &str, enc: TextEncoding) -> Vec<u8> {
    match enc {
        TextEncoding::Utf8 => ark_win::to_utf8(s).as_bytes().to_vec(),
        TextEncoding::Utf8Bom => {
            let mut out = vec![0xEF, 0xBB, 0xBF];
            out.extend_from_slice(ark_win::to_utf8(s).as_bytes());
            out
        }
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
            let le = enc == TextEncoding::Utf16Le;
            let mut out = if le {
                vec![0xFF, 0xFE]
            } else {
                vec![0xFE, 0xFF]
            };
            for u in s.utf16() {
                let pair = if le { u.to_le_bytes() } else { u.to_be_bytes() };
                out.extend_from_slice(&pair);
            }
            out
        }
    }
}

// ---- Codificación de los archivos del script (S72-01) ---------------------

/// Encoding of a file, as named by `FileRead`, `FileOpen`, `FileAppend` and
/// `A_FileEncoding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// `"CP0"`: the ANSI code page of the system.
    Acp,
    Utf8,
    Utf16Le,
    /// `"CP1252"`, `"CP850"`…
    CodePage(u16),
}

impl Encoding {
    /// The names of AHK v2: `UTF-8`, `UTF-16` (`-RAW` too) and `CPn`. The
    /// `bool` is whether a new file starts with a BOM.
    pub fn parse(name: &str) -> Option<(Encoding, bool)> {
        let up = name.to_ascii_uppercase();
        let named = match up.as_str() {
            "UTF-8" => (Encoding::Utf8, true),
            "UTF-8-RAW" => (Encoding::Utf8, false),
            "UTF-16" => (Encoding::Utf16Le, true),
            "UTF-16-RAW" => (Encoding::Utf16Le, false),
            "CP" => (Encoding::Acp, false),
            _ => return {
                let n = up.strip_prefix("CP")?;
                Encoding::from_number(n.strip_prefix("0X").map_or_else(|| n.parse(), |hex| u32::from_str_radix(hex, 16)).ok()?)
            },
        };
        Some(named)
    }

    /// `65001`, `1252`… as a number, which some functions take.
    pub fn from_number(n: u32) -> Option<(Encoding, bool)> {
        match n {
            0 => Some((Encoding::Acp, false)),
            65001 => Some((Encoding::Utf8, true)),
            1200 => Some((Encoding::Utf16Le, true)),
            _ if unsafe { ark_win::IsValidCodePage(n) } != 0 => Some((Encoding::CodePage(n as u16), false)),
            _ => None,
        }
    }

    /// The name given back by `File.Encoding`.
    pub fn label(self) -> String {
        match self {
            Encoding::Acp => format!("CP{}", unsafe { ark_win::GetACP() }),
            Encoding::Utf8 => "UTF-8".into(),
            Encoding::Utf16Le => "UTF-16".into(),
            Encoding::CodePage(n) => format!("CP{n}"),
        }
    }
}

/// The encoding told by the BOM that `bytes` start with, and its length.
pub fn bom_of(bytes: &[u8]) -> Option<(Encoding, usize)> {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        Some((Encoding::Utf16Le, 2))
    } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some((Encoding::Utf8, 3))
    } else {
        None
    }
}

/// The text of a file: its BOM, if any, wins over `enc`. What is not valid is
/// replaced, as in AHK v2.
pub fn decode_file(bytes: &[u8], enc: Encoding) -> String {
    match bom_of(bytes) {
        Some((enc, len)) => decode_as(&bytes[len..], enc),
        None => decode_as(bytes, enc),
    }
}

/// Decodes with `enc` and nothing else.
pub fn decode_as(bytes: &[u8], enc: Encoding) -> String {
    let page = match enc {
        Encoding::Utf8 => return String::from_utf8_lossy(bytes).into_owned(),
        Encoding::Utf16Le => {
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            return ark_win::from_utf16(&units);
        }
        Encoding::Acp => ark_win::CP_ACP,
        Encoding::CodePage(n) => n as u32,
    };
    ark_win::from_code_page(page, bytes).unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned())
}

/// The bytes of `s`, without a BOM.
pub fn encode_as(s: &str, enc: Encoding) -> Vec<u8> {
    let page = match enc {
        Encoding::Utf8 => return ark_win::to_utf8(s).as_bytes().to_vec(),
        Encoding::Utf16Le => return s.utf16().flat_map(u16::to_le_bytes).collect(),
        Encoding::Acp => ark_win::CP_ACP,
        Encoding::CodePage(n) => n as u32,
    };
    ark_win::to_code_page(page, s).unwrap_or_else(|| s.as_bytes().to_vec())
}

/// The bytes to add to a file that starts with `head`: in the encoding its BOM
/// tells, or in `enc`, with a BOM if it asks for one and the file is empty.
pub fn encode_for(s: &str, (enc, bom): (Encoding, bool), head: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = match enc {
        Encoding::Utf8 if bom && head.is_empty() => vec![0xEF, 0xBB, 0xBF],
        Encoding::Utf16Le if bom && head.is_empty() => vec![0xFF, 0xFE],
        _ => Vec::new(),
    };
    out.extend(encode_as(s, bom_of(head).map_or(enc, |b| b.0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_path_returns_every_piece_of_a_local_path() {
        let s = split_path("C:\\My Documents\\Address List.txt");
        assert_eq!(s.name, "Address List.txt");
        assert_eq!(s.dir, "C:\\My Documents");
        assert_eq!(s.ext, "txt");
        assert_eq!(s.name_no_ext, "Address List");
        assert_eq!(s.drive, "C:");
    }

    #[test]
    fn split_path_without_a_directory_leaves_dir_blank() {
        let s = split_path("notas.txt");
        assert_eq!(s.name, "notas.txt");
        assert_eq!(s.dir, "");
        assert_eq!(s.drive, "");
        assert_eq!(s.name_no_ext, "notas");
    }

    #[test]
    fn split_path_of_a_directory_has_no_name() {
        let s = split_path("C:\\Users\\Ana\\");
        assert_eq!(s.name, "");
        assert_eq!(s.dir, "C:\\Users\\Ana");
        assert_eq!(s.drive, "C:");
    }

    #[test]
    fn split_path_handles_drive_roots_and_unc_shares() {
        assert_eq!(split_path("C:\\").dir, "C:");
        let unc = split_path("\\\\Server\\Share\\dir\\file.log");
        assert_eq!(unc.drive, "\\\\Server\\Share");
        assert_eq!(unc.dir, "\\\\Server\\Share\\dir");
        assert_eq!(unc.ext, "log");
    }

    #[test]
    fn split_path_supports_urls() {
        let u = split_path("https://dominio.com/img/logo.png");
        assert_eq!(u.drive, "https://dominio.com");
        assert_eq!(u.dir, "https://dominio.com/img");
        assert_eq!(u.name, "logo.png");
        assert_eq!(u.ext, "png");
    }

    #[test]
    fn a_name_ending_in_a_dot_has_no_extension() {
        let s = split_path("C:\\tmp\\raro.");
        assert_eq!(s.name, "raro.");
        assert_eq!(s.ext, "");
        assert_eq!(s.name_no_ext, "raro");
    }

    #[test]
    fn chr_and_ord_are_inverse() {
        assert_eq!(chr(65), "A");
        assert_eq!(ord("A"), 65);
        assert_eq!(ord("ñandú"), 'ñ' as u32);
        assert_eq!(ord(""), 0);
        // `Chr(0)` is a one-character string holding a NUL, as in AHK v2.
        assert_eq!(chr(0), "\0");
        assert_eq!(chr(0).chars().count(), 1);
    }

    #[test]
    fn sort_defaults_to_lines_case_insensitive() {
        assert_eq!(sort_string("b\nA\nc", &SortOptions::parse("")), "A\nb\nc");
    }

    #[test]
    fn sort_honours_case_delimiter_and_reverse() {
        let o = SortOptions::parse("C D,");
        assert_eq!(sort_string("b,A,a,B", &o), "A,B,a,b");
        let r = SortOptions::parse("R D,");
        assert_eq!(sort_string("a,c,b", &r), "c,b,a");
    }

    #[test]
    fn sort_numeric_compares_values_not_text() {
        let o = SortOptions::parse("N D,");
        assert_eq!(sort_string("5,3,13,-4", &o), "-4,3,5,13");
    }

    #[test]
    fn sort_unique_removes_duplicates_after_sorting() {
        let o = SortOptions::parse("U D,");
        assert_eq!(sort_string("b,a,b", &o), "a,b");
        let c = SortOptions::parse("U C D,");
        assert_eq!(sort_string("b,a,B", &c), "B,a,b");
    }

    #[test]
    fn sort_trailing_delimiter_is_ignored_unless_z() {
        assert_eq!(sort_string("b\na\n", &SortOptions::parse("")), "a\nb\n");
        let z = SortOptions::parse("Z");
        assert_eq!(sort_string("b\na\n", &z), "\na\nb");
    }

    #[test]
    fn sort_by_bare_name_ignores_the_directory() {
        let o = SortOptions::parse("\\");
        assert_eq!(
            sort_string("C:\\BBB\\AAA.txt\nC:\\AAA\\BBB.txt", &o),
            "C:\\BBB\\AAA.txt\nC:\\AAA\\BBB.txt"
        );
    }

    // ---- Format() ---------------------------------------------------------

    fn num(n: f64) -> FormatValue {
        FormatValue { text: n.to_string(), number: Some((n, n as i64)) }
    }

    fn text(t: &str) -> FormatValue {
        FormatValue { text: t.into(), number: None }
    }

    /// Results of AutoHotkey 2.0.
    #[test]
    fn format_as_ahk() {
        let ok = |spec: &str, args: &[FormatValue], want: &str| assert_eq!(format_ahk(spec, args).as_deref(), Ok(want), "{spec}");
        let a = [num(42.0), text("ok")];
        ok("{1}", &a, "42");
        ok("{} {}", &a, "42 ok");
        ok("x={0} y={2}", &a, "x={0} y=ok");
        ok("[{2:5}][{2:-5}]", &a, "[   ok][ok   ]");
        ok("{{}lit{}} {9}", &a, "{lit} {9}");
        ok("{1:04} {1:x} {1:#X} {1:+05d}", &a, "0042 2a 0X2A +0042");
        ok("{:.2f}", &[num(3.14159)], "3.14");
        ok("{:.10g}", &[num(0.1 + 0.2)], "0.3");
        ok("{:g}", &[num(1234567.0)], "1.23457e+06");
        ok("{:G}", &[num(0.00001)], "1E-05");
        ok("{:.2e}", &[num(12345.0)], "1.23e+04");
        assert_eq!(format_ahk("{:d}", &[text("x")]), Err(0));
    }

    // ---- BOM / UTF-16 -----------------------------------------------------

    fn temp_path(name: &str) -> String {
        std::env::temp_dir()
            .join(format!("ark_text_{}_{}.txt", std::process::id(), name))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn decodes_utf16_le_be_and_utf8_bom_and_round_trips() {
        let text = "[Datos]\nNombre=Chloe\n";
        for enc in [
            TextEncoding::Utf8,
            TextEncoding::Utf8Bom,
            TextEncoding::Utf16Le,
            TextEncoding::Utf16Be,
        ] {
            let path = temp_path(match enc {
                TextEncoding::Utf8 => "u8",
                TextEncoding::Utf8Bom => "u8bom",
                TextEncoding::Utf16Le => "le",
                _ => "be",
            });
            let bytes = encode_text(text, enc);
            std::fs::write(&path, &bytes).unwrap();
            let (got, detected) = read_text_file_ex(&path).unwrap();
            assert_eq!(got, text);
            assert_eq!(detected, enc);
            assert_eq!(encode_text(&got, detected), bytes);
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn decodes_utf16_with_a_non_bmp_character() {
        let units: Vec<u16> = "[Datos]\nNombre=😀\n".utf16().collect();
        let mut bytes = vec![0xFF, 0xFE];
        for u in units {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_bytes(&bytes).unwrap().0, "[Datos]\nNombre=😀\n");
    }

    #[test]
    fn invalid_utf8_and_odd_utf16_are_errors_not_empty_strings() {
        assert!(decode_bytes(&[0x41, 0xFF, 0x42]).is_err());
        assert!(decode_bytes(&[0xFF, 0xFE, 0x41]).is_err());
    }

    #[test]
    fn missing_file_is_reported_as_not_found() {
        let path = temp_path("missing");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            read_text_file(&path).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }

    // ---- Codificación de los archivos (S72-01) ----------------------------

    /// `P|0001|A` + `0xE1` (la `á` de CP1252) + CRLF.
    const CP1252_BYTES: &[u8] = &[0x50, 0x7C, 0x30, 0x30, 0x30, 0x31, 0x7C, 0x41, 0xE1, 0x0D, 0x0A];

    #[test]
    fn encoding_names_are_those_of_ahk_v2() {
        assert_eq!(Encoding::parse("cp1252"), Some((Encoding::CodePage(1252), false)));
        assert_eq!(Encoding::parse("CP0"), Some((Encoding::Acp, false)));
        assert_eq!(Encoding::parse("CP"), Some((Encoding::Acp, false)));
        assert_eq!(Encoding::parse("utf-8"), Some((Encoding::Utf8, true)));
        assert_eq!(Encoding::parse("UTF-16-RAW"), Some((Encoding::Utf16Le, false)));
        assert_eq!(Encoding::from_number(65001), Some((Encoding::Utf8, true)));
        for name in ["", "1252", "ANSI", "UTF8", "UTF-16BE", "Latin1", "CP99999", "cp1", "basura"] {
            assert_eq!(Encoding::parse(name), None, "{name}");
        }
    }

    #[test]
    fn a_bom_wins_over_the_encoding_asked_for() {
        let cp = Encoding::CodePage(1252);
        assert_eq!(decode_file(CP1252_BYTES, cp), "P|0001|Aá\r\n");
        assert_eq!(decode_file("á".as_bytes(), cp), "Ã¡");
        assert_eq!(decode_file(CP1252_BYTES, Encoding::Utf8), "P|0001|A\u{FFFD}\r\n");
        assert_eq!(decode_file(&encode_text("á", TextEncoding::Utf8Bom), cp), "á");
        assert_eq!(decode_file(&encode_text("á", TextEncoding::Utf16Le), cp), "á");
    }

    #[test]
    fn a_new_file_gets_a_bom_and_an_old_one_keeps_its_encoding() {
        let utf8 = (Encoding::Utf8, true);
        assert_eq!(encode_for("á", utf8, &[]), [0xEF, 0xBB, 0xBF, 0xC3, 0xA1]);
        assert_eq!(encode_for("á", (Encoding::Utf8, false), &[]), [0xC3, 0xA1]);
        assert_eq!(encode_for("á", utf8, b"abc"), [0xC3, 0xA1]);
        assert_eq!(encode_for("á", (Encoding::CodePage(1252), false), &[0xEF, 0xBB, 0xBF]), [0xC3, 0xA1]);
        assert_eq!(encode_for("á", (Encoding::Utf16Le, true), &[]), [0xFF, 0xFE, 0xE1, 0]);
    }
}
