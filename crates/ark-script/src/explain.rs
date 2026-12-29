//! What AutoHotkey v2 says of a line it cannot read. It runs only once the
//! parser has refused the line, so it never changes what a script does.

use crate::lexer::{tokenize_at, Token};

/// `message` and where it is, as the parser gives its errors.
pub fn about(message: &str, text: &str) -> String {
    format!("{message}\n  Specifically: {text}")
}

/// Whether a message is already one of AutoHotkey (those of the parser itself
/// start in lowercase).
fn told(error: &str) -> bool {
    error.starts_with(|c: char| c.is_ascii_uppercase() || c == '"')
}

/// The brackets and quotes of a whole line, which AutoHotkey looks at first.
pub fn unbalanced(line: &str) -> Option<String> {
    let line = line.trim();
    // `} else {`: these braces are of blocks.
    let inner = line.strip_prefix('}').unwrap_or(line);
    let mut open: Vec<char> = Vec::new();
    let mut chars = inner.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' | '\'' => loop {
                match chars.next() {
                    Some((_, '`')) => _ = chars.next(),
                    Some((_, end)) if end == c => break,
                    Some(_) => {}
                    None => return Some(about(&format!("Missing {}", if c == '"' { "\"\"\"" } else { "\"'\"" }), line)),
                }
            },
            '{' if open.is_empty() && inner[i + 1..].trim().is_empty() => {}
            '(' | '[' | '{' => open.push(c),
            ')' | ']' | '}' => {
                let closes = |o: char| matches!((o, c), ('(', ')') | ('[', ']') | ('{', '}'));
                match open.pop() {
                    Some(o) if closes(o) => {}
                    Some(o) => return Some(about(&format!("Missing \"{}\" before \"{c}\"", closer(o)), line)),
                    None => return Some(about(&format!("Unexpected \"{c}\""), line)),
                }
            }
            _ => {}
        }
    }
    open.pop().map(|o| about(&format!("Missing \"{}\"", closer(o)), line))
}

fn closer(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        _ => '}',
    }
}

/// The error of an expression. `end`: what follows it (the `)` that a call
/// written without parentheses gets).
pub fn explain(text: &str, end: &str, error: String) -> String {
    if error.starts_with("Missing comma") || error.starts_with("Missing parameter") {
        // The parameters of `(a b) => ...`.
        let head = text.rfind("=>").map(|at| text[..at].trim_end());
        let from = head.and_then(|h| h.rfind('(').map(|open| &h[open..]));
        return from.filter(|_| !error.contains('\n')).map_or(error.clone(), |list| about(&error, list));
    }
    if told(&error) {
        return error;
    }
    walk(text.trim_start(), end).unwrap_or_else(|| "Syntax error.".into())
}

