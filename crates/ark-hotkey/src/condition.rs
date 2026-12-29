//! `#HotIf` conditions: a tiny expression language evaluated in the hook
//! thread, so a hotkey or hotstring only fires in the right context.
//!
//! Supported (case-insensitive):
//!
//! ```ahk
//! #HotIf WinActive("ahk_exe notepad.exe")
//! #HotIf !WinExist("Calculator") && GetKeyState("CapsLock", "T")
//! #HotIf WinActive("A") or GetKeyState("Shift")
//! ```
//!
//! Anything else (`#HotIf Recortando and Zoom > 1`) is a `Condition::Script`:
//! the hook thread asks the interpreter and waits a moment for the answer.
//!
//! Title matching is AHK's default: substring, case-insensitive.

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Sender};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::keys::key_from_name;

/// `#HotIf` expressions waiting for the interpreter: index and where to reply.
static REQUESTS: Mutex<VecDeque<(usize, Sender<bool>)>> = Mutex::new(VecDeque::new());

/// Windows drops a hook that takes longer than `LowLevelHooksTimeout` (300 ms
/// by default).
static REPLY_TIMEOUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);

/// The action of the hotkey whose condition is being looked at.
pub static ACTION: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);

/// `#HotIfTimeout`.
pub fn set_reply_timeout(ms: u64) {
    REPLY_TIMEOUT.store(ms, std::sync::atomic::Ordering::Relaxed);
}

/// Next expression to evaluate, for the thread that runs the script.
pub fn next_request() -> Option<(usize, Sender<bool>)> {
    REQUESTS.lock().unwrap_or_else(|p| p.into_inner()).pop_front()
}

/// Evaluates an expression on this thread, if the script lets go of the
/// interpreter for a moment (`None`: it does not).
pub static EVALUATE: OnceLock<fn(usize) -> Option<bool>> = OnceLock::new();

/// Ask the script. False when it does not answer in time, as in AHK.
fn ask_script(index: usize) -> bool {
    let limit = Duration::from_millis(REPLY_TIMEOUT.load(Ordering::Relaxed));
    let started = std::time::Instant::now();
    let mut answer = None;
    let requests = || REQUESTS.lock().unwrap_or_else(|p| p.into_inner());
    while answer.is_none() && started.elapsed() < limit {
        let (tx, rx) = channel();
        requests().push_back((index, tx));
        answer = rx.recv_timeout(Duration::from_millis(1)).ok();
        // Whoever takes it from the queue is the only one that evaluates it.
        if answer.is_none() {
            let left = requests().pop_back().is_some();
            answer = if left { EVALUATE.get().and_then(|f| f(index)) } else { rx.recv().ok() };
        }
    }
    answer.unwrap_or(false)
}

/// Window selector: a title, an exe name (`ahk_exe …`), a window class
/// (`ahk_class …`) or a process id (`ahk_pid …`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WinTarget {
    pub title: String,
    pub exe: Option<String>,
    pub class_name: Option<String>,
    /// `ahk_id 0x…` / decimal window handle.
    pub id: Option<isize>,
    /// `ahk_pid N`: the window's process.
    pub pid: Option<u32>,
    /// `ahk_group Name` (see [`group_add`]).
    pub group: Option<String>,
    /// `WinText`, `ExcludeTitle` and `ExcludeText`.
    pub text: String,
    pub exclude_title: String,
    pub exclude_text: String,
}

/// `SetTitleMatchMode`: 1 starts with, 2 contains, 3 equal, 4 RegEx.
static TITLE_MODE: AtomicU8 = AtomicU8::new(2);
/// `SetTitleMatchMode("Slow")`: reads the text of the controls with a message.
static SLOW_TEXT: AtomicBool = AtomicBool::new(false);
/// The expressions belong to the runtime, which gives how to search with them.
pub static REGEX: OnceLock<fn(&str, &str) -> bool> = OnceLock::new();

pub fn set_title_mode(mode: u8) {
    TITLE_MODE.store(mode, Ordering::Relaxed);
}

