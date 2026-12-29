//! Line-oriented parser for the AHK v2 subset.
//!
//! AHK is newline-terminated, so the parser walks lines and builds nested
//! blocks for `if` / `else` / `while` / `loop` / `for`, function definitions
//! and hotkey bodies.

use crate::ast::*;
use crate::check::{Check, Known, Warning};
use std::collections::{HashMap, HashSet};
use crate::explain::{about, explain, misplaced, unbalanced as unbalanced_error};
use crate::lexer::{tokenize, Token};
use ark_hotkey::keys::parse_hotkey;

pub fn parse(src: &str) -> Result<Vec<Item>, String> {
    let (mut items, lines) = parse_items(src)?;
    hoist_lambdas(&mut items, &lines);
    Ok(items)
}

/// `parse`, and what AHK v2 refuses when it loads a script. `known` tells what
/// a lowercase name of AHK is. The names are the global variables the script
/// writes, lowercase: `%name%` finds no other.
pub fn parse_checked(src: &str, known: &dyn Fn(&str) -> Option<Known>) -> Result<(Vec<Item>, HashSet<String>, Vec<Warning>), String> {
    let (mut items, lines) = parse_items(src)?;
    let mut check = Check::new(known, src);
    check.script(&items, &lines)?;
    let warnings = check.warnings();
    let names = check.names;
    hoist_lambdas(&mut items, &lines);
    // Where each statement outside the functions is, for `e.Line`.
    let mut at = lines.into_iter();
    let items = items.into_iter().flat_map(|item| {
        let line = at.next().filter(|_| matches!(item, Item::Stmt(_)));
        line.map(|n| Item::Stmt(Stmt::Line(n))).into_iter().chain([item])
    }).collect();
    Ok((items, names, warnings))
}

/// The items as written, and the line of each one.
fn parse_items(src: &str) -> Result<(Vec<Item>, Vec<usize>), String> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    // Block comments are blanked before joining lines, so `/* ... */` may span
    // lines and sit in the middle of an expression, as in AHK v2. Blanking
    // instead of deleting keeps every line at its original number.
    let src = crate::lexer::strip_block_comments(src)?;
    let (lines, orig) = join_continuations(src.lines().map(|s| s.to_string()).collect());
    let mut p = Parser {
        lines,
        orig,
        pos: 0,
        pending: std::collections::VecDeque::new(),
        label: None,
        labels: HashSet::new(),
        runs_hotstrings: false,
        loops: Vec::new(),
        reading: (1, String::new()),
        inside: false,
    };
    let mut items = Vec::new();
    // First source line of each item, so top-level lambdas know where they are.
    let mut item_lines = Vec::new();
    loop {
        p.skip_trivia();
        let start = p.line_no(p.pos);
        match p.next_item() {
            Ok(Some(item)) => {
                items.push(item);
                item_lines.push(start);
            }
            Ok(None) => break,
            // The parser knows where it stopped, so the message can point at
            // the offending line instead of leaving the user to bisect the
            // file by hand.
            Err(e) => {
                let (line, text) = &p.reading;
                // A line that does not close its brackets is not looked into.
                let e = match unbalanced_error(strip_line_comment(text)) {
                    // A brace that opens where no block can.
                    Some(broken) if !(e.starts_with("Missing \"}\"") || broken.starts_with("Missing \"}\"") && (e.starts_with("Unexpected \"{") || e.contains("object literal"))) => broken,
                    _ => explain("", "", e),
                };
                return Err(format!("line {line}: {e}"));
            }
        }
    }
    // Invariant: the parser must have consumed the whole file. A silent stop
    // would leave the rest of the script unexecuted with no diagnostic at all
    // (that is exactly how `B() { ; comment` used to eat 90 % of a file).
    p.skip_trivia();
    if let Some(rest) = p.peek() {
        return Err(format!(
            "line {}: parser stopped before the end of the file: `{rest}`",
            p.line_no(p.pos)
        ));
    }
    Ok((items, item_lines))
}

/// AHK v2 lets one expression span several lines. `WindowSpy.ahk` writes every
/// long message as a ` . "…"` continuation line, and call arguments may sit on
/// their own lines. Without this pass the whole file is a parse error.
///
/// Lines are merged into the previous one and the original line number is kept
/// so diagnostics still point at the source, not at the merged text.
fn join_continuations(lines: Vec<String>) -> (Vec<String>, Vec<usize>) {
    let mut out: Vec<String> = Vec::new();
    let mut orig: Vec<usize> = Vec::new();
    // The blocks open before the last line: whether each is a class, where
    // `Name {` starts a property and not the object of a call.
    let mut blocks: Vec<bool> = Vec::new();
    for (i, line) in lines.into_iter().enumerate() {
        if let Some(prev) = out.last_mut() {
            let accessor = blocks.iter().rev().nth(1) == Some(&true) && ["get", "set"].iter().any(|w| strip_keyword(prev.trim(), w).is_some());
            let call = blocks.last() != Some(&true) && !accessor && calls_with_object(prev);
            let text = line.trim();
            // Blank lines and comments inside an open call or object.
            if (text.is_empty() || text.starts_with(';')) && (unbalanced(prev) > 0 || object_literal_open(prev) || call) {
                continue;
            }
            if call && !text.is_empty() || continues_onto(prev, &line) {
                // Otherwise the joined text would become part of the comment.
                prev.truncate(strip_line_comment(prev).trim_end().len());
                let next = line.trim();
                // `.Metodo(...)` pegado es acceso a miembro; con espacio sería
                // concatenación. `. "x"`, `.=` y `.5` llevan el espacio.
                let member = next.strip_prefix('.').and_then(|r| r.chars().next())
                    .is_some_and(|c| c.is_alphabetic() || c == '_');
                if !member {
                    prev.push(' ');
                }
                prev.push_str(next);
                continue;
            }
        }
        if let Some(done) = out.last() {
            let code = strip_line_comment(done).trim();
            for _ in 0..code.chars().take_while(|c| *c == '}').count() {
                blocks.pop();
            }
            if code.ends_with('{') {
                blocks.push(class_header(code).is_some());
            }
        }
        out.push(line);
        orig.push(i + 1);
    }
    (out, orig)
}

/// `Name {`, `x.y {`: a call whose object goes on in the next lines.
fn calls_with_object(line: &str) -> bool {
    let line = strip_line_comment(line).trim();
    let Some((name, object)) = line.split_once('{') else { return false };
    let word = name.trim();
    if word.is_empty() || !word.split('.').all(is_ident) || ["else", "try", "loop", "finally", "catch", "switch"].iter().any(|w| word.eq_ignore_ascii_case(w)) {
        return false;
    }
    object_literal_open(&format!("({{{object}"))
}

/// Whether `next` belongs to the same logical line as `prev`.
fn continues_onto(prev: &str, next: &str) -> bool {
    let next = next.trim();
    if next.is_empty() || next.starts_with(';') {
        return false;
    }
    let prev = strip_line_comment(prev).trim_end();
    if prev.is_empty() || prev.trim_start().starts_with('#') && !prev.trim_start().get(..7).is_some_and(|w| w.eq_ignore_ascii_case("#hotif ")) {
        return false;
    }
    // The text of a hotstring and the key of a remap are not code.
    let written = |(options, _, text): (String, String, String)| !text.is_empty() && !options.to_ascii_uppercase().contains('X');
    let key = |at: usize| prev[at + 2..].trim().chars().count() == 1;
    if Some(prev.trim_start()).filter(|p| p.starts_with(':')).and_then(parse_hotstring).is_some_and(written) || find_double_colon(prev).is_some_and(key) {
        return false;
    }
    // `? x` / `: y` / `| z`: a leading operator, unless the line is a hotkey
    // (`+a::`) or a hotstring (`:*:btw::x`). Nothing else starts like this.
    if (next.starts_with(['?', ':', '|', '&', '^', '<', '>', '=', '*', '/', '+', '-'])
        || ["and", "or", "is"].iter().any(|w| strip_keyword(next, w).is_some())
        || prev != "}" && ["in ", "contains "].iter().any(|w| next.get(..w.len()).is_some_and(|t| t.eq_ignore_ascii_case(w))))
        && !next.starts_with("++")
        && !next.starts_with("--")
        && !prev.ends_with('{')
        && find_double_colon(next).is_none()
        && find_double_colon(prev).is_none()
    {
        return true;
    }
    // Only the code of a hotkey.
    let prev = find_double_colon(prev).filter(|at| prev[..*at].trim_end().ends_with(['(', '[', '{', '"', '\''])).map_or(prev, |at| &prev[at..]);
    // `x := {` / `return {` / `Foo({`: an object literal open across lines.
    if object_literal_open(prev) {
        return true;
    }
    if prev.ends_with("::") {
        return false;
    }
    // `open(` on its own line: the arguments follow (also `[{…},` + `]`).
    if unbalanced(prev) > 0 {
        return true;
    }
    // A block header never continues: `}`, `Foo() {`.
    if prev.ends_with('{') || prev.ends_with('}') {
        return false;
    }
    // A leading operator continues the previous expression. `.5` is a number.
    let mut chars = next.chars();
    let first = chars.next().unwrap_or(' ');
    if first == '.' && !chars.next().is_some_and(|c| c.is_ascii_digit()) {
        return true;
    }
    if first == ',' || first == ')' || first == ']' {
        return true;
    }
    // A trailing operator leaves the expression open; `n++` / `n--` do not.
    if prev.ends_with("++") || prev.ends_with("--") {
        return false;
    }
    // `a::+`: a key, not an operator.
    if find_double_colon(prev).is_some_and(|at| remap_text(&prev[at + 2..]).is_some()) {
        return false;
    }
    let word = |w: &str| prev.len() > w.len() && prev.get(prev.len() - w.len()..).is_some_and(|t| t.eq_ignore_ascii_case(w))
        && prev[..prev.len() - w.len()].ends_with(char::is_whitespace);
    // `5.` is a number.
    let number = |w: &str| w.len() > 1 && w[..w.len() - 1].bytes().all(|b| b.is_ascii_digit());
    if prev.ends_with('.') && prev.rsplit(|c: char| !c.is_alphanumeric() && c != '_' && c != '.').next().is_some_and(number) {
        return false;
    }
    prev.ends_with([',', '.', '+', '-', '*', '/', '&', '|', '?', '(', '[', '=', '!', '~', '^', '<', '>'])
        || ["and", "or", "not", "is", "in", "contains"].into_iter().any(word)
        || prev.ends_with(':') && prev.contains('?') && ["case", "default"].iter().all(|w| strip_keyword(prev.trim_start(), w).is_none())
}

/// Whether `text` leaves an object-literal `{` unclosed. A `{` is an object
/// literal when what precedes it is an operator, `(`, `[`, `,`, `key:` or
/// `return`; after `)`, a word or `::` it opens a block.
fn object_literal_open(text: &str) -> bool {
    let text = strip_line_comment(text);
    let mut stack: Vec<bool> = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '`' if quote.is_some() => escaped = true,
            '"' | '\'' if quote.is_none() => quote = Some(c),
            c if quote == Some(c) => quote = None,
            '{' if quote.is_none() => {
                let before = text[..i].trim_end();
                let literal = !before.ends_with("::")
                    && (before.ends_with(['=', '(', '[', ',', ':', '?', '>'])
                        || before.ends_with("return")
                            && !before[..before.len() - 6]
                                .ends_with(|c: char| c.is_alphanumeric() || c == '_'));
                stack.push(literal);
            }
            '}' if quote.is_none() => {
                stack.pop();
            }
            _ => {}
        }
    }
    stack.contains(&true)
}

/// Depth of `(`/`[` still open, ignoring string literals and comments.
fn unbalanced(text: &str) -> i32 {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in strip_line_comment(text).chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '`' if quote.is_some() => escaped = true,
            // `'a"b'`: a `"` inside single quotes is text, and vice versa.
            '"' | '\'' if quote.is_none() => quote = Some(c),
            c if quote == Some(c) => quote = None,
            '(' | '[' if quote.is_none() => depth += 1,
            ')' | ']' if quote.is_none() => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// Drop a `;` comment, respecting string literals (a `;` inside `"…"` or
/// `'…'` is data).
pub(crate) fn strip_line_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '`' if quote.is_some() => escaped = true,
            '"' | '\'' if quote.is_none() => quote = Some(c),
            c if quote == Some(c) => quote = None,
            ';' if quote.is_none() && (i == 0 || line[..i].ends_with(char::is_whitespace)) => return &line[..i],
            _ => {}
        }
    }
    line
}

/// Turn fat-arrow functions into ordinary top-level functions. OnEvent in the
/// runtime stores handler names, so this keeps the existing event model intact.
fn hoist_lambdas(items: &mut Vec<Item>, lines: &[usize]) {
    let mut generated = Vec::new();
    let mut script = Names::default();
    for item in items.iter() {
        if let Item::Stmt(s) = item {
            stmt_locals(s, &mut script, &mut HashSet::new(), &mut HashSet::new());
        }
    }
    let mut counter = Hoist { script: script.all, ..Hoist::default() };
    for (i, item) in items.iter_mut().enumerate() {
        counter.line = lines.get(i).copied().unwrap_or(0);
        hoist_item(item, &mut generated, &mut counter);
    }
    items.extend(generated.into_iter().map(Item::Function));
}

/// Lambda numbering, plus the source line of the statement being walked so a
/// lambda's generated function reports where it was written.
#[derive(Default)]
struct Hoist {
    count: usize,
    line: usize,
    /// Lowercase locals of the function being walked (`None` at global scope):
    /// the variables a lambda written there has to capture.
    locals: Option<HashSet<String>>,
    /// Name of the function being walked, to name the ones written inside it.
    outer: String,
    /// Nested functions in view: lowercase name -> (hoisted name, captures).
    nested: HashMap<String, (String, Vec<String>)>,
    /// The variables the script assigns outside every function.
    script: HashSet<String>,
    /// What the function being walked declares `global`, for those inside it.
    globals: HashSet<String>,
    /// It has a `global` on its own: all it assigns is global.
    all_global: bool,
}

impl Hoist {
    /// Writes out a `global` or `static` on its own as the names it reaches,
    /// and hands down the ones of the function around. Leaves in `self` what
    /// applies inside this function; the caller puts back the old ones.
    fn settle(&mut self, params: &[Param], body: &mut Vec<Stmt>, method: bool) -> (HashSet<String>, bool) {
        let before = (self.globals.clone(), self.all_global);
        // A second `static x := v` also gives its value, once.
        let mut started = HashSet::new();
        for (at, stmt) in body.iter_mut().enumerate() {
            let Stmt::StaticDecl(decls) = stmt else { continue };
            for (n, (name, init)) in decls.iter_mut().enumerate() {
                if init.is_some() && !started.insert(name.to_ascii_lowercase()) {
                    let value = init.take().unwrap_or(Expr::Omitted);
                    *init = Some(Expr::Binary(":=".into(), Box::new(Expr::Var(name.clone())), Box::new(value)));
                    *name = format!("{name}#{at}.{n}");
                }
            }
        }
        let alone = |s: &Stmt, global: bool| match s {
            Stmt::GlobalDecl(d) => global && d.is_empty(),
            Stmt::StaticDecl(d) => !global && d.is_empty(),
            _ => false,
        };
        let mut own = own_names_of(params, body);
        own.extend(body.iter().filter_map(|s| if let Stmt::Function(f) = s { Some(f.name.to_ascii_lowercase()) } else { None }));
        if method {
            own.insert("this".into());
        }
        let outer = self.locals.clone().unwrap_or_default();
        let all_static = body.iter().any(|s| alone(s, false));
        self.all_global = !all_static && (self.all_global || body.iter().any(|s| alone(s, true)));
        let mut assigned: Vec<String> = function_locals(params, body, method)
            .into_iter()
            .filter(|n| !own.contains(n) && (all_static || !outer.contains(n)))
            .filter(|n| all_static || self.all_global || self.globals.contains(n))
            .collect();
        assigned.sort();
        // A local that it reads before writing it is unset, not the global.
        let mut hidden: Vec<(String, Option<Expr>)> = function_locals(params, body, method)
            .into_iter()
            .filter(|n| self.script.contains(n) && !own.contains(n) && !outer.contains(n) && !assigned.contains(n))
            .map(|n| (n, None))
            .collect();
        if !hidden.is_empty() {
            hidden.sort_by(|a, b| a.0.cmp(&b.0));
            body.insert(0, Stmt::LocalDecl(hidden));
        }
        self.globals.retain(|n| !own.contains(n));
        for s in body.iter() {
            if let Stmt::GlobalDecl(d) = s {
                self.globals.extend(d.iter().map(|(n, _)| n.to_ascii_lowercase()));
            }
        }
        if !assigned.is_empty() {
            let names = assigned.into_iter().map(|n| (n, None)).collect();
            body.insert(0, if all_static { Stmt::StaticDecl(names) } else { Stmt::GlobalDecl(names) });
        }
        before
    }
    /// What a reference to the nested function `name` becomes. A function that
    /// captures is a new closure each time, so it sees the current values.
    fn nested_ref(&self, name: &str) -> Option<Expr> {
        let (name, captures) = self.nested.get(&name.to_ascii_lowercase())?.clone();
        Some(if captures.is_empty() {
            Expr::Var(name)
        } else {
            Expr::Closure { name, captures }
        })
    }
}

/// Move the functions written in `body` to the top level.
fn hoist_nested(body: &mut [Stmt], out: &mut Vec<Function>, counter: &mut Hoist) {
    let mut funcs = Vec::new();
    for stmt in body.iter_mut() {
        if matches!(stmt, Stmt::Function(_)) {
            if let Stmt::Function(f) = std::mem::replace(stmt, Stmt::Block(Vec::new())) {
                funcs.push(f);
            }
        }
    }
    let names: Vec<String> = funcs.iter().map(|f| f.name.clone()).collect();
    let outer_locals = counter.locals.clone().unwrap_or_default();
    let outer = counter.outer.clone();
    let mut inside = Vec::new();
    for f in &mut funcs {
        // Captures every local of the outer function, used or not, but the ones
        // it declares itself.
        let before = counter.settle(&f.params, &mut f.body, false);
        inside.push((std::mem::replace(&mut counter.globals, before.0), std::mem::replace(&mut counter.all_global, before.1)));
        let own = own_names(f);
        let mut captures: Vec<String> = outer_locals
            .iter()
            .filter(|n| !own.contains(*n))
            .cloned()
            .collect();
        if f.is_static {
            captures.clear();
        }
        // Only what it uses, if that can be told.
        let text = format!("{:?}", f.body).to_lowercase();
        let mentions = |n: &str| text.contains(&format!("\"{}\"", n.to_lowercase()));
        let related = names.iter().chain(counter.nested.keys()).any(|n| mentions(n));
        if !related && !text.contains("dynvar(") && !text.contains("(?c") {
            captures.retain(|n| mentions(n));
        }
        captures.sort();
        let name = format!("{outer}.{}", f.name);
        counter
            .nested
            .insert(f.name.to_ascii_lowercase(), (name.clone(), captures));
        f.name = name;
    }
    let around = (counter.globals.clone(), counter.all_global);
    for (mut f, reach) in funcs.into_iter().zip(inside) {
        (counter.globals, counter.all_global) = reach;
        let mut locals = function_locals(&f.params, &f.body, false);
        let own = own_names(&f);
        if !f.is_static {
            locals.extend(outer_locals.iter().filter(|n| !own.contains(*n)).cloned());
        }
        let line = std::mem::replace(&mut counter.line, f.line);
        counter.locals = Some(locals);
        counter.outer = f.name.clone();
        hoist_defaults(&mut f.params, out, counter);
        hoist_block(&mut f.body, out, counter);
        counter.line = line;
        out.push(f);
    }
    (counter.globals, counter.all_global) = around;
    counter.outer = outer;
    // `%"Name"%` and `(?CName)` look for them by name: then they are variables.
    let by_name = |t: String| t.contains("DynVar(") || t.contains("(?C");
    let place = body.iter().position(|s| matches!(s, Stmt::Block(b) if b.is_empty()));
    if let Some(at) = place.filter(|_| !names.is_empty() && by_name(format!("{body:?}"))) {
        let given = names.iter().filter_map(|n| Some((n, counter.nested_ref(n)?)));
        let given = given.map(|(n, f)| Stmt::Assign { target: AssignTarget::Var(n.clone()), value: f }).collect();
        body[at] = Stmt::Block(given);
        body[..=at].rotate_right(1);
    }
}

fn hoist_item(item: &mut Item, out: &mut Vec<Function>, counter: &mut Hoist) {
    match item {
        Item::Hotkey { body, line, .. } => {
            counter.line = *line;
            counter.outer = format!("hotkey_{line}");
            hoist_hotkey(body, out, counter)
        }
        Item::Function(func) => {
            counter.line = func.line;
            counter.outer = func.name.clone();
            hoist_function(func, false, out, counter);
        }
        Item::Class(class) => {
            counter.locals = None;
            for field in &mut class.fields {
                hoist_expr(&mut field.value, out, counter);
            }
            for method in &mut class.methods {
                counter.line = method.func.line;
                counter.outer = format!("{}.{}", class.name, method.func.name);
                hoist_function(&mut method.func, true, out, counter);
            }
        }
        Item::Stmt(stmt) => {
            counter.locals = None;
            counter.outer = format!("line_{}", counter.line);
            hoist_stmt(stmt, out, counter)
        }
        Item::Hotstring { body: Some(body), line, .. } => {
            counter.line = *line;
            counter.outer = format!("hotstring_{line}");
            hoist_hotkey(body, out, counter)
        }
        Item::Directive { .. } | Item::Hotstring { .. } => {}
    }
}

fn hoist_function(f: &mut Function, method: bool, out: &mut Vec<Function>, counter: &mut Hoist) {
    counter.locals = None;
    let before = counter.settle(&f.params, &mut f.body, method);
    counter.locals = Some(function_locals(&f.params, &f.body, method));
    hoist_defaults(&mut f.params, out, counter);
    hoist_block(&mut f.body, out, counter);
    counter.locals = None;
    (counter.globals, counter.all_global) = before;
}

