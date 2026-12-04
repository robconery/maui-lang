//! The checked program: every name resolved and every expression typed.
//! The WebAssembly back end works from this, never from the syntax tree.

use syntax::ast::{BinOp, Module, OpKind};
use syntax::{Source, Span};

pub type ModId = usize;
pub type TypeId = usize;
pub type ChoiceId = usize;
pub type OpId = usize;
pub type PortOpId = usize;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ty {
    Int,
    Bool,
    Text,
    Time,
    Id,
    /// A type declared `owns Money as Int`.
    Wrap(TypeId),
    Record(TypeId),
    Choice(ChoiceId),
    Opt(Box<Ty>),
    List(Box<Ty>, u32),
    /// The type of the literal `none`.
    NoneLit,
    Unit,
}

impl Ty {
    /// Values held as a pointer into linear memory, where 0 means none.
    pub fn is_pointer(&self) -> bool {
        matches!(self, Ty::Text | Ty::Id | Ty::Record(_) | Ty::List(..) | Ty::Opt(_))
    }
}

#[derive(Debug, Clone)]
pub struct TypeInfo {
    pub module: ModId,
    pub name: String,
    pub kind: TypeKind,
}

#[derive(Debug, Clone)]
pub enum TypeKind {
    Record(Vec<(String, Ty)>),
    Wrap(Ty),
}

