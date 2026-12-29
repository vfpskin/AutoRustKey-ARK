//! Regular expressions of AHK v2 (PCRE 8) without crates: a backtracking
//! matcher over a small program.
//!
//! It has groups (named, repeated names, `(?|`, atomic, conditional), greedy,
//! lazy and possessive quantifiers, look-ahead and look-behind, references to
//! groups, recursion, `\K`, `\G`, `\R`, `\p{…}`, the classes in brackets and
//! AHK's options. The errors are the ones of PCRE, with their number.
//!
//! shortcut: no verbs other than `(*FAIL)`, `(*ACCEPT)`, `(*MARK:x)` (they are an error),
//! no callouts, no `\X`; `\p{…}` knows the categories and the usual scripts.

/// Which characters end a line.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Newline {
    /// `\r\n`, `\n` and `\r`: AHK's default.
    #[default]
    AnyCrlf,
    Lf,
    Cr,
    CrLf,
    Any,
}

/// Options shared by the whole pattern, or by a part of it (`(?i)`).
#[derive(Debug, Default, Clone, Copy)]
struct Options {
    /// `(*NO_START_OPT)`: every position is tried.
    no_start: bool,
    ignore_case: bool,
    /// `^`/`$` also match at line breaks.
    multiline: bool,
    /// `.` also matches the end of a line.
    dotall: bool,
    /// Ignore blanks and `#` comments outside classes.
    extended: bool,
    /// `U`: quantifiers are lazy, and `?` makes them greedy.
    ungreedy: bool,
    /// `J`: two groups may have the same name.
    same_names: bool,
    /// `D`: `$` is only the very end.
    dollar_end: bool,
    /// `A`: only at the position where the search starts.
    anchored: bool,
    /// `(*UCP)`: `\w`, `\d`, `\s` and `\b` know every alphabet.
    unicode: bool,
    newline: Newline,
}

/// One captured group: byte offsets into the haystack, or `None` if the group
/// did not take part in the match.
pub type Span = Option<(usize, usize)>;

/// A successful match.
#[derive(Debug, Clone)]
pub struct MatchResult {
    /// Group 0 is the whole match.
    pub groups: Vec<Span>,
    /// `(name, group index)` for the named groups of the pattern.
    pub names: Vec<(String, usize)>,
    /// The last `(*MARK:name)` on the way to the match.
    pub mark: String,
}

impl MatchResult {
    pub fn text<'a>(&self, haystack: &'a str, index: usize) -> Option<&'a str> {
        self.groups.get(index).copied().flatten().map(|(s, e)| &haystack[s..e])
    }

    /// The group with that name; with `J`, the one that took part.
    pub fn named(&self, name: &str) -> Option<usize> {
        let mut with = self.names.iter().filter(|(n, _)| n == name).map(|(_, i)| *i);
        let first = with.next()?;
        Some(std::iter::once(first).chain(with).find(|i| self.groups[*i].is_some()).unwrap_or(first))
    }
}

/// A property of a character that is not a list of ranges.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Prop {
    Letter,
    Upper,
    Lower,
    Number,
    Punctuation,
    Symbol,
    Currency,
    Math,
    Separator,
    Control,
    Mark,
    /// `\w` with `(*UCP)`, and `\p{Xwd}`.
    Word,
    Space,
    Any,
}

impl Prop {
    fn matches(self, c: char) -> bool {
        let n = c as u32;
        let mark = matches!(n, 0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5BD | 0x610..=0x61A | 0x64B..=0x65F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F);
        let currency = matches!(c, '$' | '¢'..='¥') || (0x20A0..=0x20CF).contains(&n);
        let math = matches!(c, '+' | '<'..='>' | '|' | '~' | '¬' | '±' | '×' | '÷') || (0x2200..=0x22FF).contains(&n) || (0x2190..=0x2194).contains(&n);
        let symbol = currency || math || matches!(c, '^' | '`' | '¦' | '¨' | '©' | '®' | '¯' | '°' | '´' | '¸') || (0x2100..=0x214F).contains(&n) && !c.is_alphabetic() || (0x2195..=0x2BFF).contains(&n) && !(0x2768..=0x2775).contains(&n) || (0x1F000..=0x1FAFF).contains(&n);
        match self {
            Prop::Letter => c.is_alphabetic() && !mark,
            Prop::Upper => c.is_uppercase(),
            Prop::Lower => c.is_lowercase(),
            Prop::Number => c.is_numeric(),
            Prop::Currency => currency,
            Prop::Math => math,
            Prop::Symbol => symbol,
            Prop::Punctuation => {
                !symbol && c.is_ascii_punctuation()
                    || matches!(c, '¡' | '§' | '«' | '¶' | '·' | '»' | '¿')
                    || matches!(n, 0x2010..=0x2027 | 0x2030..=0x205E | 0x2768..=0x2775 | 0x3001..=0x3003 | 0x3008..=0x3011)
            }
            Prop::Separator => c == ' ' || c.is_whitespace() && n > 0x9F,
            Prop::Control => c.is_control(),
            Prop::Mark => mark,
            Prop::Word => c.is_alphanumeric() || c == '_',
            Prop::Space => c.is_whitespace(),
            Prop::Any => true,
        }
    }
}

type Ranges = Vec<(char, char)>;

#[derive(Debug, Clone, Default)]
struct Class {
    negated: bool,
    ranges: Ranges,
    /// Sets that may be the other way round: `[\W\d]`, `[[:^alpha:]]`.
    sets: Vec<(bool, Ranges)>,
    props: Vec<(bool, Prop)>,
    ignore_case: bool,
}

fn within(ranges: &Ranges, c: char) -> bool {
    ranges.iter().any(|(lo, hi)| (*lo..=*hi).contains(&c))
}

impl Class {
    fn of(negated: bool, set: SetOf) -> Class {
        let mut class = Class { negated, ..Class::default() };
        class.add(false, set);
        class
    }

    fn add(&mut self, negated: bool, set: SetOf) {
        match set {
            SetOf::Ranges(r) if !negated => self.ranges.extend(r),
            SetOf::Ranges(r) => self.sets.push((true, r)),
            SetOf::Prop(p) => self.props.push((negated, p)),
        }
    }

    fn has(&self, c: char) -> bool {
        within(&self.ranges, c)
            || self.sets.iter().any(|(not, r)| within(r, c) != *not)
            || self.props.iter().any(|(not, p)| p.matches(c) != *not)
    }

    fn matches(&self, c: char) -> bool {
        let found = self.has(c) || self.ignore_case && c.to_lowercase().chain(c.to_uppercase()).any(|alt| alt != c && self.has(alt));
        found != self.negated
    }
}

enum SetOf {
    Ranges(Ranges),
    Prop(Prop),
}

/// The groups a reference may mean: by number, or all that have a name.
#[derive(Debug, Clone)]
enum Ref {
    Index(usize),
    Name(String),
}

/// `(*SKIP)` and the like: what to do when the match comes back to it.
#[derive(Clone, Debug, PartialEq)]
enum Verb {
    /// No match in the whole text.
    Commit,
    /// None that starts where this one does.
    Prune,
    /// The next one starts here, or at a mark.
    Skip(Option<String>),
    /// On to the next branch around it, whose height is in this slot.
    Then(usize),
}

/// `(?C5:Name)`; with the option `C`, one of number 255 before every item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Callout {
    pub number: u8,
    pub name: String,
    /// Where it ends in the pattern, and how long the item after it is.
    pub at: usize,
    pub next: usize,
}

/// A match that got to a callout.
pub struct Stopped<'a> {
    pub callout: &'a Callout,
    pub so_far: MatchResult,
    /// Characters where the match starts and where it is.
    pub start: usize,
    pub pos: usize,
}

/// 0 goes on, more than 0 does not match here, -1 ends the search.
pub type Hook<'a> = &'a mut dyn FnMut(&Stopped) -> Result<i64, String>;

pub const FAILED: &str = "PCRE execution error.";

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Char(char, bool),
    Any(bool),
    Class(Class),
    Start(bool),
    /// `$`: multiline, or only the very end.
    End { multiline: bool, last: bool },
    StartText,
    SearchStart,
    EndText,
    WordBoundary { want: bool, unicode: bool },
    /// `\K`.
    Keep,
    Fail,
    Accept,
    Mark(String),
    Verb(Verb),
    Callout(usize),
    Group(usize, Box<Node>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: usize, max: Option<usize>, greedy: bool },
    /// `(?>…)` and possessive quantifiers.
    Atomic(Box<Node>),
    Look { negative: bool, behind: bool, node: Box<Node>, at: usize },
    Backref { to: Ref, ignore_case: bool, at: usize },
    /// `(?R)`, `(?1)`, `(?&name)`.
    Call { to: Ref, at: usize },
    If { condition: Box<Condition>, yes: Box<Node>, no: Box<Node>, at: usize },
}

#[derive(Debug, Clone)]
enum Condition {
    Group(Ref),
    /// Inside a recursion.
    Recursing,
    Define,
    Look(Node),
}

