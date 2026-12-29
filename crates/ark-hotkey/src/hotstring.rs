//! Hotstrings: typed-text buffer and trigger matching (`::btw::by the way`).

use crate::condition::Condition;

/// How a hotstring works: the letters between the first two `:`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// `*`: it needs no ending character.
    pub immediate: bool,
    /// `C`.
    pub case_sensitive: bool,
    /// Off with `C1`: the replacement follows the capitals typed.
    pub conform: bool,
    /// `?`: also inside a word.
    pub inside_word: bool,
    /// Off with `B0`: the abbreviation stays.
    pub erase: bool,
    /// `O`: the ending character is not sent.
    pub omit_end: bool,
    pub raw: bool,
    pub text: bool,
    /// `Z`: what was typed is forgotten after it.
    pub reset: bool,
    /// `X`: the replacement is an expression to run.
    pub execute: bool,
    /// `S`: `Suspend` does not turn it off.
    pub exempt: bool,
    pub priority: i64,
    /// `SE`: with `SendEvent`, and `K` between the keys.
    pub event: bool,
    pub delay: i32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            immediate: false,
            case_sensitive: false,
            conform: true,
            inside_word: false,
            erase: true,
            omit_end: false,
            raw: false,
            text: false,
            reset: false,
            execute: false,
            exempt: false,
            priority: 0,
            event: false,
            delay: 0,
        }
    }
}

impl Options {
    /// These with the changes of `text`; the error is what is not an option.
    pub fn with(mut self, text: &str) -> Result<Self, String> {
        let mut chars = text.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let mut number = String::new();
            while let Some((_, d)) = chars.peek().filter(|(_, d)| d.is_ascii_digit() || *d == '-' && number.is_empty()) {
                number.push(*d);
                chars.next();
            }
            let on = number != "0";
            match c.to_ascii_uppercase() {
                '*' => self.immediate = on,
                '?' => self.inside_word = on,
                'B' => self.erase = on,
                'C' => (self.case_sensitive, self.conform) = (number.is_empty(), number == "0"),
                'O' => self.omit_end = on,
                'R' => (self.raw, self.text) = (on, false),
                'T' => (self.raw, self.text) = (false, on),
                'X' => self.execute = on,
                'Z' => self.reset = on,
                'P' => self.priority = number.parse().unwrap_or(0),
                'K' => self.delay = number.parse().unwrap_or(0),
                'S' => match chars.peek().map(|(_, c)| c.to_ascii_uppercase()) {
                    Some(mode @ ('I' | 'E' | 'P')) => {
                        self.event = mode != 'I';
                        chars.next();
                    }
                    _ => self.exempt = on,
                },
                ' ' | '\t' => {}
                _ => return Err(text[at..].to_string()),
            }
        }
        Ok(self)
    }
}

#[derive(Clone, Debug)]
pub struct HotstringDef {
    pub trigger: String,
    pub replacement: String,
    pub options: Options,
    /// `#HotIf` condition active when the hotstring was defined.
    pub condition: Condition,
    /// Script body to run instead of typing `replacement` (`:X:` or a block).
    pub action: Option<usize>,
    /// `Hotstring(..., "Off")` keeps the definition but stops it.
    pub enabled: bool,
    /// `#InputLevel` where it was defined.
    pub level: u8,
}

impl HotstringDef {
    pub fn new(options: Options, trigger: String, replacement: String) -> Self {
        HotstringDef { trigger, replacement, options, condition: Condition::Always, action: None, enabled: true, level: 0 }
    }

    pub fn with_condition(mut self, condition: Condition) -> Self {
        self.condition = condition;
        self
    }

    pub fn with_action(mut self, action: usize) -> Self {
        self.action = Some(action);
        self
    }

    /// AHK tells them apart by the abbreviation, `C`, `?` and the `#HotIf`.
    pub fn same(&self, other: &HotstringDef) -> bool {
        let (a, b) = (&self.options, &other.options);
        a.case_sensitive == b.case_sensitive
            && a.inside_word == b.inside_word
            && crate::condition::same_variant(&self.condition, &other.condition)
            && if a.case_sensitive { self.trigger == other.trigger } else { self.trigger.to_lowercase() == other.trigger.to_lowercase() }
    }