/// Whether the operand at `i` ends in a call: `f(1)`, `x.y()`.
fn calls(toks: &[Token], mut i: usize) -> bool {
    let is = |i: usize, w: &str| matches!(toks.get(i), Some(Token::Op(o)) if o == w);
    let mut call = false;
    let first = i;
    while let Some(tok) = toks.get(i) {
        match tok {
            Token::Ident(_) if !call || matches!(toks.get(i.wrapping_sub(1)), Some(Token::Dot)) => call = false,
            Token::Dot => {}
            Token::LParen | Token::Op(_) if i > first && (*tok == Token::LParen || is(i, "call") || is(i, "[")) => {
                call = !is(i, "[");
                let mut depth = 0;
                i += usize::from(is(i, "call"));
                while i < toks.len() {
                    match &toks[i] {
                        Token::LParen => depth += 1,
                        Token::RParen => depth -= 1,
                        _ if is(i, "[") || is(i, "{") => depth += 1,
                        _ if is(i, "]") || is(i, "}") => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                    i += 1;
                }
            }
            _ => return call,
        }
        i += 1;
    }
    call
}

/// What reads well but AutoHotkey does not take: where, its message, and
/// whether it says from where.
pub fn misplaced(toks: &[Token]) -> Option<(usize, &'static str, bool)> {
    let op = |i: usize| match toks.get(i) {
        Some(Token::Op(o)) => o.as_str(),
        Some(Token::Comma) => ",",
        Some(Token::RParen) => ")",
        Some(Token::LParen) => "(",
        Some(Token::Dot) => "member",
        Some(Token::Eof) | None => "end",
        _ => "",
    };
    if op(0) == "??=" {
        return Some((0, "Syntax error.", true));
    }
    let mut bare = None;
    for i in 1..toks.len() {
        let word = |k: usize, w: &str| matches!(&toks[k], Token::Ident(n) if n.eq_ignore_ascii_case(w)) && (k == 0 || toks[k - 1] != Token::Dot);
        // `a = not b`: it cannot be the right side of what binds more.
        if word(i, "not") && matches!(&toks[i - 1], Token::Op(o) if matches!(o.as_str(), "+" | "-" | "*" | "/" | "//" | "." | "<<" | ">>" | ">>>" | "&" | "^" | "|" | "=" | "==" | "!=" | "!==" | "<" | ">" | "<=" | ">=" | "~=" | "!" | "~"))
            && bare.is_none()
        {
            if op(i - 1) == "~=" {
                return Some((i, "Syntax error.", true));
            }
            bare = Some((i, "Syntax error.", false));
        }
        // `unset` is only a whole value: never part of an operation.
        if (word(i, "unset") || i == 1 && word(0, "unset")) && bare.is_none() {
            let at = if word(i, "unset") { i } else { 0 };
            // `(unset, a)`, unless they are parameters.
            let group = at > 0 && op(at - 1) == "(" && op(at + 1) == "," && (at < 2 || op(at - 2) != "call" && !matches!(toks[at - 2], Token::Ident(_)));
            let maybe = op(at + 1) == "?" && !matches!(op(at + 2), ")" | "," | "]" | "}" | "end");
            let before = at == 0 || word(at - 1, "and") || word(at - 1, "or")
                || matches!(op(at - 1), "(" | "," | "[" | ":" | "?" | "??" | "&&" | "||" | "~=" | ":=")
                || op(at - 1) == "=>" && op(at + 1) == "~=";
            if !before && op(at - 1) != "member" || !(op(at + 1) == "*" && matches!(op(at + 2), ")" | "]")) && !matches!(op(at + 1), "end" | ")" | "," | "]" | "}" | ":" | "~=" | "?" | ":=" | "member" | "call" | "(" | "[") || group || maybe {
                bare = Some((at, "Syntax error.", false));
            }
        }
        if matches!(toks[i - 1], Token::Str(_)) && matches!(op(i), "+" | "-" | "*" | "**" | "**=" | "&" | "!" | "~" | "++" | "--") {
            return Some((i, "Unexpected operator following literal string.", true));
        }
        let maybe = op(i) == "?" && matches!(op(i + 1), ")" | "," | "]" | "}" | "end" | ":");
        if !maybe && !matches!(op(i), "??" | "??=") {
            continue;
        }
        // Only a variable can have no value.
        let variable = match &toks[i - 1] {
            Token::Ident(name) => {
                (i < 2 || toks[i - 2] != Token::Dot) && !["true", "false", "unset"].iter().any(|w| name.eq_ignore_ascii_case(w))
            }
            Token::Op(o) if o == "%" => {
                let open = (0..i - 1).rev().find(|k| op(*k) == "%");
                open.is_none_or(|k| k == 0 || toks[k - 1] != Token::Dot)
            }
            Token::Op(o) if !matches!(o.as_str(), "]" | "}" | "++" | "--") => continue,
            Token::LParen | Token::Comma => continue,
            _ => false,
        };
        if maybe && op(i + 1) == "end" && !variable || op(i) == "??=" && variable {
            return Some((i, "Missing operand.", true));
        }
        if !variable {
            return Some((i, "Syntax error.", true));
        }
        if i < 2 || !matches!(toks[i - 1], Token::Ident(_)) {
            continue;
        }
        // And not as part of an operation: `a + y ?? 1`.
        let fine = match &toks[i - 2] {
            Token::LParen | Token::Comma => true,
            Token::Ident(word) => word.eq_ignore_ascii_case("and") || word.eq_ignore_ascii_case("or"),
            Token::Op(o) => match o.as_str() {
                "&&" | "||" | "~=" | "++" | "--" | ":" | "?" | "??" | "[" | "{" | "%" | "call" => true,
                "=>" => !maybe,
                "&" => i == 2 || matches!(op(i - 3), "(" | "," | "[" | ":" | "?" | ":=" | "??" | "&&" | "||"),
                ":=" => true,
                o => !maybe && o.ends_with('=') && !matches!(o, "=" | "==" | "!=" | "!==" | "<=" | ">="),
            },
            _ => false,
        };
        // `(y?)` neither: `(y?) + 1`.
        let closed = (i + 1..toks.len()).find(|k| op(*k) != ")").unwrap_or(i + 1);
        let used = maybe && op(i + 1) == ")" && toks[i - 2] == Token::LParen
            && (i < 3 || op(i - 3) != "call" && !matches!(&toks[i - 3], Token::Ident(name) if !["and", "or", "not", "is"].iter().any(|w| name.eq_ignore_ascii_case(w))))
            && !matches!(op(closed), "end" | "," | ":" | "]" | "}" | "=>");
        if (!fine || used) && bare.is_none() {
            bare = Some((i, "Syntax error.", false));
        }
    }
    bare
}

#[derive(Clone, Copy, PartialEq)]
enum Last {
    /// Nothing yet, or what separates one value from another.
    Start,
    /// An operator that waits for a value, and where it is.
    Op(usize),
    /// A value; whether it can be assigned.
    Value(bool),
}

fn walk(text: &str, end: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let (toks, at) = match tokenize_at(text) {
        Ok(found) => found,
        Err(e) => return told(&e).then_some(e),
    };
    let from = |i: usize| format!("{}{end}", chars[i.min(chars.len())..].iter().collect::<String>());
    let syntax = |i: usize| Some(about("Syntax error.", &from(i)));
    if let Some((i, message, true)) = misplaced(&toks) {
        return Some(about(message, &from(at.get(i).copied().unwrap_or(chars.len()))));
    }
    if let Some(i) = open_percent(&chars) {
        return Some(about("Missing ending \"%\"", &from(i)));
    }
    let op = |i: usize| match toks.get(i) {
        Some(Token::Op(op)) => op.as_str(),
        Some(Token::Comma) => ",",
        Some(Token::LParen) => "(",
        Some(Token::RParen) => ")",
        Some(Token::Dot) => "member",
        Some(Token::Eof) | None => "end",
        _ => "",
    };
    let mut last = Last::Start;
    // The open brackets, each with the `?` that wait for their `:`.
    let mut open: Vec<(&str, Vec<usize>, bool)> = vec![("", Vec::new(), false)];
    let mut i = 0;
    while i < toks.len() {
        let here = at.get(i).copied().unwrap_or(chars.len());
        let waits = !matches!(last, Last::Value(_));
        let word = match &toks[i] {
            Token::Ident(w) => w.to_ascii_lowercase(),
            _ => String::new(),
        };
        let missing = |last| match last {
            Last::Op(o) => Some(about("Missing operand.", &from(o))),
            _ => syntax(here),
        };
        match &toks[i] {
            Token::Ident(_) if matches!(word.as_str(), "in" | "contains") => return Some(about("Unexpected reserved word.", &from(here))),
            Token::Ident(_) if matches!(word.as_str(), "and" | "or" | "is") => {
                if waits {
                    return missing(last);
                }
                if word == "is" && matches!(&toks[i + 1], Token::Ident(w) if w.eq_ignore_ascii_case("not")) {
                    return Some("Syntax error.".into());
                }
                last = Last::Op(here);
            }
            Token::Ident(_) if word == "not" => {
                if !waits {
                    return syntax(here);
                }
                last = Last::Op(here);
            }
            Token::Ident(_) if word == "unset" && !matches!(op(i + 1), ")" | "," | "]" | "}" | ":" | "end") => return Some("Syntax error.".into()),
            Token::Ident(_) => last = Last::Value(op(i + 1) != "("),
            Token::Number(_) | Token::Float(_) | Token::Str(_) => last = Last::Value(false),
            Token::Dot => {
                if waits || !matches!(toks.get(i + 1), Some(Token::Ident(_))) && op(i + 1) != "%" {
                    return syntax(here);
                }
                // The name after it is part of the value.
                if op(i + 1) != "%" {
                    i += 1;
                    last = Last::Value(op(i + 1) != "(");
                }
            }
            Token::LParen => {
                open.push(("(", Vec::new(), !waits && here > 0 && !chars[here - 1].is_whitespace()));
                last = Last::Start;
            }
            Token::Comma | Token::RParen | Token::Eof => {
                let (_, asks, call) = open.last()?;
                if let Some(q) = asks.last() {
                    return Some(about("A \"?\" is missing its \":\"", &from(*q)));
                }
                match last {
                    Last::Op(_) => return missing(last),
                    Last::Start if !*call && toks[i] != Token::Eof && op(i + 1) != "=>" => return syntax(here),
                    _ => {}
                }
                match &toks[i] {
                    Token::Comma => last = Last::Start,
                    Token::RParen => {
                        // `(x) := 1` is fine; `f(x) := 1` and `(a + b) := 1`, no.
                        let result = i > 1 && matches!(&toks[i - 2], Token::Op(o) if !matches!(o.as_str(), "%" | "]"));
                        last = Last::Value(!*call && !result && last == Last::Value(true));
                        open.pop();
                    }
                    _ => return None,
                }
            }
            Token::Op(o) => match o.as_str() {
                "call" => {}
                "%" => {
                    // To the one that closes it.
                    i += 1;
                    while i < toks.len() && op(i) != "%" {
                        i += 1;
                    }
                    last = Last::Value(true);
                }
                "[" => {
                    open.push(("[", Vec::new(), true));
                    last = Last::Start;
                }
                "{" => {
                    if !waits {
                        return Some("Unexpected \"{\"".into());
                    }
                    if op(i + 1) == "}" {
                        i += 1;
                        last = Last::Value(false);
                    } else {
                        open.push(("{", Vec::new(), false));
                        match key(&toks, i + 1) {
                            Ok(next) => i = next,
                            Err(e) => return Some(e.into()),
                        }
                        last = Last::Start;
                    }
                }
                "]" | "}" => {
                    let (kind, asks, _) = open.last()?;
                    if let Some(q) = asks.last() {
                        return Some(about("A \"?\" is missing its \":\"", &from(*q)));
                    }
                    if *kind == "{" && last == Last::Start {
                        return Some("Syntax error.".into());
                    }
                    if let Last::Op(_) = last {
                        return missing(last);
                    }
                    open.pop();
                    last = Last::Value(o == "]");
                }
                "?" => {
                    if waits {
                        return missing(last);
                    }
                    if op(i + 1) == "." || op(i + 1) == "end" {
                        return missing(Last::Op(here));
                    }
                    let inside = op(i + 1) == ":" && !open.last()?.1.is_empty();
                    if !inside && !matches!(op(i + 1), ")" | "," | "]" | "}") {
                        open.last_mut()?.1.push(here);
                        last = Last::Start;
                    }
                }
                ":" => {
                    let (kind, asks, _) = open.last_mut()?;
                    if asks.pop().is_none() {
                        return Some(if *kind == "{" { "Invalid property name in object literal." } else { "A \":\" is missing its \"?\"" }.into());
                    }
                    if let Last::Op(_) = last {
                        return missing(last);
                    }
                    last = Last::Start;
                }
                "++" | "--" => match last {
                    Last::Value(true) => last = Last::Value(false),
                    Last::Value(false) => return Some(about("Invalid assignment.", &from(here))),
                    _ if !matches!(toks.get(i + 1), Some(Token::Ident(_))) && op(i + 1) != "%" && op(i + 1) != "(" || calls(&toks, i + 1) => {
                        return Some(about("Invalid assignment.", &from(here)));
                    }
                    // `++ a ++`.
                    _ if matches!(op(i + 2), "++" | "--") => return Some(about("Invalid assignment.", &from(here))),
                    _ => {}
                },
                "&" if waits => {
                    let name = matches!(toks.get(i + 1), Some(Token::Ident(_))) && !matches!(op(i + 2), "member" | "(" | "[");
                    if !name && op(i + 1) != "%" {
                        return Some("\"&\" requires a variable.".into());
                    }
                }
                "-" | "+" | "!" | "~" if waits => last = Last::Op(here),
                "!" | "~" => return syntax(here),
                // The `*` of `F(args*)`.
                "*" if !waits && matches!(op(i + 1), ")" | "]") => {}
                "=>" => last = Last::Start,
                o if o.ends_with('=') && !matches!(o, "=" | "==" | "!=" | "!==" | "<=" | ">=" | "~=") => match last {
                    Last::Value(true) => last = Last::Start,
                    _ => return Some(about("Invalid assignment.", &from(here))),
                },
                ".." => return syntax(here),
                "@" | "#" | "$" | "\\" | "`" => return Some(about("Illegal character in expression.", &from(here))),
                _ if waits => return missing(last),
                "." if !chars.get(here + 1).is_some_and(|c| c.is_whitespace()) => return syntax(here),
                _ => last = Last::Op(here),
            },
        }
        // The next property of an object.
        if toks.get(i) == Some(&Token::Comma) && open.last()?.0 == "{" && op(i + 1) != "}" {
            match key(&toks, i + 1) {
                Ok(next) => i = next,
                Err(e) => return Some(e.into()),
            }
        }
        i += 1;
    }
    None
}

/// Where the `:` of the property that starts at `i` is.
fn key(toks: &[Token], i: usize) -> Result<usize, &'static str> {
    let mut depth = 0;
    let end = (i..toks.len()).find(|n| match &toks[*n] {
        Token::LParen => {
            depth += 1;
            false
        }
        Token::RParen => {
            depth -= 1;
            false
        }
        Token::Comma | Token::Eof => depth == 0,
        Token::Op(op) => depth == 0 && matches!(op.as_str(), ":" | "}"),
        _ => false,
    });
    let Some(end) = end.filter(|n| matches!(&toks[*n], Token::Op(op) if op == ":")) else {
        return Err("Missing \"propertyname:\" in object literal.");
    };
    match &toks[i..end] {
        [] => Err("Syntax error."),
        [Token::Ident(_) | Token::Number(_)] => Ok(end),
        [Token::Op(first), .., Token::Op(last)] if first == "%" && last == "%" => Ok(end),
        _ => Err("Invalid property name in object literal."),
    }
}

