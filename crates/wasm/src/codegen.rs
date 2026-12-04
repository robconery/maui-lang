//! Compile a checked program straight to WebAssembly.
//!
//! Memory layout. Every value is an i64. Int, Bool, Time and cases are held directly.
//! Text, Id, records and lists are pointers into linear memory; 0 means none.
//!
//! - Text and Id: `[length: i64][UTF-8 bytes, padded to 8]`
//! - Record: one i64 per field, in declared order
//! - List: `[count: i64][item: i64 ...]`
//!
//! Addresses 0 to 15 are never used, so 0 is free to mean none. Addresses 16 to 271 hold
//! the after-values of the last operation called, read by the test runner. Text literals
//! follow, then the arena: a bump allocator reset at the start of every request.
//!
//! Ports are imports from the module "ports", named `Module.Port.operation`.

use std::collections::HashMap;

use check::ir::*;
use syntax::ast::{BinOp, OpKind};

use crate::encode::{opc::*, Func, Import, ModuleBuilder};

pub const AFTER: u32 = 16;
pub const AFTER_SLOTS: u32 = 32;
pub const DATA: u32 = AFTER + AFTER_SLOTS * 8;

/// Values of the `rejected` flag: a division by zero, or `plus` on a full list.
/// A failed `requires` sets `req_code` instead, so the reason can name the line.
pub const REJ_DIV_ZERO: i64 = 2;
pub const REJ_LIST_FULL: i64 = 3;

const G_HEAP: u32 = 0;
const G_REJ: u32 = 1;
const G_ENS: u32 = 2;
const G_BASE: u32 = 3;

// Runtime functions, offsets from the first one.
const R_ALLOC: u32 = 0;
const R_RESET: u32 = 1;
const R_CLEAR: u32 = 2;
const R_GETREJ: u32 = 3;
const R_GETENS: u32 = 4;
const R_EQTEXT: u32 = 5;
const R_FDIV: u32 = 6;
const R_PLUS: u32 = 7;
const R_COUNT: u32 = 8;

/// Code for an `ensures` failure: which operation and which line.
pub fn ens_code(op: OpId, idx: usize) -> i64 {
    ((op as i64) << 16) | (idx as i64 + 1)
}

/// The `rejected` flag for `requires` line `idx` of an operation.
pub fn req_code(op: OpId, idx: usize) -> i64 {
    (1 << 32) | ((op as i64) << 16) | idx as i64
}

/// The operation and `requires` line a `rejected` flag names, if it names one.
pub fn decode_req(code: i64) -> Option<(OpId, usize)> {
    (code >> 32 == 1).then_some((((code >> 16) & 0xffff) as usize, (code & 0xffff) as usize))
}

/// What a caller is told when `requires` line `idx` rejects a call: its `because`
/// reason, or the line itself.
pub fn req_reason(p: &Program, op: OpId, idx: usize) -> String {
    let info = &p.ops[op];
    if let Some(Some(why)) = info.because.get(idx) {
        return why.clone();
    }
    let line = info.requires.get(idx).map(|(_, sp)| sp.line).unwrap_or(0);
    let text = p.mods[info.module]
        .src
        .lines
        .get(line.wrapping_sub(1))
        .map(|l| l.trim())
        .unwrap_or("requires");
    format!("`{text}` did not hold")
}

pub fn decode_ens(code: i64) -> (OpId, usize) {
    ((code >> 16) as usize, ((code & 0xffff) - 1) as usize)
}

pub fn then_export(p: &Program, op: OpId, ex: usize) -> String {
    format!("__then:{}:{ex}", p.ops[op].export_name(&p.mods))
}

pub fn req_export(p: &Program, op: OpId) -> String {
    format!("__req:{}", p.ops[op].export_name(&p.mods))
}

/// Compile the program. A test build also checks `ensures`, records after-values,
/// and exports the requires counters and the `then` checks for the runner.
pub fn compile(p: &Program, test: bool) -> Vec<u8> {
    let mut g = Gen::new(p, test);
    g.run()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Req,
    Then,
}