pub fn title_mode() -> u8 {
    TITLE_MODE.load(Ordering::Relaxed)
}

pub fn set_slow_text(slow: bool) {
    SLOW_TEXT.store(slow, Ordering::Relaxed);
}

pub fn slow_text() -> bool {
    SLOW_TEXT.load(Ordering::Relaxed)
}

fn regex(text: &str, pattern: &str) -> bool {
    REGEX.get().is_some_and(|search| search(text, pattern))
}

/// A title, or the text of a control used to name it. Case counts, as in AHK.
pub fn title_matches(title: &str, wanted: &str) -> bool {
    match title_mode() {
        1 => title.starts_with(wanted),
        3 => title == wanted,
        4 => regex(title, wanted),
        _ => title.contains(wanted),
    }
}

/// The text of each control of a window, one by one.
pub fn window_texts(hwnd: isize) -> Vec<String> {
    ark_win::child_windows(hwnd as ark_win::HWND)
        .into_iter()
        .filter(|c| ark_win::detect_hidden_text() || ark_win::is_window_visible(*c))
        .map(|c| if slow_text() { ark_win::control_text(c) } else { ark_win::window_text(c) })
        .collect()
}

/// `GroupAdd`: name, and the criteria any of which a window must meet.
type Groups = Vec<(String, Vec<WinTarget>)>;
static GROUPS: Mutex<Groups> = Mutex::new(Vec::new());

pub fn group_add(name: &str, rule: WinTarget) {
    let mut groups = GROUPS.lock().unwrap_or_else(|p| p.into_inner());
    match groups.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        Some((_, rules)) if rules.contains(&rule) => {}
        Some((_, rules)) => rules.push(rule),
        None => groups.push((name.to_string(), vec![rule])),
    }
}

pub fn in_group(info: &ark_win::WindowInfo, name: &str) -> bool {
    // Copied: a rule may name another group.
    let rules = {
        let groups = GROUPS.lock().unwrap_or_else(|p| p.into_inner());
        groups.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, r)| r.clone())
    };
    rules.unwrap_or_default().iter().any(|target| {
        let itself = target.group.as_deref().is_some_and(|g| g.eq_ignore_ascii_case(name));
        !itself && window_matches(info, target)
    })
}

