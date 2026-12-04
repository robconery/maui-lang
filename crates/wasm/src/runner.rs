//! Runs examples and generated inputs as compiled WebAssembly in Wasmtime.
//!
//! The runner builds input values in the module's memory, calls the compiled operation,
//! and calls the compiled `then` check. Ports are stand-ins kept by the runner: `find`
//! returns what was saved during the call when the key matches, and otherwise the value
//! the example fixed with `given` or a generated one.

use std::collections::HashMap;
use std::fmt::Write as _;

use check::ir::*;
use syntax::ast::OpKind;
use syntax::Diag;
use wasmtime::{Caller, Config, Engine, FuncType, Instance, Linker, Memory, Module, Store, Val as WVal, ValType};

use crate::codegen::{self, AFTER};

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Int(i64),
    Bool(bool),
    Text(String),
    Case(u32),
    None,
    Rec(Vec<Val>),
    List(Vec<Val>),
}

/// What happened when the runner checked one operation.
#[derive(Debug, Clone, Default)]
pub struct OpReport {
    /// Pass or fail for each example, in order.
    pub examples: Vec<bool>,
    /// For each ensures line, whether a generated input broke it.
    pub ensures_broken: Vec<bool>,
    /// Generated inputs that met every requires and ran.
    pub generated: usize,
    /// Most WebAssembly instructions one call used (fuel).
    pub max_fuel: u64,
    pub diags: Vec<Diag>,
}

const EXAMPLE_TRIES: usize = 6000;
const REJECT_SEARCH: usize = 400;
const GENERATED_RUNS: usize = 100;
const GENERATED_TRIES: usize = 6000;
/// List length for the worst-case run; the result is scaled up to each list's stated maximum.
const FULL_LIST: u64 = 200;
const FULL_TRIES: usize = 200;

#[derive(Default)]
struct Host {
    /// Pointer returned by each port query unless a saved value matches.
    mocks: HashMap<PortOpId, i64>,
    /// Values saved during the current call: (port op, pointer).
    writes: Vec<(PortOpId, i64)>,
}

pub struct Runner<'a> {
    p: &'a Program,
    store: Store<Host>,
    instance: Instance,
    memory: Memory,
    rng: u64,
    /// Whole numbers written in the operation being checked, and their neighbours, so generated
    /// inputs reach the edges its contract names.
    edges: Vec<i64>,
    /// When set, every list is generated this long (or its stated maximum, if shorter).
    full: Option<u64>,
}

struct Outcome {
    rejected: bool,
    reason: i64,
    ens: i64,
    after: Vec<i64>,
    result: i64,
    fuel: u64,
}