/// The body of a hotkey or hotstring is a function that takes `ThisHotkey`.
fn hoist_hotkey(body: &mut Vec<Stmt>, out: &mut Vec<Function>, counter: &mut Hoist) {
    let this = Param { name: "ThisHotkey".into(), default: None, variadic: false, byref: false };
    let mut f = Function { name: String::new(), params: vec![this], body: std::mem::take(body), is_static: false, line: counter.line };
    hoist_function(&mut f, false, out, counter);
    *body = f.body;
}

/// `a, b := 1, c .= "x"` after `global` / `static` / `local`.
fn parse_decls(rest: &str) -> Result<Vec<(String, Option<Expr>)>, String> {
    let mut decls = Vec::new();
    for part in split_top_level(rest) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let end = part.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(part.len());
        let (name, value) = (&part[..end], part[end..].trim_start());
        let value = if let Some(v) = value.strip_prefix(":=") {
            Some(parse_value(v)?)
        } else {
            // `x .= y` is `x := x . (y)`.
            ["+=", "-=", "*=", "//=", "/=", ".=", "|=", "&=", "^=", "<<=", ">>>=", ">>="]
                .iter()
                .find_map(|op| Some((op.trim_end_matches('='), value.strip_prefix(op)?)))
                .map(|(op, v)| parse_expr_str(&format!("{name} {op} ({v})")))
                .transpose()?
        };
        if name.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(format!("This variable name starts with a number, which is not allowed:\n\"{name}\""));
        }
        if name.is_empty() || value.is_none() && end < part.len() {
            return Err(about("Invalid variable declaration.", part));
        }
        decls.push((name.to_string(), value));
    }
    Ok(decls)
}

fn hoist_defaults(params: &mut [Param], out: &mut Vec<Function>, counter: &mut Hoist) {
    for default in params.iter_mut().filter_map(|p| p.default.as_mut()) {
        hoist_expr(default, out, counter);
    }
}

fn hoist_block(body: &mut Vec<Stmt>, out: &mut Vec<Function>, counter: &mut Hoist) {
    let saved = body.iter().any(|s| matches!(s, Stmt::Function(_))).then(|| {
        let (nested, locals) = (counter.nested.clone(), counter.locals.clone());
        hoist_nested(body, out, counter);
        counter.locals = locals;
        nested
    });
    for stmt in body {
        if let Stmt::Line(n) = stmt {
            counter.line = *n;
        }
        hoist_stmt(stmt, out, counter);
    }
    if let Some(nested) = saved {
        counter.nested = nested;
    }
}

fn hoist_stmt(stmt: &mut Stmt, out: &mut Vec<Function>, counter: &mut Hoist) {
    match stmt {
        Stmt::Call { name, args } => {
            let mut call = Expr::Call(std::mem::take(name), std::mem::take(args));
            hoist_expr(&mut call, out, counter);
            *stmt = expr_to_stmt(call);
        }
        Stmt::Assign { target, value } => {
            hoist_target(target, out, counter);
            hoist_expr(value, out, counter);
        }
        Stmt::Expr(expr) | Stmt::Goto(expr) => hoist_expr(expr, out, counter),
        Stmt::Block(body) | Stmt::Label(_, body) => hoist_block(body, out, counter),
        Stmt::LoopElse(looped, body) => {
            hoist_stmt(looped, out, counter);
            hoist_block(body, out, counter);
        }
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            hoist_expr(cond, out, counter);
            hoist_block(then_body, out, counter);
            hoist_block(else_body, out, counter);
        }
        Stmt::While { cond, body } | Stmt::Until { cond, body } => {
            hoist_expr(cond, out, counter);
            hoist_block(body, out, counter);
        }
        Stmt::Loop { count, body } => {
            if let Some(count) = count {
                hoist_expr(count, out, counter);
            }
            hoist_block(body, out, counter);
        }
        Stmt::LoopParse {
            input,
            delims,
            omit,
            body,
        } => {
            hoist_expr(input, out, counter);
            if let Some(delims) = delims {
                hoist_expr(delims, out, counter);
            }
            if let Some(omit) = omit {
                hoist_expr(omit, out, counter);
            }
            hoist_block(body, out, counter);
        }
        Stmt::LoopFiles { pattern: first, mode: second, body }
        | Stmt::LoopRead { input: first, output: second, body }
        | Stmt::LoopReg { key: first, mode: second, body } => {
            hoist_expr(first, out, counter);
            if let Some(second) = second {
                hoist_expr(second, out, counter);
            }
            hoist_block(body, out, counter);
        }
        Stmt::GlobalDecl(decls) | Stmt::StaticDecl(decls) | Stmt::LocalDecl(decls) => {
            for (_, value) in decls {
                if let Some(value) = value {
                    hoist_expr(value, out, counter);
                }
            }
        }
        Stmt::ForEach {
            iterable, body, ..
        } => {
            hoist_expr(iterable, out, counter);
            hoist_block(body, out, counter);
        }
        Stmt::Return(value) | Stmt::Throw(value) => {
            if let Some(value) = value {
                hoist_expr(value, out, counter);
            }
        }
        Stmt::Try {
            body,
            catches,
            else_body,
            finally_body,
        } => {
            hoist_block(body, out, counter);
            if let Some(else_body) = else_body {
                hoist_block(else_body, out, counter);
            }
            for catch in catches {
                hoist_block(&mut catch.body, out, counter);
            }
            if let Some(finally_body) = finally_body {
                hoist_block(finally_body, out, counter);
            }
        }
        Stmt::Break(_) | Stmt::Continue(_) | Stmt::Line(_) | Stmt::Function(_) | Stmt::LoopRan => {}
    }
}

fn hoist_target(target: &mut AssignTarget, out: &mut Vec<Function>, counter: &mut Hoist) {
    match target {
        AssignTarget::Var(_) => {}
        AssignTarget::Index(obj, idx) => {
            hoist_expr(obj, out, counter);
            hoist_expr(idx, out, counter);
        }
        AssignTarget::Prop(obj, _) => hoist_expr(obj, out, counter),
        AssignTarget::PropDyn(obj, name) => {
            hoist_expr(obj, out, counter);
            hoist_expr(name, out, counter);
        }
        AssignTarget::DynVar(name) => hoist_expr(name, out, counter),
    }
}

fn hoist_expr(expr: &mut Expr, out: &mut Vec<Function>, counter: &mut Hoist) {
    if let Expr::Lambda {
        name: own_name,
        params,
        variadic,
        body,
    } = expr
    {
        // A nested lambda also captures this lambda's parameters and variables.
        let mut assigned = Vec::new();
        expr_refs(body, &mut assigned);
        assigned.iter_mut().for_each(|n| n.make_ascii_lowercase());
        assigned.retain(|n| !counter.all_global && !counter.globals.contains(n));
        let outer = counter.locals.clone();
        let mut inner = outer.clone().unwrap_or_default();
        inner.extend(params.iter().map(|p| p.name.to_ascii_lowercase()));
        inner.extend(assigned);
        counter.locals = Some(inner);
        hoist_defaults(params, out, counter);
        hoist_expr(body, out, counter);
        counter.locals = outer.clone();
        let mut captures = Vec::new();
        if let Some(outer) = &outer {
            let mut used = Vec::new();
            expr_names(body, &mut used);
            for name in used {
                let own = params.iter().any(|p| p.name.eq_ignore_ascii_case(&name));
                if !own && outer.contains(&name) && !captures.contains(&name) {
                    captures.push(name);
                }
            }
        }
        // What it assigns, if the function around declares it `global`.
        let mut written = Vec::new();
        expr_refs(body, &mut written);
        written.iter_mut().for_each(|n| n.make_ascii_lowercase());
        written.retain(|n| {
            (counter.all_global || counter.globals.contains(n))
                && !outer.as_ref().is_some_and(|o| o.contains(n))
                && !params.iter().any(|p| p.name.eq_ignore_ascii_case(n))
        });
        counter.count += 1;
        let own_name = own_name.take().map(|n| format!(".{n}")).unwrap_or_default();
        let name = format!("__ark_lambda_{}{own_name}", counter.count);
        let mut params = std::mem::take(params);
        if *variadic {
            params.push(Param {
                name: "__args".to_string(),
                default: None,
                variadic: true,
                byref: false,
            });
        }
        let body = std::mem::replace(body.as_mut(), Expr::Int(0));
        out.push(Function {
            name: name.clone(),
            params,
            body: vec![Stmt::GlobalDecl(written.into_iter().map(|n| (n, None)).collect()), Stmt::Return(Some(body))],
            line: counter.line,
            is_static: false,
        });
        *expr = if captures.is_empty() {
            Expr::Var(name)
        } else {
            Expr::Closure { name, captures }
        };
        return;
    }
    match expr {
        Expr::Call(name, args) => {
            for arg in args.iter_mut() {
                hoist_expr(arg, out, counter);
            }
            match counter.nested_ref(name) {
                Some(Expr::Var(hoisted)) => *name = hoisted,
                Some(closure) => {
                    let args = std::mem::take(args);
                    *expr = Expr::MethodCall(Box::new(closure), "Call".into(), args);
                }
                None => {}
            }
        }
        Expr::MethodCall(obj, _, args) => {
            hoist_expr(obj, out, counter);
            for arg in args {
                hoist_expr(arg, out, counter);
            }
        }
        Expr::Var(name) => {
            if let Some(reference) = counter.nested_ref(name) {
                *expr = reference;
            }
        }
        Expr::Index(obj, idx) => {
            hoist_expr(obj, out, counter);
            hoist_expr(idx, out, counter);
        }
        Expr::Prop(obj, _) => hoist_expr(obj, out, counter),
        Expr::PropDyn(obj, name) => {
            hoist_expr(obj, out, counter);
            hoist_expr(name, out, counter);
        }
        Expr::DynVar(name) => hoist_expr(name, out, counter),
        Expr::Unary(_, value) => hoist_expr(value, out, counter),
        Expr::Spread(value) => hoist_expr(value, out, counter),
        Expr::Binary(_, left, right) => {
            hoist_expr(left, out, counter);
            hoist_expr(right, out, counter);
        }
        Expr::Ternary(cond, then, otherwise) => {
            hoist_expr(cond, out, counter);
            hoist_expr(then, out, counter);
            hoist_expr(otherwise, out, counter);
        }
        Expr::Object(fields) => {
            for (_, value) in fields {
                hoist_expr(value, out, counter);
            }
        }
        Expr::Number(_) | Expr::Int(_)
        | Expr::Str(_) | Expr::Omitted
        | Expr::Ref(_)
        | Expr::Lambda { .. }
        | Expr::Closure { .. } => {}
    }
}

/// AHK v2 assume-local: parameters, assigned names, `for`/`catch` variables,
/// `static`s and `&out` arguments are locals, unless declared `global`.
/// Lowercase. `this` counts in methods.
pub(crate) fn function_locals(params: &[Param], body: &[Stmt], method: bool) -> HashSet<String> {
    let mut locals = Names::default();
    locals.extend(params.iter().map(|p| p.name.clone()));
    if method {
        locals.insert("this");
    }
    let mut globals = HashSet::new();
    block_locals(body, &mut locals, &mut globals, &mut HashSet::new());
    locals.all.retain(|name| !globals.contains(name));
    locals.all
}

/// The variables a function has of its own, lowercase.
pub fn local_names(f: &Function) -> HashSet<String> {
    function_locals(&f.params, &f.body, false)
}

/// How `name` is written where `f` first gives it a value.
pub fn spelling(f: &Function, name: &str) -> Option<String> {
    let mut found = Names { first: Some((name.to_ascii_lowercase(), None)), ..Names::default() };
    found.extend(f.params.iter().map(|p| p.name.clone()));
    block_locals(&f.body, &mut found, &mut HashSet::new(), &mut HashSet::new());
    found.first.and_then(|(_, written)| written)
}

/// Lowercase names; `first` keeps how one of them was written.
#[derive(Default)]
struct Names {
    all: HashSet<String>,
    first: Option<(String, Option<String>)>,
}

impl Names {
    fn insert(&mut self, name: &str) {
        let key = name.to_ascii_lowercase();
        if let Some((wanted, written @ None)) = &mut self.first {
            if *wanted == key {
                *written = Some(name.into());
            }
        }
        self.all.insert(key);
    }

    fn extend(&mut self, names: impl IntoIterator<Item = String>) {
        names.into_iter().for_each(|n| self.insert(&n));
    }
}

/// What a nested function does not share with the one around it: its parameters
/// and what it declares `local`, `static` or `global`. Lowercase.
pub(crate) fn own_names(f: &Function) -> HashSet<String> {
    own_names_of(&f.params, &f.body)
}

fn own_names_of(params: &[Param], body: &[Stmt]) -> HashSet<String> {
    let mut own = params.iter().map(|p| p.name.to_ascii_lowercase()).collect();
    block_locals(body, &mut Names::default(), &mut HashSet::new(), &mut own);
    own
}

fn block_locals(body: &[Stmt], locals: &mut Names, globals: &mut HashSet<String>, own: &mut HashSet<String>) {
    for stmt in body {
        stmt_locals(stmt, locals, globals, own);
    }
}

fn stmt_locals(stmt: &Stmt, locals: &mut Names, globals: &mut HashSet<String>, own: &mut HashSet<String>) {
    let mut exprs: Vec<&Expr> = Vec::new();
    match stmt {
        Stmt::Assign { target, value } => {
            if let AssignTarget::Var(name) = target {
                locals.insert(name);
            }
            exprs.push(value);
        }
        Stmt::Call { args, .. } => exprs.extend(args.iter()),
        Stmt::Expr(e) => exprs.push(e),
        Stmt::Block(b) | Stmt::Label(_, b) => block_locals(b, locals, globals, own),
        Stmt::LoopElse(looped, b) => {
            stmt_locals(looped, locals, globals, own);
            block_locals(b, locals, globals, own);
        }
        Stmt::If { cond, then_body, else_body } => {
            exprs.push(cond);
            block_locals(then_body, locals, globals, own);
            block_locals(else_body, locals, globals, own);
        }
        Stmt::While { cond, body } | Stmt::Until { cond, body } => {
            exprs.push(cond);
            block_locals(body, locals, globals, own);
        }
        Stmt::Loop { body, .. } | Stmt::LoopParse { body, .. } | Stmt::LoopFiles { body, .. }
        | Stmt::LoopRead { body, .. }
        | Stmt::LoopReg { body, .. } => {
            block_locals(body, locals, globals, own)
        }
        Stmt::GlobalDecl(decls) => {
            globals.extend(decls.iter().map(|(n, _)| n.to_ascii_lowercase()));
            own.extend(decls.iter().map(|(n, _)| n.to_ascii_lowercase()))
        }
        Stmt::StaticDecl(decls) | Stmt::LocalDecl(decls) => {
            locals.extend(decls.iter().map(|(n, _)| n.clone()));
            own.extend(decls.iter().map(|(n, _)| n.to_ascii_lowercase()))
        }
        Stmt::ForEach { vars, body, .. } => {
            locals.extend(vars.iter().cloned());
            block_locals(body, locals, globals, own);
        }
        Stmt::Try { body, catches, else_body, finally_body } => {
            block_locals(body, locals, globals, own);
            if let Some(e) = else_body {
                block_locals(e, locals, globals, own);
            }
            for c in catches {
                locals.extend(c.var.iter().cloned());
                block_locals(&c.body, locals, globals, own);
            }
            if let Some(f) = finally_body {
                block_locals(f, locals, globals, own);
            }
        }
        Stmt::Return(value) | Stmt::Throw(value) => exprs.extend(value),
        Stmt::Goto(e) => exprs.push(e),
        Stmt::Break(_) | Stmt::Continue(_) | Stmt::Line(_) | Stmt::Function(_) | Stmt::LoopRan => {}
    }
    // `SplitPath p, &name` and `(n := 1)` assign `name` and `n`.
    for e in exprs {
        let mut refs = Vec::new();
        expr_refs(e, &mut refs);
        locals.extend(refs);
    }
}

fn expr_refs(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Ref(name) => out.push(name.clone()),
        Expr::Call(_, args) => args.iter().for_each(|a| expr_refs(a, out)),
        Expr::MethodCall(obj, _, args) => {
            expr_refs(obj, out);
            args.iter().for_each(|a| expr_refs(a, out));
        }
        Expr::Binary(op, a, b) => {
            match &**a {
                Expr::Var(name) if op == ":=" => out.push(name.clone()),
                a => expr_refs(a, out),
            }
            expr_refs(b, out);
        }
        Expr::Index(a, b) | Expr::PropDyn(a, b) => {
            expr_refs(a, out);
            expr_refs(b, out);
        }
        Expr::Prop(a, _) | Expr::DynVar(a) | Expr::Unary(_, a) | Expr::Spread(a) => expr_refs(a, out),
        Expr::Ternary(a, b, c) => [a, b, c].into_iter().for_each(|e| expr_refs(e, out)),
        Expr::Object(fields) => fields.iter().for_each(|(_, v)| expr_refs(v, out)),
        // The body of a lambda assigns its own variables.
        _ => {}
    }
}

/// Every variable-like name an expression reads (lowercase, in order): plain
/// variables, `&refs`, called names (a local may hold a `Func`) and the
/// captures of nested closures.
fn expr_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Var(name) | Expr::Ref(name) => out.push(name.to_ascii_lowercase()),
        Expr::Call(name, args) => {
            out.push(name.to_ascii_lowercase());
            args.iter().for_each(|a| expr_names(a, out));
        }
        Expr::MethodCall(obj, _, args) => {
            expr_names(obj, out);
            args.iter().for_each(|a| expr_names(a, out));
        }
        Expr::Index(a, b) | Expr::PropDyn(a, b) | Expr::Binary(_, a, b) => {
            expr_names(a, out);
            expr_names(b, out);
        }
        Expr::Prop(a, _) | Expr::DynVar(a) | Expr::Unary(_, a) | Expr::Spread(a) => {
            expr_names(a, out)
        }
        Expr::Ternary(a, b, c) => {
            expr_names(a, out);
            expr_names(b, out);
            expr_names(c, out);
        }
        Expr::Object(fields) => fields.iter().for_each(|(_, v)| expr_names(v, out)),
        Expr::Closure { captures, .. } => out.extend(captures.iter().cloned()),
        Expr::Lambda { body, .. } => expr_names(body, out),
        Expr::Number(_) | Expr::Int(_) | Expr::Str(_) | Expr::Omitted => {}
    }
}

struct Parser {
    lines: Vec<String>,
    /// Original 1-based source line of each entry in `lines` (continuations
    /// merge several lines into one).
    orig: Vec<usize>,
    pos: usize,
    /// Items produced by one source line (stacked hotkey labels) that still
    /// have to be handed to the caller.
    pending: std::collections::VecDeque<Item>,
    /// `name:` just before a loop, and the names of the loops being parsed:
    /// `break name` becomes `break N`.
    label: Option<String>,
    /// Every label so far, in lower case.
    labels: HashSet<String>,
    loops: Vec<Option<String>>,
    /// The line being read, where an error is.
    reading: (usize, String),
    /// Whether this is the code of a function or a hotkey.
    inside: bool,
    /// `#Hotstring X`.
    runs_hotstrings: bool,
}

pub const NO_BRACE: &str = "Hotkey or hotstring is missing its opening brace.";

/// What follows `class` if the line defines one: with anything but a name after
/// it (`class := 1`), it is a variable.
fn class_header(line: &str) -> Option<&str> {
    strip_keyword(line, "class").filter(|rest| rest.trim_start().starts_with(|c: char| c.is_alphanumeric() || c == '_' || !c.is_ascii()))
}

/// Whether the line starts a hotkey or a hotstring.
fn is_hotkey(line: &str) -> bool {
    line.starts_with(':') && !line.starts_with(":=") && parse_hotstring(line).is_some()
        || find_double_colon(line).is_some_and(|at| !line[..at].trim().is_empty())
}

/// `If` for `} else if x`: the statement that waits for its body.
fn header_word(line: &str) -> String {
    let words: Vec<&str> = line.trim_start_matches('}').split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let word = match words.as_slice() {
        [first, second, ..] if first.eq_ignore_ascii_case("else") && ["if", "loop", "while", "for", "try"].iter().any(|w| second.eq_ignore_ascii_case(w)) => second,
        [first, ..] => first,
        [] => "",
    };
    word[..word.len().min(1)].to_ascii_uppercase() + &word[word.len().min(1)..].to_ascii_lowercase()
}

impl Parser {
    fn line_no(&self, pos: usize) -> usize {
        self.orig
            .get(pos)
            .or_else(|| self.orig.last())
            .copied()
            .unwrap_or(pos + 1)
    }
}

impl Parser {
    fn peek(&self) -> Option<String> {
        self.lines.get(self.pos).map(|s| s.trim().to_string())
    }

    fn advance(&mut self) -> Option<String> {
        let line = self.peek();
        if line.is_some() {
            self.pos += 1;
        }
        line
    }