struct Fx {
    f: Func,
    scope: Vec<(String, u32)>,
    mode: Mode,
    /// In a command: the local holding the latest saved owned value.
    saved: Option<u32>,
    owned_ty: Option<Ty>,
    /// The name of the parameter holding the owned value.
    owned_name: Option<String>,
}

impl Fx {
    fn lookup(&self, n: &str) -> u32 {
        self.scope
            .iter()
            .rev()
            .find(|(x, _)| x == n)
            .map(|(_, l)| *l)
            .unwrap_or_else(|| panic!("unbound {n}"))
    }
    fn bind(&mut self, n: &str) -> u32 {
        let l = self.f.local();
        self.scope.push((n.to_string(), l));
        l
    }
}

struct Gen<'a> {
    p: &'a Program,
    test: bool,
    rt: u32,
    op_base: u32,
    eq_base: u32,
    eqs: Vec<Ty>,
    strings: HashMap<String, u32>,
    data: Vec<u8>,
}

impl<'a> Gen<'a> {
    fn new(p: &'a Program, test: bool) -> Self {
        let nimports = p.port_ops.len() as u32;
        let rt = nimports;
        let op_base = rt + 9;
        let mut n = op_base + p.ops.len() as u32;
        if test {
            n += p.ops.len() as u32;
            for op in &p.ops {
                n += op.examples.iter().filter(|e| e.then.is_some()).count() as u32;
            }
        }
        Gen {
            p,
            test,
            rt,
            op_base,
            eq_base: n,
            eqs: Vec::new(),
            strings: HashMap::new(),
            data: Vec::new(),
        }
    }

    fn run(&mut self) -> Vec<u8> {
        let p = self.p;
        let mut mb = ModuleBuilder::default();
        for po in &p.port_ops {
            mb.imports.push(Import {
                module: "ports".into(),
                name: po.import_name(&p.mods),
                params: po.params.len() as u32,
                returns: po.kind == OpKind::Query,
            });
        }
        let mut funcs = self.runtime();
        for (i, _) in p.ops.iter().enumerate() {
            funcs.push(self.op_func(i));
            mb.exports.push((p.ops[i].export_name(&p.mods), self.op_base + i as u32));
        }
        if self.test {
            for (i, _) in p.ops.iter().enumerate() {
                let idx = self.rt + funcs.len() as u32;
                funcs.push(self.req_func(i));
                mb.exports.push((req_export(p, i), idx));
            }
            for (i, op) in p.ops.iter().enumerate() {
                for (k, ex) in op.examples.iter().enumerate() {
                    if let Some(t) = &ex.then {
                        let idx = self.rt + funcs.len() as u32;
                        funcs.push(self.then_func(i, t));
                        mb.exports.push((then_export(p, i, k), idx));
                    }
                }
            }
        }
        assert_eq!(self.rt + funcs.len() as u32, self.eq_base);
        // Equality functions, generated on demand; generating one can ask for more.
        let mut k = 0;
        while k < self.eqs.len() {
            let t = self.eqs[k].clone();
            funcs.push(self.eq_func(&t));
            k += 1;
        }
        let rt = self.rt;
        for (n, off) in [
            ("alloc", R_ALLOC),
            ("reset", R_RESET),
            ("clear", R_CLEAR),
            ("rejected", R_GETREJ),
            ("ens_fail", R_GETENS),
        ] {
            mb.exports.push((n.into(), rt + off));
        }
        let heap_base = (DATA as usize + self.data.len()).div_ceil(8) * 8;
        mb.globals = vec![heap_base as i64, 0, 0, heap_base as i64];
        if !self.data.is_empty() {
            mb.data.push((DATA, self.data.clone()));
        }
        mb.min_pages = (heap_base as u32 / 65536) + 1;
        mb.funcs = funcs;
        mb.finish()
    }

