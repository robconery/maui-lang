//! The formatter. There is one way to write each thing; this prints it.

use crate::ast::*;
use crate::parser::show_type;

pub fn format(m: &Module) -> String {
    let mut out = String::new();
    out.push_str(&format!("module {}\n", m.name.text));
    for h in &m.header {
        match h {
            HeaderItem::Note(t) => line(&mut out, 1, &note(t)),
            HeaderItem::Uses(names, _) => line(
                &mut out,
                1,
                &format!("uses {}", names.iter().map(|n| n.text.as_str()).collect::<Vec<_>>().join(", ")),
            ),
            HeaderItem::Owns(o) => match &o.def {
                TypeDef::As(t) => line(&mut out, 1, &format!("owns {} as {}", o.name.text, show_type(t))),
                TypeDef::Fields(fs) => {
                    line(&mut out, 1, &format!("owns {}", o.name.text));
                    fields(&mut out, 2, fs);
                }
            },
            HeaderItem::Port(p) => {
                line(&mut out, 1, &format!("port {}", p.name.text));
                for op in &p.ops {
                    line(&mut out, 2, &format!("{} {}{}", op.kind.word(), op.name.text, params(&op.params)));
                    if let Some(r) = &op.returns {
                        line(&mut out, 3, &format!("returns {}", show_type(r)));
                    }
                }
            }
        }
    }
    for item in &m.items {
        out.push('\n');
        match item {
            Item::Note(t) => line(&mut out, 0, &note(t)),
            Item::Op(op) => format_op(&mut out, op),
        }
    }
    out
}

fn note(t: &str) -> String {
    if t.is_empty() {
        "note".into()
    } else {
        format!("note {t}")
    }
}

fn line(out: &mut String, depth: usize, text: &str) {
    out.push_str(&"  ".repeat(depth));
    out.push_str(text);
    out.push('\n');
}

fn fields(out: &mut String, depth: usize, fs: &[Field]) {
    let width = fs.iter().map(|f| f.name.text.len()).max().unwrap_or(0) + 2;
    for f in fs {
        line(out, depth, &format!("{:width$}{}", f.name.text, show_type(&f.ty)));
        fields(out, depth + 1, &f.sub);
    }
}

pub fn params(ps: &[Param]) -> String {
    if ps.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = ps
        .iter()
        .map(|p| {
            let mut s = String::new();
            if let Some(l) = &p.label {
                s.push_str(&format!("{l}: "));
            }
            s.push_str(&p.name.text);
            if let Some(t) = &p.ty {
                s.push_str(&format!(" is {}", show_type(t)));
            }
            s
        })
        .collect();
    format!(" {}", parts.join(", "))
}

fn reason(because: &Option<String>) -> String {
    match because {
        Some(r) => format!(" because \"{r}\""),
        None => String::new(),
    }
}

fn format_op(out: &mut String, op: &Op) {
    line(out, 0, &format!("{} {}{}", op.kind.word(), op.name.text, params(&op.params)));
    let has_requires = op.lines.iter().any(|l| matches!(l, OpLine::Requires(..)));
    for l in &op.lines {
        match l {
            OpLine::Note(t) => line(out, 1, &note(t)),
            OpLine::Returns(t, _) => line(out, 1, &format!("returns {}", show_type(t))),
            OpLine::Reads(ns, _) => line(out, 1, &format!("reads {}", join_names(ns))),
            OpLine::Writes(ns, _) => line(out, 1, &format!("writes {}", join_names(ns))),
            OpLine::Expects(n, _) => line(out, 1, &format!("expects {n} a day")),
            OpLine::Requires(e, because, _) => line(out, 1, &format!("requires {}{}", expr(e), reason(because))),
            OpLine::Ensures(e, _) => {
                let gap = if has_requires { "  " } else { " " };
                line(out, 1, &format!("ensures{gap}{}", expr(e)))
            }
            OpLine::Example(ex) => {
                match &ex.name {
                    Some(n) => line(out, 1, &format!("example {n}")),
                    None => line(out, 1, "example"),
                }
                for g in &ex.givens {
                    line(out, 2, &format!("given {}", expr(g)));
                }
                line(out, 2, &expr(&ex.call));
                match &ex.then {
                    Then::Rejected(because) => line(out, 2, &format!("then rejected{}", reason(because))),
                    Then::Holds(e) => line(out, 2, &format!("then {}", expr(e))),
                }
            }
            OpLine::Does(stmts, _) => {
                line(out, 1, "does");
                format_stmts(out, 2, stmts);
            }
        }
    }
}

fn join_names(ns: &[Name]) -> String {
    ns.iter().map(|n| n.text.as_str()).collect::<Vec<_>>().join(", ")
}

fn format_stmts(out: &mut String, depth: usize, stmts: &[Stmt]) {
    for s in stmts {
        match s {
            Stmt::Note(t) => line(out, depth, &note(t)),
            Stmt::Let(n, e) => line(out, depth, &format!("let {} = {}", n.text, expr(e))),
            Stmt::Expr(e) => line(out, depth, &expr(e)),
            Stmt::When(arms, other, _) => {
                for (c, body) in arms {
                    line(out, depth, &format!("when {}", expr(c)));
                    format_stmts(out, depth + 1, body);
                }
                if let Some(body) = other {
                    line(out, depth, "otherwise");
                    format_stmts(out, depth + 1, body);
                }
            }
        }
    }
}

/// Print an expression. There are no parentheses, so the tree from the parser prints back as written.
pub fn expr(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Text(s) => format!("\"{s}\""),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::None => "none".into(),
        ExprKind::Name(n) | ExprKind::Type(n) => n.clone(),
        ExprKind::Field(b, f) => format!("{}.{}", expr(b), f.text),
        ExprKind::Call(t, args) => {
            let head = match t {
                CallTarget::Local(n) => n.clone(),
                CallTarget::Qualified(m, n) => format!("{m}.{n}"),
            };
            if args.is_empty() {
                head
            } else {
                let parts: Vec<String> = args
                    .iter()
                    .map(|a| match &a.label {
                        Some(l) => format!("{l}: {}", expr(&a.expr)),
                        None => expr(&a.expr),
                    })
                    .collect();
                format!("{head} {}", parts.join(", "))
            }
        }
        ExprKind::Bin(op, l, r) => format!("{} {} {}", expr(l), op.text(), expr(r)),
        ExprKind::Not(x) => format!("not {}", expr(x)),
        ExprKind::With(b, fs) => {
            let parts: Vec<String> = fs.iter().map(|(n, v)| format!("{}: {}", n.text, expr(v))).collect();
            format!("{} with {}", expr(b), parts.join(", "))
        }
        ExprKind::Count(x) => format!("count of {}", expr(x)),
        ExprKind::Sum { body, var, list } => format!("sum of {} for each {} in {}", expr(body), var.text, expr(list)),
        ExprKind::Every { var, list, cond } => format!("every {} in {} has {}", var.text, expr(list), expr(cond)),
    }
}
