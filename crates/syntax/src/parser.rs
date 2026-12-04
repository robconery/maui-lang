//! Parser. Works on the nested lines from the lexer: the first word of a line decides
//! what the line is, and the indented lines beneath it are its block.

use crate::ast::*;
use crate::diag::{closest, Diag, Source, Span};
use crate::lexer::{lex, Line, Node, Tok, T};

/// Words that can never be used as a name.
pub const KEYWORDS: &[&str] = &[
    "module",
    "owns",
    "uses",
    "port",
    "query",
    "command",
    "returns",
    "reads",
    "writes",
    "expects",
    "requires",
    "ensures",
    "example",
    "given",
    "then",
    "does",
    "let",
    "when",
    "otherwise",
    "with",
    "is",
    "as",
    "and",
    "or",
    "not",
    "of",
    "for",
    "each",
    "in",
    "every",
    "has",
    "plus",
    "up",
    "none",
    "rejected",
    "because",
    "true",
    "false",
    "before",
    "result",
    "actor",
];

/// Words that cannot be labels.
pub const NOT_LABELS: &[&str] = &["with", "is", "as", "and", "or", "not"];

const OP_ORDER: &[&str] = &["returns", "reads", "writes", "expects", "requires", "ensures", "example", "does"];

pub fn is_keyword(w: &str) -> bool {
    KEYWORDS.contains(&w)
}

pub fn parse(src: &Source) -> Result<Module, Vec<Diag>> {
    let nodes = lex(src)?;
    let mut errs = Vec::new();
    let mut iter = nodes.into_iter().peekable();
    // Skip leading notes.
    let mut lead_notes = Vec::new();
    while let Some(n) = iter.peek() {
        if n.line.note.is_some() {
            lead_notes.push(iter.next().unwrap());
        } else {
            break;
        }
    }
    let first = match iter.next() {
        Some(n) => n,
        None => {
            return Err(vec![src.error(
                Span::new(1, 1),
                "this file is empty",
                "start the file with `module Name`",
            )])
        }
    };
    if first.line.first_word() != Some("module") {
        return Err(vec![src.error(
            first.line.span(),
            "a file must start with `module`",
            "make the first line `module Name`, named after the file",
        )]);
    }
    let mut module = parse_module_header(src, &first)?;
    for n in iter {
        match n.line.first_word() {
            Some("note") => module.items.push(Item::Note(n.line.note.clone().unwrap_or_default())),
            Some("query") | Some("command") => match parse_op(src, &n) {
                Ok(op) => module.items.push(Item::Op(op)),
                Err(mut e) => errs.append(&mut e),
            },
            Some("module") => errs.push(src.error(
                n.line.span(),
                "a file holds exactly one module",
                "move this module into its own file",
            )),
            Some("actor") => errs.push(src.error(n.line.span(), "`actor` arrives in v1", "use a module with a storage port for now")),
            other => errs.push(src.error(
                n.line.span(),
                "a line at the left margin must start with `query` or `command`",
                match other.and_then(|w| closest(w, ["query", "command"])) {
                    Some(k) => format!("change `{}` to `{k}`", other.unwrap_or_default()),
                    None => "indent this line under the operation it belongs to".into(),
                },
            )),
        }
    }
    if errs.is_empty() {
        Ok(module)
    } else {
        Err(errs)
    }
}

fn name_of(t: &Tok, line: usize) -> Name {
    Name {
        text: t.t.show(),
        span: Span::new(line, t.col),
    }
}

