//! Line tokenizer for the AHK v2 subset.

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Ident(String),
    Number(i64),
    /// A literal written with a decimal point or an exponent: `5.0`, `1e3`.
    Float(f64),
    Str(String),
    Op(String),
    /// Adjacent `.` used for property access (`obj.prop`), unlike the spaced
    /// concat operator (`a . b`). Whitespace is dropped, so this is decided
    /// while scanning: no space before, an identifier character after.
    Dot,
    LParen,
    RParen,
    Comma,
    Eof,
}

/// Longest first: `>>>=` must not be read as `>>` `>=`.
/// `++`/`--` only when written together: `a - -b` stays a subtraction.
const LONG_OPS: [&str; 33] = [
    ">>>=", "!==", "<<=", ">>=", ">>>", "**=", "//=", "??=", ":=", "==", "!=", "<=", ">=", "&&", "||", "??",
    "//", "..", "+=", "-=", "*=", "/=", ".=", "=>", "++", "--", "<<", ">>", "**", "&=", "|=",
    "^=", "~=",
];

/// Words that take an expression after them, so `word (x)` is not a concat.
fn is_keyword(word: &str) -> bool {
    const WORDS: [&str; 16] = [
        "and", "or", "not", "in", "is", "if", "while", "return", "until", "throw", "case",
        "switch", "for", "loop", "else", "contains",
    ];
    WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// Tokenize one logical line. `;` after a space starts a comment.
pub fn tokenize(line: &str) -> Result<Vec<Token>, String> {
    tokenize_at(line).map(|(toks, _)| toks)
}

/// [`tokenize`], and the character where each token is.
pub fn tokenize_at(line: &str) -> Result<(Vec<Token>, Vec<usize>), String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut at = Vec::new();
    let mut i = 0;
    let wrong = |message: &str, i: usize| Err(crate::explain::about(message, &chars[i..].iter().collect::<String>()));

    while i < chars.len() {
        let c = chars[i];
        // A value right after another, as in `"a"b`.
        let value = c.is_alphanumeric() || matches!(c, '_' | '"' | '\'');
        let after = i > 0 && (matches!(chars[i - 1], '"' | '\'' | ')' | ']' | '}') || matches!(c, '"' | '\'') && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_'));
        let step = i > 1 && chars[i - 1] == chars[i - 2] && matches!(chars[i - 1], '+' | '-') && out.len() > 1
            && match &out[out.len() - 2] {
                Token::Ident(w) => !["and", "or", "is", "not", "in", "contains"].iter().any(|o| w.eq_ignore_ascii_case(o)),
                other => *other == Token::RParen || *other == Token::Op("%".into()),
            };
        if value && (after || step) {
            return wrong("Missing space or operator before this.", i);
        }
        if matches!(c, '"' | '\'') && matches!(out.last(), Some(Token::Op(op)) if op == ".") && !chars[i - 1].is_whitespace() {
            return wrong("Illegal character in expression.", i);
        }
        let from = i;
        match c {
            ' ' | '\t' | '\r' => {
                i += 1;
            }
            ';' if i == 0 || chars[i - 1].is_whitespace() => break,
            ';' => return wrong("Illegal character in expression.", i),
            c if (c == '%' || c.is_alphabetic() || c == '_')
                && open_percents(&out) % 2 == 0
                && mixed_name(&chars, i).is_some() =>
            {
                let end = mixed_name(&chars, i).unwrap_or(i + 1);
                if joins_percent(&out) && chars[i - 1].is_whitespace() {
                    out.push(Token::Op(".".into()));
                }
                push_mixed_name(&chars[i..end], &mut out)?;
                i = end;
            }
            '%' => {
                // `"n=" %name%` joins; a `%` that closes, or one stuck to the
                // word before it, does not.
                let opens = open_percents(&out) % 2 == 0;
                if opens && joins_percent(&out) && chars[i - 1].is_whitespace() {
                    out.push(Token::Op(".".into()));
                }
                out.push(Token::Op("%".into()));
                i += 1;
            }
            '(' => {
                // AHK v2: `s (x)` with a space is concatenation, `s(x)` a call.
                // Not for the first word of the line (`MsgBox (x)` is command
                // syntax) nor after a keyword (`return (x)`, `x and (y)`).
                if i > 0 && chars[i - 1].is_whitespace() && out.len() >= 2 {
                    if let Some(Token::Ident(prev)) = out.last() {
                        if !is_keyword(prev) {
                            out.push(Token::Op(".".into()));
                        }
                    }
                }
                // `v[1](5)`, `F()(5)`: pegado a un `]` o `)` llama al resultado;
                // con espacio concatena. La marca la lee `parse_postfix`.
                let closes = matches!(out.last(), Some(Token::RParen))
                    || matches!(out.last(), Some(Token::Op(op)) if op == "]")
                    // `%nombre%(5)`: el `%` que cierra es el par de la línea.
                    || (matches!(out.last(), Some(Token::Op(op)) if op == "%")
                        && out.iter().filter(|t| matches!(t, Token::Op(op) if op == "%")).count() % 2 == 0);
                if closes && !chars[i - 1].is_whitespace() {
                    out.push(Token::Op("call".into()));
                }
                out.push(Token::LParen);
                i += 1;
            }
            ')' => {
                out.push(Token::RParen);
                i += 1;
            }
            ',' => {
                out.push(Token::Comma);
                i += 1;
            }
            '"' | '\'' => {
                let quote = c;
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < chars.len() {
                    let ch = chars[i];
                    if ch == '`' && i + 1 < chars.len() {
                        s.push(unescape(chars[i + 1]));
                        i += 2;
                        continue;
                    }
                    if ch == quote {
                        closed = true;
                        i += 1;
                        break;
                    }
                    s.push(ch);
                    i += 1;
                }
                if !closed {
                    return Err(crate::explain::unbalanced(line).unwrap_or_default());
                }
                out.push(Token::Str(s));
            }
            // `.5` where a value may start; in `a.5` it is a property.
            c if c.is_ascii_digit()
                || c == '.'
                    && chars.get(i + 1).is_some_and(char::is_ascii_digit)
                    && !(i > 0 && (chars[i - 1].is_alphanumeric() || matches!(chars[i - 1], '_' | ')' | ']' | '}' | '"' | '\'' | '%'))) =>
            {
                let start = i;
                // `0x` / `0X` = hexadecimal, `0b` / `0B` = binario. Sin esto
                // `0x41424344` se lexeaba como el número `0` seguido del
                // identificador `x41424344` y el valor se perdía en silencio.
                if c == '0' && i + 1 < chars.len() {
                    if matches!(chars[i + 1], 'x' | 'X') {
                        i += 2;
                        let digits = i;
                        while i < chars.len() && chars[i].is_ascii_hexdigit() {
                            i += 1;
                        }
                        if i == digits || chars.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_') {
                            return Err(number_name(&chars, start));
                        }
                        // Those that do not fit are lost, as in AHK.
                        let value = chars[digits..i].iter().fold(0u64, |n, c| n.wrapping_mul(16) + u64::from(c.to_digit(16).unwrap_or(0)));
                        out.push(Token::Number(value as i64));
                        at.push(from);
                        continue;
                    }
                }
                let mut points = 0;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' && points == 0 && !chars.get(i + 1).is_some_and(|c| c.is_alphabetic() || *c == '_')) {
                    points += usize::from(chars[i] == '.');
                    i += 1;
                }
                // `1e3`, `2.5E-2`: the exponent used to be lexed as the name
                // `e3`, so `1e3` silently became `1` (implicit concatenation).
                if matches!(chars.get(i), Some('e' | 'E')) {
                    let sign = usize::from(matches!(chars.get(i + 1), Some('+' | '-')));
                    if chars.get(i + 1 + sign).is_some_and(|c| c.is_ascii_digit()) {
                        i += 1 + sign;
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                if chars.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_') {
                    return Err(number_name(&chars, start));
                }
                let text: String = chars[start..i].iter().collect();
                out.push(if text.contains(['.', 'e', 'E']) {
                    Token::Float(text.parse().map_err(|_| format!("invalid number `{text}`"))?)
                } else {
                    // More digits than fit: the highest one, as AHK does.
                    Token::Number(text.parse().unwrap_or(i64::MAX))
                });
            }
            c if c.is_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                out.push(Token::Ident(chars[start..i].iter().collect()));
            }
            '.' if i > 0
                && chars.get(i + 1).is_some_and(|c| {
                    c.is_alphabetic() || *c == '_' || *c == '%'
                }) =>
            {
                // `obj.prop`, `obj .prop` and `obj.%prop%` are property access;
                // `a . b` with a space after the dot is concatenation.
                out.push(Token::Dot);
                i += 1;
            }
            // `obj.14`: a property whose name is a number.
            '.' if i > 0
                && !chars[i - 1].is_whitespace()
                && matches!(out.last(), Some(Token::Ident(_) | Token::Float(_)))
                && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()) =>
            {
                out.push(Token::Dot);
                let start = i + 1;
                i = start;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                out.push(Token::Ident(chars[start..i].iter().collect()));
            }
            _ => {
                // `a.`, `a.(b)`: stuck to what is before, and no name after.
                if c == '.' && i > 0 && !chars[i - 1].is_whitespace() && chars.get(i + 1).is_none_or(|c| !matches!(c, '=' | '.' | '"' | '\'' | '0'..='9')) && chars[i - 1] != '.' {
                    return wrong("Syntax error.", i);
                }
                let rest: String = chars[i..(i + 4).min(chars.len())].iter().collect();
                if let Some(op) = LONG_OPS.iter().find(|op| rest.starts_with(**op)) {
                    out.push(Token::Op(op.to_string()));
                    i += op.len();
                } else {
                    out.push(Token::Op(c.to_string()));
                    i += 1;
                }
            }
        }
        at.resize(out.len(), from);
    }
    out.push(Token::Eof);
    at.push(chars.len());
    Ok((out, at))
}

