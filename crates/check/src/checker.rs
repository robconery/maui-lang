//! Name resolution, typing, and the architecture checks from SPEC.md.

use std::collections::{HashMap, HashSet};

use syntax::ast::{self, BinOp, CallTarget, Expr, ExprKind, HeaderItem, Item, OpKind, OpLine, Stmt, Then, TypeDef, TypeExpr};
use syntax::{closest, parse, Diag, Source, Span};

use crate::ir::*;

/// The most modules one module may list in `uses`. A fixed number in the language, not a setting.
pub const FAN_OUT_CAP: usize = 5;

pub struct Checked {
    pub program: Program,
    pub diags: Vec<Diag>,
}

impl Checked {
    pub fn has_errors(&self) -> bool {
        self.diags.iter().any(|d| d.is_error())
    }
}

const BUILTINS: &[&str] = &["Int", "Text", "Bool", "Time", "Id"];

fn builtin(name: &str) -> Option<Ty> {
    Some(match name {
        "Int" => Ty::Int,
        "Text" => Ty::Text,
        "Bool" => Ty::Bool,
        "Time" => Ty::Time,
        "Id" => Ty::Id,
        _ => return None,
    })
}

pub fn snake_to_pascal(s: &str) -> String {
    s.split('_')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            match c.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

pub fn check_sources(sources: Vec<Source>) -> Checked {
    let mut diags = Vec::new();
    let mut prog = Program::default();
    for src in sources {
        match parse(&src) {
            Ok(ast) if !formatted(&src, &ast, &mut diags) => {}
            Ok(ast) => prog.mods.push(ModInfo {
                name: ast.name.text.clone(),
                src,
                ast,
                owned: None,
                uses: vec![],
                ports: vec![],
            }),
            Err(mut e) => diags.append(&mut e),
        }
    }
    let mut c = Ck {
        p: prog,
        diags,
        locals: vec![],
        broken: HashSet::new(),
        callees: HashMap::new(),
    };
    c.modules();
    c.types();
    c.ports();
    c.signatures();
    c.bodies();
    c.recursion();
    c.cohesion();
    Checked {
        program: c.p,
        diags: c.diags,
    }
}

/// There is one way to write each thing: a file that differs from the formatter's output is an error.
fn formatted(src: &Source, ast: &ast::Module, diags: &mut Vec<Diag>) -> bool {
    let want = syntax::format::format(ast);
    let have = src.text.replace("\r\n", "\n");
    if want == have {
        return true;
    }
    let w: Vec<&str> = want.lines().collect();
    let h: Vec<&str> = have.lines().collect();
    let i = (0..w.len().max(h.len())).find(|&i| w.get(i) != h.get(i)).unwrap_or(0);
    let span = Span::new(i + 1, 1);
    let d = match (w.get(i), h.get(i)) {
        (Some(expected), Some(_)) => src.error(
            span,
            "this line is not in the standard format",
            format!("write it as `{}`", expected.trim_end()),
        ),
        (Some(expected), None) => src.error(span, "the file ends early", format!("add `{}`", expected.trim())),
        (None, _) => src.error(
            span,
            "this line is not in the standard format",
            "remove trailing blank lines and end the file with one newline",
        ),
    };
    diags.push(d);
    false
}

struct Ck {
    p: Program,
    diags: Vec<Diag>,
    locals: Vec<LocalTypes>,
    broken: HashSet<OpId>,
    callees: HashMap<OpId, Vec<OpId>>,
}

/// Local type names of each module, built while registering types.
type LocalTypes = HashMap<String, TypeId>;

impl Ck {
    fn err(&mut self, m: ModId, span: Span, msg: impl Into<String>, fix: impl Into<String>) {
        let d = self.p.mods[m].src.error(span, msg, fix);
        self.diags.push(d);
    }

    fn warn(&mut self, m: ModId, span: Span, msg: impl Into<String>, fix: impl Into<String>) {
        let d = self.p.mods[m].src.warning(span, msg, fix);
        self.diags.push(d);
    }

    fn mod_by_name(&self, name: &str) -> Option<ModId> {
        self.p.mods.iter().position(|m| m.name == name)
    }

    // ---- modules: names, uses, cycles, fan-out ----

    fn modules(&mut self) {
        let n = self.p.mods.len();
        for m in 0..n {
            let name = self.p.mods[m].name.clone();
            let span = self.p.mods[m].ast.name.span;
            if self.p.mods[..m].iter().any(|o| o.name == name) {
                self.err(
                    m,
                    span,
                    format!("module {name} is declared twice"),
                    "rename one of them; module names are unique in a project",
                );
            }
            let stem = std::path::Path::new(&self.p.mods[m].src.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let want = name.to_lowercase();
            if !stem.is_empty() && stem != want && !self.p.mods[m].src.path.starts_with('<') {
                self.err(
                    m,
                    span,
                    format!("module {name} is in a file named {stem}.mz"),
                    format!("rename the file to {want}.mz"),
                );
            }
            let header = self.p.mods[m].ast.header.clone();
            let mut uses = Vec::new();
            let mut uses_span = None;
            for h in &header {
                if let HeaderItem::Uses(names, sp) = h {
                    uses_span = Some(*sp);
                    for u in names {
                        match self.mod_by_name(&u.text) {
                            Some(id) if id == m => {
                                self.err(m, u.span, format!("module {name} lists itself in uses"), "remove it from uses")
                            }
                            Some(id) => {
                                if uses.contains(&id) {
                                    self.err(m, u.span, format!("{} is listed twice in uses", u.text), "list it once");
                                } else {
                                    uses.push(id)
                                }
                            }
                            None => self.err(
                                m,
                                u.span,
                                format!("there is no module named {}", u.text),
                                format!("check the spelling, or add {}.mz to the project", u.text.to_lowercase()),
                            ),
                        }
                    }
                }
            }
            if uses.len() > FAN_OUT_CAP {
                self.err(
                    m,
                    uses_span.unwrap_or(span),
                    format!("{name} uses {} modules; the fan-out cap is {FAN_OUT_CAP}", uses.len()),
                    "split this module so each part depends on fewer modules",
                );
            }
            self.p.mods[m].uses = uses;
        }
        // Cycles.
        let mut reported = HashSet::new();
        for start in 0..n {
            let mut path = vec![start];
            if let Some(cycle) = self.find_cycle(start, &mut path, &mut HashSet::new()) {
                let mut key = cycle.clone();
                key.sort();
                if reported.insert(key) {
                    let names: Vec<String> = cycle
                        .iter()
                        .chain(std::iter::once(&cycle[0]))
                        .map(|i| self.p.mods[*i].name.clone())
                        .collect();
                    let m = cycle[0];
                    let span = self.uses_span(m);
                    self.err(
                        m,
                        span,
                        format!("dependency cycle: {}", names.join(" uses ")),
                        "move what they share into a new module that both use",
                    );
                }
            }
        }
    }

    fn uses_span(&self, m: ModId) -> Span {
        for h in &self.p.mods[m].ast.header {
            if let HeaderItem::Uses(_, sp) = h {
                return *sp;
            }
        }
        self.p.mods[m].ast.name.span
    }

    fn find_cycle(&self, start: ModId, path: &mut Vec<ModId>, seen: &mut HashSet<ModId>) -> Option<Vec<ModId>> {
        let cur = *path.last().unwrap();
        for &next in &self.p.mods[cur].uses {
            if next == start {
                return Some(path.clone());
            }
            if seen.insert(next) {
                path.push(next);
                if let Some(c) = self.find_cycle(start, path, seen) {
                    return Some(c);
                }
                path.pop();
            }
        }
        None
    }

    // ---- types ----

    fn types(&mut self) {
        let n = self.p.mods.len();
        let mut locals: Vec<LocalTypes> = vec![HashMap::new(); n];
        // Pass A: register type names.
        for (m, local) in locals.iter_mut().enumerate() {
            let header = self.p.mods[m].ast.header.clone();
            let mut owns_seen = false;
            for h in &header {
                if let HeaderItem::Owns(o) = h {
                    if owns_seen {
                        self.err(
                            m,
                            o.span,
                            "a module owns exactly one type",
                            "move the second type into its own module",
                        );
                        continue;
                    }
                    owns_seen = true;
                    let kind = match o.def {
                        TypeDef::As(_) => TypeKind::Wrap(Ty::Int),
                        TypeDef::Fields(_) => TypeKind::Record(vec![]),
                    };
                    let id = self.p.types.len();
                    self.p.types.push(TypeInfo {
                        module: m,
                        name: o.name.text.clone(),
                        kind,
                    });
                    local.insert(o.name.text.clone(), id);
                    self.p.mods[m].owned = Some(id);
                    if let TypeDef::Fields(fs) = &o.def {
                        self.register_nested(m, fs, local);
                    }
                }
            }
            if !owns_seen {
                let span = self.p.mods[m].ast.name.span;
                let name = self.p.mods[m].name.clone();
                self.err(
                    m,
                    span,
                    format!("module {name} owns no type"),
                    format!("add `owns {name}` with its fields beneath it"),
                );
            }
        }
        // Pass B: resolve field types.
        for (m, local) in locals.iter().enumerate() {
            let header = self.p.mods[m].ast.header.clone();
            for h in &header {
                if let HeaderItem::Owns(o) = h {
                    let Some(&id) = local.get(&o.name.text) else { continue };
                    if self.p.types[id].module != m {
                        continue;
                    }
                    match &o.def {
                        TypeDef::As(t) => {
                            if let Ok(ty) = self.resolve_type(m, local, t) {
                                if !matches!(ty, Ty::Int | Ty::Text | Ty::Time | Ty::Id | Ty::Bool) {
                                    self.err(
                                        m,
                                        t.span(),
                                        "`as` wraps a built-in type",
                                        "write `as Int`, `as Text`, `as Time`, `as Id` or `as Bool`",
                                    );
                                }
                                self.p.types[id].kind = TypeKind::Wrap(ty);
                            }
                        }
                        TypeDef::Fields(fs) => self.resolve_fields(m, local, id, fs),
                    }
                }
            }
        }
        self.locals = locals;
    }

    fn register_nested(&mut self, m: ModId, fs: &[ast::Field], local: &mut LocalTypes) {
        for f in fs {
            if f.sub.is_empty() {
                continue;
            }
            let name = match &f.ty {
                TypeExpr::Named(n) => Some(n),
                TypeExpr::List(t, _) | TypeExpr::Opt(t) => match t.as_ref() {
                    TypeExpr::Named(n) => Some(n),
                    _ => None,
                },
                _ => None,
            };
            let Some(name) = name else {
                self.err(
                    m,
                    f.name.span,
                    "only a new named type can have fields beneath it",
                    "name the type, as in `lines List of Line up to 100`",
                );
                continue;
            };
            if builtin(&name.text).is_some() || local.contains_key(&name.text) {
                self.err(
                    m,
                    name.span,
                    format!("type {} is already defined", name.text),
                    "pick a new name for the type these fields define",
                );
                continue;
            }
            let id = self.p.types.len();
            self.p.types.push(TypeInfo {
                module: m,
                name: name.text.clone(),
                kind: TypeKind::Record(vec![]),
            });
            local.insert(name.text.clone(), id);
            self.register_nested(m, &f.sub, local);
        }
    }

    fn resolve_fields(&mut self, m: ModId, local: &LocalTypes, id: TypeId, fs: &[ast::Field]) {
        let mut out: Vec<(String, Ty)> = Vec::new();
        for f in fs {
            if out.iter().any(|(n, _)| *n == f.name.text) {
                self.err(
                    m,
                    f.name.span,
                    format!("field {} is declared twice", f.name.text),
                    "remove one of them",
                );
                continue;
            }
            if let Ok(ty) = self.resolve_type(m, local, &f.ty) {
                if !f.sub.is_empty() {
                    let inner = match &ty {
                        Ty::Record(i) => Some(*i),
                        Ty::List(t, _) | Ty::Opt(t) => match t.as_ref() {
                            Ty::Record(i) => Some(*i),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(inner) = inner {
                        self.resolve_fields(m, local, inner, &f.sub);
                    }
                }
                out.push((f.name.text.clone(), ty));
            } else {
                // The type's error is reported; keep the field so every use of it isn't a second error.
                out.push((f.name.text.clone(), Ty::Int));
            }
        }
        self.p.types[id].kind = TypeKind::Record(out);
    }

    fn resolve_type(&mut self, m: ModId, local: &LocalTypes, t: &TypeExpr) -> Result<Ty, ()> {
        match t {
            TypeExpr::Named(n) => self.resolve_type_name(m, local, &n.text, n.span),
            TypeExpr::Choice(cases) => {
                let mut seen = HashSet::new();
                for c in cases {
                    if !seen.insert(c.text.clone()) {
                        self.err(m, c.span, format!("case {} is listed twice", c.text), "list each case once");
                        return Err(());
                    }
                }
                // A choice is its cases: the same cases in the same order are the same type,
                // so a parameter can take a field's cases by writing them out.
                let cases: Vec<String> = cases.iter().map(|c| c.text.clone()).collect();
                if let Some(id) = self.p.choices.iter().position(|c| c.cases == cases) {
                    return Ok(Ty::Choice(id));
                }
                let id = self.p.choices.len();
                self.p.choices.push(ChoiceInfo { cases });
                Ok(Ty::Choice(id))
            }
            TypeExpr::Opt(inner) => {
                let ty = self.resolve_type(m, local, inner)?;
                if !ty.is_pointer() || matches!(ty, Ty::Opt(_)) {
                    let shown = self.p.show_ty(&ty);
                    self.err(
                        m,
                        inner.span(),
                        format!("`{shown} or none` is not supported in v0"),
                        "only records, Text, Id and lists may be missing; give this value a default instead",
                    );
                    return Err(());
                }
                Ok(Ty::Opt(Box::new(ty)))
            }
            TypeExpr::List(inner, n) => {
                let ty = self.resolve_type(m, local, inner)?;
                Ok(Ty::List(Box::new(ty), *n))
            }
        }
    }

    fn resolve_type_name(&mut self, m: ModId, local: &LocalTypes, name: &str, span: Span) -> Result<Ty, ()> {
        if let Some(t) = builtin(name) {
            return Ok(t);
        }
        if name == "List" {
            self.err(
                m,
                span,
                "a list type must state its item type and maximum",
                "write it as `List of Line up to 100`",
            );
            return Err(());
        }
        if let Some(&id) = local.get(name) {
            return Ok(self.ty_of_type(id));
        }
        for &u in &self.p.mods[m].uses.clone() {
            if let Some(id) = self.p.mods[u].owned {
                if self.p.types[id].name == name {
                    return Ok(self.ty_of_type(id));
                }
            }
        }
        for (o, mi) in self.p.mods.iter().enumerate() {
            if o == m {
                continue;
            }
            if let Some(id) = mi.owned {
                if self.p.types[id].name == name {
                    let owner = mi.name.clone();
                    self.err(
                        m,
                        span,
                        format!("{name} belongs to module {owner}, which is not in uses"),
                        format!("add `uses {owner}` to the module header"),
                    );
                    return Err(());
                }
            }
        }
        self.err(
            m,
            span,
            format!("there is no type named {name}"),
            format!(
                "use one of {}, a type from a module in uses, or define it with fields",
                BUILTINS.join(", ")
            ),
        );
        Err(())
    }

    fn ty_of_type(&self, id: TypeId) -> Ty {
        match self.p.types[id].kind {
            TypeKind::Wrap(_) => Ty::Wrap(id),
            TypeKind::Record(_) => Ty::Record(id),
        }
    }

    /// The type of a parameter: stated with `is`, or named after a type.
    fn param_ty(&mut self, m: ModId, p: &ast::Param) -> Result<Ty, ()> {
        let local = self.locals[m].clone();
        if let Some(t) = &p.ty {
            return self.resolve_type(m, &local, t);
        }
        let want = snake_to_pascal(&p.name.text);
        if let Some(t) = builtin(&want) {
            return Ok(t);
        }
        if let Some(&id) = local.get(&want) {
            return Ok(self.ty_of_type(id));
        }
        for &u in &self.p.mods[m].uses.clone() {
            if let Some(id) = self.p.mods[u].owned {
                if self.p.types[id].name == want {
                    return Ok(self.ty_of_type(id));
                }
            }
        }
        // Named after a type in a module that isn't used?
        for mi in &self.p.mods {
            if let Some(id) = mi.owned {
                if self.p.types[id].name == want && mi.name != self.p.mods[m].name {
                    let owner = mi.name.clone();
                    self.err(
                        m,
                        p.name.span,
                        format!("{want} belongs to module {owner}, which is not in uses"),
                        format!("add `uses {owner}` to the module header"),
                    );
                    return Err(());
                }
            }
        }
        self.err(
            m,
            p.name.span,
            format!("parameter `{}` needs a type", p.name.text),
            format!("write `{} is Int`, or name the parameter after its type", p.name.text),
        );
        Err(())
    }

    // ---- ports ----

    fn ports(&mut self) {
        for m in 0..self.p.mods.len() {
            let header = self.p.mods[m].ast.header.clone();
            let mut ports: Vec<PortInfo> = Vec::new();
            for h in &header {
                let HeaderItem::Port(pd) = h else { continue };
                if ports.iter().any(|p| p.name == pd.name.text) {
                    self.err(
                        m,
                        pd.name.span,
                        format!("port {} is declared twice", pd.name.text),
                        "declare each port once and list all its operations beneath it",
                    );
                    continue;
                }
                let kind = match pd.name.text.as_str() {
                    "Clock" => PortKind::Clock,
                    "Session" => PortKind::Session,
                    _ => PortKind::Storage,
                };
                let mut info = PortInfo {
                    name: pd.name.text.clone(),
                    kind: kind.clone(),
                    ops: vec![],
                    key: None,
                };
                for op in &pd.ops {
                    let local = self.locals[m].clone();
                    let returns = match &op.returns {
                        Some(t) => match self.resolve_type(m, &local, t) {
                            Ok(t) => Some(t),
                            Err(()) => continue,
                        },
                        None => None,
                    };
                    // A storage query's parameter named after a field of the row takes that field's type.
                    let row = match (&kind, op.kind, &returns) {
                        (PortKind::Storage, OpKind::Query, Some(Ty::Opt(t) | Ty::List(t, _))) => match t.as_ref() {
                            Ty::Record(rid) => Some(*rid),
                            _ => None,
                        },
                        _ => None,
                    };
                    let mut params = Vec::new();
                    let mut ok = true;
                    for prm in &op.params {
                        let field = row.and_then(|rid| self.p.fields(rid).iter().find(|(f, _)| *f == prm.name.text).cloned());
                        let t = match (&prm.ty, field) {
                            (None, Some((_, ft))) => Ok(ft),
                            _ => self.param_ty(m, prm),
                        };
                        match t {
                            Ok(t) => params.push((prm.name.text.clone(), t)),
                            Err(()) => ok = false,
                        }
                    }
                    if !ok {
                        continue;
                    }
                    if op.kind == OpKind::Command && returns.is_some() {
                        self.err(
                            m,
                            op.name.span,
                            "a port command returns nothing",
                            "remove the `returns` line, or make it a query",
                        );
                        continue;
                    }
                    let mut key_field = None;
                    let mut store = None;
                    match kind {
                        PortKind::Clock => {
                            if !(op.kind == OpKind::Query && op.name.text == "now" && params.is_empty() && returns == Some(Ty::Time)) {
                                self.err(
                                    m,
                                    op.name.span,
                                    "the Clock port has one operation: `query now` returning Time",
                                    "write `query now` with `returns Time` beneath it",
                                );
                                continue;
                            }
                        }
                        PortKind::Session => {
                            if !(op.kind == OpKind::Query && op.name.text == "email" && params.is_empty() && returns == Some(Ty::Text)) {
                                self.err(
                                    m,
                                    op.name.span,
                                    "the Session port has one operation: `query email` returning Text",
                                    "write `query email` with `returns Text` beneath it",
                                );
                                continue;
                            }
                        }
                        PortKind::Storage if op.kind == OpKind::Query => {
                            let Some(rid) = row else {
                                self.err(
                                    m,
                                    op.name.span,
                                    format!(
                                        "storage query {} must return `Type or none` or `List of Type up to N`",
                                        op.name.text
                                    ),
                                    "return one stored row as `Type or none`, or many as `List of Type up to N`",
                                );
                                continue;
                            };
                            let one = matches!(returns, Some(Ty::Opt(_)));
                            let tn = self.p.types[rid].name.clone();
                            match params.as_slice() {
                                [] if !one => store = Some(StoreOp::All),
                                [] => {
                                    self.err(
                                        m,
                                        op.name.span,
                                        format!("storage query {} needs the {tn} field it looks up", op.name.text),
                                        format!("write `query {} id`, naming the parameter after a {tn} field", op.name.text),
                                    );
                                    continue;
                                }
                                [(pname, pty)] => {
                                    let fields = self.p.fields(rid).to_vec();
                                    let Some(i) = fields.iter().position(|(f, _)| f == pname) else {
                                        self.err(
                                            m,
                                            op.name.span,
                                            format!("`{} {pname}` needs {tn} to have a field named {pname}", op.name.text),
                                            format!("name the parameter after the {tn} field it looks up"),
                                        );
                                        continue;
                                    };
                                    let ft = fields[i].1.clone();
                                    if !self.p.is_column(&ft) {
                                        self.err(
                                            m,
                                            op.name.span,
                                            format!("rows can't be looked up by {pname}, a {} field", self.p.show_ty(&ft)),
                                            "look up by a field that holds Int, Text, Id, Time, Bool or a case",
                                        );
                                        continue;
                                    }
                                    if *pty != ft {
                                        self.err(
                                            m,
                                            op.name.span,
                                            format!(
                                                "`{pname}` is {} here, but {tn}.{pname} is {}",
                                                self.p.show_ty(pty),
                                                self.p.show_ty(&ft)
                                            ),
                                            format!(
                                                "remove `is {}`: a lookup takes the type of the field it matches",
                                                self.p.show_ty(pty)
                                            ),
                                        );
                                        continue;
                                    }
                                    key_field = Some((rid, i));
                                    store = Some(if one { StoreOp::Find } else { StoreOp::Where });
                                }
                                _ => {
                                    self.err(
                                        m,
                                        op.name.span,
                                        format!("storage query {} matches more than one field", op.name.text),
                                        "look up by one field, then narrow the rows with `every` or `count of`",
                                    );
                                    continue;
                                }
                            }
                        }
                        PortKind::Storage => {
                            let shape = match (op.name.text.as_str(), params.as_slice()) {
                                ("save", [(_, Ty::Record(_))]) => Some(StoreOp::Save),
                                ("delete", [(_, Ty::Record(_))]) => Some(StoreOp::Delete),
                                _ => None,
                            };
                            let Some(shape) = shape else {
                                self.err(
                                    m,
                                    op.name.span,
                                    format!("storage port {} can't provide `{}`", pd.name.text, op.name.text),
                                    "storage commands are `command save value` and `command delete value`",
                                );
                                continue;
                            };
                            store = Some(shape);
                        }
                    }
                    let id = self.p.port_ops.len();
                    self.p.port_ops.push(PortOpInfo {
                        module: m,
                        port: pd.name.text.clone(),
                        port_kind: kind.clone(),
                        name: op.name.text.clone(),
                        kind: op.kind,
                        params,
                        returns,
                        key_field,
                        store,
                    });
                    info.ops.push(id);
                }
                if kind == PortKind::Storage {
                    // A storage port keeps one type of row.
                    let rows: Vec<(PortOpId, TypeId)> = info
                        .ops
                        .iter()
                        .filter_map(|&id| {
                            let po = &self.p.port_ops[id];
                            match (po.key_field, &po.params.first()) {
                                (Some((rid, _)), _) => Some((id, rid)),
                                (None, Some((_, Ty::Record(rid)))) => Some((id, *rid)),
                                _ => match &po.returns {
                                    Some(Ty::List(t, _)) => match t.as_ref() {
                                        Ty::Record(rid) => Some((id, *rid)),
                                        _ => None,
                                    },
                                    _ => None,
                                },
                            }
                        })
                        .collect();
                    if let Some(&(_, first)) = rows.first() {
                        if let Some(&(other, _)) = rows.iter().find(|(_, r)| *r != first) {
                            let (a, b) = (
                                self.p.types[first].name.clone(),
                                self.p.types[rows.iter().find(|(i, _)| *i == other).unwrap().1].name.clone(),
                            );
                            self.err(
                                m,
                                pd.name.span,
                                format!("port {} stores both {a} and {b}", pd.name.text),
                                format!("give {b} a storage port of its own"),
                            );
                        } else {
                            // The key: the field `find` matches, else a field named id, else the first field.
                            let fields = self.p.fields(first).to_vec();
                            let by_find = info.ops.iter().find_map(|&id| {
                                let po = &self.p.port_ops[id];
                                (po.name == "find" && po.store == Some(StoreOp::Find)).then(|| po.key_field.unwrap().1)
                            });
                            let key = by_find.unwrap_or_else(|| fields.iter().position(|(f, _)| f == "id").unwrap_or(0));
                            if !self.p.is_column(&fields[key].1) {
                                let tn = self.p.types[first].name.clone();
                                self.err(
                                    m,
                                    pd.name.span,
                                    format!(
                                        "port {} has no key for {tn}: {}.{} can't key a row",
                                        pd.name.text, tn, fields[key].0
                                    ),
                                    format!("give {tn} a field named id, or add `query find field` for the field that keys it"),
                                );
                            }
                            info.key = Some((first, key));
                            for &id in &info.ops {
                                if matches!(self.p.port_ops[id].store, Some(StoreOp::Save | StoreOp::Delete)) {
                                    self.p.port_ops[id].key_field = Some((first, key));
                                }
                            }
                        }
                    }
                }
                ports.push(info);
            }
            self.p.mods[m].ports = ports;
        }
    }

    // ---- operation signatures ----

    fn signatures(&mut self) {
        for m in 0..self.p.mods.len() {
            let items = self.p.mods[m].ast.items.clone();
            for item in &items {
                let Item::Op(op) = item else { continue };
                if self.p.ops.iter().any(|o| o.module == m && o.name == op.name.text) {
                    self.err(
                        m,
                        op.name.span,
                        format!("operation {} is declared twice", op.name.text),
                        "rename one of them",
                    );
                    continue;
                }
                let mut params = Vec::new();
                let mut ok = true;
                for prm in &op.params {
                    if params.iter().any(|p: &Param| p.name == prm.name.text) {
                        self.err(
                            m,
                            prm.name.span,
                            format!("parameter {} is named twice", prm.name.text),
                            "give each parameter its own name",
                        );
                        ok = false;
                        continue;
                    }
                    match self.param_ty(m, prm) {
                        Ok(ty) => params.push(Param {
                            label: prm.label.clone(),
                            name: prm.name.text.clone(),
                            ty,
                        }),
                        Err(()) => ok = false,
                    }
                }
                let mut returns = None;
                let mut reads = Vec::new();
                let mut writes = Vec::new();
                let mut expects = None;
                let mut has_does = false;
                for l in &op.lines {
                    match l {
                        OpLine::Returns(t, sp) => {
                            if op.kind == OpKind::Command {
                                self.err(m, *sp, "a command has no `returns`", "remove the line, or make this a query");
                                ok = false;
                                continue;
                            }
                            let local = self.locals[m].clone();
                            match self.resolve_type(m, &local, t) {
                                Ok(t) => returns = Some(t),
                                Err(()) => ok = false,
                            }
                        }
                        OpLine::Reads(ns, _) | OpLine::Writes(ns, _) => {
                            let is_write = matches!(l, OpLine::Writes(..));
                            if is_write && op.kind == OpKind::Query {
                                self.err(
                                    m,
                                    ns[0].span,
                                    format!("query {} writes {}; a query never writes", op.name.text, ns[0].text),
                                    "make it a command, or change `writes` to `reads`",
                                );
                                ok = false;
                            }
                            for n in ns {
                                if !self.p.mods[m].ports.iter().any(|p| p.name == n.text) {
                                    self.err(
                                        m,
                                        n.span,
                                        format!("{} is not a declared port", n.text),
                                        builtin_port_fix(&n.text)
                                            .unwrap_or_else(|| format!("declare `port {}` in the module header", n.text)),
                                    );
                                    ok = false;
                                } else if is_write {
                                    writes.push(n.text.clone());
                                } else {
                                    reads.push(n.text.clone());
                                }
                            }
                        }
                        OpLine::Expects(n, _) => expects = Some(*n),
                        OpLine::Does(..) => has_does = true,
                        _ => {}
                    }
                }
                if op.kind == OpKind::Query && returns.is_none() && !op.lines.iter().any(|l| matches!(l, OpLine::Returns(..))) {
                    self.err(
                        m,
                        op.span,
                        format!("query {} has no `returns`", op.name.text),
                        "add a `returns Type` line under the query",
                    );
                    ok = false;
                }
                if !has_does {
                    self.err(
                        m,
                        op.span,
                        format!("{} {} has no `does` block", op.kind.word(), op.name.text),
                        "add `does` with the body indented beneath it",
                    );
                    ok = false;
                }
                let owned = self.p.mods[m].owned;
                let owned_ty = owned.map(|o| self.ty_of_type(o));
                let owned_params: Vec<usize> = params
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| Some(&p.ty) == owned_ty.as_ref())
                    .map(|(i, _)| i)
                    .collect();
                if op.kind == OpKind::Command && ok {
                    let tn = owned.map(|o| self.p.types[o].name.clone()).unwrap_or_default();
                    if owned_params.len() != 1 {
                        self.err(
                            m,
                            op.span,
                            format!(
                                "command {} must take exactly one {tn}, it takes {}",
                                op.name.text,
                                owned_params.len()
                            ),
                            format!("give it one parameter of type {tn}, as in `{}`", tn.to_lowercase()),
                        );
                        ok = false;
                    }
                }
                let src = &self.p.mods[m].src;
                let text = src.lines[op.first_line - 1..op.last_line].join("\n");
                self.p.ops.push(OpInfo {
                    module: m,
                    name: op.name.text.clone(),
                    kind: op.kind,
                    params,
                    returns,
                    owned_param: owned_params.first().copied(),
                    reads,
                    writes,
                    expects,
                    requires: vec![],
                    because: vec![],
                    ensures: vec![],
                    examples: vec![],
                    body: vec![],
                    span: op.span,
                    text,
                });
                if !ok {
                    self.broken.insert(self.p.ops.len() - 1);
                }
            }
        }
    }

    // ---- bodies, contracts, examples ----

    fn bodies(&mut self) {
        for id in 0..self.p.ops.len() {
            if self.broken.contains(&id) {
                continue;
            }
            let m = self.p.ops[id].module;
            let ast_op = self.p.mods[m]
                .ast
                .items
                .iter()
                .find_map(|i| match i {
                    Item::Op(o) if o.name.text == self.p.ops[id].name => Some(o.clone()),
                    _ => None,
                })
                .unwrap();
            let mut t = Typer {
                p: &self.p,
                m,
                op: id,
                wh: Where::Body,
                scope: vec![],
                diags: vec![],
                callees: vec![],
            };
            let mut requires = Vec::new();
            let mut because = Vec::new();
            let mut ensures = Vec::new();
            let mut examples = Vec::new();
            let mut body = Vec::new();
            for l in &ast_op.lines {
                match l {
                    OpLine::Requires(e, why, sp) => {
                        t.reset(Where::Requires);
                        if let Ok(x) = t.bool_expr(e) {
                            requires.push((x, *sp));
                            because.push(why.clone());
                        }
                    }
                    OpLine::Ensures(e, sp) => {
                        t.reset(Where::Ensures);
                        t.bind_before_result();
                        if let Ok(x) = t.bool_expr(e) {
                            ensures.push((x, *sp));
                        }
                    }
                    OpLine::Example(ex) => {
                        if let Ok(x) = t.example(ex) {
                            examples.push(x);
                        }
                    }
                    OpLine::Does(stmts, _) => {
                        t.reset(Where::Body);
                        let want = t.p.ops[id].returns.clone();
                        let is_query = t.p.ops[id].kind == OpKind::Query;
                        if let Ok(b) = t.stmts(stmts, is_query, want.as_ref(), true) {
                            body = b;
                        }
                    }
                    _ => {}
                }
            }
            let callees = std::mem::take(&mut t.callees);
            let mut diags = std::mem::take(&mut t.diags);
            let failed = diags.iter().any(|d| d.is_error());
            self.diags.append(&mut diags);
            let op = &mut self.p.ops[id];
            op.requires = requires;
            op.because = because;
            op.ensures = ensures;
            op.examples = examples;
            op.body = body;
            self.callees.insert(id, callees);
            if failed {
                self.broken.insert(id);
                continue;
            }
            // A command saves its owned value at most once.
            if self.p.ops[id].kind == OpKind::Command {
                let op = &self.p.ops[id];
                let n = saves(&self.p, &op.body, op.owned_param.map(|i| op.params[i].name.as_str()));
                if n > 1 {
                    let span = self.p.ops[id].span;
                    let name = self.p.ops[id].name.clone();
                    self.err(
                        m,
                        span,
                        format!("command {name} can save {n} times; a command saves at most once"),
                        "build the final value with `with` and save it once",
                    );
                    self.broken.insert(id);
                }
            }
            // Every operation takes or returns the owned type.
            if let Some(owned) = self.p.mods[m].owned {
                let op = &self.p.ops[id];
                let touches =
                    op.params.iter().any(|p| mentions(&p.ty, owned)) || op.returns.as_ref().map(|r| mentions(r, owned)).unwrap_or(false);
                if !touches {
                    let tn = self.p.types[owned].name.clone();
                    let (span, name, kind) = (op.span, op.name.clone(), op.kind.word());
                    self.warn(
                        m,
                        span,
                        format!("{kind} {name} neither takes nor returns {tn}"),
                        format!("take or return a {tn}, or move {name} to the module that owns its types"),
                    );
                }
            }
        }
    }

    fn recursion(&mut self) {
        let mut reported = HashSet::new();
        for start in 0..self.p.ops.len() {
            let mut stack = vec![(start, 0usize)];
            let mut path = vec![start];
            let mut seen = HashSet::new();
            // Depth-first search for a path back to start.
            let mut found = None;
            while let Some((node, idx)) = stack.pop() {
                let next = self.callees.get(&node).and_then(|c| c.get(idx)).copied();
                match next {
                    Some(n) => {
                        stack.push((node, idx + 1));
                        if n == start {
                            found = Some(path.clone());
                            break;
                        }
                        if seen.insert(n) {
                            stack.push((n, 0));
                            path.push(n);
                        }
                    }
                    None => {
                        path.pop();
                    }
                }
            }
            if let Some(cycle) = found {
                let mut key = cycle.clone();
                key.sort();
                if !reported.insert(key) {
                    continue;
                }
                let op = &self.p.ops[start];
                let names: Vec<String> = cycle
                    .iter()
                    .chain(std::iter::once(&start))
                    .map(|i| self.p.ops[*i].name.clone())
                    .collect();
                let (m, span) = (op.module, op.span);
                let msg = if cycle.len() == 1 {
                    format!("{} calls itself; recursion is not supported in v0", op.name)
                } else {
                    format!("recursion is not supported in v0: {}", names.join(" calls "))
                };
                self.err(m, span, msg, "rewrite it with a list expression such as `sum of` or `every`");
                for i in cycle {
                    self.broken.insert(i);
                }
            }
        }
    }

    fn cohesion(&mut self) {
        for m in 0..self.p.mods.len() {
            let ops: Vec<OpId> = (0..self.p.ops.len()).filter(|&i| self.p.ops[i].module == m).collect();
            if ops.len() < 2 {
                continue;
            }
            let type_sets: Vec<HashSet<TypeId>> = ops
                .iter()
                .map(|&i| {
                    let op = &self.p.ops[i];
                    let mut s = HashSet::new();
                    for p in &op.params {
                        named_types(&p.ty, &mut s);
                    }
                    if let Some(r) = &op.returns {
                        named_types(r, &mut s);
                    }
                    s
                })
                .collect();
            // Union-find over operations that share a type.
            let mut group: Vec<usize> = (0..ops.len()).collect();
            fn find(g: &mut [usize], i: usize) -> usize {
                if g[i] != i {
                    let r = find(g, g[i]);
                    g[i] = r;
                }
                g[i]
            }
            for a in 0..ops.len() {
                for b in a + 1..ops.len() {
                    if !type_sets[a].is_disjoint(&type_sets[b]) {
                        let (ra, rb) = (find(&mut group, a), find(&mut group, b));
                        group[ra] = rb;
                    }
                }
            }
            let roots: HashSet<usize> = (0..ops.len()).map(|i| find(&mut group, i)).collect();
            if roots.len() > 1 {
                let mut groups: Vec<Vec<String>> = Vec::new();
                let mut order: Vec<usize> = Vec::new();
                for (i, &op) in ops.iter().enumerate() {
                    let r = find(&mut group, i);
                    let gi = match order.iter().position(|x| *x == r) {
                        Some(gi) => gi,
                        None => {
                            order.push(r);
                            groups.push(vec![]);
                            groups.len() - 1
                        }
                    };
                    groups[gi].push(self.p.ops[op].name.clone());
                }
                let shown: Vec<String> = groups.iter().map(|g| g.join(", ")).collect();
                let span = self.p.mods[m].ast.name.span;
                let name = self.p.mods[m].name.clone();
                self.warn(
                    m,
                    span,
                    format!("module {name} splits into groups that share no types: {}", shown.join(" | ")),
                    "split the module in two, one per group",
                );
            }
        }
    }
}

fn mentions(t: &Ty, id: TypeId) -> bool {
    match t {
        Ty::Record(i) | Ty::Wrap(i) => *i == id,
        Ty::Opt(t) | Ty::List(t, _) => mentions(t, id),
        _ => false,
    }
}

fn named_types(t: &Ty, out: &mut HashSet<TypeId>) {
    match t {
        Ty::Record(i) | Ty::Wrap(i) => {
            out.insert(*i);
        }
        Ty::Opt(t) | Ty::List(t, _) => named_types(t, out),
        _ => {}
    }
}

/// The most port writes any path through a body makes, counting saves made by a called command
/// when it is handed `owned`, the value this command owns.
pub fn saves(p: &Program, stmts: &[TStmt], owned: Option<&str>) -> usize {
    let mut n = 0;
    for s in stmts {
        match s {
            TStmt::Expr(TExpr { k: K::Port(id, _), .. }) if p.port_ops[*id].kind == OpKind::Command => n += 1,
            TStmt::Expr(TExpr {
                k: K::Call(callee, args), ..
            }) => {
                let c = &p.ops[*callee];
                if let (OpKind::Command, Some(k), Some(name)) = (c.kind, c.owned_param, owned) {
                    if matches!(&args[k].k, K::Var(v) if v == name) {
                        n += saves(p, &c.body, Some(&c.params[k].name));
                    }
                }
            }
            TStmt::When(arms, other) => {
                let mut best = other.as_ref().map(|o| saves(p, o, owned)).unwrap_or(0);
                for (_, b) in arms {
                    best = best.max(saves(p, b, owned));
                }
                n += best;
            }
            _ => {}
        }
    }
    n
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Where {
    Requires,
    Ensures,
    Body,
    Then,
    Given,
}

struct Typer<'a> {
    p: &'a Program,
    m: ModId,
    op: OpId,
    wh: Where,
    scope: Vec<(String, Ty)>,
    diags: Vec<Diag>,
    callees: Vec<OpId>,
}

type R<T> = Result<T, ()>;

impl<'a> Typer<'a> {
    fn src(&self) -> &Source {
        &self.p.mods[self.m].src
    }

    fn err<T>(&mut self, span: Span, msg: impl Into<String>, fix: impl Into<String>) -> R<T> {
        let d = self.src().error(span, msg, fix);
        self.diags.push(d);
        Err(())
    }

    fn opi(&self) -> &OpInfo {
        &self.p.ops[self.op]
    }

    fn reset(&mut self, wh: Where) {
        self.wh = wh;
        self.scope = self.opi().params.iter().map(|p| (p.name.clone(), p.ty.clone())).collect();
    }

    fn bind_before_result(&mut self) {
        if let Some(i) = self.opi().owned_param {
            let t = self.opi().params[i].ty.clone();
            self.scope.push(("before".into(), t));
        }
        if let Some(r) = self.opi().returns.clone() {
            self.scope.push(("result".into(), r));
        }
    }

    /// Inside a branch where these names were compared with `none`, they have the type underneath.
    fn narrow(&mut self, names: &[String]) {
        for name in names {
            if let Some(Ty::Opt(inner)) = self.lookup(name) {
                self.scope.push((name.clone(), *inner));
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<Ty> {
        self.scope.iter().rev().find(|(n, _)| n == name).map(|(_, t)| t.clone())
    }

    fn show(&self, t: &Ty) -> String {
        self.p.show_ty(t)
    }

    fn numeric(&self, t: &Ty) -> bool {
        match t {
            Ty::Int => true,
            Ty::Wrap(id) => matches!(self.p.types[*id].kind, TypeKind::Wrap(Ty::Int)),
            _ => false,
        }
    }

    fn base(&self, t: &Ty) -> Ty {
        match t {
            Ty::Wrap(id) => match &self.p.types[*id].kind {
                TypeKind::Wrap(b) => b.clone(),
                _ => t.clone(),
            },
            _ => t.clone(),
        }
    }

    /// Can a value of type `got` stand where `want` is expected?
    fn compat(&self, want: &Ty, got: &Ty) -> bool {
        if want == got {
            return true;
        }
        if self.numeric(want) && self.numeric(got) {
            return true;
        }
        match (want, got) {
            (Ty::Id, Ty::Text) | (Ty::Text, Ty::Id) => true,
            (Ty::Opt(_), Ty::NoneLit) => true,
            (Ty::Opt(t), g) => self.compat(t, g),
            (Ty::List(a, _), Ty::List(b, _)) => self.compat(a, b),
            (Ty::Wrap(_), g) if !matches!(g, Ty::Wrap(_)) => self.compat(&self.base(want), g),
            (w, Ty::Wrap(_)) if !matches!(w, Ty::Wrap(_)) => self.compat(w, &self.base(got)),
            _ => false,
        }
    }

    fn bool_expr(&mut self, e: &Expr) -> R<TExpr> {
        let x = self.expr(e, Some(&Ty::Bool))?;
        if x.ty != Ty::Bool {
            let shown = self.show(&x.ty);
            return self.err(
                e.span,
                format!("this is a {shown}, but a condition must be true or false"),
                "compare it, as in `amount > 0`",
            );
        }
        Ok(x)
    }

    fn mk(&self, k: K, ty: Ty, span: Span) -> TExpr {
        TExpr { k, ty, span }
    }

    /// Is this a bare name that is not a value in scope, so it may be a case?
    fn case_candidate(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Name(n) => self.lookup(n).is_none() && !self.p.ops.iter().any(|o| o.module == self.m && o.name == *n),
            _ => false,
        }
    }

    fn visible_choices(&self) -> Vec<ChoiceId> {
        let mut mods = vec![self.m];
        mods.extend(self.p.mods[self.m].uses.iter().copied());
        let mut out = Vec::new();
        for t in &self.p.types {
            if !mods.contains(&t.module) {
                continue;
            }
            if let TypeKind::Record(fs) = &t.kind {
                for (_, ft) in fs {
                    if let Ty::Choice(c) = ft {
                        out.push(*c);
                    }
                }
            }
        }
        out
    }

    fn expr(&mut self, e: &Expr, want: Option<&Ty>) -> R<TExpr> {
        let span = e.span;
        match &e.kind {
            ExprKind::Int(n) => Ok(self.mk(K::Int(*n), Ty::Int, span)),
            ExprKind::Text(s) => Ok(self.mk(K::Text(s.clone()), Ty::Text, span)),
            ExprKind::Bool(b) => Ok(self.mk(K::Bool(*b), Ty::Bool, span)),
            ExprKind::None => Ok(self.mk(K::None, Ty::NoneLit, span)),
            ExprKind::Name(n) => {
                if let Some(t) = self.lookup(n) {
                    return Ok(self.mk(K::Var(n.clone()), t, span));
                }
                if n == "before" {
                    return self.err(span, "`before` is only available in `ensures`", "use the parameter itself here");
                }
                if n == "result" {
                    return self.err(
                        span,
                        "`result` is only available in a query's `ensures` and `then`",
                        "use the value directly here",
                    );
                }
                // A bare name is a call only to an operation that takes nothing, so a command
                // named `got` doesn't hide the case `got`.
                let op = self
                    .p
                    .ops
                    .iter()
                    .find(|o| o.module == self.m && o.name == *n)
                    .map(|o| o.params.is_empty());
                if op == Some(true) {
                    return self.call(&CallTarget::Local(n.clone()), &[], span, false);
                }
                // A case name.
                if let Some(Ty::Choice(c)) = want {
                    if let Some(i) = self.p.choices[*c].cases.iter().position(|x| x == n) {
                        return Ok(self.mk(K::Case(i as u32), Ty::Choice(*c), span));
                    }
                }
                let hits: Vec<(ChoiceId, usize)> = self
                    .visible_choices()
                    .into_iter()
                    .filter_map(|c| self.p.choices[c].cases.iter().position(|x| x == n).map(|i| (c, i)))
                    .collect();
                if hits.is_empty() && op == Some(false) {
                    return self.call(&CallTarget::Local(n.clone()), &[], span, false);
                }
                match hits.as_slice() {
                    [(c, i)] => Ok(self.mk(K::Case(*i as u32), Ty::Choice(*c), span)),
                    [] => {
                        let m = self.m;
                        let near = closest(
                            n,
                            self.scope
                                .iter()
                                .map(|(x, _)| x.as_str())
                                // Only operations that work as a bare value: queries with no parameters.
                                .chain(
                                    self.p
                                        .ops
                                        .iter()
                                        .filter(|o| o.module == m && o.kind == OpKind::Query && o.params.is_empty())
                                        .map(|o| o.name.as_str()),
                                ),
                        )
                        .map(str::to_string);
                        let fix = match near {
                            Some(k) => format!("change it to `{k}`, or declare `{n}` as a parameter or with `let {n} = ...`"),
                            None => format!("declare `{n}` as a parameter or with `let {n} = ...`"),
                        };
                        self.err(span, format!("`{n}` is not defined here"), fix)
                    }
                    _ => self.err(
                        span,
                        format!("`{n}` is a case of more than one type"),
                        "compare it with a field of the type you mean, as in `account.status == open`",
                    ),
                }
            }
            ExprKind::Type(c) => self.err(
                span,
                format!("{c} is a type, not a value"),
                format!("build one with `{c} with field: value, ...`"),
            ),
            ExprKind::Field(b, f) => {
                let base = self.expr(b, None)?;
                match &base.ty {
                    Ty::Record(id) => {
                        let fs = self.p.fields(*id);
                        match fs.iter().position(|(n, _)| *n == f.text) {
                            Some(i) => {
                                let t = fs[i].1.clone();
                                Ok(self.mk(K::Field(Box::new(base), i), t, span))
                            }
                            None => {
                                let names: Vec<&str> = fs.iter().map(|(n, _)| n.as_str()).collect();
                                let tn = self.p.types[*id].name.clone();
                                let fix = match closest(&f.text, names.iter().copied()) {
                                    Some(k) => format!("change `{}` to `{k}`; its fields are {}", f.text, names.join(", ")),
                                    None => format!("use one of its fields: {}", names.join(", ")),
                                };
                                self.err(f.span, format!("{tn} has no field `{}`", f.text), fix)
                            }
                        }
                    }
                    Ty::Opt(_) => self.err(
                        f.span,
                        format!("this value may be none, so `.{}` can't be read", f.text),
                        "name it with `let`, then read it inside `when name != none`",
                    ),
                    t => {
                        let shown = self.show(t);
                        self.err(f.span, format!("a {shown} has no fields"), "read fields only from records")
                    }
                }
            }
            ExprKind::Call(t, args) => self.call(t, args, span, false),
            ExprKind::Not(x) => {
                let x = self.bool_expr(x)?;
                Ok(self.mk(K::Not(Box::new(x)), Ty::Bool, span))
            }
            ExprKind::Bin(op, l, r) => self.bin(*op, l, r, span),
            ExprKind::With(base, fields) => self.with(base, fields, span),
            ExprKind::Count(x) => {
                let l = self.expr(x, None)?;
                if !matches!(l.ty, Ty::List(..)) {
                    let shown = self.show(&l.ty);
                    return self.err(
                        x.span,
                        format!("`count of` needs a list, this is a {shown}"),
                        "count a list field, as in `count of invoice.lines`",
                    );
                }
                Ok(self.mk(K::Count(Box::new(l)), Ty::Int, span))
            }
            ExprKind::Sum { body, var, list } => {
                let (l, item) = self.list(list)?;
                let n = self.scope.len();
                self.scope.push((var.text.clone(), item));
                let b = self.expr(body, None);
                self.scope.truncate(n);
                let b = b?;
                if !self.numeric(&b.ty) {
                    let shown = self.show(&b.ty);
                    return self.err(
                        body.span,
                        format!("`sum of` adds numbers, this is a {shown}"),
                        "sum a number, as in `sum of line.price for each line in invoice.lines`",
                    );
                }
                let ty = b.ty.clone();
                Ok(self.mk(
                    K::Sum {
                        var: var.text.clone(),
                        list: Box::new(l),
                        body: Box::new(b),
                    },
                    ty,
                    span,
                ))
            }
            ExprKind::Every { var, list, cond } => {
                let (l, item) = self.list(list)?;
                let n = self.scope.len();
                self.scope.push((var.text.clone(), item));
                let c = self.bool_expr(cond);
                self.scope.truncate(n);
                let c = c?;
                Ok(self.mk(
                    K::Every {
                        var: var.text.clone(),
                        list: Box::new(l),
                        cond: Box::new(c),
                    },
                    Ty::Bool,
                    span,
                ))
            }
        }
    }

    fn list(&mut self, e: &Expr) -> R<(TExpr, Ty)> {
        let l = self.expr(e, None)?;
        match &l.ty {
            Ty::List(t, _) => {
                let t = (**t).clone();
                Ok((l, t))
            }
            t => {
                let shown = self.show(t);
                self.err(
                    e.span,
                    format!("this needs a list, but it is a {shown}"),
                    "iterate over a list field, as in `invoice.lines`",
                )
            }
        }
    }

    fn bin(&mut self, op: BinOp, l: &Expr, r: &Expr, span: Span) -> R<TExpr> {
        match op {
            BinOp::And | BinOp::Or => {
                let a = self.bool_expr(l)?;
                // The right side runs only when the left decided nothing: after `x != none and`,
                // or after `x == none or`, `x` is known.
                let n = self.scope.len();
                let known = none_tests(l, if op == BinOp::And { BinOp::Ne } else { BinOp::Eq });
                let known = if op == BinOp::Or && !matches!(&l.kind, ExprKind::Bin(BinOp::Eq, ..)) {
                    vec![]
                } else {
                    known
                };
                self.narrow(&known);
                let b = self.bool_expr(r);
                self.scope.truncate(n);
                let b = b?;
                let k = if op == BinOp::And {
                    K::And(Box::new(a), Box::new(b))
                } else {
                    K::Or(Box::new(a), Box::new(b))
                };
                Ok(self.mk(k, Ty::Bool, span))
            }
            _ if op.is_cmp() => {
                let (a, b) = if self.case_candidate(l) && !self.case_candidate(r) {
                    let b = self.expr(r, None)?;
                    let a = self.expr(l, Some(&b.ty.clone()))?;
                    (a, b)
                } else {
                    let a = self.expr(l, None)?;
                    let b = self.expr(r, Some(&a.ty.clone()))?;
                    (a, b)
                };
                if matches!(op, BinOp::Eq | BinOp::Ne) {
                    if !(self.compat(&a.ty, &b.ty) || self.compat(&b.ty, &a.ty)) {
                        let (x, y) = (self.show(&a.ty), self.show(&b.ty));
                        return self.err(span, format!("can't compare a {x} with a {y}"), "compare values of the same type");
                    }
                } else {
                    let ok = (self.numeric(&a.ty) && self.numeric(&b.ty)) || (a.ty == Ty::Time && b.ty == Ty::Time);
                    if !ok {
                        let (x, y) = (self.show(&a.ty), self.show(&b.ty));
                        return self.err(
                            span,
                            format!("`{}` orders numbers or times, not a {x} and a {y}", op.text()),
                            "use `==` or `!=`, or compare numbers",
                        );
                    }
                }
                Ok(self.mk(K::Cmp(op, Box::new(a), Box::new(b)), Ty::Bool, span))
            }
            BinOp::Plus => {
                let (a, item) = self.list(l)?;
                let b = self.expr(r, Some(&item))?;
                if !self.compat(&item, &b.ty) {
                    let (x, y) = (self.show(&item), self.show(&b.ty));
                    return self.err(r.span, format!("this list holds {x}, not {y}"), format!("add a {x} to it"));
                }
                let ty = a.ty.clone();
                Ok(self.mk(K::Plus(Box::new(a), Box::new(b)), ty, span))
            }
            _ => {
                let a = self.expr(l, None)?;
                let b = self.expr(r, None)?;
                for (x, e) in [(&a, l), (&b, r)] {
                    if !self.numeric(&x.ty) {
                        let shown = self.show(&x.ty);
                        return self.err(
                            e.span,
                            format!("`{}` works on numbers, this is a {shown}", op.text()),
                            "use Int, or a type declared `as Int`",
                        );
                    }
                }
                let ty = if matches!(a.ty, Ty::Wrap(_)) { a.ty.clone() } else { b.ty.clone() };
                Ok(self.mk(K::Arith(op, Box::new(a), Box::new(b)), ty, span))
            }
        }
    }

    fn with(&mut self, base: &Expr, fields: &[(ast::Name, Expr)], span: Span) -> R<TExpr> {
        if let ExprKind::Type(tn) = &base.kind {
            let local = self
                .p
                .types
                .iter()
                .position(|t| t.name == *tn && (t.module == self.m || self.p.mods[self.m].uses.contains(&t.module)));
            let Some(id) = local else {
                return self.err(
                    base.span,
                    format!("there is no type named {tn} here"),
                    "build a type this module owns or uses",
                );
            };
            let fs = self.p.fields(id).to_vec();
            if fs.is_empty() {
                return self.err(
                    base.span,
                    format!("{tn} has no fields to fill"),
                    "use a number or text value instead",
                );
            }
            let mut vals: Vec<Option<TExpr>> = vec![None; fs.len()];
            for (n, v) in fields {
                let Some(i) = fs.iter().position(|(f, _)| *f == n.text) else {
                    return self.err(
                        n.span,
                        format!("{tn} has no field `{}`", n.text),
                        format!("use its fields: {}", fs.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", ")),
                    );
                };
                if vals[i].is_some() {
                    return self.err(n.span, format!("field `{}` is given twice", n.text), "give each field once");
                }
                let x = self.expr(v, Some(&fs[i].1))?;
                if !self.compat(&fs[i].1, &x.ty) {
                    let (a, b) = (self.show(&fs[i].1), self.show(&x.ty));
                    return self.err(v.span, format!("field `{}` is a {a}, not a {b}", n.text), format!("give it a {a}"));
                }
                vals[i] = Some(x);
            }
            let missing: Vec<&str> = fs
                .iter()
                .zip(&vals)
                .filter(|(_, v)| v.is_none())
                .map(|(f, _)| f.0.as_str())
                .collect();
            if !missing.is_empty() {
                return self.err(
                    span,
                    format!("building a {tn} needs every field; missing: {}", missing.join(", ")),
                    format!("add `{}: value`", missing[0]),
                );
            }
            return Ok(self.mk(K::New(id, vals.into_iter().map(|v| v.unwrap()).collect()), Ty::Record(id), span));
        }
        let b = self.expr(base, None)?;
        let Ty::Record(id) = b.ty.clone() else {
            let shown = self.show(&b.ty);
            return self.err(
                base.span,
                format!("`with` copies a record, this is a {shown}"),
                "use `with` on a record value",
            );
        };
        let fs = self.p.fields(id).to_vec();
        let mut out = Vec::new();
        for (n, v) in fields {
            let Some(i) = fs.iter().position(|(f, _)| *f == n.text) else {
                let tn = self.p.types[id].name.clone();
                return self.err(
                    n.span,
                    format!("{tn} has no field `{}`", n.text),
                    format!("use its fields: {}", fs.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", ")),
                );
            };
            let x = self.expr(v, Some(&fs[i].1))?;
            if !self.compat(&fs[i].1, &x.ty) {
                let (a, bb) = (self.show(&fs[i].1), self.show(&x.ty));
                return self.err(v.span, format!("field `{}` is a {a}, not a {bb}", n.text), format!("give it a {a}"));
            }
            out.push((i, x));
        }
        Ok(self.mk(K::With(Box::new(b), out), Ty::Record(id), span))
    }

    fn signature(&self, params: &[Param], name: &str) -> String {
        let parts: Vec<String> = params
            .iter()
            .map(|p| match &p.label {
                Some(l) => format!("{l}: {}", p.name),
                None => p.name.clone(),
            })
            .collect();
        if parts.is_empty() {
            name.to_string()
        } else {
            format!("{name} {}", parts.join(", "))
        }
    }

    fn match_args(&mut self, params: &[Param], args: &[ast::Arg], shown: &str, span: Span) -> R<Vec<TExpr>> {
        let folded = fold_with(params, args);
        // Folding is kept only when it makes the call fit, so a mistyped label still says so.
        let args = if folded.len() == params.len() { &folded[..] } else { args };
        let sig = self.signature(params, shown);
        if args.len() != params.len() {
            return self.err(
                span,
                format!(
                    "{shown} takes {} argument{}, this call passes {}",
                    params.len(),
                    if params.len() == 1 { "" } else { "s" },
                    args.len()
                ),
                format!("call it as `{sig}`"),
            );
        }
        let mut out = Vec::new();
        for (a, p) in args.iter().zip(params) {
            if a.label != p.label {
                let msg = match &p.label {
                    Some(l) => format!("this argument needs the label `{l}:`"),
                    None => format!("`{}:` is not a label of {shown}", a.label.clone().unwrap_or_default()),
                };
                return self.err(a.expr.span, msg, format!("call it as `{sig}`"));
            }
            let x = self.expr(&a.expr, Some(&p.ty))?;
            if !self.compat(&p.ty, &x.ty) {
                let (w, g) = (self.show(&p.ty), self.show(&x.ty));
                return self.err(a.expr.span, format!("`{}` is a {w}, this is a {g}", p.name), format!("pass a {w}"));
            }
            out.push(x);
        }
        Ok(out)
    }

    fn call(&mut self, target: &CallTarget, args: &[ast::Arg], span: Span, stmt: bool) -> R<TExpr> {
        let me = self.m;
        let (callee_mod, name) = match target {
            CallTarget::Local(n) => (me, n.clone()),
            CallTarget::Qualified(cap, n) => {
                if self.p.mods[me].ports.iter().any(|p| p.name == *cap) {
                    return self.port_call(cap, n, args, span, stmt);
                }
                if *cap == self.p.mods[me].name {
                    (me, n.clone())
                } else if let Some(id) = self.p.mods.iter().position(|m| m.name == *cap) {
                    if !self.p.mods[me].uses.contains(&id) {
                        let mine = self.p.mods[me].name.clone();
                        return self.err(
                            span,
                            format!("{mine} calls {cap}.{n}, but {cap} is not in uses"),
                            format!("add `uses {cap}` to the module header"),
                        );
                    }
                    (id, n.clone())
                } else {
                    let known: Vec<&str> = self.p.mods[me]
                        .ports
                        .iter()
                        .map(|p| p.name.as_str())
                        .chain(self.p.mods[me].uses.iter().map(|u| self.p.mods[*u].name.as_str()))
                        .chain(std::iter::once(self.p.mods[me].name.as_str()))
                        .collect();
                    let fix = match builtin_port_fix(cap) {
                        Some(f) => f,
                        None => match closest(cap, known) {
                            Some(k) => format!("change `{cap}` to `{k}`, or declare `port {cap}` in the module header"),
                            None => format!(
                                "declare `port {cap}` in the module header, or add {}.mz to the project",
                                cap.to_lowercase()
                            ),
                        },
                    };
                    return self.err(span, format!("{cap} is not a declared port or a module"), fix);
                }
            }
        };
        let Some(callee) = self.p.ops.iter().position(|o| o.module == callee_mod && o.name == name) else {
            let mn = self.p.mods[callee_mod].name.clone();
            // Offer a command only where a command may be called: a command's body.
            let commands_ok = self.opi().kind == OpKind::Command && matches!(self.wh, Where::Body);
            let near = closest(
                &name,
                self.p
                    .ops
                    .iter()
                    .filter(|o| o.module == callee_mod && (commands_ok || o.kind == OpKind::Query))
                    .map(|o| o.name.as_str()),
            );
            let fix = match near {
                Some(k) => format!("change `{name}` to `{k}`, or declare it with `query` or `command`"),
                None => "check the spelling, or declare it with `query` or `command`".to_string(),
            };
            return self.err(span, format!("{mn} has no operation named `{name}`"), fix);
        };
        let shown = match target {
            CallTarget::Local(n) => n.clone(),
            CallTarget::Qualified(c, n) => format!("{c}.{n}"),
        };
        let params = self.p.ops[callee].params.clone();
        let targs = self.match_args(&params, args, &shown, span)?;
        let ck = self.p.ops[callee].kind;
        if ck == OpKind::Command {
            let mine = self.opi().name.clone();
            if self.opi().kind == OpKind::Query {
                return self.err(
                    span,
                    format!("query {mine} calls command {shown}; a query never writes"),
                    format!("make {mine} a command, or call a query instead"),
                );
            }
            match self.wh {
                Where::Requires | Where::Ensures => return self.err(span, "contracts never call commands", "call a query here instead"),
                Where::Then | Where::Given => {
                    return self.err(
                        span,
                        "an example's `given` and `then` never call commands",
                        "check the result with a query or a field instead",
                    )
                }
                Where::Body => {}
            }
            if !stmt {
                return self.err(
                    span,
                    format!("command {shown} has no value to use"),
                    "call it on its own line in the body",
                );
            }
        }
        self.callees.push(callee);
        let ty = self.p.ops[callee].returns.clone().unwrap_or(Ty::Unit);
        Ok(self.mk(K::Call(callee, targs), ty, span))
    }

    fn port_call(&mut self, port: &str, name: &str, args: &[ast::Arg], span: Span, stmt: bool) -> R<TExpr> {
        let me = self.m;
        let info = self.p.mods[me].ports.iter().find(|p| p.name == port).unwrap().clone();
        let Some(id) = info.ops.iter().copied().find(|&i| self.p.port_ops[i].name == name) else {
            return self.err(
                span,
                format!("port {port} does not list `{name}`"),
                format!("add `{name}` under `port {port}` in the module header"),
            );
        };
        let po = self.p.port_ops[id].clone();
        let params: Vec<Param> = po
            .params
            .iter()
            .map(|(n, t)| Param {
                label: None,
                name: n.clone(),
                ty: t.clone(),
            })
            .collect();
        let shown = format!("{port}.{name}");
        let targs = self.match_args(&params, args, &shown, span)?;
        let op = self.opi().clone();
        if po.kind == OpKind::Command {
            if op.kind == OpKind::Query {
                return self.err(
                    span,
                    format!("query {} writes through {shown}; a query never writes", op.name),
                    format!("make {} a command", op.name),
                );
            }
            match self.wh {
                Where::Body => {}
                Where::Requires | Where::Ensures => {
                    return self.err(span, "contracts never write", "check the value with a port query instead")
                }
                _ => {
                    return self.err(
                        span,
                        "an example's `given` and `then` never write",
                        "check the value with a port query instead",
                    )
                }
            }
            if !op.writes.iter().any(|w| w == port) {
                return self.err(
                    span,
                    format!("{} writes through port {port} without declaring it", op.name),
                    format!("add `writes {port}` to {}", op.name),
                );
            }
            if !stmt {
                return self.err(span, format!("{shown} has no value to use"), "call it on its own line in the body");
            }
        } else if matches!(self.wh, Where::Body | Where::Requires | Where::Ensures)
            && !op.reads.iter().chain(op.writes.iter()).any(|w| w == port)
        {
            return self.err(
                span,
                format!("{} reads port {port} without declaring it", op.name),
                format!("add `reads {port}` to {}", op.name),
            );
        }
        let ty = po.returns.clone().unwrap_or(Ty::Unit);
        Ok(self.mk(K::Port(id, targs), ty, span))
    }

    fn stmts(&mut self, stmts: &[Stmt], is_query: bool, want: Option<&Ty>, value: bool) -> R<Vec<TStmt>> {
        let real: Vec<&Stmt> = stmts.iter().filter(|s| !matches!(s, Stmt::Note(_))).collect();
        let mut out = Vec::new();
        let mut failed = false;
        for (i, s) in real.iter().enumerate() {
            let last = i + 1 == real.len();
            let r: R<TStmt> = match s {
                Stmt::Note(_) => continue,
                Stmt::Let(n, e) => {
                    if self.lookup(&n.text).is_some() {
                        let _ = self.err::<()>(
                            n.span,
                            format!("`{}` is already named", n.text),
                            "pick another name; values never change",
                        );
                        Err(())
                    } else if is_query && value && last {
                        let _ = self.err::<()>(
                            n.span,
                            "a query body must end in its value",
                            "add a final line with the value to return",
                        );
                        Err(())
                    } else {
                        match self.expr(e, None) {
                            Ok(x) => {
                                if x.ty == Ty::Unit {
                                    let _ = self.err::<()>(e.span, "this call has no value to name", "call it on its own line instead");
                                    Err(())
                                } else {
                                    self.scope.push((n.text.clone(), x.ty.clone()));
                                    Ok(TStmt::Let(n.text.clone(), x))
                                }
                            }
                            Err(()) => {
                                // Bind the name anyway so later lines don't cascade.
                                self.scope.push((n.text.clone(), Ty::Unit));
                                Err(())
                            }
                        }
                    }
                }
                Stmt::Expr(e) => {
                    if is_query {
                        if !(value && last) {
                            // A write here is the more useful error to show.
                            let write_err = match &e.kind {
                                ExprKind::Call(t, args) => self.call(t, args, e.span, true).is_err(),
                                _ => false,
                            };
                            if !write_err {
                                let _ = self.err::<()>(
                                    e.span,
                                    "only the last line of a query body is its value",
                                    "name this value with `let`, or remove it",
                                );
                            }
                            Err(())
                        } else {
                            match self.expr(e, want) {
                                Ok(x) => {
                                    if let Some(w) = want {
                                        if !self.compat(w, &x.ty) {
                                            let (a, b) = (self.show(w), self.show(&x.ty));
                                            let _ = self.err::<()>(
                                                e.span,
                                                format!("this query returns {a}, but its body ends in a {b}"),
                                                format!("end the body with a {a}"),
                                            );
                                            failed = true;
                                        }
                                    }
                                    Ok(TStmt::Expr(x))
                                }
                                Err(()) => Err(()),
                            }
                        }
                    } else {
                        match &e.kind {
                            ExprKind::Call(t, args) => match self.call(t, args, e.span, true) {
                                Ok(x) => {
                                    if x.ty != Ty::Unit {
                                        let _ = self.err::<()>(
                                            e.span,
                                            "the value of this line is never used",
                                            "name it with `let`, or remove the line",
                                        );
                                        Err(())
                                    } else {
                                        Ok(TStmt::Expr(x))
                                    }
                                }
                                Err(()) => Err(()),
                            },
                            _ => {
                                let _ = self.err::<()>(
                                    e.span,
                                    "a command body line must be a call, `let` or `when`",
                                    "save the value through a port, as in `Ledger.save account`",
                                );
                                Err(())
                            }
                        }
                    }
                }
                Stmt::When(arms, other, sp) => {
                    if is_query && !(value && last) {
                        let _ = self.err::<()>(
                            *sp,
                            "a `when` block in a query must be its last line",
                            "move the `when` block to the end of the body",
                        );
                        Err(())
                    } else if is_query && other.is_none() {
                        let _ = self.err::<()>(
                            *sp,
                            "a query's `when` needs an `otherwise`",
                            "add `otherwise` with the value for every other case",
                        );
                        Err(())
                    } else {
                        let mut tarms = Vec::new();
                        let mut bad = false;
                        // Names known not to be none: after an earlier `when x == none` arm, and inside `when x != none`.
                        let mut cleared: Vec<String> = Vec::new();
                        for (c, body) in arms {
                            let cond = self.bool_expr(c);
                            let n = self.scope.len();
                            let mut here = cleared.clone();
                            here.extend(none_tests(c, BinOp::Ne));
                            self.narrow(&here);
                            if let [x] = none_tests(c, BinOp::Eq).as_slice() {
                                if matches!(&c.kind, ExprKind::Bin(BinOp::Eq, ..)) {
                                    cleared.push(x.clone());
                                }
                            }
                            let b = self.stmts(body, is_query, want, true);
                            self.scope.truncate(n);
                            match (cond, b) {
                                (Ok(c), Ok(b)) => tarms.push((c, b)),
                                _ => bad = true,
                            }
                        }
                        let o = match other {
                            Some(body) => {
                                let n = self.scope.len();
                                self.narrow(&cleared);
                                let b = self.stmts(body, is_query, want, true);
                                self.scope.truncate(n);
                                match b {
                                    Ok(b) => Some(b),
                                    Err(()) => {
                                        bad = true;
                                        None
                                    }
                                }
                            }
                            None => None,
                        };
                        if bad {
                            Err(())
                        } else {
                            Ok(TStmt::When(tarms, o))
                        }
                    }
                }
            };
            match r {
                Ok(s) => out.push(s),
                Err(()) => failed = true,
            }
        }
        if is_query && value && real.is_empty() {
            return Err(());
        }
        if failed {
            Err(())
        } else {
            Ok(out)
        }
    }

    // ---- examples ----

    fn example(&mut self, ex: &ast::Example) -> R<ExampleInfo> {
        self.reset(Where::Given);
        let op = self.opi().clone();
        let (cname, args): (String, Vec<ast::Arg>) = match &ex.call.kind {
            ExprKind::Call(CallTarget::Local(n), a) => (n.clone(), a.clone()),
            ExprKind::Name(n) => (n.clone(), vec![]),
            _ => (String::new(), vec![]),
        };
        if cname != op.name {
            return self.err(
                ex.call.span,
                format!("an example under {} must call {}", op.name, op.name),
                format!("call it as `{}`", self.signature(&op.params, &op.name)),
            );
        }
        let sig = self.signature(&op.params, &op.name);
        if args.len() != op.params.len() {
            return self.err(
                ex.call.span,
                format!("{} takes {} arguments, this call passes {}", op.name, op.params.len(), args.len()),
                format!("call it as `{sig}`"),
            );
        }
        let mut vals = Vec::new();
        for (a, p) in args.iter().zip(&op.params) {
            if a.label != p.label {
                return self.err(
                    a.expr.span,
                    "this argument's label doesn't match the operation",
                    format!("call it as `{sig}`"),
                );
            }
            vals.push(self.gval(&a.expr, &p.ty)?);
        }
        let mut givens = Vec::new();
        for g in &ex.givens {
            givens.push(self.given(g)?);
        }
        self.reset(Where::Then);
        if let Some(r) = op.returns.clone() {
            self.scope.push(("result".into(), r));
        }
        let (then, rejected_because) = match &ex.then {
            Then::Rejected(None) => (None, None),
            Then::Rejected(Some(why)) => {
                let reasons: Vec<String> = self.p.mods[self.m]
                    .ast
                    .items
                    .iter()
                    .filter_map(|i| match i {
                        Item::Op(o) if o.name.text == op.name => Some(o),
                        _ => None,
                    })
                    .flat_map(|o| o.lines.iter())
                    .filter_map(|l| match l {
                        OpLine::Requires(_, Some(r), _) => Some(r.clone()),
                        _ => None,
                    })
                    .collect();
                if !reasons.contains(why) {
                    let fix = match closest(why, reasons.iter().map(|r| r.as_str())) {
                        Some(r) => format!("change the reason to \"{r}\""),
                        None if reasons.is_empty() => {
                            format!("add `because \"{why}\"` to the `requires` line this example breaks")
                        }
                        None => format!("use one of the reasons {} gives: \"{}\"", op.name, reasons.join("\", \"")),
                    };
                    return self.err(
                        ex.then_span,
                        format!("no `requires` of {} gives the reason \"{why}\"", op.name),
                        fix,
                    );
                }
                (None, Some(why.clone()))
            }
            Then::Holds(e) => (Some(self.bool_expr(e)?), None),
        };
        Ok(ExampleInfo {
            name: ex.name.clone(),
            span: ex.span,
            givens,
            args: vals,
            then,
            rejected_because,
            then_span: ex.then_span,
        })
    }

    fn path(&mut self, e: &Expr) -> Option<(Path, Ty)> {
        match &e.kind {
            ExprKind::Name(n) => {
                let i = self.opi().params.iter().position(|p| p.name == *n)?;
                Some((Path { root: i, fields: vec![] }, self.opi().params[i].ty.clone()))
            }
            ExprKind::Field(b, f) => {
                let (mut p, t) = self.path(b)?;
                let Ty::Record(id) = t else { return None };
                let i = self.p.fields(id).iter().position(|(n, _)| *n == f.text)?;
                p.fields.push(i);
                Some((p, self.p.fields(id)[i].1.clone()))
            }
            _ => None,
        }
    }

    fn gval(&mut self, e: &Expr, want: &Ty) -> R<GVal> {
        let (v, got) = match &e.kind {
            ExprKind::Int(n) => (GVal::Int(*n), Ty::Int),
            ExprKind::Text(s) => (GVal::Text(s.clone()), Ty::Text),
            ExprKind::Bool(b) => (GVal::Bool(*b), Ty::Bool),
            ExprKind::None => (GVal::None, Ty::NoneLit),
            ExprKind::Name(n) if self.opi().params.iter().all(|p| p.name != *n) => {
                let Ty::Choice(c) = want else {
                    let names: Vec<String> = self.opi().params.iter().map(|p| p.name.clone()).collect();
                    let fix = if names.is_empty() {
                        format!("{} takes no parameters, so use a literal", self.opi().name)
                    } else {
                        format!(
                            "an example can't make up a value: use a literal or a parameter ({})",
                            names.join(", ")
                        )
                    };
                    return self.err(e.span, format!("`{n}` is not a parameter of {}", self.opi().name), fix);
                };
                let Some(i) = self.p.choices[*c].cases.iter().position(|x| x == n) else {
                    let cases = self.p.choices[*c].cases.join(", ");
                    return self.err(e.span, format!("`{n}` is not one of the cases: {cases}"), "use one of those cases");
                };
                (GVal::Case(i as u32), want.clone())
            }
            _ => match self.path(e) {
                Some((p, t)) => (GVal::Path(p), t),
                None => {
                    return self.err(
                        e.span,
                        "an example value is a literal, a case or a parameter path",
                        "write it as `100`, `\"abc\"`, `open` or `account.balance`",
                    );
                }
            },
        };
        if !self.compat(want, &got) {
            let (a, b) = (self.show(want), self.show(&got));
            return self.err(e.span, format!("this should be a {a}, not a {b}"), format!("give a {a}"));
        }
        Ok(v)
    }

    /// A `given` written for this operation's own first parameter.
    fn given_fix(&self) -> String {
        let params = &self.opi().params;
        let record = params.iter().find(|p| matches!(p.ty, Ty::Record(_)));
        let Some(p) = record.or(params.first()) else {
            return "fix a port query, as in `given Ledger.find id == none`".into();
        };
        let path = match &p.ty {
            Ty::Record(id) => match self.p.fields(*id).first() {
                Some((f, _)) => format!("{}.{f}", p.name),
                None => p.name.clone(),
            },
            _ => p.name.clone(),
        };
        format!("write it as `given {path} == ...` with a literal")
    }

    fn given(&mut self, g: &Expr) -> R<Given> {
        let fix = self.given_fix();
        let fix = fix.as_str();
        let ExprKind::Bin(BinOp::Eq, l, r) = &g.kind else {
            return self.err(g.span, "a `given` fixes one value with `==`", fix);
        };
        match &l.kind {
            ExprKind::Call(CallTarget::Local(name), _) => self.err(
                l.span,
                format!("a `given` can't fix what query {name} returns"),
                format!("fix the values {name} reads instead: its parameters, or a port query it calls"),
            ),
            ExprKind::Count(x) => {
                let Some((p, t)) = self.path(x) else {
                    return self.err(
                        x.span,
                        "`count of` in a `given` needs a parameter's list",
                        "write it as `given count of invoice.lines == 0`",
                    );
                };
                if !matches!(t, Ty::List(..)) {
                    return self.err(x.span, "`count of` needs a list", "count a list field");
                }
                let ExprKind::Int(n) = r.kind else {
                    return self.err(
                        r.span,
                        "a count is a whole number",
                        "write it as `given count of invoice.lines == 0`",
                    );
                };
                if let Ty::List(_, max) = t {
                    if n < 0 || n > max as i64 {
                        return self.err(
                            r.span,
                            format!("this list holds 0 to {max} items"),
                            format!("pick a count from 0 to {max}"),
                        );
                    }
                }
                Ok(Given::Count(p, n))
            }
            ExprKind::Call(CallTarget::Qualified(port, name), args) => {
                let me = self.m;
                let Some(info) = self.p.mods[me].ports.iter().find(|p| p.name == *port).cloned() else {
                    return self.err(
                        l.span,
                        format!("{port} is not a port of this module"),
                        "a `given` can fix what one of this module's port queries returns",
                    );
                };
                let Some(id) = info
                    .ops
                    .iter()
                    .copied()
                    .find(|&i| self.p.port_ops[i].name == *name && self.p.port_ops[i].kind == OpKind::Query)
                else {
                    return self.err(
                        l.span,
                        format!("port {port} has no query `{name}`"),
                        format!("list `query {name}` under port {port}"),
                    );
                };
                // Type the arguments, so mistakes there are caught; the fixed return applies to any arguments.
                self.port_call(port, name, args, l.span, false)?;
                let want = self.p.port_ops[id].returns.clone().unwrap_or(Ty::Unit);
                let v = self.gval(r, &want)?;
                Ok(Given::PortReturns(id, v))
            }
            _ => {
                let Some((p, t)) = self.path(l) else {
                    return self.err(l.span, "a `given` fixes a parameter, a field, a list's count or a port query", fix);
                };
                let v = self.gval(r, &t)?;
                Ok(Given::Set(p, v))
            }
        }
    }
}

/// The names a condition compares with `none` using `op`, as `x != none` or `a != none and b != none`.
/// Only `and` joins count, since `or` doesn't make either side true.
fn none_tests(c: &Expr, op: BinOp) -> Vec<String> {
    match &c.kind {
        ExprKind::Bin(BinOp::And, l, r) if op == BinOp::Ne => {
            let mut v = none_tests(l, op);
            v.extend(none_tests(r, op));
            v
        }
        ExprKind::Bin(o, l, r) if *o == op => match (&l.kind, &r.kind) {
            (ExprKind::Name(x), ExprKind::None) | (ExprKind::None, ExprKind::Name(x)) => vec![x.clone()],
            _ => vec![],
        },
        _ => vec![],
    }
}

/// The header lines that declare a built-in port, for the fix when one is used undeclared.
fn builtin_port_fix(name: &str) -> Option<String> {
    match name {
        "Session" => Some("declare it in the module header: `port Session`, then `query email` and `returns Text` beneath".into()),
        "Clock" => Some("declare it in the module header: `port Clock`, then `query now` and `returns Time` beneath".into()),
        _ => None,
    }
}

/// `Lines.save line with state: got, shopper: me` reads as one argument: the labelled
/// arguments after a `with` belong to it when the callee has no parameter of that label.
fn fold_with(params: &[Param], args: &[ast::Arg]) -> Vec<ast::Arg> {
    let mut out: Vec<ast::Arg> = Vec::new();
    for a in args {
        let joins = match (&a.label, out.last()) {
            (Some(l), Some(prev)) => {
                matches!(prev.expr.kind, ExprKind::With(..)) && !params.iter().any(|p| p.label.as_deref() == Some(l.as_str()))
            }
            _ => false,
        };
        if joins {
            let prev = out.last_mut().unwrap();
            if let ExprKind::With(_, fields) = &mut prev.expr.kind {
                let label = a.label.clone().unwrap_or_default();
                fields.push((
                    ast::Name {
                        text: label,
                        span: a.expr.span,
                    },
                    a.expr.clone(),
                ));
            }
        } else {
            out.push(a.clone());
        }
    }
    out
}
