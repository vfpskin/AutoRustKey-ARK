//! What AHK v2 refuses when it loads a script: names declared twice, a value
//! assigned to a function or a class, a call with the wrong number of
//! parameters… Runs before the nested functions are moved to the top level.

use crate::ast::*;
use crate::parser::{function_locals, own_names};
use std::collections::{HashMap, HashSet};

/// What a name of AHK itself is.
pub enum Known {
    /// Fewest and most parameters (`None`: any number).
    Func(usize, Option<usize>),
    Class,
    /// `A_…`, and whether a script may assign it.
    Var(bool),
}

/// What `#Warn` is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    VarUnset,
    LocalSameAsGlobal,
    Unreachable,
}

/// Something that loads, but looks wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub about: About,
    pub line: usize,
    pub message: String,
    /// The variable, and the function it is in.
    pub name: String,
    pub place: String,
}

/// How a line uses a variable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Read,
    Set,
    /// `IsSet(x)`, `x ?? y`: it may well have no value.
    Asked,
}

/// What is kept of a function to know, at the end, whose each variable is.
struct Owner {
    parent: Option<usize>,
    name: String,
    params: HashSet<String>,
    own: HashSet<String>,
    statics: HashSet<String>,
    locals: HashSet<String>,
    funcs: HashSet<String>,
    globals: HashSet<String>,
    assume_global: bool,
}

/// A function being walked.
struct Scope {
    /// Its place in `owners`.
    id: usize,
    /// Parameters and what it declares `local` or `static`.
    own: HashSet<String>,
    /// Those and what it assigns.
    locals: HashSet<String>,
    /// Functions written in it: how many parameters they take.
    funcs: HashMap<String, (usize, Option<usize>)>,
    globals: HashSet<String>,
    assume_global: bool,
}

pub(crate) struct Check<'a> {
    known: &'a dyn Fn(&str) -> Option<Known>,
    source: &'a str,
    /// In a method or a field of a class, where `super` means something.
    in_class: bool,
    funcs: HashMap<String, (usize, Option<usize>)>,
    classes: HashSet<String>,
    scopes: Vec<Scope>,
    line: usize,
    loops: usize,
    /// Every global variable the script names, lowercase.
    pub names: HashSet<String>,
    owners: Vec<Owner>,
    uses: Vec<(Option<usize>, String, usize, Use)>,
    /// With how many uses came before each.
    unreachable: Vec<(usize, Warning)>,
    /// Declared `global` somewhere.
    declared: HashSet<String>,
}

type Checked = Result<(), String>;

fn arity(params: &[Param]) -> (usize, Option<usize>) {
    let least = params.iter().rposition(|p| p.default.is_none() && !p.variadic).map_or(0, |i| i + 1);
    (least, (!params.iter().any(|p| p.variadic)).then_some(params.len()))
}

/// The plain value of `x += 1`, `x++`…: a step on the variable itself.
fn steps(name: &str, value: &Expr) -> bool {
    matches!(value, Expr::Binary(op, a, _) if op != ":=" && matches!(&**a, Expr::Var(n) if n == name))
}

/// `(x?)`, `a ?? (x?)`: a function always returns something.
fn ends_unset(e: &Expr) -> bool {
    match e {
        Expr::Var(name) => name == "unset",
        Expr::Binary(op, _, r) => matches!(op.as_str(), "??" | ",") && ends_unset(r),
        Expr::Ternary(_, _, r) => ends_unset(r),
        _ => false,
    }
}

impl<'a> Check<'a> {
    pub fn new(known: &'a dyn Fn(&str) -> Option<Known>, source: &'a str) -> Self {
        Check {
            known,
            source,
            in_class: false,
            funcs: HashMap::new(),
            classes: HashSet::new(),
            scopes: Vec::new(),
            line: 0,
            loops: 0,
            names: HashSet::new(),
            owners: Vec::new(),
            uses: Vec::new(),
            unreachable: Vec::new(),
            declared: HashSet::new(),
        }
    }

    fn used(&mut self, name: &str, how: Use) {
        self.uses.push((self.scopes.last().map(|s| s.id), name.to_string(), self.line, how));
    }

    /// The function that has the variable (`None`: it is global). `there`: the
    /// global ones that exist.
    fn owner(&self, from: Option<usize>, key: &str, there: &HashSet<String>) -> Option<usize> {
        let (mut at, mut assigned) = (from, None);
        while let Some(i) = at {
            let o = &self.owners[i];
            if o.globals.contains(key) {
                return None;
            }
            if o.own.contains(key) || o.params.contains(key) || o.funcs.contains(key) {
                return Some(i);
            }
            if o.assume_global {
                return None;
            }
            if o.locals.contains(key) {
                assigned = Some(i);
            }
            at = o.parent;
        }
        assigned.or_else(|| if there.contains(key) { None } else { from })
    }