impl<'a> Runner<'a> {
    pub fn new(p: &'a Program, wasm: &[u8]) -> Result<Self, String> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config).map_err(|e| e.to_string())?;
        let module = Module::new(&engine, wasm).map_err(|e| format!("compiled WebAssembly did not load: {e}"))?;
        let mut linker: Linker<Host> = Linker::new(&engine);
        for (pid, po) in p.port_ops.iter().enumerate() {
            let params = vec![ValType::I64; po.params.len()];
            let results = if po.kind == OpKind::Query { vec![ValType::I64] } else { vec![] };
            let ty = FuncType::new(&engine, params, results);
            let info = po.clone();
            let same_port: Vec<PortOpId> = p
                .port_ops
                .iter()
                .enumerate()
                .filter(|(_, o)| o.module == po.module && o.port == po.port)
                .map(|(i, _)| i)
                .collect();
            let key_ty = info.key_field.map(|(rid, f)| p.fields(rid)[f].1.clone());
            let deletes: Vec<PortOpId> = same_port
                .iter()
                .copied()
                .filter(|&i| p.port_ops[i].store == Some(StoreOp::Delete))
                .collect();
            linker
                .func_new(
                    "ports",
                    &po.import_name(&p.mods),
                    ty,
                    move |mut caller: Caller<'_, Host>, args: &[WVal], results: &mut [WVal]| {
                        if info.kind == OpKind::Command {
                            let ptr = args[0].unwrap_i64();
                            caller.data_mut().writes.push((pid, ptr));
                            return Ok(());
                        }
                        let mut out = *caller.data().mocks.get(&pid).unwrap_or(&0);
                        let mem = caller.get_export("memory").and_then(|e| e.into_memory()).unwrap();
                        match (info.store, info.key_field, key_ty.as_ref()) {
                            (Some(StoreOp::Find), Some((_, field)), Some(kt)) => {
                                let key = args[0].unwrap_i64();
                                // A stored row always has the value it was found by, so the stand-in row takes it.
                                if out != 0 {
                                    let at = out as usize + 8 * field;
                                    mem.data_mut(&mut caller)[at..at + 8].copy_from_slice(&key.to_le_bytes());
                                }
                                // A row saved or deleted earlier in this call wins over the stored one.
                                let data = mem.data(&caller);
                                let writes = caller.data().writes.clone();
                                for (w, ptr) in writes.iter().rev() {
                                    if !same_port.contains(w) || *ptr == 0 {
                                        continue;
                                    }
                                    let v = read_i64(data, *ptr as usize + 8 * field);
                                    let hit = if kt.is_pointer() {
                                        text_at(data, v) == text_at(data, key)
                                    } else {
                                        v == key
                                    };
                                    if hit {
                                        out = if deletes.contains(w) { 0 } else { *ptr };
                                        break;
                                    }
                                }
                            }
                            (Some(StoreOp::Where), Some((_, field)), _) if out != 0 => {
                                // Every row a list query returns has the value it was asked for.
                                let key = args[0].unwrap_i64();
                                let data = mem.data_mut(&mut caller);
                                let n = read_i64(data, out as usize) as usize;
                                for i in 0..n {
                                    let item = read_i64(data, out as usize + 8 + 8 * i) as usize;
                                    if item != 0 {
                                        data[item + 8 * field..item + 8 * field + 8].copy_from_slice(&key.to_le_bytes());
                                    }
                                }
                            }
                            _ => {}
                        }
                        results[0] = WVal::I64(out);
                        Ok(())
                    },
                )
                .map_err(|e| e.to_string())?;
        }
        let mut store = Store::new(&engine, Host::default());
        store.set_fuel(u64::MAX / 4).map_err(|e| e.to_string())?;
        let instance = linker.instantiate(&mut store, &module).map_err(|e| e.to_string())?;
        let memory = instance.get_memory(&mut store, "memory").ok_or("no memory export")?;
        Ok(Runner {
            p,
            store,
            instance,
            memory,
            rng: 0x9e37_79b9_7f4a_7c15,
            edges: Vec::new(),
            full: None,
        })
    }

    /// Size of linear memory after the runs: the most one call's arena needed.
    pub fn memory_bytes(&self) -> u64 {
        self.memory.data_size(&self.store) as u64
    }

    fn seed(&mut self, s: &str) {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in s.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        self.rng = h | 1;
    }

    fn rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn pick<T: Clone>(&mut self, xs: &[T]) -> T {
        let i = (self.rand() % xs.len() as u64) as usize;
        xs[i].clone()
    }

    fn call0(&mut self, name: &str) -> i64 {
        let f = self
            .instance
            .get_func(&mut self.store, name)
            .unwrap_or_else(|| panic!("missing export {name}"));
        let mut out = vec![WVal::I64(0); f.ty(&self.store).results().len()];
        f.call(&mut self.store, &[], &mut out).expect("runtime call");
        match out.first() {
            Some(v) => v.unwrap_i64(),
            None => 0,
        }
    }

    fn call(&mut self, name: &str, args: &[i64]) -> Result<i64, String> {
        let f = self
            .instance
            .get_func(&mut self.store, name)
            .ok_or_else(|| format!("missing export {name}"))?;
        let wargs: Vec<WVal> = args.iter().map(|a| WVal::I64(*a)).collect();
        let mut out = [WVal::I64(0)];
        f.call(&mut self.store, &wargs, &mut out).map_err(|e| format!("{e:#}"))?;
        Ok(out[0].unwrap_i64())
    }

    // ---- values ----

    pub fn gen(&mut self, t: &Ty) -> Val {
        match t {
            Ty::Int => Val::Int(self.gen_int()),
            Ty::Bool => Val::Bool(self.rand().is_multiple_of(2)),
            Ty::Text => Val::Text(self.pick(&["", "a", "abc", "rob@example.com", "nope"]).to_string()),
            Ty::Id => Val::Text(self.pick(&["id-1", "id-2", "id-3"]).to_string()),
            Ty::Time => Val::Int(self.pick(&[0, 1000, 2000, 1_800_000_000_000])),
            Ty::Choice(c) => Val::Case((self.rand() % self.p.choices[*c].cases.len() as u64) as u32),
            Ty::Wrap(id) => match &self.p.types[*id].kind {
                TypeKind::Wrap(b) => {
                    let b = b.clone();
                    self.gen(&b)
                }
                _ => Val::None,
            },
            Ty::Record(id) => {
                let fs = self.p.fields(*id).to_vec();
                Val::Rec(fs.iter().map(|(_, ft)| self.gen(ft)).collect())
            }
            Ty::Opt(inner) => {
                if self.rand().is_multiple_of(4) {
                    Val::None
                } else {
                    self.gen(inner)
                }
            }
            Ty::List(inner, max) if self.full.is_some() => {
                let n = (*max as u64).min(self.full.unwrap_or(0)) as usize;
                Val::List((0..n).map(|_| self.gen(inner)).collect())
            }
            Ty::List(inner, max) => {
                let n = (self.rand() % (*max as u64).min(3) + 1) as usize;
                let n = if self.rand().is_multiple_of(5) { 0 } else { n };
                Val::List((0..n).map(|_| self.gen(inner)).collect())
            }
            Ty::NoneLit | Ty::Unit => Val::None,
        }
    }

    fn gen_int(&mut self) -> i64 {
        match self.rand() % 8 {
            0 | 1 => (self.rand() % 2000) as i64,
            // Any size: a random number of digits, either sign.
            2 => {
                let digits = (self.rand() % 15) as u32;
                let n = (self.rand() % 10u64.pow(digits + 1)) as i64;
                if self.rand().is_multiple_of(3) {
                    -n
                } else {
                    n
                }
            }
            3 | 4 if !self.edges.is_empty() => {
                let edges = self.edges.clone();
                self.pick(&edges)
            }
            _ => self.pick(&[0, 1, 2, 3, 5, 10, 20, 30, 50, 99, 100, 500, 1000, -1, -5]),
        }
    }

    fn alloc(&mut self, bytes: usize) -> i64 {
        self.call("alloc", &[bytes as i64]).expect("alloc")
    }

    fn write(&mut self, v: &Val) -> i64 {
        match v {
            Val::Int(n) => *n,
            Val::Bool(b) => *b as i64,
            Val::Case(c) => *c as i64,
            Val::None => 0,
            Val::Text(s) => {
                let ptr = self.alloc(8 + s.len());
                let data = self.memory.data_mut(&mut self.store);
                let at = ptr as usize;
                data[at..at + 8].copy_from_slice(&(s.len() as i64).to_le_bytes());
                data[at + 8..at + 8 + s.len()].copy_from_slice(s.as_bytes());
                ptr
            }
            Val::Rec(fs) => {
                let vals: Vec<i64> = fs.iter().map(|f| self.write(f)).collect();
                let ptr = self.alloc(8 * vals.len().max(1));
                let data = self.memory.data_mut(&mut self.store);
                for (i, v) in vals.iter().enumerate() {
                    let at = ptr as usize + 8 * i;
                    data[at..at + 8].copy_from_slice(&v.to_le_bytes());
                }
                ptr
            }
            Val::List(items) => {
                let vals: Vec<i64> = items.iter().map(|f| self.write(f)).collect();
                let ptr = self.alloc(8 + 8 * vals.len());
                let data = self.memory.data_mut(&mut self.store);
                let at = ptr as usize;
                data[at..at + 8].copy_from_slice(&(vals.len() as i64).to_le_bytes());
                for (i, v) in vals.iter().enumerate() {
                    let at = ptr as usize + 8 + 8 * i;
                    data[at..at + 8].copy_from_slice(&v.to_le_bytes());
                }
                ptr
            }
        }
    }

    // ---- inputs ----

    /// Generated parameter values and port query results for one operation.
    fn gen_inputs(&mut self, op: OpId) -> (Vec<Val>, HashMap<PortOpId, Val>) {
        let params: Vec<Ty> = self.p.ops[op].params.iter().map(|p| p.ty.clone()).collect();
        let env = params.iter().map(|t| self.gen(t)).collect();
        let mut mocks = HashMap::new();
        for (pid, po) in self.p.port_ops.iter().enumerate() {
            if po.kind == OpKind::Query {
                let t = po.returns.clone().unwrap_or(Ty::Unit);
                mocks.insert(pid, self.gen(&t));
            }
        }
        (env, mocks)
    }

    fn apply_givens(&mut self, op: OpId, ex: &ExampleInfo, env: &mut [Val], mocks: &mut HashMap<PortOpId, Val>) {
        for g in &ex.givens {
            match g {
                Given::Set(path, v) => {
                    let val = resolve(env, v);
                    set_path(env, path, val);
                }
                Given::Count(path, n) => {
                    let t = self.p.path_ty(&self.p.ops[op], path);
                    if let Ty::List(item, _) = t {
                        let items = (0..*n).map(|_| self.gen(&item)).collect();
                        set_path(env, path, Val::List(items));
                    }
                }
                Given::PortReturns(pid, v) => {
                    let val = resolve(env, v);
                    mocks.insert(*pid, val);
                }
            }
        }
    }

    fn prepare(&mut self, args: &[Val], mocks: &HashMap<PortOpId, Val>) -> Vec<i64> {
        self.call0("reset");
        self.store.data_mut().writes.clear();
        let mut ptrs = HashMap::new();
        let mut keys: Vec<&PortOpId> = mocks.keys().collect();
        keys.sort();
        for pid in keys {
            let p = self.write(&mocks[pid]);
            ptrs.insert(*pid, p);
        }
        self.store.data_mut().mocks = ptrs;
        args.iter().map(|a| self.write(a)).collect()
    }

    fn requires_failing(&mut self, op: OpId, ptrs: &[i64]) -> Result<i64, String> {
        self.call0("clear");
        let name = codegen::req_export(self.p, op);
        let n = self.call(&name, ptrs)?;
        self.call0("clear");
        Ok(n)
    }

    fn run(&mut self, op: OpId, ptrs: &[i64]) -> Result<Outcome, String> {
        self.call0("clear");
        self.store.data_mut().writes.clear();
        let name = self.p.ops[op].export_name(&self.p.mods);
        let before = self.store.get_fuel().unwrap_or(0);
        let result = self.call(&name, ptrs)?;
        let fuel = before.saturating_sub(self.store.get_fuel().unwrap_or(0));
        let reason = self.call0("rejected");
        let rejected = reason != 0;
        let ens = self.call0("ens_fail");
        let data = self.memory.data(&self.store);
        let after = (0..ptrs.len()).map(|i| read_i64(data, AFTER as usize + 8 * i)).collect();
        Ok(Outcome {
            rejected,
            reason,
            ens,
            after,
            result,
            fuel,
        })
    }

    fn then_holds(&mut self, op: OpId, ex: usize, out: &Outcome) -> Result<bool, String> {
        let mut args = out.after.clone();
        args.push(out.result);
        let name = codegen::then_export(self.p, op, ex);
        self.call0("clear");
        Ok(self.call(&name, &args)? != 0)
    }

    // ---- checking ----

    pub fn check_op(&mut self, op: OpId) -> OpReport {
        let p = self.p;
        let info = &p.ops[op];
        let src = &p.mods[info.module].src;
        let mut rep = OpReport {
            ensures_broken: vec![false; info.ensures.len()],
            ..Default::default()
        };
        let label = info.export_name(&p.mods);
        let mut edges = Vec::new();
        check::ir::visit(info, &mut |e| {
            if let check::ir::K::Int(n) = e.k {
                edges.extend([n.saturating_sub(1), n, n.saturating_add(1)]);
            }
        });
        edges.sort_unstable();
        edges.dedup();
        self.edges = edges;
        for (k, ex) in info.examples.iter().enumerate() {
            self.seed(&format!("{label}:example:{k}"));
            let ok = self.check_example(op, k, ex, &mut rep);
            rep.examples.push(ok);
        }
        // Generated inputs.
        self.seed(&format!("{label}:generated"));
        let mut tries = 0;
        while rep.generated < GENERATED_RUNS && tries < GENERATED_TRIES {
            tries += 1;
            let (env, mocks) = self.gen_inputs(op);
            let ptrs = self.prepare(&env, &mocks);
            match self.requires_failing(op, &ptrs) {
                Ok(0) => {}
                Ok(_) => continue,
                Err(e) => {
                    rep.diags.push(src.error(
                        info.span,
                        format!("{} trapped while checking requires: {e}", info.name),
                        "report this as a compiler bug",
                    ));
                    break;
                }
            }
            let out = match self.run(op, &ptrs) {
                Ok(o) => o,
                Err(e) => {
                    let input = self.show_input(op, &env, &mocks);
                    rep.diags.push(
                        src.error(
                            info.span,
                            format!("{} trapped on a generated input: {e}", info.name),
                            "report this as a compiler bug",
                        )
                        .note(&input),
                    );
                    break;
                }
            };
            rep.generated += 1;
            rep.max_fuel = rep.max_fuel.max(out.fuel);
            if out.ens != 0 {
                let (eop, idx) = codegen::decode_ens(out.ens);
                let input = self.show_input(op, &env, &mocks);
                if eop == op {
                    if !rep.ensures_broken[idx] {
                        rep.ensures_broken[idx] = true;
                        let span = info.ensures[idx].1;
                        rep.diags.push(
                            src.error(
                                span,
                                "a generated input breaks this `ensures`".to_string(),
                                "fix the body, or add a `requires` line that rules this input out",
                            )
                            .note(&input),
                        );
                    }
                } else {
                    let other = &p.ops[eop];
                    rep.diags.push(
                        src.error(
                            info.span,
                            format!("{} breaks an `ensures` of {} on a generated input", info.name, other.name),
                            format!("check what {} passes to {}", info.name, other.name),
                        )
                        .note(&input),
                    );
                }
                break;
            }
            if out.rejected {
                let input = self.show_input(op, &env, &mocks);
                let (msg, fix) = rejection_reason(self.p, out.reason, &info.name);
                rep.diags.push(src.error(info.span, msg, fix).note(&input));
                break;
            }
        }
        // Lists: run once with every list long, then scale the instructions up to the stated maximums.
        if rep.diags.is_empty() {
            if let Some(fuel) = self.full_lists_fuel(op) {
                rep.max_fuel = rep.max_fuel.max(fuel);
            }
        }
        // A contract tested on no inputs would show ~ while claiming nothing.
        if rep.generated == 0 && rep.diags.is_empty() {
            rep.diags.push(src.error(
                info.span,
                format!("no generated input meets every `requires` of {}, so nothing was tested", info.name),
                "check the `requires` lines can all be true at once, or loosen one",
            ));
        }
        rep
    }

    /// Worst-case instructions for an operation that takes lists, or None if it takes none.
    fn full_lists_fuel(&mut self, op: OpId) -> Option<u64> {
        let params: Vec<Ty> = self.p.ops[op].params.iter().map(|p| p.ty.clone()).collect();
        let worst: u64 = params.iter().map(|t| list_items(self.p, t, u64::MAX)).fold(0, u64::saturating_add);
        if worst == 0 {
            return None;
        }
        let ran: u64 = params.iter().map(|t| list_items(self.p, t, FULL_LIST)).sum::<u64>().max(1);
        self.full = Some(FULL_LIST);
        let mut fuel = None;
        for _ in 0..FULL_TRIES {
            let (env, mocks) = self.gen_inputs(op);
            let ptrs = self.prepare(&env, &mocks);
            if self.requires_failing(op, &ptrs) != Ok(0) {
                continue;
            }
            if let Ok(out) = self.run(op, &ptrs) {
                fuel = Some(out.fuel);
            }
            break;
        }
        self.full = None;
        // Linear in the number of items: a total core touches each item a bounded number of times.
        fuel.map(|f| (f as u128 * worst as u128 / ran as u128).min(u64::MAX as u128) as u64)
    }

    fn check_example(&mut self, op: OpId, k: usize, ex: &ExampleInfo, rep: &mut OpReport) -> bool {
        let p = self.p;
        let info = &p.ops[op];
        let src = &p.mods[info.module].src;
        let expect_reject = ex.then.is_none();
        let tries = if expect_reject { REJECT_SEARCH } else { EXAMPLE_TRIES };
        let mut candidate: Option<(Vec<Val>, HashMap<PortOpId, Val>)> = None;
        // With `then rejected because "..."`, the rejection must come from the `requires` that says so.
        let want = ex.rejected_because.as_deref();
        let says_want =
            |code: i64| codegen::decode_req(code).is_some_and(|(o, k)| o == op && info.because.get(k).and_then(|b| b.as_deref()) == want);
        let mut wrong: Option<(i64, String)> = None;
        let mut seen_want = false;
        // An input that breaks a different `requires` isn't what the example is about; skip it,
        // but keep the first one to explain a failure.
        let mut other: Option<(i64, String)> = None;
        for _ in 0..tries {
            let (mut env, mut mocks) = self.gen_inputs(op);
            self.apply_givens(op, ex, &mut env, &mut mocks);
            let args: Vec<Val> = ex.args.iter().map(|g| resolve(&env, g)).collect();
            let ptrs = self.prepare(&args, &mocks);
            let failing = match self.requires_failing(op, &ptrs) {
                Ok(n) => n,
                Err(e) => {
                    rep.diags
                        .push(src.error(ex.span, format!("this example trapped: {e}"), "report this as a compiler bug"));
                    return false;
                }
            };
            if expect_reject {
                if failing == 0 {
                    let out = match self.run(op, &ptrs) {
                        Ok(o) => o,
                        Err(e) => {
                            rep.diags
                                .push(src.error(ex.span, format!("this example trapped: {e}"), "report this as a compiler bug"));
                            return false;
                        }
                    };
                    rep.max_fuel = rep.max_fuel.max(out.fuel);
                    if !out.rejected {
                        let input = self.show_input(op, &args, &mocks);
                        rep.diags.push(
                            src.error(
                                ex.then_span,
                                "example expects rejected, but this input meets every `requires`".to_string(),
                                "add a `requires` line that rules it out, or change the `given` lines",
                            )
                            .note(&input),
                        );
                        return false;
                    }
                    if want.is_some() && wrong.is_none() {
                        wrong = Some((out.reason, self.show_input(op, &args, &mocks)));
                    }
                } else if want.is_some() {
                    match self.run(op, &ptrs) {
                        Ok(out) if says_want(out.reason) => seen_want = true,
                        Ok(out) => {
                            if other.is_none() {
                                other = Some((out.reason, self.show_input(op, &args, &mocks)));
                            }
                        }
                        Err(e) => {
                            rep.diags
                                .push(src.error(ex.span, format!("this example trapped: {e}"), "report this as a compiler bug"));
                            return false;
                        }
                    }
                } else if candidate.is_none() {
                    candidate = Some((args, mocks));
                }
                continue;
            }
            if failing != 0 {
                continue;
            }
            let out = match self.run(op, &ptrs) {
                Ok(o) => o,
                Err(e) => {
                    rep.diags
                        .push(src.error(ex.span, format!("this example trapped: {e}"), "report this as a compiler bug"));
                    return false;
                }
            };
            rep.max_fuel = rep.max_fuel.max(out.fuel);
            let input = self.show_input(op, &args, &mocks);
            if out.rejected {
                let (msg, fix) = rejection_reason(p, out.reason, &info.name);
                rep.diags.push(
                    src.error(ex.then_span, format!("this example was rejected: {msg}"), fix)
                        .note(&input),
                );
                return false;
            }
            if out.ens != 0 {
                let (eop, idx) = codegen::decode_ens(out.ens);
                let other = &p.ops[eop];
                let at = if eop == op { info.ensures[idx].1 } else { ex.span };
                rep.diags.push(
                    src.error(
                        at,
                        format!("this example breaks an `ensures` of {}", other.name),
                        "fix the body, or correct the `ensures` line",
                    )
                    .note(&input),
                );
                if eop == op {
                    rep.ensures_broken[idx] = true;
                }
                return false;
            }
            return match self.then_holds(op, k, &out) {
                Ok(true) => true,
                Ok(false) => {
                    rep.diags.push(
                        src.error(
                            ex.then_span,
                            "example fails: the `then` condition is false".to_string(),
                            "fix the body, or correct the value expected in `then`",
                        )
                        .note(&input),
                    );
                    false
                }
                Err(e) => {
                    rep.diags.push(src.error(
                        ex.then_span,
                        format!("this example trapped in `then`: {e}"),
                        "report this as a compiler bug",
                    ));
                    false
                }
            };
        }
        if let Some(why) = want {
            // No input may get through or be turned away inside, and one must be rejected for this reason.
            if seen_want && wrong.is_none() {
                return true;
            }
            let (code, input) = wrong.or(other).unwrap_or_default();
            let got = match codegen::decode_req(code) {
                Some((o, k)) => format!("it was rejected because {}", quote_reason(&codegen::req_reason(p, o, k))),
                None if code != 0 => rejection_reason(p, code, &info.name).0,
                None => "no input was rejected".to_string(),
            };
            rep.diags.push(
                src.error(
                    ex.then_span,
                    format!("example expects rejected because \"{why}\", but {got}"),
                    format!("change the `given` lines so the `requires` that says \"{why}\" is the one that fails"),
                )
                .note(&input),
            );
            return false;
        }
        if expect_reject {
            let Some((args, mocks)) = candidate else { return true };
            let ptrs = self.prepare(&args, &mocks);
            return match self.run(op, &ptrs) {
                Ok(out) if out.rejected => true,
                Ok(_) => {
                    let input = self.show_input(op, &args, &mocks);
                    rep.diags.push(
                        src.error(
                            ex.then_span,
                            "example expects rejected, but the call went through".to_string(),
                            "add a `requires` line that rules this input out",
                        )
                        .note(&input),
                    );
                    false
                }
                Err(e) => {
                    rep.diags
                        .push(src.error(ex.span, format!("this example trapped: {e}"), "report this as a compiler bug"));
                    false
                }
            };
        }
        rep.diags.push(src.error(
            ex.span,
            format!("no input meets every `requires` of {} together with these `given` lines", info.name),
            "check that the `given` lines don't contradict a `requires` line",
        ));
        false
    }

    // ---- showing inputs ----

    fn show_input(&self, op: OpId, args: &[Val], mocks: &HashMap<PortOpId, Val>) -> String {
        let info = &self.p.ops[op];
        let mut s = String::new();
        for (prm, v) in info.params.iter().zip(args) {
            let _ = writeln!(s, "  with {} = {}", prm.name, show_val(self.p, &prm.ty, v));
        }
        let mut used: Vec<PortOpId> = Vec::new();
        collect_ports(self.p, op, &mut used, &mut Vec::new());
        used.sort();
        used.dedup();
        for pid in used {
            let po = &self.p.port_ops[pid];
            if po.kind != OpKind::Query {
                continue;
            }
            if let Some(v) = mocks.get(&pid) {
                let t = po.returns.clone().unwrap_or(Ty::Unit);
                let _ = writeln!(s, "  with {}.{} returning {}", po.port, po.name, show_val(self.p, &t, v));
            }
        }
        s.trim_end().to_string()
    }
}