fn parse_module_header(src: &Source, node: &Node) -> Result<Module, Vec<Diag>> {
    let mut p = P::new(src, &node.line);
    p.expect_word("module").map_err(|e| vec![e])?;
    let name = p.cap("a module name, as in `module Account`").map_err(|e| vec![e])?;
    p.end().map_err(|e| vec![e])?;
    let mut header = Vec::new();
    let mut errs = Vec::new();
    for child in &node.children {
        match parse_header_item(src, child) {
            Ok(h) => header.push(h),
            Err(mut e) => errs.append(&mut e),
        }
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    Ok(Module {
        name,
        header,
        items: Vec::new(),
    })
}

fn parse_header_item(src: &Source, node: &Node) -> Result<HeaderItem, Vec<Diag>> {
    let line = &node.line;
    let one = |e: Diag| vec![e];
    match line.first_word() {
        Some("note") => Ok(HeaderItem::Note(line.note.clone().unwrap_or_default())),
        Some("owns") => {
            let mut p = P::new(src, line);
            p.next();
            let name = p.cap("the owned type's name, as in `owns Account`").map_err(one)?;
            if p.peek_word("as") {
                p.next();
                let ty = p.type_expr().map_err(one)?;
                p.end().map_err(one)?;
                if let Some(c) = node.children.iter().find(|c| c.line.note.is_none()) {
                    return Err(one(src.error(
                        c.line.span(),
                        "a type declared with `as` has no fields",
                        "remove the fields or drop `as` from the `owns` line",
                    )));
                }
                return Ok(HeaderItem::Owns(Owns {
                    name,
                    def: TypeDef::As(ty),
                    span: line.span(),
                }));
            }
            p.end().map_err(one)?;
            let fields = parse_fields(src, &node.children)?;
            if fields.is_empty() {
                return Err(one(src.error(
                    line.span(),
                    format!("`owns {}` has no fields", name.text),
                    "indent its fields beneath it, one `name Type` per line, or write `owns Name as Int`",
                )));
            }
            Ok(HeaderItem::Owns(Owns {
                name,
                def: TypeDef::Fields(fields),
                span: line.span(),
            }))
        }
        Some("uses") => {
            let mut p = P::new(src, line);
            p.next();
            let mut names = vec![p.cap("a module name, as in `uses Money`").map_err(one)?];
            while p.eat_comma() {
                names.push(p.cap("a module name after the comma").map_err(one)?);
            }
            p.end().map_err(one)?;
            no_children(src, node).map_err(one)?;
            Ok(HeaderItem::Uses(names, line.span()))
        }
        Some("port") => {
            let mut p = P::new(src, line);
            p.next();
            let name = p.cap("a port name, as in `port Ledger`").map_err(one)?;
            p.end().map_err(one)?;
            let mut ops = Vec::new();
            for c in &node.children {
                if c.line.note.is_some() {
                    continue;
                }
                ops.push(parse_port_op(src, c).map_err(one)?);
            }
            if ops.is_empty() {
                return Err(one(src.error(
                    line.span(),
                    format!("port {} lists no operations", name.text),
                    "indent the operations this module needs beneath it, as in `query find id`",
                )));
            }
            Ok(HeaderItem::Port(PortDecl {
                name,
                ops,
                span: line.span(),
            }))
        }
        Some(w) if w == "query" || w == "command" => Err(one(src.error(
            line.span(),
            format!("`{w}` is indented under the module header"),
            "move operations to the left margin",
        ))),
        other => Err(one(src.error(
            line.span(),
            "a module header line must start with `owns`, `uses`, `port` or `note`",
            match other.and_then(|w| closest(w, ["owns", "uses", "port", "note"])) {
                Some(k) => format!("change `{}` to `{k}`", other.unwrap_or_default()),
                None => "move this line into an operation, or start it with one of those keywords".into(),
            },
        ))),
    }
}

fn no_children(src: &Source, node: &Node) -> Result<(), Diag> {
    if let Some(c) = node.children.iter().find(|c| c.line.note.is_none()) {
        return Err(src.error(c.line.span(), "nothing can be indented under this line", "remove the indentation"));
    }
    Ok(())
}

fn parse_fields(src: &Source, nodes: &[Node]) -> Result<Vec<Field>, Vec<Diag>> {
    let mut out = Vec::new();
    for n in nodes {
        if n.line.note.is_some() {
            continue;
        }
        let mut p = P::new(src, &n.line);
        let name = match p.next_tok() {
            Some(Tok { t: T::Word(w), col }) if !is_keyword(&w) => Name {
                text: w,
                span: Span::new(n.line.no, col),
            },
            _ => {
                return Err(vec![src.error(
                    n.line.span(),
                    "a field line is a snake_case name followed by a type",
                    "write it as `name Type`, as in `balance Money`",
                )])
            }
        };
        let ty = p.type_expr().map_err(|e| vec![e])?;
        p.end().map_err(|e| vec![e])?;
        let sub = parse_fields(src, &n.children)?;
        out.push(Field { name, ty, sub });
    }
    Ok(out)
}

fn parse_port_op(src: &Source, node: &Node) -> Result<PortOp, Diag> {
    let mut p = P::new(src, &node.line);
    let kind = match p.word() {
        Some(ref w) if w == "query" => OpKind::Query,
        Some(ref w) if w == "command" => OpKind::Command,
        _ => {
            return Err(src.error(
                node.line.span(),
                "a port lists only `query` and `command` lines",
                "start this line with `query` or `command`",
            ))
        }
    };
    let name = p.op_name()?;
    let params = p.params()?;
    p.end()?;
    let mut returns = None;
    for c in &node.children {
        if c.line.note.is_some() {
            continue;
        }
        let mut q = P::new(src, &c.line);
        if c.line.first_word() != Some("returns") {
            return Err(src.error(
                c.line.span(),
                "only `returns` can follow a port operation",
                "remove this line or start it with `returns`",
            ));
        }
        q.next();
        returns = Some(q.type_expr()?);
        q.end()?;
    }
    Ok(PortOp {
        kind,
        name,
        params,
        returns,
    })
}

fn parse_op(src: &Source, node: &Node) -> Result<Op, Vec<Diag>> {
    let one = |e: Diag| vec![e];
    let mut p = P::new(src, &node.line);
    let kind = if p.word().as_deref() == Some("query") {
        OpKind::Query
    } else {
        OpKind::Command
    };
    let name = p.op_name().map_err(one)?;
    let params = p.params().map_err(one)?;
    p.end().map_err(one)?;
    let mut lines = Vec::new();
    let mut errs = Vec::new();
    let mut last_order: Option<(usize, &str)> = None;
    for c in &node.children {
        let w = c.line.first_word().unwrap_or("");
        if w == "note" {
            lines.push(OpLine::Note(c.line.note.clone().unwrap_or_default()));
            continue;
        }
        let Some(pos) = OP_ORDER.iter().position(|k| *k == w) else {
            errs.push(src.error(
                c.line.span(),
                format!("an operation line must start with one of: {}", OP_ORDER.join(", ")),
                match closest(w, OP_ORDER.iter().copied()) {
                    Some(k) => format!("change `{w}` to `{k}`"),
                    None => "put body lines under `does`, and start every other line with its keyword".into(),
                },
            ));
            continue;
        };
        if let Some((lp, lw)) = last_order {
            if pos < lp {
                errs.push(src.error(
                    c.line.span(),
                    format!("`{w}` comes after `{lw}`"),
                    format!("move it above; the order is {}", OP_ORDER.join(", ")),
                ));
                continue;
            }
        }
        last_order = Some((pos, OP_ORDER[pos]));
        match parse_op_line(src, c) {
            Ok(l) => lines.push(l),
            Err(mut e) => errs.append(&mut e),
        }
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    let last_line = last_line_of(node);
    Ok(Op {
        kind,
        name,
        params,
        lines,
        span: node.line.span(),
        first_line: node.line.no,
        last_line,
    })
}

fn last_line_of(node: &Node) -> usize {
    node.children.last().map(last_line_of).unwrap_or(node.line.no)
}

fn parse_op_line(src: &Source, node: &Node) -> Result<OpLine, Vec<Diag>> {
    let one = |e: Diag| vec![e];
    let line = &node.line;
    let span = line.span();
    let mut p = P::new(src, line);
    let w = p.word().unwrap_or_default();
    if w != "example" && w != "does" {
        no_children(src, node).map_err(one)?;
    }
    let out = match w.as_str() {
        "returns" => {
            let t = p.type_expr().map_err(one)?;
            p.end().map_err(one)?;
            OpLine::Returns(t, span)
        }
        "reads" | "writes" => {
            let mut names = vec![p.cap("a port name, as in `writes Ledger`").map_err(one)?];
            while p.eat_comma() {
                names.push(p.cap("a port name after the comma").map_err(one)?);
            }
            p.end().map_err(one)?;
            if w == "reads" {
                OpLine::Reads(names, span)
            } else {
                OpLine::Writes(names, span)
            }
        }
        "expects" => {
            let n = match p.next_tok() {
                Some(Tok { t: T::Int(n), .. }) if n >= 0 => n as u64,
                _ => {
                    return Err(one(src.error(
                        span,
                        "`expects` needs a number of calls",
                        "write it as `expects 2000 a day`",
                    )))
                }
            };
            let a = p.word();
            let day = p.word();
            if a.as_deref() != Some("a") || day.as_deref() != Some("day") {
                return Err(one(src.error(
                    span,
                    "`expects` counts calls a day",
                    "write it as `expects 2000 a day`",
                )));
            }
            p.end().map_err(one)?;
            OpLine::Expects(n, span)
        }
        "requires" | "ensures" => {
            if p.at_end() {
                return Err(one(src.error(
                    span,
                    "expected an expression",
                    "write an expression after the keyword",
                )));
            }
            let e = p.expr(true).map_err(one)?;
            let because = p.because().map_err(one)?;
            p.end().map_err(one)?;
            match (w.as_str(), because) {
                ("requires", because) => OpLine::Requires(e, because, span),
                (_, None) => OpLine::Ensures(e, span),
                (_, Some(_)) => {
                    return Err(one(src.error(
                        span,
                        "only `requires` takes `because`",
                        "remove `because ...` from this `ensures` line",
                    )))
                }
            }
        }
        "example" => {
            let mut words = Vec::new();
            while let Some(t) = p.next_tok() {
                match t.t {
                    T::Word(w) => words.push(w),
                    T::Cap(w) => words.push(w),
                    _ => {
                        return Err(one(src.error(
                            span,
                            "an example name is plain words",
                            "name it with words only, as in `example overdraft`",
                        )))
                    }
                }
            }
            let name = if words.is_empty() { None } else { Some(words.join(" ")) };
            OpLine::Example(parse_example(src, node, name).map_err(one)?)
        }
        "does" => {
            p.end().map_err(one)?;
            if node.children.iter().all(|c| c.line.note.is_some()) {
                return Err(one(src.error(span, "`does` has no body", "indent the body beneath `does`")));
            }
            OpLine::Does(parse_stmts(src, &node.children)?, span)
        }
        _ => unreachable!(),
    };
    Ok(out)
}

fn parse_example(src: &Source, node: &Node, name: Option<String>) -> Result<Example, Diag> {
    let mut givens = Vec::new();
    let mut call = None;
    let mut then = None;
    let mut then_span = node.line.span();
    for c in &node.children {
        let w = c.line.first_word().unwrap_or("");
        let mut p = P::new(src, &c.line);
        no_children(src, c)?;
        match w {
            "note" => continue,
            "given" => {
                if call.is_some() {
                    return Err(src.error(
                        c.line.span(),
                        "`given` comes after the call",
                        "move every `given` line above the call",
                    ));
                }
                p.next();
                givens.push(p.full_expr()?);
            }
            "then" => {
                if call.is_none() {
                    return Err(src.error(
                        c.line.span(),
                        "`then` comes before the call",
                        "put the call on the line above `then`",
                    ));
                }
                if then.is_some() {
                    return Err(src.error(
                        c.line.span(),
                        "an example has one `then` line",
                        "join the conditions with `and` on one `then` line",
                    ));
                }
                p.next();
                then_span = c.line.span();
                if p.peek_word("rejected") {
                    p.next();
                    let because = p.because()?;
                    p.end()?;
                    then = Some(Then::Rejected(because));
                } else {
                    then = Some(Then::Holds(p.full_expr()?));
                }
            }
            _ => {
                if call.is_some() {
                    return Err(src.error(
                        c.line.span(),
                        "an example makes exactly one call",
                        "split this into a second example",
                    ));
                }
                let e = p.full_expr()?;
                if !matches!(e.kind, ExprKind::Call(..) | ExprKind::Name(_)) {
                    return Err(src.error(
                        c.line.span(),
                        "an example line must be `given`, the call, or `then`",
                        "write the call to the operation under test, as in `withdraw 30, from: account`",
                    ));
                }
                call = Some(e);
            }
        }
    }
    let Some(call) = call else {
        return Err(src.error(
            node.line.span(),
            "this example makes no call",
            "add a line that calls the operation, between the `given` lines and `then`",
        ));
    };
    let Some(then) = then else {
        return Err(src.error(
            node.line.span(),
            "this example has no `then` line",
            "end it with `then condition` or `then rejected`",
        ));
    };
    Ok(Example {
        name,
        givens,
        call,
        then,
        span: node.line.span(),
        then_span,
    })
}

fn parse_stmts(src: &Source, nodes: &[Node]) -> Result<Vec<Stmt>, Vec<Diag>> {
    let mut out: Vec<Stmt> = Vec::new();
    let mut errs = Vec::new();
    for n in nodes {
        match parse_stmt(src, n, &mut out) {
            Ok(()) => {}
            Err(mut e) => errs.append(&mut e),
        }
    }
    if errs.is_empty() {
        Ok(out)
    } else {
        Err(errs)
    }
}

fn parse_stmt(src: &Source, n: &Node, out: &mut Vec<Stmt>) -> Result<(), Vec<Diag>> {
    let one = |e: Diag| vec![e];
    let line = &n.line;
    let mut p = P::new(src, line);
    match line.first_word() {
        Some("note") if line.note.is_some() => out.push(Stmt::Note(line.note.clone().unwrap_or_default())),
        Some("let") => {
            p.next();
            let name = match p.next_tok() {
                Some(Tok { t: T::Word(w), col }) if !is_keyword(&w) => Name {
                    text: w,
                    span: Span::new(line.no, col),
                },
                _ => {
                    return Err(one(src.error(
                        line.span(),
                        "`let` needs a snake_case name",
                        "write it as `let name = expression`",
                    )))
                }
            };
            if !p.eat_sym("=") {
                return Err(one(src.error(
                    line.span(),
                    "`let` needs `=` after the name",
                    "write it as `let name = expression`",
                )));
            }
            let e = p.full_expr().map_err(one)?;
            no_children(src, n).map_err(one)?;
            out.push(Stmt::Let(name, e));
        }
        Some("when") => {
            p.next();
            let cond = p.full_expr().map_err(one)?;
            if n.children.is_empty() {
                return Err(one(src.error(
                    line.span(),
                    "`when` has nothing indented beneath it",
                    "indent the lines it yields beneath it",
                )));
            }
            let body = parse_stmts(src, &n.children)?;
            if let Some(Stmt::When(arms, None, _)) = out.last_mut() {
                arms.push((cond, body));
            } else {
                out.push(Stmt::When(vec![(cond, body)], None, line.span()));
            }
        }
        Some("otherwise") => {
            p.next();
            p.end().map_err(one)?;
            if n.children.is_empty() {
                return Err(one(src.error(
                    line.span(),
                    "`otherwise` has nothing indented beneath it",
                    "indent the lines it yields beneath it",
                )));
            }
            let body = parse_stmts(src, &n.children)?;
            match out.last_mut() {
                Some(Stmt::When(_, other @ None, _)) => *other = Some(body),
                _ => {
                    return Err(one(src.error(
                        line.span(),
                        "`otherwise` must follow a `when` block",
                        "put a `when condition` block directly above it",
                    )))
                }
            }
        }
        _ => {
            let e = p.full_expr().map_err(one)?;
            no_children(src, n).map_err(one)?;
            out.push(Stmt::Expr(e));
        }
    }
    Ok(())
}

/// A cursor over the tokens of one line.
struct P<'a> {
    src: &'a Source,
    line: &'a Line,
    toks: &'a [Tok],
    i: usize,
}

impl<'a> P<'a> {
    fn new(src: &'a Source, line: &'a Line) -> Self {
        P {
            src,
            line,
            toks: &line.toks,
            i: 0,
        }
    }

    fn here(&self) -> Span {
        match self.toks.get(self.i) {
            Some(t) => Span::new(self.line.no, t.col),
            None => {
                let end = self.src.lines.get(self.line.no - 1).map(|l| l.len() + 1).unwrap_or(1);
                Span::new(self.line.no, end)
            }
        }
    }

    fn err(&self, msg: impl Into<String>, fix: impl Into<String>) -> Diag {
        self.src.error(self.here(), msg, fix)
    }

    fn peek(&self) -> Option<&T> {
        self.toks.get(self.i).map(|t| &t.t)
    }

    fn peek_at(&self, k: usize) -> Option<&T> {
        self.toks.get(self.i + k).map(|t| &t.t)
    }

    fn next(&mut self) {
        self.i += 1;
    }

    fn next_tok(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.i).cloned();
        if t.is_some() {
            self.i += 1;
        }
        t
    }

    fn at_end(&self) -> bool {
        self.i >= self.toks.len()
    }

    fn word(&mut self) -> Option<String> {
        match self.peek() {
            Some(T::Word(w)) => {
                let w = w.clone();
                self.i += 1;
                Some(w)
            }
            _ => None,
        }
    }

    /// An optional `because "reason"` at the end of a line.
    fn because(&mut self) -> Result<Option<String>, Diag> {
        if !self.peek_word("because") {
            return Ok(None);
        }
        self.i += 1;
        match self.peek() {
            Some(T::Str(s)) if !s.trim().is_empty() => {
                let s = s.clone();
                self.i += 1;
                Ok(Some(s))
            }
            _ => Err(self.err(
                "`because` needs a reason in double quotes",
                "write it as `because \"there is nothing to withdraw\"`",
            )),
        }
    }

    fn peek_word(&self, w: &str) -> bool {
        matches!(self.peek(), Some(T::Word(x)) if x == w)
    }

    fn expect_word(&mut self, w: &str) -> Result<(), Diag> {
        if self.peek_word(w) {
            self.i += 1;
            Ok(())
        } else {
            Err(self.err(format!("expected `{w}`"), format!("write `{w}` here")))
        }
    }

    fn eat_comma(&mut self) -> bool {
        if matches!(self.peek(), Some(T::Comma)) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn eat_sym(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Some(T::Sym(x)) if *x == s) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn cap(&mut self, what: &str) -> Result<Name, Diag> {
        match self.toks.get(self.i) {
            Some(t @ Tok { t: T::Cap(_), .. }) => {
                self.i += 1;
                Ok(name_of(t, self.line.no))
            }
            _ => Err(self.err(
                format!("expected {what}"),
                "capitalise module, type and port names, as in `Account`",
            )),
        }
    }

    fn end(&self) -> Result<(), Diag> {
        if self.at_end() {
            return Ok(());
        }
        let t = self.peek().unwrap();
        if starts_value(t) {
            return Err(self.err(
                format!("unexpected `{}`", t.show()),
                "a call is never an argument to another call or a term in arithmetic; name its result with `let` first",
            ));
        }
        Err(self.err(format!("unexpected `{}`", t.show()), "remove it, or move it to its own line"))
    }

    fn op_name(&mut self) -> Result<Name, Diag> {
        match self.toks.get(self.i) {
            Some(t @ Tok { t: T::Word(w), .. }) if !is_keyword(w) => {
                self.i += 1;
                Ok(name_of(t, self.line.no))
            }
            Some(Tok { t: T::Word(w), .. }) => Err(self.err(
                format!("`{w}` is a keyword and can't name an operation"),
                "pick another snake_case name",
            )),
            _ => Err(self.err(
                "expected an operation name",
                "name it in snake_case, as in `query can_withdraw amount is Money`",
            )),
        }
    }

    /// `amount is Money, from: account`
    fn params(&mut self) -> Result<Vec<Param>, Diag> {
        let mut out = Vec::new();
        if self.at_end() {
            return Ok(out);
        }
        loop {
            let label = match self.peek() {
                Some(T::Label(l)) => {
                    let l = l.clone();
                    if NOT_LABELS.contains(&l.as_str()) {
                        return Err(self.err(
                            format!("`{l}` can't be a label"),
                            "pick another word for the label, such as `to:` or `from:`",
                        ));
                    }
                    self.i += 1;
                    Some(l)
                }
                _ => None,
            };
            let name = match self.toks.get(self.i) {
                Some(t @ Tok { t: T::Word(w), .. }) if !is_keyword(w) => {
                    self.i += 1;
                    name_of(t, self.line.no)
                }
                Some(Tok { t: T::Word(w), .. }) => {
                    // A type named after a keyword, as Note, can't name its parameter the usual way.
                    let ty: String = w.chars().take(1).flat_map(|c| c.to_uppercase()).chain(w.chars().skip(1)).collect();
                    return Err(self.err(
                        format!("`{w}` is a keyword, so it can't name a parameter"),
                        format!("give the parameter another name and its type, as in `item is {ty}`"),
                    ));
                }
                _ => {
                    return Err(self.err(
                        "expected a parameter name",
                        "name each parameter in snake_case, as in `amount is Money`",
                    ))
                }
            };
            let ty = if self.peek_word("is") {
                self.i += 1;
                Some(self.type_expr()?)
            } else {
                None
            };
            out.push(Param { label, name, ty });
            if !self.eat_comma() {
                break;
            }
        }
        Ok(out)
    }

    fn type_expr(&mut self) -> Result<TypeExpr, Diag> {
        let base = match self.toks.get(self.i).cloned() {
            Some(Tok { t: T::Cap(c), .. }) if c == "List" => {
                self.i += 1;
                if !self.peek_word("of") {
                    return Err(self.err("a list type is `List of Type up to N`", "write it as `List of Line up to 100`"));
                }
                self.i += 1;
                let item = self.type_expr_simple()?;
                if !self.peek_word("up") || !matches!(self.peek_at(1), Some(T::Word(w)) if w == "to") {
                    return Err(self.err(
                        "a list type must state its maximum",
                        format!("write it as `List of {} up to 100`", show_type(&item)),
                    ));
                }
                self.i += 2;
                let n = match self.next_tok() {
                    Some(Tok { t: T::Int(n), .. }) if n > 0 && n <= u32::MAX as i64 => n as u32,
                    _ => return Err(self.err("a list maximum is a whole number above zero", "write it as `up to 100`")),
                };
                TypeExpr::List(Box::new(item), n)
            }
            _ => self.type_expr_simple()?,
        };
        if self.peek_word("or") {
            self.i += 1;
            if !self.peek_word("none") {
                return Err(self.err("`or` in a type must be followed by `none`", "write it as `Account or none`"));
            }
            self.i += 1;
            return Ok(TypeExpr::Opt(Box::new(base)));
        }
        Ok(base)
    }

    fn type_expr_simple(&mut self) -> Result<TypeExpr, Diag> {
        match self.toks.get(self.i).cloned() {
            Some(t @ Tok { t: T::Cap(_), .. }) => {
                self.i += 1;
                Ok(TypeExpr::Named(name_of(&t, self.line.no)))
            }
            Some(t @ Tok { t: T::Word(_), .. }) => {
                let mut cases = vec![name_of(&t, self.line.no)];
                self.i += 1;
                while self.eat_sym("|") {
                    match self.toks.get(self.i).cloned() {
                        Some(t @ Tok { t: T::Word(_), .. }) => {
                            self.i += 1;
                            cases.push(name_of(&t, self.line.no));
                        }
                        _ => return Err(self.err("expected a case name after `|`", "write the cases as `open | frozen`")),
                    }
                }
                if cases.len() < 2 {
                    return Err(self.src.error(
                        cases[0].span,
                        format!("`{}` is not a type", cases[0].text),
                        "capitalise type names, or list two or more cases as `open | frozen`",
                    ));
                }
                if let Some(c) = cases.iter().find(|c| is_keyword(&c.text)) {
                    return Err(self.src.error(
                        c.span,
                        format!("`{}` is a keyword and can't name a case", c.text),
                        "pick another word",
                    ));
                }
                Ok(TypeExpr::Choice(cases))
            }
            _ => Err(self.err("expected a type", "write a type such as `Int`, `Text`, `Money` or `open | frozen`")),
        }
    }

    /// A whole expression that must use the rest of the line.
    fn full_expr(&mut self) -> Result<Expr, Diag> {
        if self.at_end() {
            return Err(self.err("expected an expression", "write an expression after the keyword"));
        }
        let e = self.expr(true)?;
        self.end()?;
        Ok(e)
    }

    fn expr(&mut self, commas: bool) -> Result<Expr, Diag> {
        self.or_expr(commas)
    }

    fn or_expr(&mut self, commas: bool) -> Result<Expr, Diag> {
        let mut l = self.and_expr(commas)?;
        while self.peek_word("or") {
            self.i += 1;
            let r = self.and_expr(commas)?;
            let span = l.span;
            l = Expr {
                kind: ExprKind::Bin(BinOp::Or, Box::new(l), Box::new(r)),
                span,
            };
        }
        Ok(l)
    }

    fn and_expr(&mut self, commas: bool) -> Result<Expr, Diag> {
        let mut l = self.not_expr(commas)?;
        while self.peek_word("and") {
            self.i += 1;
            let r = self.not_expr(commas)?;
            let span = l.span;
            l = Expr {
                kind: ExprKind::Bin(BinOp::And, Box::new(l), Box::new(r)),
                span,
            };
        }
        Ok(l)
    }

    fn not_expr(&mut self, commas: bool) -> Result<Expr, Diag> {
        if self.peek_word("not") {
            let span = self.here();
            self.i += 1;
            let e = self.not_expr(commas)?;
            return Ok(Expr {
                kind: ExprKind::Not(Box::new(e)),
                span,
            });
        }
        self.cmp_expr(commas)
    }

    fn cmp_op(&self) -> Option<BinOp> {
        match self.peek() {
            Some(T::Sym("==")) => Some(BinOp::Eq),
            Some(T::Sym("!=")) => Some(BinOp::Ne),
            Some(T::Sym("<")) => Some(BinOp::Lt),
            Some(T::Sym("<=")) => Some(BinOp::Le),
            Some(T::Sym(">")) => Some(BinOp::Gt),
            Some(T::Sym(">=")) => Some(BinOp::Ge),
            _ => None,
        }
    }

    fn cmp_expr(&mut self, commas: bool) -> Result<Expr, Diag> {
        let l = self.operand(commas)?;
        if let Some(op) = self.cmp_op() {
            self.i += 1;
            let r = self.operand(commas)?;
            if self.cmp_op().is_some() {
                return Err(self.err("comparisons can't be chained", "split it into two comparisons joined by `and`"));
            }
            let span = l.span;
            return Ok(Expr {
                kind: ExprKind::Bin(op, Box::new(l), Box::new(r)),
                span,
            });
        }
        Ok(l)
    }

    /// A call, or a value expression.
    fn operand(&mut self, commas: bool) -> Result<Expr, Diag> {
        let span = self.here();
        // Module.op or Port.op
        if let (Some(T::Cap(m)), Some(T::Dot), Some(T::Word(op))) = (self.peek(), self.peek_at(1), self.peek_at(2)) {
            let (m, op) = (m.clone(), op.clone());
            self.i += 3;
            let args = self.args()?;
            return Ok(Expr {
                kind: ExprKind::Call(CallTarget::Qualified(m, op), args),
                span,
            });
        }
        // op args
        if let (Some(T::Word(w)), Some(next)) = (self.peek(), self.peek_at(1)) {
            if !is_keyword(w) && starts_value(next) {
                let w = w.clone();
                self.i += 1;
                let args = self.args()?;
                return Ok(Expr {
                    kind: ExprKind::Call(CallTarget::Local(w), args),
                    span,
                });
            }
        }
        self.with_expr(commas)
    }

    fn args(&mut self) -> Result<Vec<Arg>, Diag> {
        let mut out = Vec::new();
        match self.peek() {
            Some(t) if starts_value(t) => {}
            _ => return Ok(out),
        }
        loop {
            let label = match self.peek() {
                Some(T::Label(l)) => {
                    let l = l.clone();
                    if NOT_LABELS.contains(&l.as_str()) {
                        return Err(self.err(format!("`{l}` can't be a label"), "pick another word for the label"));
                    }
                    self.i += 1;
                    Some(l)
                }
                _ => None,
            };
            let expr = self.with_expr(false)?;
            out.push(Arg { label, expr });
            if let Some(t) = self.peek() {
                if starts_value(t) {
                    return Err(self.err(
                        format!("unexpected `{}`", t.show()),
                        "a call is never an argument to another call; name its result with `let` first",
                    ));
                }
            }
            if !self.eat_comma() {
                break;
            }
        }
        Ok(out)
    }

    fn with_expr(&mut self, commas: bool) -> Result<Expr, Diag> {
        let base = self.add_expr()?;
        if !self.peek_word("with") {
            return Ok(base);
        }
        self.i += 1;
        let mut fields = Vec::new();
        loop {
            let name = match self.toks.get(self.i).cloned() {
                Some(Tok { t: T::Label(l), col }) => {
                    self.i += 1;
                    Name {
                        text: l,
                        span: Span::new(self.line.no, col),
                    }
                }
                _ => return Err(self.err("`with` needs `field: value`", "write it as `account with balance: 0`")),
            };
            let v = self.or_expr(false)?;
            fields.push((name, v));
            if !commas {
                // A multi-field `with` is never an argument: a comma here starts the next argument.
                break;
            }
            if matches!(self.peek(), Some(T::Comma)) {
                self.i += 1;
                continue;
            }
            break;
        }
        let span = base.span;
        Ok(Expr {
            kind: ExprKind::With(Box::new(base), fields),
            span,
        })
    }

    fn add_expr(&mut self) -> Result<Expr, Diag> {
        let mut l = self.mul_expr()?;
        loop {
            let op = match self.peek() {
                Some(T::Sym("+")) => BinOp::Add,
                Some(T::Sym("-")) => BinOp::Sub,
                Some(T::Word(w)) if w == "plus" => BinOp::Plus,
                _ => break,
            };
            self.i += 1;
            let r = self.mul_expr()?;
            let span = l.span;
            l = Expr {
                kind: ExprKind::Bin(op, Box::new(l), Box::new(r)),
                span,
            };
        }
        Ok(l)
    }

    fn mul_expr(&mut self) -> Result<Expr, Diag> {
        let mut l = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(T::Sym("*")) => BinOp::Mul,
                Some(T::Sym("/")) => BinOp::Div,
                _ => break,
            };
            self.i += 1;
            let r = self.unary()?;
            let span = l.span;
            l = Expr {
                kind: ExprKind::Bin(op, Box::new(l), Box::new(r)),
                span,
            };
        }
        Ok(l)
    }

    fn unary(&mut self) -> Result<Expr, Diag> {
        let span = self.here();
        if self.peek_word("count") && matches!(self.peek_at(1), Some(T::Word(w)) if w == "of") {
            self.i += 1;
            if !self.peek_word("of") {
                return Err(self.err("`count` must be followed by `of`", "write it as `count of invoice.lines`"));
            }
            self.i += 1;
            let e = self.postfix()?;
            return Ok(Expr {
                kind: ExprKind::Count(Box::new(e)),
                span,
            });
        }
        if self.peek_word("sum") && matches!(self.peek_at(1), Some(T::Word(w)) if w == "of") {
            self.i += 1;
            if !self.peek_word("of") {
                return Err(self.err(
                    "`sum` must be followed by `of`",
                    "write it as `sum of line.price for each line in invoice.lines`",
                ));
            }
            self.i += 1;
            let body = self.add_expr()?;
            if !(self.peek_word("for") && matches!(self.peek_at(1), Some(T::Word(w)) if w == "each")) {
                return Err(self.err(
                    "`sum of` needs `for each name in list`",
                    "write it as `sum of line.price for each line in invoice.lines`",
                ));
            }
            self.i += 2;
            let var = self.var_name()?;
            self.expect_word("in")?;
            let list = self.postfix()?;
            return Ok(Expr {
                kind: ExprKind::Sum {
                    body: Box::new(body),
                    var,
                    list: Box::new(list),
                },
                span,
            });
        }
        if self.peek_word("every") {
            self.i += 1;
            let var = self.var_name()?;
            self.expect_word("in")?;
            let list = self.postfix()?;
            if !self.peek_word("has") {
                return Err(self.err(
                    "`every` needs `has condition`",
                    "write it as `every line in invoice.lines has line.quantity > 0`",
                ));
            }
            self.i += 1;
            let cond = self.not_expr(false)?;
            return Ok(Expr {
                kind: ExprKind::Every {
                    var,
                    list: Box::new(list),
                    cond: Box::new(cond),
                },
                span,
            });
        }
        if matches!(self.peek(), Some(T::Sym("-"))) {
            if let Some(T::Int(n)) = self.peek_at(1) {
                let n = *n;
                self.i += 2;
                return Ok(Expr {
                    kind: ExprKind::Int(-n),
                    span,
                });
            }
        }
        self.postfix()
    }

    fn var_name(&mut self) -> Result<Name, Diag> {
        match self.toks.get(self.i).cloned() {
            Some(t @ Tok { t: T::Word(_), .. }) if !is_keyword(&t.t.show()) => {
                self.i += 1;
                Ok(name_of(&t, self.line.no))
            }
            _ => Err(self.err(
                "expected a name for each item",
                "name the item in snake_case, as in `for each line in invoice.lines`",
            )),
        }
    }

    fn postfix(&mut self) -> Result<Expr, Diag> {
        let mut e = self.primary()?;
        while matches!(self.peek(), Some(T::Dot)) {
            self.i += 1;
            match self.toks.get(self.i).cloned() {
                Some(t @ Tok { t: T::Word(_), .. }) => {
                    self.i += 1;
                    let span = e.span;
                    e = Expr {
                        kind: ExprKind::Field(Box::new(e), name_of(&t, self.line.no)),
                        span,
                    };
                }
                _ => return Err(self.err("expected a field name after `.`", "write it as `account.balance`")),
            }
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, Diag> {
        let span = self.here();
        let Some(t) = self.next_tok() else {
            return Err(self.err("the line ends where a value was expected", "finish the expression"));
        };
        let kind = match t.t {
            T::Int(n) => ExprKind::Int(n),
            T::Str(s) => ExprKind::Text(s),
            T::Word(w) => match w.as_str() {
                "true" => ExprKind::Bool(true),
                "false" => ExprKind::Bool(false),
                "none" => ExprKind::None,
                "before" | "result" => ExprKind::Name(w),
                _ if is_keyword(&w) => {
                    self.i -= 1;
                    return Err(self.err(
                        format!("`{w}` is a keyword and can't be used here"),
                        "check the reference for where this keyword goes",
                    ));
                }
                _ => ExprKind::Name(w),
            },
            T::Cap(c) => {
                if matches!(self.peek(), Some(T::Dot)) {
                    self.i -= 1;
                    return Err(self.err(
                        format!("a call to {c} can't appear here"),
                        "a call is never an argument to another call or a term in arithmetic; name its result with `let` first",
                    ));
                }
                ExprKind::Type(c)
            }
            T::Label(l) => {
                self.i -= 1;
                return Err(self.err(
                    format!("unexpected label `{l}:`"),
                    "labels go before call arguments and `with` fields",
                ));
            }
            other => {
                self.i -= 1;
                return Err(self.err(format!("unexpected `{}`", other.show()), "write a value here"));
            }
        };
        Ok(Expr { kind, span })
    }
}

/// Can this token start a value (and so an argument)?
fn starts_value(t: &T) -> bool {
    match t {
        T::Word(w) => !is_keyword(w) || matches!(w.as_str(), "before" | "result" | "none" | "true" | "false" | "every" | "not"),
        T::Cap(_) | T::Int(_) | T::Str(_) | T::Label(_) => true,
        _ => false,
    }
}

pub fn show_type(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Named(n) => n.text.clone(),
        TypeExpr::Choice(c) => c.iter().map(|n| n.text.as_str()).collect::<Vec<_>>().join(" | "),
        TypeExpr::Opt(t) => format!("{} or none", show_type(t)),
        TypeExpr::List(t, n) => format!("List of {} up to {n}", show_type(t)),
    }
}