    /// What `#Warn` says of a script that loads.
    pub fn warnings(&mut self) -> Vec<Warning> {
        let mut there = self.declared.clone();
        there.extend(self.uses.iter().filter(|u| u.0.is_none() && u.3 == Use::Set).map(|u| u.1.to_ascii_lowercase()));
        // What a function that assumes `global` names exists for the others.
        let owned = self.uses.iter().filter_map(|u| Some((&self.owners[u.0?], u.1.to_ascii_lowercase())));
        there.extend(owned.filter(|(o, key)| o.assume_global && !o.own.contains(key) && !o.funcs.contains(key)).map(|(_, key)| key));
        let assigned = there.clone();
        let mut vars: Vec<(Option<usize>, String)> = Vec::new();
        let mut seen: HashMap<(Option<usize>, String), Vec<usize>> = HashMap::new();
        for (i, (from, name, _, _)) in self.uses.iter().enumerate() {
            let key = name.to_ascii_lowercase();
            // One that is only read exists from there on.
            if from.is_none() {
                there.insert(key.clone());
            }
            let of = (self.owner(*from, &key, &there), key);
            seen.entry(of.clone()).or_insert_with(|| {
                vars.push(of);
                Vec::new()
            }).push(i);
        }
        let (mut same, mut rest) = (Vec::new(), std::mem::take(&mut self.unreachable));
        let known = |key: &str| match key {
            "unset" | "true" | "false" | "super" => true,
            "this" => false,
            _ => (self.known)(key).is_some() || self.funcs.contains_key(key) || self.classes.contains(key),
        };
        for of in vars {
            let uses = &seen[&of];
            let (owner, key) = (of.0.map(|i| &self.owners[i]), &of.1);
            let first = |how| uses.iter().map(|i| &self.uses[*i]).find(|u| u.3 == how);
            if owner.is_some_and(|o| o.params.contains(key) || o.funcs.contains(key)) {
                continue;
            }
            if let Some((_, name, line, _)) = first(Use::Set) {
                let Some(o) = owner.filter(|o| !o.own.contains(key) && assigned.contains(key)) else { continue };
                same.push(Warning {
                    about: About::LocalSameAsGlobal,
                    line: *line,
                    message: "This local variable has the same name as a global variable.".into(),
                    name: name.clone(),
                    place: o.name.clone(),
                });
                continue;
            }
            if known(key) && !owner.is_some_and(|o| o.own.contains(key)) || first(Use::Asked).is_some() {
                continue;
            }
            let Some((_, name, line, _)) = first(Use::Read) else { continue };
            let at = uses[0];
            let kind = match owner {
                None => "global",
                Some(o) if o.statics.contains(key) => "static",
                Some(_) => "local",
            };
            let warning = Warning {
                about: About::VarUnset,
                line: *line,
                message: format!("This {kind} variable appears to never be assigned a value."),
                name: name.clone(),
                place: String::new(),
            };
            rest.push((at, warning));
        }
        rest.sort_by_key(|w| w.0);
        same.extend(rest.into_iter().map(|w| w.1));
        same
    }

    /// A line after a `Return`, which never runs.
    fn after_jump(&mut self, jump: &mut Option<&'static str>, s: &Stmt) {
        if matches!(s, Stmt::Line(_) | Stmt::LoopRan | Stmt::Function(_)) {
            return;
        }
        if let Some(word) = jump.take().filter(|_| !matches!(s, Stmt::Label(..))) {
            let warning = Warning {
                about: About::Unreachable,
                line: self.line,
                message: format!("This line will never execute, due to {word} preceding it."),
                name: String::new(),
                place: String::new(),
            };
            self.unreachable.push((self.uses.len(), warning));
        }
        *jump = match s {
            Stmt::Return(_) => Some("Return"),
            Stmt::Break(_) => Some("Break"),
            Stmt::Continue(_) => Some("Continue"),
            Stmt::Goto(_) => Some("Goto"),
            Stmt::Throw(_) => Some("Throw"),
            _ => None,
        };
    }

    fn fail<T>(&self, message: &str, about: &str) -> Result<T, String> {
        if about.is_empty() {
            return Err(format!("line {}: {message}", self.line));
        }
        Err(format!("line {}: {message}\n  Specifically: {about}", self.line))
    }