    fn skip_trivia(&mut self) {
        while let Some(line) = self.peek() {
            if line.is_empty() || line.starts_with(';') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// Peek past blank lines/comments for a `{` (function body on next line).
    fn brace_on_next_line(&self) -> bool {
        let mut i = self.pos + 1;
        while let Some(line) = self.lines.get(i) {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') {
                i += 1;
                continue;
            }
            return line == "{";
        }
        false
    }

    fn next_item(&mut self) -> Result<Option<Item>, String> {
        if let Some(item) = self.pending.pop_front() {
            return Ok(Some(item));
        }
        self.skip_trivia();
        let Some(line) = self.peek() else {
            return Ok(None);
        };
        let line_no = self.line_no(self.pos);
        self.reading = self.reading_at(self.pos);

        // A `}` with no open block means the parser fell out of a block. It
        // must be an error: silently stopping here would drop every remaining
        // line of the script (N-01 in the WindowSpy report).
        if line.starts_with('}') {
            self.pos += 1;
            return Err("Unexpected \"}\"".into());
        }

        // Hotstring: `::btw::text` or `:*:btw::text`
        if line.starts_with(':') && !line.starts_with(":=") {
            if let Some((options, trigger, replacement)) = parse_hotstring(&line) {
                self.pos += 1;
                // `:X:t::Expr()` runs code; so does `::t::` with a block below
                // (AHK v2). Without this the block ran once at startup.
                let execute = self.runs_hotstrings != options.to_ascii_uppercase().contains('X') || options.to_ascii_uppercase().contains("X1");
                let block_follows = replacement.is_empty()
                    && self.peek().is_some_and(|next| next.trim_start().starts_with('{'));
                if replacement.is_empty() && !block_follows {
                    return self.labels(Item::Hotstring { options, trigger, replacement, line: line_no, body: None }, String::new());
                }
                let body = if execute || block_follows || replacement == "{" {
                    Some(self.code(|p| p.parse_body(&replacement))?)
                } else {
                    None
                };
                return Ok(Some(Item::Hotstring {
                    options,
                    trigger,
                    replacement: if body.is_some() { String::new() } else { replacement },
                    line: line_no,
                    body,
                }));
            }
        }

        // Hotkey: `<spec>::` with an inline body or a block.
        if let Some(sep) = find_double_colon(&line) {
            let spec = line[..sep].trim().to_string();
            if !spec.is_empty() {
                let rest = strip_line_comment(line[sep + 2..].trim()).trim().to_string();
                self.pos += 1;
                return self.labels(Item::Hotkey { spec, line: line_no, body: Vec::new() }, rest);
            }
        }

        // Class definition: `class Name [extends Base] {`.
        if let Some(rest) = class_header(&line) {
            self.pos += 1;
            return Ok(Some(Item::Class(self.parse_class(rest)?)));
        }

        // Function definition: `Name(params) {` or `Name(params)` + `{`.
        // A plain call statement such as `Foo(1, 2)` has no body brace, so it
        // must fall through to statement parsing instead of erroring.
        // The header is checked without its trailing comment: `B() { ; why`
        // is a perfectly valid AHK v2 function header.
        if let Some(func) = self.parse_function(&line, false)? {
            return Ok(Some(Item::Function(func)));
        }

        if line.starts_with('#') {
            self.pos += 1;
            // `#Hotstring X`: the replacement of those that follow is code.
            if let Some(rest) = line.get(..11).filter(|w| w.eq_ignore_ascii_case("#hotstring ")).map(|_| line[11..].trim().to_ascii_uppercase()) {
                if !rest.starts_with("ENDCHARS") && !rest.starts_with("NOMOUSE") && rest.contains('X') {
                    self.runs_hotstrings = !rest.contains("X0");
                }
            }
            return Ok(Some(Item::Directive {
                text: line,
                line: line_no,
            }));
        }

        Ok(self.parse_stmt()?.map(Item::Stmt))
    }

    /// The labels that share the code of the last one, and that code.
    ///     ~*Shift::
    ///     ~*Ctrl::suspend_timer()
    /// is two hotkeys running `suspend_timer()`.
    fn labels(&mut self, first: Item, mut text: String) -> Result<Option<Item>, String> {
        let from = self.reading.clone();
        let mut items = vec![first];
        let mut given = None;
        while text.is_empty() {
            self.skip_trivia();
            let Some(next) = self.peek() else { return self.no_brace() };
            if next.starts_with('{') {
                break;
            }
            let line = self.line_no(self.pos);
            if next.starts_with('#') {
                items.extend(self.next_item()?);
                continue;
            }
            if let Some((options, trigger, code)) = Some(&next).filter(|n| n.starts_with(':')).and_then(|n| parse_hotstring(n)) {
                let runs = self.runs_hotstrings != options.to_ascii_uppercase().contains('X') || options.to_ascii_uppercase().contains("X1");
                if !runs && !code.is_empty() && code != "{" {
                    self.reading = from;
                    return Err(NO_BRACE.into());
                }
                items.push(Item::Hotstring { options, trigger, replacement: String::new(), line, body: None });
                text = code;
            } else if let Some(at) = find_double_colon(&next).filter(|at| !next[..*at].trim().is_empty()) {
                items.push(Item::Hotkey { spec: next[..at].trim().to_string(), line, body: Vec::new() });
                text = strip_line_comment(next[at + 2..].trim()).trim().to_string();
            } else if let Some(func) = self.parse_function(&next, false)? {
                // A function written there is the one that they call.
                self.reading = (line, next.clone());
                let optional = |p: &Param| p.default.is_some() || p.variadic;
                match func.params.split_first() {
                    None => return Err(about("Missing a required parameter.", &next)),
                    Some((_, others)) if !others.iter().all(optional) => {
                        return Err(about("Only the first parameter of a hotkey function is permitted to be non-optional.", &next));
                    }
                    _ => {}
                }
                given = Some(vec![Stmt::Call { name: func.name.clone(), args: vec![Expr::Var("A_ThisHotkey".into())] }]);
                items.push(Item::Function(func));
                break;
            } else {
                return self.no_brace();
            }
            self.pos += 1;
        }
        let stacked = items.len() > 1;
        let last = self.reading_at(self.pos.saturating_sub(1));
        let code = match remap_text(&text) {
            _ if given.is_some() => given.unwrap_or_default(),
            Some(_) if stacked => {
                self.reading = last;
                return Err(NO_BRACE.into());
            }
            Some(target) => vec![Stmt::Call { name: "<remap>".into(), args: vec![Expr::Str(target)] }],
            None => {
                let mut code = self.code(|p| p.parse_body(&text))?;
                // A word can be a key, which who knows their names finds out.
                if !is_ident(&text) {
                    if matches!(code.as_slice(), [Stmt::Call { .. } | Stmt::Expr(_)]) {
                        code = vec![Stmt::Block(code)];
                    }
                } else if stacked {
                    code.insert(0, Stmt::Block(vec![Stmt::Line(last.0)]));
                }
                code
            }
        };
        for item in &mut items {
            match item {
                Item::Hotkey { body, .. } => *body = code.clone(),
                Item::Hotstring { body, .. } => *body = Some(code.clone()),
                _ => {}
            }
        }
        let first = items.remove(0);
        self.pending.extend(items);
        Ok(Some(first))
    }

    /// A hotkey or hotstring whose code does not begin with a `{`.
    fn no_brace<T>(&mut self) -> Result<T, String> {
        self.skip_trivia();
        self.reading = (self.line_no(self.pos), String::new());
        Err(NO_BRACE.into())
    }

    /// `Name(params) { ... }` or `Name(params) => expr`, with `line` not yet
    /// consumed. `None`, and nothing consumed, when it is something else.
    /// `member`: of a class, where the names of statements are free.
    fn parse_function(&mut self, line: &str, member: bool) -> Result<Option<Function>, String> {
        let line_no = self.line_no(self.pos);
        let header = strip_line_comment(line).trim_end();
        let arrow = split_arrow(header);
        let block_follows = header.ends_with('{') || self.brace_on_next_line();
        if arrow.is_none() && !block_follows {
            return Ok(None);
        }
        self.pos += 1;
        let Some((name, params)) = function_header(arrow.map_or(header, |(head, _)| head), member)? else {
            self.pos -= 1;
            return Ok(None);
        };
        let body = if let Some((_, value)) = arrow {
            arrow_body(value, line_no)?
        } else {
            if !header.ends_with('{') {
                self.skip_trivia();
                self.pos += 1; // the `{`
            }
            self.code(Self::parse_block)?
        };
        Ok(Some(Function {
                is_static: false,
            name,
            params,
            body,
            line: line_no,
        }))
    }

    /// `Name => expr` or `Name {` + `get`/`set` lines + `}` inside a class.
    fn parse_property(&mut self, text: &str) -> Result<Option<Vec<Function>>, String> {
        let text = strip_line_comment(text).trim();
        let line = self.line_no(self.pos);
        // `Name` or `Name[params]`.
        let split = |head: &str| -> Result<Option<(String, Vec<Param>)>, String> {
            let head = head.trim();
            match head.strip_suffix(']').and_then(|h| h.split_once('[')) {
                Some((name, params)) => function_header(&format!("{}({params})", name.trim()), true),
                None => Ok(is_ident(head).then(|| (head.to_string(), Vec::new()))),
            }
        };
        let head = match text.split_once("=>") {
            Some((head, _)) => head,
            None => match text.strip_suffix('{') {
                Some(head) => head,
                None if text.contains([' ', '\t']) && !text.ends_with(']') || !self.brace_on_next_line() => return Ok(None),
                None => {
                    self.pos += 1;
                    self.skip_trivia();
                    text
                }
            },
        };
        let Some((name, params)) = split(head)? else {
            return Ok(None);
        };
        let accessor = |prop: &str, kind: &str, line: usize, body: Vec<Stmt>| {
            let value = Param { name: "value".into(), default: None, variadic: false, byref: false };
            Function {
                is_static: false,
                name: format!("{prop}.{kind}"),
                params: (kind == "set").then_some(value).into_iter().chain(params.iter().cloned()).collect(),
                body,
                line,
            }
        };
        let name = name.as_str();
        if head.trim().ends_with(']') && params.is_empty() {
            return Err(about("Empty [] not permitted.", text));
        }
        if let Some((_, value)) = text.split_once("=>") {
            self.pos += 1;
            return Ok(Some(vec![accessor(name, "Get", line, arrow_body(value, line)?)]));
        }
        self.pos += 1;
        let mut funcs = Vec::new();
        loop {
            self.skip_trivia();
            let Some(row) = self.peek() else {
                return Err(format!("property `{name}` is missing its closing `}}`"));
            };
            let row = strip_line_comment(&row).trim().to_string();
            let line = self.line_no(self.pos);
            self.reading = self.reading_at(self.pos);
            self.pos += 1;
            if row == "}" {
                return Ok(Some(funcs));
            }
            let kind = if strip_keyword(&row, "get").is_some() { "get" } else { "set" };
            let rest = strip_keyword(&row, kind)
                .ok_or_else(|| about("Not a valid property getter/setter.", &row))?
                .trim();
            let body = if let Some(value) = rest.strip_prefix("=>") {
                arrow_body(value, line)?
            } else if rest == "{" {
                self.code(Self::parse_block)?
            } else {
                return Err(about("Not a valid property getter/setter.", &row));
            };
            funcs.push(accessor(name, kind, line, body));
        }
    }

    /// What `read` reads is the code of a function.
    fn code<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let before = std::mem::replace(&mut self.inside, true);
        let read = read(self);
        self.inside = before;
        read
    }