fn collect_ports(p: &Program, op: OpId, out: &mut Vec<PortOpId>, seen: &mut Vec<OpId>) {
    if seen.contains(&op) {
        return;
    }
    seen.push(op);
    let info = &p.ops[op];
    let mut exprs: Vec<&TExpr> = info
        .requires
        .iter()
        .map(|(e, _)| e)
        .chain(info.ensures.iter().map(|(e, _)| e))
        .collect();
    fn stmts<'x>(s: &'x [TStmt], out: &mut Vec<&'x TExpr>) {
        for st in s {
            match st {
                TStmt::Let(_, e) | TStmt::Expr(e) => out.push(e),
                TStmt::When(arms, o) => {
                    for (c, b) in arms {
                        out.push(c);
                        stmts(b, out);
                    }
                    if let Some(o) = o {
                        stmts(o, out);
                    }
                }
            }
        }
    }
    stmts(&info.body, &mut exprs);
    fn walk(p: &Program, e: &TExpr, out: &mut Vec<PortOpId>, seen: &mut Vec<OpId>) {
        match &e.k {
            K::Port(pid, args) => {
                out.push(*pid);
                for a in args {
                    walk(p, a, out, seen);
                }
            }
            K::Call(c, args) => {
                collect_ports(p, *c, out, seen);
                for a in args {
                    walk(p, a, out, seen);
                }
            }
            K::Field(b, _) | K::Not(b) | K::Count(b) => walk(p, b, out, seen),
            K::Arith(_, a, b) | K::Cmp(_, a, b) | K::And(a, b) | K::Or(a, b) | K::Plus(a, b) => {
                walk(p, a, out, seen);
                walk(p, b, out, seen);
            }
            K::With(b, fs) => {
                walk(p, b, out, seen);
                for (_, v) in fs {
                    walk(p, v, out, seen);
                }
            }
            K::New(_, vs) => {
                for v in vs {
                    walk(p, v, out, seen);
                }
            }
            K::Sum { list, body, .. } => {
                walk(p, list, out, seen);
                walk(p, body, out, seen);
            }
            K::Every { list, cond, .. } => {
                walk(p, list, out, seen);
                walk(p, cond, out, seen);
            }
            _ => {}
        }
    }
    for e in exprs {
        walk(p, e, out, seen);
    }
}