    /// A disabled stand-in that only hides a hotstring written with `::`.
    pub fn is_shadow(&self) -> bool {
        self.replacement.is_empty() && self.action.is_none()
    }

    /// The replacement with the capitals of what was typed.
    fn cased(&self, typed: &str) -> String {
        let cased: Vec<bool> = typed.chars().filter(|c| c.is_lowercase() || c.is_uppercase()).map(char::is_uppercase).collect();
        if self.options.case_sensitive || !self.options.conform || cased.first() != Some(&true) {
            return self.replacement.clone();
        }
        if cased.len() > 1 && cased.iter().all(|up| *up) {
            return self.replacement.to_uppercase();
        }
        let mut chars = self.replacement.chars();
        chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// How many characters to erase before typing the replacement.
    pub erase: usize,
    pub text: String,
    /// Ending character to re-send after the replacement (space, tab, enter).
    pub terminator: Option<char>,
    /// `A_EndChar`.
    pub end_char: Option<char>,
    /// Body to run after erasing (hotstrings with code).
    pub action: Option<usize>,
    /// The last key does not reach the application.
    pub suppress: bool,
    pub level: u8,
    /// Between keys, if it goes with `SendEvent`.
    pub delay: Option<i32>,
}

pub struct HotstringBuffer {
    defs: Vec<HotstringDef>,
    typed: String,
}

impl HotstringBuffer {
    pub fn new(defs: Vec<HotstringDef>) -> Self {
        HotstringBuffer { defs, typed: String::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn reset(&mut self) {
        self.typed.clear();
    }

    pub fn on_backspace(&mut self) {
        self.typed.pop();
    }

    /// Feed one typed character; returns a hit when a trigger completes.
    /// Those of `dynamic` (created by `Hotstring()`) replace the same one
    /// written with `::`. `usable` tells which may fire now.
    pub fn on_char(&mut self, c: char, dynamic: &[HotstringDef], end_chars: &str, usable: impl Fn(&HotstringDef) -> bool) -> Option<Hit> {
        // The Enter key gives `\r`; the list names it `\n`.
        let c = if c == '\r' { '\n' } else { c };
        self.typed.push(c);
        let ends = end_chars.contains(c);
        // Those written with `::` in their order, then the new ones.
        let replaced = |d: &HotstringDef| dynamic.iter().find(|x| x.same(d));
        let written = self.defs.iter().map(|d| replaced(d).unwrap_or(d));
        let added = dynamic.iter().filter(|d| !self.defs.iter().any(|x| x.same(d)));
        let mut hit = None;
        for def in written.chain(added) {
            let options = &def.options;
            if !def.enabled || def.trigger.is_empty() || !options.immediate && !ends {
                continue;
            }
            let typed = if options.immediate { &self.typed[..] } else { &self.typed[..self.typed.len() - c.len_utf8()] };
            let length = def.trigger.chars().count();
            let Some((start, _)) = typed.char_indices().rev().nth(length - 1) else { continue };
            let abbreviation = &typed[start..];
            let matches = if options.case_sensitive { abbreviation == def.trigger } else { abbreviation.to_lowercase() == def.trigger.to_lowercase() };
            let inside = typed[..start].chars().next_back().is_some_and(char::is_alphanumeric);
            if !matches || inside && !options.inside_word || !usable(def) || !def.condition.holds_for(def.action.unwrap_or(usize::MAX)) {
                continue;
            }
            let end_char = (!options.immediate).then_some(c);
            let replaces = def.action.is_none();
            hit = Some((
                Hit {
                    // The last character is held back, so it is not there to erase.
                    erase: if options.erase { length - usize::from(options.immediate) } else { 0 },
                    text: match (replaces, options.raw, options.text) {
                        (false, ..) => String::new(),
                        (_, true, _) => format!("{{Raw}}{}", def.cased(abbreviation)),
                        (_, _, true) => format!("{{Text}}{}", def.cased(abbreviation)),
                        _ => def.cased(abbreviation),
                    },
                    terminator: end_char.filter(|_| replaces && !options.omit_end),
                    end_char,
                    action: def.action,
                    delay: options.event.then_some(options.delay),
                    suppress: options.erase,
                    level: def.level,
                },
                replaces || options.erase,
                options.reset,
            ));
            break;
        }
        if let Some((hit, clears, reset)) = hit {
            // The ending character may start the next one.
            if reset || clears {
                self.typed = hit.end_char.filter(|_| !reset).map(String::from).unwrap_or_default();
            }
            return Some(hit);
        }
        let extra = self.typed.chars().count().saturating_sub(128);
        if extra > 0 {
            self.typed = self.typed.chars().skip(extra).collect();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(options: &str, trigger: &str, replacement: &str) -> HotstringDef {
        HotstringDef::new(Options::default().with(options).unwrap(), trigger.into(), replacement.into())
    }

    fn buffer() -> HotstringBuffer {
        HotstringBuffer::new(vec![
            def("", "btw", "by the way"),
            def("*", "sig", "firma"),
            def("?", "al", "airline"),
            def("C", "Dr", "Doctor"),
            def("B0", "<em>", "</em>"),
            def("O", "oo", "sin fin"),
        ])
    }

    fn feed(b: &mut HotstringBuffer, text: &str, dynamic: &[HotstringDef]) -> Option<Hit> {
        let mut last = None;
        for c in text.chars() {
            last = b.on_char(c, dynamic, crate::END_CHARS, |_| true);
        }
        last
    }

    #[test]
    fn hotstrings_match_as_in_ahk() {
        // Checked with AutoHotkey: what is typed, and what is erased and sent.
        for (typed, want) in [
            ("btw ", Some((3, "by the way", Some(' ')))),
            ("BTW ", Some((3, "BY THE WAY", Some(' ')))),
            ("Btw.", Some((3, "By the way", Some('.')))),
            ("bTW ", Some((3, "by the way", Some(' ')))),
            ("xbtw ", None),
            ("_btw ", Some((3, "by the way", Some(' ')))),
            ("sig", Some((2, "firma", None))),
            ("abal ", Some((2, "airline", Some(' ')))),
            ("dr ", None),
            ("Dr ", Some((2, "Doctor", Some(' ')))),
            ("<em> ", Some((0, "</em>", Some(' ')))),
            ("oo ", Some((2, "sin fin", None))),
        ] {
            let hit = feed(&mut buffer(), typed, &[]);
            assert_eq!(hit.as_ref().map(|h| (h.erase, h.text.as_str(), h.terminator)), want, "{typed}");
        }
    }

    #[test]
    fn backspace_removes_last_char() {
        let mut b = buffer();
        feed(&mut b, "btx", &[]);
        b.on_backspace();
        assert!(feed(&mut b, "w ", &[]).is_some());
    }

    #[test]
    fn runtime_hotstrings_replace_and_hide_the_static_ones() {
        let mut b = buffer();
        // `Hotstring("::btw", Funcion)`: the same one, that now runs code.
        let dynamic = [def("", "BTW", "").with_action(7)];
        let hit = feed(&mut b, "btw ", &dynamic).unwrap();
        assert_eq!((hit.action, hit.text.as_str(), hit.erase, hit.terminator, hit.end_char), (Some(7), "", 3, None, Some(' ')));
        // Off: a disabled stand-in hides the `::` one.
        let mut off = def("", "btw", "");
        off.enabled = false;
        assert!(off.is_shadow());
        assert!(feed(&mut b, "btw ", std::slice::from_ref(&off)).is_none());
        assert_eq!(feed(&mut b, "zz", &[def("*", "zz", "Z!")]).unwrap().text, "Z!");
        assert_eq!(Options::default().with("*Q:a"), Err("Q:a".into()));
    }
}