    pub fn script(&mut self, items: &[Item], lines: &[usize]) -> Checked {
        let mut globals = HashSet::new();
        for (i, item) in items.iter().enumerate() {
            self.line = lines.get(i).copied().unwrap_or(0);
            match item {
                Item::Function(f) => {
                    self.line = f.line;
                    self.not_a_word(&f.name, "function", true)?;
                    let key = f.name.to_ascii_lowercase();
                    let with = if self.funcs.contains_key(&key) {
                        Some("Func")
                    } else if self.classes.contains(&key) || matches!((self.known)(&key), Some(Known::Class)) {
                        Some("Class")
                    } else {
                        globals.contains(&key).then_some("global variable")
                    };
                    if let Some(kind) = with {
                        return self.fail(&format!("This function declaration conflicts with an existing {kind}."), &f.name);
                    }
                    self.funcs.insert(key, arity(&f.params));
                    f.body.iter().for_each(|s| declared_globals(s, &mut globals));
                }
                Item::Class(c) => {
                    self.line = c.line;
                    self.not_a_word(c.name.rsplit('.').next().unwrap_or(""), "class", true)?;
                    let key = c.name.to_ascii_lowercase();
                    if globals.contains(&key) {
                        return self.fail("This class declaration conflicts with an existing global variable.", &c.name);
                    }
                    if let Some((_, short)) = c.name.rsplit_once('.') {
                        let field = |c: &ClassDef| {
                            key == format!("{}.{short}", c.name).to_ascii_lowercase()
                                && c.fields.iter().any(|f| f.is_static && f.name.eq_ignore_ascii_case(short))
                        };
                        if self.classes.contains(&key) || items.iter().any(|i| matches!(i, Item::Class(c) if field(c))) {
                            return self.fail("Duplicate declaration.", short);
                        }
                    } else if self.funcs.contains_key(&key) {
                        return self.fail("This class declaration conflicts with an existing Func.", &c.name);
                    } else if self.classes.contains(&key) || matches!((self.known)(&key), Some(Known::Class)) {
                        return self.fail("This class declaration conflicts with an existing Class.", &c.name);
                    }
                    self.classes.insert(key);
                    self.members(c)?;
                    c.methods.iter().flat_map(|m| &m.func.body).for_each(|s| declared_globals(s, &mut globals));
                }
                Item::Stmt(s) => declared_globals(s, &mut globals),
                _ => {}
            }
        }
        self.bases(items)?;
        let mut jump = None;
        for (i, item) in items.iter().enumerate() {
            self.line = lines.get(i).copied().unwrap_or(0);
            match item {
                Item::Function(f) => self.function(f, false, &f.name)?,
                Item::Class(c) => {
                    // The static ones run first.
                    let (first, last): (Vec<_>, Vec<_>) = c.fields.iter().partition(|f| f.is_static);
                    for field in first.into_iter().chain(last) {
                        self.line = field.line;
                        let scope = Scope {
                            id: 0,
                            own: HashSet::new(),
                            locals: HashSet::new(),
                            funcs: HashMap::new(),
                            globals: HashSet::new(),
                            assume_global: false,
                        };
                        self.enter(scope, String::new(), HashSet::from(["this".into()]), HashSet::new());
                        self.in_class = true;
                        self.expr(&field.value)?;
                        self.in_class = false;
                        self.scopes.pop();
                    }
                    for m in &c.methods {
                        let of = if m.is_static { "" } else { ".Prototype" };
                        self.function(&m.func, true, &format!("{}{of}.{}", c.name, m.func.name))?;
                    }
                }
                Item::Hotkey { body, line, .. } | Item::Hotstring { body: Some(body), line, .. } => {
                    // The body is a function: what it assigns is its own.
                    let f = Function { name: String::new(), params: Vec::new(), body: body.clone(), line: *line, is_static: false };
                    self.function(&f, false, "<Hotkey>")?
                }
                Item::Stmt(s) => {
                    self.after_jump(&mut jump, s);
                    self.stmt(s)?
                }
                Item::Directive { text, line } => {
                    let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
                    if word.eq_ignore_ascii_case("#hotif") && !rest.trim().is_empty() {
                        if let Ok(e) = crate::parser::parse_expression(rest.trim()) {
                            let f = Function { name: String::new(), params: Vec::new(), body: vec![Stmt::Expr(e)], line: *line, is_static: false };
                            self.function(&f, false, "<Hotkey>")?
                        }
                    }
                }
                _ => {}
            }
        }
        let mut jumps = Jumps::default();
        for (i, item) in items.iter().enumerate() {
            if let Item::Stmt(s) = item {
                jumps.line = lines.get(i).copied().unwrap_or(0);
                jumps.stmt(s);
            }
        }
        self.jumps(jumps)?;
        Ok(())
    }

    fn enter(&mut self, mut scope: Scope, name: String, params: HashSet<String>, statics: HashSet<String>) {
        scope.id = self.owners.len();
        self.owners.push(Owner {
            parent: self.scopes.last().map(|s| s.id),
            name,
            params,
            statics,
            own: scope.own.clone(),
            locals: scope.locals.clone(),
            funcs: scope.funcs.keys().cloned().collect(),
            globals: scope.globals.clone(),
            assume_global: scope.assume_global,
        });
        self.scopes.push(scope);
    }

    /// Fields and methods declared twice in a class.
    fn members(&mut self, c: &ClassDef) -> Checked {
        let mut seen = HashSet::new();
        for f in &c.fields {
            self.line = f.line;
            if !seen.insert((f.is_static, f.name.to_ascii_lowercase())) {
                return self.fail("Duplicate declaration.", &f.name);
            }
        }
        let mut seen = HashSet::new();
        for m in &c.methods {
            self.line = m.func.line;
            if !seen.insert((m.is_static, m.func.name.to_ascii_lowercase())) {
                let of = if m.is_static { "" } else { ".Prototype" };
                return self.fail("Duplicate declaration.", &format!("{}{of}.{}", c.name, m.func.name));
            }
        }
        Ok(())
    }