#[derive(Debug, Clone)]
enum Inst {
    Verb(Verb),
    Callout(usize),
    /// Before a branch that has a `(*THEN)`; `true` if another one follows.
    Branch { slot: usize, more: bool },
    Char(char, bool),
    Any(bool),
    Class(Class),
    Start(bool),
    End { multiline: bool, last: bool },
    StartText,
    SearchStart,
    EndText,
    WordBoundary { want: bool, unicode: bool },
    Fail,
    Accept,
    /// The slot keeps which one of `marks`.
    Mark(usize, usize),
    Save(usize),
    Split(usize, usize),
    Jmp(usize),
    /// Go back so many characters: what a look-behind starts with.
    Back(usize),
    /// `(?=`, `(?!` and `(?>`: the body, up to its `Match`, runs on its own.
    Look { negative: bool, start: usize, resume: usize, otherwise: Option<usize> },
    Atomic { resume: usize },
    Backref { groups: Vec<usize>, ignore_case: bool },
    Call(usize),
    IfGroup { groups: Vec<usize>, otherwise: usize },
    IfRecursing(usize),
    /// End of a loop body that can match nothing: another round only if this one
    /// advanced since it saved its start in the slot; if not, `(a*)*` never ends.
    LoopIfMoved { slot: usize, back: usize },
    Match,
}

/// What to undo when a path fails. On the heap: a long text must not use up
/// the thread's stack.
enum Undo {
    Branch { pc: usize, pos: usize },
    Slot { slot: usize, old: Option<usize> },
    Verb(Verb, usize),
    /// Back to the branches that were pending at this height.
    Then(usize),
    /// Where a mark is.
    Marked(usize, usize),
}

/// Steps of one search before giving up with an error, as PCRE's match limit
/// (about a second). A pattern like `(a+)+$` would otherwise take years.
const MAX_STEPS: u64 = 200_000_000;
/// Bodies inside bodies (`(?R)`), which do use the thread's stack.
const MAX_DEPTH: usize = 1000;
/// The error of AHK when PCRE gives up.
pub const GAVE_UP: &str = "PCRE execution error.";

/// A text ready to be searched several times.
pub struct Haystack {
    chars: Vec<char>,
    /// Byte offset of every char, plus the end: turns the char indexes the
    /// engine uses back into byte slices.
    offsets: Vec<usize>,
}

impl Haystack {
    pub fn new(text: &str) -> Haystack {
        let mut offsets: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        offsets.push(text.len());
        Haystack { chars: text.chars().collect(), offsets }
    }
}

/// A compiled pattern.
#[derive(Debug)]
pub struct Regex {
    prog: Vec<Inst>,
    options: Options,
    group_count: usize,
    /// Two per group, plus the ones `LoopIfMoved` needs.
    slots: usize,
    names: Vec<(String, usize)>,
    marks: Vec<String>,
    mark_slot: usize,
    /// First instruction and end of every group, for `(?1)`.
    spans: Vec<(usize, usize)>,
    /// The pattern names `\r` or `\n`: a search may start between the two.
    names_newline: bool,
    callouts: Vec<Callout>,
}

/// One search.
struct Search<'a> {
    text: &'a [char],
    from: usize,
    steps: u64,
    depth: usize,
    recursing: bool,
    /// An empty match at `from` does not count.
    not_empty: bool,
    start: usize,
    /// What ended the attempt, and where.
    verb: Option<(Verb, usize)>,
    hook: Option<Hook<'a>>,
    /// `find_with`: the text with its offsets.
    haystack: &'a Haystack,
}

impl Regex {
    /// Compiles an AHK pattern, which may start with options and `)`, as in
    /// `"i)abc"` (`RegExMatch`/`RegExReplace`). Only AHK's option characters
    /// count, so `"(a)"` or `"abc)"` stay as written (same rule as AHK).
    pub fn with_ahk_options(pattern: &str) -> Result<Regex, String> {
        if let Some(close) = pattern.find(')') {
            let opts = &pattern[..close];
            if !opts.is_empty() && opts.chars().all(|c| "imsxADJUXPSC \t\n\r\x07".contains(c)) {
                return Regex::new(&pattern[close + 1..], opts);
            }
        }
        Regex::new(pattern, "")
    }

    /// Compiles `pattern` with the letters of AHK (`"i"`, `"mU"`).
    pub fn new(pattern: &str, options: &str) -> Result<Regex, String> {
        let mut opts = Options::default();
        for c in options.chars() {
            match c {
                'i' => opts.ignore_case = true,
                'm' => opts.multiline = true,
                's' => opts.dotall = true,
                'x' => opts.extended = true,
                'U' => opts.ungreedy = true,
                'J' => opts.same_names = true,
                'D' => opts.dollar_end = true,
                'A' => opts.anchored = true,
                '\n' if opts.newline == Newline::Cr => opts.newline = Newline::CrLf,
                '\n' => opts.newline = Newline::Lf,
                '\r' => opts.newline = Newline::Cr,
                '\x07' => opts.newline = Newline::Any,
                _ => {}
            }
        }
        let full = pattern;
        let mut pattern = pattern;
        loop {
            let verb = pattern.strip_prefix("(*").and_then(|r| r.split_once(')'));
            match verb.map(|(v, _)| v) {
                Some("UCP") => opts.unicode = true,
                Some("ANYCRLF") => opts.newline = Newline::AnyCrlf,
                Some("CRLF") => opts.newline = Newline::CrLf,
                Some("ANY") => opts.newline = Newline::Any,
                Some("LF") => opts.newline = Newline::Lf,
                Some("CR") => opts.newline = Newline::Cr,
                Some("NO_START_OPT") => opts.no_start = true,
                Some("UTF8" | "UTF16" | "UTF" | "BSR_ANYCRLF" | "BSR_UNICODE") => {}
                _ => break,
            }
            pattern = verb.unwrap().1;
        }

        let chars: Vec<char> = unquote(pattern).chars().collect();
        let auto = options.contains('C');
        let prefix = if options.is_empty() { 0 } else { options.chars().count() + 1 } + full.chars().count() - pattern.chars().count();
        let mut parser = Parser {
            total: count_groups(&chars),
            chars,
            pos: 0,
            group_count: 0,
            names: Vec::new(),
            options: opts,
            auto,
            callouts: Vec::new(),
        };
        let node = parser.parse_alt()?;
        if parser.pos < parser.chars.len() {
            return Err(compile_error(22, parser.pos, "unmatched parentheses"));
        }

        let mut out = Compiler {
            // Group 0 is the whole match: the engine only fills captures that
            // the program saves, so it is wrapped like any other group.
            prog: vec![Inst::Save(0)],
            slots: (parser.group_count + 1) * 2,
            spans: vec![(0, 0); parser.group_count + 1],
            names: &parser.names,
            marks: Vec::new(),
            mark_slot: usize::MAX,
            branch: None,
        };
        out.compile(&node)?;
        out.prog.push(Inst::Save(1));
        out.spans[0] = (1, out.prog.len() - 1);
        out.prog.push(Inst::Match);
        let Compiler { prog, slots, spans, marks, mark_slot, .. } = out;
        let names_newline = prog.iter().any(|i| matches!(i, Inst::Char('\r' | '\n', _)));
        parser.callouts.iter_mut().for_each(|c| c.at += prefix);
        Ok(Regex {
            prog,
            options: opts,
            group_count: parser.group_count,
            slots,
            names: parser.names,
            marks,
            mark_slot,
            spans,
            names_newline,
            callouts: parser.callouts,
        })
    }

    /// Leftmost match at or after byte offset `from`.
    pub fn find_at(&self, haystack: &str, from: usize) -> Result<Option<MatchResult>, String> {
        self.find_in(&Haystack::new(haystack), from)
    }

    /// Same as `find_at`, for several searches in one text.
    pub fn find_in(&self, haystack: &Haystack, from: usize) -> Result<Option<MatchResult>, String> {
        self.search(haystack, from, false, None)
    }

    pub fn has_callouts(&self) -> bool {
        !self.callouts.is_empty()
    }

    /// `not_empty`: only a match that starts at `from` and is not empty, which
    /// is what is left to try where an empty one was just found.
    pub fn find_with(&self, haystack: &Haystack, from: usize, not_empty: bool, hook: Hook) -> Result<Option<MatchResult>, String> {
        self.search(haystack, from, not_empty, Some(hook))
    }

    fn result(&self, slots: &[Option<usize>], offsets: &[usize]) -> MatchResult {
        let groups = (0..=self.group_count).map(|i| Some((offsets[slots[i * 2]?], offsets[slots[i * 2 + 1]?]))).collect();
        let mark = slots.get(self.mark_slot).copied().flatten().map_or(String::new(), |m| self.marks[m].clone());
        MatchResult { groups, names: self.names.clone(), mark }
    }