impl WinTarget {
    pub fn title(title: impl Into<String>) -> Self {
        WinTarget {
            title: title.into(),
            ..WinTarget::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    /// Unconditional (`#HotIf` with no expression).
    Always,
    /// Title / exe / class of the active window.
    WinActive(WinTarget),
    /// Any visible window with that title / exe / class.
    WinExist(WinTarget),
    /// `GetKeyState(key[, "P"|"T"])`.
    GetKeyState { vk: i32, toggle: bool },
    Not(Box<Condition>),
    And(Box<Condition>, Box<Condition>),
    Or(Box<Condition>, Box<Condition>),
    /// Any other expression: the interpreter evaluates it. `index` is its
    /// place in the interpreter's list.
    Script { index: usize, text: String },
}

/// `true` if both conditions name the same `HotIf` variant. A `Script`
/// condition is compared by its text, as AHK v2 does with `HotIf "expr"`,
/// because the same expression may be registered twice with other indexes.
pub fn same_variant(a: &Condition, b: &Condition) -> bool {
    match (a, b) {
        (Condition::Script { text: x, .. }, Condition::Script { text: y, .. }) => {
            x.trim().eq_ignore_ascii_case(y.trim())
        }
        _ => a == b,
    }
}

impl Default for Condition {
    fn default() -> Self {
        Condition::Always
    }
}

impl Condition {
    /// Whether the hotkey `action` counts now.
    pub fn holds_for(&self, action: usize) -> bool {
        ACTION.store(action, Ordering::Relaxed);
        self.eval()
    }

    pub fn eval(&self) -> bool {
        match self {
            Condition::Always => true,
            Condition::WinActive(t) => {
                let info = ark_win::foreground_window_info();
                window_matches(&info, t)
            }
            Condition::WinExist(t) => ark_win::any_window()
                .into_iter()
                .any(|w| window_matches(&w, t)),
            Condition::GetKeyState { vk, toggle } => {
                if *toggle {
                    ark_win::key_toggled(*vk)
                } else {
                    ark_win::key_down(*vk) || crate::hook::is_down(*vk as u16)
                }
            }
            Condition::Not(inner) => !inner.eval(),
            Condition::And(a, b) => a.eval() && b.eval(),
            Condition::Or(a, b) => a.eval() || b.eval(),
            Condition::Script { index, .. } => ask_script(*index),
        }
    }
}

/// Every criterion of `t` holds for `info`, with the current title mode.
pub fn window_matches(info: &ark_win::WindowInfo, t: &WinTarget) -> bool {
    if let Some(id) = t.id {
        if info.hwnd != id {
            return false;
        }
    }
    if let Some(pid) = t.pid {
        if ark_win::pid_of(info.hwnd as ark_win::HWND) != pid {
            return false;
        }
    }
    if t.group.as_deref().is_some_and(|g| !in_group(info, g)) {
        return false;
    }
    let by_regex = title_mode() == 4;
    if let Some(exe) = &t.exe {
        // With a `\\` it is the whole path.
        let name = if exe.contains('\\') { info.exe.as_str() } else { info.exe.rsplit('\\').next().unwrap_or("") };
        if !if by_regex { regex(name, exe) } else { name.to_lowercase() == exe.to_lowercase() } {
            return false;
        }
    }
    if let Some(class) = &t.class_name {
        if !if by_regex { regex(&info.class_name, class) } else { info.class_name == *class } {
            return false;
        }
    }
    if !t.title.is_empty() && !title_matches(&info.title, &t.title)
        || !t.exclude_title.is_empty() && title_matches(&info.title, &t.exclude_title)
    {
        return false;
    }
    if t.text.is_empty() && t.exclude_text.is_empty() {
        return true;
    }
    let texts = window_texts(info.hwnd);
    let any = |wanted: &str| texts.iter().any(|x| if by_regex { regex(x, wanted) } else { x.contains(wanted) });
    (t.text.is_empty() || any(&t.text)) && (t.exclude_text.is_empty() || !any(&t.exclude_text))
}

impl std::fmt::Display for Condition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Condition::Always => write!(f, "true"),
            Condition::WinActive(t) => write!(f, "WinActive({:?})", t),
            Condition::WinExist(t) => write!(f, "WinExist({:?})", t),
            Condition::GetKeyState { vk, toggle } => {
                write!(f, "GetKeyState(vk={vk:#x}, {})", if *toggle { "T" } else { "P" })
            }
            Condition::Not(c) => write!(f, "!({c})"),
            Condition::And(a, b) => write!(f, "({a}) && ({b})"),
            Condition::Or(a, b) => write!(f, "({a}) || ({b})"),
            Condition::Script { text, .. } => write!(f, "{text}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    LParen,
    RParen,
    Comma,
    Not,
    And,
    Or,
}

fn tokenize(text: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            c if c.is_whitespace() => i += 1,
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            ',' => {
                out.push(Tok::Comma);
                i += 1;
            }
            '!' => {
                out.push(Tok::Not);
                i += 1;
            }
            '&' if chars.get(i + 1) == Some(&'&') => {
                out.push(Tok::And);
                i += 2;
            }
            '|' if chars.get(i + 1) == Some(&'|') => {
                out.push(Tok::Or);
                i += 2;
            }
            '"' | '\'' => {
                let quote = c;
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < chars.len() {
                    let c = chars[i];
                    if c == '`' {
                        if let Some(next) = chars.get(i + 1) {
                            s.push(*next);
                            i += 2;
                            continue;
                        }
                    }
                    if c == quote {
                        if chars.get(i + 1) == Some(&quote) {
                            // AHK escapes a quote by doubling it.
                            s.push(quote);
                            i += 2;
                            continue;
                        }
                        closed = true;
                        i += 1;
                        break;
                    }
                    s.push(c);
                    i += 1;
                }
                if !closed {
                    return Err("unterminated string in `#HotIf`".into());
                }
                out.push(Tok::Str(s));
            }
            c if c.is_alphanumeric() || c == '_' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '.')
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let lower = word.to_ascii_lowercase();
                out.push(match lower.as_str() {
                    "and" => Tok::And,
                    "or" => Tok::Or,
                    "not" => Tok::Not,
                    _ => Tok::Ident(word),
                });
            }
            other => return Err(format!("unexpected `{other}` in `#HotIf`")),
        }
    }
    Ok(out)
}