/// Why a call was rejected though its own `requires` held. See `codegen::REJ_*`.
/// A `because` reason in quotes; a reason made from the line itself is already in backticks.
fn quote_reason(r: &str) -> String {
    if r.starts_with('`') {
        r.to_string()
    } else {
        format!("\"{r}\"")
    }
}

fn rejection_reason(p: &Program, code: i64, name: &str) -> (String, String) {
    match code {
        codegen::REJ_DIV_ZERO => (
            format!("{name} divides by zero on an input that meets every `requires`"),
            "add a `requires` line that rules out a zero divisor".into(),
        ),
        codegen::REJ_LIST_FULL => (
            format!("{name} adds to a list that is already full"),
            "add a `requires` line that checks `count of` the list is below its maximum".into(),
        ),
        _ => match codegen::decode_req(code) {
            Some((inner, k)) => (
                format!(
                    "{name} was rejected inside by {}: {}, though every `requires` of {name} held",
                    p.ops[inner].name,
                    codegen::req_reason(p, inner, k)
                ),
                "add the inner call's `requires` to this operation's `requires`".into(),
            ),
            None => (
                format!("{name} was rejected by a call inside it, though every `requires` held"),
                "add the inner call's `requires` to this operation's `requires`".into(),
            ),
        },
    }
}