    /// Parse statements until the closing `}` (consumed).
    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        let opened = self.reading_at(self.pos.saturating_sub(1));
        let mut out = Vec::new();
        loop {
            self.skip_trivia();
            let Some(line) = self.peek() else {
                let header = strip_line_comment(&opened.1).trim().to_string();
                self.reading = opened;
                return Err(if out.is_empty() && header != "{" { about("Missing \"}\"", &header) } else { "Missing \"}\"".into() });
            };
            if let Some(rest) = line.strip_prefix('}') {
                let rest = rest.trim().to_string();
                if rest.is_empty() || rest.starts_with(';') {
                    self.pos += 1;
                } else {
                    // `} else {`, `} catch as e {`, `} finally {` continue on
                    // the next parse step, at the `}` line.
                    self.lines[self.pos] = rest;
                }
                return Ok(out);
            }
            let line_no = self.line_no(self.pos);
            if let Some(stmt) = self.parse_stmt()? {
                out.push(Stmt::Line(line_no));
                out.push(stmt);
            }
        }
    }

    /// Hotkeys, hotstrings, classes and directives written in a block outside
    /// of the functions are as those outside of it. Whether `line` is one.
    fn top_only(&mut self, line: &str) -> Result<bool, String> {
        let class = class_header(line).is_some();
        if !class && !line.starts_with('#') && !is_hotkey(line) {
            return Ok(false);
        }
        self.reading = self.reading_at(self.pos);
        if self.inside {
            return Err(match line.get(..6) {
                _ if class => about("Functions cannot contain classes.", line),
                Some(w) if w.eq_ignore_ascii_case("#hotif") => "Invalid usage.".into(),
                _ if line.starts_with('#') => return Ok(false),
                _ => about("Hotkeys/hotstrings are not allowed inside functions or classes.", line),
            });
        }
        let mut before = std::mem::take(&mut self.pending);
        let item = self.next_item()?;
        before.extend(item);
        before.append(&mut self.pending);
        self.pending = before;
        Ok(true)
    }

    /// Body of a control statement or hotkey: inline, block or next statement.
    fn parse_body(&mut self, rest: &str) -> Result<Vec<Stmt>, String> {
        let rest = rest.trim();
        if rest == "{" {
            return self.parse_block();
        }
        if rest.is_empty() {
            let header = self.reading_at(self.pos.saturating_sub(1));
            // What is no statement does not count as the body.
            let mut before = Vec::new();
            loop {
                self.skip_trivia();
                let Some(line) = self.peek() else {
                    self.reading = header.clone();
                    return Err(format!("Unexpected \"{}\"", header_word(&header.1)));
                };
                self.reading = self.reading_at(self.pos);
                if line == "{" {
                    self.pos += 1;
                    before.extend(self.parse_block()?);
                    return Ok(before);
                }
                if line.starts_with('}') {
                    return Err("Unexpected \"}\"".into());
                }
                let class = class_header(&line).is_some();
                let text = line.starts_with(':') && parse_hotstring(&line).is_some_and(|(o, _, text)| !text.is_empty() && text != "{" && !o.to_ascii_uppercase().contains('X'));
                if !self.inside && is_hotkey(&line) && !text {
                    return Err("Unexpected function".into());
                }
                if self.top_only(&line)? {
                    if class {
                        return Ok(before);
                    }
                    continue;
                }
                let bare = ["global", "local", "static"].iter().find_map(|w| strip_keyword(&line, w)).is_some_and(|names| !names.contains('=') && !names.contains('('));
                if !bare {
                    break;
                }
                before.extend(self.parse_stmt()?);
            }
            let line = self.line_no(self.pos);
            let at = self.reading_at(self.pos);
            let mut body = match self.parse_stmt()? {
                Some(Stmt::Function(_)) => {
                    self.reading = at;
                    return Err("Unexpected function".into());
                }
                // The label is of the statement after it, which is the body.
                Some(Stmt::Label(name, more)) if more.is_empty() => {
                    let mut body = vec![Stmt::Line(line), Stmt::Label(name, more)];
                    body.extend(self.parse_body("")?);
                    body
                }
                Some(s) => vec![Stmt::Line(line), s],
                None => Vec::new(),
            };
            body.splice(0..0, before);
            return Ok(body);
        }
        // Any statement that ends there may go on the line of a hotkey.
        let next = self.pos;
        self.pos -= 1;
        self.lines[self.pos] = rest.to_string();
        let body = self.parse_stmt()?.into_iter().collect();
        if self.pos != next {
            return Err("Unexpected \"}\"".into());
        }
        Ok(body)
    }

    /// Body of a control statement when `split_brace` found a `{`:
    /// `None` → no brace (single statement on the next line), `Some("")` →
    /// the block opens at end of line, `Some(rest)` → the block opens and has
    /// content **on the same line**.
    fn parse_braced_body(&mut self, brace: Option<String>) -> Result<Vec<Stmt>, String> {
        match brace {
            None => self.parse_body(""),
            Some(inline) if inline.is_empty() => self.parse_block(),
            Some(inline) => self.parse_inline_block(&inline),
        }
    }

    /// The `2` of `break 2`, or how far out the loop `name` of `break name` is;
    /// nothing means the innermost loop.
    fn loop_levels(&self, rest: &str) -> Option<u32> {
        let rest = rest.trim();
        if rest.is_empty() {
            return Some(1);
        }
        let named = |l: &Option<String>| l.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(rest));
        match rest.parse() {
            Ok(n) => Some(n).filter(|n| *n > 0),
            Err(_) => self.loops.iter().rev().position(named).map(|i| i as u32 + 1),
        }
    }

    /// Body of a loop, with the `Until cond` that may follow it.
    fn parse_loop_body(&mut self, brace: Option<String>) -> Result<Vec<Stmt>, String> {
        let label = self.label.take();
        self.loops.push(label);
        let body = self.parse_braced_body(brace)?;
        self.loops.pop();
        self.skip_trivia();
        self.reading = self.reading_at(self.pos);
        let cond = self.peek().and_then(|line| {
            strip_keyword(&line, "until")
                .filter(|rest| !rest.trim_start().starts_with(":="))
                .map(str::to_string)
        });
        let Some(cond) = cond else {
            return Ok(body);
        };
        let mut body = body;
        body.push(Stmt::Line(self.line_no(self.pos)));
        self.pos += 1;
        Ok(vec![Stmt::Until { body, cond: parse_expr_str(&cond)? }])
    }

    /// `if (x) { a := 1 }` — the block opened on the line that was already
    /// consumed, so its content is not in the line stream yet. Splice the
    /// inline text back as real lines (plus the synthetic `}`) and let
    /// `parse_block` do the work: nesting, `} else {`, `} catch {` and error
    /// messages stay identical to the multi-line form.
    fn parse_inline_block(&mut self, inline: &str) -> Result<Vec<Stmt>, String> {
        let at = self.pos.saturating_sub(1);
        let mut lines: Vec<String> = Vec::new();
        match find_closing_brace(inline) {
            Some(i) => {
                let body = &inline[..i];
                let after = inline[i + 1..].trim();
                for part in split_top_level_commas(body) {
                    let part = part.trim();
                    if !part.is_empty() {
                        lines.push(part.to_string());
                    }
                }
                lines.push("}".to_string());
                if !after.is_empty() {
                    lines.push(after.to_string());
                }
            }
            // `if (x) { a := 1` … `}` on a later line.
            None => {
                if !inline.trim().is_empty() {
                    lines.push(inline.trim().to_string());
                }
            }
        }
        self.lines.splice(at..at + 1, lines.clone());
        let line_no = self.line_no(at);
        self.orig.splice(at..at + 1, std::iter::repeat(line_no).take(lines.len()));
        self.pos = at;
        self.parse_block()
    }

    fn parse_stmt(&mut self) -> Result<Option<Stmt>, String> {
        let mut stmt = self.parse_one()?;
        let body = match &mut stmt {
            Some(
                Stmt::While { body, .. } | Stmt::Loop { body, .. } | Stmt::ForEach { body, .. } | Stmt::LoopParse { body, .. }
                | Stmt::LoopFiles { body, .. } | Stmt::LoopReg { body, .. } | Stmt::LoopRead { body, .. },
            ) => body,
            _ => return Ok(stmt),
        };
        let Some(otherwise) = self.parse_else()? else { return Ok(stmt) };
        match body.first_mut() {
            Some(Stmt::Until { body, .. }) => body.insert(0, Stmt::LoopRan),
            _ => body.insert(0, Stmt::LoopRan),
        }
        Ok(stmt.map(|s| Stmt::LoopElse(Box::new(s), otherwise)))
    }

    /// The line at `pos`, which is where an error from here on is.
    fn reading_at(&self, pos: usize) -> (usize, String) {
        (self.line_no(pos), self.lines.get(pos).cloned().unwrap_or_default())
    }

    fn parse_one(&mut self) -> Result<Option<Stmt>, String> {
        self.skip_trivia();
        let Some(line) = self.peek() else {
            return Ok(None);
        };
        self.reading = self.reading_at(self.pos);
        if line.starts_with('}') {
            return Ok(None);
        }
        if self.top_only(&line)? {
            return self.parse_one();
        }
        if strip_keyword(&line, "case").is_some_and(|text| find_case_colon(text).is_none() && !text.trim_start().starts_with(":=")) {
            return Err(about("Missing \":\"", strip_line_comment(&line).trim()));
        }
        if let Some(func) = self.parse_function(&line, false)? {
            return Ok(Some(Stmt::Function(func)));
        }
        if let Some(rest) = strip_keyword(&line, "static") {
            if let Some(func) = self.parse_function(rest.trim_start(), false)? {
                if !self.inside {
                    return Err(about("Invalid function declaration.", &line));
                }
                return Ok(Some(Stmt::Function(Function { is_static: true, ..func })));
            }
        }
        self.pos += 1;
        // `return  ; why`, `break  ; why`: the rest of a keyword must be empty.
        let line = strip_line_comment(&line).trim_end().to_string();

        if let Some(rest) = line.strip_prefix('{') {
            // `{ x := 1`: the brace opens a block and the code goes on.
            if !rest.trim().is_empty() {
                self.pos -= 1;
                self.lines[self.pos] = rest.trim().to_string();
            }
            return Ok(Some(Stmt::Block(self.parse_block()?)));
        }
        if let Some(name) = line.strip_suffix(':').filter(|n| is_label(n)) {
            self.skip_trivia();
            self.labels.insert(name.to_ascii_lowercase());
            let next = self.peek().unwrap_or_default();
            let mut body = Vec::new();
            if ["loop", "while", "for"].iter().any(|kw| strip_keyword(&next, kw).is_some()) {
                self.label = Some(name.to_string());
                body.push(Stmt::Line(self.line_no(self.pos)));
                body.extend(self.parse_stmt()?);
            }
            return Ok(Some(Stmt::Label(name.to_string(), body)));
        }
        for word in ["global", "local", "static", "if", "while", "loop", "for", "return", "throw", "try", "switch", "break", "continue", "goto", "else", "catch", "finally", "until", "case"] {
            if strip_keyword(&line, word).is_some_and(|r| r.trim_start().starts_with(":=")) {
                return Err(format!("The following reserved word must not be used as a variable name:\n\"{word}\""));
            }
        }
        let call = line.get(..5).filter(|w| w.eq_ignore_ascii_case("goto(")).map(|_| &line[4..]);
        if let Some(rest) = call.or_else(|| strip_keyword(&line, "goto")) {
            return parse_goto(rest.trim()).map(Some).map_err(|e| e.replace(": Goto", &format!(": {}", &line[..4])));
        }

        for word in ["If", "While", "Return", "Throw"] {
            if strip_keyword(&line, word).is_some_and(|r| split_top_level_commas(r).len() > 1) {
                return Err(about(&format!("\"{word}\" accepts at most 1 parameter."), &line));
            }
            if matches!(word, "If" | "While") && strip_keyword(&line, word).is_some_and(|r| r.trim().is_empty()) {
                return Err(about(&format!("\"{word}\" requires at least 1 parameter."), &line));
            }
        }
        if let Some(rest) = strip_keyword(&line, "if") {
            return self.parse_if(rest).map(Some);
        }
        if let Some(rest) = strip_keyword(&line, "switch") {
            return self.parse_switch(rest).map(Some);
        }
        if let Some(rest) = strip_keyword(&line, "while") {
            let (cond_text, brace) = split_brace(rest)?;
            let cond = parse_expr_str(&cond_text)?;
            let body = self.parse_loop_body(brace)?;
            return Ok(Some(Stmt::While { cond, body }));
        }
        if let Some(rest) = strip_keyword(&line, "loop") {
            let (head, brace) = split_brace(rest)?;
            let head = head.trim().to_string();
            // `Loop Parse "a,b,c", ","` walks the fields of a string. AHK v2
            // also accepts a comma after the sub-command: `Loop Parse, s`.
            let sub = |kw: &str| {
                strip_keyword(&head, kw).filter(|after| !after.trim().is_empty()).or_else(|| {
                    head.get(..kw.len() + 1)
                        .filter(|h| {
                            h.ends_with(',')
                                && h.get(..kw.len()).is_some_and(|k| k.eq_ignore_ascii_case(kw))
                        })
                        .map(|_| &head[kw.len()..])
                })
            };
            if let Some(after) = sub("files") {
                let after = after.trim_start_matches(',').trim();
                let parts = split_top_level(after);
                let pattern = parts
                    .first()
                    .map(|p| p.trim())
                    .filter(|p| !p.is_empty())
                    .ok_or("`Loop Files` needs a file pattern")?;
                let pattern = parse_expr_str(pattern)?;
                let mode = parts.get(1).map(|p| parse_expr_str(p)).transpose()?;
                let body = self.parse_loop_body(brace)?;
                return Ok(Some(Stmt::LoopFiles { pattern, mode, body }));
            }
            if let Some(after) = sub("reg") {
                let after = after.trim_start_matches(',').trim();
                let parts = split_top_level(after);
                let key = parts
                    .first()
                    .map(|p| p.trim())
                    .filter(|p| !p.is_empty())
                    .ok_or("`Loop Reg` needs a key name")?;
                let key = parse_expr_str(key)?;
                let mode = parts.get(1).map(|p| parse_expr_str(p)).transpose()?;
                let body = self.parse_loop_body(brace)?;
                return Ok(Some(Stmt::LoopReg { key, mode, body }));
            }
            if let Some(after) = sub("read") {
                let after = after.trim_start_matches(',').trim();
                let parts = split_top_level(after);
                let input = parts
                    .first()
                    .map(|p| p.trim())
                    .filter(|p| !p.is_empty())
                    .ok_or("`Loop Read` needs a file name")?;
                let input = parse_expr_str(input)?;
                let output = parts.get(1).map(|p| parse_expr_str(p)).transpose()?;
                let body = self.parse_loop_body(brace)?;
                return Ok(Some(Stmt::LoopRead { input, output, body }));
            }
            let parse_head = sub("parse");
            if let Some(after) = parse_head {
                let after = after.trim_start_matches(',').trim();
                let parts = split_top_level(after);
                let input = parts
                    .first()
                    .map(|p| p.trim())
                    .filter(|p| !p.is_empty())
                    .ok_or("`Loop Parse` needs a string")?;
                let input = parse_expr_str(input)?;
                let delims = parts.get(1).map(|p| parse_expr_str(p)).transpose()?;
                let omit = parts.get(2).map(|p| parse_expr_str(p)).transpose()?;
                let body = self.parse_loop_body(brace)?;
                return Ok(Some(Stmt::LoopParse {
                    input,
                    delims,
                    omit,
                    body,
                }));
            }
            if split_top_level_commas(&head).len() > 1 {
                return Err(about("Invalid loop type.", &line));
            }
            let count = if head.is_empty() {
                None
            } else {
                Some(parse_expr_str(&head)?)
            };
            let body = self.parse_loop_body(brace)?;
            return Ok(Some(Stmt::Loop { count, body }));
        }
        let declares = |w: &str| strip_keyword(&line, w).is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_alphabetic() || c == '_'));
        let bare = line.eq_ignore_ascii_case("local") || line.eq_ignore_ascii_case("static") && !self.inside;
        if bare || !self.inside && (declares("static") || declares("local")) {
            return Err(about("Unexpected declaration.", &line));
        }
        if let Some(rest) = strip_keyword(&line, "global") {
            return Ok(Some(Stmt::GlobalDecl(parse_decls(rest)?)));
        }
        if let Some(rest) = strip_keyword(&line, "static") {
            return Ok(Some(Stmt::StaticDecl(parse_decls(rest)?)));
        }
        if let Some(rest) = strip_keyword(&line, "local")
            .filter(|r| r.trim_start().starts_with(|c: char| c.is_alphabetic() || c == '_'))
        {
            return Ok(Some(Stmt::LocalDecl(parse_decls(rest)?)));
        }
        if let Some(rest) = strip_keyword(&line, "for") {
            let (head, brace) = split_brace(rest)?;
            let (vars, iterable) = parse_for_header(&head)?;
            let body = self.parse_loop_body(brace)?;
            return Ok(Some(Stmt::ForEach {
                vars,
                iterable,
                body,
            }));
        }
        if let Some(rest) = strip_keyword(&line, "return") {
            let rest = rest.trim();
            if !self.inside && !rest.is_empty() && !rest.starts_with(":=") {
                return Err("Return's parameter should be blank except inside a function.".into());
            }
            let value = if rest.is_empty() {
                None
            } else {
                Some(parse_result(rest, true)?)
            };
            return Ok(Some(Stmt::Return(value)));
        }
        if let Some(rest) = strip_keyword(&line, "throw") {
            let rest = rest.trim();
            let value = if rest.is_empty() {
                None
            } else {
                Some(parse_expr_str(rest)?)
            };
            return Ok(Some(Stmt::Throw(value)));
        }
        if let Some(rest) = strip_keyword(&line, "try") {
            return self.parse_try(rest).map(Some);
        }
        if let Some(levels) = strip_keyword(&line, "break").and_then(|r| self.loop_levels(r)) {
            return Ok(Some(Stmt::Break(levels)));
        }
        if let Some(levels) = strip_keyword(&line, "continue").and_then(|r| self.loop_levels(r)) {
            return Ok(Some(Stmt::Continue(levels)));
        }
        for word in ["break", "continue"] {
            let Some(name) = strip_keyword(&line, word).map(str::trim) else { continue };
            if self.loops.is_empty() && !name.starts_with([':', '=', '.', '(']) {
                return Err("Break/Continue must be enclosed by a Loop.".into());
            }
            if !name.starts_with([':', '=', '.', '(']) {
                return Err(match self.labels.contains(&name.to_ascii_lowercase()) {
                    true => "Parameter #1 invalid.".into(),
                    false => format!("Label not found in current scope.\n  Specifically: {name}"),
                });
            }
        }
        if strip_keyword(&line, "else").is_some() {
            return Err("Unexpected \"Else\"".into());
        }
        for word in ["Catch", "Finally", "Case", "Until"] {
            if strip_keyword(&line, word).is_some_and(|r| !r.trim_start().starts_with([':', '=', '.'])) {
                return Err(format!("Unexpected \"{word}\""));
            }
        }

        // `t1 := WinGetTitle(), t2 := WinGetClass()` — AHK v2 allows several
        // assignments on one line separated by commas. Only when a top-level
        // `:=` is present, so `MsgBox "a", "b"` keeps its command syntax.
        if has_top_level_assign(&line) {
            if let Some(body) = parse_comma_statements(&line) {
                return Ok(Some(Stmt::Block(body.map_err(|e| explain(&line, "", e))?)));
            }
        }

        Ok(Some(parse_simple(&line)?))
    }

    /// `switch [valor[, CaseSense]] { case a, b: … default: … }` (AHK v2).
    /// Se desazucara: el valor va a una variable temporal (se evalúa una vez)
    /// y cada `case` es un `if`/`else if` con `==` (o `=` si `CaseSense` es
    /// falso). Sin valor, cada `case` es una condición. Sin fallthrough, y un
    /// `break` dentro sigue saliendo del bucle que envuelve al `switch`.
    fn parse_switch(&mut self, rest: &str) -> Result<Stmt, String> {
        let (head, brace) = split_brace(rest)?;
        // Without braces AHK never runs the statement: no `case` leads to it.
        let mut braces = true;
        match brace.as_deref() {
            Some(inline) if !inline.is_empty() && !inline.starts_with(';') => {
                return Err("`switch {`: put the first `case` on its own line".into())
            }
            Some(_) => {}
            None => {
                self.skip_trivia();
                if self.peek().as_deref() == Some("{") {
                    self.pos += 1;
                } else {
                    self.parse_body("")?;
                    braces = false;
                }
            }
        }
        let parts = split_top_level(&head);
        if parts.len() > 2 {
            return Err(about("\"Switch\" accepts at most 2 parameters.", strip_line_comment(&self.reading.1).trim().trim_end_matches('{').trim()));
        }
        let value = parts
            .first()
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .map(parse_expr_str)
            .transpose()?;
        let case_sense = !parts.get(1).map_or(false, |p| {
            matches!(p.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off")
        });
        let tmp = format!("__ark_switch_{}", self.pos);
        let switched = self.reading.0;

        // (valores, cuerpo); valores vacío = `default`.
        let mut cases: Vec<(Vec<Expr>, Vec<Stmt>)> = Vec::new();
        let mut lines = Vec::new();
        let opened = self.reading_at(self.pos - 1);
        while braces {
            self.skip_trivia();
            let Some(line) = self.peek() else {
                self.reading = opened;
                return Err("Missing \"}\"".into());
            };
            self.reading = self.reading_at(self.pos);
            if let Some(after) = line.strip_prefix('}') {
                let after = after.trim().to_string();
                if after.is_empty() || after.starts_with(';') {
                    self.pos += 1;
                } else {
                    self.lines[self.pos] = after;
                }
                break;
            }
            let label = if let Some(r) = strip_keyword(&line, "case") {
                Some((false, r.to_string()))
            } else if line.get(..7).map_or(false, |h| h.eq_ignore_ascii_case("default"))
                && line[7..].trim_start().starts_with(':')
            {
                Some((true, line[7..].to_string()))
            } else {
                None
            };
            if let Some((is_default, text)) = label {
                let colon = find_case_colon(&text)
                    .ok_or_else(|| about("Missing \":\"", &line))?;
                let values = if is_default {
                    Vec::new()
                } else {
                    let list = &text[..colon];
                    let vals = split_top_level(list)
                        .iter()
                        .map(|v| parse_expr_str(v.trim()))
                        .collect::<Result<Vec<_>, _>>()?;
                    if vals.is_empty() {
                        return no_action(&line);
                    }
                    vals
                };
                cases.push((values, Vec::new()));
                lines.push(self.line_no(self.pos));
                let after = text[colon + 1..].trim().to_string();
                if after.is_empty() || after.starts_with(';') {
                    self.pos += 1;
                } else {
                    // `case 1: x := 1` — el resto de la línea es una sentencia.
                    self.lines[self.pos] = after;
                }
                continue;
            }
            let Some(current) = cases.last_mut() else {
                return Err("Expected Case/Default.".into());
            };
            if let Some(stmt) = self.parse_stmt()? {
                current.1.push(stmt);
            }
        }

        let op = if case_sense { "==" } else { "=" };
        let cond_for = |vals: &[Expr]| -> Expr {
            let one = |v: &Expr| match &value {
                Some(_) => Expr::Binary(
                    op.into(),
                    Box::new(Expr::Var(tmp.clone())),
                    Box::new(v.clone()),
                ),
                None => v.clone(),
            };
            vals.iter()
                .skip(1)
                .fold(one(&vals[0]), |acc, v| Expr::Binary("||".into(), Box::new(acc), Box::new(one(v))))
        };
        let default_body = cases
            .iter()
            .find(|(v, _)| v.is_empty())
            .map(|(_, b)| b.clone())
            .unwrap_or_default();
        let mut chain = default_body;
        for ((vals, body), line) in cases.into_iter().zip(lines).rev().filter(|((v, _), _)| !v.is_empty()) {
            let case = Stmt::If {
                cond: cond_for(&vals),
                then_body: body,
                else_body: chain,
            };
            chain = vec![Stmt::Line(line), case];
        }
        let mut out = vec![Stmt::Line(switched)];
        if let Some(v) = value {
            out.push(Stmt::Assign {
                target: AssignTarget::Var(tmp),
                value: v,
            });
        }
        out.extend(chain);
        Ok(Stmt::Block(out))
    }

    fn parse_if(&mut self, rest: &str) -> Result<Stmt, String> {
        let (cond_text, brace) = split_brace(rest)?;
        let cond = parse_expr_str(&cond_text)?;
        let then_body = self.parse_braced_body(brace)?;

        let else_body = self.parse_else()?.unwrap_or_default();

        Ok(Stmt::If {
            cond,
            then_body,
            else_body,
        })
    }

    fn parse_else(&mut self) -> Result<Option<Vec<Stmt>>, String> {
        self.skip_trivia();
        if !self.peek().is_some_and(|line| strip_keyword(&line, "else").is_some()) {
            return Ok(None);
        }
        let line = self.advance().unwrap();
        let rest = line[4..].trim().to_string();
        if let Some(inner) = strip_keyword(&rest, "if") {
            let line = Stmt::Line(self.line_no(self.pos - 1));
            return Ok(Some(vec![line, self.parse_if(inner)?]));
        }
        self.parse_rest(&rest).map(Some)
    }

    /// What follows `else` or `finally`: a block, any statement in the same
    /// line or, if there is nothing, the next one.
    fn parse_rest(&mut self, rest: &str) -> Result<Vec<Stmt>, String> {
        let rest = strip_line_comment(rest).trim();
        if rest.is_empty() || rest.starts_with('{') {
            let (_, brace) = open_brace(rest)?;
            return if brace.is_some() { self.parse_braced_body(brace) } else { self.parse_body("") };
        }
        self.pos -= 1;
        self.lines[self.pos] = rest.to_string();
        let line = Stmt::Line(self.line_no(self.pos));
        Ok(std::iter::once(line).chain(self.parse_stmt()?).collect())
    }

    /// AHK v2 protects either a block or a **single statement**:
    /// `try Foo()`, `try if (x) { ... }`, `try` + statement on the next line,
    /// or `try { ... }`. A `try` without `catch`/`finally` is legal: it
    /// suppresses runtime errors (see `Stmt::Try` in the interpreter).
    fn parse_try(&mut self, rest: &str) -> Result<Stmt, String> {
        let (head, brace) = open_brace(rest)?;
        let body = if head.trim().is_empty() {
            if brace.is_some() {
                self.parse_braced_body(brace)?
            } else {
                // A bare `try` may be followed by a block/statement, but a
                // `catch`/`finally` on the next line must not be eaten as body.
                self.skip_trivia();
                let clause_next = self
                    .peek()
                    .map(|l| {
                        strip_keyword(&l, "catch").is_some()
                            || strip_keyword(&l, "finally").is_some()
                    })
                    .unwrap_or(false);
                if clause_next {
                    return self.parse_one().map(|_| Stmt::Block(Vec::new()));
                }
                self.parse_body("")?
            }
        } else {
            // Re-inject the protected statement in place of the `try` line and
            // let the normal statement parser handle it. Replacing instead of
            // inserting keeps source line numbers stable for diagnostics, and
            // supports control statements (`try if ... {`), not only calls.
            let injected = match &brace {
                Some(inline) if inline.is_empty() => format!("{} {{", head.trim()),
                // Keep the inline body: `try { x := 1 } catch …` must survive
                // the round trip through the statement parser.
                Some(inline) => format!("{} {{ {}", head.trim(), inline),
                None => head.trim().to_string(),
            };
            self.lines[self.pos - 1] = injected;
            self.pos -= 1;
            match self.parse_stmt()? {
                Some(stmt) => vec![stmt],
                None => Vec::new(),
            }
        };

        let mut catches = Vec::new();
        let mut finally_body = None;

        loop {
            self.skip_trivia();
            let Some(line) = self.peek() else { break };
            let Some(rest) = strip_keyword(&line, "catch") else {
                break;
            };
            let rest = rest.to_string();
            self.reading = self.reading_at(self.pos);
            self.pos += 1;
            let (head, brace) = split_brace(&rest)?;
            let (class, var) = parse_catch_head(&head)?;
            let mut body = vec![Stmt::Line(self.reading.0)];
            body.extend(self.parse_braced_body(brace)?);
            catches.push(Catch { class, var, body });
        }

        // Only after a `catch`: in `if x` / `try F()` / `else`, the `else`
        // stays with the `if`.
        let mut else_body = None;
        self.skip_trivia();
        if let Some(line) = self.peek().filter(|_| !catches.is_empty()) {
            if let Some(rest) = strip_keyword(&line, "else") {
                self.reading = self.reading_at(self.pos);
                self.pos += 1;
                else_body = Some(self.parse_rest(rest)?);
            }
        }

        self.skip_trivia();
        if let Some(line) = self.peek() {
            if let Some(rest) = strip_keyword(&line, "finally") {
                let rest = rest.to_string();
                self.pos += 1;
                finally_body = Some(self.parse_rest(&rest)?);
            }
        }

        Ok(Stmt::Try {
            body,
            catches,
            else_body,
            finally_body,
        })
    }

    /// `class Name [extends Base] [{] ... [}]`; the header line is consumed.
    fn parse_class(&mut self, rest: &str) -> Result<ClassDef, String> {
        let line = self.line_no(self.pos - 1);
        let (head, brace) = split_brace(rest)?;
        let (name, base) = parse_class_header(&head)?;
        match brace {
            None => {
                self.skip_trivia();
                if self.peek().as_deref() != Some("{") {
                    return Err(about("Missing \"{\"", &format!("class {}", rest.trim())));
                }
                self.pos += 1;
            }
            // `class X { a := 1 }`: splice the body back into the line stream
            // so the loop below sees the same shape as the multi-line form.
            Some(inline) if !inline.is_empty() => {
                let at = self.pos.saturating_sub(1);
                let mut lines: Vec<String> = Vec::new();
                match find_closing_brace(&inline) {
                    Some(i) => {
                        let body = inline[..i].trim();
                        if !body.is_empty() {
                            lines.push(body.to_string());
                        }
                        lines.push("}".to_string());
                    }
                    None => lines.push(inline.clone()),
                }
                self.lines.splice(at..at + 1, lines);
                self.pos = at;
            }
            Some(_) => {}
        }

        let mut fields = Vec::new();
        let mut methods = Vec::new();
        let opened = self.reading_at(self.pos - 1);
        loop {
            self.skip_trivia();
            let Some(line) = self.peek() else {
                self.reading = opened;
                return Err("Missing \"}\"".into());
            };
            self.reading = self.reading_at(self.pos);
            if let Some(tail) = line.strip_prefix('}') {
                let tail = tail.trim();
                if tail.is_empty() || tail.starts_with(';') {
                    self.pos += 1;
                } else {
                    self.lines[self.pos] = tail.to_string();
                }
                break;
            }

            // `class B { }` inside `A` is the class `A.B`.
            if let Some(rest) = class_header(&line) {
                self.pos += 1;
                let first = self.pending.len();
                let mut inner = self.parse_class(rest)?;
                inner.name = format!("{name}.{}", inner.name);
                for item in self.pending.iter_mut().skip(first) {
                    if let Item::Class(c) = item {
                        c.name = format!("{name}.{}", c.name);
                    }
                }
                self.pending.push_back(Item::Class(inner));
                continue;
            }

            let mut text = line.clone();
            let is_static = match strip_keyword(&text, "static") {
                Some(rest) => {
                    text = rest.trim().to_string();
                    true
                }
                None => false,
            };
            if strip_line_comment(&text).trim().is_empty() || is_static && text.is_empty() {
                return no_action(strip_line_comment(&line).trim());
            }

            if let Some(func) = self.parse_function(&text, true)? {
                methods.push(Method { func, is_static });
                continue;
            }
            // Properties become `Prop.get` / `Prop.set` methods (the runtime
            // calls them on `obj.Prop` and `obj.Prop := v`).
            if let Some(funcs) = self.parse_property(&text)? {
                methods.extend(funcs.into_iter().map(|func| Method { func, is_static }));
                continue;
            }

            // `static a := 1, b := 2`: several fields on one line.
            self.pos += 1;
            let first = fields.len();
            for part in split_top_level(strip_line_comment(&text)) {
                match part.split_once(":=") {
                    Some((field, value))
                        if !field.trim().is_empty()
                            && field.trim().chars().all(|c| c.is_alphanumeric() || c == '_') =>
                    {
                        fields.push(Field {
                            name: field.trim().to_string(),
                            value: parse_value(value)?,
                            is_static,
                            line: self.line_no(self.pos - 1),
                        });
                    }
                    // `x := 1, y`.
                    None if fields.len() > first && is_ident(part.trim()) => {}
                    None if is_ident(part.trim()) => return no_action(part.trim()),
                    // `x.y := 1`, after `x`.
                    Some((field, value)) if field.split_once('.').is_some_and(|(of, _)| fields.iter().any(|f: &Field| f.is_static == is_static && f.name.eq_ignore_ascii_case(of.trim()))) => {
                        fields.push(Field { name: field.trim().to_string(), value: parse_value(value)?, is_static, line: self.line_no(self.pos - 1) });
                    }
                    Some((field, _)) if field.contains('.') => return Err(about("Unknown class var.", part.trim())),
                    _ if is_hotkey(&line) => return Err(about("Hotkeys/hotstrings are not allowed inside functions or classes.", &line)),
                    _ if line.get(..6).is_some_and(|w| w.eq_ignore_ascii_case("#hotif")) => return Err("Invalid usage.".into()),
                    _ => return Err(about("Not a valid method, class or property definition.", strip_line_comment(&line).trim())),
                }
            }
        }

        Ok(ClassDef {
            line,
            name,
            base,
            fields,
            methods,
        })
    }
}