    fn bases(&mut self, items: &[Item]) -> Checked {
        let classes: Vec<&ClassDef> = items.iter().filter_map(|i| if let Item::Class(c) = i { Some(c) } else { None }).collect();
        // The class a base names: inside its own outer class first.
        let find = |of: &ClassDef, base: &str| {
            let mut outer = of.name.as_str();
            while let Some((o, _)) = outer.rsplit_once('.') {
                outer = o;
                let full = format!("{o}.{base}");
                if let Some(c) = classes.iter().find(|c| c.name.eq_ignore_ascii_case(&full)) {
                    return Some(*c);
                }
            }
            classes.iter().find(|c| c.name.eq_ignore_ascii_case(base)).copied()
        };
        for c in &classes {
            self.line = c.line;
            let (mut at, mut steps) = (*c, 0);
            while let Some(base) = &at.base {
                match find(at, base) {
                    Some(next) => at = next,
                    None if base.contains('.') || matches!((self.known)(&base.to_ascii_lowercase()), Some(Known::Class)) => break,
                    None => {
                        self.line = at.line;
                        return self.fail("Unknown class.", base);
                    }
                }
                steps += 1;
                if at.name == c.name || steps > classes.len() {
                    return self.fail("Invalid base class.", c.base.as_deref().unwrap_or_default());
                }
            }
        }
        Ok(())
    }