    fn search<'a>(&'a self, haystack: &'a Haystack, from: usize, not_empty: bool, hook: Option<Hook<'a>>) -> Result<Option<MatchResult>, String> {
        let Haystack { chars, offsets } = haystack;
        // The literal every match starts with, to skip the other positions.
        let first = self.prog.iter().find(|i| !matches!(i, Inst::Save(_) | Inst::Verb(_) | Inst::Mark(..))).and_then(|i| match i {
            Inst::Char(c, false) if !self.options.no_start => Some(*c),
            _ => None,
        });
        let mut slots = vec![None; self.slots];
        let from = offsets.partition_point(|&o| o < from);
        let mut search = Search { text: chars, from, steps: 0, depth: 0, recursing: false, not_empty, start: from, verb: None, hook, haystack };
        let last = if self.options.anchored || not_empty { from } else { chars.len() };
        let mut next = from;
        while next <= last {
            let start = next;
            next += 1;
            if first.is_some() && chars.get(start).copied() != first {
                continue;
            }
            // A search does not start between the two of a `\r\n`.
            let whole = matches!(self.options.newline, Newline::AnyCrlf | Newline::Any | Newline::CrLf) && !self.names_newline;
            if whole && start > from && chars[start - 1] == '\r' && chars.get(start) == Some(&'\n') {
                continue;
            }
            // A failed attempt leaves every slot empty again.
            search.start = start;
            if self.run(0, start, usize::MAX, &mut slots, &mut search)?.is_some() {
                return Ok(Some(self.result(&slots, offsets)));
            }
            match search.verb.take() {
                Some((Verb::Commit, _)) => break,
                Some((Verb::Skip(_), to)) => next = next.max(to),
                _ => {}
            }
        }
        Ok(None)
    }

    /// Characters of the end of line that starts at `pos`; 0 if none does.
    fn newline_at(&self, text: &[char], pos: usize) -> usize {
        let crlf = text.get(pos) == Some(&'\r') && text.get(pos + 1) == Some(&'\n');
        match (self.options.newline, text.get(pos)) {
            (Newline::AnyCrlf | Newline::CrLf | Newline::Any, _) if crlf => 2,
            (Newline::AnyCrlf | Newline::Any, Some('\r' | '\n')) | (Newline::Lf, Some('\n')) | (Newline::Cr, Some('\r')) => 1,
            (Newline::Any, Some('\x0B' | '\x0C' | '\u{85}' | '\u{2028}' | '\u{2029}')) => 1,
            _ => 0,
        }
    }

    fn after_newline(&self, text: &[char], pos: usize) -> bool {
        pos >= 1 && self.newline_at(text, pos - 1) == 1 || pos >= 2 && self.newline_at(text, pos - 2) == 2
    }

    /// Runs from `pc` until `Match`, or until it is about to run `stop`.
    /// Returns where it got to.
    fn run(&self, mut pc: usize, mut pos: usize, stop: usize, slots: &mut Vec<Option<usize>>, search: &mut Search) -> Result<Option<usize>, String> {
        let text = search.text;
        let mut undo: Vec<Undo> = Vec::new();
        loop {
            search.steps += 1;
            if search.steps > MAX_STEPS || search.depth > MAX_DEPTH {
                return Err(GAVE_UP.into());
            }
            if pc == stop {
                return Ok(Some(pos));
            }
            let cur = text.get(pos).copied();
            let ok = match &self.prog[pc] {
                Inst::Char(c, ignore_case) => {
                    pos += 1;
                    cur.is_some_and(|cur| char_eq(*c, cur, *ignore_case))
                }
                Inst::Any(dotall) => {
                    let end = !dotall && self.newline_at(text, pos) > 0;
                    pos += 1;
                    cur.is_some() && !end
                }
                Inst::Class(class) => {
                    pos += 1;
                    cur.is_some_and(|cur| class.matches(cur))
                }
                Inst::Start(multiline) => pos == 0 || *multiline && pos < text.len() && self.after_newline(text, pos),
                Inst::End { multiline, last } => {
                    let here = self.newline_at(text, pos);
                    pos == text.len() || here > 0 && (*multiline || !last && pos + here == text.len())
                }
                Inst::StartText => pos == 0,
                Inst::SearchStart => pos == search.from,
                Inst::EndText => pos == text.len(),
                Inst::WordBoundary { want, unicode } => {
                    let word = |c: char| if *unicode { Prop::Word.matches(c) } else { c.is_ascii_alphanumeric() || c == '_' };
                    let before = pos > 0 && word(text[pos - 1]);
                    (before != cur.is_some_and(word)) == *want
                }
                Inst::Fail => false,
                Inst::Accept => {
                    slots[1] = Some(pos);
                    return Ok(Some(pos));
                }
                Inst::Verb(Verb::Then(slot)) => {
                    undo.push(match slots.get(*slot).copied().flatten() {
                        Some(height) => Undo::Then(height),
                        None => Undo::Verb(Verb::Prune, pos),
                    });
                    true
                }
                Inst::Verb(verb) => {
                    undo.push(Undo::Verb(verb.clone(), pos));
                    true
                }
                Inst::Branch { slot, more } => {
                    let height = undo.len() + 1 + *more as usize;
                    undo.push(Undo::Slot { slot: *slot, old: slots[*slot] });
                    slots[*slot] = Some(height);
                    true
                }
                Inst::Callout(index) => match search.hook.take() {
                    None => true,
                    Some(hook) => {
                        let mut now = slots.clone();
                        (now[0], now[1]) = (now[0].or(Some(search.start)), Some(pos));
                        let so_far = self.result(&now, &search.haystack.offsets);
                        let answer = hook(&Stopped { callout: &self.callouts[*index], so_far, start: search.start, pos })?;
                        search.hook = Some(hook);
                        match answer {
                            0 => true,
                            -1 => {
                                search.verb = Some((Verb::Commit, pos));
                                undo.clear();
                                slots.iter_mut().for_each(|s| *s = None);
                                false
                            }
                            n if n < 0 => return Err(format!("{FAILED}{n}")),
                            _ => false,
                        }
                    }
                },
                Inst::Mark(slot, mark) => {
                    undo.push(Undo::Marked(*mark, pos));
                    undo.push(Undo::Slot { slot: *slot, old: slots[*slot] });
                    slots[*slot] = Some(*mark);
                    true
                }
                Inst::Save(slot) => {
                    undo.push(Undo::Slot { slot: *slot, old: slots[*slot] });
                    slots[*slot] = Some(pos);
                    true
                }
                Inst::Split(a, b) => {
                    undo.push(Undo::Branch { pc: *b, pos });
                    pc = *a;
                    continue;
                }
                Inst::Jmp(target) => {
                    pc = *target;
                    continue;
                }
                Inst::Back(count) => {
                    let ok = pos >= *count;
                    pos -= if ok { *count } else { 0 };
                    ok
                }
                Inst::LoopIfMoved { slot, back } => {
                    if slots[*slot] != Some(pos) {
                        pc = *back;
                        continue;
                    }
                    true
                }
                Inst::Look { negative, start, resume, otherwise } => {
                    let hit = self.on_its_own(*start, pos, usize::MAX, !negative, slots, &mut undo, search)?.is_some();
                    if *negative {
                        search.verb = None;
                    }
                    match (hit != *negative, otherwise) {
                        (true, _) => {
                            pc = *resume;
                            continue;
                        }
                        (false, Some(otherwise)) => {
                            pc = *otherwise;
                            continue;
                        }
                        _ => false,
                    }
                }
                Inst::Atomic { resume } => {
                    if let Some(end) = self.on_its_own(pc + 1, pos, usize::MAX, true, slots, &mut undo, search)? {
                        pos = end;
                        pc = *resume;
                        continue;
                    }
                    false
                }
                Inst::Call(group) => {
                    let (start, stop) = self.spans[*group];
                    let before = std::mem::replace(&mut search.recursing, true);
                    let end = self.on_its_own(start, pos, stop, false, slots, &mut undo, search)?;
                    search.recursing = before;
                    search.verb = None;
                    pos = end.unwrap_or(pos);
                    end.is_some()
                }
                Inst::Backref { groups, ignore_case } => {
                    let set = groups.iter().find_map(|g| Some((slots[g * 2]?, slots[g * 2 + 1]?)));
                    match set {
                        Some((s, e)) => {
                            let end = pos + (e - s);
                            let same = end <= text.len() && text[s..e].iter().zip(&text[pos..end]).all(|(a, b)| char_eq(*a, *b, *ignore_case));
                            pos = end;
                            same
                        }
                        None => false,
                    }
                }
                Inst::IfGroup { groups, otherwise } => {
                    pc = if groups.iter().any(|g| slots[g * 2 + 1].is_some()) { pc + 1 } else { *otherwise };
                    continue;
                }
                Inst::IfRecursing(otherwise) => {
                    pc = if search.recursing { pc + 1 } else { *otherwise };
                    continue;
                }
                Inst::Match if search.not_empty && search.depth == 0 && slots[0] == Some(pos) => false,
                Inst::Match => return Ok(Some(pos)),
            };
            if ok {
                pc += 1;
                continue;
            }
            let ended = search.verb.is_some();
            loop {
                match undo.pop() {
                    None => return Ok(None),
                    Some(Undo::Branch { .. }) if ended => {}
                    Some(Undo::Marked(..)) => {}
                    Some(Undo::Verb(..) | Undo::Then(_)) if ended => {}
                    Some(Undo::Verb(verb, mut at)) => {
                        if let Verb::Skip(Some(name)) = &verb {
                            let mark = undo.iter().rev().find_map(|u| match u {
                                Undo::Marked(mark, at) if self.marks[*mark] == *name => Some(*at),
                                _ => None,
                            });
                            // Without that mark it does nothing.
                            let Some(mark) = mark else { continue };
                            at = mark;
                        }
                        search.verb = Some((verb, at));
                        undo_all(&mut undo, slots, 0);
                    }
                    Some(Undo::Then(height)) => undo_all(&mut undo, slots, height),
                    Some(Undo::Slot { slot, old }) => slots[slot] = old,
                    Some(Undo::Branch { pc: next, pos: at }) => {
                        pc = next;
                        pos = at;
                        break;
                    }
                }
            }
        }
    }

    /// Runs a body with no way back into it once it has matched. `keep`: what
    /// it captured stays.
    #[allow(clippy::too_many_arguments)]
    fn on_its_own(&self, pc: usize, pos: usize, stop: usize, keep: bool, slots: &mut Vec<Option<usize>>, undo: &mut Vec<Undo>, search: &mut Search) -> Result<Option<usize>, String> {
        let before = slots.clone();
        search.depth += 1;
        let end = self.run(pc, pos, stop, slots, search)?;
        search.depth -= 1;
        if keep && end.is_some() {
            let changed = before.into_iter().enumerate().filter(|(i, old)| slots[*i] != *old);
            undo.extend(changed.map(|(slot, old)| Undo::Slot { slot, old }));
        } else {
            *slots = before;
        }
        Ok(end)
    }
}