    fn string(&mut self, s: &str) -> u32 {
        if let Some(a) = self.strings.get(s) {
            return *a;
        }
        let addr = DATA + self.data.len() as u32;
        self.data.extend_from_slice(&(s.len() as i64).to_le_bytes());
        self.data.extend_from_slice(s.as_bytes());
        while !self.data.len().is_multiple_of(8) {
            self.data.push(0);
        }
        self.strings.insert(s.to_string(), addr);
        addr
    }

    // ---- runtime ----

    fn runtime(&self) -> Vec<Func> {
        let mut out = Vec::new();
        // alloc(size) -> ptr
        let mut f = Func::new(1, true);
        let p = f.local();
        let need = f.local();
        f.gget(G_HEAP).set(p);
        f.gget(G_HEAP)
            .get(0)
            .i64c(7)
            .op(I64_ADD)
            .i64c(-8)
            .op(0x83)
            .op(I64_ADD)
            .tee(need)
            .gset(G_HEAP);
        // if need > memory.size * 65536: grow
        f.get(need)
            .op(MEMORY_SIZE)
            .op(0x00)
            .op(I64_EXTEND_I32_U)
            .i64c(65536)
            .op(I64_MUL)
            .op(I64_GT_S)
            .if_();
        f.get(need)
            .op(MEMORY_SIZE)
            .op(0x00)
            .op(I64_EXTEND_I32_U)
            .i64c(65536)
            .op(I64_MUL)
            .op(I64_SUB)
            .i64c(65535)
            .op(I64_ADD)
            .i64c(16)
            .op(I64_SHR_U);
        f.op(I32_WRAP_I64)
            .op(MEMORY_GROW)
            .op(0x00)
            .i32c(-1)
            .op(0x46)
            .if_()
            .op(UNREACHABLE)
            .end();
        f.end();
        f.get(p);
        out.push(f);
        // reset()
        let mut f = Func::new(0, false);
        f.gget(G_BASE).gset(G_HEAP).i64c(0).gset(G_REJ).i64c(0).gset(G_ENS);
        out.push(f);
        // clear()
        let mut f = Func::new(0, false);
        f.i64c(0).gset(G_REJ).i64c(0).gset(G_ENS);
        out.push(f);
        // rejected() -> i64
        let mut f = Func::new(0, true);
        f.gget(G_REJ);
        out.push(f);
        // ens_fail() -> i64
        let mut f = Func::new(0, true);
        f.gget(G_ENS);
        out.push(f);
        // eq_text(a, b) -> i64
        let mut f = Func::new(2, true);
        let n = f.local();
        let i = f.local();
        f.get(0).get(1).op(I64_EQ).if_().i64c(1).ret().end();
        f.get(0).op(I64_EQZ).get(1).op(I64_EQZ).op(0x72).if_().i64c(0).ret().end(); // i32.or
        f.get(0).load(0).tee(n).get(1).load(0).op(I64_NE).if_().i64c(0).ret().end();
        f.i64c(0).set(i);
        f.block().loop_();
        f.get(i).get(n).op(I64_GE_S).br_if(1);
        f.get(0)
            .get(i)
            .op(I64_ADD)
            .load8(8)
            .get(1)
            .get(i)
            .op(I64_ADD)
            .load8(8)
            .op(I64_NE)
            .if_()
            .i64c(0)
            .ret()
            .end();
        f.get(i).i64c(1).op(I64_ADD).set(i).br(0);
        f.end().end();
        f.i64c(1);
        out.push(f);
        // fdiv(a, b) -> i64: division rounding down; dividing by zero rejects.
        let mut f = Func::new(2, true);
        let q = f.local();
        f.get(1).op(I64_EQZ).if_().i64c(REJ_DIV_ZERO).gset(G_REJ).i64c(0).ret().end();
        f.get(0).get(1).op(I64_DIV_S).set(q);
        f.get(0).get(1).op(I64_REM_S).i64c(0).op(I64_NE);
        f.get(0).get(1).op(I64_XOR).i64c(0).op(I64_LT_S);
        f.op(0x71); // i32.and
        f.if_i64().get(q).i64c(1).op(I64_SUB).else_().get(q).end();
        out.push(f);
        // plus(list, item, max) -> list
        let mut f = Func::new(3, true);
        let n = f.local();
        let new = f.local();
        let i = f.local();
        f.get(0)
            .load(0)
            .tee(n)
            .get(2)
            .op(I64_GE_S)
            .if_()
            .i64c(REJ_LIST_FULL)
            .gset(G_REJ)
            .get(0)
            .ret()
            .end();
        f.get(n).i64c(2).op(I64_ADD).i64c(8).op(I64_MUL).call(self.rt + R_ALLOC).set(new);
        f.get(new).addr().get(n).i64c(1).op(I64_ADD).store(0);
        f.i64c(0).set(i);
        f.block().loop_();
        f.get(i).get(n).op(I64_GE_S).br_if(1);
        f.get(new).get(i).i64c(8).op(I64_MUL).op(I64_ADD).addr();
        f.get(0).get(i).i64c(8).op(I64_MUL).op(I64_ADD).load(8);
        f.store(8);
        f.get(i).i64c(1).op(I64_ADD).set(i).br(0);
        f.end().end();
        f.get(new).get(n).i64c(8).op(I64_MUL).op(I64_ADD).addr().get(1).store(8);
        f.get(new);
        out.push(f);
        // count(list) -> i64; none counts as empty.
        let mut f = Func::new(1, true);
        f.get(0).op(I64_EQZ).if_i64().i64c(0).else_().get(0).load(0).end();
        out.push(f);
        out
    }