    /// `Func`, `Class` or a built-in variable, if that is what assigning
    /// `name` here would hit.
    fn fixed(&mut self, name: &str) -> Option<&'static str> {
        let key = name.to_ascii_lowercase();
        if key.starts_with("a_") {
            return matches!((self.known)(&key), Some(Known::Var(false))).then_some("built-in variable");
        }
        for scope in self.scopes.iter().rev() {
            if scope.own.contains(&key) {
                return None;
            }
            if scope.funcs.contains_key(&key) {
                return Some("Func");
            }
            if scope.assume_global || scope.globals.contains(&key) {
                break;
            }
        }
        if self.scopes.last().is_some_and(|s| !s.assume_global && !s.globals.contains(&key)) {
            return None;
        }
        self.names.insert(key.clone());
        if self.funcs.contains_key(&key) {
            return Some("Func");
        }
        if self.classes.contains(&key) {
            return Some("Class");
        }
        match (self.known)(&key) {
            Some(Known::Func(..)) => Some("Func"),
            Some(Known::Class) => Some("Class"),
            _ => None,
        }
    }

    /// The current line from `word` on, as AHK shows it.
    fn from_word(&self, word: &str) -> String {
        let line = self.source.lines().nth(self.line.saturating_sub(1)).unwrap_or_default();
        let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
        let lower = line.to_ascii_lowercase();
        let at = lower
            .match_indices(&word.to_ascii_lowercase())
            .map(|(at, found)| (at, at + found.len()))
            .find(|(at, end)| !part(line[..*at].chars().next_back()) && !part(line[*end..].chars().next().filter(|c| *c != '.')));
        at.map_or(word.to_string(), |(at, _)| crate::parser::strip_line_comment(&line[at..]).trim_end().to_string())
    }

    /// What goes before `.x`, `[x]`: there `super` is fine, if in a class.
    fn holder(&mut self, e: &Expr) -> Checked {
        match e {
            Expr::Var(name) if name.eq_ignore_ascii_case("super") => self.super_here(name),
            e => self.expr(e),
        }
    }

    fn super_here(&self, name: &str) -> Checked {
        if self.in_class {
            return Ok(());
        }
        self.fail("\"Super\" is valid only inside a class.", &self.from_word(name))
    }

    fn reserved(&self, name: &str) -> Checked {
        if ["true", "false", "unset", "super"].iter().any(|w| w.eq_ignore_ascii_case(name)) {
            return self.fail("Syntax error.", &self.from_word(name));
        }
        let isset = name.eq_ignore_ascii_case("isset");
        if isset || ["as", "contains", "in"].iter().any(|w| w.eq_ignore_ascii_case(name)) {
            return self.fail(if isset { "Missing \"(\"" } else { "Unexpected reserved word." }, name);
        }
        if ["and", "is", "or", "not"].iter().any(|w| w.eq_ignore_ascii_case(name)) {
            return self.fail("Syntax error.", name);
        }
        self.not_a_word(name, "variable", false)
    }

    /// `kind`: what cannot be called like a word of the language.
    fn not_a_word(&self, name: &str, kind: &str, all: bool) -> Checked {
        const FLOW: &[&str] = &[
            "break", "case", "catch", "continue", "else", "finally", "for", "global", "goto", "if", "local", "loop",
            "return", "static", "switch", "throw", "try", "until", "while",
        ];
        const REST: &[&str] =
            &["and", "as", "contains", "false", "in", "is", "isset", "not", "or", "super", "true", "unset"];
        let is = |list: &[&str]| list.iter().any(|w| w.eq_ignore_ascii_case(name));
        if is(FLOW) || all && is(REST) {
            return self.fail(&format!("The following reserved word must not be used as a {kind} name:\n\"{name}\""), "");
        }
        Ok(())
    }

    /// `name` is written by a statement (`x := 1`, `for x in`, `catch as x`).
    fn output(&mut self, name: &str) -> Checked {
        self.reserved(name)?;
        match self.fixed(name) {
            Some(kind) => self.fail(&format!("This {kind} cannot be used as an output variable."), name),
            None => {
                self.used(name, Use::Set);
                Ok(())
            }
        }
    }

    fn assigned(&mut self, name: &str) -> Checked {
        self.reserved(name)?;
        match self.fixed(name) {
            Some(kind) => self.fail(&format!("This {kind} cannot be assigned a value."), name),
            None => {
                self.used(name, Use::Set);
                Ok(())
            }
        }
    }

    fn asked(&mut self, name: &str, args: &[Expr]) {
        if let (true, [Expr::Var(v)]) = (name.eq_ignore_ascii_case("isset"), args) {
            self.used(v, Use::Asked);
        }
    }

    fn read(&mut self, name: &str) {
        self.used(name, Use::Read);
        self.named(name);
    }

    fn named(&mut self, name: &str) {
        let key = name.to_ascii_lowercase();
        // One that a function only reads is its own, unless a global has it.
        if self.scopes.last().is_none_or(|s| (s.assume_global && !s.own.contains(&key)) || s.globals.contains(&key)) {
            self.names.insert(key);
        }
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> Checked {
        match name.to_ascii_lowercase().as_str() {
            "catch" | "if" | "loop" | "switch" | "until" | "while" => {
                let word = name[..1].to_uppercase() + &name[1..].to_lowercase();
                return self.fail(&format!("Unexpected \"{word}\""), "");
            }
            "as" | "contains" | "in" => return self.fail("Unexpected reserved word.", &format!("{name}()")),
            "and" | "is" | "or" | "else" | "finally" | "for" | "throw" | "try" => {
                return self.fail("Syntax error.", &format!("{name}()"))
            }
            "super" => return self.super_here(name),
            "isset" => {
                return match args {
                    [Expr::Var(_) | Expr::DynVar(_) | Expr::Spread(_)] => Ok(()),
                    [] => self.fail("Too few parameters passed to function.", "IsSet"),
                    [_] => self.fail("IsSet requires a variable.", &self.from_word(name)),
                    _ => self.fail("Too many parameters passed to function.", "IsSet"),
                }
            }
            _ => self.not_a_word(name, "variable", false)?,
        }
        let key = name.to_ascii_lowercase();
        let mut found = None;
        for scope in self.scopes.iter().rev() {
            if let Some(n) = scope.funcs.get(&key) {
                found = Some(*n);
                break;
            }
            if scope.locals.contains(&key) {
                self.used(name, Use::Read);
                return Ok(());
            }
        }
        let found = found.or_else(|| self.funcs.get(&key).copied()).or_else(|| {
            if self.classes.contains(&key) {
                return None;
            }
            match (self.known)(&key) {
                Some(Known::Func(least, most)) => Some((least, most)),
                _ => None,
            }
        });
        let Some((least, most)) = found else {
            self.read(name);
            return Ok(());
        };
        if args.iter().any(|a| matches!(a, Expr::Spread(_))) {
            return Ok(());
        }
        let given = args.iter().rposition(|a| !matches!(a, Expr::Omitted)).map_or(0, |i| i + 1);
        if most.is_some_and(|m| given > m) {
            return self.fail("Too many parameters passed to function.", name);
        }
        if given < least {
            return self.fail("Too few parameters passed to function.", name);
        }
        Ok(())
    }

    fn jumps(&mut self, jumps: Jumps) -> Checked {
        match jumps.wrong() {
            None => Ok(()),
            Some((line, message, about)) => {
                self.line = line;
                self.fail(message, &about)
            }
        }
    }

    fn function(&mut self, f: &Function, method: bool, name: &str) -> Checked {
        let outside = std::mem::replace(&mut self.in_class, method);
        self.function_itself(f, method, name)?;
        self.in_class = outside;
        Ok(())
    }

    fn function_itself(&mut self, f: &Function, method: bool, name: &str) -> Checked {
        let mut jumps = Jumps { line: f.line, ..Default::default() };
        jumps.block(&f.body);
        self.jumps(jumps)?;
        self.line = f.line;
        let mut seen: HashSet<String> = HashSet::new();
        let mut optional = false;
        for p in &f.params {
            let key = p.name.to_ascii_lowercase();
            self.not_a_word(&p.name, "variable", true)?;
            if matches!((self.known)(&key), Some(Known::Var(_))) {
                return self.fail("This parameter declaration conflicts with an existing built-in variable.", &p.name);
            }
            if !key.is_empty() && !seen.insert(key) {
                return self.fail("This parameter declaration conflicts with an existing parameter.", &p.name);
            }
            if optional && p.default.is_none() && !p.variadic {
                return self.fail("Parameter default required.", &p.name);
            }
            optional |= p.default.is_some();
        }
        if let Some(i) = f.params.iter().position(|p| p.variadic).filter(|i| i + 1 < f.params.len()) {
            return self.fail("Missing \")\"", &format!(", {}", f.params[i + 1].name));
        }
        let mut funcs = HashMap::new();
        let mut written = Vec::new();
        f.body.iter().for_each(|s| functions_in(s, &mut written));
        for (name, takes, line) in written {
            self.line = line;
            if funcs.insert(name.to_ascii_lowercase(), takes).is_some() {
                return self.fail("This function declaration conflicts with an existing Func.", &name);
            }
        }
        self.line = f.line;
        if method {
            seen.insert("this".into());
        }
        if name == "<Hotkey>" {
            seen.insert("thishotkey".into());
        }
        let mut kinds: HashMap<String, &'static str> = seen.iter().map(|p| (p.clone(), "parameter")).collect();
        let mut scope = Scope {
            id: 0,
            own: own_names(f),
            locals: function_locals(&f.params, &f.body, method),
            funcs,
            globals: HashSet::new(),
            assume_global: false,
        };
        self.declared(&f.body, &mut kinds, &mut scope)?;
        scope.own.retain(|n| !scope.globals.contains(n));
        if scope.assume_global {
            scope.locals = scope.own.clone();
        }
        self.line = f.line;
        let statics = kinds.iter().filter(|(_, k)| **k == "static variable").map(|(n, _)| n.clone()).collect();
        // What it declares is its own even with the name of a parameter.
        self.enter(scope, name.to_string(), seen, statics);
        let loops = std::mem::take(&mut self.loops);
        let done = f.params.iter().filter_map(|p| p.default.as_ref()).try_for_each(|d| self.expr(d)).and_then(|()| self.block(&f.body));
        self.loops = loops;
        self.scopes.pop();
        done
    }

    /// `local x` after `static x`, or either with the name of a parameter.
    fn declared(&mut self, body: &[Stmt], kinds: &mut HashMap<String, &'static str>, scope: &mut Scope) -> Checked {
        for s in body {
            let (decls, kind) = match s {
                Stmt::Line(n) => {
                    self.line = *n;
                    continue;
                }
                Stmt::GlobalDecl(d) => {
                    self.declared.extend(d.iter().map(|(n, _)| n.to_ascii_lowercase()));
                    scope.assume_global |= d.is_empty();
                    scope.globals.extend(d.iter().map(|(n, _)| n.to_ascii_lowercase()));
                    (d, "global variable")
                }
                Stmt::StaticDecl(d) => (d, "static variable"),
                Stmt::LocalDecl(d) => (d, "local variable"),
                other => {
                    let mut inner = Ok(());
                    each_body(other, &mut |b| {
                        if inner.is_ok() {
                            inner = self.declared(b, kinds, scope);
                        }
                    });
                    inner?;
                    continue;
                }
            };
            for (name, _) in decls {
                if let Some(old) = kinds.insert(name.to_ascii_lowercase(), kind).filter(|old| *old != kind) {
                    return self.fail(&format!("This {kind} declaration conflicts with an existing {old}."), name);
                }
            }
        }
        Ok(())
    }

    fn block(&mut self, body: &[Stmt]) -> Checked {
        let mut jump = None;
        body.iter().try_for_each(|s| {
            self.after_jump(&mut jump, s);
            self.stmt(s)
        })
    }

    fn looped(&mut self, body: &[Stmt]) -> Checked {
        self.loops += 1;
        let done = self.block(body);
        self.loops -= 1;
        done
    }

    fn stmt(&mut self, s: &Stmt) -> Checked {
        match s {
            Stmt::Line(n) => self.line = *n,
            Stmt::Call { name, args } => {
                self.call(name, args)?;
                self.asked(name, args);
                self.exprs(args)?;
            }
            Stmt::Assign { target, value } => {
                self.expr(value)?;
                match target {
                    AssignTarget::Var(v) if steps(v, value) => self.assigned(v)?,
                    AssignTarget::Var(v) => self.output(v)?,
                    AssignTarget::Index(a, b) | AssignTarget::PropDyn(a, b) => {
                        self.holder(a)?;
                        self.expr(b)?;
                    }
                    AssignTarget::Prop(a, _) | AssignTarget::DynVar(a) => self.holder(a)?,
                }
            }
            Stmt::Return(Some(e)) => {
                if self.scopes.is_empty() {
                    return Err(format!("line {}: Return's parameter should be blank except inside a function.", self.line));
                }
                if ends_unset(e) {
                    return Err(format!("line {}: Syntax error.", self.line));
                }
                self.expr(e)?
            }
            Stmt::Expr(e) | Stmt::Throw(Some(e)) | Stmt::Goto(e) => self.expr(e)?,
            Stmt::Break(n) | Stmt::Continue(n) if self.loops == 0 && *n <= 1 => {
                return Err(format!("line {}: Break/Continue must be enclosed by a Loop.", self.line));
            }
            Stmt::Break(n) | Stmt::Continue(n) if *n as usize > self.loops => {
                return Err(format!("line {}: Parameter #1 invalid.", self.line));
            }
            Stmt::Return(None) | Stmt::Throw(None) | Stmt::Break(_) | Stmt::Continue(_) | Stmt::LoopRan => {}
            Stmt::Function(f) => {
                let line = self.line;
                self.function(f, false, &f.name)?;
                self.line = line;
            }
            Stmt::Block(b) | Stmt::Label(_, b) => self.block(b)?,
            Stmt::LoopElse(looped, b) => {
                self.stmt(looped)?;
                self.block(b)?;
            }
            Stmt::If { cond, then_body, else_body } => {
                self.expr(cond)?;
                self.block(then_body)?;
                self.block(else_body)?;
            }
            // `Until` is inside the loop it ends, already counted.
            Stmt::Until { cond, body } => {
                self.block(body)?;
                self.expr(cond)?;
            }
            Stmt::While { cond, body } => {
                self.expr(cond)?;
                self.looped(body)?;
            }
            Stmt::Loop { count, body } => {
                self.exprs(count)?;
                self.looped(body)?;
            }
            Stmt::LoopParse { input, delims, omit, body } => {
                self.expr(input)?;
                self.exprs(delims)?;
                self.exprs(omit)?;
                self.looped(body)?;
            }
            Stmt::LoopFiles { pattern, mode, body }
            | Stmt::LoopRead { input: pattern, output: mode, body }
            | Stmt::LoopReg { key: pattern, mode, body } => {
                self.expr(pattern)?;
                self.exprs(mode)?;
                self.looped(body)?;
            }
            Stmt::GlobalDecl(list) | Stmt::StaticDecl(list) | Stmt::LocalDecl(list) => {
                for (name, init) in list {
                    match init {
                        Some(e) => {
                            self.expr(e)?;
                            self.output(name)?;
                        }
                        None => self.named(name),
                    }
                }
            }
            Stmt::ForEach { vars, iterable, body } => {
                self.expr(iterable)?;
                for v in vars.iter().filter(|v| !v.is_empty()) {
                    self.output(v)?;
                }
                self.looped(body)?;
            }
            Stmt::Try { body, catches, else_body, finally_body } => {
                self.block(body)?;
                for c in catches {
                    if let Some(Stmt::Line(n)) = c.body.first() {
                        self.line = *n;
                    }
                    for class in c.class.iter().flat_map(|c| c.split(',')).map(str::trim) {
                        let key = class.to_ascii_lowercase();
                        if !class.contains('.') && !self.classes.contains(&key) && !matches!((self.known)(&key), Some(Known::Class)) {
                            return self.fail("Invalid class.", class);
                        }
                    }
                    if let Some(v) = &c.var {
                        self.output(v)?;
                    }
                    self.block(&c.body)?;
                }
                for b in [else_body, finally_body].into_iter().flatten() {
                    self.block(b)?;
                }
            }
        }
        Ok(())
    }

    fn exprs<'e>(&mut self, list: impl IntoIterator<Item = &'e Expr>) -> Checked {
        list.into_iter().try_for_each(|e| self.expr(e))
    }

    fn expr(&mut self, e: &Expr) -> Checked {
        match e {
            Expr::Int(_) | Expr::Number(_) | Expr::Str(_) | Expr::Omitted | Expr::Closure { .. } => {}
            Expr::Var(name) => {
                match name.to_ascii_lowercase().as_str() {
                    "as" | "contains" | "in" => return self.fail("Unexpected reserved word.", name),
                    "and" | "is" | "or" | "not" => return self.fail("Syntax error.", name),
                    "isset" => return self.fail("Missing \"(\"", name),
                    "super" => return self.fail("Syntax error.", &self.from_word(name)),
                    _ => self.not_a_word(name, "variable", false)?,
                }
                self.read(name)
            }
            Expr::Ref(name) => {
                self.reserved(name)?;
                if matches!((self.known)(&name.to_ascii_lowercase()), Some(Known::Var(_))) {
                    return self.fail("This built-in variable cannot have its reference taken.", name);
                }
                match self.fixed(name) {
                    Some(kind) => {
                        return self.fail(&format!("This {kind} cannot have its reference taken."), name)
                    }
                    _ => self.used(name, Use::Set),
                }
            }
            Expr::Call(name, args) => {
                self.call(name, args)?;
                self.asked(name, args);
                self.exprs(args)?;
            }
            Expr::Binary(op, a, b) => {
                match &**a {
                    Expr::Var(name) if op == ":=" => self.assigned(name)?,
                    Expr::Var(name) if op == "??" => {
                        self.used(name, Use::Asked);
                        self.expr(a)?
                    }
                    a => self.expr(a)?,
                }
                self.expr(b)?;
            }
            Expr::Index(a, b) | Expr::PropDyn(a, b) => {
                self.holder(a)?;
                self.expr(b)?
            }
            Expr::Prop(a, _) => self.holder(a)?,
            Expr::DynVar(a) | Expr::Unary(_, a) | Expr::Spread(a) => self.expr(a)?,
            Expr::MethodCall(a, _, args) => {
                self.holder(a)?;
                self.exprs(args)?;
            }
            Expr::Ternary(a, b, c) => self.exprs([&**a, &**b, &**c])?,
            Expr::Object(pairs) => self.exprs(pairs.iter().map(|(_, v)| v))?,
            Expr::Lambda { params, body, .. } => {
                let line = self.line;
                let body = vec![Stmt::Expr((**body).clone())];
                self.function(&Function { name: String::new(), params: params.clone(), body, line, is_static: false }, false, "")?;
            }
        }
        Ok(())
    }
}