/// Goes back to when `undo` had `height` entries.
fn undo_all(undo: &mut Vec<Undo>, slots: &mut [Option<usize>], height: usize) {
    while undo.len() > height {
        if let Some(Undo::Slot { slot, old }) = undo.pop() {
            slots[slot] = old;
        }
    }
}

fn char_eq(a: char, b: char, ignore_case: bool) -> bool {
    a == b || ignore_case && a.to_lowercase().eq(b.to_lowercase()) && !(matches!(a, 'k' | 'K' | '\u{212A}') && a.is_ascii() != b.is_ascii())
}

fn compile_error(number: u32, at: usize, what: &str) -> String {
    format!("Compile error {number} at offset {at}: {what}")
}

/// `node` can match without consuming anything.
/// A `(*THEN)` that belongs to the branches around `node`.
fn has_then(node: &Node) -> bool {
    match node {
        Node::Verb(Verb::Then(_)) => true,
        Node::Group(_, inner) => has_then(inner),
        Node::Repeat { node, .. } => has_then(node),
        Node::Concat(nodes) => nodes.iter().any(has_then),
        Node::If { yes, no, .. } => has_then(yes) || has_then(no),
        _ => false,
    }
}

fn can_be_empty(node: &Node) -> bool {
    match node {
        Node::Char(..) | Node::Any(_) | Node::Class(_) => false,
        Node::Group(_, inner) | Node::Atomic(inner) => can_be_empty(inner),
        Node::Concat(nodes) => nodes.iter().all(can_be_empty),
        Node::Alt(branches) => branches.iter().any(can_be_empty),
        Node::Repeat { node, min, .. } => *min == 0 || can_be_empty(node),
        _ => true,
    }
}

/// How many characters `node` takes, if it is always the same number.
fn fixed_length(node: &Node) -> Option<usize> {
    match node {
        Node::Char(..) | Node::Any(_) | Node::Class(_) => Some(1),
        Node::Group(_, inner) | Node::Atomic(inner) => fixed_length(inner),
        Node::Concat(nodes) => nodes.iter().map(fixed_length).sum(),
        Node::Alt(branches) => {
            let first = fixed_length(&branches[0])?;
            branches.iter().all(|b| fixed_length(b) == Some(first)).then_some(first)
        }
        Node::Repeat { node, min, max, .. } => (Some(*min) == *max).then_some(fixed_length(node)? * min),
        Node::If { yes, no, .. } => fixed_length(yes).filter(|n| fixed_length(no) == Some(*n)),
        Node::Backref { .. } | Node::Call { .. } => None,
        _ => Some(0),
    }
}

/// Turns the tree into the program. Every node is self-contained: jumps are
/// patched in place.
struct Compiler<'a> {
    prog: Vec<Inst>,
    slots: usize,
    spans: Vec<(usize, usize)>,
    names: &'a [(String, usize)],
    marks: Vec<String>,
    mark_slot: usize,
    /// Slot of the branches being compiled, for `(*THEN)`.
    branch: Option<usize>,
}

impl Compiler<'_> {
    fn groups(&self, to: &Ref, at: usize) -> Result<Vec<usize>, String> {
        let groups: Vec<usize> = match to {
            Ref::Index(n) if *n < self.spans.len() => vec![*n],
            Ref::Index(_) => Vec::new(),
            Ref::Name(name) => self.names.iter().filter(|(n, _)| n == name).map(|(_, i)| *i).collect(),
        };
        if groups.is_empty() {
            return Err(compile_error(15, at, "reference to non-existent subpattern"));
        }
        Ok(groups)
    }

    /// Adds an instruction whose target is not known yet.
    fn hole(&mut self) -> usize {
        self.prog.push(Inst::Fail);
        self.prog.len() - 1
    }

    fn compile(&mut self, node: &Node) -> Result<(), String> {
        if self.prog.len() > 1_000_000 {
            return Err(compile_error(20, 0, "regular expression is too large"));
        }
        let simple = match node {
            Node::Empty => return Ok(()),
            Node::Char(c, ignore_case) => Inst::Char(*c, *ignore_case && c.to_lowercase().ne(c.to_uppercase())),
            Node::Any(dotall) => Inst::Any(*dotall),
            Node::Class(class) => Inst::Class(class.clone()),
            Node::Start(multiline) => Inst::Start(*multiline),
            Node::End { multiline, last } => Inst::End { multiline: *multiline, last: *last },
            Node::StartText => Inst::StartText,
            Node::SearchStart => Inst::SearchStart,
            Node::EndText => Inst::EndText,
            Node::WordBoundary { want, unicode } => Inst::WordBoundary { want: *want, unicode: *unicode },
            Node::Keep => Inst::Save(0),
            Node::Fail => Inst::Fail,
            Node::Mark(name) => {
                if self.marks.is_empty() {
                    self.mark_slot = self.slots;
                    self.slots += 1;
                }
                self.marks.push(name.clone());
                Inst::Mark(self.mark_slot, self.marks.len() - 1)
            }
            Node::Verb(Verb::Then(_)) => Inst::Verb(self.branch.map_or(Verb::Prune, Verb::Then)),
            Node::Verb(verb) => Inst::Verb(verb.clone()),
            Node::Callout(index) => Inst::Callout(*index),
            Node::Accept => Inst::Accept,
            Node::Backref { to, ignore_case, at } => Inst::Backref { groups: self.groups(to, *at)?, ignore_case: *ignore_case },
            Node::Call { to, at } => Inst::Call(self.groups(to, *at)?[0]),
            Node::Group(index, inner) => {
                self.prog.push(Inst::Save(index * 2));
                let start = self.prog.len();
                self.compile(inner)?;
                if self.spans[*index].1 == 0 {
                    self.spans[*index] = (start, self.prog.len());
                }
                Inst::Save(index * 2 + 1)
            }
            Node::Concat(nodes) => {
                for n in nodes {
                    self.compile(n)?;
                }
                return Ok(());
            }
            Node::Alt(branches) => {
                // Split chain: each branch jumps to the end on success.
                let mut jumps = Vec::new();
                let outside = self.branch;
                if branches.iter().any(has_then) {
                    self.branch = Some(self.slots);
                    self.slots += 1;
                }
                for (i, branch) in branches.iter().enumerate() {
                    let more = i + 1 < branches.len();
                    if let Some(slot) = self.branch.filter(|_| self.branch != outside) {
                        self.prog.push(Inst::Branch { slot, more });
                    }
                    if !more {
                        self.compile(branch)?;
                        break;
                    }
                    let split = self.hole();
                    self.compile(branch)?;
                    jumps.push(self.hole());
                    self.prog[split] = Inst::Split(split + 1, self.prog.len());
                }
                self.branch = outside;
                for j in jumps {
                    self.prog[j] = Inst::Jmp(self.prog.len());
                }
                return Ok(());
            }
            Node::Repeat { node, min, max, greedy } => {
                for _ in 0..*min {
                    self.compile(node)?;
                }
                let split_to = |here: usize, after: usize| if *greedy { Inst::Split(here + 1, after) } else { Inst::Split(after, here + 1) };
                match max {
                    None => {
                        // X* -> L: split(body, after); body; jmp L
                        let start = self.hole();
                        if can_be_empty(node) {
                            let slot = self.slots;
                            self.slots += 1;
                            self.prog.push(Inst::Save(slot));
                            self.compile(node)?;
                            self.prog.push(Inst::LoopIfMoved { slot, back: start });
                        } else {
                            self.compile(node)?;
                            self.prog.push(Inst::Jmp(start));
                        }
                        self.prog[start] = split_to(start, self.prog.len());
                    }
                    Some(max) => {
                        // X{n,m}: (m - n) optional copies, each one a split.
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            splits.push(self.hole());
                            self.compile(node)?;
                        }
                        for split in splits {
                            self.prog[split] = split_to(split, self.prog.len());
                        }
                    }
                }
                return Ok(());
            }
            Node::Atomic(inner) => {
                let start = self.hole();
                let outside = self.branch.take();
                self.compile(inner)?;
                self.branch = outside;
                self.prog.push(Inst::Match);
                self.prog[start] = Inst::Atomic { resume: self.prog.len() };
                return Ok(());
            }
            Node::Look { .. } => return self.look(node).map(|_| ()),
            Node::If { condition, yes, no, at } => {
                let test = match &**condition {
                    Condition::Look(look) => self.look(look)?,
                    _ => self.hole(),
                };
                self.compile(yes)?;
                let jump = self.hole();
                let otherwise = self.prog.len();
                self.compile(no)?;
                self.prog[jump] = Inst::Jmp(self.prog.len());
                self.prog[test] = match &**condition {
                    Condition::Group(to) => Inst::IfGroup { groups: self.groups(to, *at)?, otherwise },
                    Condition::Recursing => Inst::IfRecursing(otherwise),
                    Condition::Define => Inst::Jmp(otherwise),
                    Condition::Look(_) => match &self.prog[test] {
                        Inst::Look { negative, start, resume, .. } => {
                            Inst::Look { negative: *negative, start: *start, resume: *resume, otherwise: Some(otherwise) }
                        }
                        other => other.clone(),
                    },
                };
                return Ok(());
            }
        };
        self.prog.push(simple);
        Ok(())
    }

    /// Returns where its instruction is.
    fn look(&mut self, node: &Node) -> Result<usize, String> {
        let Node::Look { negative, behind, node, at } = node else { return Ok(self.hole()) };
        let here = self.hole();
        if *behind {
            // Each branch goes back as many characters as it takes.
            let branches = match &**node {
                Node::Alt(branches) => branches.as_slice(),
                one => std::slice::from_ref(one),
            };
            let mut jumps = Vec::new();
            for (i, branch) in branches.iter().enumerate() {
                let length = fixed_length(branch).ok_or_else(|| compile_error(25, *at, "lookbehind assertion is not fixed length"))?;
                let split = (i + 1 < branches.len()).then(|| self.hole());
                self.prog.push(Inst::Back(length));
                self.compile(branch)?;
                jumps.push(self.hole());
                if let Some(split) = split {
                    self.prog[split] = Inst::Split(split + 1, self.prog.len());
                }
            }
            for j in jumps {
                self.prog[j] = Inst::Jmp(self.prog.len());
            }
        } else {
            let outside = self.branch.take();
            self.compile(node)?;
            self.branch = outside;
        }
        // The body must not fall through into the rest of the pattern.
        self.prog.push(Inst::Match);
        self.prog[here] = Inst::Look { negative: *negative, start: here + 1, resume: self.prog.len(), otherwise: None };
        Ok(here)
    }
}