    fn eq_index(&mut self, t: &Ty) -> Option<u32> {
        match t {
            Ty::Text | Ty::Id => Some(self.rt + R_EQTEXT),
            Ty::Opt(inner) => self.eq_index(inner),
            Ty::Wrap(id) => match &self.p.types[*id].kind {
                TypeKind::Wrap(b) => {
                    let b = b.clone();
                    self.eq_index(&b)
                }
                _ => None,
            },
            Ty::Record(_) | Ty::List(..) => {
                let key = match t {
                    Ty::List(i, _) => Ty::List(i.clone(), 0),
                    _ => t.clone(),
                };
                let pos = match self.eqs.iter().position(|x| *x == key) {
                    Some(p) => p,
                    None => {
                        self.eqs.push(key);
                        self.eqs.len() - 1
                    }
                };
                Some(self.eq_base + pos as u32)
            }
            _ => None,
        }
    }

    /// Push `a != b` as an i32 for two values of type t on locals.
    fn neq(&mut self, f: &mut Func, t: &Ty, a: impl Fn(&mut Func), b: impl Fn(&mut Func)) {
        match self.eq_index(t) {
            Some(eq) => {
                a(f);
                b(f);
                f.call(eq).op(I64_EQZ);
            }
            None => {
                a(f);
                b(f);
                f.op(I64_NE);
            }
        }
    }

    fn eq_func(&mut self, t: &Ty) -> Func {
        let mut f = Func::new(2, true);
        f.get(0).get(1).op(I64_EQ).if_().i64c(1).ret().end();
        f.get(0).op(I64_EQZ).get(1).op(I64_EQZ).op(0x72).if_().i64c(0).ret().end();
        match t {
            Ty::Record(id) => {
                let fields = self.p.fields(*id).to_vec();
                for (i, (_, ft)) in fields.iter().enumerate() {
                    let off = 8 * i as u32;
                    self.neq(
                        &mut f,
                        ft,
                        |f| {
                            f.get(0).load(off);
                        },
                        |f| {
                            f.get(1).load(off);
                        },
                    );
                    f.if_().i64c(0).ret().end();
                }
            }
            Ty::List(item, _) => {
                let n = f.local();
                let i = f.local();
                f.get(0).load(0).tee(n).get(1).load(0).op(I64_NE).if_().i64c(0).ret().end();
                f.i64c(0).set(i);
                f.block().loop_();
                f.get(i).get(n).op(I64_GE_S).br_if(1);
                let item = (**item).clone();
                self.neq(
                    &mut f,
                    &item,
                    |f| {
                        f.get(0).get(i).i64c(8).op(I64_MUL).op(I64_ADD).load(8);
                    },
                    |f| {
                        f.get(1).get(i).i64c(8).op(I64_MUL).op(I64_ADD).load(8);
                    },
                );
                f.if_().i64c(0).ret().end();
                f.get(i).i64c(1).op(I64_ADD).set(i).br(0);
                f.end().end();
            }
            _ => unreachable!(),
        }
        f.i64c(1);
        f
    }