/// Where the word with a `%` that nothing closes begins.
fn open_percent(chars: &[char]) -> Option<usize> {
    let (mut opened, mut quote, mut i) = (None, None, 0);
    while i < chars.len() {
        match (chars[i], quote) {
            ('`', Some(_)) => i += 1,
            (c, Some(q)) if c == q => quote = None,
            (_, Some(_)) => {}
            (c @ ('"' | '\''), None) => quote = Some(c),
            ('%', None) => opened = if opened.is_some() { None } else { Some(i) },
            _ => {}
        }
        i += 1;
    }
    let mut start = opened?;
    while start > 0 && (chars[start - 1].is_alphanumeric() || matches!(chars[start - 1], '_' | '%')) {
        start -= 1;
    }
    Some(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_autohotkey_says() {
        for (text, end, wanted) in [
            ("x := * 2", "", "Syntax error.\n  Specifically: * 2"),
            ("x := a <> b", "", "Missing operand.\n  Specifically: <> b"),
            ("x := 1 ? 2", "", "A \"?\" is missing its \":\"\n  Specifically: ? 2"),
            ("x := 1 : 2", "", "A \":\" is missing its \"?\""),
            ("x := {a 1}", "", "Missing \"propertyname:\" in object literal."),
            ("x := {a: 1 b: 2}", "", "Invalid property name in object literal."),
            ("x := a%b", "", "Missing ending \"%\"\n  Specifically: a%b"),
            (". y", ")", "Syntax error.\n  Specifically: . y)"),
            ("f(a*, b*)", "", "Missing operand.\n  Specifically: *, b*)"),
            ("x := @", "", "Illegal character in expression.\n  Specifically: @"),
            ("f(x) := 1", "", "Invalid assignment.\n  Specifically: := 1"),
        ] {
            assert_eq!(explain(text, end, "x".into()), wanted, "{text}");
        }
        assert_eq!(unbalanced("x := [1, 2)").unwrap(), "Missing \"]\" before \")\"\n  Specifically: x := [1, 2)");
        assert_eq!(unbalanced("x := 'abc").unwrap(), "Missing \"'\"\n  Specifically: x := 'abc");
        assert_eq!(unbalanced("} else {"), None);
    }
}