/// How many groups the pattern has: `\12` is a group only if there are twelve.
fn count_groups(chars: &[char]) -> usize {
    let (mut count, mut i, mut class) = (0, 0, false);
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '[' => class = true,
            ']' => class = false,
            '(' if !class => {
                let next = |n: usize| chars.get(i + n).copied();
                let named = matches!((next(2), next(3)), (Some('P'), Some('<')) | (Some('\''), _))
                    || next(2) == Some('<') && !matches!(next(3), Some('=' | '!'));
                count += usize::from(match next(1) {
                    Some('?') => named,
                    other => other != Some('*'),
                });
            }
            _ => {}
        }
        i += 1;
    }
    count
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    group_count: usize,
    total: usize,
    names: Vec<(String, usize)>,
    options: Options,
    auto: bool,
    callouts: Vec<Callout>,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        self.pos += usize::from(c.is_some());
        c
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.chars[self.pos..].iter().copied().take(text.chars().count()).eq(text.chars());
        self.pos += if found { text.chars().count() } else { 0 };
        found
    }

    fn fail<T>(&self, number: u32, what: &str) -> Result<T, String> {
        Err(compile_error(number, self.pos, what))
    }

    /// `(?#…)` and, with `x`, blanks and `#` comments.
    fn skip_comments(&mut self) -> Result<(), String> {
        loop {
            if self.eat("(?#") {
                while !matches!(self.bump(), Some(')')) {
                    if self.peek().is_none() {
                        return self.fail(18, "missing ) after comment");
                    }
                }
            } else if self.options.extended && self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                self.pos += 1;
            } else if self.options.extended && self.peek() == Some('#') {
                while !matches!(self.bump(), None | Some('\n' | '\r')) {}
            } else {
                return Ok(());
            }
        }
    }

    fn parse_alt(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.parse_concat()?];
        while self.eat("|") {
            branches.push(self.parse_concat()?);
        }
        Ok(if branches.len() == 1 { branches.pop().unwrap() } else { Node::Alt(branches) })
    }

    fn parse_concat(&mut self) -> Result<Node, String> {
        let mut nodes = Vec::new();
        loop {
            self.skip_comments()?;
            if matches!(self.peek(), None | Some('|' | ')')) {
                break;
            }
            if self.auto {
                nodes.push(self.callout(255, String::new()));
            }
            let start = self.pos;
            let named = self.callouts.last().is_some_and(|c| c.at == start && matches!(nodes.last(), Some(Node::Callout(_))));
            let own = named.then(|| self.callouts.len() - 1);
            let atom = self.parse_atom()?;
            self.skip_comments()?;
            let callout = matches!(atom, Node::Callout(_));
            nodes.push(if callout { atom } else { self.parse_quantifier(atom)? });
            if let Some(own) = own {
                self.callouts[own].next = self.pos - start;
            }
        }
        if self.auto {
            nodes.push(self.callout(255, String::new()));
        }
        Ok(match nodes.len() {
            0 => Node::Empty,
            1 => nodes.pop().unwrap(),
            _ => Node::Concat(nodes),
        })
    }

    fn callout(&mut self, number: u8, name: String) -> Node {
        self.callouts.push(Callout { number, name, at: self.pos, next: 0 });
        Node::Callout(self.callouts.len() - 1)
    }

    /// What is inside a group, up to its `)`. Options set inside end with it.
    fn parse_body(&mut self) -> Result<Node, String> {
        let saved = self.options;
        let inner = self.parse_alt()?;
        self.options = saved;
        if !self.eat(")") {
            return self.fail(14, "missing )");
        }
        Ok(inner)
    }

    fn number(&mut self) -> Option<usize> {
        let mut digits = String::new();
        while let Some(c) = self.peek().filter(|c| c.is_ascii_digit()) {
            digits.push(c);
            self.pos += 1;
        }
        (!digits.is_empty()).then(|| digits.parse().unwrap_or(usize::MAX))
    }

    /// `{n}`, `{n,}` and `{n,m}`; any other `{` is a brace.
    fn braces(&mut self) -> Result<Option<(usize, Option<usize>)>, String> {
        let save = self.pos;
        self.pos += 1;
        let range = self.number().and_then(|min| {
            let max = if self.eat(",") { self.number() } else { Some(min) };
            self.eat("}").then_some((min, max))
        });
        let Some((min, max)) = range else {
            self.pos = save;
            return Ok(None);
        };
        self.pos -= 1;
        if min > 65535 || max.is_some_and(|m| m > 65535) {
            return self.fail(5, "number too big in {} quantifier");
        }
        if max.is_some_and(|m| m < min) {
            return self.fail(4, "numbers out of order in {} quantifier");
        }
        self.pos += 1;
        Ok(Some((min, max)))
    }

    fn parse_quantifier(&mut self, atom: Node) -> Result<Node, String> {
        let (min, max) = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => match self.braces()? {
                Some(range) => {
                    self.pos -= 1;
                    range
                }
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        self.pos += 1;
        let possessive = self.eat("+");
        let greedy = possessive || self.eat("?") == self.options.ungreedy;
        let node = Node::Repeat { node: Box::new(atom), min, max, greedy };
        Ok(if possessive { Node::Atomic(Box::new(node)) } else { node })
    }

    fn parse_atom(&mut self) -> Result<Node, String> {
        let o = self.options;
        Ok(match self.bump().unwrap_or_default() {
            '(' => self.parse_group()?,
            '[' => self.parse_class()?,
            '.' => Node::Any(o.dotall),
            '^' => Node::Start(o.multiline),
            '$' => Node::End { multiline: o.multiline, last: o.dollar_end },
            '\\' => self.parse_escape()?,
            '*' | '+' | '?' => {
                self.pos -= 1;
                return self.fail(9, "nothing to repeat");
            }
            other => Node::Char(other, o.ignore_case),
        })
    }

    /// A name up to `close`.
    fn name(&mut self, close: char) -> Result<String, String> {
        let mut name = String::new();
        while let Some(c) = self.peek().filter(|c| c.is_alphanumeric() || *c == '_') {
            name.push(c);
            self.pos += 1;
        }
        if self.peek() != Some(close) {
            return self.fail(42, "syntax error in subpattern name (missing terminator)");
        }
        self.pos += 1;
        Ok(name)
    }

    fn named_group(&mut self, close: char) -> Result<Node, String> {
        let name = self.name(close)?;
        let index = self.group_count + 1;
        if !self.options.same_names && self.names.iter().any(|(n, i)| *n == name && *i != index) {
            self.pos -= 1;
            return self.fail(43, "two named subpatterns have the same name");
        }
        self.names.push((name, index));
        self.group()
    }

    fn group(&mut self) -> Result<Node, String> {
        self.group_count += 1;
        let index = self.group_count;
        Ok(Node::Group(index, Box::new(self.parse_body()?)))
    }

    /// `1`, `-1`, `+1` of a reference; relative ones count from here.
    fn reference(&mut self) -> Option<usize> {
        let save = self.pos;
        let sign = self.peek().filter(|c| matches!(c, '-' | '+'));
        self.pos += usize::from(sign.is_some());
        let Some(n) = self.number() else {
            self.pos = save;
            return None;
        };
        Some(match sign {
            Some('-') => (self.group_count + 1).checked_sub(n).unwrap_or(usize::MAX),
            Some(_) => self.group_count + n,
            None => n,
        })
    }

    fn parse_group(&mut self) -> Result<Node, String> {
        if self.eat("*") {
            for (verb, node) in [("FAIL)", Node::Fail), ("F)", Node::Fail), ("ACCEPT)", Node::Accept)] {
                if self.eat(verb) {
                    return Ok(node);
                }
            }
            let start = self.pos;
            while self.peek().is_some_and(|c| c.is_ascii_uppercase()) {
                self.pos += 1;
            }
            let verb: String = self.chars[start..self.pos].iter().collect();
            let mut name = String::new();
            let argument = self.eat(":");
            while let Some(c) = self.peek().filter(|c| argument && *c != ')') {
                name.push(c);
                self.pos += 1;
            }
            if self.peek() == Some(')') {
                let verb = match verb.as_str() {
                    "MARK" | "" if argument && !name.is_empty() => {
                        self.pos += 1;
                        return Ok(Node::Mark(name));
                    }
                    "MARK" => return self.fail(66, "(*MARK) must have an argument"),
                    "FAIL" | "F" | "ACCEPT" | "COMMIT" if argument => {
                        return self.fail(59, "an argument is not allowed for (*ACCEPT), (*FAIL), or (*COMMIT)")
                    }
                    "COMMIT" => Some(Verb::Commit),
                    "PRUNE" => Some(Verb::Prune),
                    "SKIP" => Some(Verb::Skip(Some(name.clone()).filter(|n| !n.is_empty()))),
                    "THEN" => Some(Verb::Then(0)),
                    _ => None,
                };
                self.pos += 1;
                match verb {
                    Some(Verb::Skip(_)) | None => {}
                    // `(*PRUNE:x)` is also a mark.
                    _ if !name.is_empty() => return Ok(Node::Concat(vec![Node::Mark(name), Node::Verb(verb.unwrap_or(Verb::Prune))])),
                    _ => {}
                }
                if let Some(verb) = verb {
                    return Ok(Node::Verb(verb));
                }
                self.pos -= 1;
            }
            return self.fail(60, "(*VERB) not recognized");
        }
        if !self.eat("?") {
            return self.group();
        }
        for (start, negative, behind) in [("=", false, false), ("!", true, false), ("<=", false, true), ("<!", true, true)] {
            if self.eat(start) {
                let node = Box::new(self.parse_body()?);
                return Ok(Node::Look { negative, behind, node, at: self.pos - 1 });
            }
        }
        if self.eat(":") {
            return self.parse_body();
        }
        if self.eat(">") {
            return Ok(Node::Atomic(Box::new(self.parse_body()?)));
        }
        if self.eat("|") {
            return self.branch_reset();
        }
        if self.eat("P=") {
            let to = Ref::Name(self.name(')')?);
            return Ok(Node::Backref { to, ignore_case: self.options.ignore_case, at: self.pos - 1 });
        }
        if self.eat("P>") || self.eat("&") {
            let to = Ref::Name(self.name(')')?);
            return Ok(Node::Call { to, at: self.pos - 1 });
        }
        if self.eat("C") {
            let start = self.pos;
            let number = self.number();
            let mut name = String::new();
            let split = self.peek() == Some(':');
            while let Some(c) = self.peek().filter(|c| *c != ')') {
                name.push(c);
                self.pos += 1;
            }
            if self.peek().is_none() {
                self.pos = start + 1;
                return self.fail(39, "closing ) for (?C expected");
            }
            if number.is_some_and(|n| n > 255) {
                return self.fail(38, "number after (?C is > 255");
            }
            // AHK looks for the name `C1` when `(?C1)` has none.
            let name = match (split, number) {
                (true, _) => name[1..].to_string(),
                (false, _) if name.is_empty() => format!("C{}", self.chars[start..self.pos].iter().collect::<String>()),
                (false, Some(_)) => self.chars[start..self.pos].iter().collect(),
                (false, None) => name,
            };
            self.pos += 1;
            let number = if split { number.unwrap_or(0) } else { 0 };
            return Ok(self.callout(number as u8, name));
        }
        if self.eat("P<") || self.eat("<") {
            return self.named_group('>');
        }
        if self.eat("'") {
            return self.named_group('\'');
        }
        if self.eat("(") {
            return self.conditional();
        }
        if self.eat("R)") {
            return Ok(Node::Call { to: Ref::Index(0), at: self.pos });
        }
        if let Some(n) = self.reference() {
            let at = self.pos;
            if !self.eat(")") {
                return self.fail(29, "(?R or (?[+-]digits must be followed by )");
            }
            return Ok(Node::Call { to: Ref::Index(n), at });
        }
        // `(?imsx-imsx)` and `(?i:…)`.
        let mut opts = self.options;
        let mut on = true;
        loop {
            match self.bump() {
                Some('i') => opts.ignore_case = on,
                Some('m') => opts.multiline = on,
                Some('s') => opts.dotall = on,
                Some('x') => opts.extended = on,
                Some('U') => opts.ungreedy = on,
                Some('J') => opts.same_names = on,
                Some('X') => {}
                Some('-') => on = false,
                Some(')') => {
                    self.options = opts;
                    return Ok(Node::Empty);
                }
                Some(':') => {
                    let saved = std::mem::replace(&mut self.options, opts);
                    let inner = self.parse_body();
                    self.options = saved;
                    return inner;
                }
                other => {
                    self.pos -= usize::from(other.is_some());
                    return self.fail(12, "unrecognized character after (? or (?-");
                }
            }
        }
    }

    /// `(?|…|…)`: the groups of every branch have the same numbers.
    fn branch_reset(&mut self) -> Result<Node, String> {
        let saved = self.options;
        let (first, mut most) = (self.group_count, self.group_count);
        let mut branches = Vec::new();
        loop {
            self.group_count = first;
            branches.push(self.parse_concat()?);
            most = most.max(self.group_count);
            if !self.eat("|") {
                break;
            }
        }
        self.group_count = most;
        self.options = saved;
        if !self.eat(")") {
            return self.fail(14, "missing )");
        }
        Ok(Node::Alt(branches))
    }

    /// After `(?(`.
    fn conditional(&mut self) -> Result<Node, String> {
        let condition = if self.peek() == Some('?') {
            Condition::Look(self.parse_group()?)
        } else if self.eat("<") {
            Condition::Group(Ref::Name(self.name('>')?))
        } else if self.eat("'") {
            Condition::Group(Ref::Name(self.name('\'')?))
        } else if self.eat("DEFINE") {
            Condition::Define
        } else if let Some(n) = self.reference() {
            Condition::Group(Ref::Index(n))
        } else {
            let mut name = String::new();
            while let Some(c) = self.peek().filter(|c| c.is_alphanumeric() || matches!(c, '_' | '&')) {
                name.push(c);
                self.pos += 1;
            }
            match name.as_str() {
                "" => return self.fail(28, "assertion expected after (?("),
                "R" => Condition::Recursing,
                _ => Condition::Group(Ref::Name(name)),
            }
        };
        let at = self.pos + 1;
        if !matches!(condition, Condition::Look(_)) && !self.eat(")") {
            return self.fail(26, "malformed number or name after (?(");
        }
        let (yes, no) = match self.parse_body()? {
            Node::Alt(mut branches) if branches.len() == 2 => (branches.remove(0), branches.remove(0)),
            Node::Alt(_) => return self.fail(27, "conditional group contains more than two branches"),
            one => (one, Node::Empty),
        };
        Ok(Node::If { condition: Box::new(condition), yes: Box::new(yes), no: Box::new(no), at })
    }

    /// `[:alpha:]`, after its `[`.
    fn posix(&mut self) -> Result<Option<(bool, SetOf)>, String> {
        let end = self.chars[self.pos..].iter().skip(1).position(|c| !c.is_ascii_lowercase() && *c != '^');
        let Some(end) = end.map(|e| self.pos + 1 + e).filter(|e| self.peek() == Some(':') && self.chars[*e] == ':' && self.chars.get(*e + 1) == Some(&']')) else {
            return Ok(None);
        };
        let name: String = self.chars[self.pos + 1..end].iter().collect();
        let (negated, name) = name.strip_prefix('^').map_or((false, name.as_str()), |n| (true, n));
        let set = |list: &[(char, char)]| SetOf::Ranges(list.to_vec());
        let set = match name {
            "alpha" => set(&[('a', 'z'), ('A', 'Z')]),
            "digit" => set(&[('0', '9')]),
            "alnum" => set(&[('a', 'z'), ('A', 'Z'), ('0', '9')]),
            "upper" => set(&[('A', 'Z')]),
            "lower" => set(&[('a', 'z')]),
            "word" => set(&WORD),
            "space" => set(&[('\t', '\r'), (' ', ' ')]),
            "blank" => set(&[(' ', ' '), ('\t', '\t')]),
            "xdigit" => set(&[('0', '9'), ('a', 'f'), ('A', 'F')]),
            "punct" => set(&[('!', '/'), (':', '@'), ('[', '`'), ('{', '~')]),
            "cntrl" => set(&[('\0', '\x1F'), ('\x7F', '\x7F')]),
            "graph" => set(&[('!', '~')]),
            "print" => set(&[(' ', '~')]),
            "ascii" => set(&[('\0', '\x7F')]),
            _ => {
                self.pos += 1;
                return self.fail(30, "unknown POSIX class name");
            }
        };
        self.pos = end + 2;
        Ok(Some((negated, set)))
    }

    fn parse_class(&mut self) -> Result<Node, String> {
        let start = self.pos;
        let mut class = Class { negated: self.eat("^"), ignore_case: self.options.ignore_case, ..Class::default() };
        let mut first = true;
        loop {
            let Some(c) = self.bump() else {
                self.pos = self.pos.max(start);
                return self.fail(6, "missing terminating ] for character class");
            };
            if c == ']' && !first {
                return Ok(Node::Class(class));
            }
            first = false;
            let mut item = |this: &mut Self, c: char| -> Result<Option<char>, String> {
                if c == '[' {
                    if let Some((negated, set)) = this.posix()? {
                        class.add(negated, set);
                        return Ok(None);
                    }
                }
                if c != '\\' {
                    return Ok(Some(c));
                }
                if this.eat("b") {
                    return Ok(Some('\x08'));
                }
                if let Some((negated, set)) = this.set_escape()? {
                    class.add(negated, set);
                    return Ok(None);
                }
                this.char_escape(true).map(Some)
            };
            let Some(lo) = item(self, c)? else { continue };
            // `a-z`, but a `-` at the end is a literal.
            if self.peek() == Some('-') && !matches!(self.chars.get(self.pos + 1), None | Some(']')) {
                self.pos += 1;
                let c = self.bump().unwrap_or_default();
                match item(self, c)? {
                    Some(hi) if hi < lo => {
                        self.pos -= 1;
                        return self.fail(8, "range out of order in character class");
                    }
                    Some(hi) => class.ranges.push((lo, hi)),
                    None => class.ranges.extend([(lo, lo), ('-', '-')]),
                }
            } else {
                class.ranges.push((lo, lo));
            }
        }
    }

    /// `\d`, `\W`, `\p{…}`: a set, after its `\`. Consumes nothing if it is
    /// something else.
    fn set_escape(&mut self) -> Result<Option<(bool, SetOf)>, String> {
        let Some(c) = self.peek() else { return Ok(None) };
        let set = match c.to_ascii_lowercase() {
            'd' if self.options.unicode => SetOf::Prop(Prop::Number),
            'w' if self.options.unicode => SetOf::Prop(Prop::Word),
            's' if self.options.unicode => SetOf::Prop(Prop::Space),
            'd' => SetOf::Ranges(vec![('0', '9')]),
            'w' => SetOf::Ranges(WORD.to_vec()),
            // Without the vertical tab, as in PCRE 8.
            's' => SetOf::Ranges(vec![(' ', ' '), ('\t', '\n'), ('\x0C', '\r')]),
            'h' => SetOf::Ranges(vec![
                (' ', ' '), ('\t', '\t'), ('\u{A0}', '\u{A0}'), ('\u{1680}', '\u{1680}'), ('\u{2000}', '\u{200A}'),
                ('\u{202F}', '\u{202F}'), ('\u{205F}', '\u{205F}'), ('\u{3000}', '\u{3000}'),
            ]),
            'v' => SetOf::Ranges(vec![('\n', '\r'), ('\u{85}', '\u{85}'), ('\u{2028}', '\u{2029}')]),
            'p' => {
                self.pos += 1;
                return self.property().map(|(not, set)| Some((not != (c == 'P'), set)));
            }
            _ => return Ok(None),
        };
        self.pos += 1;
        Ok(Some((c.is_ascii_uppercase(), set)))
    }

    /// `L`, `{Lu}`, `{^Lu}`, `{Greek}`, after `\p`.
    fn property(&mut self) -> Result<(bool, SetOf), String> {
        let mut name = String::new();
        if self.eat("{") {
            while let Some(c) = self.bump().filter(|c| *c != '}') {
                name.push(c);
            }
        } else {
            name.extend(self.bump());
        }
        let (negated, name) = name.strip_prefix('^').map_or((false, name.as_str()), |n| (true, n));
        let prop = |p| Ok((negated, SetOf::Prop(p)));
        let ranges = |r: &[(char, char)]| Ok((negated, SetOf::Ranges(r.to_vec())));
        match name {
            "Any" => prop(Prop::Any),
            "L" | "Lo" | "Lm" | "Lt" | "L&" => prop(Prop::Letter),
            "Lu" => prop(Prop::Upper),
            "Ll" => prop(Prop::Lower),
            "N" | "Nd" | "Nl" | "No" => prop(Prop::Number),
            "P" | "Pc" | "Pd" | "Pe" | "Pf" | "Pi" | "Po" | "Ps" => prop(Prop::Punctuation),
            "S" | "Sk" | "So" => prop(Prop::Symbol),
            "Sc" => prop(Prop::Currency),
            "Sm" => prop(Prop::Math),
            "Z" | "Zs" | "Zl" | "Zp" => prop(Prop::Separator),
            "C" | "Cc" | "Cf" | "Cn" | "Co" | "Cs" => prop(Prop::Control),
            "M" | "Mn" | "Mc" | "Me" => prop(Prop::Mark),
            "Xan" | "Xwd" => prop(Prop::Word),
            "Xps" | "Xsp" => prop(Prop::Space),
            "Latin" => ranges(&[
                ('A', 'Z'), ('a', 'z'), ('ª', 'ª'), ('º', 'º'), ('À', 'Ö'), ('Ø', 'ö'), ('ø', '\u{2B8}'), ('\u{1E00}', '\u{1EFF}'), ('\u{FF21}', '\u{FF3A}'), ('\u{FF41}', '\u{FF5A}'),
            ]),
            "Greek" => ranges(&[('\u{370}', '\u{3FF}'), ('\u{1F00}', '\u{1FFF}')]),
            "Cyrillic" => ranges(&[('\u{400}', '\u{52F}'), ('\u{2DE0}', '\u{2DFF}'), ('\u{A640}', '\u{A69F}')]),
            "Hebrew" => ranges(&[('\u{591}', '\u{5F4}')]),
            "Arabic" => ranges(&[('\u{600}', '\u{6FF}'), ('\u{750}', '\u{77F}'), ('\u{FB50}', '\u{FDFF}'), ('\u{FE70}', '\u{FEFC}')]),
            "Hiragana" => ranges(&[('\u{3041}', '\u{309F}')]),
            "Katakana" => ranges(&[('\u{30A1}', '\u{30FF}'), ('\u{31F0}', '\u{31FF}')]),
            "Hangul" => ranges(&[('\u{1100}', '\u{11FF}'), ('\u{AC00}', '\u{D7A3}')]),
            "Han" => ranges(&[('\u{2E80}', '\u{2FD5}'), ('\u{3005}', '\u{3007}'), ('\u{3400}', '\u{4DBF}'), ('\u{4E00}', '\u{9FFF}'), ('\u{F900}', '\u{FAFF}'), ('\u{20000}', '\u{2FA1F}')]),
            _ => {
                let at = self.pos - 1 + usize::from(self.chars.get(self.pos - 1) != Some(&'}'));
                Err(compile_error(47, at, "unknown property name after \\P or \\p"))
            }
        }
    }

    /// A character written with a `\`, which was already read.
    fn char_escape(&mut self, class: bool) -> Result<char, String> {
        let Some(c) = self.bump() else {
            return self.fail(1, "\\ at end of pattern");
        };
        let of = |n: u32| char::from_u32(n).unwrap_or('\u{FFFD}');
        Ok(match c {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'f' => '\x0C',
            'a' => '\x07',
            'e' => '\x1B',
            'c' => of(self.bump().unwrap_or_default().to_ascii_uppercase() as u32 ^ 0x40),
            'x' => {
                let digits = |chars: &[char]| chars.iter().take_while(|c| c.is_ascii_hexdigit()).copied().collect::<String>();
                let rest = &self.chars[self.pos..];
                if rest.first() == Some(&'{') {
                    let hex = digits(&rest[1..]);
                    if !hex.is_empty() && rest.get(hex.len() + 1) == Some(&'}') {
                        self.pos += hex.len() + 2;
                        return Ok(of(u32::from_str_radix(&hex, 16).unwrap_or(u32::MAX)));
                    }
                }
                let hex = digits(&rest[..rest.len().min(2)]);
                self.pos += hex.len();
                of(u32::from_str_radix(&hex, 16).unwrap_or(0))
            }
            '0'..='7' if class || c == '0' || self.octal(c) => {
                let mut n = c as u32 - '0' as u32;
                for _ in 0..2 {
                    let Some(d) = self.peek().and_then(|c| c.to_digit(8)) else { break };
                    n = n * 8 + d;
                    self.pos += 1;
                }
                of(n)
            }
            other => other,
        })
    }

    /// `\123` is a character when there are not so many groups.
    fn octal(&self, c: char) -> bool {
        let digits: String = std::iter::once(c).chain(self.chars[self.pos..].iter().copied().take_while(char::is_ascii_digit)).collect();
        digits.len() > 1 && digits.parse().is_ok_and(|n: usize| n > self.total)
    }

    fn parse_escape(&mut self) -> Result<Node, String> {
        let o = self.options;
        let to = |to: Ref, at: usize| Ok(Node::Backref { to, ignore_case: o.ignore_case, at });
        if let Some((negated, set)) = self.set_escape()? {
            return Ok(Node::Class(Class::of(negated, set)));
        }
        let Some(c) = self.peek() else { return self.char_escape(false).map(|_| Node::Empty) };
        self.pos += 1;
        match c {
            'b' | 'B' => return Ok(Node::WordBoundary { want: c == 'b', unicode: o.unicode }),
            'A' => return Ok(Node::StartText),
            'G' => return Ok(Node::SearchStart),
            // A character and the marks that go on it.
            'X' => {
                let mark = |negated| Node::Class(Class::of(negated, SetOf::Prop(Prop::Mark)));
                let marks = Node::Repeat { node: Box::new(mark(false)), min: 0, max: None, greedy: true };
                return Ok(Node::Atomic(Box::new(Node::Concat(vec![mark(true), marks]))));
            }
            'z' => return Ok(Node::EndText),
            'Z' => return Ok(Node::End { multiline: false, last: false }),
            'K' => return Ok(Node::Keep),
            'N' => return Ok(Node::Any(false)),
            // Any line break; `\r\n` counts as one.
            'R' => {
                return Ok(Node::Atomic(Box::new(Node::Alt(vec![
                    Node::Concat(vec![Node::Char('\r', false), Node::Char('\n', false)]),
                    Node::Class(Class { ranges: vec![('\n', '\r'), ('\u{85}', '\u{85}'), ('\u{2028}', '\u{2029}')], ..Class::default() }),
                ]))));
            }
            'k' => {
                for (open, close) in [("<", '>'), ("'", '\''), ("{", '}')] {
                    if self.eat(open) {
                        let name = self.name(close)?;
                        return to(Ref::Name(name), self.pos - 1);
                    }
                }
                return self.fail(69, "\\k is not followed by a braced, angle-bracketed, or quoted name");
            }
            'g' => {
                for (open, close) in [("<", '>'), ("'", '\'')] {
                    if self.eat(open) {
                        let group = match self.reference() {
                            Some(n) => Ref::Index(n),
                            None => Ref::Name(self.name(close)?),
                        };
                        let at = self.pos;
                        self.pos += usize::from(matches!(group, Ref::Index(_)));
                        return Ok(Node::Call { to: group, at });
                    }
                }
                let braces = self.eat("{");
                if let Some(n) = self.reference() {
                    self.pos += usize::from(braces);
                    return to(Ref::Index(n), self.pos);
                }
                if braces {
                    let name = self.name('}')?;
                    return to(Ref::Name(name), self.pos - 1);
                }
                return self.fail(57, "\\g is not followed by a braced, angle-bracketed, or quoted name/number or by a plain number");
            }
            '1'..='9' if !self.octal(c) => {
                self.pos -= 1;
                let n = self.number().unwrap_or(0);
                return to(Ref::Index(n), self.pos);
            }
            _ => self.pos -= 1,
        }
        Ok(Node::Char(self.char_escape(false)?, o.ignore_case))
    }
}

