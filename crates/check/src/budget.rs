//! The free plan budget: worst-case reads and writes of every operation, and the report
//! printed at the end of every check. All numbers come from the target's limits file.

use std::collections::HashMap;

use syntax::ast::OpKind;

use crate::ir::*;

/// Limits read from a `targets/*.limits` file: `key value` lines and `note` lines.
#[derive(Debug, Clone)]
pub struct Limits {
    pub path: String,
    values: HashMap<String, u64>,
}

impl Limits {
    pub fn parse(path: &str, text: &str) -> Result<Limits, String> {
        let mut values = HashMap::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line == "note" || line.starts_with("note ") {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(k), Some(v), None) = (parts.next(), parts.next(), parts.next()) else {
                return Err(format!(
                    "{path}:{}: a limit line is `name number`\n  fix: write it as `cpu_ms_per_request 10`, or start it with `note`",
                    i + 1
                ));
            };
            let v: u64 = v.parse().map_err(|_| {
                format!(
                    "{path}:{}: `{v}` is not a whole number\n  fix: write the limit as digits only, as in `100000`",
                    i + 1
                )
            })?;
            values.insert(k.to_string(), v);
        }
        let l = Limits {
            path: path.to_string(),
            values,
        };
        for k in REQUIRED {
            if !l.values.contains_key(*k) {
                return Err(format!(
                    "{path}: missing `{k}`\n  fix: add a `{k} N` line with the number Cloudflare publishes"
                ));
            }
        }
        Ok(l)
    }

    pub fn get(&self, k: &str) -> u64 {
        self.values[k]
    }
}

const REQUIRED: &[&str] = &[
    "requests_per_day",
    "cpu_ms_per_request",
    "memory_mb",
    "worker_size_mib",
    "d1_queries_per_request",
    "d1_rows_read_per_day",
    "d1_rows_written_per_day",
    "wasm_instructions_per_ms",
];

/// Worst-case storage reads and writes of one call, including every call it makes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Io {
    /// Storage queries.
    pub reads: u64,
    pub writes: u64,
    /// Rows those queries can read: one for `find`, the list's maximum for `all`.
    pub rows: u64,
    /// Of the reads, those that return a list. Each also reads its table's version.
    pub lists: u64,
}

impl Io {
    fn add(self, o: Io) -> Io {
        Io {
            reads: self.reads + o.reads,
            writes: self.writes + o.writes,
            rows: self.rows + o.rows,
            lists: self.lists + o.lists,
        }
    }
    fn max(self, o: Io) -> Io {
        Io {
            reads: self.reads.max(o.reads),
            writes: self.writes.max(o.writes),
            rows: self.rows.max(o.rows),
            lists: self.lists.max(o.lists),
        }
    }
    fn times(self, n: u64) -> Io {
        Io {
            reads: self.reads * n,
            writes: self.writes * n,
            rows: self.rows * n,
            lists: self.lists * n,
        }
    }
}

/// Count the worst-case storage calls of an operation. Clock reads are not storage.
/// The language is total and has no recursion, so this always terminates.
pub fn io(p: &Program, op: OpId) -> Io {
    let info = &p.ops[op];
    let mut total = Io::default();
    for (e, _) in &info.requires {
        total = total.add(expr_io(p, e));
    }
    total.add(stmts_io(p, &info.body))
}

/// The record parameters a request loads from storage by key before the call, so contracts check
/// stored values and not what the client sent: (parameter, the storage `find` that loads it).
/// A parameter whose row isn't stored yet keeps the value the client sent.
pub fn loaders(p: &Program, op: OpId) -> Vec<(usize, PortOpId)> {
    let info = &p.ops[op];
    info.params
        .iter()
        .enumerate()
        .filter_map(|(i, prm)| {
            let Ty::Record(rid) = prm.ty else { return None };
            // The module that owns the type stores it.
            let owner = p.mods.iter().position(|m| m.owned == Some(rid))?;
            // A `find` on the field that keys the port's rows.
            let pid = p.port_ops.iter().position(|po| {
                po.module == owner
                    && po.store == Some(StoreOp::Find)
                    && matches!(po.key_field, Some((r, _)) if r == rid)
                    && p.mods[owner].ports.iter().any(|pi| pi.name == po.port && pi.key == po.key_field)
            })?;
            Some((i, pid))
        })
        .collect()
}