fn read_i64(data: &[u8], at: usize) -> i64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&data[at..at + 8]);
    i64::from_le_bytes(b)
}

fn text_at(data: &[u8], ptr: i64) -> Option<&[u8]> {
    if ptr == 0 {
        return None;
    }
    let len = read_i64(data, ptr as usize) as usize;
    let at = ptr as usize + 8;
    data.get(at..at + len)
}

fn resolve(env: &[Val], g: &GVal) -> Val {
    match g {
        GVal::Int(n) => Val::Int(*n),
        GVal::Text(s) => Val::Text(s.clone()),
        GVal::Bool(b) => Val::Bool(*b),
        GVal::Case(c) => Val::Case(*c),
        GVal::None => Val::None,
        GVal::Path(p) => {
            let mut v = &env[p.root];
            for f in &p.fields {
                match v {
                    Val::Rec(fs) => v = &fs[*f],
                    _ => return Val::None,
                }
            }
            v.clone()
        }
    }
}

fn set_path(env: &mut [Val], p: &Path, val: Val) {
    let mut v = &mut env[p.root];
    for f in &p.fields {
        match v {
            Val::Rec(fs) => v = &mut fs[*f],
            _ => return,
        }
    }
    *v = val;
}

pub fn show_val(p: &Program, t: &Ty, v: &Val) -> String {
    match (t, v) {
        (_, Val::None) => "none".into(),
        (Ty::Choice(c), Val::Case(i)) => p.choices[*c].cases[*i as usize].clone(),
        (_, Val::Int(n)) => n.to_string(),
        (_, Val::Bool(b)) => b.to_string(),
        (_, Val::Text(s)) => format!("\"{s}\""),
        (Ty::Opt(inner), v) => show_val(p, inner, v),
        (Ty::Record(id), Val::Rec(fs)) => {
            let parts: Vec<String> = p
                .fields(*id)
                .iter()
                .zip(fs)
                .map(|((n, ft), fv)| format!("{n}: {}", show_val(p, ft, fv)))
                .collect();
            format!("{} with {}", p.types[*id].name, parts.join(", "))
        }
        (Ty::List(inner, _), Val::List(items)) => {
            if items.is_empty() {
                "an empty list".into()
            } else {
                let parts: Vec<String> = items.iter().map(|i| show_val(p, inner, i)).collect();
                format!("a list of {}: {}", items.len(), parts.join("; "))
            }
        }
        _ => format!("{v:?}"),
    }
}

/// How many list items a value of this type holds when every list is `cap` long (or its maximum).
fn list_items(p: &Program, t: &Ty, cap: u64) -> u64 {
    match t {
        Ty::List(inner, max) => {
            let n = (*max as u64).min(cap);
            n.saturating_mul(1u64.saturating_add(list_items(p, inner, cap)))
        }
        Ty::Opt(inner) => list_items(p, inner, cap),
        Ty::Record(id) => p
            .fields(*id)
            .iter()
            .map(|(_, ft)| list_items(p, ft, cap))
            .fold(0, u64::saturating_add),
        _ => 0,
    }
}