    // ---- operations ----

    fn op_func(&mut self, id: OpId) -> Func {
        let p = self.p;
        let op = &p.ops[id];
        let mut fx = Fx {
            f: Func::new(op.params.len() as u32, true),
            scope: op.params.iter().enumerate().map(|(i, prm)| (prm.name.clone(), i as u32)).collect(),
            mode: Mode::Normal,
            saved: None,
            owned_ty: op.owned_param.map(|i| op.params[i].ty.clone()),
            owned_name: op.owned_param.map(|i| op.params[i].name.clone()),
        };
        let before = fx.f.local();
        if let Some(i) = op.owned_param {
            fx.f.get(i as u32).set(before);
            if op.kind == OpKind::Command {
                let s = fx.f.local();
                fx.f.get(i as u32).set(s);
                fx.saved = Some(s);
            }
        }
        for (k, (r, _)) in op.requires.iter().enumerate() {
            self.ex(&mut fx, r);
            fx.f.op(I64_EQZ).if_().i64c(req_code(id, k)).gset(G_REJ).i64c(0).ret().end();
        }
        let result = fx.f.local();
        match op.kind {
            OpKind::Query => {
                self.value(&mut fx, &op.body);
                fx.f.set(result);
            }
            OpKind::Command => {
                self.stmts(&mut fx, &op.body);
                if let (Some(i), Some(s)) = (op.owned_param, fx.saved) {
                    fx.f.get(s).set(i as u32);
                }
            }
        }
        if self.test {
            fx.scope.push(("before".into(), before));
            fx.scope.push(("result".into(), result));
            for (k, (e, _)) in op.ensures.iter().enumerate() {
                self.ex(&mut fx, e);
                fx.f.op(I64_EQZ).if_().i64c(ens_code(id, k)).gset(G_ENS).i64c(0).ret().end();
            }
            for i in 0..op.params.len().min(AFTER_SLOTS as usize) {
                fx.f.i32c((AFTER + 8 * i as u32) as i32).get(i as u32).store(0);
            }
        }
        match op.kind {
            OpKind::Query => fx.f.get(result),
            OpKind::Command => fx.f.get(op.owned_param.unwrap_or(0) as u32),
        };
        fx.f
    }

    fn req_func(&mut self, id: OpId) -> Func {
        let op = &self.p.ops[id];
        let mut fx = Fx {
            f: Func::new(op.params.len() as u32, true),
            scope: op.params.iter().enumerate().map(|(i, prm)| (prm.name.clone(), i as u32)).collect(),
            mode: Mode::Req,
            saved: None,
            owned_ty: None,
            owned_name: None,
        };
        let n = fx.f.local();
        for (r, _) in &op.requires {
            self.ex(&mut fx, r);
            fx.f.op(I64_EQZ).op(I64_EXTEND_I32_U).get(n).op(I64_ADD).set(n);
        }
        fx.f.get(n);
        fx.f
    }