const WORD: [(char, char); 4] = [('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')];

/// `\Q...\E`: lo de adentro es literal. Se escapa antes de analizar el patrón.
fn unquote(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some('E')) => {
                chars.next();
                quoted = false;
            }
            _ if quoted => {
                if !c.is_alphanumeric() {
                    out.push('\\');
                }
                out.push(c);
            }
            ('\\', Some('Q')) => {
                chars.next();
                quoted = true;
            }
            ('\\', Some(&next)) => {
                chars.next();
                out.extend([c, next]);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(pattern: &str, text: &str) -> Option<(String, usize)> {
        let re = Regex::new(pattern, "").unwrap();
        re.find_at(text, 0).unwrap().map(|m| {
            let start = m.groups[0].unwrap().0;
            (m.text(text, 0).unwrap().to_string(), start)
        })
    }

    #[test]
    fn matches_literals_and_reports_the_position() {
        assert_eq!(find("mundo", "hola mundo"), Some(("mundo".into(), 5)));
        assert_eq!(find("nada", "hola mundo"), None);
    }

    #[test]
    fn dot_and_quantifiers() {
        assert_eq!(find("a.c", "xxabcxx"), Some(("abc".into(), 2)));
        assert_eq!(find("a+", "baaac"), Some(("aaa".into(), 1)));
        assert_eq!(find("a{2}", "baaac"), Some(("aa".into(), 1)));
        assert_eq!(find("a{2,3}", "baaaac"), Some(("aaa".into(), 1)));
        assert_eq!(find("colou?r", "color"), Some(("color".into(), 0)));
    }

    #[test]
    fn lazy_quantifiers_stop_early() {
        let re = Regex::new("<.+?>", "").unwrap();
        let m = re.find_at("<a><b>", 0).unwrap().unwrap();
        assert_eq!(m.text("<a><b>", 0), Some("<a>"));
    }

    #[test]
    fn classes_and_negation() {
        assert_eq!(find("[0-9]+", "abc123"), Some(("123".into(), 3)));
        assert_eq!(find("[^0-9]+", "123abc"), Some(("abc".into(), 3)));
        assert_eq!(find("\\d+", "x42"), Some(("42".into(), 1)));
        assert_eq!(find("\\w+", "  hola_1 "), Some(("hola_1".into(), 2)));
        assert_eq!(find("\\s+", "a   b"), Some(("   ".into(), 1)));
    }

    #[test]
    fn groups_and_alternation() {
        let re = Regex::new("(\\d+)-(\\d+)", "").unwrap();
        let m = re.find_at("tel 12-34", 0).unwrap().unwrap();
        assert_eq!(m.text("tel 12-34", 1), Some("12"));
        assert_eq!(m.text("tel 12-34", 2), Some("34"));
        assert_eq!(find("gato|perro", "un perro"), Some(("perro".into(), 3)));
    }

    #[test]
    fn named_groups_are_reported() {
        let re = Regex::new("(?<year>\\d{4})-(?<month>\\d{2})", "").unwrap();
        let m = re.find_at("2026-11", 0).unwrap().unwrap();
        assert_eq!(m.text("2026-11", 1), Some("2026"));
        assert!(m.names.iter().any(|(n, i)| n == "year" && *i == 1));
        assert!(m.names.iter().any(|(n, i)| n == "month" && *i == 2));
    }

    #[test]
    fn anchors_and_multiline() {
        assert_eq!(find("^hola", "hola mundo"), Some(("hola".into(), 0)));
        assert_eq!(find("^mundo", "hola mundo"), None);
        let re = Regex::new("^mundo", "m").unwrap();
        assert_eq!(
            re.find_at("hola\nmundo", 0).unwrap()
                .map(|m| m.text("hola\nmundo", 0).unwrap().to_string()),
            Some("mundo".into())
        );
        assert_eq!(find("mundo$", "hola mundo"), Some(("mundo".into(), 5)));
    }

    #[test]
    fn word_boundaries() {
        assert_eq!(find("\\bcat\\b", "a cat here"), Some(("cat".into(), 2)));
        assert_eq!(find("\\bcat\\b", "concatenate"), None);
        assert_eq!(find("\\Bcat", "concatenate"), Some(("cat".into(), 3)));
    }

    #[test]
    fn case_insensitive_option() {
        assert_eq!(find("HOLA", "hola"), None);
        let re = Regex::with_ahk_options("i)\\.XLSX$").unwrap();
        assert!(re.find_at("a.xlsx", 0).unwrap().is_some());
        assert!(Regex::with_ahk_options("(a)").unwrap().find_at("a", 0).unwrap().is_some());
        assert!(Regex::with_ahk_options("abc)").is_err());
        let re = Regex::new("HOLA", "i").unwrap();
        assert_eq!(
            re.find_at("dice hola", 0).unwrap()
                .map(|m| m.text("dice hola", 0).unwrap().to_string()),
            Some("hola".into())
        );
        // Class ranges also respect `i`.
        let re = Regex::new("[a-z]+", "i").unwrap();
        assert_eq!(
            re.find_at("ABC", 0).unwrap()
                .map(|m| m.text("ABC", 0).unwrap().to_string()),
            Some("ABC".into())
        );
    }

    #[test]
    fn dotall_and_extended_options() {
        let re = Regex::new("a.b", "s").unwrap();
        assert_eq!(
            re.find_at("a\nb", 0).unwrap()
                .map(|m| m.text("a\nb", 0).unwrap().to_string()),
            Some("a\nb".into())
        );
        let re = Regex::new("a b c", "x").unwrap();
        assert!(re.find_at("abc", 0).unwrap().is_some());
    }

    #[test]
    fn lookahead_does_not_consume() {
        let re = Regex::new("\\d+(?= kg)", "").unwrap();
        let m = re.find_at("pesa 25 kg", 0).unwrap().unwrap();
        assert_eq!(m.text("pesa 25 kg", 0), Some("25"));
        let re = Regex::new("\\d+(?! kg)", "").unwrap();
        let m = re.find_at("25 kg", 0).unwrap().unwrap();
        assert_eq!(m.text("25 kg", 0), Some("2"));
    }

    #[test]
    fn a_long_text_does_not_use_up_the_stack() {
        let text = format!("x[{}]y", "a".repeat(100_000));
        for pattern in ["s)\\[(.*?)\\]", "s)\\[(.*)\\]", "\\[([^\\]]+)\\]", "\\[((?:a|b)*)\\]"] {
            let m = Regex::with_ahk_options(pattern).unwrap().find_at(&text, 0).unwrap().unwrap();
            assert_eq!(m.text(&text, 1).unwrap().len(), 100_000, "{pattern}");
        }
    }

    #[test]
    fn an_empty_loop_body_ends_and_a_hopeless_search_is_an_error() {
        assert_eq!(find("(a*)*b", "aab"), Some(("aab".into(), 0)));
        assert_eq!(find("(a*)*c", "aab"), None);
        assert_eq!(find("(|a)+", "aa"), Some(("".into(), 0)));
        let re = Regex::new("(a+)+$", "").unwrap();
        assert!(re.find_at("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab", 0).is_err());
    }

    #[test]
    fn a_failed_branch_leaves_its_groups_unset() {
        let re = Regex::new("(a)x|(a)b", "").unwrap();
        let m = re.find_at("ab", 0).unwrap().unwrap();
        assert_eq!((m.text("ab", 1), m.text("ab", 2)), (None, Some("a")));
    }

    #[test]
    fn quoted_text_and_any_line_break() {
        assert_eq!(find("\\Qa.b(\\E\\d", "axb(1 a.b(2"), Some(("a.b(2".into(), 6)));
        assert_eq!(find("\\Qa+", "aa+"), Some(("a+".into(), 1)));
        assert_eq!(find("\\\\Q", "\\Q"), Some(("\\Q".into(), 0)));
        assert_eq!(find("a\\Rb", "a\r\nb"), Some(("a\r\nb".into(), 0)));
        assert_eq!(find("a\\Rb", "a\nb"), Some(("a\nb".into(), 0)));
        assert_eq!(find("^a\\R$", "a\r\n\n"), Some(("a\r\n".into(), 0)));
    }

    #[test]
    fn escapes_and_hex() {
        let re = Regex::new("\\x41", "").unwrap();
        assert!(re.find_at("A", 0).unwrap().is_some());
        let re = Regex::new("\\x{1F600}", "").unwrap();
        assert!(re.find_at("😀", 0).unwrap().is_some());
        assert_eq!(find("a\\.b", "a.b"), Some(("a.b".into(), 0)));
    }

    #[test]
    fn bad_patterns_are_reported() {
        assert!(Regex::new("(abc", "").is_err());
        assert!(Regex::new("[abc", "").is_err());
        assert!(Regex::new("*", "").is_err());
    }

    #[test]
    fn leftmost_match_wins() {
        // The engine tries positions left to right, so the first `a` wins even
        // if a longer match exists later.
        assert_eq!(find("a", "a----a"), Some(("a".into(), 0)));
    }
}
