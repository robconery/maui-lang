//! Lexer. Splits a file into lines, each with an indent and a list of tokens,
//! then nests the lines by indentation.

use crate::diag::{Diag, Source, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum T {
    /// A lowercase word: a keyword, a name or a case.
    Word(String),
    /// A capitalised word: a module, type or port name.
    Cap(String),
    /// A word directly followed by a colon: `from:`.
    Label(String),
    Int(i64),
    Str(String),
    Sym(&'static str),
    Comma,
    Dot,
}

impl T {
    pub fn show(&self) -> String {
        match self {
            T::Word(w) | T::Cap(w) => w.clone(),
            T::Label(w) => format!("{w}:"),
            T::Int(n) => n.to_string(),
            T::Str(s) => format!("\"{s}\""),
            T::Sym(s) => s.to_string(),
            T::Comma => ",".into(),
            T::Dot => ".".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tok {
    pub t: T,
    pub col: usize,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub no: usize,
    pub indent: usize,
    pub toks: Vec<Tok>,
    /// For a `note` line, the text after the keyword.
    pub note: Option<String>,
}

impl Line {
    pub fn span(&self) -> Span {
        Span::new(self.no, self.indent + 1)
    }
    pub fn first_word(&self) -> Option<&str> {
        match self.toks.first().map(|t| &t.t) {
            Some(T::Word(w)) => Some(w.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub line: Line,
    pub children: Vec<Node>,
}

const SYMS: [&str; 12] = ["==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "=", "|"];

pub fn lex_line(src: &Source, no: usize, raw: &str) -> Result<Option<Line>, Diag> {
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let chars: Vec<char> = raw.chars().collect();
    let mut indent = 0;
    while indent < chars.len() && (chars[indent] == ' ' || chars[indent] == '\t') {
        if chars[indent] == '\t' {
            return Err(src.error(
                Span::new(no, indent + 1),
                "tabs are not allowed",
                "indent with two spaces per level",
            ));
        }
        indent += 1;
    }
    if indent % 2 != 0 {
        return Err(src.error(
            Span::new(no, indent + 1),
            "indentation is not a multiple of two spaces",
            "indent each level by exactly two spaces",
        ));
    }
    let rest: String = chars[indent..].iter().collect();
    // A line that starts with `note` is a comment, unless `note` names a value there, as in
    // `note with state: archived`, `note == other`, or `note` alone, for a parameter named
    // after a Note type. `and` and `or` stay comment words: `note or use the other port`.
    let names_value = rest == "note"
        || rest.strip_prefix("note ").is_some_and(|after| {
            let after = after.trim_start();
            ["with ", "== ", "!= ", "<= ", ">= ", "+ ", "* ", "/ "]
                .iter()
                .any(|w| after.starts_with(w))
        });
    if !names_value && (rest == "note" || rest.starts_with("note ")) {
        let text = rest.strip_prefix("note").unwrap().trim().to_string();
        return Ok(Some(Line {
            no,
            indent,
            toks: vec![Tok {
                t: T::Word("note".into()),
                col: indent + 1,
            }],
            note: Some(text),
        }));
    }
    let mut toks = Vec::new();
    let mut i = indent;
    while i < chars.len() {
        let c = chars[i];
        let col = i + 1;
        let at = Span::new(no, col);
        if c == ' ' {
            i += 1;
            continue;
        }
        if c == '\t' {
            return Err(src.error(at, "tabs are not allowed", "use a single space between words"));
        }
        if "(){}[];".contains(c) {
            return Err(src.error(
                at,
                format!("`{c}` is not part of the language"),
                "remove it; name an intermediate value with `let` instead of grouping",
            ));
        }
        if c.is_ascii_lowercase() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let w: String = chars[start..i].iter().collect();
            if i < chars.len() && chars[i] == ':' {
                i += 1;
                toks.push(Tok { t: T::Label(w), col });
            } else {
                toks.push(Tok { t: T::Word(w), col });
            }
            continue;
        }
        if c.is_ascii_uppercase() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let w: String = chars[start..i].iter().collect();
            if i < chars.len() && chars[i] == '_' {
                return Err(src.error(
                    at,
                    format!("`{w}_` mixes a capitalised name with snake_case"),
                    "capitalise module and type names without underscores, as in `LineItem`",
                ));
            }
            toks.push(Tok { t: T::Cap(w), col });
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let digits: String = chars[start..i].iter().collect();
            if i + 1 < chars.len() && (chars[i] == ',' || chars[i] == '_') && chars[i + 1].is_ascii_digit() {
                let mut j = i;
                while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == ',' || chars[j] == '_') {
                    j += 1;
                }
                let whole: String = chars[start..j].iter().filter(|c| c.is_ascii_digit()).collect();
                return Err(src.error(at, "numbers have no separators", format!("write `{whole}`")));
            }
            if i < chars.len() && (chars[i].is_ascii_alphabetic() || chars[i] == '.') {
                return Err(src.error(
                    at,
                    "a number runs into a word",
                    "put a space after the number; numbers are whole, with no decimal point",
                ));
            }
            let n: i64 = digits
                .parse()
                .map_err(|_| src.error(at, "this number is too large", "use a number below 9223372036854775808"))?;
            toks.push(Tok { t: T::Int(n), col });
            continue;
        }
        if c == '"' {
            let start = i + 1;
            let mut j = start;
            while j < chars.len() && chars[j] != '"' {
                j += 1;
            }
            if j >= chars.len() {
                return Err(src.error(at, "this text has no closing quote", "end the text with `\"`"));
            }
            toks.push(Tok {
                t: T::Str(chars[start..j].iter().collect()),
                col,
            });
            i = j + 1;
            continue;
        }
        if c == ',' {
            toks.push(Tok { t: T::Comma, col });
            i += 1;
            continue;
        }
        if c == '.' {
            toks.push(Tok { t: T::Dot, col });
            i += 1;
            continue;
        }
        if c == ':' {
            return Err(src.error(
                at,
                "a colon must follow a label directly",
                "write the label and colon together, as in `from: account`",
            ));
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        if let Some(s) = SYMS.iter().find(|s| s.len() == 2 && **s == two) {
            toks.push(Tok { t: T::Sym(s), col });
            i += 2;
            continue;
        }
        if let Some(s) = SYMS.iter().find(|s| s.len() == 1 && s.starts_with(c)) {
            toks.push(Tok { t: T::Sym(s), col });
            i += 1;
            continue;
        }
        if c == '\'' || c == '\u{2019}' {
            return Err(src.error(
                at,
                "an apostrophe can only appear inside double-quoted text",
                "leave it out of names, as in `example someone elses note`",
            ));
        }
        return Err(src.error(
            at,
            format!("`{c}` is not part of the language"),
            "remove it; see the reference for the operators: + - * / == != < <= > >=",
        ));
    }
    Ok(Some(Line {
        no,
        indent,
        toks,
        note: None,
    }))
}

/// Lex a whole file and nest its lines by indentation.
pub fn lex(src: &Source) -> Result<Vec<Node>, Vec<Diag>> {
    let mut lines = Vec::new();
    let mut errs = Vec::new();
    for (i, raw) in src.lines.iter().enumerate() {
        match lex_line(src, i + 1, raw) {
            Ok(Some(l)) => lines.push(l),
            Ok(None) => {}
            Err(d) => errs.push(d),
        }
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    // Nest by indentation.
    let mut roots: Vec<Node> = Vec::new();
    let mut stack: Vec<Node> = Vec::new();
    for line in lines {
        while let Some(top) = stack.last() {
            if top.line.indent >= line.indent {
                let done = stack.pop().unwrap();
                attach(&mut stack, &mut roots, done);
            } else {
                break;
            }
        }
        let expected = stack.last().map(|n| n.line.indent + 2).unwrap_or(0);
        if line.indent > expected {
            errs.push(src.error(
                line.span(),
                "this line is indented more than one level past the line above",
                format!("indent it by {expected} spaces"),
            ));
            continue;
        }
        stack.push(Node {
            line,
            children: Vec::new(),
        });
    }
    while let Some(done) = stack.pop() {
        attach(&mut stack, &mut roots, done);
    }
    if errs.is_empty() {
        Ok(roots)
    } else {
        Err(errs)
    }
}

fn attach(stack: &mut [Node], roots: &mut Vec<Node>, n: Node) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(n),
        None => roots.push(n),
    }
}