    fn then_func(&mut self, id: OpId, t: &TExpr) -> Func {
        let op = &self.p.ops[id];
        let np = op.params.len() as u32;
        let mut fx = Fx {
            f: Func::new(np + 1, true),
            scope: op.params.iter().enumerate().map(|(i, prm)| (prm.name.clone(), i as u32)).collect(),
            mode: Mode::Then,
            saved: None,
            owned_ty: None,
            owned_name: None,
        };
        fx.scope.push(("result".into(), np));
        self.ex(&mut fx, t);
        fx.f
    }

    fn rej_check(&self, fx: &mut Fx) {
        let v = match fx.mode {
            Mode::Req => 999,
            _ => 0,
        };
        fx.f.gget(G_REJ).cond().if_().i64c(v).ret().end();
    }

    /// Statements of a command body.
    fn stmts(&mut self, fx: &mut Fx, stmts: &[TStmt]) {
        let mark = fx.scope.len();
        for s in stmts {
            match s {
                TStmt::Let(n, e) => {
                    self.ex(fx, e);
                    let l = fx.bind(n);
                    fx.f.set(l);
                }
                TStmt::Expr(e) => match &e.k {
                    K::Call(callee, args) => {
                        for a in args {
                            self.ex(fx, a);
                        }
                        fx.f.call(self.op_base + *callee as u32);
                        self.rej_check(fx);
                        let cop = &self.p.ops[*callee];
                        let rebind = match cop.owned_param {
                            Some(k) if cop.kind == OpKind::Command => match &args[k].k {
                                K::Var(v) => Some((fx.lookup(v), v.clone())),
                                _ => None,
                            },
                            _ => None,
                        };
                        match rebind {
                            Some((l, v)) => {
                                fx.f.set(l);
                                // The callee saved this command's own value: that is now its after-value.
                                if let (Some(s), Some(own)) = (fx.saved, fx.owned_name.as_ref()) {
                                    if *own == v {
                                        fx.f.get(l).set(s);
                                    }
                                }
                            }
                            None => {
                                fx.f.drop_();
                            }
                        }
                    }
                    K::Port(pid, args) => {
                        let mut temps = Vec::new();
                        for a in args {
                            self.ex(fx, a);
                            let t = fx.f.local();
                            fx.f.set(t);
                            temps.push((t, a.ty.clone()));
                        }
                        for (t, _) in &temps {
                            fx.f.get(*t);
                        }
                        fx.f.call(*pid as u32);
                        if self.p.port_ops[*pid].kind == OpKind::Query {
                            fx.f.drop_();
                        }
                        if let (Some(s), Some(ot)) = (fx.saved, fx.owned_ty.clone()) {
                            if let Some((t, _)) = temps.iter().find(|(_, ty)| *ty == ot) {
                                fx.f.get(*t).set(s);
                            }
                        }
                    }
                    _ => {
                        self.ex(fx, e);
                        fx.f.drop_();
                    }
                },
                TStmt::When(arms, other) => self.when_stmt(fx, arms, other.as_deref()),
            }
        }
        fx.scope.truncate(mark);
    }

    fn when_stmt(&mut self, fx: &mut Fx, arms: &[(TExpr, Vec<TStmt>)], other: Option<&[TStmt]>) {
        let Some(((c, body), rest)) = arms.split_first() else {
            if let Some(o) = other {
                self.stmts(fx, o);
            }
            return;
        };
        self.ex(fx, c);
        fx.f.cond().if_();
        self.stmts(fx, body);
        if !rest.is_empty() || other.is_some() {
            fx.f.else_();
            self.when_stmt(fx, rest, other);
        }
        fx.f.end();
    }

    /// Statements of a query body: push the value of the last line.
    fn value(&mut self, fx: &mut Fx, stmts: &[TStmt]) {
        let mark = fx.scope.len();
        for (i, s) in stmts.iter().enumerate() {
            let last = i + 1 == stmts.len();
            match s {
                TStmt::Let(n, e) => {
                    self.ex(fx, e);
                    let l = fx.bind(n);
                    fx.f.set(l);
                }
                TStmt::Expr(e) => {
                    self.ex(fx, e);
                    if !last {
                        fx.f.drop_();
                    }
                }
                TStmt::When(arms, other) => self.when_value(fx, arms, other.as_deref().unwrap_or(&[])),
            }
        }
        fx.scope.truncate(mark);
    }