/// `catch`, `catch as e`, `catch Error as e`, `catch A, B as e`,
/// `catch ValueError` (class only).
fn parse_catch_head(head: &str) -> Result<(Option<String>, Option<String>), String> {
    let head = head.trim();
    let head = head.strip_prefix('(').and_then(|h| h.strip_suffix(')')).unwrap_or(head).trim();
    if head.is_empty() {
        return Ok((None, None));
    }
    if let Some((class, var)) = head.split_once(" as ") {
        let var = var.trim();
        validate_var(var)?;
        return Ok((Some(class.trim().to_string()), Some(var.to_string())));
    }
    if let Some(var) = head.strip_prefix("as ") {
        let var = var.trim();
        validate_var(var)?;
        return Ok((None, Some(var.to_string())));
    }
    // `catch ValueError` names a class, or several: `catch A, B`.
    Ok((Some(head.to_string()), None))
}

fn validate_var(var: &str) -> Result<(), String> {
    if var.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!("This variable name starts with a number, which is not allowed:\n\"{var}\""));
    }
    if var.is_empty() || !var.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Err(format!("invalid `catch` variable `{var}`"));
    }
    Ok(())
}

/// Split `cond {` into (`cond`, true) and `cond` into (`cond`, false).
/// Split `head { body` into the head and **the text that follows the `{` on the
/// same line**. `None` means the line has no opening brace at all.
///
/// Returning the remainder is what makes `if (x) { y := 1 }` work: the old
/// version only recognised a `{` at the very end of the line (`strip_suffix`),
/// so an inline body was silently dropped and the block came out empty.
/// Posición del `:` que cierra `case a, b:` — fuera de comillas y paréntesis,
/// que no sea `:=` ni la mitad de un ternario `c ? x : y`.
fn find_case_colon(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let (mut depth, mut ternary) = (0i32, 0i32);
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match quote {
            Some(q) => {
                if c == b'`' {
                    i += 1;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                b'"' | b'\'' => quote = Some(c),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                // `??` no abre un ternario.
                b'?' if depth == 0 && bytes.get(i + 1) == Some(&b'?') => i += 1,
                b'?' if depth == 0 => ternary += 1,
                b':' if depth == 0 && bytes.get(i + 1) != Some(&b'=') => {
                    if ternary > 0 {
                        ternary -= 1;
                    } else {
                        return Some(i);
                    }
                }
                _ => {}
            },
        }
        i += 1;
    }
    None
}

/// `cond {`: the header and what follows the brace. As in AHK, the brace ends
/// the line; any other is an object (`for x in {a: 1}.OwnProps()`).
fn split_brace(text: &str) -> Result<(String, Option<String>), String> {
    let text = strip_line_comment(text).trim();
    Ok(match text.strip_suffix('{') {
        Some(head) => (head.trim().to_string(), Some(String::new())),
        None => (text.to_string(), None),
    })
}

/// The same after `else`, `try`…, where code may follow the brace.
fn open_brace(text: &str) -> Result<(String, Option<String>), String> {
    let Some(rest) = text.trim().strip_prefix('{') else { return split_brace(text) };
    if find_closing_brace(rest).is_some() {
        return Err("Unexpected \"}\"".into());
    }
    Ok((String::new(), Some(rest.trim().to_string())))
}

/// Byte index of the `}` that closes the inline block, skipping string
/// literals and nested braces. `None` when the block closes on a later line.
fn find_closing_brace(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    let mut quote = 0u8;
    while i < bytes.len() {
        let c = bytes[i];
        if quote != 0 {
            if c == b'`' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
        }
        i += 1;
    }
    None
}

/// `a := 1, F(2), b += 3`: the statements separated by top-level commas, or
/// `None` when there is only one.
fn parse_comma_statements(line: &str) -> Option<Result<Vec<Stmt>, String>> {
    // Sin el comentario: `b := 1 ; a, c` no son tres sentencias.
    let code = strip_line_comment(line);
    let code = if code.len() < line.len() && code.ends_with([' ', '\t']) {
        code
    } else {
        line
    };
    let mut parts = split_top_level_commas(code);
    if parts.last().is_some_and(|p| p.trim().is_empty()) {
        parts.pop();
    }
    if parts.iter().any(|p| p.trim().is_empty()) {
        return Some(Err("nothing between two commas".into()));
    }
    let last = parts.len() - 1;
    (last > 0).then(|| parts.into_iter().enumerate().map(|(i, part)| parse_part(part.trim(), i < last)).collect())
}

/// `a := 1, b := 2` inside one pair of braces is two statements. Commas inside
/// parentheses/brackets (a call, an array) do not split.
fn split_top_level_commas(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut quote = 0u8;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if quote != 0 {
            if c == b'`' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'(' || c == b'[' || c == b'{' {
            depth += 1;
        } else if c == b')' || c == b']' || c == b'}' {
            depth -= 1;
        } else if c == b',' && depth == 0 {
            out.push(&text[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    out.push(&text[start..]);
    out
}

/// True when the line contains a `:=` outside strings and parentheses, which
/// means top-level commas separate statements (`a := 1, b := 2`).
fn has_top_level_assign(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut depth = 0i32;
    let mut quote = 0u8;
    let mut i = 0;
    while i + 1 < bytes.len() {
        let c = bytes[i];
        if quote != 0 {
            if c == b'`' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'(' || c == b'[' || c == b'{' {
            depth += 1;
        } else if c == b')' || c == b']' || c == b'}' {
            depth -= 1;
        } else if c == b':' && bytes[i + 1] == b'=' && depth == 0 {
            return true;
        }
        i += 1;
    }
    false
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn strip_keyword<'a>(line: &'a str, kw: &str) -> Option<&'a str> {
    let head = line.get(..kw.len())?;
    if !head.eq_ignore_ascii_case(kw) {
        return None;
    }
    let rest = &line[kw.len()..];
    // `if(x)`, `loop{`, `return"x"`.
    let glued = match kw.to_ascii_lowercase().as_str() {
        "if" | "while" | "loop" | "switch" | "throw" | "return" | "until" | "for" | "catch" | "case" => rest.starts_with(['(', '{']),
        "try" | "else" | "finally" => rest.starts_with('{'),
        "get" | "set" => rest.starts_with('{') || rest.starts_with("=>"),
        _ => false,
    };
    if rest.is_empty() || rest.starts_with([' ', '\t']) || glued {
        Some(rest)
    } else {
        None
    }
}

/// The variables (an empty name: left out) and what is walked.
fn parse_for_header(head: &str) -> Result<(Vec<String>, Expr), String> {
    let mut head = head.trim();
    let line = format!("for {head}");
    // `for (a, b in x)`.
    if let Some(inside) = head.strip_prefix('(').and_then(|h| h.strip_suffix(')')) {
        head = inside;
    }
    let lower = format!(" {}", head.to_ascii_lowercase());
    let pos = [" in ", "\tin ", ",in "].iter().filter_map(|w| lower.find(w)).min();
    let pos = pos.ok_or_else(|| about("Syntax error.", &format!("for {head}")))?;
    let vars: Vec<String> = head[..pos].split(',').map(|s| s.trim().to_string()).collect();
    if let Some(bad) = vars.iter().find(|v| !v.is_empty() && (!is_ident(v) || v.starts_with(|c: char| c.is_ascii_digit()))) {
        return Err(about("Syntax error.", if is_ident(bad) { &line } else { bad }));
    }
    Ok((vars, parse_expr_str(&head[pos + 3..])?))
}

fn parse_class_header(head: &str) -> Result<(String, Option<String>), String> {
    let head = strip_line_comment(head).trim();
    let (name, base) = match head.split_once(" extends ") {
        Some((name, base)) => (name.trim(), Some(base.trim().to_string())),
        None => (head, None),
    };
    let valid = !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && name
            .chars()
            .next()
            .map(|c| c.is_alphabetic() || c == '_')
            .unwrap_or(false);
    if let Some((_, extra)) = name.split_once(char::is_whitespace) {
        return Err(about("Syntax error in class definition.", extra.trim()));
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!("This class name starts with a number, which is not allowed:\n\"{name}\""));
    }
    if !valid {
        return Err(format!("The following class name contains an illegal character:\n\"{name}\""));
    }
    Ok((name.to_string(), base))
}

/// AHK v2 keywords are case-insensitive and reserved, so `if (x) {` must be
/// parsed as a condition, never as a function definition named `if`.
fn is_reserved_keyword(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "if" | "else" | "while" | "loop" | "for" | "return" | "throw"
            | "try" | "catch" | "finally" | "break" | "continue" | "class" | "switch" | "until"
    )
}

fn function_header(line: &str, member: bool) -> Result<Option<(String, Vec<Param>)>, String> {
    let Some(open) = line.find('(') else {
        return Ok(None);
    };
    let name = line[..open].trim_start();
    if !member && is_reserved_keyword(name.trim_end()) {
        return Ok(None);
    }
    if name.is_empty()
        || !name.chars().all(|c| c.is_alphanumeric() || c == '_')
        || !name
            .chars()
            .next()
            .map(|c| c.is_alphabetic() || c == '_')
            .unwrap_or(false)
    {
        return Ok(None);
    }
    let Some(close) = closing_paren(line, open) else {
        return Ok(None);
    };
    let tail = line[close + 1..].trim();
    if !tail.is_empty() && tail != "{" {
        return Ok(None);
    }
    let params_text = &line[open + 1..close];
    let mut params = Vec::new();
    if !params_text.trim().is_empty() {
        for raw in split_top_level_commas(params_text) {
            let raw = raw.trim();
            let variadic = raw.ends_with('*');
            let raw = raw.trim_end_matches('*').trim();
            // `Poner(&v)` — ByRef: writes inside the function reach the caller.
            let byref = raw.starts_with('&');
            let raw = raw.trim_start_matches('&').trim();
            let (name, default) = match raw.split_once(":=") {
                Some((n, d)) => (n.trim().to_string(), Some(parse_value(d)?)),
                // `(x?)`: may be left out, and then it is unset.
                None => match raw.strip_suffix('?') {
                    Some(n) => (n.trim().to_string(), Some(Expr::Var("unset".into()))),
                    None => (raw.to_string(), None),
                },
            };
            // `F(1)` + `{` is a call before a block. `*` alone has no name.
            let is_name = name.chars().all(|c| c.is_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit());
            if name.starts_with(|c: char| c.is_ascii_digit()) {
                return Err(format!("This variable name starts with a number, which is not allowed:\n\"{name}\""));
            }
            if name.is_empty() && !variadic {
                return Err(about("Missing parameter name.", line));
            }
            if !is_name {
                return Err(about("Missing comma", line));
            }
            params.push(Param {
                name,
                default,
                variadic,
                byref,
            });
        }
    }
    Ok(Some((name.to_string(), params)))
}

/// Byte index of the `)` that closes the `(` at `open`, skipping strings.
fn closing_paren(line: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut chars = line[open..].char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '`' if quote.is_some() => {
                chars.next();
            }
            c if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => quote = Some(c),
            '(' if quote.is_none() => depth += 1,
            ')' if quote.is_none() => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `Name(params) => expr` split into `Name(params)` and `expr`.
fn split_arrow(line: &str) -> Option<(&str, &str)> {
    let close = closing_paren(line, line.find('(')?)?;
    let value = line[close + 1..].trim_start().strip_prefix("=>")?;
    Some((&line[..=close], value))
}

/// Body of `Name(params) => expr`: returns the expression, which may be an
/// assignment (`F() => n := 1`).
fn arrow_body(value: &str, line: usize) -> Result<Vec<Stmt>, String> {
    if split_top_level_commas(strip_line_comment(value)).len() > 1 {
        return Err(about("\"Return\" accepts at most 1 parameter.", value.trim()));
    }
    Ok(vec![Stmt::Line(line), Stmt::Return(Some(parse_expr_str(value)?))])
}

fn split_top_level(text: &str) -> Vec<String> {
    let mut out: Vec<String> = split_top_level_commas(text).into_iter().map(String::from).collect();
    if out.last().is_some_and(|last| last.trim().is_empty()) {
        out.pop();
    }
    out
}

/// Byte offset of the first `::` outside quotes (callers slice `line` with it).
fn find_double_colon(line: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    // `"::` and `^(::`: any character may be the key.
    let is = |i: usize, c: char| chars.get(i).is_some_and(|x| x.1 == c);
    let key = chars.iter().position(|(_, c)| !c.is_whitespace() && !"~*$^!+#<>".contains(*c))?;
    if chars[key].1 != ':' && is(key + 1, ':') && is(key + 2, ':') {
        return Some(chars[key + 1].0);
    }
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i + 1 < chars.len() {
        let (at, c) = chars[i];
        match quote {
            Some(q) => {
                if c == '`' {
                    i += 2;
                    continue;
                }
                if c == q {
                    quote = None;
                }
            }
            None => {
                // A comment.
                if c == ';' && i > 0 && chars[i - 1].1.is_whitespace() {
                    return None;
                }
                if c == '"' || c == '\'' {
                    quote = Some(c);
                } else if c == ':' && chars[i + 1].1 == ':' {
                    return Some(at);
                }
            }
        }
        i += 1;
    }
    None
}

/// `+b` or `;` after a hotkey: another key, not code. A plain name is left to
/// who knows the names of the keys.
fn remap_text(text: &str) -> Option<String> {
    let text = strip_line_comment(text).trim();
    let key = text.trim_start_matches(['^', '!', '+', '#', '<', '>']);
    let key = if key.is_empty() { &text[text.char_indices().last()?.0..] } else { key };
    let one = key.chars().count() == 1 && key != "{";
    let name = key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let mods = key.len() < text.len();
    let plain_name = !mods && name && key.starts_with(|c: char| c.is_ascii_alphabetic());
    (one || mods && name && !text.starts_with("++") && !plain_name).then(|| text.to_string())
}

fn parse_hotstring(line: &str) -> Option<(String, String, String)> {
    let (options, rest) = if let Some(r) = line.strip_prefix("::") {
        (String::new(), r)
    } else {
        let close = line[1..].find(':')? + 1;
        (line[..=close].to_string(), &line[close + 1..])
    };
    let (trigger, replacement) = rest.split_once("::")?;
    Some((options, trigger.to_string(), replacement.trim().to_string()))
}

/// AHK built-in variables are values, not command names. Without this,
/// `A_ScriptDir "\file.ini"` became a call to a function named `A_ScriptDir`.
fn is_builtin_var(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("a_")
        || matches!(
            lower.as_str(),
            "true" | "false" | "unset" | "clipboard" | "clipboardall"
        )
}

fn parse_expr_str(text: &str) -> Result<Expr, String> {
    parse_value(text).and_then(|e| has_value(e).map_err(|_| "Syntax error.".into()))
}

/// What a variable starts with, which can be `unset`.
fn parse_value(text: &str) -> Result<Expr, String> {
    parse_result(text, false)
}

/// What AutoHotkey does not take although it reads well.
fn refuse(toks: &[Token], maybe: bool) -> Result<(), String> {
    let ends = matches!(toks, [.., Token::Op(o), Token::Eof] if o == "?");
    if ends && !maybe || misplaced(toks).is_some() { Err(String::new()) } else { Ok(()) }
}

/// `throw (x?)` is not valid: `(x?)` is only for what can be left without a value.
fn has_value(expr: Expr) -> Result<Expr, String> {
    match &expr {
        Expr::Var(name) if name.eq_ignore_ascii_case("unset") => Err(String::new()),
        Expr::Binary(op, _, r) if op == "??" && **r == Expr::Var("unset".into()) => Err(String::new()),
        _ => Ok(expr),
    }
}

/// `maybe`: it can end in the `?` of a variable without a value (`return x?`).
fn parse_result(text: &str, maybe: bool) -> Result<Expr, String> {
    let read = || {
        let toks = tokenize(text)?;
        refuse(&toks, maybe)?;
        let mut p = ExprParser::new(&toks);
        let expr = p.parse_expr(0)?;
        p.finish()?;
        Ok(expr)
    };
    read().map_err(|e| explain(text, "", e))
}

/// One expression on its own (`#HotIf expr`).
pub fn parse_expression(text: &str) -> Result<Expr, String> {
    parse_expr_str(text).map_err(|e| unbalanced_error(&format!("#HotIf {text}")).unwrap_or(e))
}

pub fn parse_stmt(line: &str) -> Result<Stmt, String> {
    parse_simple(line)
}

/// One statement, or several separated by commas (`F(1), G(2)`,
/// `x += 1, F(2)`). The single reading goes first so that `MsgBox "a", "b"`
/// keeps its command syntax.
fn parse_simple(line: &str) -> Result<Stmt, String> {
    if let Some(call) = parse_command(line)? {
        return Ok(call);
    }
    parse_one(line).or_else(|error| match parse_comma_statements(line) {
        Some(Ok(body)) => Ok(Stmt::Block(body)),
        _ => Err(explain(line, "", error)),
    })
}

fn parse_one(line: &str) -> Result<Stmt, String> {
    parse_part(line, false)
}

fn parse_part(line: &str, maybe: bool) -> Result<Stmt, String> {
    let toks = tokenize(line)?;
    if matches!(toks.first(), Some(Token::Eof)) {
        return Ok(Stmt::Block(Vec::new()));
    }
    refuse(&toks, maybe)?;
    // `n++`, `n--`, `++n`, `--n` as a statement: `n += 1` / `n -= 1`.
    let is_step = |t: Option<&Token>| matches!(t, Some(Token::Op(o)) if o == "++" || o == "--");
    let n = toks.len() - 1;
    if n > 1 && (is_step(toks.get(n - 1)) || is_step(toks.first())) {
        let (op, target) = if is_step(toks.get(n - 1)) {
            (&toks[n - 1], &toks[..n - 1])
        } else {
            (&toks[0], &toks[1..n])
        };
        let Token::Op(op) = op else { unreachable!() };
        let mut with_eof = target.to_vec();
        with_eof.push(Token::Eof);
        let mut p = ExprParser::new(&with_eof);
        // `b := a++` is not this case: fall through to the assignment path.
        if let Ok(expr) = p.parse_expr(0) {
            let expr = once(expr);
            if let (Ok(()), Ok(target)) = (p.finish(), expr_to_target(expr.clone())) {
                return Ok(Stmt::Assign {
                    target,
                    value: compound(&format!("{}=", &op[..1]), expr, Expr::Int(1)),
                });
            }
        }
    }

    if let Token::Ident(name) = &toks[0] {
        if toks.get(1) == Some(&Token::Op(":=".into())) {
            // `x := s "|" n` concatenates, as in AHK v2 (it used to be read as
            // a command-style call `s("|")`).
            let mut p = ExprParser::new(&toks[2..]);
            let value = p.parse_expr(0)?;
            p.finish()?;
            return Ok(Stmt::Assign {
                target: AssignTarget::Var(name.clone()),
                value,
            });
        }
        if let Some(Token::Op(op)) = toks.get(1) {
            if is_assign_op(op) {
                let mut p = ExprParser::new(&toks[2..]);
                let value = p.parse_expr(0)?;
                p.finish()?;
                let base = Expr::Var(name.clone());
                return Ok(Stmt::Assign {
                    target: AssignTarget::Var(name.clone()),
                    value: compound(op, base, value),
                });
            }
        }
    }

    let mut p = ExprParser::new(&toks);
    let expr = p.parse_expr(0)?;
    p.finish()?;
    Ok(expr_to_stmt(has_value(expr)?))
}

fn no_action<T>(line: &str) -> Result<T, String> {
    Err(format!("This line does not contain a recognized action.\n  Specifically: {line}"))
}

/// `F "a", 2`, `o.M x`: a name and a space, and what follows are arguments,
/// whatever it is (`F -1`, `F (a) "b"`). `None`: the line is an expression.
fn parse_command(line: &str) -> Result<Option<Stmt>, String> {
    let line = strip_line_comment(line).trim();
    let end = line.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).unwrap_or(line.len());
    let chain = line[..end].trim_end_matches('.');
    let rest = &line[chain.len()..];
    let starts = |t: &str, all: &[&str]| all.iter().any(|a| t.starts_with(a));
    if chain.is_empty() {
        if line.starts_with("::") {
            return Err(about("Invalid hotkey.", line));
        }
        if line.starts_with(',') {
            return Err(about("Function calls require a space or \"(\".  Use comma only between parameters.", line));
        }
        // `"a".b()`.
        let member = tokenize(line).is_ok_and(|toks| matches!(toks.as_slice(), [Token::Str(_), Token::Dot, ..]));
        let fine = line.is_empty() || member || starts(line, &["(", "%", "++", "--"]);
        return if fine { Ok(None) } else { no_action(line) };
    }
    if chain.starts_with(|c: char| c.is_ascii_digit()) && is_assign_start(rest.trim_start()) {
        tokenize(chain)?;
        return Err(about("Syntax error.", chain));
    }
    if !chain.split('.').all(is_ident) || chain.starts_with(|c: char| c.is_ascii_digit()) {
        return no_action(line);
    }
    let args = rest.trim_start();
    let assigns = is_assign_start(args);
    if args.len() == rest.len() && !rest.is_empty() {
        let member = rest.strip_prefix('.').map(|r| r.starts_with(|c: char| c == '%' || c == '=' || c == '_' || c.is_alphanumeric()));
        return if assigns || starts(rest, &["(", "[", "%", "++", "--", "?"]) || member == Some(true) {
            Ok(None)
        } else if rest.starts_with(',') && !chain.contains('.') {
            Err(about("Function calls require a space or \"(\".  Use comma only between parameters.", line))
        } else {
            no_action(line)
        };
    }
    if starts(args, &["=="]) && !args.starts_with("==>") {
        return no_action(line);
    }
    if args.starts_with('=') {
        return Err(about("Syntax error. Did you mean to use \":=\"?", line));
    }
    let member = chain.contains('.');
    let steps = matches!(args, "++" | "--");
    if steps && !member {
        return Err("Missing operand.".into());
    }
    let decimal = args.strip_prefix('.').is_some_and(|a| a.starts_with(|c: char| c.is_ascii_digit()));
    if assigns || steps || decimal || args.starts_with('?') && !member {
        return Ok(None);
    }
    let args = tokenize(args).and_then(|toks| command_args(&toks)).map_err(|e| explain(args, ")", e))?;
    Ok(Some(match chain.rsplit_once('.') {
        Some((object, method)) => Stmt::Expr(Expr::MethodCall(Box::new(parse_expr_str(object)?), method.into(), args)),
        None => Stmt::Call { name: chain.into(), args },
    }))
}

/// `:= …`, `+= …`.
fn is_assign_start(text: &str) -> bool {
    let end = text.find(|c: char| !":+-*/.&|^<>=".contains(c)).unwrap_or(text.len());
    let op = &text[..end];
    // `x :=-1`: only up to the `=`.
    let op = op.find('=').map_or(op, |at| &op[..=at]);
    op == ":=" || is_assign_op(op)
}

/// The arguments of a command-style call (`MsgBox "hi", "title"`).
fn command_args(toks: &[Token]) -> Result<Vec<Expr>, String> {
    refuse(toks, true)?;
    let mut args = split_args(toks)?;
    while args.last().is_some_and(|a| a.is_empty()) {
        args.pop();
    }
    args.into_iter()
        .map(|slice| {
            // `ControlClick "x", win, , , 2`, as in `F(1, , 3)`.
            if slice.is_empty() {
                return Ok(Expr::Omitted);
            }
            let mut p = ExprParser::new(slice);
            let expr = p.parse_expr(0)?;
            p.finish()?;
            Ok::<Expr, String>(expr)
        })
        .collect()
}

fn expr_to_stmt(expr: Expr) -> Stmt {
    match expr {
        Expr::Call(name, args) => Stmt::Call { name, args },
        Expr::Binary(op, target, value) if op == ":=" => match expr_to_target(*target.clone()) {
            Ok(target) => Stmt::Assign { target, value: *value },
            Err(_) => Stmt::Expr(Expr::Binary(op, target, value)),
        },
        other => Stmt::Expr(other),
    }
}

/// `x op= y`, except `:=`.
fn is_assign_op(op: &str) -> bool {
    matches!(
        op,
        "+=" | "-=" | "*=" | "/=" | ".=" | "//=" | "**=" | "&=" | "|=" | "^=" | "<<=" | ">>="
            | ">>>="
    )
}

/// Operator of a part of `a[F()] += 1` that is evaluated once and used twice,
/// to read and to write; its right side tells one from another.
pub const ONCE: &str = "once";

fn once(target: Expr) -> Expr {
    static NEXT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let next = || NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let hold = |e: Box<Expr>| match *e {
        Expr::Spread(inner) => Box::new(Expr::Spread(Box::new(Expr::Binary(ONCE.into(), inner, Box::new(Expr::Int(next())))))),
        Expr::Var(_) | Expr::Int(_) | Expr::Number(_) | Expr::Str(_) | Expr::Omitted => e,
        _ => Box::new(Expr::Binary(ONCE.into(), e, Box::new(Expr::Int(next())))),
    };
    match target {
        Expr::Index(obj, idx) => Expr::Index(hold(obj), hold(idx)),
        Expr::Prop(obj, name) => Expr::Prop(hold(obj), name),
        Expr::PropDyn(obj, name) => Expr::PropDyn(hold(obj), hold(name)),
        Expr::DynVar(name) => Expr::DynVar(hold(name)),
        other => other,
    }
}

fn compound(op: &str, base: Expr, value: Expr) -> Expr {
    Expr::Binary(op[..op.len() - 1].to_string(), Box::new(base), Box::new(value))
}

fn expr_to_target(expr: Expr) -> Result<AssignTarget, String> {
    match expr {
        Expr::Var(name) => Ok(AssignTarget::Var(name)),
        Expr::Index(obj, idx) => Ok(AssignTarget::Index(obj, idx)),
        Expr::Prop(obj, name) => Ok(AssignTarget::Prop(obj, name)),
        Expr::PropDyn(obj, name) => Ok(AssignTarget::PropDyn(obj, name)),
        Expr::DynVar(name) => Ok(AssignTarget::DynVar(name)),
        other => Err(format!("cannot assign to {other:?}")),
    }
}

/// `(a := 1)`, `(b, a := 1)`: what runs first, and the variable it leaves.
fn last_target(expr: &Expr) -> Option<(Expr, Expr)> {
    let last = match expr {
        Expr::Binary(op, _, last) if op == "," => &**last,
        other => other,
    };
    match last {
        Expr::Binary(op, target, _) if op == ":=" && matches!(**target, Expr::Var(_)) => Some((expr.clone(), (**target).clone())),
        Expr::Var(_) if !std::ptr::eq(last, expr) => Some((expr.clone(), last.clone())),
        _ => None,
    }
}

/// How to assign to an expression in parentheses that ends in a variable.
fn store_in(target: &Expr) -> Option<Box<dyn Fn(Expr) -> Expr>> {
    let set = |t: Expr| move |v: Expr| Expr::Binary(":=".into(), Box::new(t.clone()), Box::new(v));
    if let Some((before, variable)) = last_target(target) {
        let store = set(variable);
        return Some(Box::new(move |value| Expr::Binary(",".into(), Box::new(before.clone()), Box::new(store(value)))));
    }
    match target.clone() {
        Expr::Ternary(c, a, b) if expr_to_target(*a.clone()).is_ok() && expr_to_target(*b.clone()).is_ok() => {
            let (a, b) = (set(*a), set(*b));
            Some(Box::new(move |value| Expr::Ternary(c.clone(), Box::new(a(value.clone())), Box::new(b(value)))))
        }
        _ => None,
    }
}

fn split_args<'a>(toks: &'a [Token]) -> Result<Vec<&'a [Token]>, String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Token::LParen => depth += 1,
            Token::RParen => depth -= 1,
            Token::Op(op) if op == "[" || op == "{" => depth += 1,
            Token::Op(op) if op == "]" || op == "}" => depth -= 1,
            Token::Comma if depth == 0 => {
                out.push(&toks[start..i]);
                start = i + 1;
            }
            Token::Eof => {
                if start < i {
                    out.push(&toks[start..i]);
                }
                return Ok(out);
            }
            _ => {}
        }
    }
    if start < toks.len() {
        out.push(&toks[start..]);
    }
    Ok(out)
}