/// Worst-case storage calls of one request: the call itself, plus loading its record parameters.
pub fn request_io(p: &Program, op: OpId) -> Io {
    let n = loaders(p, op).len() as u64;
    let load = Io {
        reads: n,
        writes: 0,
        rows: n,
        lists: 0,
    };
    io(p, op).add(load)
}

fn stmts_io(p: &Program, stmts: &[TStmt]) -> Io {
    let mut total = Io::default();
    for s in stmts {
        total = total.add(match s {
            TStmt::Let(_, e) | TStmt::Expr(e) => expr_io(p, e),
            TStmt::When(arms, other) => {
                let mut best = other.as_ref().map(|o| stmts_io(p, o)).unwrap_or_default();
                let mut conds = Io::default();
                for (c, b) in arms {
                    conds = conds.add(expr_io(p, c));
                    best = best.max(stmts_io(p, b));
                }
                conds.add(best)
            }
        });
    }
    total
}

fn expr_io(p: &Program, e: &TExpr) -> Io {
    let sub = |x: &TExpr| expr_io(p, x);
    match &e.k {
        K::Port(pid, args) => {
            let own = match (&p.port_ops[*pid].port_kind, p.port_ops[*pid].kind) {
                (PortKind::Clock | PortKind::Session, _) => Io::default(),
                (PortKind::Storage, OpKind::Query) => Io {
                    reads: 1,
                    writes: 0,
                    rows: match &p.port_ops[*pid].returns {
                        Some(t @ Ty::List(..)) => list_max(t),
                        _ => 1,
                    },
                    lists: matches!(&p.port_ops[*pid].returns, Some(Ty::List(..))) as u64,
                },
                (PortKind::Storage, OpKind::Command) => Io {
                    reads: 0,
                    writes: 1,
                    rows: 0,
                    lists: 0,
                },
            };
            args.iter().fold(own, |a, x| a.add(sub(x)))
        }
        K::Call(c, args) => args.iter().fold(io(p, *c), |a, x| a.add(sub(x))),
        K::Field(b, _) | K::Not(b) | K::Count(b) => sub(b),
        K::Arith(_, a, b) | K::Cmp(_, a, b) | K::And(a, b) | K::Or(a, b) | K::Plus(a, b) => sub(a).add(sub(b)),
        K::With(b, fs) => fs.iter().fold(sub(b), |a, (_, x)| a.add(sub(x))),
        K::New(_, vs) => vs.iter().fold(Io::default(), |a, x| a.add(sub(x))),
        K::Sum { list, body, .. } => sub(list).add(sub(body).times(list_max(&list.ty))),
        K::Every { list, cond, .. } => sub(list).add(sub(cond).times(list_max(&list.ty))),
        _ => Io::default(),
    }
}