#[derive(Debug, Clone)]
pub struct ChoiceInfo {
    pub cases: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ModInfo {
    pub name: String,
    pub src: Source,
    pub ast: Module,
    pub owned: Option<TypeId>,
    pub uses: Vec<ModId>,
    pub ports: Vec<PortInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortKind {
    /// Storage by convention: lookups by field, `save` and `delete`, backed by D1.
    Storage,
    /// `Clock.now`, the request time.
    Clock,
    /// `Session.email`, the signed-in person, or "" when nobody is.
    Session,
}

#[derive(Debug, Clone)]
pub struct PortInfo {
    pub name: String,
    pub kind: PortKind,
    pub ops: Vec<PortOpId>,
    /// For a storage port: the type it stores and the field that keys its rows.
    pub key: Option<(TypeId, usize)>,
}

/// What a storage port operation does, decided by its shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreOp {
    /// One parameter named after a field, returning `T or none`: the row with that value.
    Find,
    /// One parameter named after a field, returning `List of T up to N`: rows with that value.
    Where,
    /// No parameters, returning `List of T up to N`: the first rows by key.
    All,
    /// `command save value`: writes the row.
    Save,
    /// `command delete value`: removes the row with the value's key.
    Delete,
}

#[derive(Debug, Clone)]
pub struct PortOpInfo {
    pub module: ModId,
    pub port: String,
    pub port_kind: PortKind,
    pub name: String,
    pub kind: OpKind,
    pub params: Vec<(String, Ty)>,
    pub returns: Option<Ty>,
    /// For storage ports, the field a lookup matches, or the key `save` and `delete` use.
    pub key_field: Option<(TypeId, usize)>,
    /// For storage ports, what the operation does.
    pub store: Option<StoreOp>,
}

impl PortOpInfo {
    pub fn import_name(&self, mods: &[ModInfo]) -> String {
        format!("{}.{}.{}", mods[self.module].name, self.port, self.name)
    }
}

#[derive(Debug, Clone)]
pub struct Param {
    pub label: Option<String>,
    pub name: String,
    pub ty: Ty,
}

#[derive(Debug, Clone)]
pub struct OpInfo {
    pub module: ModId,
    pub name: String,
    pub kind: OpKind,
    pub params: Vec<Param>,
    pub returns: Option<Ty>,
    /// The parameter holding the owned type, if any. Every command has one.
    pub owned_param: Option<usize>,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub expects: Option<u64>,
    pub requires: Vec<(TExpr, Span)>,
    /// The `because` reason of each entry in `requires`, in the same order.
    pub because: Vec<Option<String>>,
    pub ensures: Vec<(TExpr, Span)>,
    pub examples: Vec<ExampleInfo>,
    pub body: Vec<TStmt>,
    pub span: Span,
    /// The operation's own source text, used for caching results.
    pub text: String,
}

impl OpInfo {
    pub fn export_name(&self, mods: &[ModInfo]) -> String {
        format!("{}.{}", mods[self.module].name, self.name)
    }
}

#[derive(Debug, Clone)]
pub struct ExampleInfo {
    pub name: Option<String>,
    pub span: Span,
    pub givens: Vec<Given>,
    /// One value per parameter, in order.
    pub args: Vec<GVal>,
    /// None means `then rejected`.
    pub then: Option<TExpr>,
    /// The reason in `then rejected because "..."`; it matches a `because` of a `requires` line.
    pub rejected_because: Option<String>,
    pub then_span: Span,
}

/// A path from a parameter through fields: `account.balance`.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub root: usize,
    pub fields: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GVal {
    Int(i64),
    Text(String),
    Bool(bool),
    Case(u32),
    None,
    Path(Path),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Given {
    Set(Path, GVal),
    Count(Path, i64),
    PortReturns(PortOpId, GVal),
}

#[derive(Debug, Clone)]
pub enum TStmt {
    Let(String, TExpr),
    When(Vec<(TExpr, Vec<TStmt>)>, Option<Vec<TStmt>>),
    Expr(TExpr),
}

#[derive(Debug, Clone)]
pub struct TExpr {
    pub k: K,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum K {
    Int(i64),
    Bool(bool),
    Text(String),
    None,
    Case(u32),
    Var(String),
    Field(Box<TExpr>, usize),
    Arith(BinOp, Box<TExpr>, Box<TExpr>),
    Cmp(BinOp, Box<TExpr>, Box<TExpr>),
    And(Box<TExpr>, Box<TExpr>),
    Or(Box<TExpr>, Box<TExpr>),
    Not(Box<TExpr>),
    With(Box<TExpr>, Vec<(usize, TExpr)>),
    New(TypeId, Vec<TExpr>),
    Count(Box<TExpr>),
    Plus(Box<TExpr>, Box<TExpr>),
    Sum { var: String, list: Box<TExpr>, body: Box<TExpr> },
    Every { var: String, list: Box<TExpr>, cond: Box<TExpr> },
    Call(OpId, Vec<TExpr>),
    Port(PortOpId, Vec<TExpr>),
}

#[derive(Debug, Clone, Default)]
pub struct Program {
    pub mods: Vec<ModInfo>,
    pub types: Vec<TypeInfo>,
    pub choices: Vec<ChoiceInfo>,
    pub ops: Vec<OpInfo>,
    pub port_ops: Vec<PortOpInfo>,
}

impl Program {
    /// Whether a field of this type is stored in a column of its own that rows can be looked up by.
    pub fn is_column(&self, t: &Ty) -> bool {
        match t {
            Ty::Int | Ty::Bool | Ty::Text | Ty::Time | Ty::Id | Ty::Choice(_) => true,
            Ty::Wrap(id) => matches!(&self.types[*id].kind, TypeKind::Wrap(b) if self.is_column(b)),
            _ => false,
        }
    }

    pub fn show_ty(&self, t: &Ty) -> String {
        match t {
            Ty::Int => "Int".into(),
            Ty::Bool => "Bool".into(),
            Ty::Text => "Text".into(),
            Ty::Time => "Time".into(),
            Ty::Id => "Id".into(),
            Ty::Wrap(id) | Ty::Record(id) => self.types[*id].name.clone(),
            Ty::Choice(c) => self.choices[*c].cases.join(" | "),
            Ty::Opt(t) => format!("{} or none", self.show_ty(t)),
            Ty::List(t, n) => format!("List of {} up to {n}", self.show_ty(t)),
            Ty::NoneLit => "none".into(),
            Ty::Unit => "nothing".into(),
        }
    }

    pub fn fields(&self, id: TypeId) -> &[(String, Ty)] {
        match &self.types[id].kind {
            TypeKind::Record(f) => f,
            TypeKind::Wrap(_) => &[],
        }
    }

    /// Walk a path to the type it ends at.
    pub fn path_ty(&self, op: &OpInfo, p: &Path) -> Ty {
        let mut t = op.params[p.root].ty.clone();
        for f in &p.fields {
            if let Ty::Record(id) = t {
                t = self.fields(id)[*f].1.clone();
            }
        }
        t
    }
}

/// Visit every expression of an operation: contracts, body and example checks.
pub fn visit(op: &OpInfo, f: &mut impl FnMut(&TExpr)) {
    fn ex(e: &TExpr, f: &mut impl FnMut(&TExpr)) {
        f(e);
        match &e.k {
            K::Field(b, _) | K::Not(b) | K::Count(b) => ex(b, f),
            K::Arith(_, a, b) | K::Cmp(_, a, b) | K::And(a, b) | K::Or(a, b) | K::Plus(a, b) => {
                ex(a, f);
                ex(b, f);
            }
            K::With(b, fs) => {
                ex(b, f);
                for (_, v) in fs {
                    ex(v, f);
                }
            }
            K::New(_, vs) | K::Call(_, vs) | K::Port(_, vs) => {
                for v in vs {
                    ex(v, f);
                }
            }
            K::Sum { list, body, .. } => {
                ex(list, f);
                ex(body, f);
            }
            K::Every { list, cond, .. } => {
                ex(list, f);
                ex(cond, f);
            }
            _ => {}
        }
    }
    fn st(s: &[TStmt], f: &mut impl FnMut(&TExpr)) {
        for x in s {
            match x {
                TStmt::Let(_, e) | TStmt::Expr(e) => ex(e, f),
                TStmt::When(arms, o) => {
                    for (c, b) in arms {
                        ex(c, f);
                        st(b, f);
                    }
                    if let Some(o) = o {
                        st(o, f);
                    }
                }
            }
        }
    }
    for (e, _) in op.requires.iter().chain(op.ensures.iter()) {
        ex(e, f);
    }
    st(&op.body, f);
    for e in op.examples.iter().filter_map(|x| x.then.as_ref()) {
        ex(e, f);
    }
}

/// The operations an operation calls directly.
pub fn callees(op: &OpInfo) -> Vec<OpId> {
    let mut out = Vec::new();
    visit(op, &mut |e| {
        if let K::Call(c, _) = &e.k {
            out.push(*c);
        }
    });
    out
}