fn declared_globals(s: &Stmt, out: &mut HashSet<String>) {
    if let Stmt::GlobalDecl(decls) = s {
        out.extend(decls.iter().map(|(n, _)| n.to_ascii_lowercase()));
    }
    each_body(s, &mut |b| b.iter().for_each(|s| declared_globals(s, out)));
}

/// The functions written in a function, also inside its blocks.
fn functions_in(s: &Stmt, out: &mut Vec<(String, (usize, Option<usize>), usize)>) {
    if let Stmt::Function(f) = s {
        out.push((f.name.clone(), arity(&f.params), f.line));
    }
    each_body(s, &mut |b| b.iter().for_each(|s| functions_in(s, out)));
}

/// The labels and the `Goto`s of a function, each with the blocks around it.
#[derive(Default)]
struct Jumps {
    line: usize,
    path: Vec<usize>,
    blocks: usize,
    /// The blocks that are a `finally`.
    last: Vec<usize>,
    labels: Vec<(String, Vec<usize>, usize)>,
    gotos: Vec<(String, Vec<usize>, usize)>,
}

impl Jumps {
    fn block(&mut self, body: &[Stmt]) {
        self.blocks += 1;
        self.path.push(self.blocks);
        body.iter().for_each(|s| self.stmt(s));
        self.path.pop();
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Line(n) => self.line = *n,
            Stmt::Label(name, body) => {
                self.labels.push((name.clone(), self.path.clone(), self.line));
                body.iter().for_each(|s| self.stmt(s));
            }
            Stmt::Goto(Expr::Str(name)) => self.gotos.push((name.clone(), self.path.clone(), self.line)),
            Stmt::Try { finally_body: Some(end), .. } => {
                let mut bodies: Vec<Vec<Stmt>> = Vec::new();
                each_body(s, &mut |b| bodies.push(b.to_vec()));
                bodies.pop();
                bodies.iter().for_each(|b| self.block(b));
                self.last.push(self.blocks + 1);
                self.block(end);
            }
            _ => each_body(s, &mut |b| self.block(b)),
        }
    }

    /// The first mistake: its line, what it is and about what.
    fn wrong(self) -> Option<(usize, &'static str, String)> {
        for (i, (name, _, line)) in self.labels.iter().enumerate() {
            if self.labels[..i].iter().any(|(n, ..)| n.eq_ignore_ascii_case(name)) {
                return Some((*line, "Duplicate label.", name.clone()));
            }
        }
        self.gotos.iter().find_map(|(name, path, line)| {
            let Some((_, to, _)) = self.labels.iter().find(|(n, ..)| n.eq_ignore_ascii_case(name)) else {
                return Some((*line, "Label not found in current scope.", name.clone()));
            };
            if !path.starts_with(to) {
                return Some((*line, "A Goto must not jump into a block that doesn't enclose it.", String::new()));
            }
            let left = path[to.len()..].iter().any(|b| self.last.contains(b));
            left.then(|| (*line, "Jumps cannot exit a FINALLY block.", String::new()))
        })
    }
}