    fn when_value(&mut self, fx: &mut Fx, arms: &[(TExpr, Vec<TStmt>)], other: &[TStmt]) {
        let Some(((c, body), rest)) = arms.split_first() else {
            self.value(fx, other);
            return;
        };
        self.ex(fx, c);
        fx.f.cond().if_i64();
        self.value(fx, body);
        fx.f.else_();
        self.when_value(fx, rest, other);
        fx.f.end();
    }

    // ---- expressions ----

    fn ex(&mut self, fx: &mut Fx, e: &TExpr) {
        match &e.k {
            K::Int(n) => {
                fx.f.i64c(*n);
            }
            K::Bool(b) => {
                fx.f.i64c(*b as i64);
            }
            K::None => {
                fx.f.i64c(0);
            }
            K::Case(c) => {
                fx.f.i64c(*c as i64);
            }
            K::Text(s) => {
                let a = self.string(s);
                fx.f.i64c(a as i64);
            }
            K::Var(n) => {
                let l = fx.lookup(n);
                fx.f.get(l);
            }
            K::Field(b, i) => {
                self.ex(fx, b);
                fx.f.load(8 * *i as u32);
            }
            K::Arith(op, a, b) => {
                self.ex(fx, a);
                self.ex(fx, b);
                match op {
                    BinOp::Add => fx.f.op(I64_ADD),
                    BinOp::Sub => fx.f.op(I64_SUB),
                    BinOp::Mul => fx.f.op(I64_MUL),
                    BinOp::Div => {
                        fx.f.call(self.rt + R_FDIV);
                        self.rej_check(fx);
                        &mut fx.f
                    }
                    _ => unreachable!(),
                };
            }
            K::Cmp(op, a, b) => self.cmp(fx, *op, a, b),
            K::And(a, b) => {
                self.ex(fx, a);
                fx.f.cond().if_i64();
                self.ex(fx, b);
                fx.f.else_().i64c(0).end();
            }
            K::Or(a, b) => {
                self.ex(fx, a);
                fx.f.cond().if_i64().i64c(1).else_();
                self.ex(fx, b);
                fx.f.end();
            }
            K::Not(a) => {
                self.ex(fx, a);
                fx.f.op(I64_EQZ).widen();
            }
            K::With(b, fields) => {
                let Ty::Record(id) = b.ty else { unreachable!() };
                let n = self.p.fields(id).len();
                self.ex(fx, b);
                let old = fx.f.local();
                fx.f.set(old);
                let mut vals = HashMap::new();
                for (i, v) in fields {
                    self.ex(fx, v);
                    let t = fx.f.local();
                    fx.f.set(t);
                    vals.insert(*i, t);
                }
                let new = fx.f.local();
                fx.f.i64c(8 * n as i64).call(self.rt + R_ALLOC).set(new);
                for i in 0..n {
                    fx.f.get(new).addr();
                    match vals.get(&i) {
                        Some(t) => fx.f.get(*t),
                        None => fx.f.get(old).load(8 * i as u32),
                    };
                    fx.f.store(8 * i as u32);
                }
                fx.f.get(new);
            }
            K::New(_, vals) => {
                let mut temps = Vec::new();
                for v in vals {
                    self.ex(fx, v);
                    let t = fx.f.local();
                    fx.f.set(t);
                    temps.push(t);
                }
                let new = fx.f.local();
                fx.f.i64c(8 * vals.len() as i64).call(self.rt + R_ALLOC).set(new);
                for (i, t) in temps.iter().enumerate() {
                    fx.f.get(new).addr().get(*t).store(8 * i as u32);
                }
                fx.f.get(new);
            }
            K::Count(l) => {
                self.ex(fx, l);
                fx.f.call(self.rt + R_COUNT);
            }
            K::Plus(l, item) => {
                let Ty::List(_, max) = &l.ty else { unreachable!() };
                let max = *max;
                self.ex(fx, l);
                self.ex(fx, item);
                fx.f.i64c(max as i64).call(self.rt + R_PLUS);
                self.rej_check(fx);
            }
            K::Sum { var, list, body } => {
                let (lst, n, i, acc) = (fx.f.local(), fx.f.local(), fx.f.local(), fx.f.local());
                self.ex(fx, list);
                fx.f.tee(lst).call(self.rt + R_COUNT).set(n);
                fx.f.i64c(0).set(i).i64c(0).set(acc);
                fx.f.block().loop_();
                fx.f.get(i).get(n).op(I64_GE_S).br_if(1);
                let v = fx.bind(var);
                fx.f.get(lst).get(i).i64c(8).op(I64_MUL).op(I64_ADD).load(8).set(v);
                self.ex(fx, body);
                fx.scope.pop();
                fx.f.get(acc).op(I64_ADD).set(acc);
                fx.f.get(i).i64c(1).op(I64_ADD).set(i).br(0);
                fx.f.end().end();
                fx.f.get(acc);
            }
            K::Every { var, list, cond } => {
                let (lst, n, i, ok) = (fx.f.local(), fx.f.local(), fx.f.local(), fx.f.local());
                self.ex(fx, list);
                fx.f.tee(lst).call(self.rt + R_COUNT).set(n);
                fx.f.i64c(0).set(i).i64c(1).set(ok);
                fx.f.block().loop_();
                fx.f.get(i).get(n).op(I64_GE_S).br_if(1);
                let v = fx.bind(var);
                fx.f.get(lst).get(i).i64c(8).op(I64_MUL).op(I64_ADD).load(8).set(v);
                self.ex(fx, cond);
                fx.scope.pop();
                fx.f.op(I64_EQZ).if_().i64c(0).set(ok).br(2).end();
                fx.f.get(i).i64c(1).op(I64_ADD).set(i).br(0);
                fx.f.end().end();
                fx.f.get(ok);
            }
            K::Call(callee, args) => {
                for a in args {
                    self.ex(fx, a);
                }
                fx.f.call(self.op_base + *callee as u32);
                self.rej_check(fx);
            }
            K::Port(pid, args) => {
                for a in args {
                    self.ex(fx, a);
                }
                fx.f.call(*pid as u32);
                if self.p.port_ops[*pid].kind == OpKind::Command {
                    fx.f.i64c(0);
                }
            }
        }
    }