struct ExprParser<'a> {
    toks: &'a [Token],
    pos: usize,
    /// A bare variable may be followed by an implicitly concatenated value
    /// (`x := s "|"`, `FileDelete dir "\x"`). Off for the statement fallback,
    /// where `name value` is a command-style call.
    var_concat: bool,
}

impl<'a> ExprParser<'a> {
    fn new(toks: &'a [Token]) -> Self {
        ExprParser {
            toks,
            pos: 0,
            var_concat: true,
        }
    }

    fn peek(&self) -> &Token {
        self.toks.get(self.pos).unwrap_or(&Token::Eof)
    }

    fn bump(&mut self) -> Token {
        let t = self.peek().clone();
        self.pos += 1;
        t
    }

    /// Every token must be consumed. Without this an expression like
    /// `(1 = 1) ? 5 : 6` parses as `(1 = 1)` and the rest is dropped, so the
    /// script runs with a wrong value and no error at all.
    fn finish(&self) -> Result<(), String> {
        match self.peek() {
            Token::Eof => Ok(()),
            other => Err(format!("unexpected token {other:?}")),
        }
    }

    fn parse_expr(&mut self, min_prec: u8) -> Result<Expr, String> {
        let mut left = self.parse_unary()?;
        loop {
            match self.peek().clone() {
                // Word operators used by many AHK v2 scripts and examples.
                Token::Ident(name)
                    if name.eq_ignore_ascii_case("and") || name.eq_ignore_ascii_case("or") =>
                {
                    let op = if name.eq_ignore_ascii_case("or") {
                        "||"
                    } else {
                        "&&"
                    };
                    let prec = precedence(op);
                    if prec < min_prec {
                        break;
                    }
                    self.bump();
                    let right = self.parse_expr(prec + 1)?;
                    left = Expr::Binary(op.into(), Box::new(left), Box::new(right));
                }
                // `x is Array`: the class name on the right is not a variable.
                Token::Ident(name) if name.eq_ignore_ascii_case("is") => {
                    if precedence("=") < min_prec {
                        break;
                    }
                    self.bump();
                    if matches!(self.peek(), Token::Ident(name) if name.eq_ignore_ascii_case("not")) {
                        return Err("unexpected `not`".into());
                    }
                    let right = self.parse_expr(precedence("=") + 1)?;
                    left = Expr::Binary("is".into(), Box::new(left), Box::new(right));
                }
                Token::Ident(name) if name.eq_ignore_ascii_case("not") => return Err("unexpected `not`".into()),
                Token::Op(op) => {
                    let prec = precedence(&op);
                    if prec < min_prec || prec == 0 {
                        break;
                    }
                    // `F(args*)` / `[args*]`: a spread, left to `parse_item`.
                    if op == "*"
                        && match self.toks.get(self.pos + 1) {
                            Some(Token::RParen) => true,
                            Some(Token::Op(next)) => next == "]",
                            _ => false,
                        }
                    {
                        break;
                    }
                    self.bump();
                    let right = self.parse_expr(prec + 1)?;
                    let unset = |e: &Expr| matches!(e, Expr::Var(n) if n.eq_ignore_ascii_case("unset"));
                    let may = op == "~=" || op == "&&" || op == "||";
                    if unset(&left) && op != "~=" || unset(&right) && !may {
                        return Err("Syntax error.".into());
                    }
                    // `a ~= unset` compares with "".
                    let given = |e: Expr| if op == "~=" && unset(&e) { Expr::Str(String::new()) } else { e };
                    let (left_side, right) = (given(left), given(right));
                    left = Expr::Binary(op, Box::new(left_side), Box::new(right));
                }
                // Implicit concatenation: AHK v2 joins adjacent expressions
                // separated only by whitespace (`"ahk_id " oGui.hwnd`,
                // `(v := "x") ":"`). Note the lexer drops whitespace, so a
                // following primary means concatenation, never a new argument.
                Token::Str(_) | Token::Number(_) | Token::Float(_) | Token::Ident(_) | Token::LParen
                    if precedence(".") >= min_prec
                        && (self.var_concat
                            || !matches!(left, Expr::Var(_))
                            || matches!(&left, Expr::Var(name) if is_builtin_var(name))) =>
                {
                    let right = self.parse_expr(precedence(".") + 1)?;
                    left = Expr::Binary(".".into(), Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }
        // `cond ? a : b` sits below every binary operator and is lazy: only the
        // branch that wins is evaluated at run time. Guarded by `min_prec`
        // because binary operands recurse with `prec + 1`; without the guard
        // `a + b ? c : d` would become `a + (b ? c : d)`.
        // `a ?? b` (Q10): por debajo de `||` y por encima de `?:`, como AHK v2.
        while min_prec == 0 && self.peek() == &Token::Op("??".into()) {
            self.bump();
            let right = self.parse_expr(1)?;
            left = Expr::Binary("??".into(), Box::new(left), Box::new(right));
        }
        if min_prec == 0 && self.peek() == &Token::Op("?".into()) {
            self.bump();
            // `F(x?)`: `x`, or nothing if it has no value.
            if matches!(self.peek(), Token::RParen | Token::Comma | Token::Eof) || matches!(self.peek(), Token::Op(op) if op == "]" || op == "}" || op == ":") {
                return Ok(Expr::Binary("??".into(), Box::new(left), Box::new(Expr::Var("unset".into()))));
            }
            let then = self.parse_expr(0)?;
            match self.bump() {
                Token::Op(op) if op == ":" => {}
                other => return Err(format!("expected `:` in `?:`, found {other:?}")),
            }
            let otherwise = self.parse_expr(0)?;
            return Ok(Expr::Ternary(
                Box::new(left),
                Box::new(then),
                Box::new(otherwise),
            ));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        match self.peek().clone() {
            // AHK v2 ByRef / output-variable marker: `WinGetPos &x, &y, &w, &h`.
            // A bare `&name` becomes `Expr::Ref`, which reads like the variable
            // and lets the runtime write the result back (see `Expr::Call`).
            // `&arr[1]` is not a variable reference: the marker is dropped and
            // the expression travels by value.
            Token::Op(op) if op == "&" => {
                self.bump();
                let inner = self.parse_unary()?;
                Ok(match inner {
                    Expr::Var(name) => Expr::Ref(name),
                    // `&x := 0`: sets `x` first, then passes it.
                    Expr::Binary(op, target, value) if op == ":=" => match *target {
                        Expr::Var(name) => Expr::Binary(op, Box::new(Expr::Ref(name)), value),
                        Expr::DynVar(_) => Expr::Binary(op, target, value),
                        _ => return Err("\"&\" requires a variable.".into()),
                    },
                    Expr::DynVar(_) => inner,
                    // `&(a, b)`: that of the last one.
                    Expr::Binary(op, before, last) if op == "," && matches!(*last, Expr::Var(_)) => {
                        let Expr::Var(name) = *last else { unreachable!() };
                        Expr::Binary(op, before, Box::new(Expr::Ref(name)))
                    }
                    _ => return Err("\"&\" requires a variable.".into()),
                })
            }
            Token::Op(op) if op == "-" || op == "+" || op == "!" || op == "~" => {
                self.bump();
                let inner = self.parse_unary()?;
                Ok(Expr::Unary(op, Box::new(inner)))
            }
            // `++n` / `--n`: `(n := n + 1)`, yields the new value.
            Token::Op(op) if op == "++" || op == "--" => {
                self.bump();
                let target = self.parse_primary()?;
                let mut target = self.parse_postfix(target)?;
                // `++n += 2` is `++(n += 2)`.
                if matches!(self.peek(), Token::Op(op) if op == ":=" || is_assign_op(op)) && matches!(target, Expr::Var(_)) {
                    let set = self.after_operand(target.clone())?;
                    target = Expr::Binary(",".into(), Box::new(set), Box::new(target));
                }
                if let Some((before, last)) = last_target(&target).filter(|_| matches!(&target, Expr::Binary(o, ..) if o == ",")) {
                    return Ok(Expr::Binary(",".into(), Box::new(before), Box::new(step(&op, last, false))));
                }
                let variable = matches!(target, Expr::Var(_));
                expr_to_target(target.clone())?;
                let stepped = step(&op, target, false);
                if variable { self.after_operand(stepped) } else { Ok(stepped) }
            }
            // Below the comparisons, unlike `!`: `not a = b`, `not x is Array`.
            Token::Ident(name) if name.eq_ignore_ascii_case("not") => {
                self.bump();
                let inner = self.parse_expr(precedence("="))?;
                Ok(Expr::Unary("!".into(), Box::new(inner)))
            }
            _ => {
                let primary = self.parse_primary()?;
                let expr = self.parse_postfix(primary)?;
                self.after_operand(expr)
            }
        }
    }

    /// The power or the assignment that takes `expr`, if one follows.
    fn after_operand(&mut self, expr: Expr) -> Result<Expr, String> {
        let Token::Op(op) = self.peek().clone() else {
            return Ok(expr);
        };
        // Tighter than a sign on its left and right-associative:
        // `-2 ** 2` is -4, `2 ** 3 ** 2` is 512.
        if op == "**" {
            self.bump();
            let right = self.parse_unary()?;
            return Ok(Expr::Binary(op, Box::new(expr), Box::new(right)));
        }
        // An assignment takes the target right before it, whatever is
        // on the left (`!x := F()`, `ok && x := 1`), and everything on
        // its right (`a := b := 0`).
        // `(a := 1) := 2`, `(c ? a : b) := 2`.
        let closed = self.toks[self.pos - 1] == Token::RParen;
        if let Some((before, target)) = last_target(&expr).filter(|_| closed && is_assign_op(&op)) {
            self.bump();
            let right = self.parse_expr(0)?;
            let value = compound(&op, target.clone(), right);
            let set = Expr::Binary(":=".into(), Box::new(target), Box::new(value));
            return Ok(Expr::Binary(",".into(), Box::new(before), Box::new(set)));
        }
        if closed && (op == ":=" || is_assign_op(&op)) && matches!(expr, Expr::Prop(..) | Expr::Index(..) | Expr::PropDyn(..)) {
            return Err("not a variable".into());
        }
        if op == ":=" && closed && expr_to_target(expr.clone()).is_err() {
            if let Some(store) = store_in(&expr) {
                self.bump();
                let right = self.parse_expr(0)?;
                return Ok(store(right));
            }
        }
        if (op == ":=" || is_assign_op(&op)) && expr_to_target(expr.clone()).is_ok() {
            self.bump();
            let right = self.parse_expr(0)?;
            if op == ":=" {
                return Ok(Expr::Binary(op, Box::new(expr), Box::new(right)));
            }
            let target = once(expr);
            let value = compound(&op, target.clone(), right);
            return Ok(Expr::Binary(":=".into(), Box::new(target), Box::new(value)));
        }
        Ok(expr)
    }

    fn parse_postfix(&mut self, mut expr: Expr) -> Result<Expr, String> {
        loop {
            let closed = self.pos > 0 && self.toks.get(self.pos - 1) == Some(&Token::RParen);
            match self.peek().clone() {
                Token::Op(op) if op == "[" => {
                    self.bump();
                    let empty = matches!(self.peek(), Token::Op(op) if op == "]");
                    let mut index = if empty || self.peek() == &Token::Comma { Expr::Omitted } else { self.parse_item()? };
                    if empty {
                        index = Expr::Spread(Box::new(Expr::Call("Array".into(), Vec::new())));
                    } else if self.peek() == &Token::Comma || matches!(index, Expr::Spread(_)) {
                        let mut all = vec![index];
                        while self.peek() == &Token::Comma {
                            self.bump();
                            match self.peek() {
                                Token::Comma => all.push(Expr::Omitted),
                                Token::Op(op) if op == "]" => {}
                                _ => all.push(self.parse_item()?),
                            }
                        }
                        index = Expr::Spread(Box::new(Expr::Call("Array".into(), all)));
                    }
                    match self.bump() {
                        Token::Op(op) if op == "]" => {}
                        other => return Err(format!("expected `]`, found {other:?}")),
                    }
                    expr = Expr::Index(Box::new(expr), Box::new(index));
                }
                Token::Dot => {
                    self.bump();
                    // `OldText.%hCtl%` — the property name comes from a value.
                    if self.peek() == &Token::Op("%".into()) {
                        self.bump();
                        let name = self.parse_expr(0)?;
                        match self.bump() {
                            Token::Op(op) if op == "%" => {}
                            other => {
                                return Err(format!(
                                    "expected `%` closing a dynamic property, found {other:?}"
                                ))
                            }
                        }
                        expr = Expr::PropDyn(Box::new(expr), Box::new(name));
                        // `obj.%name%(args)`: the runtime takes the pair apart.
                        if matches!(self.peek(), Token::Op(op) if op == "call") {
                            self.bump();
                        }
                        if self.peek() == &Token::LParen {
                            self.bump();
                            let args = self.parse_call_args()?;
                            expr = Expr::MethodCall(Box::new(expr), DYN_CALL.into(), args);
                        }
                        continue;
                    }
                    let name = match self.bump() {
                        Token::Ident(name) => name,
                        other => return Err(format!("expected a property name, found {other:?}")),
                    };
                    if self.peek() == &Token::LParen {
                        self.bump();
                        let args = self.parse_call_args()?;
                        expr = Expr::MethodCall(Box::new(expr), name, args);
                    } else {
                        expr = Expr::Prop(Box::new(expr), name);
                    }
                }
                // `v[1](5)`: llama a la función que devuelve la expresión.
                Token::Op(op) if op == "call" => {
                    self.bump();
                    self.bump(); // el `(` que sigue siempre a la marca
                    let args = self.parse_call_args()?;
                    expr = Expr::MethodCall(Box::new(expr), String::new(), args);
                }
                // `n++` / `n--`: yields the value before the step.
                Token::Op(op) if op == "++" || op == "--" => {
                    self.bump();
                    if let Some((before, target)) = last_target(&expr).filter(|_| closed) {
                        expr = Expr::Binary(",".into(), Box::new(before), Box::new(step(&op, target, true)));
                        continue;
                    }
                    if closed && !matches!(expr, Expr::Var(_)) {
                        return Err("not a variable".into());
                    }
                    expr_to_target(expr.clone())?;
                    expr = step(&op, expr, true);
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    /// AHK v2 fat-arrow function: `(*) => expr`, `(a, b) => expr`.
    /// The parser hoists each lambda to a synthetic top-level function.
    fn try_parse_lambda(&mut self) -> Result<Option<Expr>, String> {
        let start = self.pos;
        // `x => expr`: a single parameter needs no parentheses.
        if let (Some(Token::Ident(name)), Some(Token::Op(op))) = (self.toks.get(start), self.toks.get(start + 1)) {
            if op == "=>" {
                let param = Param { name: name.clone(), default: None, variadic: false, byref: false };
                self.pos = start + 2;
                let body = Box::new(self.parse_expr(0)?);
                return Ok(Some(Expr::Lambda { name: None, params: vec![param], variadic: false, body }));
            }
        }
        // `F(a) => a`: with a name.
        if let (Some(Token::Ident(_)), Some(Token::LParen)) = (self.toks.get(start), self.toks.get(start + 1)) {
            let mut depth = 0;
            let close = self.toks[start + 1..].iter().position(|t| {
                depth += i32::from(*t == Token::LParen) - i32::from(*t == Token::RParen);
                depth == 0
            });
            if close.is_some_and(|c| self.toks.get(start + c + 2) == Some(&Token::Op("=>".into()))) {
                self.pos += 1;
                let mut made = self.try_parse_lambda()?;
                let Token::Ident(name) = &self.toks[start] else { unreachable!() };
                if let Some(Expr::Lambda { name: own, .. }) = &mut made {
                    *own = Some(name.clone());
                }
                return Ok(made.map(|f| Expr::Binary(":=".into(), Box::new(Expr::Var(name.clone())), Box::new(f))));
            }
        }
        if self.toks.get(start) != Some(&Token::LParen) {
            return Ok(None);
        }
        let mut depth = 0i32;
        let mut close = None;
        for (i, token) in self.toks.iter().enumerate().skip(start) {
            match token {
                Token::LParen => depth += 1,
                Token::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return Ok(None);
        };
        if self.toks.get(close + 1) != Some(&Token::Op("=>".into())) {
            return Ok(None);
        }
        let mut params = Vec::new();
        let mut variadic = false;
        let inner = &self.toks[start + 1..close];
        if !inner.is_empty() {
            let mut chunk = Vec::new();
            let mut chunks = Vec::new();
            // A default value may have commas of its own: `Max(1, 2)`, `[1, 2]`.
            let mut depth = 0i32;
            for token in inner {
                match token {
                    Token::LParen => depth += 1,
                    Token::RParen => depth -= 1,
                    Token::Op(op) if op == "[" || op == "{" => depth += 1,
                    Token::Op(op) if op == "]" || op == "}" => depth -= 1,
                    _ => {}
                }
                if depth == 0 && matches!(token, Token::Comma) {
                    chunks.push(std::mem::take(&mut chunk));
                } else {
                    chunk.push(token.clone());
                }
            }
            chunks.push(chunk);
            let param = |name: &String, default, byref| Param {
                name: name.clone(),
                default,
                variadic: false,
                byref,
            };
            for chunk in chunks {
                match chunk.as_slice() {
                    [Token::Op(op)] if op == "*" => variadic = true,
                    [Token::Ident(name)] => params.push(param(name, None, false)),
                    [Token::Op(op), Token::Ident(name)] if op == "&" => {
                        params.push(param(name, None, true));
                    }
                    // `(x?)`: may be left out, and then it is unset.
                    [Token::Ident(name), Token::Op(op)] if op == "?" => {
                        params.push(param(name, Some(Expr::Var("unset".into())), false));
                    }
                    [Token::Op(and), Token::Ident(name), Token::Op(op)] if and == "&" && op == "?" => {
                        params.push(param(name, Some(Expr::Var("unset".into())), true));
                    }
                    // `(rest*)`: the remaining arguments, as an array.
                    [Token::Ident(name), Token::Op(op)] if op == "*" => {
                        params.push(Param { variadic: true, ..param(name, None, false) });
                    }
                    // `(a, b := "")`: a default value, as in a function header.
                    [Token::Ident(name), Token::Op(op), rest @ ..] if op == ":=" && !rest.is_empty() => {
                        let default = ExprParser::new(rest).parse_expr(0)?;
                        params.push(param(name, Some(default), false));
                    }
                    [Token::Op(op)] if op == "&" => return Err("Missing parameter name.".into()),
                    [Token::Ident(_), Token::Op(op)] if op == ":=" => return Err("empty default value".into()),
                    _ => return Err("Missing comma".into()),
                }
            }
        }
        self.pos = close + 2;
        // `() => c := c + 1`: the body is its own expression, so `:=` is allowed.
        let body = self.parse_expr(0)?;
        Ok(Some(Expr::Lambda {
            name: None,
            params,
            variadic,
            body: Box::new(body),
        }))
    }

    /// Arguments after `(` has been consumed; consumes the closing `)`.
    fn parse_call_args(&mut self) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        // `F(1, 2,)`: the commas at the end add nothing.
        let mut written = 0;
        if self.peek() == &Token::RParen {
            self.bump();
            return Ok(args);
        }
        loop {
            // AHK v2 allows omitted arguments: `Foo(1,,3)`, `Foo(,,x)`.
            // WindowSpy.ahk uses `oGui.Add("Text",,"...")` to leave the
            // options parameter empty. Our subset has no `unset` value, so an
            // omitted slot reads as an empty string (the value the GUI built-ins
            // already expect for "no options").
            if self.peek() == &Token::Comma || self.peek() == &Token::RParen {
                args.push(Expr::Omitted);
            } else {
                // `F(n := n + 1)`: an argument may be an assignment, as in AHK v2.
                args.push(self.parse_item()?);
                written = args.len();
            }
            match self.bump() {
                Token::Comma => continue,
                Token::RParen => break,
                other => return Err(format!("expected `,` or `)`, found {other:?}")),
            }
        }
        args.truncate(written);
        Ok(args)
    }

    /// An argument or array item: an expression, or `values*` (a spread).
    fn parse_item(&mut self) -> Result<Expr, String> {
        let item = self.parse_expr(0)?;
        if self.peek() == &Token::Op("*".into()) {
            self.bump();
            return Ok(Expr::Spread(Box::new(item)));
        }
        if matches!(&item, Expr::Var(name) if name.eq_ignore_ascii_case("unset")) {
            return Ok(Expr::Omitted);
        }
        Ok(item)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        if let Some(lambda) = self.try_parse_lambda()? {
            return Ok(lambda);
        }
        match self.bump() {
            Token::Number(n) => Ok(Expr::Int(n)),
            Token::Float(n) => Ok(Expr::Number(n)),
            Token::Str(s) => Ok(Expr::Str(s)),
            Token::Ident(name) if ["in", "contains", "and", "or", "is"].iter().any(|w| name.eq_ignore_ascii_case(w)) => Err(format!("unexpected `{name}`")),
            Token::Ident(name) => {
                if self.peek() == &Token::LParen {
                    self.bump();
                    Ok(Expr::Call(name, self.parse_call_args()?))
                } else {
                    Ok(Expr::Var(name))
                }
            }
            Token::LParen => {
                let mut e = self.parse_expr(0)?;
                // `(F(), x := 1)`: runs both, the value is the last one.
                while self.peek() == &Token::Comma {
                    self.bump();
                    let next = self.parse_expr(0)?;
                    e = Expr::Binary(",".into(), Box::new(e), Box::new(next));
                }
                match self.bump() {
                    Token::RParen => Ok(e),
                    other => Err(format!("expected `)`, found {other:?}")),
                }
            }
            Token::Op(op) if op == "[" => {
                // AHK v2 array literal, desugared to the existing `Array()` built-in.
                // `[1, 2,]`: the commas at the end add nothing.
                let mut written = 0;
                let mut items = Vec::new();
                if self.peek() == &Token::Op("]".into()) {
                    self.bump();
                    return Ok(Expr::Call("Array".into(), items));
                }
                loop {
                    // `[1, , 3]`: a place without a value.
                    if self.peek() == &Token::Comma {
                        self.bump();
                        items.push(Expr::Omitted);
                        continue;
                    }
                    if self.peek() == &Token::Op("]".into()) {
                        self.bump();
                        break;
                    }
                    items.push(self.parse_item()?);
                    written = items.len();
                    match self.bump() {
                        Token::Comma => continue,
                        Token::Op(op) if op == "]" => break,
                        other => return Err(format!("expected `,` or `]`, found {other:?}")),
                    }
                }
                items.truncate(written);
                Ok(Expr::Call("Array".into(), items))
            }
            Token::Op(op) if op == "{" => {
                // `{a: 1, "b": 2}` — anonymous object; becomes a `Map`.
                let mut fields = Vec::new();
                if self.peek() == &Token::Op("}".into()) {
                    self.bump();
                    return Ok(Expr::Object(fields));
                }
                loop {
                    let key = match self.bump() {
                        Token::Ident(n) => n,
                        Token::Number(n) => n.to_string(),
                        // `{%name%: 1}`: the name goes before the value.
                        Token::Op(op) if op == "%" => {
                            fields.push((DYN_CALL.into(), self.parse_expr(0)?));
                            if self.bump() != Token::Op("%".into()) {
                                return Err("expected `%`".into());
                            }
                            DYN_KEY.into()
                        }
                        other => {
                            return Err(format!("expected a field name, found {other:?}"))
                        }
                    };
                    match self.bump() {
                        Token::Op(op) if op == ":" => {}
                        other => {
                            return Err(format!("expected `:` after `{key}`, found {other:?}"))
                        }
                    }
                    let value = self.parse_expr(0)?;
                    fields.push((key, value));
                    match self.bump() {
                        Token::Comma if self.peek() == &Token::Op("}".into()) => {
                            self.bump();
                            break;
                        }
                        Token::Comma => continue,
                        Token::Op(op) if op == "}" => break,
                        other => return Err(format!("expected `,` or `}}`, found {other:?}")),
                    }
                }
                Ok(Expr::Object(fields))
            }
            Token::Op(op) if op == "%" => {
                // `%nombre%` — the variable whose name is the value of `nombre`.
                let inner = self.parse_expr(0)?;
                match self.bump() {
                    Token::Op(op) if op == "%" => Ok(Expr::DynVar(Box::new(inner))),
                    other => Err(format!(
                        "expected `%` closing a dynamic variable, found {other:?}"
                    )),
                }
            }
            other => Err(format!("unexpected token {other:?}")),
        }
    }
}

/// `++`/`--` as an assignment expression: `(t := t + 1)`, and for the postfix
/// form that minus the step, i.e. the old value.
/// shortcut: the target is evaluated twice, so `a[f()]++` calls `f` twice.
fn step(op: &str, target: Expr, postfix: bool) -> Expr {
    let target = once(target);
    let sign = &op[..1];
    let assign = Expr::Binary(
        ":=".into(),
        Box::new(target.clone()),
        Box::new(Expr::Binary(sign.into(), Box::new(target), Box::new(Expr::Int(1)))),
    );
    if !postfix {
        return assign;
    }
    let back = if sign == "+" { "-" } else { "+" };
    Expr::Binary(back.into(), Box::new(assign), Box::new(Expr::Int(1)))
}

/// The AHK v2 order: `"a" 1 + 2` is `a3`.
/// Method name of `obj.%name%(…)`, whose target is the `PropDyn`.
pub const DYN_CALL: &str = "%";

/// Name, in an object, of the value whose name is that of the [`DYN_CALL`]
/// right before it.
pub const DYN_KEY: &str = "%=";

fn precedence(op: &str) -> u8 {
    match op {
        "||" => 1,
        "&&" => 2,
        "==" | "!=" | "!==" | "=" => 3,
        "<" | ">" | "<=" | ">=" => 4,
        "~=" => 5,
        "." => 6,
        "|" => 7,
        "^" => 8,
        "&" => 9,
        "<<" | ">>" | ">>>" => 10,
        "+" | "-" => 11,
        "*" | "/" | "//" => 12,
        _ => 0,
    }
}

pub fn hotkey_specs(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Hotkey { spec, .. } => Some(spec.clone()),
            _ => None,
        })
        .collect()
}

pub fn validate_hotkey(spec: &str) -> Result<(), String> {
    parse_hotkey(spec).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commas_at_the_end_add_nothing() {
        for (src, args) in [("F(1, 2,)", 2), ("F(1,,)", 1), ("F(,)", 0), ("F 1,,", 1), ("F [1, 2,], {a: 1,}", 2), ("F(,1)", 2)] {
            let Stmt::Call { args: got, .. } = parse_stmt(src).unwrap() else { panic!("{src}") };
            assert_eq!(got.len(), args, "{src}");
        }
        assert_eq!(parse_stmt("x := [1, 2,]").unwrap(), parse_stmt("x := [1, 2]").unwrap());
        // `F [1]` passes an array; `x[1]` is an item.
        assert!(matches!(parse_stmt("x[1, 2]").unwrap(), Stmt::Expr(Expr::Index(..))));
    }

    #[test]
    fn declarations_with_compound_assignment() {
        for (line, op) in [("x .= 1 . 2", "."), ("x += 1", "+"), ("x //= 2", "//")] {
            let decls = parse_decls(line).unwrap();
            assert_eq!(decls.len(), 1, "{line}");
            assert_eq!(decls[0].0, "x");
            let right = line.split_once("= ").unwrap().1;
            let wanted = parse_expr_str(&format!("x {op} ({right})")).unwrap();
            assert_eq!(format!("{:?}", decls[0].1), format!("{:?}", Some(wanted)), "{line}");
        }
        let decls = parse_decls("a, b := 1, c").unwrap();
        assert_eq!(decls.iter().map(|d| (d.0.as_str(), d.1.is_some())).collect::<Vec<_>>(), [("a", false), ("b", true), ("c", false)]);
    }

    #[test]
    fn a_class_line_declares_several_fields() {
        let items = parse("class A {\n static a := 1, b := [2, 3], c := {x: 1, y: 2} ; no, es comentario\n}").unwrap();
        let Item::Class(class) = &items[0] else { panic!("{items:?}") };
        let names: Vec<_> = class.fields.iter().map(|f| (f.name.as_str(), f.is_static)).collect();
        assert_eq!(names, [("a", true), ("b", true), ("c", true)]);
    }

    #[test]
    fn comments_and_blank_lines_fit_inside_an_object() {
        let src = "class C {\n static D := {\n  A: 1, ; one\n\n  ; -- two --\n  B: {\n   ; inner\n   C: 2\n  }\n }\n}\n";
        assert!(parse(src).is_ok(), "{:?}", parse(src).err());
    }

    #[test]
    fn object_literal_spans_lines() {
        let join = |src: &str| join_continuations(src.lines().map(String::from).collect()).0;
        assert_eq!(join("o := {\n  a: 1,\n  b: {c: 2}\n}\nx := 1"), ["o := { a: 1, b: {c: 2} }", "x := 1"]);
        assert_eq!(join("F() {\n  return {\n    a: 1\n  }\n}"), ["F() {", "  return { a: 1 }", "}"]);
        assert_eq!(join("F1::{\n  x := 1\n}"), ["F1::{", "  x := 1", "}"]);
        assert_eq!(join("if (a) {\n  b()\n}"), ["if (a) {", "  b()", "}"]);
        assert_eq!(join("t := [\n  {a: 1},\n\n  {a: 2}\n]"), ["t := [ {a: 1}, {a: 2} ]"]);
        assert!(parse("M() {\n  return {\n    a: 1,\n    b: 2\n  }\n}\n").is_ok());
    }

    #[test]
    fn leading_dot_line_is_a_method_call_on_the_previous_one() {
        let join = |src: &str| join_continuations(src.lines().map(String::from).collect()).0;
        assert_eq!(
            join("g.Add(\"Edit\", \"x10\", \"\")\n    .OnEvent(\"Change\", F)"),
            ["g.Add(\"Edit\", \"x10\", \"\").OnEvent(\"Change\", F)"]
        );
        assert_eq!(join("s := \"a\"\n    . \"b\""), ["s := \"a\" . \"b\""]);
        assert_eq!(join("s := \"a\"\n    .= \"b\""), ["s := \"a\" .= \"b\""]);
        assert_eq!(join("x := 1\n.5"), ["x := 1", ".5"]);
        assert!(parse("g := Gui()\ng.Add(\"Edit\")\n    .OnEvent(\"Change\", F)\nF(*) {\n}\n").is_ok());
    }

    #[test]
    fn bare_method_at_line_start_is_called_like_a_command() {
        let call = |src: &str| match parse_stmt(src).unwrap() {
            Stmt::Expr(Expr::MethodCall(_, m, args)) => Some((m, args.len())),
            _ => None,
        };
        assert_eq!(call("g.Destroy"), Some(("Destroy".into(), 0)));
        assert_eq!(call("g.Show \"w200 h0\""), Some(("Show".into(), 1)));
        assert_eq!(call("a.b.Add \"Text\", , \"x\""), Some(("Add".into(), 3)));
        assert_eq!(call("g.Title := \"x\""), None);
        assert_eq!(call("g.Show()"), Some(("Show".into(), 0)));
        assert!(parse_stmt("x.ok and F()").is_err());
    }

    #[test]
    fn commas_separate_calls_and_assignments_on_one_line() {
        let count = |src: &str| match parse_stmt(src).unwrap() {
            Stmt::Block(body) => body.len(),
            _ => 1,
        };
        assert_eq!(count("F(1), G(2)"), 2);
        assert_eq!(count("x += 1, obj.F(2), y++ ; a, b"), 3);
        assert_eq!(count("MsgBox \"a, b\", \"c\""), 1);
        assert!(parse_stmt("F(1), )").is_err());
        assert!(parse("x := 'a, (b', y := 2\nif x\n F(1), G(2)\n").is_ok());
    }

    #[test]
    fn a_comment_after_a_bare_keyword_is_ignored() {
        let with = parse("F() {\n Loop {\n  continue ; a\n  break   ; b\n }\n return ; c\n}").unwrap();
        let without = parse("F() {\n Loop {\n  continue\n  break\n }\n return\n}").unwrap();
        assert_eq!(format!("{with:?}"), format!("{without:?}"));
    }

    #[test]
    fn single_quoted_double_quote_does_not_join_lines() {
        // `'a"b'` used to flip the quote state, leave a `)` "open" and glue
        // the next line onto this one.
        assert_eq!(unbalanced(r#"x := F('a"b', "c")"#), 0);
        assert_eq!(strip_line_comment(r#"x := 'a;"b' ; nota"#), r#"x := 'a;"b' "#);
        let items = parse("x := StrLen('a\"b')
F() {
    return 1
}").unwrap();
        assert_eq!(items.len(), 2);
    }

    /// A block's statements without the `Stmt::Line` markers.
    fn code(block: &[Stmt]) -> Vec<&Stmt> {
        block.iter().filter(|s| !matches!(s, Stmt::Line(_))).collect()
    }

    #[test]
    fn switch_desugars_to_an_if_chain() {
        let src = "switch x, false {\ncase 1, 2:\n    y := 1\ncase \"a:b\": y := 2\ndefault:\n    y := 3\n}\nswitch {\ncase x > 1: z := 1\n}";
        let items = parse(src).unwrap();
        assert_eq!(items.len(), 2, "{items:?}");
        let Item::Stmt(Stmt::Block(b)) = &items[0] else { panic!("{items:?}") };
        let b = code(b);
        assert!(matches!(&b[0], Stmt::Assign { .. }));
        let Stmt::If { cond, else_body, .. } = &b[1] else { panic!("{b:?}") };
        assert!(matches!(cond, Expr::Binary(op, ..) if op == "||"));
        let Stmt::If { cond, else_body: default, .. } = code(else_body)[0] else { panic!() };
        assert!(matches!(cond, Expr::Binary(op, _, r) if op == "=" && **r == Expr::Str("a:b".into())));
        assert_eq!(code(default).len(), 1);
        let Item::Stmt(Stmt::Block(b)) = &items[1] else { panic!() };
        assert!(matches!(code(b)[0], Stmt::If { .. }), "sin valor no hay variable temporal");
    }

    #[test]
    fn loop_parse_accepts_a_comma_after_parse() {
        let items = parse("Loop Parse, \"a b\"\n    x := A_LoopField").unwrap();
        assert!(matches!(&items[0], Item::Stmt(Stmt::LoopParse { .. })), "{items:?}");
    }

    #[test]
    fn commas_in_a_trailing_comment_are_not_statements() {
        let items = parse("b := 1 ; GuiControlGet, bSlow,, Ctrl_IsSlow").unwrap();
        assert_eq!(items.len(), 1);
        assert!(
            matches!(&items[0], Item::Stmt(Stmt::Assign { .. })),
            "{items:?}"
        );
    }

    #[test]
    fn block_comments_are_skipped_like_ahk_v2() {
        // The AHK-style block header a user would try first.
        let src = "\
/*
Linea de codigo 1
Linea de codigo 2
*/
x := 1
";
        let items = parse(src).unwrap();
        assert_eq!(items.len(), 1);
        assert!(matches!(items[0], Item::Stmt(Stmt::Assign { .. })));
    }

    #[test]
    fn keywords_are_case_insensitive() {
        let src = "IF (1) {\n  LOOP 2 {\n    BREAK\n  }\n} ELSE {\n  x := 1\n}\nFOR k, v IN [1] {\n  y := v\n}";
        let items = parse(src).unwrap();
        assert!(matches!(items[0], Item::Stmt(Stmt::If { .. })));
        assert!(matches!(items[1], Item::Stmt(Stmt::ForEach { .. })));
    }

    #[test]
    fn parenthesized_conditions_are_not_functions() {
        let src = "\
if (1) {
    x := 1
} else {
    x := 2
}
while (i < 3) {
    i := i + 1
}
IF (x = 1)
{
    y := 1
}
";
        let items = parse(src).unwrap();
        assert_eq!(items.len(), 3, "{items:?}");
        assert!(matches!(items[0], Item::Stmt(Stmt::If { .. })));
        assert!(matches!(items[1], Item::Stmt(Stmt::While { .. })));
        assert!(matches!(items[2], Item::Stmt(Stmt::If { .. })));
        assert!(!items.iter().any(|i| matches!(i, Item::Function(_))));
    }

    #[test]
    fn reserved_keywords_cannot_be_function_names() {
        assert!(function_header("if (1) {", false).unwrap().is_none());
        assert!(function_header("WHILE (i < 3) {", false).unwrap().is_none());
        assert!(function_header("Add(a, b) {", false).unwrap().is_some());
    }

    #[test]
    fn array_literals_desugar_to_array_calls() {
        let items = parse("x := [1, 2, 3]\ny := []\nfor k, v in [1] {\n  z := v\n}\n").unwrap();
        match &items[0] {
            Item::Stmt(Stmt::Assign {
                value: Expr::Call(name, args),
                ..
            }) => {
                assert_eq!(name, "Array");
                assert_eq!(args.len(), 3);
            }
            other => panic!("unexpected {other:?}"),
        }
        match &items[1] {
            Item::Stmt(Stmt::Assign {
                value: Expr::Call(name, args),
                ..
            }) => {
                assert_eq!(name, "Array");
                assert!(args.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(items[2], Item::Stmt(Stmt::ForEach { .. })));
    }

    #[test]
    fn strips_utf8_bom() {
        assert_eq!(parse("\u{feff}x := 1").unwrap().len(), 1);
    }

    #[test]
    fn parses_hotkey_with_non_ascii_key() {
        let items = parse("#ñ::\n!Ñ::Run \"año.exe\"\n").unwrap();
        assert_eq!(hotkey_specs(&items), ["#ñ", "!Ñ"]);
    }

    #[test]
    fn parses_hotkey_with_inline_body() {
        let items = parse("^!t::Run \"notepad.exe\"").unwrap();
        assert_eq!(items.len(), 1);
        match &items[0] {
            Item::Hotkey { spec, body, .. } => {
                assert_eq!(spec, "^!t");
                assert_eq!(
                    body[0],
                    Stmt::Block(vec![Stmt::Call {
                        name: "Run".into(),
                        args: vec![Expr::Str("notepad.exe".into())]
                    }])
                );
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_hotkey_with_block() {
        let src = "^!t::\n{\n  Send \"hi\"\n  Sleep 100\n}\n";
        let items = parse(src).unwrap();
        match &items[0] {
            Item::Hotkey { body, .. } => assert_eq!(code(body).len(), 2),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn labels_share_the_code_of_the_last_one() {
        let bodies = |src: &str| -> Vec<Vec<Stmt>> {
            let items = parse(src).unwrap();
            items.into_iter().filter_map(|i| match i {
                Item::Hotkey { body, .. } | Item::Hotstring { body: Some(body), .. } => Some(body),
                _ => None,
            }).collect()
        };
        let all = bodies("F7::\n#HotIf x\n::ab::\n\nF8::F()");
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|b| *b == all[0]));
        // `Help` is a key and `Help()` is a call.
        assert!(matches!(bodies("F1::Help")[0].as_slice(), [Stmt::Call { .. }]));
        assert!(matches!(bodies("F1::Help()")[0].as_slice(), [Stmt::Block(_)]));
        assert!(matches!(bodies("F7::\nG(key) {\n}")[0].as_slice(), [Stmt::Call { name, args }] if name == "G" && args.len() == 1));
        assert!(parse("H() {\nclass := 1\nclass .= class\n}\nclass A {\nclass := 1\n}").is_ok());
        assert!(parse("F(1) ; a::b").is_ok());
        assert!(parse("H() {\nF(1)   ; IStream::Seek(0): the size\n}").is_ok());
        assert!(parse("F7::\nG() {\n}").unwrap_err().contains("Missing a required parameter."));
        assert!(parse("F7::\n::ab::cd").unwrap_err().contains(NO_BRACE));
    }

    #[test]
    fn parses_hotstring_and_remap() {
        let items = parse("::btw::by the way\n*a::b\n").unwrap();
        assert!(matches!(items[0], Item::Hotstring { body: None, .. }));
        assert!(matches!(items[1], Item::Hotkey { .. }));
    }

    #[test]
    fn hotstring_with_code_has_a_body() {
        // A block under the hotstring is its body, not code for the startup.
        let items = parse(":*:dmp::\n{\n    SendText(\"x\")\n    Sleep(1)\n}\nMsgBox(1)\n").unwrap();
        match &items[0] {
            Item::Hotstring { body: Some(body), replacement, .. } => {
                assert_eq!(code(body).len(), 2);
                assert!(replacement.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(items[1], Item::Stmt(_)));
        // `:X:` runs the text as code; brace on the same line too.
        let items = parse(":X:ws::Run(\"a\")\n::b::{\nSleep(1)\n}\n").unwrap();
        assert!(matches!(&items[0], Item::Hotstring { body: Some(b), .. } if code(b).len() == 1));
        assert!(matches!(&items[1], Item::Hotstring { body: Some(b), .. } if code(b).len() == 1));
    }

    #[test]
    fn parses_assignments_and_calls() {
        let items = parse("x := 1 + 2\nMsgBox \"hi\", \"title\"").unwrap();
        assert!(matches!(
            items[0],
            Item::Stmt(Stmt::Assign {
                target: AssignTarget::Var(_),
                ..
            })
        ));
        assert!(matches!(items[1], Item::Stmt(Stmt::Call { .. })));
    }

    #[test]
    fn parses_assignment_to_a_property_of_a_call_result() {
        let items = parse("C(\"x\").Value := 7").unwrap();
        assert!(matches!(
            &items[0],
            Item::Stmt(Stmt::Assign {
                target: AssignTarget::Prop(obj, name),
                value: Expr::Int(n),
            }) if matches!(obj.as_ref(), Expr::Call(fn_name, args)
                if fn_name == "C" && args.len() == 1)
                && name == "Value"
                && *n == 7
        ));
    }

    #[test]
    fn rejects_unclosed_block() {
        assert!(parse("^!t::\n{\n Send \"hi\"\n").is_err());
    }

    #[test]
    fn parses_if_else_chains() {
        let src = "\
if x > 1 {
    Send \"big\"
} else if x == 1 {
    Send \"one\"
} else {
    Send \"small\"
}
";
        let items = parse(src).unwrap();
        match &items[0] {
            Item::Stmt(Stmt::If { else_body, .. }) => {
                assert_eq!(code(else_body).len(), 1);
                assert!(matches!(code(else_body)[0], Stmt::If { .. }));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_loops_and_for() {
        let src = "while i < 3 {\n  i := i + 1\n}\nloop 2 {\n  Send \"x\"\n}\nfor k, v in arr {\n  Send v\n}\n";
        let items = parse(src).unwrap();
        assert!(matches!(items[0], Item::Stmt(Stmt::While { .. })));
        assert!(matches!(items[1], Item::Stmt(Stmt::Loop { .. })));
        assert!(matches!(items[2], Item::Stmt(Stmt::ForEach { .. })));
    }

    /// `if (x) { y := 1 }` on one line used to produce an **empty** body: the
    /// text after `{` was thrown away. The AST must keep it.
    /// The closure expressions left in place of each lambda, in source order.
    fn closures_in(items: &[Item]) -> Vec<Expr> {
        fn walk(e: &Expr, out: &mut Vec<Expr>) {
            match e {
                Expr::Closure { .. } | Expr::Var(_) if format!("{e:?}").contains("__ark_lambda_") => {
                    out.push(e.clone())
                }
                Expr::Call(_, args) => args.iter().for_each(|a| walk(a, out)),
                Expr::MethodCall(o, _, args) => {
                    walk(o, out);
                    args.iter().for_each(|a| walk(a, out));
                }
                _ => {}
            }
        }
        fn block(b: &[Stmt], out: &mut Vec<Expr>) {
            for s in b {
                match s {
                    Stmt::Assign { value, .. } => walk(value, out),
                    Stmt::Expr(e) => walk(e, out),
                    Stmt::Call { args, .. } => args.iter().for_each(|a| walk(a, out)),
                    Stmt::ForEach { body, .. } | Stmt::Loop { body, .. } => block(body, out),
                    Stmt::Return(Some(e)) => walk(e, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        for item in items {
            match item {
                Item::Function(f) => block(&f.body, &mut out),
                Item::Stmt(s) => block(std::slice::from_ref(s), &mut out),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn lambdas_capture_only_the_locals_of_their_function() {
        let src = "g := 1
top := (*) => g
Make(prefijo, n) {
    global g
    total := 0
    for i, item in [1, 2]
        f := (x) => prefijo . x . i . item . total . g . n
    SplitPath(\"a\\b\", &nombre)
    h := (*) => nombre
    k := (a) => (b) => a + b + n
    return f
}";
        let items = parse(src).unwrap();
        let closures = closures_in(&items);
        let caps: Vec<Vec<String>> = closures
            .iter()
            .map(|e| match e {
                Expr::Closure { captures, .. } => captures.clone(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(
            caps,
            [
                vec![],
                vec!["prefijo", "i", "item", "total", "n"],
                vec!["nombre"],
                vec!["n"],
                // Inside the generated outer lambda: `(b) => a + b + n` captures
                // the outer lambda's parameter `a` and `n`.
                vec!["a", "n"],
            ],
            "{closures:?}"
        );
    }

    #[test]
    fn hoisted_lambdas_keep_the_line_where_they_were_written() {
        let items = parse("; header
f := (*) => 1
G() {
  a := 1
  g := (x) => x
}").unwrap();
        let lines: Vec<usize> = items
            .iter()
            .filter_map(|i| match i {
                Item::Function(f) if f.name.starts_with("__ark_lambda_") => Some(f.line),
                _ => None,
            })
            .collect();
        assert_eq!(lines, [2, 5]);
    }

    #[test]
    fn inline_block_keeps_its_statements() {
        let items = parse("if (1 = 1) {\nx := 9\n}").unwrap();
        match &items[0] {
            Item::Stmt(Stmt::If { then_body, .. }) => assert_eq!(code(then_body).len(), 1),
            other => panic!("unexpected {other:?}"),
        }
        // Comma-separated statements inside the braces are separate statements.
        let items = parse("if (1 = 1) {\na := 1\nb := 2\n}").unwrap();
        match &items[0] {
            Item::Stmt(Stmt::If { then_body, .. }) => assert_eq!(code(then_body).len(), 2),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn an_object_in_the_header_is_not_the_body() {
        for src in [
            "for e in f.X([{a: 1}, {b: 2}]) {\n L(e)\n}",
            "for e in f.X({a: 1})\n L(e)",
            "if f.X({a: 1}) {\n L(1)\n} else if g({b: 2})\n L(2)\nelse\n L(3)",
            "while f.X({a: 1}) {\n L(1)\n}",
        ] {
            assert_eq!(parse(src).unwrap_or_else(|e| panic!("{src}: {e}")).len(), 1, "{src}");
        }
    }

    #[test]
    fn inline_brace_does_not_confuse_strings_or_nesting() {
        let items = parse("if (1) {\n s := \"a{b}c\"\n}").unwrap();
        assert!(matches!(items[0], Item::Stmt(Stmt::If { .. })));
        let items = parse("if (1) {\nif (1) {\nx := 1\n}\n}").unwrap();
        match &items[0] {
            Item::Stmt(Stmt::If { then_body, .. }) => {
                assert_eq!(code(then_body).len(), 1);
                assert!(matches!(code(then_body)[0], Stmt::If { .. }));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parse_errors_report_the_line_number() {
        let err = parse("x := 1\nz := )\n").unwrap_err();
        assert!(err.starts_with("line 2:"), "unexpected message: {err}");
        let err = parse("x := 1\ny := 2\nz := )\n").unwrap_err();
        assert!(err.starts_with("line 3:"), "unexpected message: {err}");
        // Also when more lines follow, consumed or not by the failing parser.
        for bad in ["z := )", "}", "F(a := )) {", "class A {\n?\n}"] {
            let err = parse(&format!("x := 1\n{bad}\ny := 2\ny := 3\n")).unwrap_err();
            let want = if bad.starts_with("class") { 3 } else { 2 };
            assert!(err.starts_with(&format!("line {want}:")), "{bad}: {err}");
        }
    }

    #[test]
    fn parses_named_arrow_functions() {
        let src = "F(a, b := Max(1, 2)) => a + b ; nota\n\
                   G() =>\n  n := { Call: (this, k) => this.%k% := {} }\n\
                   class C {\n  static D(x) => x * 2\n  E() => 7\n}\n";
        let items = parse(src).unwrap();
        let returns = |f: &Function| matches!(f.body[..], [Stmt::Line(_), Stmt::Return(Some(_))]);
        assert!(matches!(&items[0], Item::Function(f)
            if f.name == "F" && f.params.len() == 2 && returns(f)));
        assert!(matches!(&items[1], Item::Function(f) if f.name == "G" && returns(f)));
        assert!(matches!(&items[2], Item::Class(c) if c.methods.len() == 2
            && c.methods[0].is_static && c.methods.iter().all(|m| returns(&m.func))));
    }

    #[test]
    fn parses_function_definition() {
        let src = "Add(a, b := 1) {\n  return a + b\n}\n";
        let items = parse(src).unwrap();
        match &items[0] {
            Item::Function(f) => {
                assert_eq!(f.name, "Add");
                assert_eq!(f.params.len(), 2);
                assert!(f.params[1].default.is_some());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_index_expressions() {
        let items = parse("x := arr[1]\narr[2] := \"hi\"\n").unwrap();
        assert!(matches!(items[0], Item::Stmt(Stmt::Assign { .. })));
        assert!(matches!(
            items[1],
            Item::Stmt(Stmt::Assign {
                target: AssignTarget::Index(..),
                ..
            })
        ));
    }

    #[test]
    fn parses_bare_call_statements() {
        let items = parse("Foo(1, 2)\n").unwrap();
        match &items[0] {
            Item::Stmt(Stmt::Call { name, args }) => {
                assert_eq!(name, "Foo");
                assert_eq!(args.len(), 2);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_function_with_brace_on_next_line() {
        let items = parse("Add(a, b)\n{\n  return a + b\n}\nAdd(1, 2)\n").unwrap();
        assert!(matches!(items[0], Item::Function(_)));
        assert!(matches!(items[1], Item::Stmt(Stmt::Call { .. })));
    }

    #[test]
    fn parses_try_catch_finally() {
        let src = "try {\n  Throw \"boom\"\n} catch Error as e {\n  MsgBox e\n} finally {\n  Ready := 1\n}\n";
        let items = parse(src).unwrap();
        match &items[0] {
            Item::Stmt(Stmt::Try {
                catches,
                finally_body,
                ..
            }) => {
                assert_eq!(catches.len(), 1);
                let catch = &catches[0];
                assert_eq!(catch.class.as_deref(), Some("Error"));
                assert_eq!(catch.var.as_deref(), Some("e"));
                assert_eq!(code(&catch.body).len(), 1);
                assert_eq!(code(finally_body.as_ref().unwrap()).len(), 1);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn assignment_expression_and_implicit_concat_parse() {
        // WindowSpy.ahk: oGui.Add("Text","w320",(txt := "Focused") ":")
        let e = parse_expr_str("(v := \"x\") \":\"").unwrap();
        assert!(matches!(e, Expr::Binary(op, _, _) if op == "."));
        let e2 = parse_expr_str("\"ahk_id \" oGui.hwnd").unwrap();
        assert!(matches!(e2, Expr::Binary(op, _, _) if op == "."));
        assert!(parse("g.Add(\"Text\",,(v := \"x\") \":\")\n").is_ok());
    }

    #[test]
    fn word_operators_and_or_parse_as_boolean_ops() {
        let e = parse_expr_str("a = 1 or a = 2").unwrap();
        assert!(matches!(e, Expr::Binary(op, _, _) if op == "||"));
        let e = parse_expr_str("a = 1 and b = 2").unwrap();
        assert!(matches!(e, Expr::Binary(op, _, _) if op == "&&"));
    }

    #[test]
    fn omitted_call_arguments_parse_as_omitted() {
        // WindowSpy.ahk: oGui.Add("Text",,"Window Title, Class and Process:")
        let items = parse("g.Add(\"Text\",,\"Window Title\")\n").unwrap();
        match &items[0] {
            Item::Stmt(Stmt::Expr(Expr::MethodCall(_, name, args))) => {
                assert_eq!(name, "Add");
                assert_eq!(args.len(), 3);
                assert_eq!(args[1], Expr::Omitted);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn byref_output_variables_parse() {
        // WindowSpy.ahk: WinGetClientPos(&x_temp, &y_temp2,,,"ahk_id " ...)
        let items = parse("WinGetPos &x, &y\n").unwrap();
        match &items[0] {
            Item::Stmt(Stmt::Call { name, args }) => {
                assert_eq!(name, "WinGetPos");
                assert_eq!(args.len(), 2);
                assert!(matches!(&args[0], Expr::Ref(v) if v == "x"));
                assert!(matches!(&args[1], Expr::Ref(v) if v == "y"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_reference_is_to_a_variable() {
        assert!(parse("WinGetPos &arr[1]\n").unwrap_err().ends_with("\"&\" requires a variable."));
    }

    #[test]
    fn what_reads_well_but_ahk_refuses() {
        let error = |src: &str| parse_checked(src, &|_| None).err().unwrap_or_default();
        let bad = "Unexpected operator following literal string.\n  Specifically: ";
        assert_eq!(error("x := \"5\" + 1"), format!("line 1: {bad}+ 1"));
        assert_eq!(error("x := y.z ?? 1"), "line 1: Syntax error.\n  Specifically: ?? 1");
        assert_eq!(error("x := y?"), "line 1: Missing operand.\n  Specifically: ?");
        for src in ["x := a + y ?? 1", "x := a < not y", "throw unset", "x := -unset", "F() {\nreturn (y?)\n}"] {
            assert!(error(src).ends_with("Syntax error."), "{src}: {}", error(src));
        }
        for src in ["x := y ?? 1", "x := a && y ?? 1", "x := a and ++y", "x := ++y ** 2", "F(y?, unset)", "F(unset*)", "x := F(y?) 1", "x := (y?)", "x := \"a\" . 1"] {
            assert_eq!(error(src), "", "{src}");
        }
    }

    #[test]
    fn a_header_waits_for_its_statement() {
        let error = |src: &str| parse_checked(src, &|_| None).err().unwrap_or_default();
        assert_eq!(error("if x"), "line 1: Unexpected \"If\"");
        assert_eq!(error("switch x"), "line 1: Unexpected \"Switch\"");
        assert_eq!(error("switch x\nF()"), "");
        assert_eq!(error("if x\n y := 1\nelse"), "line 3: Unexpected \"Else\"");
        assert_eq!(error("if x\nF() {\n}"), "line 2: Unexpected function");
        assert_eq!(error("F() {\nloop\n}"), "line 3: Unexpected \"}\"");
        assert_eq!(error("F() {\nF7::y\n}"), "line 2: Hotkeys/hotstrings are not allowed inside functions or classes.\n  Specifically: F7::y");
        // Outside of the functions they can be in a block.
        let items = parse("if x {\nF7::y := 1\nclass Z {\n}\n}\nz := 1").unwrap();
        assert!(matches!(items.as_slice(), [Item::Stmt(_), Item::Hotkey { .. }, Item::Class(_), Item::Stmt(_)]), "{items:?}");
    }

    #[test]
    fn the_object_of_a_call_goes_on_in_the_next_lines() {
        let join = |src: &str| join_continuations(src.lines().map(String::from).collect()).0;
        assert_eq!(join("F {\n a: 1\n}"), ["F { a: 1 }"]);
        assert_eq!(join("for x in\ny\nF()"), ["for x in y", "F()"]);
        assert_eq!(join("class A {\nP {\nget {\n}\n}\n}").len(), 6);
    }

    #[test]
    fn super_and_isset_are_not_plain_names() {
        let error = |src: &str| parse_checked(src, &|_| None).err().unwrap_or_default();
        assert_eq!(error("x := [super]"), "line 1: Syntax error.\n  Specifically: super]");
        assert_eq!(error("super.x()"), "line 1: \"Super\" is valid only inside a class.\n  Specifically: super.x()");
        assert_eq!(error("class A {\nM() {\nreturn super.M()\n}\nx := super.y\n}"), "");
        assert!(error("class A {\nM() {\nf := () => super.x\n}\n}").contains("only inside a class"));
        assert_eq!(error("y := isset(a.b) ; c"), "line 1: IsSet requires a variable.\n  Specifically: isset(a.b)");
        assert_eq!(error("y := isset(a)"), "");
    }

    #[test]
    fn try_without_catch_or_finally_is_allowed() {
        // AHK v2: a bare `try` is legal and suppresses runtime errors.
        let items = parse("try {\n  Throw \"x\"\n}\n").unwrap();
        assert!(matches!(
            &items[0],
            Item::Stmt(Stmt::Try { body, catches, finally_body, .. })
                if code(body).len() == 1 && catches.is_empty() && finally_body.is_none()
        ));
    }

    #[test]
    fn try_accepts_single_statement_on_same_line() {
        // Forma usada por el WindowSpy.ahk oficial de AHK v2.
        let src = "try TraySetIcon \"inc\\spy.ico\"\ntry DllCall(\"Foo\", \"ptr\", -4)\nReady := 1\n";
        let items = parse(src).unwrap();
        assert_eq!(items.len(), 3);
        match &items[0] {
            Item::Stmt(Stmt::Try { body, .. }) => {
                assert_eq!(body.len(), 1);
                assert!(matches!(
                    &body[0],
                    Stmt::Call { name, args } if name == "TraySetIcon" && args.len() == 1
                ));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(&items[2], Item::Stmt(Stmt::Assign { .. })));
    }

    #[test]
    fn try_single_statement_still_attaches_catch() {
        let items = parse("try Foo()\ncatch as e {\n  MsgBox e\n}\n").unwrap();
        assert_eq!(items.len(), 1);
        assert!(matches!(
            &items[0],
            Item::Stmt(Stmt::Try { body, catches, .. })
                if body.len() == 1 && catches.len() == 1
        ));
    }

    #[test]
    fn try_single_control_statement_parses_block() {
        let items = parse("try if (x) {\n  Ok := 1\n}\n").unwrap();
        assert!(matches!(
            &items[0],
            Item::Stmt(Stmt::Try { body, .. })
                if body.len() == 1 && matches!(&body[0], Stmt::If { .. })
        ));
    }
}

/// Labels may start with a digit.
fn is_label(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || !c.is_ascii())
}

/// What follows `Goto`: a name as it is, or an expression in parentheses.
fn parse_goto(rest: &str) -> Result<Stmt, String> {
    if rest.is_empty() {
        return Err("\"Goto\" requires at least 1 parameter.\n  Specifically: Goto".into());
    }
    if let Some(inner) = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        if inner.trim().is_empty() {
            return Err("\"Goto\" requires at least 1 parameter.\n  Specifically: Goto()".into());
        }
        return Ok(Stmt::Goto(match parse_expr_str(inner)? {
            Expr::Int(n) => Expr::Str(n.to_string()),
            other => other,
        }));
    }
    if rest.starts_with([':', '.', '=', '(']) {
        return Err("The following reserved word must not be used as a variable name:\n\"Goto\"".into());
    }
    if rest.contains(',') {
        return Err(format!("\"Goto\" accepts at most 1 parameter.\n  Specifically: Goto {rest}"));
    }
    Ok(Stmt::Goto(Expr::Str(rest.into())))
}