/// Whether `body` has the label `name`.
pub fn has_label(body: &[Stmt], name: &str) -> bool {
    body.iter().any(|s| {
        let mut found = matches!(s, Stmt::Label(n, _) if n.eq_ignore_ascii_case(name));
        each_body(s, &mut |b| found |= has_label(b, name));
        found
    })
}

/// Calls `see` with every block inside `s`, but those of a nested function.
pub(crate) fn each_body(s: &Stmt, see: &mut dyn FnMut(&[Stmt])) {
    match s {
        Stmt::Block(b)
        | Stmt::Until { body: b, .. }
        | Stmt::While { body: b, .. }
        | Stmt::Loop { body: b, .. }
        | Stmt::LoopParse { body: b, .. }
        | Stmt::LoopFiles { body: b, .. }
        | Stmt::LoopRead { body: b, .. }
        | Stmt::LoopReg { body: b, .. }
        | Stmt::ForEach { body: b, .. }
        | Stmt::Label(_, b) => see(b),
        Stmt::LoopElse(looped, b) => {
            each_body(looped, see);
            see(b);
        }
        Stmt::If { then_body, else_body, .. } => {
            see(then_body);
            see(else_body);
        }
        Stmt::Try { body, catches, else_body, finally_body } => {
            see(body);
            catches.iter().for_each(|c| see(&c.body));
            [else_body, finally_body].into_iter().flatten().for_each(|b| see(b));
        }
        _ => {}
    }
}