fn list_max(t: &Ty) -> u64 {
    match t {
        Ty::List(_, n) => *n as u64,
        Ty::Opt(t) => list_max(t),
        _ => 1,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Pass,
    Warn,
    Fail,
}

impl Mark {
    pub fn glyph(self) -> &'static str {
        match self {
            Mark::Pass => "✓",
            Mark::Warn => "!",
            Mark::Fail => "✗",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Line {
    pub mark: Mark,
    pub label: String,
    pub text: String,
    pub fix: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OpBudget {
    pub op: OpId,
    pub io: Io,
    /// Instructions measured for the costliest call, or None if the operation never ran.
    pub fuel: Option<u64>,
    /// Estimated CPU in microseconds, counting one re-run per storage read.
    pub cpu_us: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub ops: Vec<OpBudget>,
    pub lines: Vec<Line>,
}

impl Report {
    pub fn has_errors(&self) -> bool {
        self.lines.iter().any(|l| l.mark == Mark::Fail)
    }
}

pub struct Measured {
    pub fuel: HashMap<OpId, u64>,
    pub memory_bytes: u64,
    pub worker_bytes: u64,
    /// Presenter modules: pages run their queries in the browser, so they never reach the
    /// Worker, load nothing and use none of the daily limits.
    pub browser: Vec<ModId>,
}

/// A presenter's operations run in the browser only when none of its operations touches a port.
/// Any module can be named as a page's presenter, and one with storage is still a Worker route.
fn in_browser(p: &Program, m: &Measured, module: ModId) -> bool {
    m.browser.contains(&module)
        && p.ops
            .iter()
            .filter(|o| o.module == module)
            .all(|o| o.reads.is_empty() && o.writes.is_empty())
}

fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn ms(us: u64) -> String {
    format!("{}.{:03}", us / 1000, us % 1000)
}

pub fn report(p: &Program, limits: &Limits, m: &Measured) -> Report {
    let per_ms = limits.get("wasm_instructions_per_ms").max(1);
    let ops: Vec<OpBudget> = (0..p.ops.len())
        .map(|op| {
            let io = if in_browser(p, m, p.ops[op].module) {
                io(p, op)
            } else {
                request_io(p, op)
            };
            let fuel = m.fuel.get(&op).copied();
            // The Worker re-runs a call once per storage read it has to fetch, so CPU scales with reads.
            let cpu_us = fuel.map(|f| (f * (io.reads + 1) * 1000).div_ceil(per_ms));
            OpBudget { op, io, fuel, cpu_us }
        })
        .collect();
    let mut lines = Vec::new();
    let line = |mark, label: &str, text: String, fix: Option<&str>| Line {
        mark,
        label: label.to_string(),
        text,
        fix: fix.map(|s| s.to_string()),
    };

    // CPU per request.
    let cpu_limit_us = limits.get("cpu_ms_per_request") * 1000;
    let worst = ops.iter().filter_map(|o| o.cpu_us.map(|c| (c, o.op))).max();
    match worst {
        Some((us, op)) if us > cpu_limit_us => lines.push(line(
            Mark::Fail,
            "CPU",
            format!(
                "{} can use {} ms, limit is {} ms per call (measured)",
                p.ops[op].export_name(&p.mods),
                ms(us),
                limits.get("cpu_ms_per_request")
            ),
            Some("do less per call: split the operation, or shorten its lists"),
        )),
        Some((us, _)) => lines.push(line(
            Mark::Pass,
            "CPU",
            format!("{} of {} ms per call (measured)", ms(us), limits.get("cpu_ms_per_request")),
            None,
        )),
        None => lines.push(line(Mark::Pass, "CPU", "no operation ran, nothing measured".into(), None)),
    }
    // Generated SQL: every statement fixed text, every value bound.
    if crate::sql::has_storage(p) {
        let stmts = crate::sql::all_statements(p);
        match stmts.iter().find_map(|s| crate::sql::verify(s).err().map(|e| (s, e))) {
            Some((s, e)) => lines.push(line(
                Mark::Fail,
                "SQL",
                format!("generated statement failed the injection check: {e}: {s}"),
                Some("report this as a compiler bug; nothing in the source can cause it"),
            )),
            None => lines.push(line(
                Mark::Pass,
                "SQL",
                format!("{} statements, every value bound", stmts.len()),
                None,
            )),
        }
    }
    // Queries per request. A list read also reads its table's version. A command that writes
    // also checks, in the same batch, that every row and list it read is unchanged (one guard
    // per read), and counts each write against its table's version (at most one per write).
    let qlimit = limits.get("d1_queries_per_request");
    let mut worst_q = 0;
    for o in &ops {
        let guards = if o.io.writes > 0 { o.io.reads } else { 0 };
        let q = o.io.reads + o.io.lists + 2 * o.io.writes + guards;
        worst_q = worst_q.max(q);
        if q > qlimit {
            lines.push(line(
                Mark::Fail,
                "Queries",
                format!(
                    "{} can run {q} queries, limit is {qlimit} per request",
                    p.ops[o.op].export_name(&p.mods)
                ),
                Some("page it: split the work so each call makes fewer storage calls"),
            ));
        }
    }
    if worst_q <= qlimit {
        lines.push(line(Mark::Pass, "Queries", format!("{worst_q} of {qlimit} per request"), None));
    }
    // Memory per request: what the runs measured, or the biggest input the types allow, if larger.
    let mem_limit = limits.get("memory_mb") * 1024 * 1024;
    let worst_input = (0..p.ops.len())
        .map(|op| {
            p.ops[op]
                .params
                .iter()
                .map(|prm| input_bytes(p, &prm.ty))
                .fold(0, u64::saturating_add)
        })
        .max()
        .unwrap_or(0);
    let how = if worst_input > m.memory_bytes { "worst case" } else { "measured" };
    let m = &Measured {
        fuel: HashMap::new(),
        memory_bytes: m.memory_bytes.max(worst_input),
        worker_bytes: m.worker_bytes,
        browser: m.browser.clone(),
    };
    if m.memory_bytes > mem_limit {
        lines.push(line(
            Mark::Fail,
            "Memory",
            format!(
                "{} KiB, limit is {} MB per request ({how})",
                m.memory_bytes / 1024,
                limits.get("memory_mb")
            ),
            Some("shorten the lists this module holds"),
        ));
    } else {
        lines.push(line(
            Mark::Pass,
            "Memory",
            format!(
                "{} KiB of {} MB per request ({how})",
                m.memory_bytes / 1024,
                limits.get("memory_mb")
            ),
            None,
        ));
    }
    // Worker size.
    let size_limit = limits.get("worker_size_mib") * 1024 * 1024;
    let size_mark = if m.worker_bytes > size_limit { Mark::Fail } else { Mark::Pass };
    lines.push(Line {
        mark: size_mark,
        label: "Size".into(),
        text: format!(
            "{} KiB of {} MiB Worker",
            m.worker_bytes.div_ceil(1024),
            limits.get("worker_size_mib")
        ),
        fix: (size_mark == Mark::Fail).then(|| "split the project into two Workers".to_string()),
    });
    // Daily capacity.
    let req_day = limits.get("requests_per_day");
    let w_day = limits.get("d1_rows_written_per_day");
    let r_day = limits.get("d1_rows_read_per_day");
    for o in &ops {
        let info = &p.ops[o.op];
        let full = info.export_name(&p.mods);
        if in_browser(p, m, info.module) {
            continue;
        }
        if info.kind != OpKind::Command && o.io.reads == 0 && info.expects.is_none() {
            continue;
        }
        let mut cap = req_day;
        let mut why = "Requests";
        if o.io.writes > 0 && w_day / o.io.writes < cap {
            cap = w_day / o.io.writes;
            why = "Writes";
        }
        if o.io.rows > 0 && r_day / o.io.rows < cap {
            cap = r_day / o.io.rows;
            why = "Reads";
        }
        if o.io.writes > 0 && why == "Requests" {
            why = "Writes";
        }
        match info.expects {
            Some(n) if n > cap => lines.push(line(
                Mark::Fail,
                why,
                format!("{full} expects {} calls a day, the free plan allows {}", commas(n), commas(cap)),
                Some(if o.io.writes > 1 {
                    "make fewer writes per call, or move to the Workers paid plan"
                } else {
                    "move to the Workers paid plan, or lower `expects`"
                }),
            )),
            Some(n) => lines.push(line(
                Mark::Pass,
                why,
                format!("{full} expects {} of {} calls a day", commas(n), commas(cap)),
                None,
            )),
            None => lines.push(line(
                Mark::Warn,
                why,
                format!("{full} caps at {} calls a day", commas(cap)),
                Some(&format!(
                    "declare `expects N a day` on {} to turn this into pass or fail",
                    info.name
                )),
            )),
        }
    }
    // Daily totals: operations that declare `expects` share the same daily limits.
    let declared: Vec<&OpBudget> = ops.iter().filter(|o| p.ops[o.op].expects.is_some()).collect();
    if declared.len() > 1 {
        let sum = |f: &dyn Fn(&OpBudget) -> u64| -> u64 {
            declared
                .iter()
                .map(|o| p.ops[o.op].expects.unwrap_or(0).saturating_mul(f(o)))
                .fold(0, u64::saturating_add)
        };
        for (label, total, limit, unit) in [
            ("Requests", sum(&|_| 1), req_day, "requests"),
            ("Writes", sum(&|o| o.io.writes), w_day, "rows written"),
            ("Reads", sum(&|o| o.io.rows), r_day, "rows read"),
        ] {
            if total == 0 {
                continue;
            }
            let names: Vec<String> = declared.iter().map(|o| p.ops[o.op].name.clone()).collect();
            if total > limit {
                lines.push(line(
                    Mark::Fail,
                    label,
                    format!(
                        "together {} expect {} {unit} a day, the free plan allows {}",
                        names.join(", "),
                        commas(total),
                        commas(limit)
                    ),
                    Some("lower the `expects` lines, or move to the Workers paid plan"),
                ));
            } else {
                lines.push(line(
                    Mark::Pass,
                    label,
                    format!("together {} of {} {unit} a day", commas(total), commas(limit)),
                    None,
                ));
            }
        }
    }
    Report { ops, lines }
}

/// Print the report the way `check` shows it.
pub fn render(p: &Program, r: &Report) -> String {
    let mut out = String::new();
    let label_w = r.lines.iter().map(|l| l.label.len()).max().unwrap_or(0).max(7) + 2;
    out.push_str("Free plan budget\n");
    // Operations with no `expects` that share a cap read as one line, not a wall of warnings.
    let same = |a: &Line, b: &Line| a.label == b.label && capped(a).map(|x| x.1) == capped(b).map(|x| x.1);
    for (i, l) in r.lines.iter().enumerate() {
        let group: Vec<&str> = match capped(l) {
            Some(_) => r
                .lines
                .iter()
                .filter(|m| capped(m).is_some() && same(l, m))
                .filter_map(|m| capped(m).map(|x| x.0))
                .collect(),
            None => vec![],
        };
        if group.len() > 1 {
            if r.lines[..i].iter().any(|m| capped(m).is_some() && same(l, m)) {
                continue;
            }
            let cap = capped(l).map(|x| x.1).unwrap_or_default();
            let pad = " ".repeat(label_w + 2);
            out.push_str(&format!(
                "{} {:label_w$}{} operations cap at {cap} calls a day\n",
                l.mark.glyph(),
                l.label,
                group.len()
            ));
            for chunk in wrap_names(&group, 72 - label_w) {
                out.push_str(&format!("{pad}{chunk}\n"));
            }
            out.push_str(&format!(
                "  {:label_w$}fix: declare `expects N a day` on each to turn this into pass or fail\n",
                ""
            ));
            continue;
        }
        out.push_str(&format!("{} {:label_w$}{}\n", l.mark.glyph(), l.label, l.text));
        if let Some(f) = &l.fix {
            out.push_str(&format!("  {:label_w$}fix: {f}\n", ""));
        }
    }
    let _ = p;
    out
}

/// An unbounded warning: the operation and its daily cap.
fn capped(l: &Line) -> Option<(&str, &str)> {
    if l.mark != Mark::Warn {
        return None;
    }
    l.text.strip_suffix(" calls a day")?.split_once(" caps at ")
}

/// Comma-separated names, broken into lines no wider than `width`.
fn wrap_names(names: &[&str], width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for (k, n) in names.iter().enumerate() {
        let piece = if k + 1 < names.len() { format!("{n}, ") } else { n.to_string() };
        let cur = lines.last_mut().unwrap();
        if !cur.is_empty() && cur.len() + piece.trim_end().len() > width {
            lines.push(String::new());
        }
        lines.last_mut().unwrap().push_str(&piece);
    }
    lines.iter().map(|l| l.trim_end().to_string()).collect()
}

/// The most bytes a value of this type can take in WebAssembly memory. Text counts as 64 bytes.
pub fn input_bytes(p: &Program, t: &Ty) -> u64 {
    match t {
        Ty::Text | Ty::Id => 72,
        Ty::List(inner, max) => 8u64.saturating_add((*max as u64).saturating_mul(8u64.saturating_add(input_bytes(p, inner)))),
        Ty::Opt(inner) => input_bytes(p, inner),
        Ty::Record(id) => p
            .fields(*id)
            .iter()
            .map(|(_, ft)| 8u64.saturating_add(input_bytes(p, ft)))
            .fold(0, u64::saturating_add),
        _ => 0,
    }
}

pub fn io_text(io: Io) -> String {
    let plural = |n: u64, w: &str| if n == 1 { format!("1 {w}") } else { format!("{n} {w}s") };
    let rows = if io.rows > io.reads {
        format!(", up to {} rows", io.rows)
    } else {
        String::new()
    };
    format!("{}, {}{rows}", plural(io.writes, "write"), plural(io.reads, "read"))
}

pub fn cpu_text(b: &OpBudget) -> String {
    match (b.cpu_us, b.fuel) {
        (Some(us), Some(f)) => format!("{} ms CPU, {} instructions (measured)", ms(us), commas(f)),
        _ => "not run".into(),
    }
}
