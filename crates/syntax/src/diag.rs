//! Diagnostics. Every error points at a source line and ends with a one-line fix.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Span {
    pub line: usize,
    pub col: usize,
}

impl Span {
    pub fn new(line: usize, col: usize) -> Self {
        Span { line, col }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diag {
    pub level: Level,
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub msg: String,
    pub fix: String,
    pub source: String,
    /// Extra lines shown under the source line, such as the input that broke a contract.
    pub notes: Vec<String>,
}

impl Diag {
    pub fn is_error(&self) -> bool {
        self.level == Level::Error
    }

    pub fn note(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.notes
            .extend(text.lines().filter(|l| !l.trim().is_empty()).map(|l| l.trim().to_string()));
        self
    }
}

impl fmt::Display for Diag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.level {
            Level::Error => "error",
            Level::Warning => "warning",
        };
        let num = self.line.to_string();
        let pad = " ".repeat(num.len());
        writeln!(f, "{kind}: {}", self.msg)?;
        writeln!(f, "{pad}--> {}:{}:{}", self.file, self.line, self.col)?;
        writeln!(f, "{pad} |")?;
        writeln!(f, "{num} | {}", self.source)?;
        writeln!(f, "{pad} | {}^", " ".repeat(self.col.saturating_sub(1)))?;
        for n in &self.notes {
            writeln!(f, "{pad} = {n}")?;
        }
        write!(f, "{pad} = fix: {}", self.fix)
    }
}

/// A source file: its path and its lines, used to build diagnostics.
#[derive(Debug, Clone)]
pub struct Source {
    pub path: String,
    pub text: String,
    pub lines: Vec<String>,
}

impl Source {
    pub fn new(path: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let lines = text.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect();
        Source {
            path: path.into(),
            text,
            lines,
        }
    }

    pub fn diag(&self, level: Level, span: Span, msg: impl Into<String>, fix: impl Into<String>) -> Diag {
        let source = self.lines.get(span.line.saturating_sub(1)).cloned().unwrap_or_default();
        Diag {
            level,
            file: self.path.clone(),
            line: span.line,
            col: span.col.max(1),
            msg: msg.into(),
            fix: fix.into(),
            source,
            notes: Vec::new(),
        }
    }

    pub fn error(&self, span: Span, msg: impl Into<String>, fix: impl Into<String>) -> Diag {
        self.diag(Level::Error, span, articles(&msg.into()), articles(&fix.into()))
    }

    pub fn warning(&self, span: Span, msg: impl Into<String>, fix: impl Into<String>) -> Diag {
        self.diag(Level::Warning, span, articles(&msg.into()), articles(&fix.into()))
    }
}

/// "a Int" reads wrong: type names are filled into messages, so fix the article afterwards.
fn articles(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("a ") {
        let starts_word = i == 0 || !rest.as_bytes()[i - 1].is_ascii_alphanumeric();
        let next = rest[i + 2..].chars().next();
        out.push_str(&rest[..i]);
        if starts_word && matches!(next, Some('A' | 'E' | 'I' | 'O')) {
            out.push_str("an ");
        } else {
            out.push_str("a ");
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

/// The candidate closest to a misspelled word, if one is close enough to be a likely typo.
/// Used for "did you mean" fixes, so an agent can correct the line without guessing.
pub fn closest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let limit = (word.chars().count() / 3).max(1);
    candidates
        .into_iter()
        .filter(|c| *c != word)
        .map(|c| (distance(word, c), c))
        // A word that is the start of a candidate counts too: `do` for `does`.
        .filter(|(d, c)| *d <= limit || (word.len() >= 2 && c.starts_with(word)))
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// Edit distance, counting a swap of two neighbouring letters as one edit.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    d[0] = (0..=b.len()).collect();
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    d[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::closest;

    #[test]
    fn closest_finds_typos_and_ignores_strangers() {
        let words = ["requires", "ensures", "example", "does"];
        assert_eq!(closest("require", words), Some("requires"));
        assert_eq!(closest("ensrues", words), Some("ensures"));
        assert_eq!(closest("do", words), Some("does"));
        assert_eq!(closest("hello", words), None);
        assert_eq!(closest("does", words), None);
    }
}