    fn cmp(&mut self, fx: &mut Fx, op: BinOp, a: &TExpr, b: &TExpr) {
        let ordered = |op: BinOp| match op {
            BinOp::Lt => I64_LT_S,
            BinOp::Le => I64_LE_S,
            BinOp::Gt => I64_GT_S,
            BinOp::Ge => I64_GE_S,
            _ => unreachable!(),
        };
        match op {
            BinOp::Eq | BinOp::Ne => {
                let none_side = a.ty == Ty::NoneLit || b.ty == Ty::NoneLit;
                let t = if a.ty == Ty::NoneLit { b.ty.clone() } else { a.ty.clone() };
                self.ex(fx, a);
                self.ex(fx, b);
                let eq = if none_side {
                    None
                } else {
                    self.eq_index(&t).or_else(|| self.eq_index(&b.ty))
                };
                match eq {
                    Some(f) => {
                        fx.f.call(f);
                        if op == BinOp::Ne {
                            fx.f.op(I64_EQZ).widen();
                        }
                    }
                    None => {
                        fx.f.op(if op == BinOp::Eq { I64_EQ } else { I64_NE }).widen();
                    }
                }
            }
            _ => {
                self.ex(fx, a);
                self.ex(fx, b);
                fx.f.op(ordered(op)).widen();
            }
        }
    }
}