pub fn parse_condition(text: &str) -> Result<Condition, String> {
    let toks = tokenize(text)?;
    if toks.is_empty() {
        return Ok(Condition::Always);
    }
    let mut p = CondParser { toks, pos: 0 };
    let cond = p.parse_or()?;
    if p.pos != p.toks.len() {
        return Err(format!("trailing tokens in `#HotIf {text}`"));
    }
    Ok(cond)
}

struct CondParser {
    toks: Vec<Tok>,
    pos: usize,
}

impl CondParser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_or(&mut self) -> Result<Condition, String> {
        let mut left = self.parse_and()?;
        while self.peek() == Some(&Tok::Or) {
            self.bump();
            let right = self.parse_and()?;
            left = Condition::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Condition, String> {
        let mut left = self.parse_unary()?;
        while self.peek() == Some(&Tok::And) {
            self.bump();
            let right = self.parse_unary()?;
            left = Condition::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Condition, String> {
        if self.peek() == Some(&Tok::Not) {
            self.bump();
            return Ok(Condition::Not(Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Condition, String> {
        match self.bump() {
            Some(Tok::LParen) => {
                let inner = self.parse_or()?;
                match self.bump() {
                    Some(Tok::RParen) => Ok(inner),
                    _ => Err("missing `)` in `#HotIf`".into()),
                }
            }
            Some(Tok::Ident(name)) => {
                let lower = name.to_ascii_lowercase();
                if lower == "true" {
                    return Ok(Condition::Always);
                }
                if lower == "false" {
                    return Ok(Condition::Not(Box::new(Condition::Always)));
                }
                if self.peek() != Some(&Tok::LParen) {
                    return Err(format!(
                        "`{name}` in `#HotIf` needs parentheses (only WinActive, WinExist and GetKeyState are supported)"
                    ));
                }
                self.bump(); // (
                let mut args = Vec::new();
                if self.peek() != Some(&Tok::RParen) {
                    loop {
                        match self.bump() {
                            Some(Tok::Str(s)) => args.push(s),
                            Some(other) => {
                                return Err(format!(
                                    "`#HotIf {name}()` takes string arguments, got {other:?}"
                                ))
                            }
                            None => return Err("missing `)` in `#HotIf`".into()),
                        }
                        match self.bump() {
                            Some(Tok::Comma) => continue,
                            Some(Tok::RParen) => break,
                            _ => return Err("missing `)` in `#HotIf`".into()),
                        }
                    }
                } else {
                    self.bump(); // )
                }
                self.call(&lower, args)
            }
            other => Err(format!("unexpected {other:?} in `#HotIf`")),
        }
    }

    fn call(&self, name: &str, args: Vec<String>) -> Result<Condition, String> {
        match name {
            "winactive" | "winactive(" => {
                let raw = args.first().ok_or("WinActive() needs a title")?;
                Ok(Condition::WinActive(parse_win_target(&raw)?))
            }
            "winexist" => {
                let raw = args.first().ok_or("WinExist() needs a title")?;
                Ok(Condition::WinExist(parse_win_target(&raw)?))
            }
            "getkeystate" => {
                let key = args.first().ok_or("GetKeyState() needs a key name")?;
                let vk = key_from_name(key)
                    .map(|k| k.vk as i32)
                    .ok_or_else(|| format!("unknown key `{key}` in GetKeyState()"))?;
                let toggle = args
                    .get(1)
                    .map(|m| m.eq_ignore_ascii_case("T"))
                    .unwrap_or(false);
                Ok(Condition::GetKeyState { vk, toggle })
            }
            other => Err(format!(
                "`{other}()` is not supported in `#HotIf` (use WinActive, WinExist or GetKeyState)"
            )),
        }
    }
}

/// `WinActive("notepad")` / `WinActive("ahk_exe notepad.exe")` /
/// `WinActive("Doc ahk_class Notepad ahk_exe notepad.exe")`: as in AHK v2,
/// the title is the text before the first `ahk_` word and every criterion
/// must match. Public: the CLI builds conditions from `#HotIf` / `#IfWin*`
/// directives and the runtime resolves `WinTitle` with it.
fn number(text: &str) -> Option<i64> {
    let text = text.trim().to_ascii_lowercase();
    text.strip_prefix("0x").map_or_else(|| text.parse().ok(), |hex| i64::from_str_radix(hex, 16).ok())
}

pub fn parse_win_target(raw: &str) -> Result<WinTarget, String> {
    const KEYS: [&str; 5] = ["ahk_id", "ahk_exe", "ahk_class", "ahk_pid", "ahk_group"];
    let raw = raw.trim_start();
    // ASCII lowercase keeps byte offsets, so positions index `raw` too.
    let lower = raw.to_ascii_lowercase();
    let mut marks: Vec<(usize, &str)> = Vec::new();
    for key in KEYS {
        for (pos, _) in lower.match_indices(key) {
            let before_ok = pos == 0 || lower.as_bytes()[pos - 1].is_ascii_whitespace();
            let after_ok = lower[pos + key.len()..].starts_with(|c: char| c.is_whitespace()) || pos + key.len() == lower.len();
            if before_ok && after_ok {
                marks.push((pos, key));
            }
        }
    }
    marks.sort();
    // One space separates a criterion from the next; any other belongs to it.
    let before = |end: usize| if end < raw.len() { raw[..end].strip_suffix([' ', '\t']).unwrap_or(&raw[..end]) } else { raw };
    let mut t = WinTarget::title(before(marks.first().map_or(raw.len(), |m| m.0)));
    for (i, &(pos, key)) in marks.iter().enumerate() {
        let end = marks.get(i + 1).map_or(raw.len(), |m| m.0);
        let value = before(end).get(pos + key.len()..).unwrap_or("").trim_start().to_string();
        match key {
            "ahk_id" => {
                // What is not a number is no window.
                t.id = Some(number(&value).unwrap_or(0) as isize);
            }
            "ahk_pid" => {
                t.pid = Some(number(&value).unwrap_or(0) as u32);
            }
            "ahk_exe" => t.exe = Some(value),
            "ahk_group" => t.group = Some(value),
            _ => t.class_name = Some(value),
        }
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_conditions_are_answered_by_another_thread() {
        let cond = Condition::Script { index: 7, text: "x > 1".into() };
        let server = std::thread::spawn(|| loop {
            if let Some((index, reply)) = next_request() {
                return reply.send(index == 7).is_ok();
            }
            std::thread::sleep(Duration::from_millis(1));
        });
        assert!(cond.eval());
        assert!(server.join().unwrap());
        // Nobody answers: false, and the request is gone.
        assert!(!cond.eval());
        assert!(next_request().is_none());
        assert_eq!(cond.to_string(), "x > 1");
    }

    #[test]
    fn groups_take_any_of_their_rules() {
        group_add("Test_G", parse_win_target("note ahk_exe a.exe").unwrap());
        group_add("test_g", WinTarget { exclude_title: "not this".into(), ..parse_win_target("other").unwrap() });
        group_add("Test_G", parse_win_target("ahk_group Test_G").unwrap());
        let window = |title: &str, exe: &str| ark_win::WindowInfo { title: title.into(), exe: exe.into(), ..Default::default() };
        let group = parse_win_target("ahk_group TEST_G").unwrap();
        assert_eq!(group.group.as_deref(), Some("TEST_G"));
        for (title, exe, inside) in [
            ("my note", "a.exe", true),
            ("my note", "b.exe", false),
            ("other", "b.exe", true),
            ("other, not this", "b.exe", false),
        ] {
            assert_eq!(window_matches(&window(title, exe), &group), inside, "{title}");
        }
        assert!(!in_group(&window("other", ""), "nobody"));
    }

    #[test]
    fn parses_simple_calls() {
        assert_eq!(
            parse_condition("WinActive(\"notepad\")").unwrap(),
            Condition::WinActive(WinTarget {
                title: "notepad".into(),
                ..WinTarget::default()
            })
        );
        assert_eq!(parse_condition("").unwrap(), Condition::Always);
    }

    #[test]
    fn parses_ahk_id_selector() {
        let t = parse_win_target("ahk_id 0x1A2B").unwrap();
        assert_eq!(t.id, Some(0x1A2B));
        let t = parse_win_target("ahk_id 1234").unwrap();
        assert_eq!(t.id, Some(1234));
        // Text is not a handle: no window has it.
        assert_eq!(parse_win_target("ahk_id nope").unwrap().id, Some(0));
    }

    #[test]
    fn ahk_pid_filters_by_process() {
        let t = parse_win_target("ahk_class #32770 ahk_pid 1234").unwrap();
        assert_eq!((t.class_name.as_deref(), t.pid), (Some("#32770"), Some(1234)));
        assert_eq!(parse_win_target("ahk_pid nope").unwrap().pid, Some(0));
        // Cualquier ventana: coincide con el pid de su proceso y no con otro.
        if let Some(w) = ark_win::all_windows().into_iter().next() {
            let pid = ark_win::pid_of(w.hwnd as ark_win::HWND);
            assert!(window_matches(&w, &parse_win_target(&format!("ahk_pid {pid}")).unwrap()));
            assert!(!window_matches(&w, &parse_win_target(&format!("ahk_pid {}", pid + 1)).unwrap()));
        }
    }

    #[test]
    fn parses_combined_criteria() {
        let t = parse_win_target("Prueba HotIf ahk_exe ark.exe").unwrap();
        assert_eq!((t.title.as_str(), t.exe.as_deref()), ("Prueba HotIf", Some("ark.exe")));
        let t = parse_win_target("AHK_CLASS Notepad ahk_id 0x10").unwrap();
        assert_eq!((t.class_name.as_deref(), t.id), (Some("Notepad"), Some(16)));
        assert!(t.title.is_empty());
        // `ahk_` inside a word is part of the title.
        assert_eq!(parse_win_target("my_ahk_exe x").unwrap(), WinTarget::title("my_ahk_exe x"));
        let info = |title: &str, exe: &str| ark_win::WindowInfo {
            hwnd: 1,
            title: title.into(),
            class_name: "AutoRustKeyGui".into(),
            exe: exe.into(),
        };
        let t = parse_win_target("Prueba HotIf ahk_exe ark.exe").unwrap();
        assert!(window_matches(&info("Prueba HotIf", "ark.exe"), &t));
        assert!(!window_matches(&info("Prueba HotIf", "notepad.exe"), &t));
        assert!(!window_matches(&info("Otra", "ark.exe"), &t));
    }

    #[test]
    fn parses_boolean_combinations() {
        let cond = parse_condition("!WinExist('Calculator') && GetKeyState(\"CapsLock\", \"T\")")
            .unwrap();
        match cond {
            Condition::And(a, b) => {
                assert!(matches!(*a, Condition::Not(_)));
                assert!(matches!(
                    *b,
                    Condition::GetKeyState {
                        toggle: true,
                        ..
                    }
                ));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_or_and_parens() {
        let cond = parse_condition("(WinActive(\"a\") or WinActive(\"b\")) and true").unwrap();
        assert!(matches!(cond, Condition::And(..)));
    }

    #[test]
    fn rejects_unknown_functions() {
        assert!(parse_condition("WinActiveTitle(\"x\")").is_err());
        assert!(parse_condition("A_IsSuspended").is_err());
        assert!(parse_condition("WinActive(1)").is_err());
    }

    #[test]
    fn always_is_true() {
        assert!(Condition::Always.eval());
        assert!(!Condition::Not(Box::new(Condition::Always)).eval());
    }
}
