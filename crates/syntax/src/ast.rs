//! The syntax tree. It keeps everything the formatter needs to print a file back.

use crate::diag::Span;

#[derive(Debug, Clone, PartialEq)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub name: Name,
    pub header: Vec<HeaderItem>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HeaderItem {
    Owns(Owns),
    Uses(Vec<Name>, Span),
    Port(PortDecl),
    Note(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Owns {
    pub name: Name,
    pub def: TypeDef,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeDef {
    Fields(Vec<Field>),
    As(TypeExpr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: Name,
    pub ty: TypeExpr,
    /// Fields of a new type introduced by this field, indented beneath it.
    pub sub: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeExpr {
    Named(Name),
    Choice(Vec<Name>),
    Opt(Box<TypeExpr>),
    List(Box<TypeExpr>, u32),
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Named(n) => n.span,
            TypeExpr::Choice(c) => c[0].span,
            TypeExpr::Opt(t) => t.span(),
            TypeExpr::List(t, _) => t.span(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    Query,
    Command,
}

impl OpKind {
    pub fn word(self) -> &'static str {
        match self {
            OpKind::Query => "query",
            OpKind::Command => "command",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PortDecl {
    pub name: Name,
    pub ops: Vec<PortOp>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PortOp {
    pub kind: OpKind,
    pub name: Name,
    pub params: Vec<Param>,
    pub returns: Option<TypeExpr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub label: Option<String>,
    pub name: Name,
    pub ty: Option<TypeExpr>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Op(Op),
    Note(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    pub kind: OpKind,
    pub name: Name,
    pub params: Vec<Param>,
    pub lines: Vec<OpLine>,
    pub span: Span,
    /// Source line range of the whole operation, first and last line.
    pub first_line: usize,
    pub last_line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OpLine {
    Returns(TypeExpr, Span),
    Reads(Vec<Name>, Span),
    Writes(Vec<Name>, Span),
    Expects(u64, Span),
    /// The condition and its optional `because` reason.
    Requires(Expr, Option<String>, Span),
    Ensures(Expr, Span),
    Example(Example),
    Does(Vec<Stmt>, Span),
    Note(String),
}

impl OpLine {
    pub fn keyword(&self) -> &'static str {
        match self {
            OpLine::Returns(..) => "returns",
            OpLine::Reads(..) => "reads",
            OpLine::Writes(..) => "writes",
            OpLine::Expects(..) => "expects",
            OpLine::Requires(..) => "requires",
            OpLine::Ensures(..) => "ensures",
            OpLine::Example(..) => "example",
            OpLine::Does(..) => "does",
            OpLine::Note(..) => "note",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Example {
    pub name: Option<String>,
    pub givens: Vec<Expr>,
    pub call: Expr,
    pub then: Then,
    pub span: Span,
    pub then_span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Then {
    /// `then rejected`, optionally `because` a reason that names one `requires` line.
    Rejected(Option<String>),
    Holds(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Let(Name, Expr),
    When(Vec<(Expr, Vec<Stmt>)>, Option<Vec<Stmt>>, Span),
    Expr(Expr),
    Note(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Plus,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Plus => "plus",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "and",
            BinOp::Or => "or",
        }
    }
    pub fn is_cmp(self) -> bool {
        matches!(self, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallTarget {
    Local(String),
    Qualified(String, String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    pub label: Option<String>,
    pub expr: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Int(i64),
    Text(String),
    Bool(bool),
    None,
    /// A lowercase name: a parameter, a `let`, `before`, `result`, a case, or a call with no arguments.
    Name(String),
    /// A capitalised name on its own.
    Type(String),
    Field(Box<Expr>, Name),
    Call(CallTarget, Vec<Arg>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    With(Box<Expr>, Vec<(Name, Expr)>),
    Count(Box<Expr>),
    Sum {
        body: Box<Expr>,
        var: Name,
        list: Box<Expr>,
    },
    Every {
        var: Name,
        list: Box<Expr>,
        cond: Box<Expr>,
    },
}