/// `1a`: the whole word.
fn number_name(chars: &[char], start: usize) -> String {
    let word: String = chars[start..].iter().take_while(|c| c.is_alphanumeric() || matches!(**c, '_' | '.')).collect();
    format!("This variable name starts with a number, which is not allowed:\n\"{word}\"")
}

fn open_percents(out: &[Token]) -> usize {
    out.iter().filter(|t| matches!(t, Token::Op(op) if op == "%")).count()
}

/// Whether a `%name%` after these tokens, with a space between, is joined.
fn joins_percent(out: &[Token]) -> bool {
    match out.last() {
        Some(Token::Ident(prev)) => out.len() >= 2 && !is_keyword(prev),
        Some(Token::Str(_) | Token::Number(_) | Token::Float(_) | Token::RParen) => true,
        Some(Token::Op(op)) => op == "]" || op == "%",
        _ => false,
    }
}

/// Where the `%` that closes the one at `at` is.
fn closing_percent(chars: &[char], at: usize) -> Option<usize> {
    let (mut depth, mut quote, mut i) = (0, None, at + 1);
    while i < chars.len() {
        match (chars[i], quote) {
            ('`', Some(_)) => i += 1,
            (c, Some(q)) => {
                if c == q {
                    quote = None
                }
            }
            (c @ ('"' | '\''), None) => quote = Some(c),
            ('(' | '[' | '{', None) => depth += 1,
            (')' | ']' | '}', None) => depth -= 1,
            ('%', None) if depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// The end of a name made of text and `%expr%` stuck together (`a%i%_x`), if
/// one starts at `from`. A plain name or a single `%expr%` is not one.
fn mixed_name(chars: &[char], from: usize) -> Option<usize> {
    let (mut i, mut parts, mut dynamic) = (from, 0, false);
    while let Some(&c) = chars.get(i) {
        if c == '%' {
            i = closing_percent(chars, i)? + 1;
            dynamic = true;
        } else if c.is_alphanumeric() || c == '_' {
            while chars.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_') {
                i += 1;
            }
        } else {
            break;
        }
        parts += 1;
    }
    (dynamic && parts > 1).then_some(i)
}

/// `a%i%_x` becomes `%("a" . (i) . "_x")%`.
fn push_mixed_name(chars: &[char], out: &mut Vec<Token>) -> Result<(), String> {
    out.push(Token::Op("%".into()));
    out.push(Token::LParen);
    let mut i = 0;
    while i < chars.len() {
        if i > 0 {
            out.push(Token::Op(".".into()));
        }
        if chars[i] == '%' {
            let end = closing_percent(chars, i).ok_or("missing `%`")?;
            let mut inner = tokenize(&chars[i + 1..end].iter().collect::<String>())?;
            inner.pop();
            out.push(Token::LParen);
            out.append(&mut inner);
            out.push(Token::RParen);
            i = end + 1;
        } else {
            let start = i;
            while i < chars.len() && chars[i] != '%' {
                i += 1;
            }
            out.push(Token::Str(chars[start..i].iter().collect()));
        }
    }
    out.push(Token::RParen);
    out.push(Token::Op("%".into()));
    Ok(())
}

/// Remove `/* ... */` block comments from a whole source file, and turn each
/// continuation section (`"` + `(` ... `)`) into a one-line string. Both need
/// to see the whole file and to know which quotes are open.
///
/// Block comments may span lines and sit in the middle of an expression, as in
/// AHK v2. The replacement is one space per character and newlines are kept, so
/// every line keeps its original number and column: parser diagnostics and
/// `A_LineNumber` stay correct.
///
/// A `/*` inside a string literal or after a `;` line comment does not open a
/// block comment. `//` is integer division here, never a comment.
pub fn strip_block_comments(src: &str) -> Result<String, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    // Newlines swallowed by a continuation section: they go after its line.
    let mut owed = 0;
    // Where the code of the current line ends in `out`, if a comment follows.
    let mut comment = None;

    while i < chars.len() {
        let c = chars[i];
        if c == '\n' && owed > 0 {
            out.push_str(&"\n".repeat(owed));
            owed = 0;
        }

        match c {
            '\n' => {
                if let Some((text, end, lines)) = code_section(&chars, i) {
                    out.truncate(comment.take().unwrap_or(out.len()));
                    out.truncate(out.trim_end_matches([' ', '\t', '\r']).len());
                    out.push_str(&text);
                    i = end;
                    owed += lines;
                    continue;
                }
                comment = None;
                out.push('\n');
                i += 1;
            }
            // String literals are copied verbatim so a `/*` inside one is not
            // mistaken for a comment.
            '"' | '\'' => {
                let quote = c;
                out.push(c);
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    if ch == '`' && i + 1 < chars.len() {
                        out.push(ch);
                        out.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    // A comment, even here: AHK looks for them first.
                    if ch == ';' && matches!(chars[i - 1], ' ' | '\t') {
                        while i < chars.len() && chars[i] != '\n' {
                            i += 1;
                        }
                        continue;
                    }
                    if ch == quote {
                        out.push(ch);
                        i += 1;
                        break;
                    }
                    // Unterminated string: a continuation section, or an
                    // error that `tokenize` will report.
                    if ch == '\n' || (ch == '\r' && chars.get(i + 1) == Some(&'\n')) {
                        let Some((text, end, lines)) = continuation_section(&chars, i, quote)
                        else {
                            break;
                        };
                        // Not a comment: it is text of the section.
                        out.push_str(&text.replace(" ;", " `;").replace("\t;", "\t`;"));
                        i = end;
                        owed += lines;
                        continue;
                    }
                    out.push(ch);
                    i += 1;
                }
            }
            // Line comment: copied untouched, so a `/*` in it is just text.
            ';' if i == 0 || chars[i - 1].is_whitespace() => {
                comment.get_or_insert(out.len());
                while i < chars.len() && chars[i] != '\n' {
                    out.push(chars[i]);
                    i += 1;
                }
            }
            // Only what begins a line opens one, and it ends with the line that
            // begins or ends with `*/`.
            '/' if chars.get(i + 1) == Some(&'*') && out.rsplit('\n').next().is_none_or(|l| l.trim().is_empty()) => {
                let mut first = true;
                loop {
                    let end = (i..chars.len()).find(|k| chars[*k] == '\n').unwrap_or(chars.len());
                    let text: String = chars[i..end].iter().collect();
                    let begins = !first && text.trim_start().starts_with("*/");
                    let ends = text.trim_end().ends_with("*/") && text.trim().len() > 3 - usize::from(!first);
                    if begins {
                        // What follows is code.
                        let skip = text.chars().take_while(|c| c.is_whitespace()).count() + 2;
                        out.extend(std::iter::repeat_n(' ', skip));
                        i += skip;
                        break;
                    }
                    i = end;
                    if ends || i >= chars.len() {
                        break;
                    }
                    out.push('\n');
                    i += 1;
                    first = false;
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }

    Ok(out)
}

/// Continuation section that is code: its lines are added to the line before.
/// Without options it is the same as an expression in parentheses, unless a
/// string goes on in the next line.
fn code_section(chars: &[char], at: usize) -> Option<(String, usize, usize)> {
    let head: String = chars[at + 1..].iter().take_while(|&&c| c != '\n').collect();
    let options = head.trim().strip_prefix('(')?;
    // `\0`: no quote is open.
    let (text, end, lines) = continuation_section(chars, at, '\0')?;
    let mut out = String::with_capacity(text.len());
    let (mut quote, mut split, mut before) = (None, false, ' ');
    let mut it = text.chars();
    while let Some(c) = it.next() {
        match (c, quote) {
            ('\n', None) => out.push(' '),
            ('\n', Some(_)) => {
                out.push_str("`n");
                split = true;
            }
            (';', None) if options.is_empty() && before.is_whitespace() => return None,
            ('`', None) => out.extend(it.next().map(unescape)),
            ('`', Some(_)) => {
                out.push(c);
                out.extend(it.next());
            }
            _ => {
                quote = match quote {
                    None if c == '"' || c == '\'' => Some(c),
                    Some(q) if q == c => None,
                    q => q,
                };
                out.push(c);
            }
        }
        before = c;
    }
    (split || !options.is_empty()).then_some((out, end, lines))
}

/// Continuation section inside an open string. `at` is the end of the line
/// where the string was left open; the next line must be `(` plus options.
/// Returns the text ready to sit between the quotes (its quotes escaped), the
/// index after the closing `)` and how many newlines were consumed.
fn continuation_section(chars: &[char], at: usize, quote: char) -> Option<(String, usize, usize)> {
    let line_at = |start: usize| -> (String, usize) {
        let end = (start..chars.len()).find(|&k| chars[k] == '\n').unwrap_or(chars.len());
        (chars[start..end].iter().collect(), end)
    };
    let start = (at..chars.len()).find(|&k| chars[k] == '\n')? + 1;
    let (head, mut end) = line_at(start);
    let options = head.trim().strip_prefix('(')?;
    if options.contains(')') {
        return None;
    }
    let mut join = if quote == '\0' { "\n" } else { "`n" }.to_string();
    let (mut ltrim, mut rtrim, mut comments, mut literal) = (None, true, false, false);
    for option in options.split_whitespace() {
        if option.starts_with(';') {
            break;
        }
        match option.to_ascii_lowercase().as_str() {
            "ltrim" => ltrim = Some(true),
            "ltrim0" => ltrim = Some(false),
            "rtrim0" => rtrim = false,
            "comments" | "comment" | "com" | "c" => comments = true,
            "`" => literal = true,
            low if low.starts_with("join") => {
                join = option[4..].replace(quote, &format!("`{quote}"));
            }
            _ => return None,
        }
    }
    let mut body: Vec<String> = Vec::new();
    let mut indent: Option<usize> = None;
    let mut newlines = 1;
    loop {
        if end >= chars.len() {
            return None;
        }
        let next = end + 1;
        newlines += 1;
        let (line, line_end) = line_at(next);
        end = line_end;
        let trimmed = line.trim_start();
        let lead = line.chars().count() - trimmed.chars().count();
        if trimmed.starts_with(')') {
            return Some((body.join(&join), next + lead + 1, newlines));
        }
        if comments && trimmed.starts_with(';') {
            continue;
        }
        // By default every line loses the indentation of the first one.
        let cut = match ltrim {
            Some(true) => lead,
            Some(false) => 0,
            None => lead.min(*indent.get_or_insert(lead)),
        };
        let mut text: String = line.trim_end_matches('\r').chars().skip(cut).collect();
        if comments {
            if let Some(k) = text.find(" ;").or_else(|| text.find("\t;")) {
                text.truncate(k);
            }
        }
        if rtrim {
            text.truncate(text.trim_end().len());
        }
        let mut escaped = String::with_capacity(text.len());
        let mut it = text.chars();
        while let Some(ch) = it.next() {
            if ch == '`' && literal {
                escaped.push_str("``");
            } else if ch == '`' {
                escaped.push(ch);
                escaped.extend(it.next());
            } else {
                if ch == quote {
                    escaped.push('`');
                }
                escaped.push(ch);
            }
        }
        body.push(escaped);
    }
}

fn unescape(c: char) -> char {
    match c {
        's' => ' ',
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'b' => '\u{8}',
        'a' => '\u{7}',
        'v' => '\u{B}',
        'f' => '\u{C}',
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_sections_keep_the_line_numbers() {
        let src = "a := \"\r\n(Join`s\r\n x /* \"y\"\r\n  z\r\n) w\"\r\nb := 1\r\n";
        let out = strip_block_comments(src).unwrap();
        assert_eq!(out.lines().next().unwrap(), "a := \"x /* `\"y`\"`s z w\"");
        assert_eq!(out.lines().nth(5).unwrap(), "b := 1");
        // Running it twice (CLI and parser) changes nothing.
        assert_eq!(strip_block_comments(&out).unwrap(), out);
        // The same without an open quote: the lines are code.
        let code = strip_block_comments("a :=  ; note\n(Join`s\n \"x\n  y\" 1\n)\nb").unwrap();
        assert_eq!(code, "a :=\"x`s y\" 1\n\n\n\n\nb");
        assert_eq!(strip_block_comments("a :=\n(\n 1\n)").unwrap(), "a :=\n(\n 1\n)");
        // `(x)` after an open quote is not a section; nor is one never closed.
        for bad in ["a := \"\n(x)\nb", "a := \"\n(\nb"] {
            assert_eq!(strip_block_comments(bad).unwrap(), bad);
        }
    }

    #[test]
    fn scientific_notation_is_one_number() {
        for (src, n) in [("1e3", 1000.0), ("2.5E-2", 0.025), ("1e+2", 100.0)] {
            assert_eq!(tokenize(src).unwrap(), vec![Token::Float(n), Token::Eof], "{src}");
        }
        // `1e` with no digits is a bad name.
        assert!(tokenize("1e").unwrap_err().starts_with("This variable name starts with a number"));
    }

    #[test]
    fn tokenizes_a_call() {
        let t = tokenize(r#"Send "hi" ; comment"#).unwrap();
        assert_eq!(t[0], Token::Ident("Send".into()));
        assert_eq!(t[1], Token::Str("hi".into()));
        assert_eq!(t[2], Token::Eof);
    }

    #[test]
    fn tokenizes_operators() {
        let t = tokenize("x := 1 + 2").unwrap();
        assert_eq!(t[0], Token::Ident("x".into()));
        assert_eq!(t[1], Token::Op(":=".into()));
        assert_eq!(t[2], Token::Number(1));
        assert_eq!(t[3], Token::Op("+".into()));
    }

    #[test]
    fn tokenizes_strict_not_equal() {
        let t = tokenize("a !== b").unwrap();
        assert_eq!(t[1], Token::Op("!==".into()));
    }

    #[test]
    fn handles_escaped_quotes() {
        let t = tokenize("\"a`\"b\"").unwrap();
        assert_eq!(t[0], Token::Str("a\"b".into()));
        // Two in a row are not one, as in v1.
        assert!(tokenize(r#""a""b""#).is_err());
    }

    #[test]
    fn block_comments_are_removed_and_lines_preserved() {
        let src = "/*\nLinea de codigo 1\nLinea de codigo 2\n*/\nx := 1\n";
        let out = strip_block_comments(src).unwrap();
        // Same number of lines, so diagnostics keep pointing at the real line.
        assert_eq!(out.lines().count(), src.lines().count());
        assert!(out.contains("x := 1"));
        assert!(!out.contains("Linea de codigo"));
        assert_eq!(tokenize(out.lines().nth(4).unwrap()).unwrap()[0], Token::Ident("x".into()));
    }

    #[test]
    fn a_block_comment_only_starts_a_line() {
        let src = "x := 1 + /* nota */ 2\n";
        assert_eq!(strip_block_comments(src).unwrap(), src);
    }

    #[test]
    fn comment_markers_inside_strings_and_line_comments_are_literal() {
        // A `/*` inside a string is data, not a comment opener.
        let out = strip_block_comments(r#"Send "a /* b""#).unwrap();
        assert_eq!(out, r#"Send "a /* b""#);
        // A `/*` after `;` belongs to the line comment and must not swallow the
        // following lines.
        let src = "; ver /* raro\nx := 1\n";
        let out = strip_block_comments(src).unwrap();
        assert_eq!(out, src);
    }

    #[test]
    fn a_block_comment_never_closed_reaches_the_end() {
        assert_eq!(strip_block_comments("x := 1\n/*\nsin cierre\n").unwrap().trim(), "x := 1");
    }
}
